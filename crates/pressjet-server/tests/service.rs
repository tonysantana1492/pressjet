//! The server through its real HTTP and process boundary.

use std::io::{BufRead, Read};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef";
const METRICS_TOKEN: &str = "metrics-0123456789abcdef0123456789abcdef";
const MAXIMUM_REQUEST_BYTES: usize = 2 * 1024 * 1024;
const BINARY: &str = env!("CARGO_BIN_EXE_pressjet");

struct Server {
    child: Child,
    origin: String,
    /// The database schema this server's tests use, dropped after the server has stopped.
    _schema: Option<TestSchema>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A PostgreSQL schema of its own for one server, so its workers claim only its own jobs and the
/// tests that run at the same time never see one another's rows. Dropped with the server, even
/// when the test fails.
struct TestSchema {
    name: String,
    base: String,
    url: String,
}

impl TestSchema {
    fn new(base: &str) -> TestSchema {
        let mut random = [0_u8; 8];
        getrandom::fill(&mut random).expect("random");
        let name =
            format!("t_{}", random.iter().map(|byte| format!("{byte:02x}")).collect::<String>());

        Self::run(base, &format!("CREATE SCHEMA {name}"));

        let url = if base.contains("://") {
            let joiner = if base.contains('?') { '&' } else { '?' };
            format!(
                "{base}{joiner}options=-c%20search_path%3D{name}%20-c%20application_name%3D{name}"
            )
        } else {
            format!("{base} options='-c search_path={name} -c application_name={name}'")
        };

        TestSchema { name, base: base.to_owned(), url }
    }

    fn run(base: &str, statement: &str) {
        let runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");

        runtime.block_on(async {
            let config: tokio_postgres::Config = base.parse().expect("PRESSJET_TEST_DATABASE_URL");
            let (client, connection) =
                config.connect(tokio_postgres::NoTls).await.expect("the test database");

            tokio::spawn(connection);
            client.batch_execute(statement).await.expect("a statement");
        });
    }
}

impl Drop for TestSchema {
    fn drop(&mut self) {
        let name = &self.name;
        let (base, statement) = (
            self.base.clone(),
            format!(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
                 WHERE application_name = '{name}'; DROP SCHEMA IF EXISTS {name} CASCADE"
            ),
        );
        let _ = std::thread::spawn(move || Self::run(&base, &statement)).join();
    }
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> &str {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map_or("", |(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("a JSON body")
    }
}

impl Server {
    /// Starts the binary on a free port with small limits and the given variables.
    fn start(variables: &[(&str, &str)]) -> Server {
        let host = variables
            .iter()
            .find(|(name, _)| *name == "PRESSJET_HOST")
            .map_or("127.0.0.1", |(_, host)| *host);
        let port = TcpListener::bind("127.0.0.1:0")
            .expect("a free port")
            .local_addr()
            .expect("an address")
            .port();
        let capture_access_log = variables.contains(&("PRESSJET_ACCESS_LOG", "true"));
        let capture_failures = variables.contains(&("PRESSJET_LOG_FAILURES", "true"));
        let mut command = Command::new(BINARY);

        command
            .env_clear()
            .env("PRESSJET_HOST", "127.0.0.1")
            .env("PRESSJET_PORT", port.to_string())
            .env("PRESSJET_WORKERS", "1")
            .env("PRESSJET_MAX_QUEUE", "2")
            .env("PRESSJET_MAX_REQUEST_BYTES", MAXIMUM_REQUEST_BYTES.to_string())
            .env("PRESSJET_MAX_PAGES", "8")
            .env("PRESSJET_MAX_PIXELS", "2000000")
            .env("PRESSJET_MAX_NODES", "1000")
            .env("PRESSJET_METRICS_TOKEN", METRICS_TOKEN)
            .env("PRESSJET_ACCESS_LOG", "false")
            .env("PRESSJET_MAX_CONCURRENT_PER_KEY", "64")
            .stdout(if capture_access_log { Stdio::piped() } else { Stdio::null() })
            .stderr(if capture_failures { Stdio::piped() } else { Stdio::null() });

        if !variables
            .iter()
            .any(|(name, _)| ["PRESSJET_API_KEYS_FILE", "PRESSJET_AUTH"].contains(name))
        {
            command.env("PRESSJET_API_KEY", KEY);
        }

        // An empty value removes a variable the harness sets, so the server's default applies.
        for (name, value) in variables {
            if value.is_empty() {
                command.env_remove(name);
            } else {
                command.env(name, value);
            }
        }

        let server = Server {
            child: command.spawn().expect("the server starts"),
            origin: format!("http://{host}:{port}"),
            _schema: None,
        };
        let deadline = Instant::now() + Duration::from_secs(10);

        while server.request("GET", "/health", None, &[]).status != 200 {
            assert!(Instant::now() < deadline, "the server did not start");
            thread::sleep(Duration::from_millis(20));
        }

        server
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        headers: &[(&str, &str)],
    ) -> Reply {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into();
        let url = format!("{}{path}", self.origin);
        let mut builder = ureq::http::Request::builder().method(method).uri(&url);

        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }

        let request = builder.body(body.unwrap_or_default().to_vec()).expect("a request");

        let Ok(mut response) = agent.run(request) else {
            return Reply { status: 0, headers: Vec::new(), body: Vec::new() };
        };

        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_str().unwrap_or_default().to_owned()))
            .collect();
        let status = response.status().as_u16();
        let mut body = Vec::new();

        response.body_mut().as_reader().read_to_end(&mut body).expect("a response body");

        Reply { status, headers, body }
    }

    fn post_as(&self, key: &str, operation: &str, body: &Value, extra: &[(&str, &str)]) -> Reply {
        let authorization = format!("Bearer {key}");
        let mut headers =
            vec![("authorization", authorization.as_str()), ("content-type", "application/json")];

        headers.extend_from_slice(extra);
        self.request("POST", operation, Some(body.to_string().as_bytes()), &headers)
    }

    fn post(&self, operation: &str, body: &Value) -> Reply {
        self.post_as(KEY, operation, body, &[])
    }

    fn post_html_files(&self, boundary: &str, manifest: &Value, files: &[(&str, &[u8])]) -> Reply {
        let authorization = format!("Bearer {KEY}");
        let content_type = format!("multipart/form-data; boundary={boundary}");
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n{manifest}\r\n"
        )
        .into_bytes();
        for (name, data) in files {
            body.extend_from_slice(format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"photo.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
            ).as_bytes());
            body.extend_from_slice(data);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        self.request(
            "POST",
            "/v1/html",
            Some(&body),
            &[("authorization", &authorization), ("content-type", &content_type)],
        )
    }

    /// One value from `/metrics`, by its full sample name.
    fn metric(&self, sample: &str) -> f64 {
        let authorization = format!("Bearer {METRICS_TOKEN}");
        let reply = self.request("GET", "/metrics", None, &[("authorization", &authorization)]);
        let text = String::from_utf8(reply.body).expect("metrics text");

        text.lines()
            .find_map(|line| line.strip_prefix(sample)?.strip_prefix(' ')?.parse().ok())
            .unwrap_or(0.0)
    }
}

#[test]
fn html_binary_images_preserve_jpeg_bytes_and_cache_by_content() {
    let server = Server::start(&[("PRESSJET_SERVER_TIMING", "1")]);
    let first = include_bytes!("../../../web/assets/samples/invoice-batch-first.jpg");
    let last = include_bytes!("../../../web/assets/samples/invoice-batch-last.jpg");
    let name = "photos/report.jpg";
    let html = "<img src='photos/report.jpg' style='width:100pt'>";
    let manifest = json!({"version": 1, "html": html});
    let inline = server.post(
        "/v1/html",
        &json!({
            "version": 1, "html": html, "images": { (name): STANDARD.encode(first) }
        }),
    );
    assert_eq!(inline.status, 200);

    let binary = server.post_html_files("documents", &manifest, &[(name, first)]);
    assert_eq!(binary.status, 200, "{}", String::from_utf8_lossy(&binary.body));
    assert_eq!(binary.header("x-pressjet-engine"), "native");
    assert_eq!(binary.body, inline.body);
    assert!(binary.body.windows(first.len()).any(|bytes| bytes == first));

    let cached = server.post_html_files("another-boundary", &manifest, &[(name, first)]);
    assert_eq!(cached.header("x-pressjet-served"), "cache");
    assert_eq!(cached.header("server-timing"), "");
    let changed = server.post_html_files("documents", &manifest, &[(name, last)]);
    assert_eq!(changed.header("x-pressjet-served"), "rendered");
    let (wait, render) = changed.header("server-timing").split_once(", ").unwrap();
    assert!(wait.strip_prefix("queue;dur=").unwrap().parse::<f64>().unwrap() >= 0.0);
    assert!(render.strip_prefix("render;dur=").unwrap().parse::<f64>().unwrap() > 0.0);
    assert_ne!(changed.body, binary.body);
    assert!(changed.body.windows(last.len()).any(|bytes| bytes == last));
}

#[test]
fn server_timing_is_sent_only_when_enabled() {
    let body = json!({"version": 1, "html": "<p>timing</p>"});

    let off = Server::start(&[]);
    let reply = off.post("/v1/html", &body);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("x-pressjet-served"), "rendered");
    assert_eq!(reply.header("server-timing"), "");

    let on = Server::start(&[("PRESSJET_SERVER_TIMING", "1")]);
    let reply = on.post("/v1/html", &body);
    assert_eq!(reply.status, 200);
    assert!(reply.header("server-timing").starts_with("queue;dur="));
}

#[test]
fn covered_text_reaches_both_html_diagnostics() {
    let server = Server::start(&[]);
    let body = json!({"version":1,"html":"<style>body{margin:0}</style><div style='height:40px'>Hidden</div><div style='position:absolute;top:0;left:0;width:200px;height:50px;background:white'></div>"});
    let check: Value = serde_json::from_slice(&server.post("/v1/check", &body).body).unwrap();
    assert_eq!(check["ok"], false);
    assert_eq!(check["diagnostics"][0]["code"], "covered_glyph");
    let pdf = server.post("/v1/html", &body);
    assert_eq!(pdf.header("x-pressjet-layout"), "error");
}

#[test]
fn html_surfaces_layout_errors_even_on_cache_hits() {
    let server = Server::start(&[]);
    let body = json!({"version": 1, "html": "<div style='width:2000pt'>Wide</div>"});
    let pdf = server.post("/v1/html", &body);
    assert_eq!(pdf.status, 200);
    assert_eq!(pdf.header("x-pressjet-layout"), "error");
    let strict = [("x-pressjet-strict", "true")];
    let refused = server.post_as(KEY, "/v1/html", &body, &strict);
    assert_eq!(refused.status, 422);
    assert_eq!(refused.header("x-pressjet-layout"), "error");
    let valid = json!({"version": 1, "html": "<p>Fits</p>"});
    let ok = server.post_as(KEY, "/v1/html", &valid, &strict);
    assert_eq!(ok.status, 200);
    assert_eq!(ok.header("x-pressjet-layout"), "ok");
}

#[test]
fn html_renders_deeply_nested_plain_wrappers() {
    // 31 plain divs fit the renderer's 32-level nesting limit once they are left out, around
    // the bare text and around a paragraph that keeps its own style.
    let server = Server::start(&[]);

    for inner in ["hello", "<p style='color: #c00'>Red</p>"] {
        let html = format!("<!doctype html>{}{inner}{}", "<div>".repeat(31), "</div>".repeat(31));
        let reply = server.post("/v1/html", &json!({"version": 1, "html": html}));

        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        assert!(reply.body.starts_with(b"%PDF"));
    }
}

#[test]
fn html_with_more_elements_than_the_node_limit_allows_is_refused_as_a_limit() {
    // The harness allows 1 000 nodes, so 6 000 elements.
    let server = Server::start(&[]);
    let many = "<p>x".repeat(12_000);
    let reply = server.post("/v1/html", &json!({"version": 1, "html": many}));

    assert_eq!(reply.status, 422, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(reply.json()["code"], "limit_exceeded");
    assert!(reply.json()["detail"].as_str().expect("a detail").contains("html_too_large"));

    let report = server.post("/v1/check", &json!({"version": 1, "html": many})).json();

    assert_eq!(report["ok"], false);
    assert_eq!(report["diagnostics"][0]["code"], "html_too_large");

    // Few elements, but styles that hold more than a document of 1 000 nodes may.
    let properties = "color: #333; font-family: Helvetica; font-size: 10pt; line-height: 1.4; \
        margin: 1px; padding: 1px; border: 1px solid #ccc; background-color: #fff; \
        text-align: left; font-weight: 400; font-style: normal; letter-spacing: 0; \
        white-space: normal; text-transform: none; vertical-align: baseline; width: auto; \
        height: auto; display: block; opacity: 1; text-decoration: none";
    let styled = format!("<style>* {{ {properties} }}</style>{}", "<p>x".repeat(1_500));
    // Structural pseudo-classes that mark every paragraph, and a long variable resolved for each.
    let nth: String = (0..1_000).map(|k| format!("p:nth-child(n+{k}) {{ color: red }}")).collect();
    let not: String = (0..1_000).map(|k| format!("p:not(.c{k}) {{ color: red }}")).collect();
    let marked = |rules: &str| format!("<style>{rules}</style>{}", "<p>x".repeat(1_500));
    let variable = format!(
        "<style>:root {{ --x: {} }} * {{ font-family: var(--x), serif }}</style>{}",
        "a".repeat(20_000),
        "<p>x".repeat(1_500)
    );

    let both: String = (0..32)
        .map(|k| format!("p:nth-child(n+{k}), p:nth-last-child(n+{k}) {{ color: red }}"))
        .collect();
    let siblings = format!("<style>{both}</style><div>{}</div>", "<p>x".repeat(3_000));

    for html in [styled, marked(&nth), marked(&not), variable, siblings] {
        let reply = server.post("/v1/html", &json!({"version": 1, "html": html}));

        assert_eq!(reply.status, 422, "{}", String::from_utf8_lossy(&reply.body));
        assert_eq!(reply.json()["code"], "limit_exceeded");
        assert!(reply.json()["detail"].as_str().expect("a detail").contains("html_too_large"));
    }

    // Under the default node limit a long statement still renders.
    let server = Server::start(&[("PRESSJET_MAX_NODES", ""), ("PRESSJET_MAX_PAGES", "")]);
    let rows: String = (0..1_500)
        .map(|row| format!("<tr><td>{row}</td><td>Rent</td><td>2026-01-01</td><td>9.00</td></tr>"))
        .collect();
    let statement = format!("<h1>Statement</h1><table>{rows}</table>");
    let reply = server.post("/v1/html", &json!({"version": 1, "html": statement}));

    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
}

#[test]
fn html_nested_beyond_the_limit_is_refused_with_a_diagnostic() {
    let server = Server::start(&[]);
    let too_deep = format!("<!doctype html>{}x", "<div>".repeat(100_000));
    let reply = server.post("/v1/html", &json!({"version": 1, "html": too_deep}));

    assert_eq!(reply.status, 422, "{}", String::from_utf8_lossy(&reply.body));
    assert!(reply.json()["detail"].as_str().expect("a detail").contains("html_too_deep"));

    let report = server.post("/v1/check", &json!({"version": 1, "html": too_deep})).json();

    assert_eq!(report["ok"], false);
    assert_eq!(report["diagnostics"][0]["code"], "html_too_deep");

    // Markup that makes the parser create far more elements than its size explains is refused
    // (at the highest node limit, so the element limit is not what stops it).
    let setup: String = (0..500).map(|number| format!("<b x={number}>")).collect();
    let dense = format!("<p>{setup}{}", "<p>x".repeat(20_000));
    let roomy = Server::start(&[("PRESSJET_MAX_NODES", "500000")]);
    let reply = roomy.post("/v1/html", &json!({"version": 1, "html": dense}));

    assert_eq!(reply.status, 422, "{}", String::from_utf8_lossy(&reply.body));
    assert!(reply.json()["detail"].as_str().expect("a detail").contains("html_too_many_elements"));

    // A level inside the limit is rendered, and nesting that the renderer cannot lay out is
    // refused as a document, never by stopping the worker.
    let plain = format!("<!doctype html>{}x{}", "<div>".repeat(509), "</div>".repeat(509));
    let boxed = format!(
        "<!doctype html>{}x{}",
        "<div style='border: 1px solid #000'>".repeat(509),
        "</div>".repeat(509)
    );

    assert_eq!(server.post("/v1/html", &json!({"version": 1, "html": plain})).status, 200);
    assert_eq!(server.post("/v1/html", &json!({"version": 1, "html": boxed})).status, 422);
    // The check reports the layout limit instead of failing on how deep the document is.
    let report = server.post("/v1/check", &json!({"version": 1, "html": boxed})).json();

    assert_eq!(report["ok"], false, "{report}");
    assert!(report["diagnostics"].to_string().contains("nesting is too deep"), "{report}");
    assert_eq!(
        server.post("/v1/html", &json!({"version": 1, "html": "<p>Still working</p>"})).status,
        200
    );
}

#[test]
fn native_json_nested_100_000_deep_is_refused_as_invalid_json() {
    // serde_json stops reading at 128 levels, long before the layout limit applies.
    let server = Server::start(&[]);
    let nested =
        format!("{{\"version\":1,\"layout\":{}0{}}}", "[".repeat(100_000), "]".repeat(100_000));
    let headers =
        [("authorization", &*format!("Bearer {KEY}")), ("content-type", "application/json")];
    let reply = server.request("POST", "/v1/generate", Some(nested.as_bytes()), &headers);

    assert_eq!(reply.status, 400, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(reply.json()["code"], "invalid_request");
}

#[test]
fn html_grid_and_flex_items_keep_their_plain_wrappers() {
    // A plain wrapper that is a grid or flex item takes the track width or flex size; the box
    // inside it keeps its own width instead of taking the item's.
    let server = Server::start(&[]);
    let width_of = |container: &str, inner: &str| {
        let html = format!(
            "<!doctype html><div style='{container}'><div>{inner}</div><div>Next</div></div>"
        );
        let report = server.post("/v1/check", &json!({"version": 1, "html": html})).json();

        assert_eq!(report["anchors"][0]["id"], "box", "{report}");
        report["anchors"][0]["width"].as_f64().expect("a width")
    };
    let grid = "display: grid; grid-template-columns: 120pt 120pt";
    let pink =
        "<div id='box' style='width: 40pt; background-color: #fcc'><p>First</p><p>Second</p></div>";

    assert_eq!(width_of(grid, pink), 40.0);
    assert_eq!(width_of(grid, "<p id='box' style='width: 40pt'>First</p>"), 40.0);
    // Half of its content-sized item, not of the 300 pt row.
    assert!(
        width_of("display: flex; width: 300pt", "<p id='box' style='width: 50%'>Second</p>")
            < 150.0
    );
}

#[test]
fn html_request_limit_uses_server_configuration() {
    let server = Server::start(&[("PRESSJET_MAX_REQUEST_BYTES", "16777216")]);
    let html = format!("<p>Large document</p><!--{}-->", "x".repeat(4_400_000));
    let reply = server.post("/v1/html", &json!({"version": 1, "html": html}));
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
}

#[test]
fn html_repeated_registered_images_count_once() {
    let server = Server::start(&[
        ("PRESSJET_MAX_PIXELS", "24000000"),
        ("PRESSJET_MAX_NODES", "20000"),
        ("PRESSJET_MAX_PAGES", "200"),
    ]);
    let image = png(512, 439);
    let uploaded =
        server.post("/v1/assets", &json!({"name":"logo.png", "data":STANDARD.encode(&image)}));
    assert_eq!(uploaded.status, 201, "{}", String::from_utf8_lossy(&uploaded.body));
    let html = "<img src='logo.png' width='60'>".repeat(200);
    let result = server
        .post("/v1/html", &json!({"version":1, "html":html, "assets":{"logo.png":"logo.png"}}));
    assert_eq!(result.status, 200, "{}", String::from_utf8_lossy(&result.body));
    let checked = server
        .post("/v1/check", &json!({"version":1, "html":html, "assets":{"logo.png":"logo.png"}}));
    assert_eq!(checked.status, 200, "{}", String::from_utf8_lossy(&checked.body));
    let report = checked.json();
    assert_eq!(report["ok"], true, "{report}");
}

#[test]
fn html_binary_parts_can_be_combined_with_registered_assets() {
    let server = Server::start(&[]);
    let image = png(8, 8);
    assert_eq!(
        server
            .post("/v1/assets", &json!({"name":"registered.png", "data":STANDARD.encode(&image)}))
            .status,
        201
    );
    let manifest = json!({"version":1,"html":"<img src='local.png'><img src='registered.png'>","assets":{"registered.png":"registered.png"}});
    let reply = server.post_html_files("mixed", &manifest, &[("local.png", &image)]);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
}

#[test]
fn html_combined_attachment_count_is_rejected_before_worker_dispatch() {
    let server = Server::start(&[]);
    let image = png(8, 8);
    assert_eq!(
        server
            .post("/v1/assets", &json!({"name":"registered.png", "data":STANDARD.encode(&image)}))
            .status,
        201
    );
    let names: Vec<String> = (0..64).map(|i| format!("part-{i}.png")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), image.as_slice())).collect();
    let manifest = json!({"version":1,"html":"<img src='registered.png'>","assets":{"registered.png":"registered.png"}});
    let accepted = server.post_html_files("mixed", &manifest, &files[..63]);
    assert_eq!(accepted.status, 200, "{}", String::from_utf8_lossy(&accepted.body));
    let reply = server.post_html_files("mixed", &manifest, &files);
    assert_eq!(reply.status, 422, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(reply.json()["code"], "limit_exceeded");
    assert_eq!(
        server.post("/v1/html", &json!({"version":1, "html":"<p>Still working</p>"})).status,
        200
    );
}

#[test]
fn html_binary_parts_share_request_and_pixel_budgets() {
    let server = Server::start(&[("PRESSJET_MAX_PIXELS", "300000")]);
    let jpeg = include_bytes!("../../../web/assets/samples/invoice-batch-first.jpg");
    let name = "photo.jpg";
    let manifest = json!({"version": 1, "html": "<img src='photo.jpg'>"});
    let send = |files: &[(&str, &[u8])]| server.post_html_files("documents", &manifest, files);

    assert_eq!(send(&[(name, jpeg)]).json()["code"], "limit_exceeded");
    assert_eq!(send(&[]).json()["code"], "invalid_document");
    assert_eq!(send(&[(name, jpeg), (name, jpeg)]).status, 400);
    assert_eq!(send(&[("../photo.jpg", jpeg)]).status, 400);
    assert_eq!(send(&[(name, &vec![b'a'; MAXIMUM_REQUEST_BYTES])]).status, 413);
    assert_eq!(
        server
            .post_html_files(
                "documents",
                &json!({
                    "version": 1, "html": "<p>Reference</p>", "engine": "reference"
                }),
                &[]
            )
            .status,
        400
    );
    assert_eq!(
        server.post("/v1/html", &json!({"version": 1, "html": "<p>Still working</p>"})).status,
        200
    );
}

#[test]
fn tagged_lists_keep_list_items_in_l_and_lbody() {
    let server = Server::start(&[]);
    let html = include_str!("../../../services/html/lists.ua.html");
    let reply =
        server.post("/v1/html", &json!({ "version": 1, "html": html, "profile": "pdf-ua-1" }));

    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    // A default li and one whose CSS display is block or flex are each an LI with an LBody in
    // the L, as is the item of each one-item list; an li that holds only a paragraph keeps it as
    // a P (veraPDF 7.2-17, -19, -20). The spans of the flex li are its items, a P each.
    assert_eq!(
        tags(&reply.body),
        "Document(H1 L(LI(LBody(P)) LI(LBody) LI(LBody(P P)) LI(LBody(P)) LI(LBody(P))) \
         L(LI(LBody)) L(LI(LBody)))"
    );

    // Native nodes get the same structure from any list roles: a listItem's loose content goes in
    // an LBody, a list's loose content in an LI, and a listItem or listBody outside a list in an
    // L.
    let text = |role: &str, value: &str| {
        let properties = if role.is_empty() { json!({}) } else { json!({ "role": role }) };
        node("text", properties, vec![json!(value)])
    };
    let view = |role: &str, children| node("view", json!({ "role": role }), children);
    let list = view(
        "list",
        vec![
            text("listItem", "Rent"),
            view("listItem", vec![text("label", "2."), text("", "Fee")]),
            text("", "Deposit"),
            view("listItem", vec![text("", "Utilities"), text("listItem", "Water")]),
        ],
    );
    let heading = node("text", json!({ "role": "heading", "level": 1 }), vec![json!("Lists")]);
    let body = view("listBody", vec![text("", "Mail")]);
    let page = node("page", json!({}), vec![heading, list, text("listItem", "Keys"), body]);
    let document = node(
        "document",
        json!({ "title": "Lists", "lang": "en", "conformance": "pdf-ua-1" }),
        vec![page],
    );
    let reply = server.post("/v1/generate", &json!({ "version": 1, "layout": document }));

    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(
        tags(&reply.body),
        "Document(H1 L(LI(LBody) LI(Lbl LBody(P)) LI(LBody(P)) LI(LBody(P L(LI(LBody))))) \
         L(LI(LBody) LI(LBody(P))))"
    );
}

/// A PDF's tag tree as nested structure types, `L(LI(LBody))`, without its marked content.
fn tags(pdf: &[u8]) -> String {
    fn types(document: &lopdf::Document, object: &lopdf::Object) -> Vec<String> {
        match document.dereference(object).map(|(_, object)| object) {
            Ok(lopdf::Object::Array(kids)) => {
                kids.iter().flat_map(|kid| types(document, kid)).collect()
            }
            Ok(lopdf::Object::Dictionary(element)) => {
                let Ok(name) = element.get(b"S").and_then(lopdf::Object::as_name) else {
                    return Vec::new();
                };
                let name = String::from_utf8_lossy(name);
                let kids = element.get(b"K").map(|kids| types(document, kids)).unwrap_or_default();

                vec![if kids.is_empty() {
                    name.into_owned()
                } else {
                    format!("{name}({})", kids.join(" "))
                }]
            }
            _ => Vec::new(),
        }
    }

    let document = lopdf::Document::load_mem(pdf).expect("a readable PDF");
    let root =
        document.catalog().and_then(|catalog| catalog.get(b"StructTreeRoot")).expect("a tag tree");
    let root =
        document.dereference(root).and_then(|(_, root)| root.as_dict()).expect("a dictionary");

    types(&document, root.get(b"K").expect("a document element")).join(" ")
}

fn node(kind: &str, properties: Value, children: Vec<Value>) -> Value {
    json!({ "type": kind, "properties": properties, "children": children })
}

#[test]
fn merge_and_draw_refuse_signed_inputs() {
    let server = Server::start(&[]);
    let signed = STANDARD.encode(include_bytes!("../../../web/blog/samples/signed-invoice.pdf"));
    let document = json!({
        "page": { "width": 200, "height": 300, "margin": 20 },
        "defaults": { "size": 12, "gap": 18 },
        "commands": [{ "type": "text", "text": "Cover page" }]
    });
    let unsigned = server.post("/v1/draw", &json!({ "version": 1, "flow": document }));
    assert_eq!(unsigned.status, 200);
    let unsigned = STANDARD.encode(unsigned.body);

    let merge = server.post("/v1/merge", &json!({ "version": 1, "pdfs": [unsigned, signed] }));
    let append = server.post(
        "/v1/draw",
        &json!({
            "version": 1, "flow": document, "appendPdfs": [unsigned, signed]
        }),
    );
    for reply in [merge, append] {
        assert_eq!(reply.status, 422);
        assert_eq!(reply.json()["code"], "invalid_document");
        assert_eq!(reply.header("content-type"), "application/problem+json");
        assert_eq!(reply.json()["detail"], "Merging requires unsigned PDFs");
    }
}

#[test]
fn merge_keeps_the_tagged_reading_order_through_certification() {
    use lopdf::Object;

    let server = signing_server(&[]);
    let render = |title: &str, lang: &str, content: &str| {
        let html = format!(
            "<!doctype html><html lang='{lang}'><title>{title}</title><h1>{title}</h1>{content}"
        );
        let reply =
            server.post("/v1/html", &json!({ "version": 1, "html": html, "profile": "pdf-ua-1" }));
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        reply.body
    };
    let lease = render("Lease", "en", "<p>Read the <a href='https://example.com'>terms</a>.</p>");
    let certificate = render("Certificate", "es", "<ul><li>Firmado</li></ul>");
    let expected = format!(
        "Document({} {})",
        tags(&lease).replacen("Document", "Part", 1),
        tags(&certificate).replacen("Document", "Part", 1)
    );
    let reply = server.post(
        "/v1/merge",
        &json!({ "version": 1, "pdfs": [STANDARD.encode(lease), STANDARD.encode(certificate)] }),
    );
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(tags(&reply.body), expected);

    let merged = lopdf::Document::load_mem(&reply.body).unwrap();
    let catalog = merged.catalog().unwrap();
    assert!(
        catalog
            .get_deref(b"MarkInfo", &merged)
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"Marked")
            .unwrap()
            .as_bool()
            .unwrap()
    );
    let root = catalog.get_deref(b"StructTreeRoot", &merged).unwrap().as_dict().unwrap();
    let parents = root
        .get_deref(b"ParentTree", &merged)
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Nums")
        .unwrap()
        .as_array()
        .unwrap();
    let pages = merged.get_pages();
    assert_eq!(pages.len(), 2);
    let key = |page: lopdf::ObjectId| {
        merged.get_dictionary(page).unwrap().get(b"StructParents").unwrap().as_i64().unwrap()
    };
    assert_ne!(key(pages[&1]), key(pages[&2]));
    let (entries, rest) = parents.as_chunks::<2>();
    assert!(rest.is_empty());
    for page in pages.values() {
        let [_, entry] =
            entries.iter().find(|pair| pair[0] == Object::Integer(key(*page))).unwrap();
        let tag =
            merged.dereference(entry).unwrap().1.as_array().unwrap()[0].as_reference().unwrap();
        assert_eq!(
            merged.get_dictionary(tag).unwrap().get(b"Pg").unwrap().as_reference().unwrap(),
            *page
        );
    }
    let signed = server.post(
        "/v1/sign",
        &json!({
            "version": 1, "pdf": STANDARD.encode(reply.body),
            // The server records its own clock as the signing time.
            "signature": { "name": "PressJet QA", "reason": "Certificate", "certify": true }
        }),
    );
    assert_eq!(signed.status, 200, "{}", String::from_utf8_lossy(&signed.body));
    assert_eq!(tags(&signed.body), expected);
    let signed = lopdf::Document::load_mem(&signed.body).unwrap();
    let perms = signed.catalog().unwrap().get_deref(b"Perms", &signed).unwrap();
    assert!(perms.as_dict().unwrap().has(b"DocMDP"));
}

