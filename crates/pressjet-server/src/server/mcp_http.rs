//! Streamable HTTP with one JSON reply per request and stateless legacy initialization.
use super::admitted::{ByteBudgetGuard, Slots};
use super::*;
use crate::mcp::{self, CAPABILITIES, LEGACY, MODERN, PROTOCOL, remote, tools};
use axum::body::Bytes;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use std::collections::BTreeMap;

const CONTROL_BYTES: usize = 64 << 10;
const BAD: StatusCode = StatusCode::BAD_REQUEST;
const OK: StatusCode = StatusCode::OK;
const INTERNAL: Failure = Failure::new(500, "internal_error");

fn rpc_error(status: StatusCode, id: &Value, code: i32, message: &str) -> Response {
    with_body(
        status,
        JSON,
        json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}).to_string(),
    )
}
fn success(id: &Value, result: Value, modern: bool) -> Response {
    with_body(OK, JSON, mcp::response(id, result, modern).to_string())
}
fn tool_error(message: &str) -> Value {
    json!({"isError":true,"content":[{"type":"text","text":message.chars().take(1024).collect::<String>()}]})
}
fn structured(value: Value) -> Value {
    json!({"structuredContent":value,"content":[{"type":"text","text":value.to_string()}]})
}

fn catalog() -> &'static [Value] {
    static CATALOG: std::sync::OnceLock<Vec<Value>> = std::sync::OnceLock::new();
    CATALOG.get_or_init(|| tools::catalog(true, true))
}

// Keep potentially large document arguments as an unparsed slice until the isolated worker.
// Only the small control envelope is materialized by the HTTP process.
#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(borrow)]
    params: Option<Parameters<'a>>,
}
#[derive(Deserialize)]
struct Parameters<'a> {
    #[serde(borrow)]
    arguments: Option<&'a RawValue>,
}

fn decode(body: Bytes) -> Result<(Value, Bytes), (i32, &'static str)> {
    let parse = |e: serde_json::Error| {
        if e.is_syntax() || e.is_eof() {
            (-32700, "Parse error")
        } else {
            (-32600, "Invalid request")
        }
    };
    let envelope: Envelope<'_> = serde_json::from_slice(&body).map_err(parse)?;
    let raw = envelope.params.and_then(|p| p.arguments);
    let mut args = Bytes::from_static(b"{}");
    let control = if let Some(raw) = raw {
        let bytes = raw.get().as_bytes();
        if body.len() - bytes.len() > CONTROL_BYTES {
            return Err((-32600, "Control envelope exceeds 64 KiB"));
        }
        let placeholder: &[u8] = if bytes.first() == Some(&b'{') { b"{}" } else { b"null" };
        args = body.slice_ref(bytes);
        let start = bytes.as_ptr() as usize - body.as_ptr() as usize;
        [&body[..start], placeholder, &body[start + bytes.len()..]].concat()
    } else {
        if body.len() > CONTROL_BYTES {
            return Err((-32600, "Control envelope exceeds 64 KiB"));
        }
        body.to_vec()
    };
    let rpc: Value = serde_json::from_slice(&control).map_err(parse)?;
    Ok((rpc, args))
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut all = headers.get_all(name).iter();
    let value = all.next()?.to_str().ok()?;
    all.next().is_none().then_some(value)
}

fn matches_name(headers: &HeaderMap, expected: Option<&str>) -> bool {
    let Some(value) = header(headers, "mcp-name") else {
        return expected.is_none() && !headers.contains_key("mcp-name");
    };
    let Some(expected) = expected else { return false };
    if let Some(encoded) = value.strip_prefix("=?base64?").and_then(|v| v.strip_suffix("?=")) {
        STANDARD.decode(encoded).is_ok_and(|b| b == expected.as_bytes())
    } else {
        value == expected
    }
}

fn version(headers: &HeaderMap, rpc: &Value, method: &str) -> Result<bool, Box<Response>> {
    let id = &rpc["id"];
    let meta = &rpc["params"]["_meta"];
    let wire = header(headers, "mcp-protocol-version");
    let modern = meta.get(PROTOCOL).is_some()
        || meta.get(CAPABILITIES).is_some()
        || headers.contains_key("mcp-name")
        || headers.contains_key("mcp-method")
        || wire == Some(MODERN);
    let mismatch = || rpc_error(BAD, id, -32020, "Missing or mismatched MCP header");
    if modern {
        let field = match method {
            "tools/call" | "prompts/get" => Some("name"),
            "resources/read" => Some("uri"),
            _ => None,
        };
        let name = field.and_then(|f| rpc["params"][f].as_str());
        if wire.is_none()
            || wire != meta[PROTOCOL].as_str()
            || header(headers, "mcp-method") != Some(method)
            || field.is_some() && name.is_none()
            || !matches_name(headers, name)
            || headers.keys().any(|k| k.as_str().starts_with("mcp-param-"))
        {
            return Err(mismatch().into());
        }
        if !meta[CAPABILITIES].is_object() {
            return Err(rpc_error(BAD, id, -32602, "Missing client capabilities").into());
        }
    } else if wire.is_none()
        && (method != "initialize" || headers.contains_key("mcp-protocol-version"))
    {
        return Err(mismatch().into());
    }
    if let Some(version) = wire
        && version != if modern { MODERN } else { LEGACY }
    {
        return Err(with_body(BAD,JSON,json!({"jsonrpc":"2.0","id":id,"error":{"code":-32022,"message":"Unsupported protocol version",
                    "data":{"requested":version,"supported":[MODERN,LEGACY]}}}).to_string()).into());
    }
    Ok(modern)
}

