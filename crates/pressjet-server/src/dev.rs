//! Loopback preview sessions own their inputs and publish only completed snapshots.
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::{Router, routing::get};
use pressjet_engine::Limits;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config::local_limits;
use crate::{append_html_diagnostics, compile_html, date_archival_layout};

const PAGE: &str = include_str!("dev.html");
const INPUT_LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy)]
enum Mode {
    Template,
    Html,
    Json,
}

struct Input {
    root: PathBuf,
    source: PathBuf,
    data: Option<PathBuf>,
    styles: Option<PathBuf>,
    mode: Mode,
}

#[derive(Default)]
struct Snapshot {
    revision: u64,
    report: Value,
    error: Option<String>,
    source: Option<Value>,
    pdf: Option<(u64, Bytes)>,
}

struct Session {
    authority: String,
    token: String,
    limits: Limits,
    snapshot: RwLock<Snapshot>,
    raster_slot: Arc<tokio::sync::Semaphore>,
}

fn read(path: &Path, root: &Path) -> Result<Vec<u8>, String> {
    let resolved = path.canonicalize().map_err(|error| format!("{}: {error}", path.display()))?;
    if !resolved.starts_with(root) || !resolved.is_file() {
        return Err(format!("{} must be a regular file inside the preview root", path.display()));
    }
    let mut bytes = Vec::new();
    fs::File::open(resolved)
        .and_then(|file| file.take(INPUT_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() as u64 > INPUT_LIMIT {
        return Err(format!("{} exceeds the 4 MiB preview limit", path.display()));
    }
    Ok(bytes)
}

impl Input {
    fn files(&self) -> Result<Vec<Vec<u8>>, String> {
        std::iter::once(&self.source)
            .chain(self.data.iter())
            .chain(self.styles.iter())
            .map(|path| read(path, &self.root))
            .collect()
    }

    fn render(
        &self,
        files: &[Vec<u8>],
        limits: &Limits,
    ) -> Result<(Value, Bytes, Option<Value>), String> {
        crate::COMPILED.with(|found| found.borrow_mut().clear());
        let parse =
            |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).map_err(|e| e.to_string());
        let mut source = None;
        let mut body = match self.mode {
            Mode::Template => {
                let layout =
                    pressjet_engine::expand_template(&parse(&files[0])?, &parse(&files[1])?)?;
                json!({"version": 1, "layout": layout})
            }
            Mode::Html => {
                let html = std::str::from_utf8(&files[0]).map_err(|e| e.to_string())?;
                let styles = files
                    .get(1)
                    .map(|css| std::str::from_utf8(css))
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .collect::<Vec<_>>();
                compile_html(json!({"version": 1, "html": html, "stylesheets": styles}))?
            }
            Mode::Json => {
                let value = parse(&files[0])?;
                let wrapped = value.get("version").is_some();
                let hash: String =
                    Sha256::digest(&files[0]).iter().map(|byte| format!("{byte:02x}")).collect();
                source = Some(json!({
                    "sha256": hash,
                    "pointerPrefix": if wrapped { "/layout" } else { "" },
                }));
                if wrapped { value } else { json!({"version": 1, "layout": value}) }
            }
        };
        date_archival_layout(body.get_mut("layout"));
        let (mut report, pdf) =
            pressjet_engine::check_and_generate(&body, limits, source.is_some())
                .map_err(|error| error.message)?;
        append_html_diagnostics(&mut report);
        if let (Some(source), Some(report)) = (source.as_mut(), report.as_object_mut()) {
            source["fragments"] = report.remove("fragments").unwrap_or_else(|| json!([]));
            if let Some(omitted) = report.remove("omittedFragments") {
                source["omittedFragments"] = omitted;
            }
        }
        Ok((report, pdf.unwrap_or_default().into(), source))
    }
}

fn watch(input: Input, session: Arc<Session>, stopped: std::sync::mpsc::Receiver<()>) {
    let mut previous = None;
    let mut revision = 0;
    loop {
        let files = input.files();
        let fingerprint = files
            .as_ref()
            .map(|files| files.iter().map(Sha256::digest).collect::<Vec<_>>())
            .map_err(Clone::clone);
        if previous.as_ref() != Some(&fingerprint) {
            let result = files.and_then(|files| input.render(&files, &session.limits));
            let mut snapshot = session.snapshot.write().expect("preview snapshot");
            revision += 1;
            snapshot.revision = revision;
            match result {
                Ok((report, pdf, source)) => {
                    snapshot.error = (!pdf.starts_with(b"%PDF-"))
                        .then(|| "Fix the reported layout issues to refresh the preview.".into());
                    snapshot.report = report;
                    snapshot.source = source;
                    if snapshot.error.is_none() {
                        snapshot.pdf = Some((revision, pdf));
                    }
                }
                Err(error) => {
                    snapshot.report = Value::Null;
                    snapshot.source = None;
                    snapshot.error = Some(error);
                }
            }
            previous = Some(fingerprint);
        }
        if !matches!(
            stopped.recv_timeout(Duration::from_millis(300)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ) {
            break;
        }
    }
}

async fn serve(State(session): State<Arc<Session>>, headers: HeaderMap, uri: Uri) -> Response {
    let expected = format!("http://{}", session.authority);
    if headers.get(header::HOST).and_then(|host| host.to_str().ok()) != Some(&session.authority)
        || headers
            .get(header::ORIGIN)
            .is_some_and(|origin| origin.as_bytes() != expected.as_bytes())
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let prefix = format!("/{}", session.token);
    let Some(route) = uri.path().strip_prefix(&prefix) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let response = if let Some(path) = route.strip_prefix("/page/") {
        raster(&session, path).await
    } else {
        document_response(&session, route, uri.query() == Some("source=1"))
    };
    let (mut parts, body) = response.into_parts();
    for (name, value) in [
        ("cache-control", "no-store"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
    ] {
        parts.headers.insert(name, axum::http::HeaderValue::from_static(value));
    }
    Response::from_parts(parts, body)
}

async fn raster(session: &Session, path: &str) -> Response {
    let Some((revision, page)) = path.split_once('/').and_then(|(revision, page)| {
        Some((revision.parse::<u64>().ok()?, page.parse::<usize>().ok()?))
    }) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(pdf) = session
        .snapshot
        .read()
        .expect("preview snapshot")
        .pdf
        .as_ref()
        .filter(|(current, _)| *current == revision)
        .map(|(_, pdf)| pdf.clone())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(slot) = session.raster_slot.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let limits = session.limits;
    let result = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        pressjet_engine::preview_pdf_pages(&pdf, page, 1, 1.0, &limits)
    })
    .await;
    match result {
        Ok(Ok(preview)) => (
            [(header::CONTENT_TYPE, "image/png")],
            preview.pages.into_iter().next().expect("one selected page").png,
        )
            .into_response(),
        _ => StatusCode::UNPROCESSABLE_ENTITY.into_response(),
    }
}

fn document_response(session: &Session, route: &str, include_source: bool) -> Response {
    let snapshot = session.snapshot.read().expect("preview snapshot");
    match route {
        "/" => ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], PAGE).into_response(),
        "/status" => axum::Json(json!({
            "revision": snapshot.revision,
            "pdfRevision": snapshot.pdf.as_ref().map(|(rev, _)| rev),
            "error": snapshot.error,
            "report": snapshot.report,
            "source": include_source.then_some(&snapshot.source).and_then(Option::as_ref),
        }))
        .into_response(),
        path => match &snapshot.pdf {
            Some((rev, pdf)) if path == format!("/pdf/{rev}") => {
                ([(header::CONTENT_TYPE, "application/pdf")], pdf.clone()).into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        },
    }
}