#[test]
fn merge_draw_and_sign_refuse_an_encrypted_pdf() {
    const DETAIL: &str = "Encrypted PDFs are not supported; decrypt the file first";
    let server = signing_server(&[]);
    let unsigned = server.post("/v1/generate", &generate_body("Merge me"));
    assert_eq!(unsigned.status, 200);
    let unsigned = STANDARD.encode(unsigned.body);
    let encrypted =
        STANDARD.encode(include_bytes!("../../../spec/fixtures/stamp/empty-password.pdf"));
    let flow = json!({
        "page": { "width": 200, "height": 300, "margin": 20 },
        "defaults": { "size": 12, "gap": 18 },
        "commands": [{ "type": "text", "text": "Cover page" }]
    });
    // Without a signingTime, so the refusal is the PDF's and not the clock's.
    let signature = json!({ "name": "Ada", "reason": "Approval" });
    let merge = server.post("/v1/merge", &json!({ "version": 1, "pdfs": [unsigned, encrypted] }));
    let append =
        server.post("/v1/draw", &json!({ "version": 1, "flow": flow, "appendPdfs": [encrypted] }));
    let sign =
        server.post("/v1/sign", &json!({ "version": 1, "pdf": encrypted, "signature": signature }));
    for refused in [merge, append, sign] {
        assert_eq!(refused.status, 422, "{}", String::from_utf8_lossy(&refused.body));
        assert_eq!(refused.header("content-type"), "application/problem+json");
        assert_eq!(refused.json()["code"], "invalid_document");
        assert_eq!(refused.json()["detail"], DETAIL);
    }
}

#[test]
fn overlay_is_the_advertised_mark_operation_and_requires_permission() {
    let server = Server::start(&[]);
    let unsigned = server.post("/v1/generate", &generate_body("Mark me"));
    assert_eq!(unsigned.status, 200);
    let body = json!({
        "version": 1,
        "pdf": STANDARD.encode(unsigned.body),
        "marks": [{
            "pages": "all", "width": 300, "height": 80,
            "content": node("text", json!({}), vec![json!("VOIDED")])
        }]
    });

    let info = server.request("GET", "/v1/info", None, &[]).json();
    let operations = info["operations"].as_array().unwrap();
    assert!(operations.contains(&json!("overlay")));
    assert!(!operations.contains(&json!("stamp")));
    assert_eq!(server.post("/v1/stamp", &body).status, 404);

    let directory = std::env::temp_dir().join(format!("pressjet-overlay-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("a directory");
    let file = directory.join("keys.json");
    let (without, mut without_entry) = new_key(&["--id", "without"]);
    let (with, mut with_entry) = new_key(&["--id", "with"]);
    without_entry["operations"] = json!(["generate"]);
    with_entry["operations"] = json!(["generate", "overlay"]);
    std::fs::write(&file, json!({ "keys": [without_entry, with_entry] }).to_string())
        .expect("the key file");
    let keyed = Server::start(&[("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path"))]);
    let denied = keyed.post_as(&without, "/v1/overlay", &body, &[]);
    assert_eq!(denied.status, 403);
    assert_eq!(denied.json()["code"], "forbidden");
    let overlaid = keyed.post_as(&with, "/v1/overlay", &body, &[]);
    assert_eq!(overlaid.status, 200, "{}", String::from_utf8_lossy(&overlaid.body));

    let raster = server.post(
        "/v1/rasterize",
        &json!({ "version": 1, "bytes": STANDARD.encode(overlaid.body), "options": { "scale": 1 } }),
    );
    assert_eq!(raster.status, 200, "{}", String::from_utf8_lossy(&raster.body));
}

#[test]
fn overlay_paints_marks_over_a_tagged_pdf_and_refuses_signed_ones() {
    let server = Server::start(&[]);
    let html = "<!doctype html><html lang=\"en\"><title>Lease</title><h1>Lease</h1><p>Terms</p>\
                <p style=\"break-before: page\">Signatures</p></html>";
    let lease =
        server.post("/v1/html", &json!({ "version": 1, "html": html, "profile": "pdf-ua-1" }));
    assert_eq!(lease.status, 200, "{}", String::from_utf8_lossy(&lease.body));
    let signature = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    let marks = json!([
        { "pages": [2], "x": 72, "y": 600, "width": 160, "height": 40,
          "content": node("image", json!({ "src": signature, "style": { "width": 160, "height": 40 } }), vec![]) },
        { "pages": "all", "width": 300, "height": 80,
          "content": node("text", json!({ "style": { "fontSize": 48, "opacity": 0.3 } }), vec![json!("VOIDED")]) }
    ]);
    let reply = server.post(
        "/v1/overlay",
        &json!({ "version": 1, "pdf": STANDARD.encode(&lease.body), "marks": marks }),
    );
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(reply.header("content-type"), "application/pdf");
    assert_eq!(tags(&reply.body), tags(&lease.body));
    // Every mark is an artifact, outside the tag tree: one on page 1, two on page 2.
    let marked = lopdf::Document::load_mem(&reply.body).expect("a PDF");
    for (number, page) in marked.get_pages() {
        let last = *marked.get_page_contents(page).last().expect("page contents");
        let content = &marked.get_object(last).unwrap().as_stream().unwrap().content;
        let artifacts = String::from_utf8_lossy(content).matches("/Artifact BMC").count();
        assert_eq!(artifacts, if number == 2 { 2 } else { 1 }, "page {number}");
    }

    let signed = STANDARD.encode(include_bytes!("../../../web/blog/samples/signed-invoice.pdf"));
    let refused =
        server.post("/v1/overlay", &json!({ "version": 1, "pdf": signed, "marks": marks }));
    assert_eq!(refused.status, 422);
    assert_eq!(refused.json()["code"], "invalid_document");
    assert_eq!(refused.json()["detail"], "Overlays require unsigned PDFs");

    let outside = json!([{ "pages": [3], "width": 10, "height": 10, "content": node("text", json!({}), vec![json!("A")]) }]);
    let missing = server.post(
        "/v1/overlay",
        &json!({ "version": 1, "pdf": STANDARD.encode(&lease.body), "marks": outside }),
    );
    assert_eq!(missing.status, 422);
    assert_eq!(missing.json()["detail"], "Invalid mark: the PDF has no page 3 at /marks/0/pages");
}

#[test]
fn html_print_options_keep_original_page_numbers_in_a_range() {
    let server = Server::start(&[]);
    let mut request = json!({
        "html": "<title>Memo</title><style>@page {size:A5}p{break-before:page}</style><p>Alpha</p><p>Bravo</p><p>Charlie</p>",
        "options": {
            "format": "letter", "landscape": true, "scale": 0.9,
            "margin": {"top": "1in", "bottom": "25.4mm", "left": 48, "right": "0.5in"},
            "pageRanges": "2", "printBackground": true, "preferCSSPageSize": false,
            "displayHeaderFooter": true,
            "footerTemplate": "<div style='display:flex;font-size:10px'><span class='title'></span><span>Center</span><span>Page <b class='pageNumber'></b> of <b class='totalPages'></b></span></div>"
        }
    });
    let report = server.post("/v1/check", &request).json();
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["pageCount"], 1);
    assert_eq!(report["pages"][0]["width"], 792.0);
    let reply = server.post("/v1/html", &request);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    let pdf = lopdf::Document::load_mem(&reply.body).unwrap();
    assert_eq!(pdf.get_pages().len(), 1);
    let text = pdf.extract_text(&[1]).unwrap();
    for expected in ["Memo", "Center", "Page 2 of 3", "Bravo"] {
        assert!(text.contains(expected), "{text}");
    }
    assert!(!text.contains("Alpha") && !text.contains("Charlie"));
    request["options"]["preferCSSPageSize"] = json!(true);
    let report = server.post("/v1/check", &request).json();
    assert_eq!(report["pages"][0]["width"], 419.5);
    request["options"]["scale"] = json!(0);
    assert_eq!(server.post("/v1/html", &request).status, 400);
}

#[test]
fn html_pagination_is_per_request_and_shared_by_check_and_render() {
    let server = Server::start(&[]);
    let html = "<!doctype html><style>@page{size:300pt 200pt;margin:20pt}
        body,p{margin:0;font:10pt/20pt sans-serif}</style>
        <div style='height:120pt'>Before</div><p>One<br>Two<br>Three<br>Four</p>
        <div style='height:100pt;break-inside:avoid'>After</div>";
    let mut body = json!({"version":1, "html":html});
    for (mode, count) in
        [(None, 3), (Some("chromium"), 2), (Some("smart"), 3), (Some("chromium"), 2)]
    {
        if let Some(mode) = mode {
            body["pagination"] = json!(mode);
        }
        let report = server.post("/v1/check", &body).json();
        assert_eq!(report["ok"], true, "{report}");
        assert_eq!(report["pageCount"], count, "{report}");
        let response = server.post("/v1/html", &body);
        assert_eq!(response.status, 200);
        let pdf = lopdf::Document::load_mem(&response.body).unwrap();
        assert_eq!(pdf.get_pages().len(), count);
        assert_eq!(pdf.extract_text(&[1]).unwrap().contains("One"), count == 2);
    }
    for bad in [json!("unknown"), json!(false), Value::Null] {
        body["pagination"] = bad;
        let response = server.post("/v1/html", &body);
        assert_eq!(response.status, 400);
        assert!(String::from_utf8_lossy(&response.body).contains("invalid_request"));
        let report = server.post("/v1/check", &body).json();
        assert_eq!(report["ok"], false);
        assert_eq!(report["diagnostics"][0]["message"], "Invalid pagination");
    }
}

#[test]
fn html_prints_values_by_default_and_disambiguates_fillable_names() {
    let server = Server::start(&[]);
    let html = "<input name=x value=Apricot><input name=x value=Pear>
                <input type=radio name=r><input type=radio name=r checked>";
    let mut body = json!({"version": 1, "html": html});
    let response = server.post("/v1/html", &body);
    assert_eq!(response.status, 200, "{}", String::from_utf8_lossy(&response.body));
    let pdf = lopdf::Document::load_mem(&response.body).unwrap();
    assert!(!pdf.catalog().unwrap().has(b"AcroForm"));
    let text = pdf.extract_text(&[1]).unwrap();
    assert!(text.contains("Apricot") && text.contains("Pear"), "{text}");
    body["forms"] = json!("static");
    assert_eq!(response.body, server.post("/v1/html", &body).body);
    body["forms"] = json!("fillable");
    let report = server.post("/v1/check", &body).json();
    assert_eq!(report["ok"], true, "{report}");
    assert!(
        report["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| { d["code"] == "duplicate_field_name" && d["severity"] == "warning" })
    );
    let response = server.post("/v1/html", &body);
    assert_eq!(response.status, 200);
    let pdf = lopdf::Document::load_mem(&response.body).unwrap();
    assert!(pdf.catalog().unwrap().has(b"AcroForm"));
    body["forms"] = json!("other");
    assert_eq!(server.post("/v1/html", &body).status, 400);
}

#[test]
fn html_returns_real_interactive_form_fields() {
    let server = Server::start(&[]);
    let html = include_str!("../../../examples/forms/intake.html");
    let reply =
        server.post("/v1/html", &json!({ "version": 1, "html": html, "forms": "fillable" }));
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    let pdf = lopdf::Document::load_mem(&reply.body).expect("a PDF");
    let resolve = |value| pdf.dereference(value).unwrap().1.as_dict().unwrap();
    let acro = resolve(pdf.catalog().unwrap().get(b"AcroForm").unwrap());
    let fields = acro.get(b"Fields").unwrap().as_array().unwrap();
    let fields: std::collections::HashMap<_, _> = fields
        .iter()
        .map(|value| {
            let field = resolve(value);
            let name = lopdf::decode_text_string(field.get(b"T").unwrap()).unwrap();
            (name, field)
        })
        .collect();
    let flags = |name: &str| fields[name].get(b"Ff").unwrap().as_i64().unwrap();
    let value = |name: &str| fields[name].get(b"V").unwrap();
    assert_eq!(fields.len(), 7);
    assert_eq!(lopdf::decode_text_string(value("applicant")).unwrap(), "José García");
    assert_eq!(lopdf::decode_text_string(value("notes")).unwrap(), "Primera línea\nSegunda línea");
    assert_ne!(flags("applicant") & 2, 0);
    assert_ne!(flags("notes") & (1 << 12), 0);
    assert_eq!(value("consent").as_name().unwrap(), b"Off");
    assert_eq!(value("contact").as_name().unwrap(), b"email");
    assert_ne!(flags("contact") & (1 << 15), 0);
    let kids = fields["contact"].get(b"Kids").unwrap().as_array().unwrap();
    assert_eq!(kids.len(), 2);
    assert_eq!(resolve(&kids[1]).get(b"AS").unwrap().as_name().unwrap(), b"Off");
    assert_eq!(lopdf::decode_text_string(value("language")).unwrap(), "es");
    assert_ne!(flags("language") & (1 << 17), 0);
    assert_eq!(value("services").as_array().unwrap().len(), 2);
    assert_ne!(flags("services") & (1 << 21), 0);
    assert_eq!(fields["approval"].get(b"FT").unwrap().as_name().unwrap(), b"Sig");
    assert!(!fields["approval"].has(b"V"));
    assert_eq!(pdf.version, "2.0");
    let first_page = pdf.get_dictionary(pdf.get_pages()[&1]).unwrap();
    assert_eq!(first_page.get(b"Tabs").unwrap().as_name().unwrap(), b"A");

    let limits = pressjet_engine::Limits::default();
    let edits = json!({ "version": 1, "values": {
        "applicant": "Ana Pérez", "consent": true, "contact": "phone",
        "language": "en", "services": ["school"]
    }});
    let updated = pressjet_engine::import_form_values(&reply.body, &edits, &limits).unwrap();
    let values = pressjet_engine::export_form_values(&updated, &limits).unwrap();
    for (name, value) in edits["values"].as_object().unwrap() {
        assert_eq!(&values["values"][name], value);
    }
    let flattened = pressjet_engine::flatten_form(&updated, &limits).unwrap();
    assert_eq!(
        pressjet_engine::export_form_values(&flattened, &limits).unwrap()["values"],
        json!({})
    );
    let flattened = lopdf::Document::load_mem(&flattened).unwrap();
    let page = flattened.get_pages()[&1];
    assert!(!flattened.get_dictionary(page).unwrap().has(b"Annots"));
    assert!(flattened.get_page_contents(page).len() > 1);

    let signed = include_bytes!("../../../web/blog/samples/signed-invoice.pdf");
    assert_eq!(
        pressjet_engine::import_form_values(signed, &edits, &limits),
        Err(pressjet_engine::FormError::ProtectedPdf)
    );
    assert_eq!(
        pressjet_engine::flatten_form(signed, &limits),
        Err(pressjet_engine::FormError::ProtectedPdf)
    );
}

fn layout(text: &str) -> Value {
    let page = node(
        "page",
        json!({ "size": "LETTER", "style": { "fontFamily": "Archivo", "padding": 32 } }),
        vec![
            node("text", json!({}), vec![json!(text)]),
            node(
                "text",
                json!({ "fixed": true, "pageNumberText": "Page {pageNumber} of {totalPages}" }),
                vec![],
            ),
        ],
    );

    node("document", json!({ "title": "Fixture" }), vec![page])
}

fn generate_body(text: &str) -> Value {
    json!({ "version": 1, "layout": layout(text) })
}

fn slow(label: &str, pages: usize) -> Value {
    let views = (0..pages)
        .map(|_| {
            node(
                "view",
                json!({ "style": { "height": 700 } }),
                vec![node("text", json!({}), vec![json!(label)])],
            )
        })
        .collect();
    let page = node("page", json!({ "size": "LETTER", "style": { "padding": 32 } }), views);

    json!({ "version": 1, "layout": node("document", json!({}), vec![page]), "options": { "scale": 4 } })
}

#[test]
fn renders_and_describes_every_refusal() {
    let server = Server::start(&[]);
    let health = server.request("GET", "/health", None, &[]).json();

    assert_eq!(health["status"], "ok");
    assert!(health.get("workers").is_none(), "health reveals nothing about load");

    let info = server.request("GET", "/v1/info", None, &[]).json();

    assert_eq!(info["protocolVersion"], 1);
    assert_eq!(info["limits"]["maxPages"], 8);
    assert!(
        info["operations"]
            .as_array()
            .is_some_and(|operations| !operations.contains(&json!("sign")))
    );

    // HTML compiles to the native tree in the workers; only the reference service needs a socket.
    assert!(info["operations"].as_array().unwrap().contains(&json!("html")));
    let native = server.post("/v1/html", &json!({"version":1, "html":"<p>Invoice</p>"}));
    assert_eq!(native.status, 200);
    assert!(native.body.starts_with(b"%PDF-"));
    let refused =
        server.post("/v1/html", &json!({"version":1, "html":"<p><img src='logo.png'></p>"}));
    assert_eq!(refused.json()["code"], "invalid_document");
    let disabled = server
        .post("/v1/html", &json!({"version":1, "html":"<p>Invoice</p>", "engine":"reference"}));
    assert_eq!(disabled.status, 501);
    assert_eq!(disabled.json()["code"], "html_not_configured");

    assert!(info["operations"].as_array().unwrap().contains(&json!("check")));

    // A layout report answers 200 whether or not the document can be rendered.
    let sound = server.post("/v1/check", &json!({ "version": 1, "layout": layout("Readable") }));

    assert_eq!((sound.status, sound.header("content-type")), (200, "application/json"));
    assert_eq!(
        (sound.json()["ok"].clone(), sound.json()["pageCount"].clone()),
        (json!(true), json!(1))
    );

    let unsound = server.post(
        "/v1/check",
        &json!({ "version": 1, "layout": node("document", json!({ "landscape": true }), vec![]) }),
    );
    let report = unsound.json();

    assert_eq!((unsound.status, report["ok"].clone()), (200, json!(false)));
    assert_eq!(report["diagnostics"][0]["code"], "invalid_document");
    assert_eq!(report["diagnostics"][0]["pointer"], "/properties");
    assert_eq!(server.post("/v1/check", &json!({ "layout": layout("x") })).status, 400);

    // A preview carries the document and one image per page.
    let preview = server.post(
        "/v1/preview",
        &json!({ "version": 1, "layout": layout("Readable envío 123"), "options": { "scale": 1 } }),
    );
    let result = preview.json();

    assert_eq!(
        (preview.status, preview.header("content-type"), preview.header("cache-control")),
        (200, "application/json", "private, no-store")
    );
    assert_eq!(result["totalPages"], 1);
    assert_eq!(
        (result["pages"][0]["width"].as_u64(), result["pages"][0]["height"].as_u64()),
        (Some(612), Some(792))
    );
    assert!(result["pdfBase64"].as_str().is_some_and(|pdf| pdf.starts_with("JVBERi0")));
    assert_eq!(preview.header("x-request-id").len(), 24);

    // Identical concurrent work renders once, and its bytes answer the next identical request.
    let before = server.metric("pressjet_jobs_completed_total");
    let body = generate_body("Deduplicated output");

    let (first, second) = thread::scope(|scope| {
        let first = scope.spawn(|| server.post("/v1/generate", &body));
        let second = scope.spawn(|| server.post("/v1/generate", &body));

        (first.join().expect("a reply"), second.join().expect("a reply"))
    });

    assert_eq!((first.status, first.header("content-type")), (200, "application/pdf"));
    assert!(first.body.starts_with(b"%PDF-"));
    assert_eq!(first.body, second.body);
    assert_eq!(server.post("/v1/generate", &body).body, first.body);
    assert_eq!(server.metric("pressjet_jobs_completed_total") - before, 1.0);
    assert!(server.metric("pressjet_cache_hits_total") > 0.0);
    assert!(server.metric("pressjet_requests_total{operation=\"generate\",status=\"200\"}") >= 3.0);

    // Every refusal is a problem document with a stable code.
    let code = |reply: &Reply| {
        (reply.status, reply.json()["code"].as_str().unwrap_or_default().to_owned())
    };
    let authorization = format!("Bearer {KEY}");
    let authorized =
        [("authorization", authorization.as_str()), ("content-type", "application/json")];

    let missing = server.request("POST", "/v1/generate", Some(b"{}"), &[]);

    assert_eq!(code(&missing), (401, "unauthorized".into()));
    assert_eq!(missing.header("content-type"), "application/problem+json");
    assert!(missing.header("www-authenticate").starts_with("Bearer"));
    assert_eq!(
        code(&server.post_as("wrong", "/v1/generate", &json!({}), &[])),
        (401, "unauthorized".into())
    );
    assert_eq!(
        code(&server.request("GET", "/v1/generate", None, &authorized)),
        (405, "method_not_allowed".into())
    );
    assert_eq!(
        code(&server.request("POST", "/v1/unknown", Some(b"{}"), &authorized)),
        (404, "not_found".into())
    );
    assert_eq!(
        code(&server.request(
            "POST",
            "/v1/generate",
            Some(b"{}"),
            &[("authorization", authorization.as_str()), ("content-type", "text/plain")]
        )),
        (415, "unsupported_media_type".into())
    );
    assert_eq!(code(&server.post("/v1/sign", &json!({}))), (501, "signing_not_configured".into()));
    assert_eq!(server.request("GET", "/metrics", None, &[]).status, 401);

    let unknown_field =
        server.post("/v1/generate", &json!({ "version": 1, "layout": layout("x"), "script": 1 }));

    assert_eq!(code(&unknown_field), (400, "invalid_request".into()));
    assert_eq!(unknown_field.json()["detail"], "Unknown request field \"script\"");
    assert_eq!(
        code(&server.post("/v1/generate", &json!({ "version": 2 }))),
        (400, "invalid_request".into())
    );
    assert_eq!(
        code(&server.request("POST", "/v1/generate", Some(b"not json"), &authorized)),
        (400, "invalid_request".into())
    );

    let mut bad_font = layout("x");

    bad_font["children"][0]["children"][0]["properties"]["style"] =
        json!({ "fontFamily": "Comic Sans" });

    let refused = server.post("/v1/generate", &json!({ "version": 1, "layout": bad_font }));

    assert_eq!(code(&refused), (422, "invalid_document".into()));
    assert_eq!(
        refused.json()["detail"],
        "Invalid visual layout: unknown font family at /children/0/children/0/properties/style/fontFamily"
    );
    assert_eq!(refused.json()["requestId"], refused.header("x-request-id"));

    let pages = (0..9).map(|_| node("page", json!({}), vec![])).collect();
    let too_long = server.post(
        "/v1/generate",
        &json!({ "version": 1, "layout": node("document", json!({}), pages) }),
    );

    assert_eq!(code(&too_long), (422, "limit_exceeded".into()));

    // A caller's request id is echoed; an unsafe one is replaced.
    let traced = server.post_as(
        KEY,
        "/v1/generate",
        &generate_body("traced"),
        &[("x-request-id", "trace-42")],
    );

    assert_eq!(traced.header("x-request-id"), "trace-42");
    assert_ne!(
        server
            .post_as(KEY, "/v1/generate", &generate_body("t"), &[("x-request-id", "a b")])
            .header("x-request-id"),
        "a b"
    );

    // An oversized body is refused before a worker sees it.
    let count = server.metric("pressjet_jobs_completed_total");
    let oversized = "x".repeat(MAXIMUM_REQUEST_BYTES + 1);

    assert_eq!(
        code(&server.request("POST", "/v1/generate", Some(oversized.as_bytes()), &authorized)),
        (413, "payload_too_large".into())
    );
    assert_eq!(server.metric("pressjet_jobs_completed_total"), count);
}

/// Runs `pressjet keys new` and returns the secret and the key-file entry it printed.
#[cfg(target_os = "linux")]
#[test]
fn worker_refuses_to_start_when_it_cannot_install_its_memory_limit() {
    let result = Command::new("sh")
        .args(["-ec", r#"ulimit -d 65536; exec "$1" worker 128"#, "test", BINARY])
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(result.code(), Some(1));
    let invalid =
        Command::new(BINARY).args(["worker", "invalid"]).stdin(Stdio::null()).status().unwrap();
    assert_eq!(invalid.code(), Some(2));
}

#[test]
fn refuses_a_browser_key_as_the_single_server_secret() {
    let output = Command::new(BINARY)
        .env_clear()
        .env("PRESSJET_API_KEY", format!("pj_pk_{}", "x".repeat(32)))
        .arg("serve")
        .env("PRESSJET_MAX_REQUEST_BYTES", "invalid")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("server secret"));
}

fn new_key(arguments: &[&str]) -> (String, Value) {
    let output =
        Command::new(BINARY).args(["keys", "new"]).args(arguments).output().expect("keys new runs");
    let text = String::from_utf8(output.stdout).expect("text");
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let secret = lines.iter().find(|line| line.starts_with("pj_")).expect("a secret").to_string();
    let entry = lines.iter().find(|line| line.starts_with('{')).expect("an entry");

    (secret, serde_json::from_str(entry).expect("an entry object"))
}

#[test]
fn keys_from_a_file_carry_origins_operations_and_rate_limits() {
    let directory = std::env::temp_dir().join(format!("pressjet-keys-{}", std::process::id()));

    std::fs::create_dir_all(&directory).expect("a directory");

    let file = directory.join("keys.json");
    let (backend, mut backend_entry) = new_key(&["--id", "backend"]);
    let (browser, mut browser_entry) = new_key(&["--id", "browser", "--publishable"]);
    let (limited, mut limited_entry) = new_key(&["--id", "limited"]);

    backend_entry["operations"] = json!(["generate", "merge"]);
    browser_entry["allowedOrigins"] = json!(["https://app.example.com"]);
    limited_entry["rateLimit"] = json!({ "perMinute": 60, "burst": 2 });

    let write = |entries: Vec<&Value>| {
        std::fs::write(&file, json!({ "keys": entries }).to_string()).expect("the key file");
    };

    write(vec![&backend_entry, &browser_entry, &limited_entry]);

    let server = Server::start(&[("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path"))]);
    let body = generate_body("Keys");
    let code = |reply: &Reply| {
        (reply.status, reply.json()["code"].as_str().unwrap_or_default().to_owned())
    };

    assert_eq!(server.post_as(&backend, "/v1/generate", &body, &[]).status, 200);
    assert_eq!(
        code(&server.post_as(&backend, "/v1/preview", &body, &[])),
        (403, "forbidden".into())
    );

    // A publishable key works only from its origins, and tells the browser so.
    let origin = [("origin", "https://app.example.com")];
    let html = json!({"version": 1, "html": "<p>Invoice</p>"});
    assert_eq!(
        code(&server.post_as(&browser, "/v1/html", &html, &origin)),
        (403, "forbidden".into())
    );
    assert_eq!(
        code(&server.post_as(&browser, "/v1/html", &html, &[])),
        (403, "origin_not_allowed".into())
    );
    let from_browser = server.post_as(&browser, "/v1/generate", &body, &origin);

    assert_eq!(from_browser.status, 200);
    assert_eq!(from_browser.header("access-control-allow-origin"), "https://app.example.com");
    assert!(from_browser.header("access-control-expose-headers").contains("x-request-id"));
    assert_eq!(
        code(&server.post_as(&browser, "/v1/generate", &body, &[])),
        (403, "origin_not_allowed".into())
    );
    assert_eq!(
        code(&server.post_as(
            &browser,
            "/v1/generate",
            &body,
            &[("origin", "https://evil.example.com")]
        )),
        (403, "origin_not_allowed".into())
    );
    assert_eq!(
        code(&server.post_as(&browser, "/v1/merge", &json!({}), &origin)),
        (403, "forbidden".into())
    );

    let preflight = server.request(
        "OPTIONS",
        "/v1/generate",
        None,
        &[("origin", "https://app.example.com"), ("access-control-request-method", "POST")],
    );

    assert_eq!(preflight.status, 204);
    assert!(preflight.header("access-control-allow-headers").contains("authorization"));
    // Every preflight gets the same answer, so it reveals nothing about which origins have keys;
    // the real answer is what grants or withholds access.
    let other = [("origin", "https://evil.example.com")];

    assert_eq!(server.request("OPTIONS", "/v1/generate", None, &other).status, 204);

    // A secret key's origin is not echoed unless the key lists it.
    assert_eq!(
        server
            .post_as(&backend, "/v1/generate", &body, &origin)
            .header("access-control-allow-origin"),
        ""
    );

    // The rate limit spends its burst, then answers 429 with when to retry.
    let first = server.post_as(&limited, "/v1/generate", &body, &[]);

    assert_eq!(
        (first.status, first.header("ratelimit-limit"), first.header("ratelimit-remaining")),
        (200, "2", "1")
    );
    assert_eq!(server.post_as(&limited, "/v1/generate", &body, &[]).status, 200);

    let limited_reply = server.post_as(&limited, "/v1/generate", &body, &[]);

    assert_eq!(code(&limited_reply), (429, "rate_limited".into()));
    assert_eq!(limited_reply.header("retry-after"), "1");
    assert_eq!(
        server.post_as(&backend, "/v1/generate", &body, &[]).status,
        200,
        "other keys are unaffected"
    );

    // Rewriting the file rotates keys without a restart.
    backend_entry["disabled"] = json!(true);
    thread::sleep(Duration::from_millis(1100));
    write(vec![&backend_entry, &browser_entry, &limited_entry]);

    let deadline = Instant::now() + Duration::from_secs(15);

    while server.post_as(&backend, "/v1/generate", &body, &[]).status != 401 {
        assert!(Instant::now() < deadline, "the key file was not reloaded");
        thread::sleep(Duration::from_millis(250));
    }

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn bounds_queued_work_ends_expired_jobs_and_recovers() {
    // Rasterizing eight pages at four times their size takes far longer than this deadline.
    let server = Server::start(&[
        ("PRESSJET_MAX_QUEUE", "1"),
        ("PRESSJET_TIMEOUT_MS", "150"),
        ("PRESSJET_MAX_PIXELS", "24000000"),
    ]);

    let bodies =
        [slow("Expired active work", 8), slow("Expired queued work", 8), slow("Over capacity", 8)];

    let mut statuses: Vec<u16> = thread::scope(|scope| {
        let handles: Vec<_> = bodies
            .iter()
            .enumerate()
            .map(|(index, body)| {
                let server = &server;

                scope.spawn(move || {
                    // Stagger the requests while allowing the scheduler to choose which arrives first.
                    thread::sleep(Duration::from_millis(index as u64 * 15));
                    server.post("/v1/preview", body).status
                })
            })
            .collect();

        handles.into_iter().map(|handle| handle.join().expect("a reply")).collect()
    });

    let refused = statuses.pop();

    assert_eq!(statuses, [504, 504]);
    assert_eq!(refused, Some(503));

    // The worker that ran out of time was replaced, and nothing is left running.
    let recovered = server.post("/v1/generate", &generate_body("Recovered work"));

    assert_eq!(recovered.status, 200);
    assert!(recovered.body.starts_with(b"%PDF-"));
    assert_eq!(
        (server.metric("pressjet_jobs_active"), server.metric("pressjet_jobs_queued")),
        (0.0, 0.0)
    );
}

#[test]
fn refuses_requests_beyond_its_admission_limit() {
    // One worker and a queue of one: the third request in flight is told to come back.
    let server = Server::start(&[("PRESSJET_MAX_QUEUE", "1"), ("PRESSJET_MAX_PIXELS", "24000000")]);
    let bodies = [slow("first", 6), slow("second", 6), slow("third", 6), slow("fourth", 6)];

    let replies: Vec<Reply> = thread::scope(|scope| {
        let handles: Vec<_> = bodies
            .iter()
            .enumerate()
            .map(|(index, body)| {
                let server = &server;

                scope.spawn(move || {
                    thread::sleep(Duration::from_millis(index as u64 * 15));
                    server.post("/v1/preview", body)
                })
            })
            .collect();

        handles.into_iter().map(|handle| handle.join().expect("a reply")).collect()
    });

    let statuses: Vec<u16> = replies.iter().map(|reply| reply.status).collect();

    assert_eq!(statuses, [200, 200, 503, 503]);
    assert_eq!(replies[2].header("retry-after"), "1");
    assert_eq!(replies[2].json()["code"], "server_busy");
}

#[test]
fn refuses_to_start_without_keys_and_renders_on_the_command_line() {
    let status = Command::new(BINARY)
        .env_clear()
        .env("PRESSJET_PORT", "0")
        .stderr(Stdio::null())
        .status()
        .expect("the binary runs");

    assert!(!status.success(), "no keys means no server");

    let short = Command::new(BINARY)
        .env_clear()
        .env("PRESSJET_API_KEY", "short")
        .stderr(Stdio::null())
        .status()
        .expect("the binary runs");

    assert!(!short.success(), "a short key is refused");

    let directory = std::env::temp_dir().join(format!("pressjet-render-{}", std::process::id()));

    std::fs::create_dir_all(&directory).expect("a directory");

    let input = directory.join("document.json");
    let output = directory.join("document.pdf");

    std::fs::write(&input, layout("From the command line").to_string()).expect("the input");

    let rendered = Command::new(BINARY)
        .args(["render", input.to_str().expect("a path"), "-o", output.to_str().expect("a path")])
        .status()
        .expect("render runs");

    assert!(rendered.success());
    assert!(std::fs::read(&output).expect("the output").starts_with(b"%PDF-"));

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn local_render_and_check_share_the_configured_image_budget() {
    use std::io::Write;

    // The two distinct 637 × 900 images fit a 1.2 million pixel budget together.
    let images = [
        include_bytes!("../../../web/assets/samples/invoice-batch-first.jpg").as_slice(),
        include_bytes!("../../../web/assets/samples/invoice-batch-last.jpg").as_slice(),
    ]
    .into_iter()
    .map(|jpeg| {
        let src = format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg));
        node("image", json!({"src": src, "style": {"width": 100}}), vec![])
    })
    .collect();
    let document = node("document", json!({}), vec![node("page", json!({}), images)]).to_string();

    let run = |args: &[&str], pixels: Option<&str>| {
        let mut command = Command::new(BINARY);
        command
            .env_clear()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(pixels) = pixels {
            command.env("PRESSJET_MAX_PIXELS", pixels);
        }
        let mut child = command.spawn().expect("the binary runs");
        child
            .stdin
            .take()
            .expect("standard input")
            .write_all(document.as_bytes())
            .expect("the input");
        child.wait_with_output().expect("the command exits")
    };

    let render = ["render", "-"];
    let check = ["check", "-", "--json"];
    let refused = run(&render, Some("1000000"));
    let error = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(1), "{error}");
    assert!(refused.stdout.is_empty());
    assert!(error.contains("Image pixel budget exceeded"), "{error}");
    assert!(error.contains("PRESSJET_MAX_PIXELS"), "{error}");

    let checked = run(&check, Some("1000000"));
    assert_eq!(checked.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&checked.stdout).expect("the check report");
    assert_eq!(report["diagnostics"][0]["code"], "limit_exceeded");

    for pixels in [None, Some("1200000")] {
        let rendered = run(&render, pixels);
        assert!(rendered.status.success(), "{}", String::from_utf8_lossy(&rendered.stderr));
        assert!(rendered.stdout.starts_with(b"%PDF-"));

        let checked = run(&check, pixels);
        assert!(checked.status.success(), "{}", String::from_utf8_lossy(&checked.stderr));
        let report: Value = serde_json::from_slice(&checked.stdout).expect("the check report");
        assert_eq!(report["ok"], true);
    }

    let invalid = Command::new(BINARY)
        .env_clear()
        .env("PRESSJET_MAX_PIXELS", "200000001")
        .args(check)
        .stdin(Stdio::null())
        .output()
        .expect("check runs");
    assert_eq!(invalid.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("PRESSJET_MAX_PIXELS"));
}

