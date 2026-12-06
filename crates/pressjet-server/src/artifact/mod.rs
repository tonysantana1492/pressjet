//! Where durable-job output is kept: an [`ArtifactStore`] holds each PDF under a key the job row
//! records, so the row stays small and the bytes can live in PostgreSQL, on a filesystem or in an
//! S3-compatible bucket.
//!
//! A job is marked succeeded only after its artifact is stored, and a retried job writes the same
//! key again, so an interrupted attempt leaves nothing that a client can be served.

mod file;
mod postgres;
mod s3;
mod sigv4;

use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

pub(crate) use file::FileStore;
pub(crate) use postgres::PostgresStore;
pub(crate) use s3::S3Store;
pub use s3::Settings as S3Settings;
pub use sigv4::Credentials;

/// What a store kept: the key, its length and its SHA-256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    pub key: String,
    pub bytes: u64,
    pub sha256: [u8; 32],
}

/// Why a store did not do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// The store could not be reached or could not write now; the same request may succeed later.
    Unavailable(String),
    /// The store refused this request; repeating it as it is will not help.
    Refused(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Unavailable(reason) => {
                write!(formatter, "unavailable: {reason}")
            }
            StoreError::Refused(reason) => write!(formatter, "refused: {reason}"),
        }
    }
}

impl std::error::Error for StoreError {}

/// The future of a store operation, boxed so the store can be chosen at start as a trait object.
pub type StoreFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, StoreError>> + Send + 'a>>;

/// A place to keep rendered PDFs by key.
pub trait ArtifactStore: Send + Sync {
    /// Stores `pdf` under `key`, replacing what the key held. A reader sees the old bytes or the
    /// new ones, never part of either.
    fn put<'a>(&'a self, key: &'a str, pdf: &'a [u8]) -> StoreFuture<'a, Stored>;
    /// The bytes under `key`, or `None` when it holds nothing.
    fn get<'a>(&'a self, key: &'a str) -> StoreFuture<'a, Option<Vec<u8>>>;
    /// Removes `key`; removing a key that holds nothing succeeds.
    fn delete<'a>(&'a self, key: &'a str) -> StoreFuture<'a, ()>;
    /// A time-limited URL the client can download from directly, when the backend has one.
    fn download_url(&self, key: &str, expires_in: Duration) -> Option<String>;
}

/// The store the operator chose with `PRESSJET_ARTIFACT_STORE`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Backend {
    /// The table `pressjet_artifacts` in the durable jobs database.
    #[default]
    Postgres,
    /// Files under `PRESSJET_ARTIFACT_DIR`.
    File(PathBuf),
    /// Objects in an S3-compatible bucket, from the `PRESSJET_S3_` variables.
    S3(S3Settings),
}

/// The artifact settings read from the environment at start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub backend: Backend,
    /// Days a job's PDF is kept after it succeeds; zero keeps it as long as the job.
    pub retention_days: u32,
    /// Whether `GET /v1/jobs/{id}/pdf` with an API key answers with a redirect to a
    /// [`ArtifactStore::download_url`] instead of the bytes.
    pub redirect: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            backend: Backend::Postgres,
            retention_days: DEFAULT_RETENTION_DAYS,
            redirect: false,
        }
    }
}

/// How long a redirect's presigned URL works.
pub const REDIRECT_SECONDS: u64 = 3_600;

/// Seven days, as long as durable jobs kept their PDFs before the artifact store.
pub const DEFAULT_RETENTION_DAYS: u32 = 7;

/// Longest key a store accepts.
const MAXIMUM_KEY_LENGTH: usize = 512;

/// Whether `key` is relative, made of `/`-separated segments of letters, digits, `-`, `_`, `.`
/// and `%`, none of them empty, `.` or `..`, so no backend can read it as a path outside its root.
pub(crate) fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAXIMUM_KEY_LENGTH
        && key.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.%".contains(&c))
        })
}

/// A job's key: `<project>/<yyyy>/<mm>/<job id>.pdf`, with `month` as `yyyy/mm` from the day the
/// job was queued, so every attempt of one job writes the same key. A project id may be `.` or
/// `..`, which are written `%2E` and `%2E%2E`; `%` never appears in a project id.
pub(crate) fn job_key(project: &str, month: &str, id: &str) -> String {
    let project = match project {
        "." => "%2E",
        ".." => "%2E%2E",
        project => project,
    };
    format!("{project}/{month}/{id}.pdf")
}

/// The SHA-256 and length of `pdf`, stored under `key`.
pub(crate) fn stored(key: &str, pdf: &[u8]) -> Stored {
    use sha2::{Digest, Sha256};

    Stored { key: key.to_owned(), bytes: pdf.len() as u64, sha256: Sha256::digest(pdf).into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_job_keys_follow_the_project_month_layout() {
        assert_eq!(job_key("acme", "2026/12", "Ab-_9"), "acme/2026/12/Ab-_9.pdf");
        assert!(valid_key(&job_key("acme", "2026/12", "Ab-_9")));
        // Project ids may be any 1 to 64 letters, digits, '-', '_' or '.'.
        assert_eq!(job_key("..", "2026/01", "x"), "%2E%2E/2026/01/x.pdf");
        assert!(valid_key(&job_key("..", "2026/01", "x")));
        assert!(valid_key(&job_key(".", "2026/01", "x")));
        assert!(valid_key(&job_key(".hidden", "2026/01", "x")));
    }

    #[test]
    fn artifact_settings_default_to_postgres_for_seven_days() {
        assert_eq!(
            Settings::default(),
            Settings { backend: Backend::Postgres, retention_days: 7, redirect: false }
        );
    }

    #[test]
    fn artifact_keys_that_could_name_another_path_are_invalid() {
        for key in [
            "",
            "/abs.pdf",
            "../x.pdf",
            "a/../x.pdf",
            "a/./x.pdf",
            "a//x.pdf",
            "a/",
            "a\\x.pdf",
            "a/x~1.pdf",
            "a/\0.pdf",
            "a b.pdf",
        ] {
            assert!(!valid_key(key), "{key:?}");
        }
        assert!(!valid_key(&"a".repeat(MAXIMUM_KEY_LENGTH + 1)));
    }
}