pub fn command(args: &[&str]) -> Result<(), String> {
    const OPTIONS: [&str; 3] = ["--data", "--css", "--root"];
    crate::known_flags(args, &OPTIONS, &["--html", "--json"])?;
    let inputs = crate::positional(args, &OPTIONS);
    let [source] = inputs.as_slice() else {
        return Err(
            "Usage: pressjet dev SOURCE [--data DATA | --html [--css CSS] | --json] [--root DIR]"
                .into(),
        );
    };
    let data = crate::option(args, &["--data"])?.map(PathBuf::from);
    let styles = crate::option(args, &["--css"])?.map(PathBuf::from);
    let mode = match (data.is_some(), args.contains(&"--html"), args.contains(&"--json")) {
        (true, false, false) => Mode::Template,
        (false, true, false) => Mode::Html,
        (false, false, true) => Mode::Json,
        _ => return Err("Select exactly one of --data, --html and --json".into()),
    };
    if styles.is_some() && !matches!(mode, Mode::Html) {
        return Err("--css requires --html".into());
    }
    let root = Path::new(crate::option(args, &["--root"])?.unwrap_or("."))
        .canonicalize()
        .map_err(|error| format!("preview root: {error}"))?;
    let source = PathBuf::from(source);
    let input = Input { root, source, data, styles, mode };
    let limits = local_limits()?;
    let mut secret = [0; 24];
    getrandom::fill(&mut secret).map_err(|e| e.to_string())?;
    let token = secret.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(start(input, token, limits)).map_err(|error| error.to_string())
}

async fn start(input: Input, token: String, limits: Limits) -> io::Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let authority = listener.local_addr()?.to_string();
    let session = Arc::new(Session {
        authority,
        token,
        limits,
        snapshot: RwLock::default(),
        raster_slot: Arc::new(tokio::sync::Semaphore::new(1)),
    });
    println!("http://{}/{}/", session.authority, session.token);
    let (stop, stopped) = std::sync::mpsc::channel();
    let watcher = std::thread::spawn({
        let session = session.clone();
        move || watch(input, session, stopped)
    });
    let app = Router::new().fallback(get(serve)).with_state(session);
    let result = axum::serve(listener, app).with_graceful_shutdown(crate::stop_signal()).await;
    drop(stop);
    let _ = watcher.join();
    result
}