#[test]
fn speaks_plain_http_and_keeps_slow_callers_in_their_lane() {
    use std::io::Write;
    use std::net::TcpStream;

    let server = Server::start(&[
        ("PRESSJET_HEADER_TIMEOUT_MS", "300"),
        ("PRESSJET_MAX_CONCURRENT_PER_KEY", "1"),
        ("PRESSJET_BODY_TIMEOUT_MS", "2000"),
    ]);
    let address = server.origin.trim_start_matches("http://").to_owned();

    // A connection that never finishes its headers is closed at the header deadline.
    let mut idle = TcpStream::connect(&address).expect("a connection");

    idle.write_all(b"POST /v1/generate HTTP/1.1\r\nHost: x\r\n").expect("a partial request");
    idle.set_read_timeout(Some(Duration::from_secs(5))).expect("a timeout");

    let started = Instant::now();
    let mut rest = Vec::new();
    let _ = idle.read_to_end(&mut rest);

    assert!(started.elapsed() < Duration::from_secs(3), "the idle connection was closed");

    // A key with one request in flight is refused a second one; other callers are not affected.
    let mut slow = TcpStream::connect(&address).expect("a connection");

    write!(
        slow,
        "POST /v1/generate HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {KEY}\r\n\
         Content-Type: application/json\r\nContent-Length: 100\r\n\r\n{{"
    )
    .expect("a slow request");
    thread::sleep(Duration::from_millis(200));

    let second = server.post("/v1/generate", &generate_body("second"));

    assert_eq!((second.status, second.json()["code"].as_str()), (429, Some("rate_limited")));
    assert_eq!(second.header("retry-after"), "1");

    // The slow body gives up its slot at the body deadline.
    slow.set_read_timeout(Some(Duration::from_secs(5))).expect("a timeout");

    let mut answer = String::new();
    let _ = slow.read_to_string(&mut answer);

    assert!(answer.starts_with("HTTP/1.1 408"), "{answer}");
    assert_eq!(server.post("/v1/generate", &generate_body("after")).status, 200);

    // Scheme names are case-insensitive, HEAD works where GET does, and /v1/info is read-only.
    let lowercase = format!("bearer {KEY}");
    let headers = [("authorization", lowercase.as_str()), ("content-type", "application/json")];
    let body = generate_body("lowercase").to_string();

    assert_eq!(server.request("POST", "/v1/generate", Some(body.as_bytes()), &headers).status, 200);
    assert_eq!(server.request("HEAD", "/health", None, &[]).status, 200);

    let info = server.request("POST", "/v1/info", Some(b"{}"), &[]);

    assert_eq!((info.status, info.header("allow")), (405, "GET, HEAD, OPTIONS"));
}

#[test]
fn html_translation_shares_the_deadline_and_recovers_from_a_lost_worker() {
    use std::io::Write;
    use std::os::unix::net::UnixListener;

    let path = std::env::temp_dir().join(format!("pj-layout-{}.sock", std::process::id()));
    let listener = UnixListener::bind(&path).unwrap();
    let server = Server::start(&[
        ("PRESSJET_HTML_SOCKET", path.to_str().unwrap()),
        ("PRESSJET_TIMEOUT_MS", "300"),
    ]);
    let worker = thread::spawn(move || {
        // Leave the first handshake pending while accepting the next request.
        let (_pending, _) = listener.accept().unwrap();
        for reply in [&[4, 0, 0, 0, 10, 1][..], &[4, 0, 0, 0, 5, 37, 80, 68, 70, 45]] {
            let (mut socket, _) = listener.accept().unwrap();
            socket.write_all(&[2]).unwrap();
            let mut header = [0; 28];
            socket.read_exact(&mut header).unwrap();
            let length = u32::from_be_bytes(header[24..].try_into().unwrap());
            let mut body = vec![0; length as usize];
            socket.read_exact(&mut body).unwrap();
            socket.write_all(reply).unwrap();
        }
    });

    let body = json!({"version":1, "html":"<p>Invoice</p>", "engine":"reference"});
    assert_eq!(server.post("/v1/html", &body).json()["code"], "render_timeout");
    assert_eq!(server.post("/v1/html", &body).json()["code"], "render_failed");
    assert_eq!(server.post("/v1/html", &body).status, 200);
    worker.join().unwrap();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn signs_verification_codes_and_reads_them_back() {
    let output = Command::new(BINARY).args(["keys", "verification"]).output().expect("keys runs");
    let text = String::from_utf8(output.stdout).expect("text");
    let lines: Vec<&str> =
        text.lines().filter(|line| line.starts_with("  ")).map(str::trim).collect();
    let [seed, public] = lines.as_slice() else { panic!("a seed and a public key: {text}") };
    let server = Server::start(&[("PRESSJET_VERIFICATION_KEY", seed)]);

    assert_eq!(server.request("GET", "/v1/info", None, &[]).json()["verificationKey"], *public);

    // Stamped documents render in the workers, which hold the same key.
    let mut stamped = layout("Lease");

    stamped["properties"]["verification"] = json!({ "id": "OH-2026-0417" });

    let pdf = server.post("/v1/generate", &json!({ "version": 1, "layout": stamped }));

    assert_eq!(pdf.status, 200);
    assert!(pdf.body.starts_with(b"%PDF-"));

    let refused = server.post(
        "/v1/generate",
        &json!({ "version": 1, "layout": { "type": "document", "properties": { "verification": { "id": "" } }, "children": [] } }),
    );

    assert_eq!(refused.json()["code"], "invalid_document");

    // A code names its document by digest; the server compares it with the source it is sent.
    let digest = pressjet_engine::digest(&stamped);
    let code = format!("PJV1:OH-2026-0417:{digest}:2/3");
    let verify = |code: &str, layout: &Value| {
        server.post("/v1/verify", &json!({ "version": 1, "code": code, "layout": layout }))
    };
    let unsigned = verify(&code, &stamped);
    let answer = unsigned.json();

    assert_eq!((unsigned.status, unsigned.header("content-type")), (200, "application/json"));
    assert_eq!(
        (answer["page"].clone(), answer["totalPages"].clone(), answer["documentMatches"].clone()),
        (json!(2), json!(3), json!(true))
    );
    // The server holds a key, so a code without a signature does not hold.
    assert_eq!(
        (answer["valid"].clone(), answer["signature"].clone(), answer["reason"].clone()),
        (json!(false), json!("absent"), json!("unsigned"))
    );
    assert_eq!(verify(&code, &layout("Changed")).json()["documentMatches"], false);

    // A forged signature fails against the server's key.
    let forged = verify(&format!("{code}:{}", "A".repeat(86)), &stamped).json();

    assert_eq!(
        (forged["valid"].clone(), forged["signature"].clone()),
        (json!(false), json!("invalid"))
    );
    assert_eq!(verify("hello", &stamped).json()["valid"], false);
    assert_eq!(server.post("/v1/verify", &json!({ "version": 1 })).status, 422);
    assert_eq!(
        server
            .post("/v1/verify", &json!({ "version": 1, "code": code, "keyScope": "0123" }))
            .status,
        422
    );
}

/// The verification seed of 32 bytes of 7, in base64, so codes signed with it can be pinned.
const FIXED_VERIFICATION_SEED: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";

/// A one-page document with a verification code, whose digest the tests below pin.
fn verified_lease() -> Value {
    json!({ "type": "document",
            "properties": { "title": "Lease", "verification": { "id": "OH-2026-0417" } },
            "children": [{ "type": "page", "properties": {}, "children": [] }] })
}

fn verify_on(server: &Server, code: &str, layout: &Value) -> Value {
    server.post("/v1/verify", &json!({ "version": 1, "code": code, "layout": layout })).json()
}

#[test]
fn an_unsigned_code_is_invalid_when_a_key_is_installed() {
    let server = Server::start(&[("PRESSJET_VERIFICATION_KEY", FIXED_VERIFICATION_SEED)]);
    let lease = verified_lease();
    let digest = pressjet_engine::digest(&lease);

    for code in [
        format!("PJV1:OH-2026-0417:{digest}:1/1"),
        format!("https://verify.example.com/check?id=OH-2026-0417&v=1&d={digest}&p=1/1"),
    ] {
        let answer = verify_on(&server, &code, &lease);

        assert_eq!(
            (answer["valid"].clone(), answer["signature"].clone(), answer["reason"].clone()),
            (json!(false), json!("absent"), json!("unsigned")),
            "{code}: {answer}"
        );
        assert_eq!(answer["documentMatches"], true);
    }
}

#[test]
fn an_unsigned_code_keeps_its_result_without_a_key() {
    let server = Server::start(&[]);
    let lease = verified_lease();
    let digest = pressjet_engine::digest(&lease);
    let code = format!("PJV1:OH-2026-0417:{digest}:1/1");

    assert_eq!(server.request("GET", "/v1/info", None, &[]).json()["verificationKey"], Value::Null);
    assert_eq!(server.post("/v1/generate", &json!({ "version": 1, "layout": lease })).status, 200);

    let answer = verify_on(&server, &code, &lease);

    assert_eq!(
        (answer["valid"].clone(), answer["signature"].clone(), answer["documentMatches"].clone()),
        (json!(true), json!("absent"), json!(true))
    );
    assert_eq!(answer.get("reason"), None);

    let changed = verify_on(&server, &code, &layout("Changed"));

    assert_eq!(
        (changed["valid"].clone(), changed["documentMatches"].clone()),
        (json!(false), json!(false))
    );
}

#[test]
fn a_publishable_key_cannot_obtain_a_signed_code() {
    let directory =
        std::env::temp_dir().join(format!("pressjet-verification-{}", std::process::id()));

    std::fs::create_dir_all(&directory).expect("a directory");

    let file = directory.join("keys.json");
    let (backend, backend_entry) = new_key(&["--id", "backend"]);
    let (browser, mut browser_entry) = new_key(&["--id", "browser", "--publishable"]);

    browser_entry["allowedOrigins"] = json!(["https://app.example.com"]);
    std::fs::write(&file, json!({ "keys": [backend_entry, browser_entry] }).to_string())
        .expect("the key file");

    let signing = Server::start(&[
        ("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path")),
        ("PRESSJET_VERIFICATION_KEY", FIXED_VERIFICATION_SEED),
    ]);
    // A deployment without a key stamps the same code without a signature.
    let unsigned = Server::start(&[]);
    let body = json!({ "version": 1, "layout": verified_lease() });
    let origin = [("origin", "https://app.example.com")];
    let from_browser = signing.post_as(&browser, "/v1/generate", &body, &origin);
    let from_backend = signing.post_as(&backend, "/v1/generate", &body, &[]);
    let without_key = unsigned.post("/v1/generate", &body);

    assert_eq!((from_browser.status, from_backend.status, without_key.status), (200, 200, 200));
    assert!(from_browser.body == without_key.body, "a publishable key got a signed code");
    assert!(from_backend.body != without_key.body, "a secret key's code is signed");

    let preview = signing.post_as(&browser, "/v1/preview", &body, &origin).json();
    let unsigned_preview = unsigned.post("/v1/preview", &body).json();

    assert_eq!(preview["pdf"], unsigned_preview["pdf"]);
    std::fs::remove_dir_all(directory).expect("the directory is removed");
}

#[test]
fn each_key_gets_codes_signed_for_its_own_scope() {
    let (server, first, second) =
        two_keys("verification-scope", &[("PRESSJET_VERIFICATION_KEY", FIXED_VERIFICATION_SEED)]);
    let body = json!({ "version": 1, "layout": verified_lease() });
    let first_pdf = server.post_as(&first, "/v1/generate", &body, &[]);
    let second_pdf = server.post_as(&second, "/v1/generate", &body, &[]);

    assert_eq!((first_pdf.status, second_pdf.status), (200, 200));
    assert!(first_pdf.body != second_pdf.body, "two keys got the same signed code");
    assert_eq!(server.post_as(&first, "/v1/generate", &body, &[]).body, first_pdf.body);
}

#[test]
fn a_scoped_code_verifies_only_for_its_key_scope() {
    let server = Server::start(&[("PRESSJET_VERIFICATION_KEY", FIXED_VERIFICATION_SEED)]);
    let lease = verified_lease();
    // Issued to the harness key: its scope is the first 16 hex digits of the SHA-256 of `KEY`,
    // and the signature covers `PJV1|scope|id|digest|pages`.
    let scope = "34c26e154bab5ff5";
    let signature =
        "znW1n6GsDPVcBSEQsHplYEXjDhPScVDR5Icne-tQfu40HIKB8uR3zx665kw9RKYmO08SguzNjPp29KnI29VFDg";
    let code = format!("PJV1:OH-2026-0417:v47Egz5RnazMXQBn35afvA:1/1:{scope}:{signature}");
    let ask = |key_scope: &str| {
        server
            .post("/v1/verify", &json!({ "version": 1, "code": code, "keyScope": key_scope }))
            .json()
    };
    let answer = verify_on(&server, &code, &lease);

    assert_eq!(
        (answer["valid"].clone(), answer["signature"].clone(), answer["keyScope"].clone()),
        (json!(true), json!("valid"), json!(scope))
    );
    assert_eq!(ask(scope)["valid"], true);
    assert_eq!(
        (ask("0000000000000000")["valid"].clone(), ask("0000000000000000")["reason"].clone()),
        (json!(false), json!("scope"))
    );

    // The scope is part of what is signed.
    let moved = verify_on(&server, &code.replace(scope, "0000000000000000"), &lease);

    assert_eq!(
        (moved["valid"].clone(), moved["signature"].clone()),
        (json!(false), json!("invalid"))
    );

    // The same signature cannot be presented as a code without a scope field.
    let digest = "v47Egz5RnazMXQBn35afvA";

    for shape in [
        format!("PJV1:{scope}|OH-2026-0417:{digest}:1/1:{signature}"),
        format!("PJV1:{scope}:OH-2026-0417|{digest}:1/1:{signature}"),
        format!("https://v.example/c?id={scope}|OH-2026-0417&v=1&d={digest}&p=1/1&s={signature}"),
        format!("https://v.example/c?id={scope}&v=1&d=OH-2026-0417|{digest}&p=1/1&s={signature}"),
    ] {
        let answer = server.post("/v1/verify", &json!({ "version": 1, "code": shape })).json();

        assert_eq!(
            (answer["valid"].clone(), answer.get("legacy")),
            (json!(false), None),
            "{shape}"
        );
    }
}

#[test]
fn existing_signed_codes_still_verify() {
    let server = Server::start(&[("PRESSJET_VERIFICATION_KEY", FIXED_VERIFICATION_SEED)]);
    let lease = verified_lease();
    // Printed before codes named a key scope: the signature covers `PJV1|id|digest|pages`.
    let digest = "v47Egz5RnazMXQBn35afvA";
    let signature =
        "dnOKCdUI8cRuSNxG7UPWS7YCmX3-bjJdWhmbpiCPcJo4iO7FhclvGWuVwcmDzQpVFAIef3Qrtf-jMtAe3vndBg";

    assert_eq!(pressjet_engine::digest(&lease), digest);

    for code in [
        format!("PJV1:OH-2026-0417:{digest}:1/1:{signature}"),
        format!(
            "https://verify.example.com/check?id=OH-2026-0417&v=1&d={digest}&p=1/1&s={signature}"
        ),
    ] {
        let answer = verify_on(&server, &code, &lease);

        assert_eq!(
            (answer["valid"].clone(), answer["signature"].clone(), answer["legacy"].clone()),
            (json!(true), json!("valid"), json!(true)),
            "{code}: {answer}"
        );
        assert_eq!(answer["documentMatches"], true);
    }

    // The same signature does not hold for another page count.
    let forged = format!("PJV1:OH-2026-0417:{digest}:1/2:{signature}");

    assert_eq!(verify_on(&server, &forged, &lease)["signature"], "invalid");
}

const MIB: usize = 1024 * 1024;

/// A merge request whose answer is about `copies` × 2 MiB: merging copies page content streams
/// as they are, so the answer is as large as the documents sent.
fn large_merge(label: &str, copies: usize) -> Vec<u8> {
    let pdf = STANDARD.encode(large_pdf(label, 2 * MIB, 200));

    json!({ "version": 1, "pdfs": vec![pdf; copies] }).to_string().into_bytes()
}

/// A one-page PDF `width` points wide whose content stream is `size` bytes, mostly blank.
fn large_pdf(label: &str, size: usize, width: i64) -> Vec<u8> {
    use lopdf::{Document, Object, Stream, dictionary};

    let mut document = Document::with_version("1.7");
    let pages_id = document.new_object_id();
    let mut content = format!("% {label}\n").into_bytes();

    content.resize(size, b' ');

    let content_id = document.add_object(Stream::new(dictionary! {}, content));
    let page_id = document.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), width.into(), 300.into()],
        "Resources" => dictionary! {},
        "Contents" => content_id,
    });

    document.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        }),
    );

    let catalog_id = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });

    document.trailer.set("Root", catalog_id);

    let mut bytes = Vec::new();

    document.save_to(&mut bytes).expect("a PDF");
    bytes
}

/// A request on a connection of its own, for tests that choose how fast the answer is read.
struct Raw {
    stream: std::net::TcpStream,
    status: u16,
    headers: Vec<(String, String)>,
}

impl Raw {
    /// Sends the request and reads only the status line and headers of the answer.
    fn send(server: &Server, path: &str, body: &[u8]) -> Raw {
        Raw::send_as(server, KEY, path, body)
    }

    fn send_as(server: &Server, key: &str, path: &str, body: &[u8]) -> Raw {
        let address = server.origin.trim_start_matches("http://");

        Raw::send_on(std::net::TcpStream::connect(address).expect("a connection"), key, path, body)
    }

    /// Sends the request on a connection the caller opened.
    fn send_on(mut stream: std::net::TcpStream, key: &str, path: &str, body: &[u8]) -> Raw {
        use std::io::Write;

        write!(
            stream,
            "POST {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {key}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .expect("a request head");
        stream.write_all(body).expect("a request body");

        Self::receive(stream)
    }

    fn receive(mut stream: std::net::TcpStream) -> Raw {
        stream.set_read_timeout(Some(Duration::from_secs(60))).expect("a timeout");

        // One byte at a time, so nothing of the body is taken off the connection.
        let mut head = Vec::new();
        let mut byte = [0u8];

        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).expect("a response head");
            head.push(byte[0]);
        }

        let head = String::from_utf8(head).expect("a text head");
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .and_then(|line| line.split(' ').nth(1))
            .and_then(|code| code.parse().ok())
            .expect("a status");
        let headers = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
            .collect();

        Raw { stream, status, headers }
    }

    fn header(&self, name: &str) -> &str {
        self.headers.iter().find(|(key, _)| key == name).map_or("", |(_, value)| value.as_str())
    }

    fn length(&self) -> usize {
        self.header("content-length").parse().expect("a content length")
    }

    /// Reads at most `limit` bytes of the body, stopping early if the server closes.
    fn read(&mut self, limit: usize) -> Vec<u8> {
        let mut body = vec![0; limit];
        let mut filled = 0;

        while filled < limit {
            match self.stream.read(&mut body[filled..]) {
                Ok(0) | Err(_) => break,
                Ok(read) => filled += read,
            }
        }

        body.truncate(filled);
        body
    }

    /// Reads the rest of the body as fast as it arrives.
    fn finish(&mut self, already: usize) -> usize {
        already + self.read(self.length() - already).len()
    }
}

#[test]
fn admission_is_held_until_the_body_is_read() {
    let server = Server::start(&[
        ("PRESSJET_MAX_CONCURRENT_PER_KEY", "1"),
        ("PRESSJET_MAX_REQUEST_BYTES", "33554432"),
    ]);

    // Sixteen MiB is far more than the connection's buffers hold for a client reading nothing.
    let mut held = Raw::send(&server, "/v1/merge", &large_merge("held", 8));

    assert_eq!(held.status, 200);
    assert_eq!(held.length() / MIB, 16);
    thread::sleep(Duration::from_millis(500));

    // The key's one request is still being written, so it is still in progress.
    assert_eq!(server.metric("pressjet_requests_admitted"), 1.0);

    let invoice = json!({
        "version": 1,
        "html": format!("<h1>Invoice</h1><!--{}-->", " ".repeat(1_500_000)),
    });
    let second = server.post("/v1/html", &invoice);

    assert_eq!((second.status, second.json()["code"].as_str()), (429, Some("rate_limited")));
    assert_eq!(second.header("retry-after"), "1");

    // A client waiting for 100 Continue gets the final refusal before it uploads the invoice.
    use std::io::Write;
    let mut waiting =
        std::net::TcpStream::connect(server.origin.trim_start_matches("http://")).unwrap();
    write!(
        waiting,
        "POST /v1/html HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {KEY}\r\n\
         Content-Type: application/json\r\nExpect: 100-continue\r\nContent-Length: {}\r\n\r\n",
        invoice.to_string().len()
    )
    .unwrap();
    let mut refused = Raw::receive(waiting);
    assert_eq!(refused.status, 429);
    assert_eq!(refused.header("retry-after"), "1");
    let refusal = refused.read(refused.length());
    assert_eq!(serde_json::from_slice::<Value>(&refusal).unwrap()["code"], "rate_limited");

    // Once the client has the whole answer the key is free again.
    assert_eq!(held.finish(0), held.length());

    let deadline = Instant::now() + Duration::from_secs(10);

    while server.metric("pressjet_requests_admitted") != 0.0 {
        assert!(Instant::now() < deadline, "the admission was released");
        thread::sleep(Duration::from_millis(20));
    }

    assert_eq!(server.post("/v1/generate", &generate_body("after")).status, 200);
}

#[test]
fn oversized_render_uploads_receive_413() {
    use std::io::Write;

    let server = Server::start(&[("PRESSJET_MAX_REQUEST_BYTES", "524288")]);
    let count = server.metric("pressjet_jobs_completed_total");
    let request = |content_type: &str, framing: &str| {
        let mut stream =
            std::net::TcpStream::connect(server.origin.trim_start_matches("http://")).unwrap();
        stream.set_nodelay(true).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
        write!(
            stream,
            "POST /v1/html HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {KEY}\r\n\
             Content-Type: {content_type}\r\n{framing}\r\n\r\n",
        )
        .unwrap();
        stream
    };
    let assert_refused = |stream| {
        let mut reply = Raw::receive(stream);
        assert_eq!(reply.status, 413);
        let body = reply.read(reply.length());
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["code"], "payload_too_large");
    };

    let payload = vec![b'x'; 1_500_000];
    let mut multipart =
        b"--part\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n".to_vec();
    multipart.extend_from_slice(&payload);
    multipart.extend_from_slice(b"\r\n--part--\r\n");
    for (content_type, body, chunked, expect_continue) in [
        ("application/json", payload.as_slice(), false, false),
        ("application/json", payload.as_slice(), true, false),
        ("application/json", payload.as_slice(), true, true),
        ("multipart/form-data; boundary=part", multipart.as_slice(), false, false),
    ] {
        let mut framing = if chunked {
            "Transfer-Encoding: chunked".to_owned()
        } else {
            format!("Content-Length: {}", body.len())
        };
        if expect_continue {
            framing.push_str("\r\nExpect: 100-continue");
        }
        let mut stream = request(content_type, &framing);
        if expect_continue {
            let interim = Raw::receive(stream);
            assert_eq!(interim.status, 100);
            stream = interim.stream;
        }
        // Send in pieces so the server reaches the limit while the rest is still in flight.
        for part in body.chunks(16 * 1024) {
            if chunked {
                write!(stream, "{:x}\r\n", part.len()).unwrap();
            }
            stream.write_all(part).expect("the client can finish sending");
            if chunked {
                stream.write_all(b"\r\n").unwrap();
            }
            thread::sleep(Duration::from_millis(1));
        }
        if chunked {
            stream.write_all(b"0\r\n\r\n").unwrap();
        }
        assert_refused(stream);
    }
    assert_refused(request(
        "application/json",
        &format!("Content-Length: {}\r\nExpect: 100-continue", payload.len()),
    ));
    assert_eq!(server.metric("pressjet_jobs_completed_total"), count);
}

#[test]
fn inflight_response_bytes_are_bounded() {
    let budget = (20 * MIB).to_string();
    let (server, one, other) = two_keys(
        "budget",
        &[
            ("PRESSJET_MAX_REQUEST_BYTES", "33554432"),
            ("PRESSJET_MAX_RESPONSE_BYTES", &budget),
            ("PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES", &budget),
            ("PRESSJET_TIMEOUT_MS", "5000"),
        ],
    );

    // The first answer takes most of the budget while its client reads nothing.
    let mut first = Raw::send_as(&server, &one, "/v1/merge", &large_merge("first", 8));

    assert_eq!(first.status, 200);

    // Another key's answer waits for room until its deadline, then is told to come back.
    let started = Instant::now();
    let mut second = Raw::send_as(&server, &other, "/v1/merge", &large_merge("second", 8));
    let waited = started.elapsed();
    let answer = second.read(second.length());

    assert_eq!(second.status, 503, "the second answer was refused");
    assert_eq!(serde_json::from_slice::<Value>(&answer).expect("a problem")["code"], "server_busy");
    assert_eq!(second.header("retry-after"), "1");
    assert!(waited >= Duration::from_secs(2), "the second answer waited: {waited:?}");

    // When the first client has its answer, the budget is free for the next one.
    assert_eq!(first.finish(0), first.length());

    let mut third = Raw::send_as(&server, &other, "/v1/merge", &large_merge("third", 8));

    assert_eq!(third.status, 200);
    assert_eq!(third.finish(0), third.length());
}

/// Answers closed because their client fell below the minimum rate.
const RATE_CUTS: &str = "pressjet_responses_cut_total{reason=\"rate\"}";

/// A connection whose receive buffer is held at 64 KiB, so how fast the server can write depends
/// on how fast the client reads rather than on a buffer the system grows on its own.
fn small_window(server: &Server) -> std::net::TcpStream {
    let target: std::net::SocketAddr =
        server.origin.trim_start_matches("http://").parse().expect("an address");
    let runtime =
        tokio::runtime::Builder::new_current_thread().enable_io().build().expect("a runtime");

    runtime.block_on(async {
        let socket = tokio::net::TcpSocket::new_v4().expect("a socket");

        socket.set_recv_buffer_size(64 * 1024).expect("a receive buffer size");

        let stream = socket.connect(target).await.expect("a connection").into_std().expect("std");

        stream.set_nonblocking(false).expect("a blocking stream");
        stream
    })
}

#[test]
fn a_compliant_slow_reader_gets_the_whole_answer() {
    const MINIMUM_RATE: usize = 256 * 1024;

    let server = Server::start(&[
        ("PRESSJET_MAX_REQUEST_BYTES", "33554432"),
        ("PRESSJET_MIN_WRITE_BYTES_PER_SECOND", &MINIMUM_RATE.to_string()),
    ]);

    // Sixteen MiB: more than the client reads below plus the server's send buffer, which the
    // system lets grow to 4 MiB, and the client's 128 KiB receive buffer, so the server is still
    // writing when the reading stops.
    let mut slow =
        Raw::send_on(small_window(&server), KEY, "/v1/merge", &large_merge("compliant", 8));

    assert_eq!(slow.status, 200);

    // About 400 KiB a second, half again the rate this server asks for, for 25 seconds: past
    // the rate checks at the end of the second ten-second window.
    let started = Instant::now();
    let mut received = 0;

    while started.elapsed() < Duration::from_secs(25) {
        let read = slow.read(32 * 1024).len();

        assert!(read > 0, "the answer stopped at {received} of {}", slow.length());
        received += read;
        thread::sleep(Duration::from_millis(80));
    }

    let rate = received as f64 / started.elapsed().as_secs_f64();

    assert!(rate >= 1.25 * MINIMUM_RATE as f64, "the client read {rate:.0} bytes a second");

    // The request stays admitted until its last bytes are handed to the connection, so the
    // server was still writing across both checks.
    assert_eq!(server.metric("pressjet_requests_admitted"), 1.0, "the answer is still being sent");

    // The rest arrives in full, and no answer was cut.
    assert_eq!(slow.finish(received), slow.length());
    assert_eq!(server.metric(RATE_CUTS), 0.0);
}

