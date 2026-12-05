//! Artifacts as objects in an S3-compatible bucket, `PRESSJET_ARTIFACT_STORE=s3`.
//!
//! Requests are signed with [`sigv4`] and sent with the blocking HTTP client on the blocking
//! pool. An object store replaces an object whole, so a reader sees the old bytes or the new ones.
//! A store that cannot be reached, times out or answers `5xx` is [`StoreError::Unavailable`]; one
//! that answers `4xx` refused the request. Errors carry the operation, the status and the store's
//! error code, never a credential, a signature or a URL.

use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use url::Url;

use super::sigv4::{self, Credentials};
use super::{ArtifactStore, StoreError, StoreFuture, Stored, stored, valid_key};

/// The bucket and how to reach it, read from the `PRESSJET_S3_` variables at start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The service's base URL, such as `https://s3.eu-west-1.amazonaws.com` or
    /// `http://127.0.0.1:9000`, with no path.
    pub endpoint: Url,
    pub bucket: String,
    pub region: String,
    /// Whether objects are addressed as `<endpoint>/<bucket>/<key>`; otherwise the bucket is the
    /// first label of the host, `<bucket>.<endpoint host>/<key>`.
    pub path_style: bool,
    pub credentials: Credentials,
}

/// The longest object `get` reads into memory.
const MAXIMUM_OBJECT_BYTES: u64 = 256 * 1024 * 1024;
/// How much of an error answer is read to find its code.
const MAXIMUM_ERROR_BYTES: u64 = 16 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// The longest one read or write on the connection may wait.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest one whole request may take, so a stalled store frees its blocking thread.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// The hex SHA-256 of an empty body.
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

pub(crate) struct S3Store {
    client: Arc<Client>,
}

struct Client {
    agent: ureq::Agent,
    scheme: String,
    /// The `Host` header: the bucket's host, with the port when it is not the scheme's own.
    host: String,
    /// The path before each key: `/<bucket>/` in path style, `/` otherwise.
    prefix: String,
    region: String,
    credentials: Credentials,
}

impl S3Store {
    pub(crate) fn new(settings: &Settings) -> S3Store {
        let endpoint = &settings.endpoint;
        let mut host = endpoint.host_str().unwrap_or_default().to_owned();
        if let Some(port) = endpoint.port() {
            host = format!("{host}:{port}");
        }
        let prefix = if settings.path_style {
            format!("/{}/", sigv4::encode(&settings.bucket, false))
        } else {
            host = format!("{}.{host}", settings.bucket);
            "/".to_owned()
        };
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_per_read(Some(TRANSFER_TIMEOUT))
            .timeout_per_write(Some(TRANSFER_TIMEOUT))
            .timeout_global(Some(REQUEST_TIMEOUT))
            .build()
            .into();
        let client = Client {
            agent,
            scheme: endpoint.scheme().to_owned(),
            host,
            prefix,
            region: settings.region.clone(),
            credentials: settings.credentials.clone(),
        };
        S3Store { client: Arc::new(client) }
    }
}

impl Client {
    /// The encoded path of `key`, which must be valid.
    fn path(&self, key: &str) -> String {
        format!("{}{}", self.prefix, sigv4::encode(key, true))
    }

    /// Sends one signed request for `key` and returns the answer, whatever its status.
    fn send(
        &self,
        method: &'static str,
        key: &str,
        body: Option<Vec<u8>>,
    ) -> Result<ureq::http::Response<ureq::Body>, StoreError> {
        let path = self.path(key);
        let payload_sha256 = body
            .as_deref()
            .map_or(EMPTY_SHA256.to_owned(), |body| sigv4::hex(&Sha256::digest(body)));
        let content_type: &[(&str, &str)] =
            if body.is_some() { &[("content-type", "application/pdf")] } else { &[] };
        let request = sigv4::Request {
            method,
            host: &self.host,
            path: &path,
            headers: content_type,
            payload_sha256: &payload_sha256,
        };
        let signed =
            sigv4::sign(&request, &self.credentials, &self.region, OffsetDateTime::now_utc());
        let mut builder = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}://{}{path}", self.scheme, self.host))
            .header("host", &self.host);
        for (name, value) in content_type {
            builder = builder.header(*name, *value);
        }
        for (name, value) in signed {
            builder = builder.header(name, value);
        }
        let sent = match body {
            Some(body) => builder.body(body).map(|request| self.agent.run(request)),
            None => builder.body(()).map(|request| self.agent.run(request)),
        };
        sent.map_err(|_| StoreError::Refused(format!("{method} could not be built")))?
            .map_err(|error| StoreError::Unavailable(format!("{method} {}", transport(&error))))
    }
}

