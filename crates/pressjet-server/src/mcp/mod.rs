//! MCP over newline-delimited JSON-RPC. A single render worker keeps memory bounded while
//! the reader continues to handle discovery, pings and cancellations.
mod files;
pub(crate) mod remote;
pub(crate) mod tools;

use std::collections::HashMap;
use std::io::{self, BufRead, Read, Write};
use std::path::Path;
use std::sync::{Mutex, mpsc};

use serde_json::{Value, json};

use files::{Outputs, Workspace};
use tools::Tools;

pub(crate) const MODERN: &str = "2026-07-28";
pub(crate) const LEGACY: &str = "2025-11-25";
pub(crate) const PROTOCOL: &str = "io.modelcontextprotocol/protocolVersion";
pub(crate) const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const MAX_FRAME: usize = 64 * 1024;
const MAX_PENDING: usize = 8;

pub(crate) fn info() -> Value {
    json!({"name":"pressjet","version":crate::VERSION})
}

fn write(message: Value) -> io::Result<()> {
    let mut output = io::stdout().lock();
    serde_json::to_writer(&mut output, &message)?;
    output.write_all(b"\n")?;
    output.flush()
}

pub(crate) fn response(id: &Value, mut result: Value, modern: bool) -> Value {
    if modern {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo":info()});
    }
    let mut envelope = json!({"jsonrpc":"2.0","id":id});
    envelope["result"] = result;
    envelope
}

fn success(id: &Value, result: Value, modern: bool) -> io::Result<()> {
    write(response(id, result, modern))
}

fn error(id: &Value, code: i32, reason: &str) -> io::Result<()> {
    write(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":reason}}))
}

pub(crate) fn valid_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
}

struct Job {
    id: Value,
    modern: bool,
    name: String,
    args: Value,
}

type Pending = Mutex<HashMap<String, bool>>;

fn work(jobs: mpsc::Receiver<Job>, tools: &Tools, pending: &Pending) -> io::Result<()> {
    for job in jobs {
        let key = job.id.to_string();
        {
            let mut requests = pending.lock().unwrap();
            if requests.get(&key) == Some(&true) {
                requests.remove(&key);
                continue;
            }
        }
        let mut outputs = Outputs::default();
        let value = tools.call(&job.name, job.args, &mut outputs);
        let ok = value.is_ok();
        let result = match value {
            Ok(value) => {
                json!({"structuredContent":value,"content":[{"type":"text","text":value.to_string()}]})
            }
            Err(reason) => {
                let message: String = reason.chars().take(1024).collect();
                json!({"isError":true,"content":[{"type":"text","text":message}]})
            }
        };
        let mut requests = pending.lock().unwrap();
        if requests.remove(&key) == Some(false) {
            success(&job.id, result, job.modern)?;
            if ok {
                outputs.keep();
            }
        }
    }
    Ok(())
}

#[derive(PartialEq)]
enum Legacy {
    New,
    Negotiated,
    Ready,
}

struct Session<'a> {
    tools: &'a Tools,
    jobs: mpsc::SyncSender<Job>,
    pending: &'a Pending,
    legacy: Legacy,
}