#[test]
fn a_reader_below_the_minimum_rate_is_disconnected() {
    let server = Server::start(&[
        ("PRESSJET_MAX_REQUEST_BYTES", "33554432"),
        ("PRESSJET_MIN_WRITE_BYTES_PER_SECOND", "1048576"),
    ]);
    let mut slow = Raw::send_on(small_window(&server), KEY, "/v1/merge", &large_merge("slow", 8));

    assert_eq!(slow.status, 200);

    // A quarter of the one MiB a second this server asks for. The client keeps taking bytes, so
    // every part of the answer is handed over well within a window; only the rate over the
    // whole answer ends it, at the check after 20 or 30 seconds. Sixteen MiB is more than
    // 35 seconds of reading plus the server's send buffer (at most 4 MiB).
    let started = Instant::now();
    let mut received = 0;

    while started.elapsed() < Duration::from_secs(35) {
        let read = slow.read(16 * 1024).len();

        if read == 0 {
            break;
        }

        received += read;
        thread::sleep(Duration::from_millis(62));
    }

    // The server has closed the connection: what is left arrives, then the answer stops short
    // of its declared length, so the client cannot mistake it for a complete document.
    let total = slow.finish(received);

    assert!(total < slow.length(), "the slow answer was cut: {total} of {}", slow.length());
    assert!(server.metric(RATE_CUTS) >= 1.0, "the cut was counted");

    // The server lets go of the request and keeps serving.
    let deadline = Instant::now() + Duration::from_secs(10);

    while server.metric("pressjet_requests_admitted") != 0.0 {
        assert!(Instant::now() < deadline, "the admission was released");
        thread::sleep(Duration::from_millis(20));
    }

    assert_eq!(server.post("/v1/generate", &generate_body("after")).status, 200);
}

#[test]
fn a_fast_client_is_unaffected() {
    let server = Server::start(&[
        ("PRESSJET_MAX_REQUEST_BYTES", "33554432"),
        ("PRESSJET_MIN_WRITE_BYTES_PER_SECOND", "1048576"),
        ("PRESSJET_RESPONSE_WRITE_SECONDS", "1"),
    ]);

    // A client that reads as fast as the answer arrives gets every byte.
    for label in ["fast", "again"] {
        let mut fast = Raw::send(&server, "/v1/merge", &large_merge(label, 8));
        let started = Instant::now();

        assert_eq!(fast.status, 200);
        assert_eq!(fast.finish(0), fast.length());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    let pdf = server.post("/v1/merge", &serde_json::from_slice(&large_merge("whole", 2)).unwrap());

    assert_eq!(pdf.status, 200);
    assert_eq!(pdf.header("content-length"), pdf.body.len().to_string());
    assert!(pdf.body.starts_with(b"%PDF-"));
}

/// A server with two secret keys from a key file, and the two secrets.
fn two_keys(name: &str, variables: &[(&str, &str)]) -> (Server, String, String) {
    let directory = std::env::temp_dir().join(format!("pressjet-{name}-{}", std::process::id()));

    std::fs::create_dir_all(&directory).expect("a directory");

    let file = directory.join("keys.json");
    let (first, first_entry) = new_key(&["--id", "first"]);
    let (second, second_entry) = new_key(&["--id", "second"]);

    std::fs::write(&file, json!({ "keys": [first_entry, second_entry] }).to_string())
        .expect("the key file");

    let mut variables = variables.to_vec();

    variables.push(("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path")));

    (Server::start(&variables), first, second)
}

#[test]
fn one_key_at_its_byte_cap_does_not_delay_another_keys_answer() {
    let (mut server, first, second) = two_keys(
        "byte-cap",
        &[
            ("PRESSJET_ACCESS_LOG", "true"),
            ("PRESSJET_MAX_QUEUE", "8"),
            ("PRESSJET_MAX_REQUEST_BYTES", "33554432"),
            ("PRESSJET_MAX_RESPONSE_BYTES", "20971520"),
            ("PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES", "41943040"),
            ("PRESSJET_TIMEOUT_MS", "5000"),
        ],
    );

    // The first key holds one 16 MiB answer unread; its share is a quarter of 40 MiB or the
    // largest answer, whichever is more, so a second one is over its share.
    let held = Raw::send_as(&server, &first, "/v1/merge", &large_merge("held", 8));

    assert_eq!(held.status, 200);

    let mut over = Raw::send_as(&server, &first, "/v1/merge", &large_merge("over", 8));
    let over_status = over.status;
    let over_retry = over.header("retry-after").to_owned();
    let more = thread::scope(|scope| {
        let more = scope
            .spawn(|| Raw::send_as(&server, &first, "/v1/merge", &large_merge("more", 8)).status);

        thread::sleep(Duration::from_millis(1500));

        // Another key's small answer is not held up by the first key's answers.
        let started = Instant::now();
        let other = server.post_as(&second, "/v1/generate", &generate_body("other"), &[]);
        let waited = started.elapsed();

        assert_eq!(other.status, 200);
        assert!(waited < Duration::from_secs(2), "the other key waited {waited:?}");

        more.join().expect("a reply")
    });

    assert_eq!((over_status, over_retry.as_str()), (429, "1"));
    let refused_body = over.read(over.length());
    assert_eq!(
        serde_json::from_slice::<Value>(&refused_body).expect("a problem")["code"],
        "rate_limited"
    );
    assert_eq!(more, 429);

    // The answer budget was checked after rendering, but the log counts the smaller problem body.
    server.child.kill().expect("stop the test server");
    server.child.wait().expect("wait for the test server");
    let stdout = server.child.stdout.take().expect("capture the access log");
    let request_id = over.header("x-request-id");
    let refusal = std::io::BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .find(|entry| entry["requestId"] == request_id)
        .expect("the refused request's log entry");
    assert_eq!(refusal["status"], 429);
    assert_eq!(refusal["bytesOut"], refused_body.len());
}

#[test]
fn a_small_answer_is_not_held_behind_a_large_one_waiting_for_room() {
    let (server, first, second) = two_keys(
        "byte-queue",
        &[
            ("PRESSJET_MAX_QUEUE", "8"),
            ("PRESSJET_MAX_REQUEST_BYTES", "33554432"),
            ("PRESSJET_MAX_RESPONSE_BYTES", "20971520"),
            ("PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES", "20971520"),
            ("PRESSJET_TIMEOUT_MS", "8000"),
        ],
    );
    let mut held = Raw::send_as(&server, &first, "/v1/merge", &large_merge("held", 8));

    assert_eq!(held.status, 200);

    thread::scope(|scope| {
        // A second large answer does not fit until the first is read, and waits for room.
        let large = scope.spawn(|| {
            let mut large = Raw::send_as(&server, &second, "/v1/merge", &large_merge("large", 8));
            let status = large.status;

            (status, large.finish(0) == large.length())
        });

        thread::sleep(Duration::from_millis(1500));

        // A small answer fits in the room that is left and does not queue behind it.
        let started = Instant::now();
        let small = server.post_as(&second, "/v1/generate", &generate_body("small"), &[]);
        let waited = started.elapsed();

        assert_eq!(small.status, 200);
        assert!(waited < Duration::from_secs(2), "the small answer waited {waited:?}");

        // Once the first client has its answer, the large one gets its room.
        assert_eq!(held.finish(0), held.length());
        assert_eq!(large.join().expect("a reply"), (200, true));
    });
}

#[test]
fn one_configured_key_may_use_the_whole_budget() {
    let variables = [
        ("PRESSJET_MAX_QUEUE", "8"),
        ("PRESSJET_MAX_REQUEST_BYTES", "33554432"),
        ("PRESSJET_MAX_RESPONSE_BYTES", "20971520"),
        ("PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES", "41943040"),
        ("PRESSJET_TIMEOUT_MS", "5000"),
    ];

    // A quarter of 40 MiB is less than two 16 MiB answers, but with a single key there is no
    // other tenant to share with.
    let server = Server::start(&variables);
    let mut first = Raw::send(&server, "/v1/merge", &large_merge("first", 8));
    let mut second = Raw::send(&server, "/v1/merge", &large_merge("second", 8));

    assert_eq!((first.status, second.status), (200, 200));
    assert_eq!(first.finish(0), first.length());
    assert_eq!(second.finish(0), second.length());

    // A share the operator sets applies even to a single key.
    let mut explicit = variables.to_vec();

    explicit.push(("PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES_PER_KEY", "20971520"));

    let server = Server::start(&explicit);
    let mut first = Raw::send(&server, "/v1/merge", &large_merge("first", 8));
    let second = Raw::send(&server, "/v1/merge", &large_merge("second", 8));

    assert_eq!((first.status, second.status), (200, 429));
    assert_eq!(first.finish(0), first.length());
}

/// A connection from a chosen loopback address, so one machine can stand in for several clients.
#[cfg(target_os = "linux")]
fn connect_from(server: &Server, local: &str) -> std::net::TcpStream {
    let target: std::net::SocketAddr =
        server.origin.trim_start_matches("http://").parse().expect("an address");
    let runtime =
        tokio::runtime::Builder::new_current_thread().enable_io().build().expect("a runtime");

    runtime.block_on(async {
        let socket = tokio::net::TcpSocket::new_v4().expect("a socket");

        socket.bind(format!("{local}:0").parse().expect("a local address")).expect("a bind");

        let stream = socket.connect(target).await.expect("a connection").into_std().expect("std");

        stream.set_nonblocking(false).expect("a blocking stream");
        stream
    })
}

/// Whether the server closes the connection within `wait`, without the client sending anything.
fn closed_within(stream: &mut std::net::TcpStream, wait: Duration) -> bool {
    stream.set_read_timeout(Some(wait)).expect("a timeout");

    match stream.read(&mut [0u8; 1]) {
        Ok(0) => true,
        Ok(_) => false,
        Err(error) => {
            !matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
        }
    }
}

/// Sends `GET /health` on an open connection and returns the status line.
fn health_on(stream: &mut std::net::TcpStream) -> String {
    use std::io::Write;

    stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .expect("a request");
    stream.set_read_timeout(Some(Duration::from_secs(5))).expect("a timeout");

    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);

    answer.lines().next().unwrap_or_default().to_owned()
}

#[cfg(target_os = "linux")]
#[test]
fn idle_connections_from_one_address_cannot_take_every_slot() {
    let server = Server::start(&[
        ("PRESSJET_MAX_CONNECTIONS", "66"),
        ("PRESSJET_FIRST_BYTE_SECONDS", "60"),
        ("PRESSJET_HEADER_TIMEOUT_MS", "60000"),
    ]);

    // One address holds 64 connections that send nothing.
    let mut idle: Vec<_> = (0..64).map(|_| connect_from(&server, "127.0.0.2")).collect();

    // Its 65th is closed at once.
    let mut extra = connect_from(&server, "127.0.0.2");

    assert!(closed_within(&mut extra, Duration::from_secs(2)), "the 65th connection was closed");

    // Other addresses still get the remaining slots.
    let mut second = connect_from(&server, "127.0.0.3");
    let mut third = connect_from(&server, "127.0.0.4");

    assert!(!closed_within(&mut second, Duration::from_millis(300)), "a second address connects");
    assert!(!closed_within(&mut third, Duration::from_millis(300)), "a third address connects");

    // With every slot taken, a new address is turned away, and the machine's own health check
    // still gets through.
    let mut fourth = connect_from(&server, "127.0.0.5");

    assert!(closed_within(&mut fourth, Duration::from_secs(2)), "a connection over the cap");
    assert_eq!(server.request("GET", "/health", None, &[]).status, 200);

    // The idle connections were kept, and each can still make its request.
    assert_eq!(health_on(&mut idle[0]), "HTTP/1.1 200 OK");
    assert_eq!(health_on(&mut second), "HTTP/1.1 200 OK");
    assert_eq!(health_on(&mut third), "HTTP/1.1 200 OK");
}

#[cfg(target_os = "linux")]
#[test]
fn a_health_check_from_the_servers_own_address_uses_the_reserve() {
    let server = Server::start(&[
        ("PRESSJET_HOST", "127.0.0.2"),
        ("PRESSJET_MAX_CONNECTIONS", "1"),
        ("PRESSJET_FIRST_BYTE_SECONDS", "60"),
        ("PRESSJET_HEADER_TIMEOUT_MS", "60000"),
    ]);

    // Another address takes the one slot, once the start's own checks have let it go.
    let mut held = (0..50)
        .map(|_| connect_from(&server, "127.0.0.3"))
        .find_map(|mut stream| {
            (!closed_within(&mut stream, Duration::from_millis(200))).then_some(stream)
        })
        .expect("a connection holds the slot");
    let mut over = connect_from(&server, "127.0.0.4");

    assert!(closed_within(&mut over, Duration::from_secs(2)), "every slot is taken");

    // A check from the address the server is bound to is this machine's own, so it is answered.
    assert_eq!(health_on(&mut connect_from(&server, "127.0.0.2")), "HTTP/1.1 200 OK");
    assert_eq!(health_on(&mut held), "HTTP/1.1 200 OK");
}

/// What the server writes to standard error before it says it is listening.
fn startup_notices(variables: &[(&str, &str)]) -> String {
    use std::io::BufRead;

    let mut command = Command::new(BINARY);

    command
        .env_clear()
        .env("PRESSJET_HOST", "127.0.0.1")
        .env("PRESSJET_PORT", "0")
        .env("PRESSJET_WORKERS", "1")
        .env("PRESSJET_API_KEY", KEY)
        .envs(variables.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = command.spawn().expect("the binary runs");
    let stderr = std::io::BufReader::new(child.stderr.take().expect("standard error"));
    let mut notices = String::new();
    let mut listening = false;

    for line in stderr.lines() {
        let line = line.expect("a line");

        if line.contains(" listening on ") {
            listening = true;
            break;
        }

        notices.push_str(&line);
        notices.push('\n');
    }

    let _ = child.kill();
    let _ = child.wait();

    assert!(listening, "the server did not start: {notices}");
    notices
}

#[test]
fn a_very_broad_proxy_range_is_warned_about_at_start() {
    let broad = startup_notices(&[("PRESSJET_PROXY_ADDRESSES", "0.0.0.0/0")]);

    assert!(
        broad.contains(
            "pressjet: PRESSJET_PROXY_ADDRESSES includes 0.0.0.0/0, so connections from every \
             address in it are not counted against PRESSJET_MAX_CONNECTIONS_PER_ADDRESS"
        ),
        "{broad}"
    );

    let narrow = startup_notices(&[("PRESSJET_PROXY_ADDRESSES", "10.0.0.0/8")]);

    assert!(!narrow.contains("PRESSJET_PROXY_ADDRESSES"), "{narrow}");
}

#[test]
fn a_connection_that_sends_nothing_is_closed_after_the_first_byte_timeout() {
    use std::io::Write;

    let server = Server::start(&[]);
    let address = server.origin.trim_start_matches("http://").to_owned();

    // The default first-byte timeout is two seconds, well before the ten-second header deadline.
    let mut silent = std::net::TcpStream::connect(&address).expect("a connection");
    let started = Instant::now();

    assert!(closed_within(&mut silent, Duration::from_secs(8)), "the silent connection was closed");
    assert!(started.elapsed() >= Duration::from_millis(1500), "{:?}", started.elapsed());
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());

    // A caller that has begun its request keeps the full header deadline.
    let mut slow = std::net::TcpStream::connect(&address).expect("a connection");

    slow.write_all(b"GET /health HTTP/1.1\r\n").expect("a request line");
    thread::sleep(Duration::from_secs(3));
    slow.write_all(b"Host: x\r\nConnection: close\r\n\r\n").expect("the headers");
    slow.set_read_timeout(Some(Duration::from_secs(5))).expect("a timeout");

    let mut answer = String::new();
    let _ = slow.read_to_string(&mut answer);

    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

#[cfg(target_os = "linux")]
#[test]
fn connections_from_a_configured_proxy_are_not_counted_per_address() {
    let server = Server::start(&[
        ("PRESSJET_MAX_CONNECTIONS_PER_ADDRESS", "2"),
        ("PRESSJET_PROXY_ADDRESSES", "192.0.2.10, 127.0.0.2/32"),
        ("PRESSJET_FIRST_BYTE_SECONDS", "60"),
    ]);

    // The proxy holds more connections than one address may.
    let mut proxy: Vec<_> = (0..3).map(|_| connect_from(&server, "127.0.0.2")).collect();

    assert!(!closed_within(&mut proxy[2], Duration::from_millis(300)), "the proxy's third");

    // Any other address keeps the cap.
    let _held: Vec<_> = (0..2).map(|_| connect_from(&server, "127.0.0.3")).collect();
    let mut over = connect_from(&server, "127.0.0.3");

    assert!(closed_within(&mut over, Duration::from_secs(2)), "another address's third");
    assert_eq!(health_on(&mut proxy[2]), "HTTP/1.1 200 OK");
}

#[test]
fn a_keep_alive_connection_survives_an_idle_gap_longer_than_the_first_byte_timeout() {
    use std::io::Write;

    let server = Server::start(&[("PRESSJET_FIRST_BYTE_SECONDS", "1")]);
    let address = server.origin.trim_start_matches("http://").to_owned();
    let mut stream = std::net::TcpStream::connect(&address).expect("a connection");

    stream.set_read_timeout(Some(Duration::from_secs(5))).expect("a timeout");
    stream.write_all(b"GET /health HTTP/1.1\r\nHost: x\r\n\r\n").expect("a first request");

    // Reads the first answer to its end, as declared by its length.
    let mut head = Vec::new();
    let mut byte = [0u8];

    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).expect("an answer head");
        head.push(byte[0]);
    }

    let head = String::from_utf8(head).expect("a text head");
    let length: usize = head
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok()
        })
        .expect("a length");

    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    stream.read_exact(&mut vec![0; length]).expect("an answer body");

    // Idle for three times the first-byte timeout, well inside the header deadline.
    thread::sleep(Duration::from_secs(3));

    assert_eq!(health_on(&mut stream), "HTTP/1.1 200 OK");
}

/// The `name` duration of a `Server-Timing` header, in milliseconds.
fn timing(reply: &Reply, name: &str) -> f64 {
    reply
        .header("server-timing")
        .split(',')
        .find_map(|part| part.trim().strip_prefix(name)?.strip_prefix(";dur=")?.parse().ok())
        .expect("a server timing")
}

#[test]
fn one_key_cannot_hold_every_worker() {
    // Two workers and two keys. The first key may have six requests in progress, so without a
    // running share its backlog would fill the queue for workers ahead of the other key.
    let (server, first, second) = two_keys(
        "running-share",
        &[
            ("PRESSJET_SERVER_TIMING", "1"),
            ("PRESSJET_WORKERS", "2"),
            ("PRESSJET_MAX_QUEUE", "8"),
            ("PRESSJET_MAX_CONCURRENT_PER_KEY", "6"),
            ("PRESSJET_MAX_PAGES", "16"),
            ("PRESSJET_MAX_PIXELS", "24000000"),
            ("PRESSJET_TIMEOUT_MS", "60000"),
        ],
    );

    let (busy, other) = thread::scope(|scope| {
        let busy: Vec<_> = (0..6)
            .map(|index| {
                let (server, first) = (&server, &first);

                scope.spawn(move || {
                    let body = slow(&format!("busy {index}"), 16);

                    server.post_as(first, "/v1/preview", &body, &[])
                })
            })
            .collect();

        // The first key has both workers, which were idle, and four requests waiting.
        thread::sleep(Duration::from_millis(300));

        let other = server.post_as(&second, "/v1/preview", &slow("other", 16), &[]);

        (busy.into_iter().map(|handle| handle.join().expect("a reply")).collect::<Vec<_>>(), other)
    });

    assert!(busy.iter().all(|reply| reply.status == 200));
    assert_eq!(other.status, 200);

    // The other key's document takes the first worker that comes free, ahead of the first key's
    // waiting requests: it waits less than the job that was running when it arrived.
    let job = busy.iter().map(|reply| timing(reply, "render")).fold(0.0, f64::max);
    let queue = timing(&other, "queue");

    assert!(queue < job, "the other key waited {queue} ms for a worker; a job takes {job} ms");
}

#[test]
fn one_busy_key_may_use_every_idle_worker() {
    // Two workers and two keys, but only the first key has work: nobody else is waiting, so it
    // may use both workers.
    let (server, first, _) = two_keys(
        "idle-workers",
        &[
            ("PRESSJET_SERVER_TIMING", "1"),
            ("PRESSJET_WORKERS", "2"),
            ("PRESSJET_MAX_QUEUE", "8"),
            ("PRESSJET_MAX_CONCURRENT_PER_KEY", ""),
            ("PRESSJET_MAX_PAGES", "16"),
            ("PRESSJET_MAX_PIXELS", "24000000"),
            ("PRESSJET_TIMEOUT_MS", "60000"),
        ],
    );
    let alone = server.post_as(&first, "/v1/preview", &slow("alone", 16), &[]);

    assert_eq!(alone.status, 200);

    let job = timing(&alone, "render");

    // The second request arrives 50 ms after the first. Had it waited for the first worker, it
    // would have queued for about `job - 50` ms, which is at least `job / 2` once a job takes
    // longer than 100 ms; 200 ms leaves room for renders that vary between runs.
    assert!(job > 200.0, "the document renders in {job} ms, too fast to measure a wait");

    let replies: Vec<Reply> = thread::scope(|scope| {
        let handles: Vec<_> = (0..2)
            .map(|index| {
                let (server, first) = (&server, &first);

                scope.spawn(move || {
                    thread::sleep(Duration::from_millis(index * 50));
                    server.post_as(first, "/v1/preview", &slow(&format!("idle {index}"), 16), &[])
                })
            })
            .collect();

        handles.into_iter().map(|handle| handle.join().expect("a reply")).collect()
    });

    for reply in &replies {
        assert_eq!(reply.status, 200);

        let queue = timing(reply, "queue");

        assert!(
            queue < job / 2.0,
            "a request waited {queue} ms with a worker idle; a job takes {job} ms"
        );
    }
}

const SIGNER: &[u8] = include_bytes!("../../../spec/fixtures/test-signer.p12");
const SIGNER_PASSPHRASE: &str = "pressjet-test";

/// Seconds since the Unix epoch as a UTC calendar date and time.
fn utc(seconds: u64) -> (i64, u32, u32, u64, u64, u64) {
    // Howard Hinnant's days-to-civil algorithm.
    let days = (seconds / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let time = seconds % 86_400;

    (year, month, day, time / 3_600, time / 60 % 60, time % 60)
}

fn epoch_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a clock after 1970")
        .as_secs()
}

fn rfc3339(seconds: u64) -> String {
    let (year, month, day, hour, minute, second) = utc(seconds);

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn pdf_date(seconds: u64) -> String {
    let (year, month, day, hour, minute, second) = utc(seconds);

    format!("D:{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}Z")
}

/// The start of an answer, for assertion messages.
fn said(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body[..reply.body.len().min(300)]).into_owned()
}

fn sign_body(pdf: &[u8], signing_time: Option<&str>) -> Value {
    let mut signature = json!({ "name": "Ada Lovelace", "reason": "Approved" });

    if let Some(moment) = signing_time {
        signature["signingTime"] = json!(moment);
    }

    json!({ "version": 1, "pdf": STANDARD.encode(pdf), "signature": signature })
}

/// The `/M` entry of the signature dictionary in a signed PDF.
fn signature_time(pdf: &[u8]) -> String {
    let document = lopdf::Document::load_mem(pdf).expect("a signed PDF");

    document
        .objects
        .values()
        .filter_map(|object| object.as_dict().ok())
        .find(|dictionary| {
            dictionary.get(b"Type").and_then(|kind| kind.as_name()).ok() == Some(b"Sig")
        })
        .and_then(|dictionary| dictionary.get(b"M").ok())
        .and_then(|moment| moment.as_str().ok())
        .map(|moment| String::from_utf8_lossy(moment).into_owned())
        .expect("a signature dictionary with a signing time")
}

impl Server {
    /// A server with the throwaway test certificate in spec/fixtures.
    fn signing(variables: &[(&str, &str)]) -> Server {
        let certificate = STANDARD.encode(SIGNER);
        let mut variables = variables.to_vec();

        variables.push(("PRESSJET_SIGNING_P12_BASE64", &certificate));
        variables.push(("PRESSJET_SIGNING_P12_PASSPHRASE", SIGNER_PASSPHRASE));

        Server::start(&variables)
    }

    /// The live worker processes this server has started.
    #[cfg(target_os = "linux")]
    fn workers(&self) -> Vec<u32> {
        let parent = self.child.id();
        let mut workers: Vec<u32> = std::fs::read_dir("/proc")
            .expect("the process list")
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
            .filter(|pid| {
                let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                    return false;
                };
                // The fields after the command name, which is in parentheses: state, then parent.
                let mut fields =
                    stat.rsplit_once(')').map_or("", |(_, rest)| rest).split_whitespace();
                let state = fields.next();

                state != Some("Z") && fields.next() == Some(parent.to_string().as_str())
            })
            .collect();