/// What went wrong on the way to the store, in words that hold no address or credential.
fn transport(error: &ureq::Error) -> &'static str {
    match error {
        ureq::Error::Timeout(_) => "timed out",
        ureq::Error::HostNotFound => "found no such host",
        ureq::Error::ConnectionFailed => "could not connect",
        ureq::Error::Io(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
            "was refused a connection"
        }
        ureq::Error::Io(_) => "failed on the connection",
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "failed TLS",
        _ => "failed",
    }
}

/// The store's error code in an error answer, such as `AccessDenied`, when it reads as one.
fn error_code(response: &mut ureq::http::Response<ureq::Body>) -> Option<String> {
    let text = response
        .body_mut()
        .with_config()
        .limit(MAXIMUM_ERROR_BYTES)
        .read_to_string()
        .unwrap_or_default();
    text.split_once("<Code>")
        .and_then(|(_, rest)| rest.split_once("</Code>"))
        .map(|(code, _)| code)
        .filter(|code| {
            !code.is_empty() && code.len() <= 64 && code.bytes().all(|c| c.is_ascii_alphanumeric())
        })
        .map(str::to_owned)
}

/// The error for an answer that is not a success: `5xx`, `408` and `429` may pass, other `4xx`
/// will not. The store's error code is kept in the reason when there is one.
fn refusal(method: &str, mut response: ureq::http::Response<ureq::Body>) -> StoreError {
    let code = error_code(&mut response);
    failure(method, response.status().as_u16(), code.as_deref())
}

fn failure(method: &str, status: u16, code: Option<&str>) -> StoreError {
    let reason = match code {
        Some(code) => format!("{method} answered {status} ({code})"),
        None => format!("{method} answered {status}"),
    };
    if status >= 500 || status == 408 || status == 429 {
        StoreError::Unavailable(reason)
    } else {
        StoreError::Refused(reason)
    }
}

/// Runs a blocking request off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, StoreError> + Send + 'static,
) -> Result<T, StoreError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| StoreError::Unavailable(error.to_string()))?
}

fn checked(key: &str) -> Result<String, StoreError> {
    if valid_key(key) {
        Ok(key.to_owned())
    } else {
        Err(StoreError::Refused("invalid artifact key".into()))
    }
}

