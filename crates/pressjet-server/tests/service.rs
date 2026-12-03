//! The server through its real HTTP and process boundary.

use std::io::Read;
use std::net::TcpListener;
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
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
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
        let port = TcpListener::bind("127.0.0.1:0")
            .expect("a free port")
            .local_addr()
            .expect("an address")
            .port();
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
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        if !variables
            .iter()
            .any(|(name, _)| ["PRESSJET_API_KEYS_FILE", "PRESSJET_AUTH"].contains(name))
        {
            command.env("PRESSJET_API_KEY", KEY);
        }

        for (name, value) in variables {
            command.env(name, value);
        }

        let server = Server {
            child: command.spawn().expect("the server starts"),
            origin: format!("http://127.0.0.1:{port}"),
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
    let server = Server::start(&[]);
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
    // a P (veraPDF 7.2-17, -19, -20).
    assert_eq!(
        tags(&reply.body),
        "Document(H1 L(LI(LBody(P)) LI(LBody) LI(LBody(P)) LI(LBody(P)) LI(LBody(P))) \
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
            "signature": {
                "name": "PressJet QA", "reason": "Certificate",
                "signingTime": "2026-12-02T10:00:00Z", "certify": true
            }
        }),
    );
    assert_eq!(signed.status, 200, "{}", String::from_utf8_lossy(&signed.body));
    assert_eq!(tags(&signed.body), expected);
    let signed = lopdf::Document::load_mem(&signed.body).unwrap();
    let perms = signed.catalog().unwrap().get_deref(b"Perms", &signed).unwrap();
    assert!(perms.as_dict().unwrap().has(b"DocMDP"));
}

#[test]
fn stamps_marks_and_names_its_refusals() {
    let server = Server::start(&[]);
    let unsigned = server.post("/v1/generate", &generate_body("Stamp me"));
    assert_eq!(unsigned.status, 200);
    let unsigned = STANDARD.encode(unsigned.body);

    // 1. A watermark stamps an unsigned PDF.
    let stamped = server.post(
        "/v1/stamp",
        &json!({ "version": 1, "pdf": unsigned, "watermark": { "label": "VOIDED" } }),
    );
    assert_eq!(stamped.status, 200, "{}", String::from_utf8_lossy(&stamped.body));
    assert_eq!(stamped.header("content-type"), "application/pdf");
    assert!(stamped.body.starts_with(b"%PDF-"));

    // 2. The answer is a valid PDF: it rasterizes.
    let raster = server.post(
        "/v1/rasterize",
        &json!({
            "version": 1, "bytes": STANDARD.encode(&stamped.body), "options": { "scale": 1 }
        }),
    );
    assert_eq!(raster.status, 200, "{}", String::from_utf8_lossy(&raster.body));

    // 3. A signed PDF is refused with its own code.
    let signed = STANDARD.encode(include_bytes!("../../../web/blog/samples/signed-invoice.pdf"));
    let refused = server.post(
        "/v1/stamp",
        &json!({ "version": 1, "pdf": signed, "watermark": { "label": "VOIDED" } }),
    );
    assert_eq!(refused.status, 422);
    assert_eq!(refused.header("content-type"), "application/problem+json");
    assert_eq!(refused.json()["code"], "pdf_already_signed");
    assert_eq!(refused.json()["title"], "The PDF is already signed");
    assert_eq!(refused.json()["detail"], "Stamping needs an unsigned PDF");

    // 4. A PDF with form fields is refused with its own code.
    let html = include_str!("../../../examples/forms/intake.html");
    let form = server.post("/v1/html", &json!({ "version": 1, "html": html }));
    assert_eq!(form.status, 200, "{}", String::from_utf8_lossy(&form.body));
    let refused = server.post(
        "/v1/stamp",
        &json!({
            "version": 1, "pdf": STANDARD.encode(form.body), "watermark": { "label": "VOIDED" }
        }),
    );
    assert_eq!(refused.status, 422);
    assert_eq!(refused.json()["code"], "pdf_has_form_fields");
    assert_eq!(refused.json()["title"], "The PDF has form fields");

    // 5. A request with nothing to stamp is malformed.
    let empty = server.post("/v1/stamp", &json!({ "version": 1, "pdf": unsigned }));
    assert_eq!(empty.status, 400);
    assert_eq!(empty.json()["code"], "invalid_request");

    // 7. /v1/info lists the operation.
    let info = server.request("GET", "/v1/info", None, &[]).json();
    assert!(info["operations"].as_array().unwrap().contains(&json!("stamp")));

    // 6. A key's operations decide whether it may stamp.
    let directory = std::env::temp_dir().join(format!("pressjet-stamp-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("a directory");
    let file = directory.join("keys.json");
    let (without, mut without_entry) = new_key(&["--id", "without"]);
    let (with, mut with_entry) = new_key(&["--id", "with"]);
    without_entry["operations"] = json!(["generate"]);
    with_entry["operations"] = json!(["generate", "stamp"]);
    std::fs::write(&file, json!({ "keys": [without_entry, with_entry] }).to_string())
        .expect("the key file");
    let keyed = Server::start(&[("PRESSJET_API_KEYS_FILE", file.to_str().expect("a path"))]);
    let body = json!({ "version": 1, "pdf": unsigned, "watermark": { "label": "VOIDED" } });
    let denied = keyed.post_as(&without, "/v1/stamp", &body, &[]);
    assert_eq!(denied.status, 403);
    assert_eq!(denied.json()["code"], "forbidden");
    assert_eq!(keyed.post_as(&with, "/v1/stamp", &body, &[]).status, 200);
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
fn html_returns_real_interactive_form_fields() {
    let server = Server::start(&[]);
    let html = include_str!("../../../examples/forms/intake.html");
    let reply = server.post("/v1/html", &json!({ "version": 1, "html": html }));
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
        (answer["valid"].clone(), answer["page"].clone(), answer["totalPages"].clone()),
        (json!(true), json!(2), json!(3))
    );
    assert_eq!(
        (answer["signature"].clone(), answer["documentMatches"].clone()),
        (json!("absent"), json!(true))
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
    let length = u16::try_from(rows.len()).expect("a small image");
    let mut zlib = vec![0x78, 0x01, 1];
    zlib.extend_from_slice(&length.to_le_bytes());
    zlib.extend_from_slice(&(!length).to_le_bytes());
    zlib.extend_from_slice(&rows);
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