// Hold admission through the transfer. A slow reader or a disconnect releases the same
// guards as a completed response, and each poll materializes at most one chunk. The bytes
// already live in the artifact store, so they take nothing from the response byte budget.
fn transfer(chunks: impl Iterator<Item = Bytes> + Send + 'static, slots: Slots) -> Body {
    let stream = Body::from_stream(futures_util::stream::iter(
        chunks.map(Ok::<_, std::convert::Infallible>),
    ));

    Body::new(Admitted::new(stream, Arc::new(slots), ByteBudgetGuard::none()))
}

fn chunks(mut file: Bytes) -> impl Iterator<Item = Bytes> {
    // A multiple of three permits base64 encoding each chunk independently.
    std::iter::from_fn(move || (!file.is_empty()).then(|| file.split_to(file.len().min(48 * 1024))))
}

fn read_resource(
    id: &Value,
    uri: &str,
    file: artifacts::File,
    modern: bool,
    slots: Slots,
) -> Response {
    let mut result = json!({"contents":[{"uri":uri,"mimeType":file.mime,"blob":null}]});
    if modern {
        result["ttlMs"] = json!(0);
        result["cacheScope"] = json!("private");
    }
    // The only blob field in this server-built envelope is the resource payload. Serialize
    // metadata and the caller's id normally, then stream the base64 string into that slot.
    let envelope = mcp::response(id, result, modern).to_string();
    let (before, after) = envelope.split_once(r#""blob":null"#).expect("resource blob slot");
    let prefix = Bytes::from(format!(r#"{before}"blob":""#));
    let suffix = Bytes::from(format!(r#""{after}"#));
    let length = prefix.len() + suffix.len() + file.bytes.len().div_ceil(3) * 4;
    let data = chunks(file.bytes).map(|chunk| Bytes::from(STANDARD.encode(chunk)));
    let stream = std::iter::once(prefix).chain(data).chain(std::iter::once(suffix));
    let mut response = with_body(OK, JSON, transfer(stream, slots));
    response.headers_mut().insert(CONTENT_LENGTH, HeaderValue::from(length));
    response
}

impl App {
    pub(super) async fn mcp_http(
        &self,
        request: Request,
        exchange: &mut Exchange,
    ) -> Result<Response, Failure> {
        let (parts, body) = request.into_parts();
        let headers = &parts.headers;
        let download = parts.uri.path().strip_prefix(artifacts::DOWNLOAD);
        if download.is_some() {
            exchange.allow = "GET, HEAD, OPTIONS";
        }
        if headers.contains_key(ORIGIN)
            && !header(headers, "origin").is_some_and(|o| self.keys.allows_origin(o))
        {
            return Err(Failure::new(403, "origin_not_allowed"));
        }
        if parts.method == Method::OPTIONS {
            let mut response = self.preflight(headers);
            response.headers_mut().insert(ACCESS_CONTROL_ALLOW_HEADERS,HeaderValue::from_static(
                "authorization, content-type, x-request-id, mcp-method, mcp-name, mcp-protocol-version"));
            response
                .headers_mut()
                .insert(ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static(exchange.allow));
            return Ok(response);
        }
        let key = self.authenticate(headers, exchange).await?;
        if headers.contains_key(ORIGIN) && exchange.cors_origin.is_none() {
            return Err(Failure::new(403, "origin_not_allowed"));
        }
        self.rate_limit(&key, exchange)?;
        if let Some(id) = download {
            if parts.method != Method::GET && parts.method != Method::HEAD {
                return Err(Failure::new(405, "method_not_allowed"));
            }
            let file = self.artifacts.lock().unwrap().get(id, &key)?;
            exchange.operation = Some(file.operation);
            let size = file.bytes.len();
            let body = if parts.method == Method::HEAD {
                Body::empty()
            } else {
                transfer(chunks(file.bytes), self.admit(&key)?)
            };
            let mut response = with_body(OK, file.mime, body);
            response.headers_mut().insert(CONTENT_LENGTH, HeaderValue::from(size));
            response
                .headers_mut()
                .insert("x-content-type-options", HeaderValue::from_static("nosniff"));
            response
                .headers_mut()
                .insert("content-disposition", HeaderValue::from_static("attachment"));
            return Ok(response);
        }
        if parts.method != Method::POST {
            return Err(Failure::new(405, "method_not_allowed"));
        }
        if !header(headers, "content-type")
            .is_some_and(|h| h.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case(JSON))
        {
            return Err(Failure::new(415, "unsupported_media_type"));
        }
        let accepts = |kind: &str| {
            headers
                .get_all("accept")
                .iter()
                .filter_map(|h| h.to_str().ok())
                .flat_map(|h| h.split(','))
                .any(|range| {
                    let mut params = range.split(';');
                    params.next().is_some_and(|media| media.trim().eq_ignore_ascii_case(kind))
                        && params.filter_map(|p| p.trim().split_once('=')).all(|(k, v)| {
                            !k.trim().eq_ignore_ascii_case("q")
                                || v.trim().parse::<f32>().is_ok_and(|q| q > 0.0 && q <= 1.0)
                        })
                })
        };
        if !accepts(JSON) || !accepts("text/event-stream") {
            return Ok(rpc_error(
                StatusCode::NOT_ACCEPTABLE,
                &Value::Null,
                -32600,
                "Accept application/json and text/event-stream",
            ));
        }
        let admission = self.admit(&key)?;
        let limit = self.plan_request_bytes(&key, self.config.maximum_request_bytes);
        let bytes = tokio::time::timeout(self.config.body_timeout, to_bytes(body, limit))
            .await
            .map_err(|_| Failure::new(408, "request_timeout"))?
            .map_err(|_| Failure::new(413, "payload_too_large"))?;
        exchange.bytes_in = bytes.len();
        let (parsed, admission) = tokio::task::spawn_blocking(move || (decode(bytes), admission))
            .await
            .map_err(|_| INTERNAL)?;
        let (rpc, args) = match parsed {
            Ok(v) => v,
            Err((code, msg)) => return Ok(rpc_error(BAD, &Value::Null, code, msg)),
        };
        let id = &rpc["id"];
        let Some(method) = rpc["method"].as_str().filter(|_| rpc["jsonrpc"] == "2.0") else {
            return Ok(rpc_error(BAD, &Value::Null, -32600, "Invalid request"));
        };
        if rpc.get("id").is_some() && !mcp::valid_id(id) {
            return Ok(rpc_error(BAD, &Value::Null, -32600, "Invalid request id"));
        }
        let modern = match version(headers, &rpc, method) {
            Ok(v) => v,
            Err(resp) => return Ok(*resp),
        };
        if rpc.get("id").is_none() {
            return Ok(plain(StatusCode::ACCEPTED));
        }
        let params = &rpc["params"];
        let caps = json!({"tools":{},"resources":{}});
        let listing = move |mut result: Value| {
            if modern {
                result["ttlMs"] = json!(0);
                result["cacheScope"] = json!("private");
            }
            result
        };
        let allowed = |name: &str| {
            remote::operation(name).is_none_or(|op| {
                key.allows(op) && (op != Operation::Sign || self.config.signer.is_some())
            })
        };
        let result = match method {
            "server/discover" if modern => {
                listing(json!({"capabilities":caps,"supportedVersions":[MODERN,LEGACY]}))
            }
            "initialize" if !modern => {
                if !params["protocolVersion"].is_string()
                    || !params["capabilities"].is_object()
                    || !params["clientInfo"]["name"].is_string()
                    || !params["clientInfo"]["version"].is_string()
                {
                    return Ok(rpc_error(BAD, id, -32602, "Invalid initialize params"));
                }
                json!({"protocolVersion":LEGACY,"serverInfo":mcp::info(),"capabilities":caps})
            }
            "ping" => json!({}),
            "tools/list" | "resources/list" | "resources/templates/list" => {
                if params.get("cursor").is_some() {
                    return Ok(rpc_error(BAD, id, -32602, "Unknown cursor"));
                }
                listing(match method {
                    "tools/list" => {
                        json!({"tools":catalog().iter().filter(|t|allowed(t["name"].as_str().unwrap())).collect::<Vec<_>>()})
                    }
                    "resources/list" => json!({"resources":[]}),
                    _ => json!({"resourceTemplates":[]}),
                })
            }
            "resources/read" => {
                let uri = params["uri"].as_str().unwrap_or("");
                let file = uri
                    .strip_prefix(artifacts::URI)
                    .and_then(|id| self.artifacts.lock().unwrap().get(id, &key).ok());
                let Some(file) = file else {
                    return Ok(rpc_error(
                        OK,
                        id,
                        if modern { -32602 } else { -32002 },
                        "Unknown resource",
                    ));
                };
                exchange.operation = Some(file.operation);
                return Ok(read_resource(id, uri, file, modern, admission));
            }
            "tools/call" => {
                if params.get("arguments").is_some_and(|v| !v.is_object()) {
                    return Ok(rpc_error(BAD, id, -32602, "Expected object arguments"));
                }
                let name = params["name"].as_str().unwrap_or("");
                let Some(tool) = catalog().iter().find(|t| t["name"] == name) else {
                    return Ok(rpc_error(OK, id, -32602, "Unknown tool"));
                };
                if !allowed(name) {
                    return Err(Failure::new(403, "forbidden"));
                }
                let op = remote::operation(name);
                exchange.operation = op;
                self.call_mcp_tool(tool, op, args, &key, admission).await?
            }
            _ => {
                return Ok(rpc_error(
                    if modern { StatusCode::NOT_FOUND } else { OK },
                    id,
                    -32601,
                    "Method not found",
                ));
            }
        };
        Ok(success(id, result, modern))
    }

    async fn call_mcp_tool(
        &self,
        tool: &Value,
        operation: Option<Operation>,
        args: Bytes,
        key: &Key,
        admission: Slots,
    ) -> Result<Value, Failure> {
        let mut files = BTreeMap::new();
        let op = match operation {
            Some(op @ (Operation::Generate | Operation::Check)) => op,
            other => {
                if args.len() > CONTROL_BYTES {
                    return Ok(tool_error("Tool options exceed 64 KiB"));
                }
                let options: Value = serde_json::from_slice(&args)
                    .map_err(|_| Failure::new(400, "invalid_request"))?;
                if let Err(reason) = tools::validate(&tool["inputSchema"], &options) {
                    return Ok(tool_error(&reason));
                }
                let Some(op) = other else {
                    return Ok(tools::guide(&options)
                        .map(structured)
                        .unwrap_or_else(|e| tool_error(&e)));
                };
                files = match self.input_files(op, &options, key) {
                    Ok(inputs) => inputs,
                    Err(reason) => return Ok(tool_error(reason)),
                };
                op
            }
        };
        let payload = Payload {
            body: args,
            images: files,
            format: crate::pool::Format::Mcp,
            certify: false,
            engine: None,
            spool: None,
            strip_storage: false,
        };
        let quota = self.reserve_quota(key)?;
        let tenant = crate::pool::Tenant::new(&key.id, self.running_share());
        let submitted = self.pool.submit_served(
            op,
            &key.cache_scope,
            key.verification_scope(),
            tenant,
            payload,
            admission,
        );
        let bytes = match submitted.await {
            Ok((bytes, _)) => bytes,
            Err(e) if matches!(e.status, 400 | 422) => {
                return Ok(tool_error(e.detail.as_deref().unwrap_or(title(e.code))));
            }
            Err(e) => return Err(e),
        };
        let answered = bytes.len() as u64;
        if op == Operation::Check {
            if let Some(quota) = quota {
                quota.commit(op, 0, answered);
            }
            return Ok(structured(serde_json::from_slice(&bytes).map_err(|_| INTERNAL)?));
        }
        let (parts, total) = artifacts::parts(op, bytes)?;
        if let Some(quota) = quota {
            quota.commit(op, total.map_or(0, |total| total as u64), answered);
        }
        let mut result = self.artifacts.lock().unwrap().publish(key.cache_scope, op, parts)?;
        if let Some(total) = total {
            result["structuredContent"]["pageCount"] = json!(total);
        }
        Ok(result)
    }

    fn input_files(
        &self,
        op: Operation,
        args: &Value,
        key: &Key,
    ) -> Result<BTreeMap<String, Bytes>, &'static str> {
        let paths = if op == Operation::Merge {
            args["pdfs"]
                .as_array()
                .filter(|a| (1..=32).contains(&a.len()))
                .ok_or("Supply 1 to 32 PDF resource URIs")?
                .as_slice()
        } else {
            std::slice::from_ref(&args["pdf"])
        };
        let mut remaining = self.config.maximum_request_bytes;
        let mut files = BTreeMap::new();
        let mut store = self.artifacts.lock().unwrap();
        for (index, path) in paths.iter().enumerate() {
            let id = path
                .as_str()
                .and_then(|s| s.strip_prefix(artifacts::URI))
                .ok_or("Expected a Pressjet PDF resource URI")?;
            let file = store.get(id, key).map_err(|_| "Unknown PDF resource")?;
            if file.mime != "application/pdf" {
                return Err("Expected a PDF resource");
            }
            remaining = remaining
                .checked_sub(file.bytes.len())
                .ok_or("Combined PDF inputs exceed the request budget")?;
            files.insert(format!("{index:02}"), file.bytes);
        }
        Ok(files)
    }
}