impl ArtifactStore for S3Store {
    fn put<'a>(&'a self, key: &'a str, pdf: &'a [u8]) -> StoreFuture<'a, Stored> {
        Box::pin(async move {
            let owned = checked(key)?;
            let client = self.client.clone();
            let body = pdf.to_vec();
            let result = stored(key, &body);
            blocking(move || {
                let response = client.send("PUT", &owned, Some(body))?;
                if response.status().is_success() { Ok(()) } else { Err(refusal("PUT", response)) }
            })
            .await?;
            Ok(result)
        })
    }

    fn get<'a>(&'a self, key: &'a str) -> StoreFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let key = checked(key)?;
            let client = self.client.clone();
            blocking(move || {
                let mut response = client.send("GET", &key, None)?;
                match response.status().as_u16() {
                    200 => response
                        .body_mut()
                        .with_config()
                        .limit(MAXIMUM_OBJECT_BYTES)
                        .read_to_vec()
                        .map(Some)
                        .map_err(|error| match error {
                            ureq::Error::BodyExceedsLimit(_) => {
                                StoreError::Refused("GET answered an object too large".into())
                            }
                            error => {
                                StoreError::Unavailable(format!("GET body {}", transport(&error)))
                            }
                        }),
                    // A missing key is nothing stored; a missing bucket is a store set up wrong.
                    404 => match error_code(&mut response).as_deref() {
                        None | Some("NoSuchKey") => Ok(None),
                        code => Err(failure("GET", 404, code)),
                    },
                    _ => Err(refusal("GET", response)),
                }
            })
            .await
        })
    }

    fn delete<'a>(&'a self, key: &'a str) -> StoreFuture<'a, ()> {
        Box::pin(async move {
            let key = checked(key)?;
            let client = self.client.clone();
            blocking(move || {
                let response = client.send("DELETE", &key, None)?;
                match response.status().as_u16() {
                    200..=299 | 404 => Ok(()),
                    _ => Err(refusal("DELETE", response)),
                }
            })
            .await
        })
    }

    fn download_url(&self, key: &str, expires_in: Duration) -> Option<String> {
        let client = &self.client;
        valid_key(key).then(|| {
            sigv4::presign_get(
                &client.scheme,
                &client.host,
                &client.path(key),
                &client.credentials,
                &client.region,
                OffsetDateTime::now_utc(),
                expires_in.as_secs(),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;
    use std::thread::JoinHandle;

    use zeroize::Zeroizing;

    use super::*;

    const SECRET: &str = "a-secret-that-never-leaves-the-signer";

    /// One request as the store sent it.
    #[derive(Debug)]
    struct Seen {
        line: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Seen {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
        }
    }

    /// A local HTTP server that answers each connection with the next scripted answer.
    struct Responder {
        port: u16,
        seen: Arc<Mutex<Vec<Seen>>>,
        thread: Option<JoinHandle<()>>,
    }

    impl Responder {
        fn start(answers: Vec<(u16, &'static str)>) -> Responder {
            let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
            let port = listener.local_addr().expect("address").port();
            let seen = Arc::new(Mutex::new(Vec::new()));
            let record = seen.clone();
            let thread = std::thread::spawn(move || {
                for (status, body) in answers {
                    let (stream, _) = listener.accept().expect("connection");
                    let mut reader = BufReader::new(stream);
                    let mut line = String::new();
                    reader.read_line(&mut line).expect("request line");
                    let mut headers = Vec::new();
                    loop {
                        let mut header = String::new();
                        reader.read_line(&mut header).expect("header");
                        let header = header.trim_end();
                        if header.is_empty() {
                            break;
                        }
                        let (name, value) = header.split_once(':').expect("header shape");
                        headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
                    }
                    let length = headers
                        .iter()
                        .find(|(name, _)| name == "content-length")
                        .map_or(0, |(_, value)| value.parse().expect("length"));
                    let mut request_body = vec![0; length];
                    reader.read_exact(&mut request_body).expect("body");
                    record.lock().expect("record").push(Seen {
                        line: line.trim_end().to_owned(),
                        headers,
                        body: request_body,
                    });
                    let answer = format!(
                        "HTTP/1.1 {status} Answer\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    reader.get_mut().write_all(answer.as_bytes()).expect("answer");
                }
            });
            Responder { port, seen, thread: Some(thread) }
        }

        fn store(&self) -> S3Store {
            store(&format!("http://127.0.0.1:{}", self.port), true)
        }

        fn finish(mut self) -> Vec<Seen> {
            self.thread.take().expect("thread").join().expect("responder");
            std::mem::take(&mut self.seen.lock().expect("seen"))
        }
    }

    fn store(endpoint: &str, path_style: bool) -> S3Store {
        S3Store::new(&Settings {
            endpoint: Url::parse(endpoint).expect("endpoint"),
            bucket: "pressjet-artifacts".into(),
            region: "eu-west-1".into(),
            path_style,
            credentials: Credentials {
                access_key_id: "PRESSJETEXAMPLEKEY".into(),
                secret_access_key: Zeroizing::new(SECRET.into()),
            },
        })
    }

    const KEY: &str = "acme/2026/12/job.pdf";

    #[tokio::test]
    async fn s3_sends_signed_requests_to_the_object_path() {
        let responder = Responder::start(vec![(200, ""), (200, "%PDF-stored"), (204, "")]);
        let store = responder.store();
        let pdf = b"%PDF-1.7\n%%EOF\n";

        let stored = store.put(KEY, pdf).await.expect("put");
        let read = store.get(KEY).await.expect("get");
        store.delete(KEY).await.expect("delete");

        assert_eq!(stored.bytes, pdf.len() as u64);
        assert_eq!(read.as_deref(), Some(&b"%PDF-stored"[..]));
        let port = responder.port;
        let seen = responder.finish();
        let lines: Vec<&str> = seen.iter().map(|seen| seen.line.as_str()).collect();
        assert_eq!(
            lines,
            [
                "PUT /pressjet-artifacts/acme/2026/12/job.pdf HTTP/1.1",
                "GET /pressjet-artifacts/acme/2026/12/job.pdf HTTP/1.1",
                "DELETE /pressjet-artifacts/acme/2026/12/job.pdf HTTP/1.1",
            ]
        );
        let put = &seen[0];
        assert_eq!(put.body, pdf);
        assert_eq!(put.header("host"), Some(format!("127.0.0.1:{port}").as_str()));
        assert_eq!(put.header("content-type"), Some("application/pdf"));
        assert_eq!(
            put.header("x-amz-content-sha256"),
            Some(sigv4::hex(&Sha256::digest(pdf)).as_str())
        );
        let authorization = put.header("authorization").expect("authorization");
        assert!(
            authorization.starts_with(
                "AWS4-HMAC-SHA256 Credential=PRESSJETEXAMPLEKEY/"
            ) && authorization.contains("/eu-west-1/s3/aws4_request,SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date,Signature="),
            "{authorization}"
        );
        assert_eq!(seen[1].header("x-amz-content-sha256"), Some(EMPTY_SHA256));
        assert!(seen.iter().all(|seen| seen.header("x-amz-date").is_some()));
    }

    #[tokio::test]
    async fn s3_answers_are_classified_by_status() {
        let denied = "<?xml version=\"1.0\"?><Error><Code>AccessDenied</Code>\
                      <Message>Access Denied.</Message></Error>";
        let responder = Responder::start(vec![
            (503, "<Error><Code>SlowDown</Code></Error>"),
            (403, denied),
            (400, "<Error><Code>a code that is not one</Code></Error>"),
            (404, "<Error><Code>NoSuchKey</Code></Error>"),
            (404, ""),
            (404, "<Error><Code>NoSuchBucket</Code></Error>"),
            (500, ""),
            (404, "<Error><Code>NoSuchKey</Code></Error>"),
            (404, "<Error><Code>NoSuchBucket</Code></Error>"),
        ]);
        let store = responder.store();

        assert_eq!(
            store.put(KEY, b"%PDF").await,
            Err(StoreError::Unavailable("PUT answered 503 (SlowDown)".into()))
        );
        assert_eq!(
            store.put(KEY, b"%PDF").await,
            Err(StoreError::Refused("PUT answered 403 (AccessDenied)".into()))
        );
        assert_eq!(
            store.put(KEY, b"%PDF").await,
            Err(StoreError::Refused("PUT answered 400".into()))
        );
        // Only a missing key is nothing stored; a missing bucket is an error.
        assert_eq!(store.get(KEY).await, Ok(None));
        assert_eq!(store.get(KEY).await, Ok(None));
        assert_eq!(
            store.get(KEY).await,
            Err(StoreError::Refused("GET answered 404 (NoSuchBucket)".into()))
        );
        assert_eq!(store.get(KEY).await, Err(StoreError::Unavailable("GET answered 500".into())));
        assert_eq!(store.delete(KEY).await, Ok(()));
        // A missing bucket answers 404 too; a put there is refused.
        assert_eq!(
            store.put(KEY, b"%PDF").await,
            Err(StoreError::Refused("PUT answered 404 (NoSuchBucket)".into()))
        );
        responder.finish();
    }

    #[tokio::test]
    async fn s3_a_store_that_cannot_be_reached_is_unavailable_and_named_without_secrets() {
        let port = TcpListener::bind("127.0.0.1:0")
            .expect("listener")
            .local_addr()
            .expect("address")
            .port();
        let store = store(&format!("http://127.0.0.1:{port}"), true);

        for error in [
            store.put(KEY, b"%PDF").await.expect_err("put"),
            store.get(KEY).await.map(|_| ()).expect_err("get"),
            store.delete(KEY).await.expect_err("delete"),
        ] {
            let StoreError::Unavailable(reason) = &error else { panic!("{error:?}") };
            for hidden in [SECRET, "127.0.0.1", "Signature", "pressjet-artifacts", "acme"] {
                assert!(!reason.contains(hidden), "{reason}");
            }
        }
    }

    #[tokio::test]
    async fn s3_refuses_keys_that_could_name_another_object() {
        let store = store("http://127.0.0.1:9", true);

        assert!(matches!(store.put("../x.pdf", b"%PDF").await, Err(StoreError::Refused(_))));
        assert!(matches!(store.get("a//x.pdf").await, Err(StoreError::Refused(_))));
        assert!(store.download_url("/x.pdf", Duration::from_secs(60)).is_none());
    }

    #[test]
    fn s3_download_urls_are_presigned_for_the_bucket_address() {
        let path_style = store("http://127.0.0.1:9000", true)
            .download_url("%2E/2026/12/job.pdf", Duration::from_secs(3_600))
            .expect("url");
        let virtual_host = store("https://s3.eu-west-1.amazonaws.com", false)
            .download_url(KEY, Duration::from_secs(3_600))
            .expect("url");

        assert!(
            path_style.starts_with(
                "http://127.0.0.1:9000/pressjet-artifacts/%252E/2026/12/job.pdf\
                 ?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=PRESSJETEXAMPLEKEY%2F"
            ),
            "{path_style}"
        );
        assert!(
            virtual_host.starts_with(
                "https://pressjet-artifacts.s3.eu-west-1.amazonaws.com/acme/2026/12/job.pdf?"
            ),
            "{virtual_host}"
        );
        for url in [&path_style, &virtual_host] {
            assert!(url.contains("%2Feu-west-1%2Fs3%2Faws4_request&"), "{url}");
            assert!(url.contains("&X-Amz-Expires=3600&X-Amz-SignedHeaders=host&X-Amz-Signature="));
            assert!(!url.contains(SECRET));
        }
    }
}