        workers.sort_unstable();
        workers
    }

    /// Waits until the server runs exactly one worker, other than `not`, and returns its id.
    #[cfg(target_os = "linux")]
    fn sole_worker(&self, not: Option<u32>) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(10);

        loop {
            let workers = self.workers();

            if let [worker] = workers[..]
                && Some(worker) != not
            {
                return worker;
            }

            assert!(Instant::now() < deadline, "workers {workers:?}, not {not:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_worker_is_replaced_after_signing() {
    let server = Server::signing(&[
        ("PRESSJET_MAX_QUEUE", "8"),
        ("PRESSJET_MAX_PAGES", "16"),
        ("PRESSJET_MAX_PIXELS", "24000000"),
        ("PRESSJET_TIMEOUT_MS", "60000"),
    ]);
    let pdf = server.post("/v1/generate", &generate_body("Lease"));

    assert_eq!(pdf.status, 200);

    let before = server.workers();

    assert_eq!(before.len(), 1, "one worker: {before:?}");

    let signed = server.post("/v1/sign", &sign_body(&pdf.body, Some(&rfc3339(epoch_seconds()))));

    assert_eq!(signed.status, 200, "{}", said(&signed));

    // The process that held the key is gone, and a fresh one waits for the next job.
    let deadline = Instant::now() + Duration::from_secs(10);

    loop {
        let after = server.workers();

        if after.len() == 1 && after != before {
            break;
        }

        assert!(Instant::now() < deadline, "the signing worker was kept: {before:?} {after:?}");
        thread::sleep(Duration::from_millis(20));
    }

    // Jobs queued behind a sign job run on the worker that replaces it. A slow preview holds the
    // only worker, so the sign request waits in the queue ahead of the others. It differs from
    // the first one, so it is a job of its own, not an earlier answer.
    let (blocker, queued_sign, replies) = thread::scope(|scope| {
        let server = &server;
        let pdf = &pdf.body;
        let mut body = sign_body(pdf, Some(&rfc3339(epoch_seconds())));

        body["signature"]["reason"] = json!("Queued approval");

        let blocker = scope.spawn(move || server.post("/v1/preview", &slow("blocker", 16)));
        let deadline = Instant::now() + Duration::from_secs(10);

        while server.metric("pressjet_jobs_active") != 1.0 {
            assert!(Instant::now() < deadline, "the blocking job never started");
            thread::sleep(Duration::from_millis(5));
        }

        let sign = scope.spawn(move || server.post("/v1/sign", &body));

        // The sign job waits behind the blocking one before the others arrive.
        while server.metric("pressjet_jobs_queued") < 1.0 {
            assert!(Instant::now() < deadline, "the sign job never queued");
            thread::sleep(Duration::from_millis(5));
        }

        let handles: Vec<_> = (0..4)
            .map(|index| {
                scope.spawn(move || {
                    server.post("/v1/generate", &generate_body(&format!("Queued {index}")))
                })
            })
            .collect();
        let replies: Vec<Reply> =
            handles.into_iter().map(|handle| handle.join().expect("a reply")).collect();

        (blocker.join().expect("a reply"), sign.join().expect("a reply"), replies)
    });

    assert_eq!(blocker.status, 200, "{}", said(&blocker));
    assert_eq!(queued_sign.status, 200, "{}", said(&queued_sign));
    assert_eq!(queued_sign.header("x-pressjet-served"), "rendered");

    for reply in &replies {
        assert_eq!(reply.status, 200, "{}", said(reply));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_worker_above_the_threshold_is_replaced() {
    // Every worker's resident memory is above 1 MiB after a job.
    let server = Server::start(&[("PRESSJET_WORKER_RECYCLE_RSS_MIB", "1")]);
    let first = server.sole_worker(None);
    let reply = server.post("/v1/generate", &generate_body("Grown"));

    assert_eq!(reply.status, 200, "{}", said(&reply));
    server.sole_worker(Some(first));

    // Below the threshold, or with recycling off, the worker serves the next job too.
    for threshold in ["4096", "0"] {
        let server = Server::start(&[("PRESSJET_WORKER_RECYCLE_RSS_MIB", threshold)]);
        let first = server.sole_worker(None);

        for index in 0..3 {
            let reply = server.post("/v1/generate", &generate_body(&format!("Kept {index}")));

            assert_eq!(reply.status, 200, "{}", said(&reply));
        }

        thread::sleep(Duration::from_millis(100));
        assert_eq!(server.workers(), [first], "threshold {threshold}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn recycling_does_not_fail_queued_jobs() {
    let server = Server::start(&[
        ("PRESSJET_WORKER_RECYCLE_RSS_MIB", "1"),
        ("PRESSJET_MAX_QUEUE", "8"),
        ("PRESSJET_MAX_PAGES", "16"),
        ("PRESSJET_MAX_PIXELS", "24000000"),
        ("PRESSJET_TIMEOUT_MS", "60000"),
    ]);
    let first = server.sole_worker(None);

    // A slow preview holds the only worker while eight jobs queue behind it. Each job's worker is
    // replaced when it ends, while the others still wait.
    let (blocker, replies) = thread::scope(|scope| {
        let server = &server;
        let blocker = scope.spawn(move || server.post("/v1/preview", &slow("blocker", 16)));
        let deadline = Instant::now() + Duration::from_secs(10);

        while server.metric("pressjet_jobs_active") != 1.0 {
            assert!(Instant::now() < deadline, "the blocking job never started");
            thread::sleep(Duration::from_millis(5));
        }

        let handles: Vec<_> = (0..8)
            .map(|index| {
                scope.spawn(move || {
                    server.post("/v1/generate", &generate_body(&format!("Queued {index}")))
                })
            })
            .collect();

        // All eight must wait behind the blocker, or the test proves nothing about queued jobs.
        while server.metric("pressjet_jobs_queued") < 8.0 {
            assert!(!blocker.is_finished(), "the blocking job ended before eight jobs queued");
            assert!(Instant::now() < deadline, "the jobs never queued");
            thread::sleep(Duration::from_millis(5));
        }

        let replies: Vec<Reply> =
            handles.into_iter().map(|handle| handle.join().expect("a reply")).collect();

        (blocker.join().expect("a reply"), replies)
    });

    assert_eq!(blocker.status, 200, "{}", said(&blocker));

    for reply in &replies {
        assert_eq!(reply.status, 200, "{}", said(reply));
        assert!(reply.body.starts_with(b"%PDF-"));
    }

    // One worker is left, and it is not the one that ran the first job.
    server.sole_worker(Some(first));
}

/// Answers of a server whose workers render a built-in document at start and serve one job after
/// another, against a server where every job runs on a fresh worker.
#[cfg(target_os = "linux")]
#[test]
fn a_warmed_worker_renders_what_a_fresh_one_does() {
    let kept = Server::start(&[("PRESSJET_WORKER_RECYCLE_RSS_MIB", "0")]);
    let fresh = Server::start(&[("PRESSJET_WORKER_RECYCLE_RSS_MIB", "1")]);
    let html = json!({
        "version": 1,
        "html": "<style>body { font-family: Archivo } h1 { font-family: serif }</style>\
                 <h1>Lease</h1><p>Rent is due on the <b>first</b> of each month.</p>",
    });

    for (operation, body) in [
        ("/v1/generate", generate_body("Same answer")),
        ("/v1/html", html),
        ("/v1/generate", generate_body("Second answer")),
    ] {
        let (first, second) = (kept.post(operation, &body), fresh.post(operation, &body));

        assert_eq!((first.status, second.status), (200, 200), "{}", said(&first));
        assert!(first.body == second.body, "{operation} answers differ");
    }
}

#[test]
fn a_signed_answer_is_never_served_from_the_cache() {
    let server = Server::signing(&[]);
    let pdf = server.post("/v1/generate", &generate_body("Lease"));
    let body = sign_body(&pdf.body, None);
    let first = server.post("/v1/sign", &body);
    let second = server.post("/v1/sign", &body);

    assert_eq!((first.status, second.status), (200, 200), "{}", said(&second));
    assert_eq!(first.header("x-pressjet-served"), "rendered");
    assert_eq!(second.header("x-pressjet-served"), "rendered");

    // Other answers are still cached.
    assert_eq!(
        server.post("/v1/generate", &generate_body("Lease")).header("x-pressjet-served"),
        "cache"
    );
}

#[test]
fn a_backdated_signing_time_is_refused() {
    let server = Server::signing(&[]);
    let pdf = server.post("/v1/generate", &generate_body("Lease"));

    assert_eq!(pdf.status, 200);

    let backdated = server.post("/v1/sign", &sign_body(&pdf.body, Some("2020-01-01T00:00:00Z")));

    assert_eq!(backdated.status, 400, "{}", said(&backdated));
    assert_eq!(backdated.json()["code"], "invalid_request");
    assert!(backdated.json()["detail"].as_str().unwrap_or_default().contains("signingTime"));

    let ahead = rfc3339(epoch_seconds() + 3_600);

    assert_eq!(server.post("/v1/sign", &sign_body(&pdf.body, Some(&ahead))).status, 400);

    // A time within five minutes is accepted, and the signature records the server's clock.
    let started = epoch_seconds();
    let near = started - 120;
    let signed = server.post("/v1/sign", &sign_body(&pdf.body, Some(&rfc3339(near))));

    assert_eq!(signed.status, 200, "{}", said(&signed));

    let moment = signature_time(&signed.body);

    // PDF dates of this fixed form (`D:YYYYMMDDHHmmSSZ`, UTC) sort as text in time order.
    assert!(
        moment >= pdf_date(started - 1) && moment <= pdf_date(epoch_seconds() + 1),
        "the signature says {moment}, the caller asked for {}",
        pdf_date(near)
    );

    // Without a time, the server's clock is used.
    let stamped = server.post("/v1/sign", &sign_body(&pdf.body, None));

    assert_eq!(stamped.status, 200, "{}", said(&stamped));
    assert!(signature_time(&stamped.body) >= pdf_date(started - 1));
}

#[test]
fn a_default_secret_key_cannot_sign() {
    let directory =
        std::env::temp_dir().join(format!("pressjet-default-signing-{}", std::process::id()));

    std::fs::create_dir_all(&directory).expect("a directory");

    let file = directory.join("keys.json");
    let (plain, plain_entry) = new_key(&["--id", "plain"]);
    let (signer, mut signer_entry) = new_key(&["--id", "signer"]);

    signer_entry["operations"] = json!(["generate", "sign"]);
    std::fs::write(&file, json!({ "keys": [plain_entry, signer_entry] }).to_string())
        .expect("the key file");

    let server = Server::signing(&[("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path"))]);
    let pdf = server.post_as(&plain, "/v1/generate", &generate_body("Lease"), &[]);

    assert_eq!(pdf.status, 200);

    // A secret key signs only when its entry lists `sign`.
    let refused = server.post_as(
        &plain,
        "/v1/sign",
        &sign_body(&pdf.body, Some(&rfc3339(epoch_seconds()))),
        &[],
    );

    assert_eq!(refused.status, 403, "{}", said(&refused));
    assert_eq!(refused.json()["code"], "forbidden");
    assert_eq!(
        server
            .post_as(
                &signer,
                "/v1/sign",
                &sign_body(&pdf.body, Some(&rfc3339(epoch_seconds()))),
                &[]
            )
            .status,
        200
    );

    // The single server secret keeps every operation.
    drop(server);

    let single = Server::signing(&[]);
    let pdf = single.post("/v1/generate", &generate_body("Lease"));

    assert_eq!(
        single.post("/v1/sign", &sign_body(&pdf.body, Some(&rfc3339(epoch_seconds())))).status,
        200
    );

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn disabled_auth_with_a_signer_refuses_to_start() {
    let certificate = STANDARD.encode(SIGNER);
    let start = |allow: Option<&str>| {
        let mut command = Command::new(BINARY);

        command
            .env_clear()
            .env("PRESSJET_HOST", "127.0.0.1")
            .env("PRESSJET_PORT", "0")
            .env("PRESSJET_WORKERS", "1")
            .env("PRESSJET_AUTH", "disabled")
            .env("PRESSJET_SIGNING_P12_BASE64", &certificate)
            .env("PRESSJET_SIGNING_P12_PASSPHRASE", SIGNER_PASSPHRASE)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        if let Some(value) = allow {
            command.env("PRESSJET_ALLOW_UNAUTHENTICATED_SIGNING", value);
        }

        let mut child = command.spawn().expect("the server starts");
        let deadline = Instant::now() + Duration::from_secs(10);

        while child.try_wait().expect("a status").is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }

        let status = child.try_wait().expect("a status");

        if status.is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }

        let mut stderr = String::new();
        let _ = child.stderr.take().expect("standard error").read_to_string(&mut stderr);

        (status, stderr)
    };

    for allow in [None, Some("0"), Some("false")] {
        let (status, stderr) = start(allow);

        assert!(status.is_some_and(|status| !status.success()), "it kept running: {stderr}");
        assert!(stderr.contains("PRESSJET_ALLOW_UNAUTHENTICATED_SIGNING"), "{stderr}");
    }

    let (status, stderr) = start(Some("maybe"));

    assert!(status.is_some_and(|status| !status.success()), "{stderr}");
    assert!(stderr.contains("PRESSJET_ALLOW_UNAUTHENTICATED_SIGNING"), "{stderr}");

    // The operator may still allow it explicitly.
    let server = Server::signing(&[
        ("PRESSJET_AUTH", "disabled"),
        ("PRESSJET_ALLOW_UNAUTHENTICATED_SIGNING", "1"),
    ]);
    let info = server.request("GET", "/v1/info", None, &[]).json();

    assert!(
        info["operations"].as_array().is_some_and(|operations| operations.contains(&json!("sign")))
    );
}

impl Server {
    /// One MCP request over HTTP (the 2025-11-25 revision) as `key`.
    fn mcp(&self, key: &str, method: &str, params: Value) -> Reply {
        let authorization = format!("Bearer {key}");
        let body = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });

        self.request(
            "POST",
            "/mcp",
            Some(body.to_string().as_bytes()),
            &[
                ("authorization", &authorization),
                ("content-type", "application/json"),
                ("accept", "application/json, text/event-stream"),
                ("mcp-protocol-version", "2025-11-25"),
            ],
        )
    }

    fn mcp_tools(&self, key: &str) -> Vec<Value> {
        let reply = self.mcp(key, "tools/list", json!({}));

        assert_eq!(reply.status, 200, "{}", said(&reply));
        reply.json()["result"]["tools"].as_array().expect("a tool list").clone()
    }
}

/// Renders `document` with the HTTP MCP `render_document` tool as `key` and downloads the PDF.
fn mcp_render(server: &Server, key: &str, origin: Option<&str>, document: &Value) -> Vec<u8> {
    let authorization = format!("Bearer {key}");
    let mut headers = vec![
        ("authorization", authorization.as_str()),
        ("content-type", "application/json"),
        ("accept", "application/json, text/event-stream"),
        ("mcp-protocol-version", "2025-11-25"),
    ];

    if let Some(origin) = origin {
        headers.push(("origin", origin));
    }

    let body = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                       "params": { "name": "render_document", "arguments": { "document": document } } });
    let reply = server.request("POST", "/mcp", Some(body.to_string().as_bytes()), &headers);

    assert_eq!(reply.status, 200, "{}", said(&reply));

    let result = &reply.json()["result"];

    assert_ne!(result["isError"], true, "{result}");

    let path = result["structuredContent"]["downloadPath"].as_str().expect("a download path");

    headers.truncate(1);
    headers.extend(origin.map(|origin| ("origin", origin)));

    let download = server.request("GET", path, None, &headers);

    assert_eq!(download.status, 200, "{}", said(&download));
    assert!(download.body.starts_with(b"%PDF-"));
    download.body
}

#[test]
fn a_publishable_key_gets_unsigned_codes_through_mcp() {
    let directory =
        std::env::temp_dir().join(format!("pressjet-mcp-verification-{}", std::process::id()));

    std::fs::create_dir_all(&directory).expect("a directory");

    let file = directory.join("keys.json");
    let (backend, backend_entry) = new_key(&["--id", "backend"]);
    let (browser, mut browser_entry) = new_key(&["--id", "browser", "--publishable"]);

    browser_entry["allowedOrigins"] = json!(["https://app.example.com"]);
    std::fs::write(&file, json!({ "keys": [backend_entry, browser_entry] }).to_string())
        .expect("the key file");

    let signing = Server::start(&[
        ("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path")),
        ("PRESSJET_VERIFICATION_KEY", FIXED_VERIFICATION_SEED),
    ]);
    let unsigned = Server::start(&[]);
    let lease = verified_lease();
    let from_browser = mcp_render(&signing, &browser, Some("https://app.example.com"), &lease);
    let from_backend = mcp_render(&signing, &backend, None, &lease);
    let without_key = mcp_render(&unsigned, KEY, None, &lease);

    assert!(from_browser == without_key, "a publishable key got a signed code through MCP");
    assert!(from_backend != without_key, "a secret key's code is signed through MCP");
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn mcp_signing_needs_the_sign_operation_and_takes_the_server_clock() {
    let directory =
        std::env::temp_dir().join(format!("pressjet-mcp-signing-{}", std::process::id()));

    std::fs::create_dir_all(&directory).expect("a directory");

    // Removes the folder however the test ends.
    struct Folder(std::path::PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let _folder = Folder(directory.clone());

    let file = directory.join("keys.json");
    let (plain, plain_entry) = new_key(&["--id", "plain"]);
    let (signer, mut signer_entry) = new_key(&["--id", "signer"]);

    signer_entry["operations"] = json!(["generate", "sign"]);
    std::fs::write(&file, json!({ "keys": [plain_entry, signer_entry] }).to_string())
        .expect("the key file");

    let server = Server::signing(&[("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path"))]);
    let names = |tools: &[Value]| -> Vec<String> {
        tools.iter().filter_map(|tool| tool["name"].as_str().map(str::to_owned)).collect()
    };

    // A key without `sign` neither sees nor calls the signing tool.
    let plain_tools = names(&server.mcp_tools(&plain));

    assert!(plain_tools.contains(&"render_document".into()), "{plain_tools:?}");
    assert!(!plain_tools.contains(&"sign_pdf".into()), "{plain_tools:?}");

    let refused = server.mcp(
        &plain,
        "tools/call",
        json!({ "name": "sign_pdf", "arguments": { "pdf": "pressjet://artifacts/0", "signature": { "name": "A", "reason": "B" } } }),
    );

    assert_eq!(refused.status, 403, "{}", said(&refused));

    // A key that lists `sign` sees the tool; the signing time is optional there.
    let tools = server.mcp_tools(&signer);
    let sign = tools.iter().find(|tool| tool["name"] == "sign_pdf").expect("sign_pdf is listed");

    assert_eq!(
        sign["inputSchema"]["properties"]["signature"]["required"],
        json!(["name", "reason"])
    );

    let call = |arguments: Value| {
        let reply = server.mcp(
            &signer,
            "tools/call",
            json!({ "name": "sign_pdf", "arguments": arguments }),
        );

        assert_eq!(reply.status, 200, "{}", said(&reply));
        reply.json()["result"].clone()
    };
    let rendered = server.mcp(
        &signer,
        "tools/call",
        json!({ "name": "render_document", "arguments": { "document": layout("Lease") } }),
    );

    assert_eq!(rendered.status, 200, "{}", said(&rendered));

    let uri = rendered.json()["result"]["structuredContent"]["uri"]
        .as_str()
        .expect("a PDF resource")
        .to_owned();
    let started = epoch_seconds();
    let signed = call(json!({ "pdf": uri, "signature": { "name": "Ada", "reason": "Approved" } }));

    assert_ne!(signed["isError"], true, "{signed}");

    let path = signed["structuredContent"]["downloadPath"].as_str().expect("a download path");
    let authorization = format!("Bearer {signer}");
    let download = server.request("GET", path, None, &[("authorization", &authorization)]);

    assert_eq!(download.status, 200);
    // PDF dates of this fixed form sort as text in time order.
    assert!(signature_time(&download.body) >= pdf_date(started - 1));

    let backdated = call(json!({
        "pdf": uri, "signature": { "name": "Ada", "reason": "Approved", "signingTime": "2020-01-01T00:00:00Z" }
    }));

    assert_eq!(backdated["isError"], true, "{backdated}");
}

#[test]
fn batch_manifest_paths_cannot_leave_the_directory() {
    use std::os::unix::fs::symlink;

    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("pressjet-batch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let folder = root.join("jobs");
    std::fs::create_dir_all(&folder).expect("a directory");
    let path = |name: &str| folder.join(name).to_str().expect("a path").to_owned();
    let run = |args: &[&str]| Command::new(BINARY).env_clear().args(args).output().expect("runs");

    std::fs::write(folder.join("source.json"), layout("Batch source").to_string()).expect("input");
    assert!(
        run(&["render", &path("source.json"), "-o", &path("source.pdf"), "--quiet"])
            .status
            .success()
    );
    std::fs::write(folder.join("plan.key"), [42u8; 32]).expect("a key");
    std::fs::write(folder.join("other.key"), [43u8; 32]).expect("a key");
    std::fs::write(
        folder.join("selectors.json"),
        json!({"version": 1, "selectors": [{"type": "page", "page": 1}]}).to_string(),
    )
    .expect("selectors");
    let keyed = ["--plan-key-file", &path("plan.key")];
    let planned = run(&[
        &["redact", "plan", &path("source.pdf"), &path("selectors.json"), &path("plan.json")],
        keyed.as_slice(),
    ]
    .concat());
    assert!(planned.status.success(), "{}", String::from_utf8_lossy(&planned.stderr));

    // The same bytes outside the folder, and links that lead there.
    std::fs::copy(folder.join("source.pdf"), root.join("outside.pdf")).expect("a copy");
    symlink(root.join("outside.pdf"), folder.join("link.pdf")).expect("a link");
    symlink(&root, folder.join("up")).expect("a link");
    let jobs = [
        ("source.pdf", "inside.pdf"),
        ("../outside.pdf", "a.pdf"),
        (path("source.pdf").as_str(), "b.pdf"),
        ("link.pdf", "c.pdf"),
        ("source.pdf", "../d.pdf"),
        ("source.pdf", "up/e.pdf"),
        ("up/outside.pdf", "f.pdf"),
        ("./source.pdf", "./g.pdf"),
    ]
    .map(|(input, output)| json!({"input": input, "plan": "plan.json", "output": output}));
    std::fs::write(folder.join("batch.json"), json!({"version": 1, "jobs": jobs}).to_string())
        .expect("a manifest");

    let batch = run(&[&["redact", "batch", &path("batch.json")], keyed.as_slice()].concat());
    assert_eq!(batch.status.code(), Some(1), "{}", String::from_utf8_lossy(&batch.stderr));
    let summary: Value = serde_json::from_slice(&batch.stdout).expect("a JSON summary");
    let errors: Vec<_> = summary["jobs"]
        .as_array()
        .expect("jobs")
        .iter()
        .map(|job| job["error"].as_str().unwrap_or("ok"))
        .collect();
    assert_eq!(
        errors,
        [
            "ok",
            "invalid_path",
            "invalid_path",
            "invalid_path",
            "invalid_path",
            "invalid_path",
            "invalid_path",
            "ok"
        ]
    );
    assert!(folder.join("inside.pdf").exists() && folder.join("g.pdf").exists());
    for name in ["a.pdf", "b.pdf", "c.pdf", "f.pdf"] {
        assert!(!folder.join(name).exists(), "{name}");
    }
    assert!(!root.join("d.pdf").exists() && !root.join("e.pdf").exists());

    // Plans are checked with the key that issued them, which every plan command names.
    let output = path("unkeyed.pdf");
    let unkeyed = run(&["redact", "apply", &path("source.pdf"), &path("plan.json"), &output]);
    assert!(!unkeyed.status.success());
    assert!(String::from_utf8_lossy(&unkeyed.stderr).contains("--plan-key-file"));
    let other = run(&[
        "redact",
        "apply",
        &path("source.pdf"),
        &path("plan.json"),
        &output,
        "--plan-key-file",
        &path("other.key"),
    ]);
    assert!(!other.status.success());
    assert!(String::from_utf8_lossy(&other.stderr).contains("another plan key"));
    assert!(!folder.join("unkeyed.pdf").exists());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_command_line_keeps_a_private_plan_key_per_user() {
    use std::os::unix::fs::PermissionsExt;

    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("pressjet-user-key-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    std::fs::create_dir_all(&home).expect("a home");
    let path = |name: &str| root.join(name).to_str().expect("a path").to_owned();
    let run = |args: &[&str], variables: &[(&str, &std::path::Path)]| {
        let mut command = Command::new(BINARY);
        command.env_clear().args(args);
        for (name, value) in variables {
            command.env(name, value);
        }
        command.output().expect("runs")
    };
    std::fs::write(root.join("source.json"), layout("Per-user key").to_string()).expect("input");
    assert!(
        run(&["render", &path("source.json"), "-o", &path("source.pdf"), "--quiet"], &[])
            .status
            .success()
    );
    std::fs::write(
        root.join("selectors.json"),
        json!({"version": 1, "selectors": [{"type": "page", "page": 1}]}).to_string(),
    )
    .expect("selectors");

    // Without --plan-key-file, plan and apply share a key made on first use under HOME.
    let with_home = [("HOME", home.as_path())];
    let planned = run(
        &["redact", "plan", &path("source.pdf"), &path("selectors.json"), &path("plan.json")],
        &with_home,
    );
    assert!(planned.status.success(), "{}", String::from_utf8_lossy(&planned.stderr));
    let key = home.join(".config/pressjet/redaction-plan.key");
    let metadata = std::fs::metadata(&key).expect("the user's key");
    assert_eq!((metadata.len(), metadata.permissions().mode() & 0o777), (32, 0o600));
    let applied = run(
        &["redact", "apply", &path("source.pdf"), &path("plan.json"), &path("a.pdf")],
        &with_home,
    );
    assert!(applied.status.success(), "{}", String::from_utf8_lossy(&applied.stderr));

    // XDG_CONFIG_HOME takes precedence, with a key of its own.
    let config = root.join("config");
    let other = run(
        &["redact", "apply", &path("source.pdf"), &path("plan.json"), &path("b.pdf")],
        &[("HOME", home.as_path()), ("XDG_CONFIG_HOME", config.as_path())],
    );
    assert!(String::from_utf8_lossy(&other.stderr).contains("another plan key"));
    assert!(config.join("pressjet/redaction-plan.key").exists());

    // A key that other users can read is refused; an explicit one only draws a warning.
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let open = run(
        &["redact", "apply", &path("source.pdf"), &path("plan.json"), &path("c.pdf")],
        &with_home,
    );
    assert!(!open.status.success());
    assert!(String::from_utf8_lossy(&open.stderr).contains("chmod 600"));
    let explicit = run(
        &[
            "redact",
            "apply",
            &path("source.pdf"),
            &path("plan.json"),
            &path("d.pdf"),
            "--plan-key-file",
            key.to_str().expect("a path"),
        ],
        &[],
    );
    assert!(explicit.status.success(), "{}", String::from_utf8_lossy(&explicit.stderr));
    assert!(String::from_utf8_lossy(&explicit.stderr).contains("warning"));

    // The key's folder must not be changeable by others, and the key must not be a link.
    let folder = key.parent().expect("a folder").to_path_buf();
    let apply = |output: &str| {
        run(
            &["redact", "apply", &path("source.pdf"), &path("plan.json"), &path(output)],
            &with_home,
        )
    };
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o770)).expect("chmod");
    let shared = apply("f.pdf");
    assert!(!shared.status.success());
    assert!(String::from_utf8_lossy(&shared.stderr).contains("chmod 700"));
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    let real = folder.join("real.key");
    std::fs::rename(&key, &real).expect("rename");
    std::os::unix::fs::symlink(&real, &key).expect("symlink");
    let linked = apply("g.pdf");
    assert!(!linked.status.success() && !root.join("g.pdf").exists());
    std::fs::remove_file(&key).expect("unlink");
    std::fs::rename(&real, &key).expect("rename");

    // A probe left by an interrupted run is removed; a key in a folder this user cannot
    // write is still used.
    let stale = folder.join(".owner-999999999");
    let probe = std::fs::File::create(&stale).expect("probe");
    probe
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .expect("mtime");
    drop(probe);
    // A process that writes into the folder whatever its mode, such as the superuser or one with
    // CAP_DAC_OVERRIDE, never sees it read-only: a probe file it can still create shows that.
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).expect("chmod");
    let writable_probe = folder.join(".writable-probe");
    let still_writable = std::fs::File::create(&writable_probe).is_ok();
    if still_writable {
        std::fs::remove_file(&writable_probe).expect("remove the probe");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        eprintln!("note: the folder is still writable at mode 500; skipped the read-only checks");
    } else {
        let read_only = apply("h.pdf");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        assert!(read_only.status.success(), "{}", String::from_utf8_lossy(&read_only.stderr));
        assert!(stale.exists(), "nothing can be removed from a read-only folder");
    }
    assert!(apply("i.pdf").status.success());
    assert!(!stale.exists());

    // Without HOME the flag is required.
    let homeless =
        run(&["redact", "apply", &path("source.pdf"), &path("plan.json"), &path("e.pdf")], &[]);
    assert!(String::from_utf8_lossy(&homeless.stderr).contains("--plan-key-file"));
    assert!(!root.join("e.pdf").exists());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn redaction_runs_in_a_child_process_that_stops_at_its_limits() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("pressjet-redaction-limits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("a folder");
    let path = |name: &str| root.join(name).to_str().expect("a path").to_owned();
    let run = |args: &[&str], variables: &[(&str, &str)]| {
        let mut command = Command::new(BINARY);
        command.env_clear().args(args);
        for (name, value) in variables {
            command.env(name, value);
        }
        command.output().expect("runs")
    };
    // A 2 000 pt square page, whose rendering at two pixels per point takes 64 MB.
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 2000 2000] /Contents 4 0 R >>".to_owned(),
        "<< /Length 23 >>\nstream\n0 0 1 rg 0 0 50 50 re f\nendstream".to_owned(),
    ];
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
    }
    let table = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    std::fs::write(root.join("source.pdf"), pdf).expect("input");
    std::fs::write(
        root.join("regions.json"),
        json!([{"page": 1, "x": 10, "y": 10, "width": 50, "height": 20}]).to_string(),
    )
    .expect("regions");
    let redact = |output: &str, variables: &[(&str, &str)]| {
        run(&["redact", &path("source.pdf"), &path("regions.json"), &path(output)], variables)
    };

    // With the default limits the child renders the page and the parent publishes it.
    let done = redact("done.pdf", &[]);
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    assert!(root.join("done.pdf").exists());

    // Sixteen megabytes cannot hold the rendered page: the child ends, the command refuses
    // with its own code, and nothing is written.
    let starved = redact("starved.pdf", &[("PRESSJET_REDACTION_HEAP_MB", "16")]);
    assert!(!starved.status.success());
    let message = String::from_utf8_lossy(&starved.stderr);
    assert!(message.contains("redaction_resources_exceeded"), "{message}");
    assert!(!root.join("starved.pdf").exists());
    let leftovers = std::fs::read_dir(&root)
        .expect("a listing")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0);

    let _ = std::fs::remove_dir_all(&root);
}

const SIGNING_KEYS: &str = include_str!("../../../spec/fixtures/envelope/keys.json");
const SIGNER_P12: &[u8] = include_bytes!("../../../spec/fixtures/test-signer.p12");
const OWN_PDF: &[u8] = include_bytes!("../../../spec/fixtures/stamp/chrome.pdf");
const SIGNING_OPERATIONS: [&str; 10] = [
    "prepare",
    "open",
    "view",
    "decide",
    "revoke",
    "seal",
    "void",
    "void-copy",
    "effects",
    "verify",
];

/// A server with the phase 2 test key ring, the test certificate and `extra` on top.
fn signing_server(extra: &[(&str, &str)]) -> Server {
    let certificate = STANDARD.encode(SIGNER_P12);
    let mut variables = vec![
        ("PRESSJET_SIGNING_KEYS", SIGNING_KEYS),
        ("PRESSJET_SIGNING_P12_BASE64", certificate.as_str()),
        ("PRESSJET_SIGNING_P12_PASSPHRASE", "pressjet-test"),
    ];
    variables.extend_from_slice(extra);
    Server::start(&variables)
}