impl Session<'_> {
    fn dispatch(&mut self, mut request: Value) -> io::Result<()> {
        let id = &request["id"];
        let Some(method) = request["method"].as_str().filter(|_| request["jsonrpc"] == "2.0")
        else {
            return error(if valid_id(id) { id } else { &Value::Null }, -32600, "Invalid request");
        };
        let params = &request["params"];
        if request.get("id").is_none() {
            match method {
                "notifications/initialized" if self.legacy == Legacy::Negotiated => {
                    self.legacy = Legacy::Ready
                }
                "notifications/cancelled" if valid_id(&params["requestId"]) => {
                    if let Some(cancelled) =
                        self.pending.lock().unwrap().get_mut(&params["requestId"].to_string())
                    {
                        *cancelled = true;
                    }
                }
                _ => {}
            }
            return Ok(());
        }
        if !valid_id(id) {
            return error(&Value::Null, -32600, "Invalid request id");
        }
        if request.get("params").is_some() && !params.is_object() {
            return error(id, -32602, "Expected object params");
        }
        if self.pending.lock().unwrap().contains_key(&id.to_string()) {
            return error(id, -32600, "Request id already in use");
        }
        let meta = &params["_meta"];
        let modern = meta.get(PROTOCOL).is_some() || meta.get(CAPABILITIES).is_some();
        if modern {
            let Some(version) = meta[PROTOCOL].as_str() else {
                return error(id, -32602, "Missing protocol version");
            };
            if version != MODERN {
                return write(
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32022,"message":"Unsupported protocol version",
                    "data":{"requested":version,"supported":[MODERN,LEGACY]}}}),
                );
            }
            if !meta[CAPABILITIES].is_object() {
                return error(id, -32602, "Missing client capabilities");
            }
        } else if method == "initialize" {
            if self.legacy != Legacy::New {
                return error(id, -32600, "Already initialized");
            }
            if !params["protocolVersion"].is_string()
                || !params["capabilities"].is_object()
                || !params["clientInfo"]["name"].is_string()
                || !params["clientInfo"]["version"].is_string()
            {
                return error(id, -32602, "Invalid initialize params");
            }
            self.legacy = Legacy::Negotiated;
            return success(
                id,
                json!({"protocolVersion":LEGACY,"serverInfo":info(),"capabilities":{"tools":{}}}),
                false,
            );
        } else if self.legacy != Legacy::Ready && method != "ping" {
            return error(
                id,
                -32602,
                "Supply per-request MCP metadata or initialize the legacy session",
            );
        }
        match method {
            "ping" => success(id, json!({}), modern),
            "server/discover" if modern => success(
                id,
                json!({"supportedVersions":[MODERN,LEGACY],"capabilities":{"tools":{}},"ttlMs":0,"cacheScope":"private"}),
                true,
            ),
            "tools/list" => {
                if params.get("cursor").is_some() {
                    return error(id, -32602, "Unknown tools cursor");
                }
                let mut result = json!({"tools": self.tools.catalog});
                if modern {
                    result["ttlMs"] = json!(0);
                    result["cacheScope"] = json!("private");
                }
                success(id, result, modern)
            }
            "tools/call" => {
                let Some(name) =
                    params["name"].as_str().filter(|n| self.tools.definition(n).is_some())
                else {
                    return error(id, -32602, "Unknown tool");
                };
                if params.get("arguments").is_some_and(|a| !a.is_object()) {
                    return error(id, -32602, "Expected an arguments object");
                }
                let mut requests = self.pending.lock().unwrap();
                if requests.len() >= MAX_PENDING {
                    return error(id, 1, "Tool queue full; retry after a response");
                }
                requests.insert(id.to_string(), false);
                let id = id.clone();
                let name = name.to_owned();
                let args = request
                    .get_mut("params")
                    .and_then(|p| p.get_mut("arguments"))
                    .map(Value::take)
                    .unwrap_or_else(|| json!({}));
                self.jobs
                    .send(Job { id, modern, name, args })
                    .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))
            }
            _ => error(id, -32601, "Method not found"),
        }
    }

    fn read(&mut self, mut input: impl BufRead) -> io::Result<()> {
        let mut line = Vec::new();
        loop {
            line.clear();
            let size = (&mut input).take(MAX_FRAME as u64 + 1).read_until(b'\n', &mut line)?;
            if size == 0 {
                return Ok(());
            }
            if size > MAX_FRAME {
                if !line.ends_with(b"\n") {
                    input.skip_until(b'\n')?;
                }
                error(&Value::Null, -32600, "Request exceeds the 64 KiB line limit")?;
            } else {
                match serde_json::from_slice(&line) {
                    Ok(request) => self.dispatch(request)?,
                    Err(_) => error(&Value::Null, -32700, "Parse error")?,
                }
            }
        }
    }
}

pub fn serve(path: &Path) -> Result<(), String> {
    let signer = crate::config::signer()?;
    let workspace =
        Workspace::enter(path).map_err(|e| format!("Cannot open MCP workspace: {e}"))?;
    let tools = Tools::new(workspace, signer);
    let pending = Pending::default();
    let (jobs, rx) = mpsc::sync_channel(MAX_PENDING);
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| work(rx, &tools, &pending));
        let read = Session { tools: &tools, jobs, pending: &pending, legacy: Legacy::New }
            .read(io::stdin().lock());
        read.and(worker.join().expect("MCP worker"))
    })
    .map_err(|e| e.to_string())
}
