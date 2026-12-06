//! AWS Signature Version 4 for the requests the S3 store sends: an `Authorization` header for
//! `PUT`, `GET` and `DELETE`, and the query of a presigned `GET` a client can follow by itself.

use std::fmt::{self, Write as _};

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use time::{OffsetDateTime, UtcOffset};
use zeroize::Zeroizing;

/// The payload hash a presigned URL signs: the body of a `GET` is not known when it is signed.
pub(crate) const UNSIGNED_PAYLOAD: &str = "UNSIGNED-PAYLOAD";

/// The longest a presigned URL may last: seven days, as S3 allows.
pub(crate) const MAXIMUM_PRESIGNED_SECONDS: u64 = 604_800;

/// An access key and its secret. The secret never appears in `Debug` output.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub access_key_id: String,
    pub secret_access_key: Zeroizing<String>,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Credentials")
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"<redacted>")
            .finish()
    }
}

/// A request to sign. It has no query: the store addresses objects by path alone.
pub(crate) struct Request<'a> {
    pub(crate) method: &'a str,
    /// The `Host` header as it is sent: the host, and the port when it is not the scheme's own.
    pub(crate) host: &'a str,
    /// The path as it is sent, already percent-encoded with [`encode`].
    pub(crate) path: &'a str,
    /// Headers to sign besides `host` and the `x-amz-` ones, with lowercase names.
    pub(crate) headers: &'a [(&'a str, &'a str)],
    /// The lowercase hex SHA-256 of the body.
    pub(crate) payload_sha256: &'a str,
}