/// A solid red RGBA PNG, written by hand: one stored deflate block, no compression.
fn png(width: u32, height: u32) -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }
    fn chunk(target: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        target.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = target.len();
        target.extend_from_slice(kind);
        target.extend_from_slice(data);
        let crc = crc32(&target[start..]);
        target.extend_from_slice(&crc.to_be_bytes());
    }

    // Each row is the filter byte 0, then its pixels.
    let row: Vec<u8> = std::iter::once(0).chain([255, 0, 0, 255].repeat(width as usize)).collect();
    let rows = row.repeat(height as usize);
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = rows.chunks(u16::MAX as usize).peekable();
    while let Some(block) = blocks.next() {
        zlib.push(u8::from(blocks.peek().is_none()));
        let length = u16::try_from(block.len()).expect("a bounded DEFLATE block");
        zlib.extend_from_slice(&length.to_le_bytes());
        zlib.extend_from_slice(&(!length).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &rows {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut image, b"IHDR", &header);
    chunk(&mut image, b"IDAT", &zlib);
    chunk(&mut image, b"IEND", &[]);
    image
}

fn two_signature_fields() -> Value {
    json!([
        {"role": "cliente", "mark": "signature", "page": 1, "x": 50, "y": 20, "width": 200, "height": 20},
        {"role": "empresa", "mark": "signature", "page": 1, "x": 50, "y": 44, "width": 200, "height": 20},
    ])
}

fn invite_token(transition: &Value, email: &str) -> String {
    transition["effects"]
        .as_array()
        .expect("effects")
        .iter()
        .find(|effect| effect["kind"] == "invite" && effect["email"] == email)
        .unwrap_or_else(|| panic!("no invitation for {email}: {transition}"))["token"]
        .as_str()
        .expect("a token")
        .to_owned()
}

fn acceptance(view: &Value, name: &str, prior: Option<&str>) -> Value {
    json!({
        "action": "accept",
        "name": name,
        "revisionId": view["revisionId"],
        "pdfSha256": view["pdfSha256"],
        "priorAcceptanceId": prior,
        "consentVersion": view["consentVersion"],
        "consent": true,
    })
}

/// Posts one signing operation and expects a 200 JSON answer.
fn signing_ok(server: &Server, operation: &str, input: &Value) -> Value {
    let reply = server.post(&format!("/v1/signing/{operation}"), input);
    assert_eq!(reply.status, 200, "{operation}: {}", String::from_utf8_lossy(&reply.body));
    assert_eq!(reply.header("content-type"), "application/json");
    reply.json()
}

fn own_revision(server: &Server) -> Value {
    let input = json!({"pdf": STANDARD.encode(OWN_PDF), "fields": two_signature_fields()});
    signing_ok(server, "prepare", &input)["revision"].clone()
}

fn opened(server: &Server) -> Value {
    let input = json!({
        "revision": own_revision(server),
        "recipients": ["a@example.test", "b@example.test"],
    });
    signing_ok(server, "open", &input)
}

/// A signing answer is held like a rendered one: its request stays admitted, and its bytes count
/// against the key's share of the in-flight response budget, until the client has taken it.
#[test]
fn a_signing_answer_holds_its_admission_and_byte_budget_until_it_is_read() {
    let share = (20 * MIB).to_string();
    let server = signing_server(&[
        ("PRESSJET_MAX_QUEUE", "8"),
        ("PRESSJET_MAX_REQUEST_BYTES", "33554432"),
        ("PRESSJET_MAX_RESPONSE_BYTES", &share),
        ("PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES_PER_KEY", &share),
    ]);

    // A revoked envelope over a 12 MiB PDF, whose voided copy is a 16 MiB base64 answer.
    let pdf = large_pdf("void", 12 * MIB, 612);
    let fields = two_signature_fields();
    let revision =
        signing_ok(&server, "prepare", &json!({"pdf": STANDARD.encode(&pdf), "fields": fields}));
    let input = json!({
        "revision": revision["revision"],
        "recipients": ["a@example.test", "b@example.test"],
    });
    let opened = signing_ok(&server, "open", &input);
    let revoked = signing_ok(&server, "revoke", &json!({"envelope": opened["envelope"]}));
    let copy = json!({"envelope": revoked["envelope"], "pdf": STANDARD.encode(&pdf)});
    let mut held = Raw::send(&server, "/v1/signing/void-copy", copy.to_string().as_bytes());

    assert_eq!(held.status, 200);
    assert!(held.length() > 16 * MIB, "{}", held.length());

    // The answer is still being written: its request is in progress and its bytes are held. The
    // admissions of the answers read before it are released once their connections finish, so
    // wait for those, never letting the held one go.
    let deadline = Instant::now() + Duration::from_secs(10);

    loop {
        let admitted = server.metric("pressjet_requests_admitted");

        assert!(admitted >= 1.0, "the held answer's admission was released before it was read");
        if admitted == 1.0 {
            break;
        }
        assert!(Instant::now() < deadline, "earlier answers kept {admitted} admissions");
        thread::sleep(Duration::from_millis(20));
    }

    // Another answer from the same key does not fit beside it in the key's share.
    let mut second = Raw::send(&server, "/v1/merge", &large_merge("while held", 4));
    let answer = second.read(second.length());
    let problem: Value = serde_json::from_slice(&answer).expect("a problem");

    assert_eq!((second.status, problem["code"].as_str()), (429, Some("rate_limited")));
    assert!(
        problem["detail"].as_str().expect("a detail").contains("bytes of answers"),
        "{problem}"
    );

    // Once the client has the whole answer, the admission and the bytes are free again.
    assert_eq!(held.finish(0), held.length());

    let deadline = Instant::now() + Duration::from_secs(10);

    while server.metric("pressjet_requests_admitted") != 0.0 {
        assert!(Instant::now() < deadline, "the admission was released");
        thread::sleep(Duration::from_millis(20));
    }

    let mut third = Raw::send(&server, "/v1/merge", &large_merge("after", 4));

    assert_eq!(third.status, 200);
    assert_eq!(third.finish(0), third.length());
}

#[test]
fn signing_operations_run_a_whole_agreement() {
    let server = signing_server(&[]);
    let info = server.request("GET", "/v1/info", None, &[]).json();
    assert!(info["operations"].as_array().unwrap().contains(&json!("signing")));

    let mut events: Vec<Value> = Vec::new();
    let opened = opened(&server);
    events.extend(opened["events"].as_array().unwrap().clone());
    let mut envelope = opened["envelope"].clone();
    let first = invite_token(&opened, "a@example.test");

    let view = signing_ok(&server, "view", &json!({"envelope": envelope, "token": first}));
    assert_eq!((view["role"].as_str(), view["status"].as_str()), (Some("cliente"), Some("open")));

    // The first signer draws a signature.
    let drawn = png(40, 20);
    let decided = signing_ok(
        &server,
        "decide",
        &json!({
            "envelope": envelope,
            "token": first,
            "decision": acceptance(&view, "Ana Ruiz", None),
            "client": {"ipAddress": "203.0.113.9", "userAgent": "Mozilla/5.0"},
            "signatureImage": STANDARD.encode(&drawn),
        }),
    );
    let receipt = decided["receipt"]["receiptId"].as_str().expect("a receipt").to_owned();
    let transition = &decided["transition"];
    events.extend(transition["events"].as_array().unwrap().clone());
    envelope = transition["envelope"].clone();
    let second = invite_token(transition, "b@example.test");

    // The second signer types a name.
    let view = signing_ok(&server, "view", &json!({"envelope": envelope, "token": second}));
    assert_eq!(view["priorAcceptance"]["receiptId"], receipt);
    let decided = signing_ok(
        &server,
        "decide",
        &json!({
            "envelope": envelope,
            "token": second,
            "decision": acceptance(&view, "Luis Prado", Some(&receipt)),
        }),
    );
    let transition = &decided["transition"];
    events.extend(transition["events"].as_array().unwrap().clone());
    envelope = transition["envelope"].clone();
    assert_eq!(envelope["status"], "finalizing");

    let sealed = signing_ok(
        &server,
        "seal",
        &json!({
            "envelope": envelope,
            "pdf": STANDARD.encode(OWN_PDF),
            "images": [STANDARD.encode(&drawn)],
        }),
    );
    let pdf = STANDARD.decode(sealed["pdf"].as_str().expect("a PDF")).expect("base64");
    assert!(pdf.starts_with(b"%PDF-"));
    let evidence = STANDARD.decode(sealed["evidence"].as_str().expect("evidence")).expect("base64");
    assert!(!evidence.is_empty());
    events.extend(sealed["transition"]["events"].as_array().unwrap().clone());
    envelope = sealed["transition"]["envelope"].clone();
    assert_eq!(envelope["status"], "available");

    let voided =
        signing_ok(&server, "void", &json!({"envelope": envelope, "reason": "Signed by mistake"}));
    events.extend(voided["events"].as_array().unwrap().clone());
    envelope = voided["envelope"].clone();
    assert_eq!(envelope["status"], "voided");

    let copy = signing_ok(
        &server,
        "void-copy",
        &json!({"envelope": envelope, "pdf": sealed["pdf"], "label": "VOID"}),
    );
    let copy = STANDARD.decode(copy["pdf"].as_str().expect("a PDF")).expect("base64");
    assert!(copy.starts_with(b"%PDF-"));

    let owed = signing_ok(&server, "effects", &json!({"envelope": envelope}));
    assert!(owed["effects"].is_array());

    let verified = signing_ok(&server, "verify", &json!({"envelope": envelope, "events": events}));
    assert_eq!(verified, json!({"valid": true}));
}

#[test]
fn signing_errors_keep_their_codes_and_details() {
    let server = signing_server(&[]);

    let mut tampered = opened(&server)["envelope"].clone();
    tampered["status"] = json!("revoked");
    let reply = server.post("/v1/signing/effects", &json!({"envelope": tampered}));
    assert_eq!(reply.status, 422);
    assert_eq!(reply.header("content-type"), "application/problem+json");
    let problem = reply.json();
    assert_eq!(problem["code"], "envelope_seal_invalid");
    assert_eq!(problem["status"], 422);
    assert_eq!(problem["title"], "The envelope was changed outside PressJet");
    assert!(problem["requestId"].as_str().is_some_and(|id| !id.is_empty()));
    assert!(problem.get("detail").is_none());

    let recipients: Vec<String> = (0..33).map(|n| format!("s{n}@example.test")).collect();
    let reply = server.post(
        "/v1/signing/open",
        &json!({"revision": own_revision(&server), "recipients": recipients}),
    );
    assert_eq!(reply.status, 422);
    let problem = reply.json();
    assert_eq!(problem["code"], "signer_count_invalid");
    assert_eq!(problem["max"], 32);
    assert!(problem.get("details").is_none());

    // A refused input names its reason in `detail`.
    let reply = server.post("/v1/signing/effects", &json!({"envelope": tampered, "extra": 1}));
    assert_eq!(reply.status, 400);
    assert_eq!(reply.json()["code"], "invalid_request");
    assert!(reply.json()["detail"].is_string());

    // A body that is not JSON never reaches a worker.
    let authorization = format!("Bearer {KEY}");
    let reply = server.request(
        "POST",
        "/v1/signing/effects",
        Some(b"not json"),
        &[("authorization", &authorization), ("content-type", "application/json")],
    );
    assert_eq!(reply.status, 400);
    assert_eq!(reply.json()["code"], "invalid_request");
}

/// The standard error of a start that fails within ten seconds, or `None` when it keeps running.
fn boot_failure(variables: &[(&str, &str)]) -> Option<String> {
    let variables: Vec<(&str, &std::ffi::OsStr)> =
        variables.iter().map(|(name, value)| (*name, std::ffi::OsStr::new(*value))).collect();
    boot_failure_os(&variables)
}

fn boot_failure_os(variables: &[(&str, &std::ffi::OsStr)]) -> Option<String> {
    let mut command = Command::new(BINARY);
    command
        .env_clear()
        .env("PRESSJET_HOST", "127.0.0.1")
        .env("PRESSJET_PORT", "0")
        .env("PRESSJET_WORKERS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for (name, value) in variables {
        command.env(name, value);
    }
    let mut child = command.spawn().expect("the binary runs");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().expect("a status") {
            let mut stderr = String::new();
            child.stderr.take().expect("stderr").read_to_string(&mut stderr).expect("text");
            return (!status.success()).then_some(stderr);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn signing_needs_a_secret_key_and_a_key_ring() {
    let certificate = STANDARD.encode(SIGNER_P12);
    let server = Server::start(&[
        ("PRESSJET_SIGNING_P12_BASE64", certificate.as_str()),
        ("PRESSJET_SIGNING_P12_PASSPHRASE", "pressjet-test"),
    ]);
    for operation in SIGNING_OPERATIONS {
        let reply = server.post(&format!("/v1/signing/{operation}"), &json!({}));
        assert_eq!(reply.status, 501, "{operation}");
        assert_eq!(reply.json()["code"], "signing_keys_not_configured", "{operation}");
    }
    let info = server.request("GET", "/v1/info", None, &[]).json();
    assert!(!info["operations"].as_array().unwrap().contains(&json!("signing")));
    assert!(info["operations"].as_array().unwrap().contains(&json!("sign")));

    // A secret key may sign envelopes only when it lists `signing`.
    let directory = std::env::temp_dir().join(format!("pressjet-signing-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("a directory");
    let file = directory.join("keys.json");
    let (without, mut without_entry) = new_key(&["--id", "without"]);
    let (with, mut with_entry) = new_key(&["--id", "with"]);
    without_entry["operations"] = json!(["generate"]);
    with_entry["operations"] = json!(["signing"]);
    std::fs::write(&file, json!({ "keys": [without_entry, with_entry] }).to_string())
        .expect("the key file");
    let path = file.to_str().expect("a path");
    let keyed = signing_server(&[("PRESSJET_API_KEYS_FILE", path)]);
    let body = json!({"pdf": STANDARD.encode(OWN_PDF), "fields": two_signature_fields()});
    let denied = keyed.post_as(&without, "/v1/signing/prepare", &body, &[]);
    assert_eq!(denied.status, 403);
    assert_eq!(denied.json()["code"], "forbidden");
    assert_eq!(keyed.post_as(&with, "/v1/signing/prepare", &body, &[]).status, 200);
    drop(keyed);

    // A browser key that lists `signing` stops the start.
    let (_, mut browser) = new_key(&["--id", "browser", "--publishable"]);
    browser["allowedOrigins"] = json!(["https://app.example.com"]);
    browser["operations"] = json!(["signing"]);
    std::fs::write(&file, json!({ "keys": [browser] }).to_string()).expect("the key file");
    let refused = boot_failure(&[("PRESSJET_API_KEYS_FILE", path)]).expect("a refused start");
    assert!(refused.contains("cannot sign envelopes"), "{refused}");

    // The key ring is checked when the server starts.
    let ring = directory.join("ring.json");
    std::fs::write(&ring, SIGNING_KEYS).expect("the ring file");
    let ring = ring.to_str().expect("a path");
    let both = boot_failure(&[
        ("PRESSJET_API_KEY", KEY),
        ("PRESSJET_SIGNING_KEYS", SIGNING_KEYS),
        ("PRESSJET_SIGNING_KEYS_FILE", ring),
    ])
    .expect("both is refused");
    assert!(both.contains("PRESSJET_SIGNING_KEYS_FILE"), "{both}");
    let broken = boot_failure(&[("PRESSJET_API_KEY", KEY), ("PRESSJET_SIGNING_KEYS", "{}")])
        .expect("an invalid ring is refused");
    assert!(broken.contains("PRESSJET_SIGNING_KEYS"), "{broken}");
    assert!(broken.contains("\"current\""), "{broken}");
    // The reason names the defect and never quotes the file.
    let duplicate = r#"{"current": "a", "keys": {"a": "SECRET-LEAK-ONE", "a": "SECRET-LEAK-TWO"}}"#;
    let twice = boot_failure(&[("PRESSJET_API_KEY", KEY), ("PRESSJET_SIGNING_KEYS", duplicate)])
        .expect("a repeated key id is refused");
    assert!(twice.contains("appears twice") && !twice.contains("SECRET-LEAK"), "{twice}");
    let short = r#"{"current": "a", "keys": {"a": "SECRET-LEAK"}}"#;
    let short = boot_failure(&[("PRESSJET_API_KEY", KEY), ("PRESSJET_SIGNING_KEYS", short)])
        .expect("a short secret is refused");
    assert!(short.contains("32 bytes") && !short.contains("SECRET-LEAK"), "{short}");
    let missing = boot_failure(&[
        ("PRESSJET_API_KEY", KEY),
        ("PRESSJET_SIGNING_KEYS_FILE", "/nonexistent/pressjet-ring.json"),
    ])
    .expect("a missing ring file is refused");
    assert!(missing.contains("PRESSJET_SIGNING_KEYS_FILE"), "{missing}");
    let blank = boot_failure(&[("PRESSJET_API_KEY", KEY), ("PRESSJET_SIGNING_KEYS", "  \n")])
        .expect("a blank ring is refused");
    assert!(blank.contains("PRESSJET_SIGNING_KEYS"), "{blank}");
    for name in ["PRESSJET_SIGNING_KEYS", "PRESSJET_SIGNING_KEYS_FILE"] {
        use std::os::unix::ffi::OsStrExt;
        let not_unicode = std::ffi::OsStr::from_bytes(b"{\xff}");
        let refused = boot_failure_os(&[("PRESSJET_API_KEY", KEY.as_ref()), (name, not_unicode)])
            .unwrap_or_else(|| panic!("{name} that is not Unicode is refused"));
        assert!(refused.contains(name), "{refused}");
    }

    let _ = std::fs::remove_dir_all(&directory);
}

/// Identical requests over HTTP each render. Their bodies differ by the server's clock, so this
/// does not prove the cache bypass: `pool::frame_tests` covers that with identical jobs.
#[test]
fn identical_signing_requests_each_render() {
    let directory =
        std::env::temp_dir().join(format!("pressjet-signing-cache-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("a directory");
    let ring = directory.join("ring.json");
    std::fs::write(&ring, SIGNING_KEYS).expect("the ring file");
    let server = Server::start(&[("PRESSJET_SIGNING_KEYS_FILE", ring.to_str().expect("a path"))]);

    let envelope = opened(&server)["envelope"].clone();
    let body = json!({"envelope": envelope});
    for _ in 0..2 {
        let reply = server.post("/v1/signing/effects", &body);
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        assert_eq!(reply.header("x-pressjet-served"), "rendered");
    }

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn unknown_signing_routes_are_not_found() {
    let server = signing_server(&[]);
    let reply = server.post("/v1/signing/delete", &json!({}));
    assert_eq!(reply.status, 404);
    assert_eq!(reply.json()["code"], "not_found");
    let authorization = format!("Bearer {KEY}");
    let reply =
        server.request("GET", "/v1/signing/view", None, &[("authorization", &authorization)]);
    assert_eq!(reply.status, 405);
    assert_eq!(reply.json()["code"], "method_not_allowed");
}

#[test]
fn seal_without_a_certificate_is_not_configured() {
    let server = Server::start(&[("PRESSJET_SIGNING_KEYS", SIGNING_KEYS)]);
    for operation in ["seal", "void-copy"] {
        let reply = server.post(&format!("/v1/signing/{operation}"), &json!({}));
        assert_eq!(reply.status, 501, "{operation}");
        assert_eq!(reply.json()["code"], "signing_not_configured", "{operation}");
    }
    let opened = opened(&server);
    assert_eq!(opened["envelope"]["status"], "open");
}

#[test]
fn signing_prepares_a_registry_template_by_its_digest() {
    let template = include_str!("../../../examples/signing/servicio.template.json");
    let digest: String = {
        use sha2::{Digest, Sha256};
        Sha256::digest(template.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
    };
    let directory =
        std::env::temp_dir().join(format!("pressjet-signing-templates-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("a directory");
    std::fs::write(directory.join("servicio.template.json"), template).expect("the template");
    let server = signing_server(&[("PRESSJET_TEMPLATE_DIR", directory.to_str().expect("a path"))]);

    let prepared = signing_ok(
        &server,
        "prepare",
        &json!({"templateId": "servicio", "templateSha256": digest, "data": {"clausulas": "Pay."}}),
    );
    assert_eq!(prepared["revision"]["templateSha256"], digest.as_str());
    let pdf = STANDARD.decode(prepared["pdf"].as_str().expect("a PDF")).expect("base64");
    assert!(pdf.starts_with(b"%PDF-"));

    let changed = server.post(
        "/v1/signing/prepare",
        &json!({"templateId": "servicio", "templateSha256": "0".repeat(64), "data": {}}),
    );
    assert_eq!((changed.status, changed.json()["code"].as_str()), (409, Some("template_changed")));

    let unknown = server.post("/v1/signing/prepare", &json!({"templateId": "absent", "data": {}}));
    assert_eq!((unknown.status, unknown.json()["code"].as_str()), (404, Some("not_found")));

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn prepare_with_both_inputs_is_a_bad_request_not_a_registry_miss() {
    // No registry at all: a template lookup would answer 404.
    let server = signing_server(&[]);
    let reply = server.post(
        "/v1/signing/prepare",
        &json!({
            "templateId": "absent",
            "pdf": STANDARD.encode(OWN_PDF),
            "fields": two_signature_fields(),
        }),
    );
    assert_eq!((reply.status, reply.json()["code"].as_str()), (400, Some("invalid_request")));
}

#[test]
fn an_unreadable_pdf_is_invalid_document_with_its_fixed_text() {
    let server = signing_server(&[]);
    let reply = server.post(
        "/v1/signing/prepare",
        &json!({"pdf": STANDARD.encode(b"not a pdf"), "fields": two_signature_fields()}),
    );
    let problem = reply.json();
    assert_eq!(problem["code"], "invalid_document", "{problem}");
    assert_eq!(problem["detail"], "Invalid PDF");
}

#[test]
fn a_wrong_typed_input_does_not_echo_the_client_value() {
    let server = signing_server(&[]);
    let reply = server.post(
        "/v1/signing/open",
        &json!({"revision": own_revision(&server), "recipients": "ana@example.test"}),
    );
    assert_eq!(reply.status, 400);
    let problem = reply.json();
    assert!(!problem.to_string().contains("ana@example.test"), "{problem}");
}

/// Runs `pressjet inspect` on a file written to a fresh directory.
fn inspect_run(name: &str, text: &str, arguments: &[&str]) -> (std::process::Output, PathBuf) {
    let directory = std::env::temp_dir().join(format!(
        "pressjet-inspect-{}-{}",
        std::process::id(),
        name.replace('.', "-")
            + &arguments.iter().map(|argument| argument.len().to_string()).collect::<String>()
    ));

    std::fs::create_dir_all(&directory).expect("a directory");

    let input = directory.join(name);

    std::fs::write(&input, text).expect("the input");

    let output = Command::new(BINARY)
        .arg("inspect")
        .arg(&input)
        .args(arguments)
        .current_dir(&directory)
        .output()
        .expect("inspect runs");

    (output, directory)
}

fn three_page_layout() -> String {
    slow("Invoice", 3)["layout"].to_string()
}

#[test]
fn inspect_prints_sections() {
    let (output, directory) = inspect_run("invoice.json", &three_page_layout(), &[]);
    let text = String::from_utf8_lossy(&output.stdout);

    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    for section in ["Pages", "Breaks", "Timings", "Fonts"] {
        assert!(text.lines().any(|line| line == section), "{section}: {text}");
    }
    assert!(text.contains("612"), "{text}");
    // Breaks name their node by the pointer the node table's parent links spell.
    let breaks: Vec<&str> = text.lines().filter(|line| line.starts_with("  page ")).collect();
    assert!(!breaks.is_empty(), "{text}");
    assert!(breaks.iter().all(|line| line.contains(" at /children/0/children/")), "{text}");
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn inspect_json_report_is_versioned() {
    let (output, directory) = inspect_run("invoice.json", &three_page_layout(), &["--json-report"]);
    let report: Value = serde_json::from_slice(&output.stdout).expect("a JSON report");

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(report["version"], 1);
    assert_eq!(report["pages"].as_array().map(Vec::len), Some(3));
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn inspect_html_has_sources() {
    let (output, directory) = inspect_run(
        "two.html",
        "<!DOCTYPE html>\n<body>\n<p>One</p>\n<p>Two</p>\n</body>\n",
        &["--json-report"],
    );
    let report: Value = serde_json::from_slice(&output.stdout).expect("a JSON report");
    let nodes = report["nodes"].as_object().expect("nodes");

    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(report.get("sources").is_none());
    assert!(nodes.values().any(|node| node["line"] == 3 && node["tag"] == "p"), "{nodes:?}");
    assert!(nodes.values().any(|node| node["line"] == 4 && node["tag"] == "p"), "{nodes:?}");
    let _ = std::fs::remove_dir_all(directory);
}

/// The command line and the WebAssembly renderer inspect the HTML fixture to the same report:
/// both compare theirs, timings left out, with the committed golden one, which the WebAssembly
/// consumer test reads. `PRESSJET_UPDATE_GOLDEN=1` writes it again.
#[test]
fn inspect_html_matches_the_golden_report() {
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/inspection");
    let golden_path = format!("{fixtures}/statement.inspection.json");
    let output = Command::new(BINARY)
        .args(["inspect", &format!("{fixtures}/statement.html"), "--json-report"])
        .output()
        .expect("inspect runs");
    let mut report: Value = serde_json::from_slice(&output.stdout).expect("a JSON report");

    // The bar wider than the page is an `outside_page` error, so the command exits 1.
    assert_eq!(output.status.code(), Some(1), "{}", String::from_utf8_lossy(&output.stderr));
    report.as_object_mut().expect("a report").shift_remove("timings");
    if std::env::var_os("PRESSJET_UPDATE_GOLDEN").is_some() {
        let text = serde_json::to_string_pretty(&report).expect("JSON") + "\n";

        std::fs::write(&golden_path, text).expect("the golden report");
    }

    let golden: Value =
        serde_json::from_str(&std::fs::read_to_string(&golden_path).expect("the golden report"))
            .expect("JSON");
    let codes: Vec<&str> = report["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter_map(|finding| finding["code"].as_str())
        .collect();

    // Errors precede compiler warnings.
    assert_eq!(codes.first(), Some(&"outside_page"), "{codes:?}");
    assert!(codes.contains(&"ignored_css"), "{codes:?}");
    assert!(report["pages"].as_array().is_some_and(|pages| pages.len() > 1));
    assert!(report == golden, "the inspection of statement.html differs from {golden_path}");
}

#[test]
fn inspect_pages_range() {
    let (output, directory) =
        inspect_run("invoice.json", &three_page_layout(), &["--json-report", "--pages", "2-2"]);
    let report: Value = serde_json::from_slice(&output.stdout).expect("a JSON report");
    let pages = report["pages"].as_array().expect("pages");

    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0]["number"], 2);

    let (refused, other) = inspect_run("invoice.json", &three_page_layout(), &["--pages", "3-2"]);

    assert_eq!(refused.status.code(), Some(2));
    let _ = std::fs::remove_dir_all(directory);
    let _ = std::fs::remove_dir_all(other);
}

/// A refusal that is not among the findings is printed with them.
#[test]
fn render_says_why_it_refuses_a_document_with_other_errors() {
    let wide = node("view", json!({ "style": { "width": 2000, "height": 10 } }), vec![]);
    let field = node(
        "field",
        json!({
            "name": "q", "kind": "text", "label": "Query",
            "style": { "position": "absolute", "left": 900, "top": 20, "width": 90, "height": 20 },
        }),
        vec![],
    );
    let page = node("page", json!({ "size": "LETTER" }), vec![wide, field]);
    let directory = std::env::temp_dir().join(format!("pressjet-refusal-{}", std::process::id()));
    let input = directory.join("form.json");

    std::fs::create_dir_all(&directory).expect("a directory");
    std::fs::write(&input, node("document", json!({}), vec![page]).to_string()).expect("the input");

    let output = Command::new(BINARY)
        .arg("render")
        .arg(&input)
        .arg("-o")
        .arg(directory.join("form.pdf"))
        .output()
        .expect("render runs");
    let text = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(text.contains("outside_page"), "{text}");
    assert!(text.contains("the document cannot be rendered: "), "{text}");
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn inspect_errors_exit_1() {
    let wide = node(
        "page",
        json!({ "size": "LETTER" }),
        vec![node("view", json!({ "style": { "width": 2000, "height": 10 } }), vec![])],
    );
    let layout = node("document", json!({}), vec![wide]).to_string();
    let (output, directory) = inspect_run("wide.json", &layout, &["-o", "wide.pdf"]);
    let text = String::from_utf8_lossy(&output.stdout);

    assert_eq!(output.status.code(), Some(1), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(text.contains("outside_page"), "{text}");
    assert!(std::fs::read(directory.join("wide.pdf")).expect("the PDF").starts_with(b"%PDF-"));

    let (missing, other) = inspect_run("wide.json", &layout, &["--html", "--json"]);

    assert_eq!(missing.status.code(), Some(2));
    let _ = std::fs::remove_dir_all(directory);
    let _ = std::fs::remove_dir_all(other);
}

struct DevServer(std::process::Child);

impl Drop for DevServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn dev_get(authority: &str, host: &str, path: &str) -> (u16, String) {
    use std::io::Write;
    use std::net::TcpStream;

    let mut stream = TcpStream::connect(authority).expect("the dev server");

    write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n")
        .expect("a request");

    let mut reply = String::new();

    stream.read_to_string(&mut reply).expect("a reply");

    let status = reply.split(' ').nth(1).and_then(|code| code.parse().ok()).expect("a status");
    let body = reply.split_once("\r\n\r\n").map_or("", |(_, body)| body).to_owned();

    (status, body)
}

#[test]
fn dev_inspection_route() {
    let directory =
        std::env::temp_dir().join(format!("pressjet-dev-inspect-{}", std::process::id()));

    std::fs::create_dir_all(&directory).expect("a directory");
    std::fs::write(directory.join("doc.json"), three_page_layout()).expect("the input");

    let mut child = Command::new(BINARY)
        .args(["dev", "doc.json", "--json"])
        .current_dir(&directory)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("dev runs");
    let mut line = String::new();

    std::io::BufReader::new(child.stdout.take().expect("stdout"))
        .read_line(&mut line)
        .expect("the address");

    let _guard = DevServer(child);
    let address = line.trim().trim_start_matches("http://").trim_end_matches('/');
    let (authority, token) = address.split_once('/').expect("an authority and a token");
    let status = || {
        let (code, body) = dev_get(authority, authority, &format!("/{token}/status"));

        assert_eq!(code, 200);
        serde_json::from_str::<Value>(&body).expect("a status")
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let revision = loop {
        let status = status();

        if let Some(revision) = status["pdfRevision"].as_u64() {
            break revision;
        }
        assert!(Instant::now() < deadline, "no revision: {status}");
        thread::sleep(Duration::from_millis(50));
    };

    let (code, body) = dev_get(authority, authority, &format!("/{token}/inspection/{revision}"));
    let report: Value = serde_json::from_str(&body).expect("the inspection");

    assert_eq!(code, 200, "{body}");
    assert_eq!(report["version"], 1);
    assert_eq!(report["pages"].as_array().map(Vec::len), Some(3));

    let again = dev_get(authority, authority, &format!("/{token}/inspection/{revision}")).1;

    assert_eq!(
        serde_json::from_str::<Value>(&again).expect("cached")["timings"],
        report["timings"]
    );
    assert_eq!(dev_get(authority, authority, &format!("/{token}/inspection/999")).0, 404);
    assert_eq!(dev_get(authority, authority, &format!("/wrong/inspection/{revision}")).0, 404);
    assert_eq!(dev_get(authority, authority, &format!("/inspection/{revision}")).0, 404);
    assert_eq!(
        dev_get(authority, "evil.example", &format!("/{token}/inspection/{revision}")).0,
        403
    );

    let _ = std::fs::remove_dir_all(directory);
}

const ONE_PIXEL_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

#[test]
fn inspect_reads_html_as_render_does() {
    let directory =
        std::env::temp_dir().join(format!("pressjet-inspect-same-{}", std::process::id()));

    std::fs::create_dir_all(&directory).expect("a directory");
    std::fs::write(directory.join("logo.png"), STANDARD.decode(ONE_PIXEL_PNG).expect("a PNG"))
        .expect("the image");
    std::fs::write(
        directory.join("doc.html"),
        "<!DOCTYPE html>\n<body>\n<p>Hello</p>\n<img src=\"logo.png\" width=\"40\" height=\"40\">\n</body>\n",
    )
    .expect("the input");

    let run = |arguments: &[&str]| {
        Command::new(BINARY)
            .args(arguments)
            .current_dir(&directory)
            .output()
            .expect("the command runs")
    };
    let rendered = run(&["render", "doc.html", "-o", "rendered.pdf", "--quiet"]);

    assert!(rendered.status.success(), "{}", String::from_utf8_lossy(&rendered.stderr));

    let expected = std::fs::read(directory.join("rendered.pdf")).expect("the PDF");

    // The extension and the explicit flag read the file the same way.
    for flags in [&["--html"][..], &[][..]] {
        let mut arguments = vec!["inspect", "doc.html", "--json-report", "-o", "inspected.pdf"];

        arguments.extend_from_slice(flags);

        let inspected = run(&arguments);
        let report: Value = serde_json::from_slice(&inspected.stdout).expect("a JSON report");

        assert_eq!(
            inspected.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&inspected.stderr)
        );
        let nodes = report["nodes"].as_object().expect("nodes");

        assert!(nodes.values().any(|node| node["tag"] == "p"), "{nodes:?}");
        assert_eq!(std::fs::read(directory.join("inspected.pdf")).expect("the PDF"), expected);
    }

    // The image made it into both PDFs.
    assert!(expected.windows(6).any(|window| window == b"/Image"));

    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn inspect_and_render_accept_the_same_large_html() {
    let html = format!("<!DOCTYPE html>\n<body>\n{}</body>\n", "<p>x</p>\n".repeat(6_000));
    let (inspected, directory) = inspect_run("large.html", &html, &["--json-report"]);
    let report: Value = serde_json::from_slice(&inspected.stdout).expect("a JSON report");
    let rendered = Command::new(BINARY)
        .args(["render", "large.html", "--quiet", "-o", "large.pdf"])
        .current_dir(&directory)
        .output()
        .expect("render runs");

    assert_eq!(inspected.status.code(), Some(0), "{}", String::from_utf8_lossy(&inspected.stderr));
    assert!(rendered.status.success(), "{}", String::from_utf8_lossy(&rendered.stderr));
    assert!(report["pages"].as_array().is_some_and(|pages| pages.len() > 10));
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn signs_again_validates_offline_and_encrypts() {
    let server = signing_server(&[]);
    let pdf = server.post("/v1/generate", &generate_body("Countersigned agreement"));
    assert_eq!(pdf.status, 200);
    let sign = |pdf: &[u8], name: &str| {
        server.post(
            "/v1/sign",
            &json!({ "version": 1, "pdf": STANDARD.encode(pdf), "signature": { "name": name, "reason": "Agreement" } }),
        )
    };
    let first = sign(&pdf.body, "First");
    assert_eq!(first.status, 200, "{}", String::from_utf8_lossy(&first.body));
    let second = sign(&first.body, "Second");
    assert_eq!(second.status, 200, "{}", String::from_utf8_lossy(&second.body));
    assert!(
        second.body.starts_with(&first.body),
        "the second signature is an incremental revision"
    );

    // The fixture certificate is self-signed, so it is its own trust anchor.
    let identity = pressjet_engine::Identity::from_pkcs12(SIGNER_P12, "pressjet-test").unwrap();
    let body = STANDARD.encode(&identity.certificates[identity.signer]);
    let pem = format!("-----BEGIN CERTIFICATE-----\n{body}\n-----END CERTIFICATE-----\n");
    let validate = |anchors: Value| {
        let reply = server.post(
            "/v1/validate-signatures",
            &json!({ "version": 1, "pdf": STANDARD.encode(&second.body), "trustAnchors": anchors }),
        );
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        reply.json()
    };
    let trusted = validate(json!(pem));
    assert_eq!(trusted["valid"], true, "{trusted:#}");
    assert_eq!(trusted["signatures"].as_array().unwrap().len(), 2);
    assert_eq!(trusted["signatures"][0]["modifications"]["level"], "signatures");
    let untrusted = validate(json!([]));
    assert_eq!(untrusted["valid"], false);
    assert_eq!(untrusted["signatures"][0]["indication"], "INDETERMINATE");

    // Levels above B-B need a time-stamp authority, known before the key is used.
    let stamped = server.post(
        "/v1/sign",
        &json!({ "version": 1, "pdf": STANDARD.encode(&pdf.body), "signature": { "name": "A", "reason": "B", "level": "B-T" } }),
    );
    assert_eq!(stamped.status, 501);
    assert_eq!(stamped.json()["code"], "timestamp_authority_not_configured");

    let encrypt = |pdf: &[u8]| {
        server.post(
            "/v1/encrypt",
            &json!({ "version": 1, "pdf": STANDARD.encode(pdf), "encryption": { "ownerPassword": "owner-secret", "userPassword": "reader" } }),
        )
    };
    let encrypted = encrypt(&pdf.body);
    assert_eq!(encrypted.status, 200, "{}", String::from_utf8_lossy(&encrypted.body));
    let mut document = lopdf::Document::load_mem(&encrypted.body).unwrap();
    assert!(document.trailer.has(b"Encrypt"));
    assert!(document.decrypt("reader").is_ok());
    assert_eq!(encrypt(&second.body).status, 422, "a signed PDF is refused");
}

#[test]
fn text_of_a_pdf_is_read_and_changed() {
    let server = Server::start(&[]);
    let pdf = server.post("/v1/generate", &generate_body("Draft 12"));
    assert_eq!(pdf.status, 200, "{}", String::from_utf8_lossy(&pdf.body));
    let read = |pdf: &[u8]| {
        let reply =
            server.post("/v1/read-text", &json!({ "version": 1, "pdf": STANDARD.encode(pdf) }));
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        reply.json()["pages"][0]["blocks"][0]["text"].clone()
    };
    let edit = |more: Value| {
        let mut body = json!({
            "version": 1,
            "pdf": STANDARD.encode(&pdf.body),
            "edits": [{ "page": 1, "find": "12", "replace": "34" }],
        });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        server.post("/v1/edit-text", &body)
    };
    assert_eq!(read(&pdf.body), "Draft 12");
    let missing = edit(json!({}));
    assert_eq!(missing.status, 422);
    assert_eq!(missing.json()["code"], "invalid_document");
    let edited = edit(json!({ "onMissingGlyph": "substitute" }));
    assert_eq!(edited.status, 200, "{}", String::from_utf8_lossy(&edited.body));
    assert_eq!(read(&edited.body), "Draft 34");
}

/// A one-thread RFC 3161 authority over HTTP, answering from the test PKI.
fn time_stamp_authority(pki: std::sync::Arc<pressjet_pades::testkit::TestPki>) -> String {
    use pressjet_pades::tsp::TimestampAuthority;
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            let body = loop {
                let read = stream.read(&mut buffer).unwrap_or(0);
                if read == 0 {
                    break None;
                }
                request.extend_from_slice(&buffer[..read]);
                let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") else {
                    continue;
                };
                let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                let length: usize = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse().ok())
                    .unwrap_or(0);
                if request.len() >= end + 4 + length {
                    break Some(request[end + 4..end + 4 + length].to_vec());
                }
            };
            let Some(body) = body else { continue };
            let answer = pki.respond(&body).unwrap();
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/timestamp-reply\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                answer.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&answer);
        }
    });
    format!("http://{address}/tsa")
}

#[test]
fn signs_at_b_t_through_the_configured_time_stamp_authority() {
    let pki = std::sync::Arc::new(pressjet_pades::testkit::TestPki::new());
    let url = time_stamp_authority(pki.clone());
    let server = signing_server(&[("PRESSJET_TSA_URL", url.as_str())]);
    let pdf = server.post("/v1/generate", &generate_body("Time-stamped"));
    let signed = server.post(
        "/v1/sign",
        &json!({ "version": 1, "pdf": STANDARD.encode(&pdf.body), "signature": { "name": "Ada", "reason": "Approved", "level": "B-T" } }),
    );
    assert_eq!(signed.status, 200, "{}", String::from_utf8_lossy(&signed.body));

    let identity = pressjet_engine::Identity::from_pkcs12(SIGNER_P12, "pressjet-test").unwrap();
    let mut anchors =
        pressjet_pades::provider::read_certificates(&identity.certificates[identity.signer])
            .unwrap();
    anchors.push(pki.root.certificate.clone());
    let policy = pressjet_pades::ValidationPolicy::new(pressjet_pades::TrustStore::new(anchors));
    let report = pressjet_pades::validate(&signed.body, &policy, Some(pki.as_ref())).unwrap();
    assert!(report.valid, "{report:#?}");
    assert_eq!(report.signatures[0].level, Some(pressjet_pades::Level::BT));
}

#[test]
fn long_term_signing_uses_configured_trust_anchors() {
    use der::Encode;
    use pressjet_pades::pdf::inspect::EntryKind;

    let pki = std::sync::Arc::new(pressjet_pades::testkit::TestPki::new());
    let url = time_stamp_authority(pki.clone());
    let mut untrusted =
        signing_server(&[("PRESSJET_TSA_URL", &url), ("PRESSJET_LOG_FAILURES", "true")]);
    let pdf = untrusted.post("/v1/generate", &generate_body("Long-term signature"));
    assert_eq!(pdf.status, 200);
    let sign = |server: &Server, level: &str| {
        server.post(
            "/v1/sign",
            &json!({ "version": 1, "pdf": STANDARD.encode(&pdf.body), "signature": { "name": "Ada", "reason": "Approved", "level": level } }),
        )
    };

    // The TSA sends its issuing CA but omits its root. Pin the TSA leaf to test the
    // configured trust store without needing an HTTP revocation responder.
    let failed = sign(&untrusted, "B-LT");
    assert_eq!(failed.status, 502);
    let problem = failed.json();
    assert_eq!(problem["code"], "signature_completion_failed");
    assert!(problem.get("reason").is_none());
    untrusted.child.kill().unwrap();
    untrusted.child.wait().unwrap();
    let stderr = std::io::BufReader::new(untrusted.child.stderr.take().unwrap());
    let details = stderr
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .find(|line| line["requestId"] == problem["requestId"])
        .expect("a diagnostic for the failed request");
    assert_eq!(details["code"], problem["code"]);
    assert_eq!(details["level"], "B-LT");
    assert!(details["reason"].as_str().unwrap().contains("no path from"));

    let identity = pressjet_engine::Identity::from_pkcs12(SIGNER_P12, "pressjet-test").unwrap();
    let signer = &identity.certificates[identity.signer];
    let tsa = pki.tsa.certificate.to_der().unwrap();
    let pem = [signer.as_slice(), tsa.as_slice()]
        .map(|der| {
            let body = STANDARD.encode(der);
            format!("-----BEGIN CERTIFICATE-----\n{body}\n-----END CERTIFICATE-----\n")
        })
        .concat();
    let file = std::env::temp_dir().join(format!("pressjet-sign-trust-{}.pem", std::process::id()));
    std::fs::write(&file, &pem).unwrap();
    let trusted = signing_server(&[
        ("PRESSJET_TSA_URL", &url),
        ("PRESSJET_TRUST_ANCHORS", file.to_str().unwrap()),
    ]);
    std::fs::remove_file(file).unwrap();

    let trust = pressjet_pades::TrustStore::from_bytes(pem.as_bytes()).unwrap();
    let policy = pressjet_pades::ValidationPolicy::new(trust);
    for (level, archive) in [("B-LT", false), ("B-LTA", true)] {
        let signed = sign(&trusted, level);
        assert_eq!(signed.status, 200, "{level}: {}", String::from_utf8_lossy(&signed.body));
        let document = lopdf::Document::load_mem(&signed.body).unwrap();
        let data = pressjet_pades::pdf::dss::read(&document);
        assert!(data.certificates.contains(signer), "{level}");
        assert!(data.certificates.contains(&tsa), "{level}");
        let report = pressjet_pades::validate(&signed.body, &policy, None).unwrap();
        assert!(report.valid, "{level}: {report:#?}");
        assert_eq!(
            report.signatures.iter().any(|entry| entry.kind == EntryKind::DocumentTimestamp),
            archive,
            "{level}",
        );
    }
}

fn ticket_key() -> String {
    let output = Command::new(BINARY).args(["keys", "ticket"]).output().expect("keys ticket runs");
    let text = String::from_utf8(output.stdout).expect("text");

    text.lines().map(str::trim).next_back().expect("a key").to_owned()
}

#[test]
fn render_tickets_let_a_browser_render_what_the_backend_approved() {
    let directory = std::env::temp_dir().join(format!("pressjet-tickets-{}", std::process::id()));

    std::fs::create_dir_all(&directory).expect("a directory");

    let file = directory.join("keys.json");
    let (backend, backend_entry) = new_key(&["--id", "backend"]);
    let (browser, browser_entry) = new_key(&["--id", "browser", "--publishable"]);
    let (narrow, mut narrow_entry) = new_key(&["--id", "narrow"]);

    narrow_entry["operations"] = json!(["generate"]);
    std::fs::write(
        &file,
        json!({ "keys": [&backend_entry, &browser_entry, &narrow_entry] }).to_string(),
    )
    .expect("the key file");

    let templates = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/agents/examples");
    let (first, second) = (ticket_key(), ticket_key());
    let server = Server::start(&[
        ("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path")),
        ("PRESSJET_TEMPLATE_DIR", templates),
        ("PRESSJET_TICKET_KEYS", &format!("{first},{second}")),
    ]);
    let code = |reply: &Reply| {
        (reply.status, reply.json()["code"].as_str().unwrap_or_default().to_owned())
    };
    let origin = "https://app.example.com";
    let from_app = [("origin", origin)];
    let data: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{templates}/invoice.data.json")).expect("data"),
    )
    .expect("JSON data");
    let invoice = json!({ "version": 1, "data": data });

    // The backend asks for a ticket that opens one template with one body, from one origin.
    let issued = server.post_as(
        &backend,
        "/v1/tickets",
        &json!({
            "version": 1, "operation": "template-render", "template": "invoice",
            "body": invoice, "origin": origin, "expiresIn": 120,
        }),
        &[],
    );

    assert_eq!(issued.status, 201, "{}", String::from_utf8_lossy(&issued.body));
    assert_eq!(issued.header("cache-control"), "no-store");

    let answer = issued.json();
    let ticket = answer["ticket"].as_str().expect("a ticket").to_owned();
    let body = answer["body"].as_str().expect("the body to send").to_owned();
    let path = answer["path"].as_str().expect("a path").to_owned();
    let authorization = format!("Bearer {ticket}");
    let send = |path: &str, body: &[u8], extra: &[(&str, &str)]| {
        let mut headers =
            vec![("authorization", authorization.as_str()), ("content-type", "application/json")];

        headers.extend_from_slice(extra);
        server.request("POST", path, Some(body), &headers)
    };

    assert!(ticket.starts_with("pj_tk_"));
    assert_eq!(path, "/v1/templates/invoice/render");
    assert!(answer["expiresAt"].as_u64().is_some());

    // The browser sends exactly that body and gets the PDF, with CORS for its origin.
    let pdf = send(&path, body.as_bytes(), &from_app);

    assert_eq!(pdf.status, 200, "{}", String::from_utf8_lossy(&pdf.body));
    assert!(pdf.body.starts_with(b"%PDF-"));
    assert_eq!(pdf.header("access-control-allow-origin"), origin);

    // Nothing else: another origin, no origin, another body, operation or template.
    assert_eq!(
        code(&send(&path, body.as_bytes(), &[("origin", "https://evil.example.com")])),
        (403, "origin_not_allowed".into())
    );
    assert_eq!(code(&send(&path, body.as_bytes(), &[])), (403, "origin_not_allowed".into()));
    let changed = body.replacen("{", "{ ", 1);
    assert_eq!(code(&send(&path, changed.as_bytes(), &from_app)), (403, "ticket_mismatch".into()));
    let layout = generate_body("Not approved").to_string();
    assert_eq!(
        code(&send("/v1/generate", layout.as_bytes(), &from_app)),
        (403, "ticket_mismatch".into())
    );
    assert_eq!(
        code(&send("/v1/templates/dispatch/render", body.as_bytes(), &from_app)),
        (403, "ticket_mismatch".into())
    );

    // A ticket is not a key: it opens neither the jobs, the ticket endpoint nor other routes.
    assert_eq!(
        code(&send("/v1/tickets", br#"{"version":1,"operation":"generate"}"#, &[])),
        (401, "unauthorized".into())
    );

    // A tampered ticket is unknown.
    let tampered = format!("{}x", &ticket[..ticket.len() - 1]);
    let forged = server.request(
        "POST",
        &path,
        Some(body.as_bytes()),
        &[
            ("authorization", &format!("Bearer {tampered}")),
            ("content-type", "application/json"),
            ("origin", origin),
        ],
    );
    assert_eq!(code(&forged), (401, "unauthorized".into()));

    // Without a pinned body or origin, a ticket opens its operation for any body, without CORS.
    let open = server
        .post_as(&backend, "/v1/tickets", &json!({"version": 1, "operation": "generate"}), &[])
        .json();
    assert!(open.get("body").is_none());
    let any = server.request(
        "POST",
        "/v1/generate",
        Some(generate_body("Preview").to_string().as_bytes()),
        &[
            ("authorization", &format!("Bearer {}", open["ticket"].as_str().unwrap())),
            ("content-type", "application/json"),
        ],
    );
    assert_eq!(any.status, 200);
    assert_eq!(any.header("access-control-allow-origin"), "");

    // An expired ticket says so, readably for the page that holds it.
    let short = server
        .post_as(
            &backend,
            "/v1/tickets",
            &json!({"version": 1, "operation": "generate", "expiresIn": 1, "origin": origin}),
            &[],
        )
        .json();
    thread::sleep(Duration::from_millis(2100));
    let late = server.request(
        "POST",
        "/v1/generate",
        Some(generate_body("Late").to_string().as_bytes()),
        &[
            ("authorization", &format!("Bearer {}", short["ticket"].as_str().unwrap())),
            ("content-type", "application/json"),
            ("origin", origin),
        ],
    );
    assert_eq!(code(&late), (401, "ticket_expired".into()));
    assert_eq!(late.header("access-control-allow-origin"), origin);
    assert_eq!(forged.header("access-control-allow-origin"), "");

    // Issuing: secret keys only, for operations they have and tickets may carry.
    let ask = |key: &str, request: Value| code(&server.post_as(key, "/v1/tickets", &request, &[]));
    let generate = json!({"version": 1, "operation": "generate"});
    assert_eq!(
        code(&server.post_as(&browser, "/v1/tickets", &generate, &from_app)),
        (403, "forbidden".into()),
        "a publishable key cannot issue tickets"
    );
    assert_eq!(
        ask(&narrow, json!({"version": 1, "operation": "preview"})),
        (403, "forbidden".into())
    );
    assert_eq!(ask(&narrow, generate.clone()).0, 201);
    for request in [
        json!({"version": 1, "operation": "sign"}),
        json!({"version": 1, "operation": "merge"}),
        json!({"version": 1, "operation": "template-render"}),
        json!({"version": 1, "operation": "generate", "template": "invoice"}),
        json!({"version": 1, "operation": "generate", "origin": "https://a.com/"}),
        json!({"version": 1, "operation": "generate", "expiresIn": 3601}),
        json!({"version": 1, "operation": "generate", "expiresIn": 0}),
        json!({"version": 2, "operation": "generate"}),
        json!({"version": 1, "operation": "generate", "other": true}),
    ] {
        assert_eq!(ask(&backend, request.clone()), (400, "invalid_request".into()), "{request}");
    }
    assert_eq!(
        ask(&backend, json!({"version": 1, "operation": "template-render", "template": "nope"})),
        (404, "not_found".into())
    );

    // Disabling the issuer revokes its tickets.
    let mut disabled = backend_entry.clone();
    disabled["disabled"] = json!(true);
    std::fs::write(
        &file,
        json!({ "keys": [&disabled, &browser_entry, &narrow_entry] }).to_string(),
    )
    .expect("the key file");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let reply = send(&path, body.as_bytes(), &from_app);
        if reply.status == 401 {
            assert_eq!(code(&reply), (401, "unauthorized".into()));
            break;
        }
        assert!(Instant::now() < deadline, "the issuer's tickets still work");
        thread::sleep(Duration::from_millis(200));
    }

    std::fs::remove_dir_all(directory).ok();
}

#[test]
fn ticket_keys_need_api_keys_and_without_them_tickets_are_not_offered() {
    let server = Server::start(&[]);
    let reply = server.post("/v1/tickets", &json!({"version": 1, "operation": "generate"}));

    assert_eq!(reply.status, 501);
    assert_eq!(reply.json()["code"], "tickets_not_configured");

    let key = ticket_key();
    let started = Command::new(BINARY)
        .arg("serve")
        .env_clear()
        .env("PRESSJET_AUTH", "disabled")
        .env("PRESSJET_PORT", "0")
        .env("PRESSJET_TICKET_KEYS", &key)
        .output()
        .expect("the server runs");

    assert!(!started.status.success());
    assert!(
        String::from_utf8_lossy(&started.stderr).contains("PRESSJET_TICKET_KEYS needs API keys")
    );

    let malformed = Command::new(BINARY)
        .arg("serve")
        .env_clear()
        .env("PRESSJET_API_KEY", KEY)
        .env("PRESSJET_PORT", "0")
        .env("PRESSJET_TICKET_KEYS", "short")
        .output()
        .expect("the server runs");

    assert!(!malformed.status.success());
}

#[test]
fn single_use_tickets_and_links_open_once_and_as_plain_urls() {
    let templates = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/agents/examples");
    let tickets = ticket_key();
    let code = |reply: &Reply| {
        (reply.status, reply.json()["code"].as_str().unwrap_or_default().to_owned())
    };
    let issue = |server: &Server, request: Value| server.post("/v1/tickets", &request);
    let use_ticket = |server: &Server, path: &str, ticket: &str, body: &[u8]| {
        server.request(
            "POST",
            path,
            Some(body),
            &[("authorization", &format!("Bearer {ticket}")), ("content-type", "application/json")],
        )
    };

    // Without a jobs database or the memory setting, single use is refused, not ignored.
    let plain =
        Server::start(&[("PRESSJET_TEMPLATE_DIR", templates), ("PRESSJET_TICKET_KEYS", &tickets)]);
    let refused = issue(&plain, json!({"version": 1, "operation": "generate", "singleUse": true}));
    assert_eq!(code(&refused), (501, "tickets_not_configured".into()));
    drop(plain);

    let server = Server::start(&[
        ("PRESSJET_TEMPLATE_DIR", templates),
        ("PRESSJET_TICKET_KEYS", &tickets),
        ("PRESSJET_TICKET_SINGLE_USE", "memory"),
    ]);

    // A single-use ticket gets one successful answer.
    let once = issue(
        &server,
        json!({"version": 1, "operation": "generate", "body": generate_body("Once"), "singleUse": true}),
    );
    assert_eq!(once.status, 201);
    let once = once.json();
    assert_eq!(once["singleUse"], true);
    let (ticket, body) = (once["ticket"].as_str().unwrap(), once["body"].as_str().unwrap());
    assert_eq!(use_ticket(&server, "/v1/generate", ticket, body.as_bytes()).status, 200);
    assert_eq!(
        code(&use_ticket(&server, "/v1/generate", ticket, body.as_bytes())),
        (409, "ticket_used".into())
    );

    // A request refused before its answer does not spend it.
    let broken =
        json!({"version": 1, "layout": {"type": "document", "children": [{"type": "nope"}]}});
    let kept = issue(
        &server,
        json!({"version": 1, "operation": "generate", "body": broken, "singleUse": true}),
    )
    .json();
    let (ticket, body) = (kept["ticket"].as_str().unwrap(), kept["body"].as_str().unwrap());
    for _ in 0..2 {
        assert_eq!(use_ticket(&server, "/v1/generate", ticket, body.as_bytes()).status, 422);
    }

    // A link carries its body and opens as a plain GET, inline under its file name.
    let data: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{templates}/invoice.data.json")).expect("data"),
    )
    .expect("JSON data");
    let link = issue(
        &server,
        json!({
            "version": 1, "operation": "template-render", "template": "invoice",
            "body": {"version": 1, "data": data}, "link": true, "singleUse": true,
            "filename": "invoice 604.pdf",
        }),
    );
    assert_eq!(link.status, 201, "{}", String::from_utf8_lossy(&link.body));
    let link = link.json();
    let url = link["url"].as_str().expect("a url");
    assert!(url.starts_with("/v1/tickets/pj_tk_") && link.get("body").is_none());
    let opened = server.request("GET", url, None, &[]);
    assert_eq!(opened.status, 200);
    assert!(opened.body.starts_with(b"%PDF-"));
    assert_eq!(opened.header("content-disposition"), "inline; filename=\"invoice 604.pdf\"");
    assert_eq!(opened.header("cache-control"), "no-store");
    assert_eq!(opened.header("referrer-policy"), "no-referrer");
    assert_eq!(code(&server.request("GET", url, None, &[])), (409, "ticket_used".into()));

    // A reusable link opens again; a ticket without a body is no link.
    let again = issue(
        &server,
        json!({"version": 1, "operation": "generate", "body": generate_body("Again"), "link": true}),
    )
    .json();
    for _ in 0..2 {
        assert_eq!(server.request("GET", again["url"].as_str().unwrap(), None, &[]).status, 200);
    }
    let open = issue(&server, json!({"version": 1, "operation": "generate"})).json();
    let not_a_link = format!("/v1/tickets/{}", open["ticket"].as_str().unwrap());
    assert_eq!(
        code(&server.request("GET", &not_a_link, None, &[])),
        (403, "ticket_mismatch".into())
    );
    assert_eq!(server.request("POST", url, Some(b"{}"), &[]).status, 405);

    // What a link may not be.
    let big = json!({"version": 1, "layout": layout(&"x".repeat(5000))});
    for request in [
        json!({"version": 1, "operation": "generate", "link": true}),
        json!({"version": 1, "operation": "check", "body": generate_body("A"), "link": true}),
        json!({"version": 1, "operation": "generate", "body": big, "link": true}),
        json!({"version": 1, "operation": "generate", "body": generate_body("A"), "link": true,
               "origin": "https://app.example.com"}),
        json!({"version": 1, "operation": "generate", "filename": "a.pdf"}),
        json!({"version": 1, "operation": "generate", "body": generate_body("A"), "link": true,
               "filename": "../a.pdf"}),
        json!({"version": 1, "operation": "generate", "job": "abc"}),
    ] {
        assert_eq!(
            code(&issue(&server, request.clone())),
            (400, "invalid_request".into()),
            "{request}"
        );
    }
    // Without a jobs database there are no job tickets.
    assert_eq!(
        code(&issue(&server, json!({"version": 1, "operation": "job-pdf", "job": "abc"}))),
        (404, "not_found".into())
    );
}

/// A server with the durable jobs database from `PRESSJET_TEST_DATABASE_URL`, and one secret key
/// per project in `projects`, each project named uniquely for this run; `None` when the variable
/// is unset, so the saved-document tests are skipped.
fn documents_server(projects: usize, variables: &[(&str, &str)]) -> Option<(Server, Vec<String>)> {
    static SERVERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let base = std::env::var("PRESSJET_TEST_DATABASE_URL").ok()?;
    let schema = TestSchema::new(&base);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a clock after 1970")
        .as_nanos();
    let run = format!("{started}-{}", SERVERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let directory = std::env::temp_dir().join(format!("pressjet-documents-{run}"));
    std::fs::create_dir_all(&directory).expect("a directory");
    let file = directory.join("keys.json");
    let (secrets, entries): (Vec<String>, Vec<Value>) =
        (0..projects).map(|index| new_key(&["--id", &format!("docs-{run}-{index}")])).unzip();
    std::fs::write(&file, json!({ "keys": entries }).to_string()).expect("the key file");

    let mut variables = variables.to_vec();
    variables.push(("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path")));
    variables.push(("PRESSJET_JOBS_DATABASE_URL", &schema.url));

    let mut server = Server::start(&variables);

    server._schema = Some(schema);

    Some((server, secrets))
}

impl Server {
    fn get_as(&self, key: &str, path: &str) -> Reply {
        self.request("GET", path, None, &[("authorization", &format!("Bearer {key}"))])
    }

    fn metrics(&self) -> Reply {
        let authorization = format!("Bearer {METRICS_TOKEN}");
        self.request("GET", "/metrics", None, &[("authorization", &authorization)])
    }

    fn delete_as(&self, key: &str, path: &str) -> Reply {
        self.request("DELETE", path, None, &[("authorization", &format!("Bearer {key}"))])
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};

    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn stored_body(text: &str, metadata: Value) -> Value {
    json!({ "version": 1, "layout": layout(text), "store": true, "metadata": metadata })
}

#[test]
fn a_stored_render_returns_a_document_and_serves_the_same_bytes() {
    let templates = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/agents/examples");
    let Some((server, keys)) = documents_server(1, &[("PRESSJET_TEMPLATE_DIR", templates)]) else {
        return;
    };
    let key = &keys[0];
    let pdf = server.post_as(key, "/v1/generate", &generate_body("Stored"), &[]);
    assert_eq!(pdf.status, 200);

    let stored = server.post_as(
        key,
        "/v1/generate",
        &stored_body("Stored", json!({ "customer": "acme", "order": "A-1" })),
        &[],
    );
    assert_eq!(stored.status, 201, "{}", String::from_utf8_lossy(&stored.body));
    assert_eq!(stored.header("content-type"), "application/json");
    let document = stored.json();
    let id = document["id"].as_str().expect("an id").to_owned();
    assert!(id.starts_with("doc_") && id.len() == 36, "{id}");
    assert_eq!(stored.header("location"), format!("/v1/documents/{id}"));
    assert_eq!(document["bytes"], pdf.body.len());
    assert_eq!(document["sha256"], sha256_hex(&pdf.body));
    assert_eq!(document["pages"], 1);
    assert_eq!(document["url"], format!("/v1/documents/{id}/pdf"));
    assert_eq!(document["metadata"], json!({ "customer": "acme", "order": "A-1" }));
    assert!(document["expiresAt"].as_str().is_some_and(|at| at.ends_with('Z')), "{document}");

    // The document, its PDF byte for byte, and the project's list.
    let read = server.get_as(key, &format!("/v1/documents/{id}"));
    assert_eq!((read.status, read.json()), (200, document.clone()));
    let bytes = server.get_as(key, &format!("/v1/documents/{id}/pdf"));
    assert_eq!(bytes.status, 200);
    assert_eq!(bytes.header("content-type"), "application/pdf");
    assert_eq!(bytes.body, pdf.body);

    let second = server.post_as(key, "/v1/generate", &stored_body("Second", json!({})), &[]);
    assert_eq!(second.status, 201);
    let second = second.json()["id"].as_str().expect("an id").to_owned();
    let mut ids = [id.clone(), second.clone()];
    ids.sort();
    let first_page = server.get_as(key, "/v1/documents?limit=1").json();
    assert_eq!(first_page["documents"].as_array().map(Vec::len), Some(1));
    assert_eq!(first_page["documents"][0]["id"], ids[0]);
    assert_eq!(first_page["next"], ids[0]);
    let last_page = server.get_as(key, &format!("/v1/documents?after={}&limit=1", ids[0])).json();
    assert_eq!(last_page["documents"][0]["id"], ids[1]);
    assert_eq!(last_page["next"], Value::Null);
    let all = server.get_as(key, "/v1/documents").json();
    assert_eq!(all["documents"].as_array().map(Vec::len), Some(2));

    // A template render and an HTML render store the same way.
    let html = json!({ "version": 1, "html": "<p>Stored HTML</p>", "store": true });
    let html = server.post_as(key, "/v1/html", &html, &[]);
    assert_eq!(html.status, 201, "{}", String::from_utf8_lossy(&html.body));
    assert_eq!(html.json()["metadata"], json!({}));
    let data: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{templates}/invoice.data.json")).expect("data"),
    )
    .expect("data JSON");
    let plain = server.post_as(
        key,
        "/v1/templates/invoice/render",
        &json!({ "version": 1, "data": data.clone() }),
        &[],
    );
    let template = server.post_as(
        key,
        "/v1/templates/invoice/render",
        &json!({ "version": 1, "data": data, "store": true, "metadata": { "kind": "invoice" } }),
        &[],
    );
    assert_eq!(template.status, 201, "{}", String::from_utf8_lossy(&template.body));
    assert_eq!(template.json()["sha256"], sha256_hex(&plain.body));
    assert_eq!(template.json()["metadata"], json!({ "kind": "invoice" }));

    // Refused before anything is rendered or stored.
    let too_many: serde_json::Map<String, Value> =
        (0..17).map(|index| (format!("k{index}"), json!("v"))).collect();
    for (body, detail) in [
        (stored_body("x", Value::Object(too_many)), "at most 16"),
        (stored_body("x", json!({ "k": 1 })), "string"),
        (stored_body("x", json!({ "k": "v".repeat(257) })), "256"),
        (stored_body("x", json!({ "k".repeat(65): "v" })), "64"),
        (stored_body("x", json!([])), "object"),
        (stored_body("x", json!({ "k": "a\u{0}b" })), "U+0000"),
        (json!({ "version": 1, "layout": layout("x"), "store": "yes" }), "store"),
        (json!({ "version": 1, "layout": layout("x"), "store": false, "metadata": {} }), "store"),
    ] {
        let refused = server.post_as(key, "/v1/generate", &body, &[]);
        assert_eq!(refused.status, 400, "{body}");
        assert_eq!(refused.json()["code"], "invalid_request");
        assert!(refused.json()["detail"].as_str().is_some_and(|text| text.contains(detail)));
    }
    for query in ["limit=0", "limit=101", "limit=x", "after=nope"] {
        let refused = server.get_as(key, &format!("/v1/documents?{query}"));
        assert_eq!(
            (refused.status, refused.json()["code"].clone()),
            (400, json!("invalid_request"))
        );
    }
    assert_eq!(
        server.get_as(key, "/v1/documents").json()["documents"].as_array().map(Vec::len),
        Some(4)
    );
}

#[test]
fn documents_are_invisible_to_other_projects() {
    let Some((server, keys)) = documents_server(2, &[]) else { return };
    let (owner, other) = (&keys[0], &keys[1]);
    let stored = server.post_as(owner, "/v1/generate", &stored_body("Mine", json!({})), &[]);
    assert_eq!(stored.status, 201);
    let id = stored.json()["id"].as_str().expect("an id").to_owned();

    for path in [format!("/v1/documents/{id}"), format!("/v1/documents/{id}/pdf")] {
        let refused = server.get_as(other, &path);
        assert_eq!((refused.status, refused.json()["code"].clone()), (404, json!("not_found")));
    }
    let refused = server.delete_as(other, &format!("/v1/documents/{id}"));
    assert_eq!((refused.status, refused.json()["code"].clone()), (404, json!("not_found")));
    assert_eq!(server.get_as(other, "/v1/documents").json()["documents"], json!([]));

    // Still there for its own project.
    assert_eq!(server.get_as(owner, &format!("/v1/documents/{id}")).status, 200);
    assert_eq!(server.get_as(owner, &format!("/v1/documents/{id}/pdf")).status, 200);
    // An id of the right shape that no project has answers the same way.
    let unknown = format!("doc_{}", "0".repeat(32));
    assert_eq!(server.get_as(owner, &format!("/v1/documents/{unknown}")).status, 404);
}

#[test]
fn a_deleted_document_is_gone_from_the_store() {
    let directory =
        std::env::temp_dir().join(format!("pressjet-documents-store-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("a directory");
    let directory_text = directory.to_str().expect("a path").to_owned();
    let Some((server, keys)) = documents_server(
        1,
        &[("PRESSJET_ARTIFACT_STORE", "file"), ("PRESSJET_ARTIFACT_DIR", &directory_text)],
    ) else {
        return;
    };
    let key = &keys[0];
    let stored = server.post_as(key, "/v1/generate", &stored_body("Gone", json!({})), &[]);
    assert_eq!(stored.status, 201);
    let id = stored.json()["id"].as_str().expect("an id").to_owned();

    fn files_named(directory: &std::path::Path, name: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(files_named(&path, name));
            } else if path.file_name().is_some_and(|file| file == name) {
                found.push(path);
            }
        }
        found
    }
    let files = files_named(&directory, &format!("{id}.pdf"));
    assert_eq!(files.len(), 1, "the PDF is kept under the project's month");
    let relative = files[0].strip_prefix(&directory).expect("inside the store");
    let parts: Vec<&str> =
        relative.iter().map(|part| part.to_str().expect("a UTF-8 path")).collect();
    assert_eq!(parts.len(), 4, "<project>/<yyyy>/<mm>/<id>.pdf: {relative:?}");
    assert!(parts[0].starts_with("docs-") && parts[0].ends_with("-0"), "{relative:?}");
    assert!(parts[1].len() == 4 && parts[2].len() == 2, "{relative:?}");

    let deleted = server.delete_as(key, &format!("/v1/documents/{id}"));
    assert_eq!(deleted.status, 204);
    assert!(deleted.body.is_empty());
    assert!(!files[0].exists(), "the store no longer holds the PDF");
    assert_eq!(server.get_as(key, &format!("/v1/documents/{id}")).status, 404);
    assert_eq!(server.get_as(key, &format!("/v1/documents/{id}/pdf")).status, 404);
    assert_eq!(server.delete_as(key, &format!("/v1/documents/{id}")).status, 404);
    assert_eq!(server.get_as(key, "/v1/documents").json()["documents"], json!([]));

    // A PDF the store no longer holds counts as deleted, so the document still goes.
    let stored = server.post_as(key, "/v1/generate", &stored_body("Lost", json!({})), &[]);
    let id = stored.json()["id"].as_str().expect("an id").to_owned();
    for file in files_named(&directory, &format!("{id}.pdf")) {
        std::fs::remove_file(file).expect("the PDF removed behind the server's back");
    }
    assert_eq!(server.delete_as(key, &format!("/v1/documents/{id}")).status, 204);
    assert_eq!(server.get_as(key, &format!("/v1/documents/{id}")).status, 404);
}

#[test]
fn stored_renders_with_the_same_idempotency_key_make_one_document() {
    let Some((server, keys)) = documents_server(2, &[]) else { return };
    let (key, other) = (&keys[0], &keys[1]);
    let body = stored_body("Once", json!({ "order": "A-1" }));
    let once = [("idempotency-key", "order-A-1")];

    let first = server.post_as(key, "/v1/generate", &body, &once);
    assert_eq!(first.status, 201, "{}", String::from_utf8_lossy(&first.body));
    let id = first.json()["id"].as_str().expect("an id").to_owned();

    // A retry gets the same document, not a second one.
    let retry = server.post_as(key, "/v1/generate", &body, &once);
    assert_eq!(retry.status, 200);
    assert_eq!(retry.json(), first.json());
    assert_eq!(retry.header("location"), format!("/v1/documents/{id}"));
    assert_eq!(
        server.get_as(key, "/v1/documents").json()["documents"].as_array().map(Vec::len),
        Some(1)
    );

    // The same key for another request is a conflict; another project has keys of its own.
    let changed = server.post_as(key, "/v1/generate", &stored_body("Twice", json!({})), &once);
    assert_eq!(changed.status, 409);
    assert_eq!(changed.json()["code"], "idempotency_conflict");
    let elsewhere = server.post_as(other, "/v1/generate", &body, &once);
    assert_eq!(elsewhere.status, 201);
    assert_ne!(elsewhere.json()["id"], json!(id));

    let refused = server.post_as(key, "/v1/generate", &body, &[("idempotency-key", "not a key")]);
    assert_eq!(
        (refused.status, refused.json()["code"].clone()),
        (400, json!("invalid_idempotency_key"))
    );
}

#[test]
fn only_a_secret_key_stores_and_reads_documents() {
    let directory =
        std::env::temp_dir().join(format!("pressjet-documents-keys-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("a directory");
    let file = directory.join("keys.json");
    let (backend, backend_entry) = new_key(&["--id", "backend"]);
    let (browser, mut browser_entry) = new_key(&["--id", "browser", "--publishable"]);
    browser_entry["allowedOrigins"] = json!(["https://app.example.com"]);
    std::fs::write(&file, json!({ "keys": [backend_entry, browser_entry] }).to_string())
        .expect("the key file");
    let server = Server::start(&[
        ("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path")),
        ("PRESSJET_TICKET_KEYS", &ticket_key()),
    ]);
    let origin = [("origin", "https://app.example.com")];
    let code =
        |reply: &Reply| (reply.status, reply.json()["code"].as_str().unwrap_or("").to_owned());
    let stored = stored_body("Browser", json!({}));
    let document = format!("/v1/documents/doc_{}", "0".repeat(32));

    // A publishable key may render, but neither store nor read documents.
    assert_eq!(
        server.post_as(&browser, "/v1/generate", &generate_body("Browser"), &origin).status,
        200
    );
    assert_eq!(
        code(&server.post_as(&browser, "/v1/generate", &stored, &origin)),
        (403, "forbidden".into())
    );
    for path in ["/v1/documents", document.as_str()] {
        let reply = server.request(
            "GET",
            path,
            None,
            &[("authorization", &format!("Bearer {browser}")), origin[0]],
        );
        assert_eq!(code(&reply), (403, "forbidden".into()), "{path}");
    }

    // A render ticket opens one render, never a stored one, and no documents route.
    let issued = server.post_as(
        &backend,
        "/v1/tickets",
        &json!({ "version": 1, "operation": "generate" }),
        &[],
    );
    assert_eq!(issued.status, 201, "{}", String::from_utf8_lossy(&issued.body));
    let ticket = issued.json()["ticket"].as_str().expect("a ticket").to_owned();
    assert_eq!(
        code(&server.post_as(&ticket, "/v1/generate", &stored, &[])),
        (403, "ticket_mismatch".into())
    );
    assert_eq!(server.post_as(&ticket, "/v1/generate", &generate_body("Ticket"), &[]).status, 200);
    for (method, path) in
        [("GET", "/v1/documents"), ("GET", document.as_str()), ("DELETE", document.as_str())]
    {
        let reply =
            server.request(method, path, None, &[("authorization", &format!("Bearer {ticket}"))]);
        assert_eq!(code(&reply), (401, "unauthorized".into()), "{method} {path}");
    }
}

#[test]
fn store_without_a_database_is_a_clear_error() {
    let server = Server::start(&[]);
    let refused = server.post("/v1/generate", &stored_body("Nowhere", json!({})));
    assert_eq!(refused.status, 409);
    assert_eq!(refused.json()["code"], "storage_unavailable");
    for path in ["/v1/documents", "/v1/documents/doc_00000000000000000000000000000000"] {
        let refused =
            server.request("GET", path, None, &[("authorization", &format!("Bearer {KEY}"))]);
        assert_eq!(
            (refused.status, refused.json()["code"].clone()),
            (409, json!("storage_unavailable"))
        );
    }
    // Requests without `store` render as before, and `store: false` is a plain render.
    assert_eq!(server.post("/v1/generate", &generate_body("Plain")).status, 200);
    let plain = json!({ "version": 1, "layout": layout("Plain"), "store": false });
    let reply = server.post("/v1/generate", &plain);
    assert_eq!((reply.status, reply.header("content-type")), (200, "application/pdf"));
}

#[test]
fn a_worker_answers_health_and_metrics_and_nothing_else() {
    let Some((server, keys)) = documents_server(1, &[("PRESSJET_ROLE", "worker")]) else { return };

    assert_eq!(server.request("GET", "/health", None, &[]).status, 200);
    assert_eq!(server.get_as(&keys[0], "/v1/info").status, 404);
    assert_eq!(server.post_as(&keys[0], "/v1/generate", &json!({}), &[]).status, 404);

    let metrics = server.metrics();
    assert_eq!(metrics.status, 200);
    let text = String::from_utf8(metrics.body).expect("text");
    for series in [
        "pressjet_queue_depth{operation=\"html\"}",
        "pressjet_queue_oldest_seconds ",
        "pressjet_queue_claims_total{project_class=\"small\"}",
        "pressjet_queue_claims_total{project_class=\"large\"}",
    ] {
        assert!(text.contains(series), "{series} in {text}");
    }
}

#[test]
fn an_api_serves_requests_and_other_roles_are_refused() {
    let Some((server, keys)) = documents_server(1, &[("PRESSJET_ROLE", "api")]) else { return };
    assert_eq!(server.get_as(&keys[0], "/v1/info").status, 200);
    // It reports the queue's size, so scaling can see the queue with no worker running.
    let text = String::from_utf8(server.metrics().body).expect("text");
    assert!(text.contains("pressjet_queue_depth{operation=\"html\"}"), "{text}");

    let refused = refused_start(&[("PRESSJET_ROLE", "rendering")]);
    assert!(refused.contains("PRESSJET_ROLE"), "{refused}");
    let refused = refused_start(&[("PRESSJET_ROLE", "worker")]);
    assert!(refused.contains("PRESSJET_JOBS_DATABASE_URL"), "{refused}");
}

/// What the binary writes when it exits at start instead of listening.
fn refused_start(variables: &[(&str, &str)]) -> String {
    let output = Command::new(BINARY)
        .env_clear()
        .env("PRESSJET_HOST", "127.0.0.1")
        .env("PRESSJET_PORT", "0")
        .env("PRESSJET_API_KEY", KEY)
        .envs(variables.iter().copied())
        .stdin(Stdio::null())
        .output()
        .expect("the binary runs");

    assert!(!output.status.success());
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// What the binary writes when it exits at start under `PRESSJET_AUTH=postgres`, with no API key.
fn refused_tenancy_start(variables: &[(&str, &str)]) -> String {
    let output = Command::new(BINARY)
        .env_clear()
        .env("PRESSJET_HOST", "127.0.0.1")
        .env("PRESSJET_PORT", "0")
        .env("PRESSJET_AUTH", "postgres")
        .envs(variables.iter().copied())
        .stdin(Stdio::null())
        .output()
        .expect("the binary runs");

    assert!(!output.status.success());
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn tenancy_refuses_to_start_without_a_local_database_and_a_sound_admin_token() {
    let directory =
        std::env::temp_dir().join(format!("pressjet-admin-token-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("a directory");
    let token = |name: &str, contents: &str| {
        let path = directory.join(name);
        std::fs::write(&path, contents).expect("a token file");
        path.to_string_lossy().into_owned()
    };
    let database = "host=127.0.0.1 port=1 user=pressjet dbname=x";
    let secret = "a-secret-admin-token-of-more-than-32-characters";
    let good = token("good", &format!("{secret}\n"));

    let refused = refused_tenancy_start(&[]);
    assert!(refused.contains("PRESSJET_TENANCY_DATABASE_URL"), "{refused}");

    // A key file or key beside the database is a mistake, not a fallback.
    let refused = refused_tenancy_start(&[
        ("PRESSJET_API_KEY", KEY),
        ("PRESSJET_TENANCY_DATABASE_URL", database),
        ("PRESSJET_ADMIN_TOKEN_FILE", &good),
    ]);
    assert!(refused.contains("PRESSJET_API_KEY"), "{refused}");

    // Only a local database.
    let refused = refused_tenancy_start(&[
        ("PRESSJET_TENANCY_DATABASE_URL", "host=db.example.com user=p dbname=x"),
        ("PRESSJET_ADMIN_TOKEN_FILE", &good),
    ]);
    assert!(refused.contains("Unix socket or loopback"), "{refused}");

    let refused = refused_tenancy_start(&[("PRESSJET_TENANCY_DATABASE_URL", database)]);
    assert!(refused.contains("PRESSJET_ADMIN_TOKEN_FILE"), "{refused}");

    // The token is read from a file, bounded, and never repeated in a message.
    let refused = refused_tenancy_start(&[
        ("PRESSJET_TENANCY_DATABASE_URL", database),
        ("PRESSJET_ADMIN_TOKEN", secret),
        ("PRESSJET_ADMIN_TOKEN_FILE", &good),
    ]);
    assert!(
        refused.contains("PRESSJET_ADMIN_TOKEN_FILE") && !refused.contains(secret),
        "{refused}"
    );

    for (name, contents) in [
        ("short", "too-short\n".to_owned()),
        ("long", "x".repeat(5000)),
        ("blank", "\n".into()),
        ("spaces", format!("{secret} {secret}")),
    ] {
        let path = token(name, &contents);
        let refused = refused_tenancy_start(&[
            ("PRESSJET_TENANCY_DATABASE_URL", database),
            ("PRESSJET_ADMIN_TOKEN_FILE", &path),
        ]);

        assert!(refused.contains("PRESSJET_ADMIN_TOKEN_FILE"), "{name}: {refused}");
        assert!(!refused.contains(secret) && !refused.contains("too-short"), "{name}: {refused}");
    }

    let missing = directory.join("missing").to_string_lossy().into_owned();
    let refused = refused_tenancy_start(&[
        ("PRESSJET_TENANCY_DATABASE_URL", database),
        ("PRESSJET_ADMIN_TOKEN_FILE", &missing),
    ]);
    assert!(refused.contains("PRESSJET_ADMIN_TOKEN_FILE"), "{refused}");

    // A good file and a database that is not there fails at the connection, still without the token.
    let refused = refused_tenancy_start(&[
        ("PRESSJET_TENANCY_DATABASE_URL", database),
        ("PRESSJET_ADMIN_TOKEN_FILE", &good),
    ]);
    assert!(
        !refused.contains(secret) && !refused.contains("PRESSJET_ADMIN_TOKEN_FILE"),
        "{refused}"
    );

    std::fs::remove_dir_all(&directory).ok();
}

/// A `/v1/generate` body with photos as base64, a data URL and a PNG: more than one kilobyte.
fn photo_document() -> Value {
    let first = include_bytes!("../../../web/assets/samples/invoice-batch-first.jpg");
    let last = include_bytes!("../../../web/assets/samples/invoice-batch-last.jpg");
    let image = |src: String| {
        json!({"type": "image", "properties": {"src": src, "style": {"width": 160, "height": 90}},
            "children": []})
    };
    let page =
        |children: Vec<Value>| json!({"type": "page", "properties": {}, "children": children});

    json!({"version": 1, "layout": {"type": "document", "properties": {"title": "Photos"},
    "children": [
        page(vec![image(STANDARD.encode(first)), image(STANDARD.encode(last))]),
        page(vec![
            image(format!("data:image/jpeg;base64,{}", STANDARD.encode(first))),
            image(STANDARD.encode(png(40, 30))),
            json!({"type": "text", "properties": {}, "children": ["After the photos"]}),
        ]),
    ]}})
}

/// The PDF without the identifiers krilla derives from the bytes it wrote.
fn without_ids(pdf: &[u8]) -> Vec<u8> {
    let mut text = pdf.to_vec();
    for (open, close) in
        [(&b"/ID["[..], &b"]"[..]), (b"<xmpMM:InstanceID>", b"<"), (b"<xmpMM:DocumentID>", b"<")]
    {
        if let Some(start) = text.windows(open.len()).position(|window| window == open)
            && let Some(length) =
                text[start + open.len()..].windows(close.len()).position(|window| window == close)
        {
            text.drain(start + open.len()..start + open.len() + length);
        }
    }
    text
}

#[test]
fn spooled_requests_render_the_pdf_a_request_held_in_memory_renders() {
    let held = Server::start(&[("PRESSJET_SPOOL_BYTES", "0")]);
    let spooled = Server::start(&[("PRESSJET_SPOOL_BYTES", "1024")]);
    let document = photo_document();

    let in_memory = held.post("/v1/generate", &document);
    let from_file = spooled.post("/v1/generate", &document);

    assert_eq!(in_memory.status, 200, "{}", String::from_utf8_lossy(&in_memory.body));
    assert_eq!(from_file.status, 200, "{}", String::from_utf8_lossy(&from_file.body));
    assert_eq!(from_file.body.len(), in_memory.body.len());
    assert_eq!(without_ids(&from_file.body), without_ids(&in_memory.body));

    // The same request again is answered from the cache, as one held in memory is.
    let again = spooled.post("/v1/generate", &document);
    assert_eq!(again.header("x-pressjet-served"), "cache");
    assert_eq!(again.body, from_file.body);
}

#[test]
fn spooled_requests_are_refused_as_requests_held_in_memory_are() {
    let held = Server::start(&[("PRESSJET_SPOOL_BYTES", "0")]);
    let spooled = Server::start(&[("PRESSJET_SPOOL_BYTES", "1024")]);
    let headers =
        [("authorization", &*format!("Bearer {KEY}")), ("content-type", "application/json")];
    let refusal = |server: &Server, body: &[u8]| {
        let reply = server.request("POST", "/v1/generate", Some(body), &headers);
        (reply.status, reply.json()["code"].clone(), reply.json()["detail"].clone())
    };

    let not_json = format!("{{\"version\": 1, \"layout\": \"{}", "x".repeat(4000));
    assert_eq!(refusal(&spooled, not_json.as_bytes()), refusal(&held, not_json.as_bytes()));

    let mut unknown = photo_document();
    unknown["surprise"] = json!(true);
    let unknown = unknown.to_string();
    assert_eq!(refusal(&spooled, unknown.as_bytes()), refusal(&held, unknown.as_bytes()));

    let mut broken = photo_document();
    broken["layout"]["children"][0]["children"][0]["properties"]["src"] =
        json!(format!("{}*", "A".repeat(4999)));
    let broken = broken.to_string();
    let (status, ..) = refusal(&spooled, broken.as_bytes());
    assert_eq!(status, 422);
    assert_eq!(refusal(&spooled, broken.as_bytes()), refusal(&held, broken.as_bytes()));

    let oversized =
        format!("{{\"version\": 1, \"layout\": \"{}\"}}", "x".repeat(MAXIMUM_REQUEST_BYTES));
    assert_eq!(refusal(&spooled, oversized.as_bytes()).0, 413);
}

#[test]
fn a_ticket_pinned_to_a_body_opens_it_when_the_body_is_spooled() {
    let directory =
        std::env::temp_dir().join(format!("pressjet-spool-tickets-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("a directory");
    let file = directory.join("keys.json");
    let (backend, backend_entry) = new_key(&["--id", "backend"]);
    std::fs::write(&file, json!({ "keys": [&backend_entry] }).to_string()).expect("the key file");
    let server = Server::start(&[
        ("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path")),
        ("PRESSJET_TICKET_KEYS", &ticket_key()),
        ("PRESSJET_SPOOL_BYTES", "1024"),
    ]);

    let issued = server.post_as(
        &backend,
        "/v1/tickets",
        &json!({"version": 1, "operation": "generate", "body": photo_document(), "expiresIn": 120}),
        &[],
    );
    assert_eq!(issued.status, 201, "{}", String::from_utf8_lossy(&issued.body));
    let answer = issued.json();
    let ticket = format!("Bearer {}", answer["ticket"].as_str().expect("a ticket"));
    let body = answer["body"].as_str().expect("the body to send").to_owned();
    let send = |body: &[u8]| {
        server.request(
            "POST",
            "/v1/generate",
            Some(body),
            &[("authorization", &ticket), ("content-type", "application/json")],
        )
    };

    let changed = body.replacen('{', "{ ", 1);
    let refused = send(changed.as_bytes());
    assert_eq!((refused.status, refused.json()["code"].clone()), (403, json!("ticket_mismatch")));

    let pdf = send(body.as_bytes());
    assert_eq!(pdf.status, 200, "{}", String::from_utf8_lossy(&pdf.body));
    assert!(pdf.body.starts_with(b"%PDF-"));
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn html_registry_resolves_link_and_import_and_blocks_private_fetch() {
    let server = Server::start(&[("PRESSJET_FETCH_ALLOW", "127.0.0.1")]);
    let upload = server.post(
        "/v1/assets",
        &json!({"name":"paper.css","data":STANDARD.encode("@page {size: A5}")}),
    );
    assert_eq!(upload.status, 201, "{}", String::from_utf8_lossy(&upload.body));
    let hash = upload.json()["sha256"].as_str().unwrap().to_owned();
    assert_eq!(hash.len(), 64);
    for id in [hash, "paper.css".to_string()] {
        for html in [
            "<link rel=stylesheet href='paper.css'>Hello",
            "<style>@import url('paper.css');</style>Hello",
        ] {
            let report = server
                .post("/v1/check", &json!({"version":1,"html":html,"assets":{"paper.css":id}}))
                .json();
            assert_eq!(report["pages"][0]["width"], 419.5, "{report}");
        }
    }
    let upload =
        server.post("/v1/assets", &json!({"name":"logo","data":STANDARD.encode(png(40,20))}));
    assert_eq!(upload.status, 201);
    let rendered=server.post("/v1/html",&json!({"version":1,"assets":{"logo.png":"logo"},"html":"<div style='height:40px;background-image:url(logo.png)'>Caption</div>"}));
    assert_eq!(rendered.status, 200, "{}", String::from_utf8_lossy(&rendered.body));
    let pdf = lopdf::Document::load_mem(&rendered.body).unwrap();
    assert!(pdf.objects.values().any(|obj| obj.as_stream().is_ok_and(|stream| {
        stream.dict.get(b"Subtype").and_then(|v| v.as_name()).ok() == Some(b"Image")
    })));
    let request = json!({"version":1,"html":"<link rel=stylesheet href='https://127.0.0.1/a.css'>Hello","fetch":true});
    assert_eq!(server.post("/v1/html", &request).status, 422);
}

#[test]
fn choice_controls_keep_square_widgets_in_tall_and_wide_slots() {
    let server = Server::start(&[]);
    let request = json!({"version":1, "forms":"fillable",
        "html":"<style>input{width:32pt;height:18pt}input:checked{width:18pt;height:32pt}</style>
        <input type=radio name=a><input type=radio name=b checked>
        <input type=checkbox name=c><input type=checkbox name=d checked>"});
    let reply = server.post("/v1/html", &request);
    assert_eq!(reply.status, 200);
    let pdf = lopdf::Document::load_mem(&reply.body).unwrap();
    let widgets: Vec<_> = pdf
        .objects
        .values()
        .filter_map(|obj| obj.as_dict().ok())
        .filter(|dict| dict.get(b"Subtype").and_then(|v| v.as_name()).ok() == Some(b"Widget"))
        .collect();
    assert_eq!(widgets.len(), 4);
    for widget in widgets {
        let rect = widget.get(b"Rect").unwrap().as_array().unwrap();
        let coord = |i: usize| rect[i].as_float().unwrap();
        assert!((coord(2) - coord(0) - 18.).abs() < 0.01);
        assert!((coord(3) - coord(1) - 18.).abs() < 0.01);
        // At a radius of half the side, the radio outline starts at the
        // midpoint and has no flat edge. Check the off and on appearances.
        if widget.has(b"Parent") {
            let appearance = widget.get(b"AP").unwrap().as_dict().unwrap();
            let states = appearance.get(b"N").unwrap().as_dict().unwrap();
            assert_eq!(states.len(), 2);
            for (_, state) in states.iter() {
                let stream = pdf.dereference(state).unwrap().1.as_stream().unwrap();
                let data = stream.get_plain_content().unwrap();
                let path = lopdf::content::Content::decode(&data).unwrap();
                let start = path.operations.iter().find(|op| op.operator == "m").unwrap();
                assert!((start.operands[0].as_float().unwrap() - 9.).abs() < 0.01);
            }
        }
    }
}

#[test]
fn print_selects_web_faces_before_license_checks_and_skips_hidden_images() {
    let server = Server::start(&[]);
    let font = include_bytes!("../../pressjet-engine/fonts/Archivo_400Regular.ttf");
    let mut restricted = font.to_vec();
    let record = font[12..].as_chunks::<16>().0.iter().find(|r| &r[..4] == b"OS/2").unwrap();
    let offset = u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize;
    restricted[offset + 8..offset + 10].copy_from_slice(&2u16.to_be_bytes());
    let sheet = "@font-face {font-family: Sample; font-weight:400; src:url(regular)}
                 @font-face {font-family: Sample; font-weight:500; src:url(medium)}
                 @media print { img[src$='.png'] {visibility:hidden} }";
    let request = |weight| {
        json!({
            "version":1,
            "html":format!("<style>{sheet}</style><p style='font: {weight} 12pt Sample'>First</p><img src='hidden.png'>"),
            "images":{"regular":STANDARD.encode(font),"medium":STANDARD.encode(&restricted),"hidden.png":STANDARD.encode(png(40,20))}
        })
    };
    let reply = server.post("/v1/html", &request(400));
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    let pdf = lopdf::Document::load_mem(&reply.body).unwrap();
    assert!(!pdf.objects.values().any(|obj| obj.as_stream().is_ok_and(|stream| {
        stream.dict.get(b"Subtype").and_then(|v| v.as_name()).ok() == Some(b"Image")
    })));
    let reply = server.post("/v1/html", &request(500));
    assert_eq!(reply.status, 422);
    assert!(reply.json()["detail"].as_str().unwrap().contains("0x0002"));
}

#[test]
fn html_accepts_web_fonts_and_image_formats() {
    let server = Server::start(&[]);
    let font = STANDARD.encode(include_bytes!("../../../web/assets/fonts/Geist-Variable.woff2"));
    let request = json!({"version":1,"html":"<style>@font-face{font-family:Geist;src:url(face)}body{font-family:Geist}</style>Hello","images":{"face":font}});
    let reply = server.post("/v1/html", &request);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    for data in [
        "R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==".to_owned(),
        "UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEADsD+JaQAA3AAAAAA".to_owned(),
        STANDARD.encode("<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'><rect width='20' height='20'/></svg>"),
    ]{
        let reply=server.post("/v1/html",&json!({"version":1,"html":"<img src='icon'>","images":{"icon":data}}));
        assert_eq!(reply.status,200,"{}",String::from_utf8_lossy(&reply.body));
    }
}

#[test]
fn html_missing_image_policy_preserves_alternative_text_only_in_browser_mode() {
    let server = Server::start(&[]);
    let mut request = json!({"version":1,"html":"<p>A<img width=120 height=45 alt='Diagram' src='https://example.invalid/expired'>B</p>"});
    assert_eq!(server.post("/v1/html", &request).status, 422);
    for mode in ["browser", "omit"] {
        request["onMissingResource"] = json!(mode);
        for fetch in [false, true] {
            request["fetch"] = json!(fetch);
            let reply = server.post("/v1/html", &request);
            assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
            let text = lopdf::Document::load_mem(&reply.body).unwrap().extract_text(&[1]).unwrap();
            assert_eq!(text.contains("Diagram"), mode == "browser", "{text}");
            assert!(text.contains("A") && text.contains("B"), "{text}");
        }
    }
}

#[test]
fn html_unreadable_image_and_missing_font_print_in_browser_mode() {
    let server = Server::start(&[]);
    // A PNG cut short: its header reads, its pixels do not.
    let cut = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR42mP8z8DwnwEEGBlh9BgPAAZsCf/8a1zRAAAAAElFTkSuQmCC";
    let garbage = STANDARD.encode("this is no image");
    for data in [cut, garbage.as_str()] {
        for (html, images) in [
            (format!("<p>A<img alt=Logo src='data:image/png;base64,{data}'>B</p>"), json!({})),
            ("<p>A<img alt=Logo src=logo.png>B</p>".to_owned(), json!({"logo.png": data})),
        ] {
            let mut request = json!({"version":1,"html":html,"images":images});
            assert_eq!(server.post("/v1/html", &request).status, 422);
            for mode in ["browser", "omit"] {
                request["onMissingResource"] = json!(mode);
                let reply = server.post("/v1/html", &request);
                assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
                let text =
                    lopdf::Document::load_mem(&reply.body).unwrap().extract_text(&[1]).unwrap();
                assert_eq!(text.contains("Logo"), mode == "browser", "{text}");
            }
        }
    }

    let mut request = json!({"version":1,"html":"<p style='font-family:Missing'>Text</p>"});
    assert_eq!(server.post("/v1/html", &request).status, 422);
    request["onMissingResource"] = json!("browser");
    let report = server.post("/v1/check", &request).json();
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["diagnostics"][0]["code"], "font_substituted", "{report}");
    assert_eq!(server.post("/v1/html", &request).status, 200);
}

#[test]
fn html_check_keeps_all_errors_and_groups_non_print_rules() {
    let server = Server::start(&[]);
    let html = format!(
        "<style>\n{}\n@keyframes x{{to{{color:red}}}}</style>\n{}",
        (0..130).map(|n| format!(".s{n}:hover{{color:blue}}")).collect::<String>(),
        (0..121).map(|n| format!("<img id='img{n}' src='missing{n}'>")).collect::<String>()
    );
    let report = server.post("/v1/check", &json!({"version":1,"html":html})).json();
    let entries = report["diagnostics"].as_array().unwrap();
    assert_eq!(entries.iter().filter(|d| d["severity"] == "error").count(), 121);
    assert_eq!(entries[0]["element"], "#img0");
    assert_eq!(entries[0]["line"], 4);
    let hover = entries.iter().find(|d| d["count"] == 130).unwrap();
    assert_eq!(hover["severity"], "info");
    assert_eq!(hover["line"], 2);
    assert_eq!(hover["source"], "style[1]");
}

#[test]
fn html_compat_explains_differences_and_excludes_inactive_rules() {
    let server = Server::start(&[]);
    let body = json!({"version":1,"compat":true,"html":"<style>a:hover {color:red}</style><script>document.write('total')</script><p>Report</p>"});
    let result = server.post("/v1/check", &body).json();
    let differences = result["compatibility"]["differences"].as_array().unwrap();
    assert_eq!(differences.len(), 1, "{result}");
    assert!(differences[0]["reason"].as_str().unwrap().contains("JavaScript"));
    assert!(differences[0]["fix"].as_str().unwrap().contains("DOM"));
    assert_eq!(server.post("/v1/html", &body).status, 400);
}