/// Headers to add to a request: `x-amz-date`, `x-amz-content-sha256` and `authorization`.
pub(crate) type Headers = Vec<(&'static str, String)>;

/// The headers that sign `request` at `now` for the S3 service of `region`.
pub(crate) fn sign(
    request: &Request,
    credentials: &Credentials,
    region: &str,
    now: OffsetDateTime,
) -> Headers {
    let moment = Moment::new(now);
    let mut headers: Vec<(&str, &str)> = vec![
        ("host", request.host),
        ("x-amz-content-sha256", request.payload_sha256),
        ("x-amz-date", &moment.timestamp),
    ];
    headers.extend_from_slice(request.headers);
    headers.sort_unstable_by_key(|(name, _)| *name);
    let signed_headers = headers.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(";");
    let canonical_headers: String =
        headers.iter().map(|(name, value)| format!("{name}:{}\n", value.trim())).collect();
    let canonical = format!(
        "{}\n{}\n\n{canonical_headers}\n{signed_headers}\n{}",
        request.method, request.path, request.payload_sha256
    );
    let signature = signature(&canonical, credentials, region, &moment);
    let authorization = format!(
        "{ALGORITHM} Credential={}/{},SignedHeaders={signed_headers},Signature={signature}",
        credentials.access_key_id,
        moment.scope(region)
    );

    vec![
        ("x-amz-date", moment.timestamp.clone()),
        ("x-amz-content-sha256", request.payload_sha256.to_owned()),
        ("authorization", authorization),
    ]
}

/// A URL for `GET <scheme>://<host><path>` that works without credentials for `expires_in`
/// seconds (at most seven days) from `now`, signing only the `host` header.
pub(crate) fn presign_get(
    scheme: &str,
    host: &str,
    path: &str,
    credentials: &Credentials,
    region: &str,
    now: OffsetDateTime,
    expires_in: u64,
) -> String {
    let moment = Moment::new(now);
    let credential = format!("{}/{}", credentials.access_key_id, moment.scope(region));
    // Already in the order of their encoded names, as the canonical query needs.
    let query = [
        ("X-Amz-Algorithm", ALGORITHM.to_owned()),
        ("X-Amz-Credential", credential),
        ("X-Amz-Date", moment.timestamp.clone()),
        ("X-Amz-Expires", expires_in.min(MAXIMUM_PRESIGNED_SECONDS).to_string()),
        ("X-Amz-SignedHeaders", "host".to_owned()),
    ]
    .iter()
    .map(|(name, value)| format!("{}={}", encode(name, false), encode(value, false)))
    .collect::<Vec<_>>()
    .join("&");
    let canonical = format!("GET\n{path}\n{query}\nhost:{host}\n\nhost\n{UNSIGNED_PAYLOAD}");
    let signature = signature(&canonical, credentials, region, &moment);

    format!("{scheme}://{host}{path}?{query}&X-Amz-Signature={signature}")
}

/// `text` percent-encoded as SigV4 asks: letters, digits, `-`, `_`, `.` and `~` stay, every other
/// byte becomes `%XX` in capitals; `/` stays when `keep_slash`, as in a path.
pub(crate) fn encode(text: &str, keep_slash: bool) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) || keep_slash && byte == b'/' {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

const ALGORITHM: &str = "AWS4-HMAC-SHA256";

/// The signing time in the two forms SigV4 uses.
struct Moment {
    /// `yyyymmddThhmmssZ`
    timestamp: String,
    /// `yyyymmdd`
    day: String,
}

impl Moment {
    fn new(now: OffsetDateTime) -> Moment {
        let now = now.to_offset(UtcOffset::UTC);
        let day = format!("{:04}{:02}{:02}", now.year(), u8::from(now.month()), now.day());
        let timestamp = format!("{day}T{:02}{:02}{:02}Z", now.hour(), now.minute(), now.second());
        Moment { timestamp, day }
    }

    /// `<day>/<region>/s3/aws4_request`
    fn scope(&self, region: &str) -> String {
        format!("{}/{region}/s3/aws4_request", self.day)
    }
}

/// The hex HMAC-SHA256 of the string to sign for `canonical`, with the key derived for the day,
/// the region and the S3 service.
fn signature(canonical: &str, credentials: &Credentials, region: &str, moment: &Moment) -> String {
    let string_to_sign = format!(
        "{ALGORITHM}\n{}\n{}\n{}",
        moment.timestamp,
        moment.scope(region),
        hex(&Sha256::digest(canonical.as_bytes()))
    );
    let secret = Zeroizing::new(format!("AWS4{}", credentials.secret_access_key.as_str()));
    let mut key = Zeroizing::new(secret.as_bytes().to_vec());
    for part in [moment.day.as_str(), region, "s3", "aws4_request"] {
        key = Zeroizing::new(hmac(&key, part.as_bytes()));
    }
    hex(&hmac(&key, string_to_sign.as_bytes()))
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// Lowercase hex, as SigV4 writes hashes and signatures.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2013-05-24T00:00:00Z, the moment of the published examples.
    fn example_moment() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_369_353_600).expect("moment")
    }

    // The examples of the S3 API reference, "Signature Calculations for the Authorization Header"
    // and "Authenticating Requests: Using Query Parameters".
    fn example_credentials() -> Credentials {
        Credentials {
            access_key_id: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_access_key: Zeroizing::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into()),
        }
    }

    const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    #[test]
    fn sigv4_signs_the_published_get_object_example() {
        let request = Request {
            method: "GET",
            host: "examplebucket.s3.amazonaws.com",
            path: "/test.txt",
            headers: &[("range", "bytes=0-9")],
            payload_sha256: EMPTY_SHA256,
        };

        let headers = sign(&request, &example_credentials(), "us-east-1", example_moment());

        assert_eq!(
            headers,
            vec![
                ("x-amz-date", "20130524T000000Z".to_owned()),
                ("x-amz-content-sha256", EMPTY_SHA256.to_owned()),
                (
                    "authorization",
                    "AWS4-HMAC-SHA256 \
                     Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,\
                     SignedHeaders=host;range;x-amz-content-sha256;x-amz-date,\
                     Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
                        .to_owned()
                ),
            ]
        );
    }

    #[test]
    fn sigv4_signs_the_published_put_object_example() {
        // `PUT /test$file.text` with the body "Welcome to Amazon S3." and two more signed headers.
        let request = Request {
            method: "PUT",
            host: "examplebucket.s3.amazonaws.com",
            path: &format!("/{}", encode("test$file.text", true)),
            headers: &[
                ("date", "Fri, 24 May 2013 00:00:00 GMT"),
                ("x-amz-storage-class", "REDUCED_REDUNDANCY"),
            ],
            payload_sha256: "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072",
        };

        let headers = sign(&request, &example_credentials(), "us-east-1", example_moment());

        assert_eq!(request.path, "/test%24file.text");
        assert_eq!(
            headers.last().map(|(_, value)| value.as_str()),
            Some(
                "AWS4-HMAC-SHA256 \
                 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,\
                 SignedHeaders=date;host;x-amz-content-sha256;x-amz-date;x-amz-storage-class,\
                 Signature=98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd"
            )
        );
    }

    #[test]
    fn sigv4_presigns_the_published_get_object_example() {
        let url = presign_get(
            "https",
            "examplebucket.s3.amazonaws.com",
            "/test.txt",
            &example_credentials(),
            "us-east-1",
            example_moment(),
            86_400,
        );

        assert_eq!(
            url,
            "https://examplebucket.s3.amazonaws.com/test.txt\
             ?X-Amz-Algorithm=AWS4-HMAC-SHA256\
             &X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request\
             &X-Amz-Date=20130524T000000Z&X-Amz-Expires=86400&X-Amz-SignedHeaders=host\
             &X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
        );
    }

    #[test]
    fn sigv4_presigned_urls_last_seven_days_at_most() {
        let url = presign_get(
            "http",
            "127.0.0.1:9000",
            "/bucket/a.pdf",
            &example_credentials(),
            "us-east-1",
            OffsetDateTime::from_unix_timestamp(1_796_464_800).expect("moment"),
            MAXIMUM_PRESIGNED_SECONDS * 2,
        );

        assert!(url.contains("&X-Amz-Expires=604800&"), "{url}");
    }

    #[test]
    fn sigv4_encodes_everything_but_unreserved_characters() {
        assert_eq!(encode("acme/2026/12/Ab-_9.pdf", true), "acme/2026/12/Ab-_9.pdf");
        assert_eq!(encode("%2E%2E/x~y.pdf", true), "%252E%252E/x~y.pdf");
        assert_eq!(encode("a/b c+é", false), "a%2Fb%20c%2B%C3%A9");
    }

    #[test]
    fn sigv4_credentials_never_show_their_secret() {
        let shown = format!("{:?}", example_credentials());

        assert!(shown.contains("AKIAIOSFODNN7EXAMPLE"), "{shown}");
        assert!(!shown.contains("EXAMPLEKEY"), "{shown}");
    }
}
