//! Saved documents. A render asked for with `"store": true` keeps its PDF in the [`ArtifactStore`]
//! and answers with a document: an id, the PDF's length, SHA-256 and pages, the caller's metadata
//! and when it expires. The project that stored it reads, lists and deletes it; every other project
//! is answered as if it did not exist.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use deadpool_postgres::Pool as Database;
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio_postgres::Row;

use crate::artifact::{self, ArtifactStore, StoreError};
use crate::keys::{Key, Kind};
use crate::pool::{Failure, Format, Payload};

use super::jobs::{CLEANUP_BATCH, CLEANUP_BATCHES, redirect, store_unavailable, unavailable};
use super::{App, Exchange, JSON, with_body};

const ROOT: &str = "/v1/documents";
const PREFIX: &str = "doc_";
/// Random bytes in an id, written as twice as many hexadecimal digits after [`PREFIX`].
const ID_BYTES: usize = 16;
const MAX_METADATA_KEYS: usize = 16;
const MAX_METADATA_KEY_CHARACTERS: usize = 64;
const MAX_METADATA_VALUE_CHARACTERS: usize = 256;
const DEFAULT_LIMIT: i64 = 20;
const MAX_LIMIT: i64 = 100;
/// The most a document's JSON takes: its fixed members, and 16 metadata keys and values of 64 and
/// 256 characters, each character at most 6 bytes once escaped. A stored render reserves this much
/// of the response budget before it saves, so no refusal can follow a document it recorded.
pub(super) const MAX_ANSWER_BYTES: usize = 32 * 1024;
/// The longest `Idempotency-Key`, as for durable jobs.
const MAX_IDEMPOTENCY_KEY: usize = 128;
/// The columns a document's JSON is made of.
const COLUMNS: &str = "id, bytes, sha256, pages, metadata,
    to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created,
    to_char(expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS expires";
/// Rows of documents that have not expired; cleanup removes the others.
const LIVE: &str = "(expires_at IS NULL OR expires_at > clock_timestamp())";

type Error = Box<dyn std::error::Error + Send + Sync>;

/// Saved documents in the durable jobs database, their PDFs in the jobs' artifact store.
pub(super) struct Documents {
    database: Database,
    store: Arc<dyn ArtifactStore>,
    /// Whether a PDF is answered with a redirect to the store, as job PDFs are.
    redirect: bool,
    /// Days a document is kept; zero keeps it until it is deleted.
    retention_days: u32,
}

/// What a render asked to keep with its document.
pub(super) struct Storage {
    metadata: Map<String, Value>,
}

/// A stored render's `Idempotency-Key` and the hash of the request it names: its path and body as
/// sent, `store` and `metadata` included.
pub(super) struct Idempotency {
    key: String,
    hash: [u8; 32],
}

/// The document a stored render answers, and whether this request made it.
pub(super) struct Saved {
    created: bool,
    id: String,
    json: Bytes,
}

impl Saved {
    fn read(row: &Row, created: bool) -> Saved {
        let document = document(row);
        let id = document["id"].as_str().unwrap_or_default().to_owned();
        Saved { created, id, json: document.to_string().into() }
    }

    /// The answer: `201` with the new document, or `200` with the one a repeated request made,
    /// either way with its `Location`.
    pub(super) fn response(&self, body: Body) -> Response {
        let status = if self.created { StatusCode::CREATED } else { StatusCode::OK };
        let mut response = with_body(status, JSON, body);
        if let Ok(location) = HeaderValue::from_str(&format!("{ROOT}/{}", self.id)) {
            response.headers_mut().insert(header::LOCATION, location);
        }
        response
    }

    pub(super) fn json(&self) -> Bytes {
        self.json.clone()
    }
}

/// The `Idempotency-Key` of a stored render, if it sent one, with the hash of the request: the
/// same key and hash answer the document already made, the same key with another request `409`.
pub(super) fn idempotency(
    headers: &HeaderMap,
    path: &str,
    body: &[u8],
) -> Result<Option<Idempotency>, Failure> {
    idempotency_with(headers, || {
        Sha256::new().chain_update(path).chain_update([0]).chain_update(body).finalize().into()
    })
}

/// As [`idempotency`], for a body hashed as it arrived: `hash` is SHA-256 of the path, a zero
/// byte and the body (see `spool::Spooled::idempotency`).
pub(super) fn idempotency_with(
    headers: &HeaderMap,
    hash: impl FnOnce() -> [u8; 32],
) -> Result<Option<Idempotency>, Failure> {
    let Some(value) = headers.get("idempotency-key") else { return Ok(None) };
    let key = value
        .to_str()
        .ok()
        .filter(|key| {
            (1..=MAX_IDEMPOTENCY_KEY).contains(&key.len())
                && key.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
        .ok_or(Failure::new(400, "invalid_idempotency_key"))?;
    Ok(Some(Idempotency { key: key.to_owned(), hash: hash() }))
}

fn idempotency_conflict(detail: &str) -> Failure {
    Failure { detail: Some(detail.into()), ..Failure::new(409, "idempotency_conflict") }
}

enum Endpoint<'a> {
    List,
    Document(&'a str),
    Pdf(&'a str),
}

fn endpoint(path: &str) -> Option<Endpoint<'_>> {
    if path == ROOT {
        return Some(Endpoint::List);
    }
    let suffix = path.strip_prefix(ROOT)?.strip_prefix('/')?;
    match suffix.strip_suffix("/pdf") {
        Some(id) => valid_id(id).then_some(Endpoint::Pdf(id)),
        None => valid_id(suffix).then_some(Endpoint::Document(suffix)),
    }
}

/// Whether `path` is under `/v1/documents`; shapes that name no route answer 404.
pub(super) fn matches(path: &str) -> bool {
    path == ROOT || path.starts_with("/v1/documents/")
}

/// Whether `id` has the shape of a document id: `doc_` and 32 lowercase hexadecimal digits.
fn valid_id(id: &str) -> bool {
    id.strip_prefix(PREFIX).is_some_and(|digits| {
        digits.len() == 2 * ID_BYTES
            && digits.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
    })
}

pub(super) fn new_id() -> Result<String, Failure> {
    let mut random = [0_u8; ID_BYTES];
    getrandom::fill(&mut random).map_err(|_| Failure::new(500, "internal_error"))?;
    Ok(format!("{PREFIX}{}", hex(&random)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn invalid(detail: &str) -> Failure {
    Failure { detail: Some(detail.into()), ..Failure::new(400, "invalid_request") }
}

/// The members of a JSON object in their order, each value as its exact text.
struct Members(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Members {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Members, D::Error> {
        struct Read;

        impl<'de> Visitor<'de> for Read {
            type Value = Members;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Members, A::Error> {
                let mut members = Vec::new();
                while let Some(member) = map.next_entry::<String, Box<RawValue>>()? {
                    members.push(member);
                }
                Ok(Members(members))
            }
        }

        deserializer.deserialize_map(Read)
    }
}

/// The members of a JSON object in their order, each value as its exact text where it lies.
struct BorrowedMembers<'a>(Vec<(&'a str, &'a RawValue)>);

impl<'de> Deserialize<'de> for BorrowedMembers<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Read;

        impl<'de> Visitor<'de> for Read {
            type Value = BorrowedMembers<'de>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object with plain member names")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut members = Vec::new();
                while let Some(member) = map.next_entry::<&'de str, &'de RawValue>()? {
                    members.push(member);
                }
                Ok(BorrowedMembers(members))
            }
        }

        deserializer.deserialize_map(Read)
    }
}

/// Takes `store` and `metadata` out of a render request, so the engine reads the request it
/// always did. A body without a top-level `store` is left byte for byte as it is; `"store": false`
/// is a plain render. Answers what to keep with a stored render.
pub(super) fn take_storage(body: &mut Bytes) -> Result<Option<Storage>, Failure> {
    if !body.windows(7).any(|window| window == b"\"store\"") {
        return Ok(None);
    }
    // Anything but an object is the engine's to refuse, as before.
    let Ok(Members(members)) = serde_json::from_slice::<Members>(body.as_ref()) else {
        return Ok(None);
    };
    let Some(storage) =
        storage_request(members.iter().map(|(name, value)| (name.as_str(), &**value)))?
    else {
        return Ok(None);
    };
    let kept = members.iter().filter(|(name, _)| name != "store" && name != "metadata");

    let mut rebuilt = Vec::with_capacity(body.len());
    rebuilt.push(b'{');
    for (index, (name, value)) in kept.enumerate() {
        if index > 0 {
            rebuilt.push(b',');
        }
        serde_json::to_writer(&mut rebuilt, name)
            .map_err(|_| Failure::new(500, "internal_error"))?;
        rebuilt.push(b':');
        rebuilt.extend_from_slice(value.get().as_bytes());
    }
    rebuilt.push(b'}');
    *body = rebuilt.into();

    Ok(storage)
}

/// What [`take_storage`] would take from a body that is not rewritten (a spooled one), read
/// without copying it: `None` without a top-level `store`, otherwise the storage asked for
/// (`None` for `"store": false`). The worker drops `store` and `metadata` before rendering.
pub(super) fn read_storage(body: &[u8]) -> Result<Option<Option<Storage>>, Failure> {
    // Anything but an object is the engine's to refuse, as before.
    let Ok(BorrowedMembers(members)) = serde_json::from_slice::<BorrowedMembers>(body) else {
        return Ok(None);
    };
    storage_request(members.into_iter())
}

/// What a request's top-level members ask to keep: `None` without a `store` member, otherwise
/// the storage asked for (`None` for `"store": false`).
fn storage_request<'a>(
    members: impl Iterator<Item = (&'a str, &'a RawValue)> + Clone,
) -> Result<Option<Option<Storage>>, Failure> {
    let named = |name: &str| members.clone().filter(|(member, _)| *member == name).count();
    if named("store") == 0 {
        return Ok(None);
    }
    if named("store") > 1 || named("metadata") > 1 {
        return Err(invalid("`store` and `metadata` may each appear once"));
    }

    let mut store = false;
    let mut metadata = None;
    for (name, value) in members {
        if name == "store" {
            store = serde_json::from_str(value.get())
                .map_err(|_| invalid("`store` must be true or false"))?;
        } else if name == "metadata" {
            metadata = Some(read_metadata(value)?);
        }
    }
    if !store && metadata.is_some() {
        return Err(invalid("`metadata` is kept only with `\"store\": true`"));
    }

    Ok(Some(store.then(|| Storage { metadata: metadata.unwrap_or_default() })))
}

/// The caller's metadata: an object of at most 16 keys of 1 to 64 characters, each with a string
/// of at most 256 characters. Details name the rule, never the caller's keys or values.
fn read_metadata(value: &RawValue) -> Result<Map<String, Value>, Failure> {
    let Ok(Value::Object(members)) = serde_json::from_str::<Value>(value.get()) else {
        return Err(invalid("`metadata` must be an object of string values"));
    };
    if members.len() > MAX_METADATA_KEYS {
        return Err(invalid("`metadata` holds at most 16 keys"));
    }
    for (name, value) in &members {
        if name.is_empty() || name.chars().count() > MAX_METADATA_KEY_CHARACTERS {
            return Err(invalid("Each `metadata` key must be 1 to 64 characters long"));
        }
        if !value.as_str().is_some_and(|text| text.chars().count() <= MAX_METADATA_VALUE_CHARACTERS)
        {
            return Err(invalid(
                "Each `metadata` value must be a string of at most 256 characters",
            ));
        }
        // PostgreSQL cannot keep U+0000 in JSON, so it is refused before anything is rendered.
        if name.contains('\0') || value.as_str().is_some_and(|text| text.contains('\0')) {
            return Err(invalid("`metadata` keys and values cannot contain U+0000"));
        }
    }
    Ok(members)
}

/// A document's JSON from its row.
fn document(row: &Row) -> Value {
    let id: &str = row.get("id");
    json!({
        "id": id,
        "bytes": row.get::<_, i64>("bytes"),
        "sha256": hex(row.get::<_, &[u8]>("sha256")),
        "pages": row.get::<_, i32>("pages"),
        "url": format!("{ROOT}/{id}/pdf"),
        "createdAt": row.get::<_, &str>("created"),
        "expiresAt": row.get::<_, Option<&str>>("expires"),
        "metadata": row.get::<_, Value>("metadata"),
    })
}

fn json_response(status: StatusCode, data: &Value) -> Response {
    with_body(status, JSON, data.to_string())
}

/// `after` and `limit` from a listing's query; anything else is refused.
fn list_query(query: Option<&str>) -> Result<(String, i64), Failure> {
    let mut after = None;
    let mut limit = None;
    for pair in query.unwrap_or("").split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        match name {
            "after" if after.is_none() => {
                if !valid_id(value) {
                    return Err(invalid("`after` must be a document id"));
                }
                after = Some(value.to_owned());
            }
            "limit" if limit.is_none() => {
                let parsed = value
                    .parse::<i64>()
                    .ok()
                    .filter(|limit| (1..=MAX_LIMIT).contains(limit))
                    .ok_or_else(|| invalid("`limit` must be a whole number from 1 to 100"))?;
                limit = Some(parsed);
            }
            _ => return Err(invalid("The query takes `after` and `limit`, each at most once")),
        }
    }
    // Every id sorts after the empty string.
    Ok((after.unwrap_or_default(), limit.unwrap_or(DEFAULT_LIMIT)))
}

/// `yyyy/mm` of today in UTC, the month a document's key is filed under.
fn this_month() -> String {
    let now = time::OffsetDateTime::now_utc();
    format!("{:04}/{:02}", now.year(), u8::from(now.month()))
}

impl Documents {
    pub(super) fn new(
        database: Database,
        store: Arc<dyn ArtifactStore>,
        redirect: bool,
        retention_days: u32,
    ) -> Documents {
        Documents { database, store, redirect, retention_days }
    }

    /// The document an earlier request with the same `Idempotency-Key` made, if any. A key that
    /// named another request, or a document that has since expired, is refused with `409`.
    pub(super) async fn replay(
        &self,
        project: &str,
        idempotency: &Idempotency,
    ) -> Result<Option<Saved>, Failure> {
        let client = self.database.get().await.map_err(unavailable)?;
        let Some(row) = client
            .query_opt(
                format!(
                    "SELECT {COLUMNS}, request_hash, {LIVE} AS live FROM pressjet_documents
                     WHERE project = $1 AND idempotency_key = $2"
                )
                .as_str(),
                &[&project, &idempotency.key],
            )
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        if row.get::<_, Option<&[u8]>>("request_hash") != Some(idempotency.hash.as_slice()) {
            return Err(idempotency_conflict(
                "This idempotency key already identifies a different request",
            ));
        }
        if !row.get::<_, bool>("live") {
            return Err(idempotency_conflict(
                "This idempotency key identifies a document that has expired",
            ));
        }
        Ok(Some(Saved::read(&row, false)))
    }

    /// Stores a rendered PDF for `project` and records it. The PDF is stored first and recorded
    /// only once the store kept it; a record that cannot be written, or that a concurrent request
    /// with the same `Idempotency-Key` wrote first, takes its PDF back out of the store.
    async fn save(
        &self,
        project: &str,
        pdf: &[u8],
        pages: i32,
        storage: Storage,
        idempotency: Option<&Idempotency>,
        allowance: Duration,
    ) -> Result<Saved, Failure> {
        let id = new_id()?;
        let key = artifact::job_key(project, &this_month(), &id);
        let upload = self.store.put(&key, pdf);
        let stored = tokio::time::timeout(allowance, upload).await.unwrap_or_else(|_| {
            Err(StoreError::Unavailable("the upload did not finish in time".into()))
        });
        let stored = match stored {
            Ok(stored) => stored,
            Err(error @ StoreError::Unavailable(_)) => return Err(store_unavailable(error)),
            Err(refused) => {
                let _ = store_unavailable(refused);
                return Err(Failure::new(500, "internal_error"));
            }
        };
        let retention = i32::try_from(self.retention_days).unwrap_or(i32::MAX);
        let metadata = Value::Object(storage.metadata);
        let idempotency_key = idempotency.map(|idempotency| idempotency.key.as_str());
        let request_hash = idempotency.map(|idempotency| idempotency.hash.as_slice());
        let recorded = async {
            let client = self.database.get().await.map_err(unavailable)?;
            client
                .query_opt(
                    format!(
                        "INSERT INTO pressjet_documents
                         (id, project, artifact_key, bytes, sha256, pages, metadata, expires_at,
                          idempotency_key, request_hash)
                         VALUES ($1, $2, $3, $4, $5, $6, $7, CASE WHEN $8::int4 > 0
                             THEN clock_timestamp() + make_interval(days => $8) END, $9, $10)
                         ON CONFLICT (project, idempotency_key) WHERE idempotency_key IS NOT NULL
                         DO NOTHING
                         RETURNING {COLUMNS}"
                    )
                    .as_str(),
                    &[
                        &id,
                        &project,
                        &stored.key,
                        &(stored.bytes as i64),
                        &stored.sha256.as_slice(),
                        &pages,
                        &metadata,
                        &retention,
                        &idempotency_key,
                        &request_hash,
                    ],
                )
                .await
                .map_err(unavailable)
        }
        .await;
        let failure = match recorded {
            Ok(Some(row)) => return Ok(Saved::read(&row, true)),
            // Another request with the same key recorded its document first: answer that one.
            Ok(None) => None,
            Err(failure) => Some(failure),
        };
        if let Err(error) = self.store.delete(&key).await {
            eprintln!("PressJet artifact store: unrecorded document key {key} kept: {error}");
        }
        match (failure, idempotency) {
            (Some(failure), _) => Err(failure),
            (None, Some(idempotency)) => {
                self.replay(project, idempotency).await?.ok_or(Failure::new(503, "server_busy"))
            }
            (None, None) => Err(Failure::new(500, "internal_error")),
        }
    }

    async fn get(&self, project: &str, id: &str) -> Result<Response, Failure> {
        let client = self.database.get().await.map_err(unavailable)?;
        let row = client
            .query_opt(
                format!(
                    "SELECT {COLUMNS} FROM pressjet_documents
                     WHERE project = $1 AND id = $2 AND {LIVE}"
                )
                .as_str(),
                &[&project, &id],
            )
            .await
            .map_err(unavailable)?
            .ok_or(Failure::new(404, "not_found"))?;
        Ok(json_response(StatusCode::OK, &document(&row)))
    }

    async fn list(&self, project: &str, after: &str, limit: i64) -> Result<Response, Failure> {
        let client = self.database.get().await.map_err(unavailable)?;
        let rows = client
            .query(
                format!(
                    "SELECT {COLUMNS} FROM pressjet_documents
                     WHERE project = $1 AND id > $2 AND {LIVE}
                     ORDER BY id LIMIT $3"
                )
                .as_str(),
                &[&project, &after, &(limit + 1)],
            )
            .await
            .map_err(unavailable)?;
        let more = rows.len() as i64 > limit;
        let documents: Vec<Value> = rows.iter().take(limit as usize).map(document).collect();
        let next = more.then(|| documents.last().map(|last| last["id"].clone())).flatten();
        Ok(json_response(StatusCode::OK, &json!({ "documents": documents, "next": next })))
    }

    /// The key a live document of `project` is stored under.
    async fn key(&self, project: &str, id: &str) -> Result<String, Failure> {
        let client = self.database.get().await.map_err(unavailable)?;
        let row = client
            .query_opt(
                format!(
                    "SELECT artifact_key FROM pressjet_documents
                     WHERE project = $1 AND id = $2 AND {LIVE}"
                )
                .as_str(),
                &[&project, &id],
            )
            .await
            .map_err(unavailable)?
            .ok_or(Failure::new(404, "not_found"))?;
        Ok(row.get(0))
    }

    async fn pdf(&self, key: &str) -> Result<Bytes, Failure> {
        self.store
            .get(key)
            .await
            .map_err(store_unavailable)?
            .map(Bytes::from)
            .ok_or(Failure::new(404, "not_found"))
    }

    /// Removes the PDF, then the record. When the store cannot delete, the record stays and the
    /// answer is `503`, so the client can ask again. A PDF the store no longer holds counts as
    /// deleted (every store succeeds in deleting a missing key), so a repeated request whose first
    /// attempt removed the PDF but not the record finishes the job.
    async fn delete(&self, project: &str, id: &str) -> Result<Response, Failure> {
        let key = self.key(project, id).await?;
        self.store.delete(&key).await.map_err(store_unavailable)?;
        let client = self.database.get().await.map_err(unavailable)?;
        client
            .execute(
                "DELETE FROM pressjet_documents WHERE project = $1 AND id = $2",
                &[&project, &id],
            )
            .await
            .map_err(unavailable)?;
        Ok(super::plain(StatusCode::NO_CONTENT))
    }
}

/// Deletes the PDFs of expired documents, then their records. A key the store does not delete is
/// logged and its record kept, to be tried at the next cleanup; it is skipped for the rest of this
/// one. A batch in which every deletion failed ends the pass: the store is likely down.
pub(super) async fn remove_expired(
    database: &Database,
    store: &dyn ArtifactStore,
) -> Result<(), Error> {
    let mut failed: Vec<String> = Vec::new();
    for _ in 0..CLEANUP_BATCHES {
        let mut client = database.get().await?;
        let tx = client.transaction().await?;
        // Claimed so that replicas cleaning at once take different rows.
        let expired = tx
            .query(
                "SELECT id, artifact_key FROM pressjet_documents
                 WHERE expires_at < clock_timestamp() AND NOT (id = ANY($2))
                 ORDER BY expires_at LIMIT $1 FOR UPDATE SKIP LOCKED",
                &[&CLEANUP_BATCH, &failed],
            )
            .await?;
        let mut removed = Vec::with_capacity(expired.len());
        for row in &expired {
            let id: &str = row.get("id");
            let key: &str = row.get("artifact_key");
            match store.delete(key).await {
                Ok(()) => removed.push(id),
                Err(error) => {
                    eprintln!(
                        "PressJet artifact store: expired document {key} not deleted: {error}"
                    );
                    failed.push(id.to_owned());
                }
            }
        }
        tx.execute("DELETE FROM pressjet_documents WHERE id = ANY($1)", &[&removed]).await?;
        tx.commit().await?;
        if (expired.len() as i64) < CLEANUP_BATCH || (removed.is_empty() && !expired.is_empty()) {
            break;
        }
    }
    Ok(())
}

impl App {
    /// Checks that the request may keep its render: a secret key, not a ticket, on a server with
    /// a database for documents.
    pub(super) fn documents_for(
        &self,
        key: &crate::keys::Key,
        exchange: &Exchange,
    ) -> Result<&Documents, Failure> {
        if exchange.ticket.is_some() {
            return Err(Failure::new(403, "ticket_mismatch"));
        }
        if key.kind != Kind::Secret {
            return Err(Failure::new(403, "forbidden"));
        }
        self.documents.as_ref().ok_or(Failure::new(409, "storage_unavailable"))
    }

    /// The pages of a PDF this server rendered, counted by a worker, so this process never parses
    /// the PDF.
    pub(super) async fn pages_of(&self, key: &Key, pdf: &Bytes) -> Result<i32, Failure> {
        let payload = Payload {
            body: pdf.clone(),
            images: Default::default(),
            format: Format::PageCount,
            certify: false,
            engine: None,
            spool: None,
            strip_storage: false,
        };
        let tenant = crate::pool::Tenant::new(&key.id, self.running_share());
        let (count, _) = self
            .pool
            .submit_served(
                pressjet_engine::Operation::Generate,
                &key.cache_scope,
                None,
                tenant,
                payload,
                (),
            )
            .await?;

        <[u8; 4]>::try_from(count.as_ref())
            .ok()
            .and_then(|count| i32::try_from(u32::from_le_bytes(count)).ok())
            .ok_or(Failure::new(500, "internal_error"))
    }

    /// Keeps a rendered PDF as a document of the key's project. Its pages are counted by a
    /// worker, so this process never parses the PDF.
    pub(super) async fn store_render(
        &self,
        documents: &Documents,
        key: &Key,
        pdf: Bytes,
        storage: Storage,
        idempotency: Option<&Idempotency>,
    ) -> Result<Saved, Failure> {
        let pages = self.pages_of(key, &pdf).await?;

        documents.save(&key.id, &pdf, pages, storage, idempotency, self.config.timeout).await
    }

    pub(super) async fn documents_response(
        &self,
        request: Request,
        exchange: &mut Exchange,
    ) -> Result<Response, Failure> {
        let target = endpoint(request.uri().path()).ok_or(Failure::new(404, "not_found"))?;
        let key = self.authenticate(request.headers(), exchange).await?;
        if key.kind != Kind::Secret {
            return Err(Failure::new(403, "forbidden"));
        }
        self.rate_limit(&key, exchange)?;
        let documents = self.documents.as_ref().ok_or(Failure::new(409, "storage_unavailable"))?;
        let method = request.method();

        match target {
            Endpoint::List => {
                exchange.allow = "GET";
                if method != Method::GET {
                    return Err(Failure::new(405, "method_not_allowed"));
                }
                let (after, limit) = list_query(request.uri().query())?;
                documents.list(&key.id, &after, limit).await
            }
            Endpoint::Document(id) => {
                exchange.allow = "GET, DELETE";
                match *method {
                    Method::GET => documents.get(&key.id, id).await,
                    Method::DELETE => documents.delete(&key.id, id).await,
                    _ => Err(Failure::new(405, "method_not_allowed")),
                }
            }
            Endpoint::Pdf(id) => {
                exchange.allow = "GET";
                if method != Method::GET {
                    return Err(Failure::new(405, "method_not_allowed"));
                }
                let stored = documents.key(&key.id, id).await?;
                // As for job PDFs: a store with direct links can send the client there.
                if documents.redirect {
                    let expires_in = Duration::from_secs(artifact::REDIRECT_SECONDS);
                    if let Some(location) = documents
                        .store
                        .download_url(&stored, expires_in)
                        .and_then(|url| HeaderValue::from_str(&url).ok())
                    {
                        return Ok(redirect(location));
                    }
                }
                // Held for its client like a rendered answer, until the client has taken it.
                let admission = Arc::new(self.admit(&key)?);
                let deadline = tokio::time::Instant::now() + self.config.timeout;
                let pdf = documents.pdf(&stored).await?;
                let body = self.admitted_answer(&key, admission, pdf, deadline).await?;
                let mut response = with_body(StatusCode::OK, "application/pdf", body);
                response.headers_mut().insert(
                    header::CONTENT_DISPOSITION,
                    HeaderValue::from_str(&format!("inline; filename=\"{id}.pdf\""))
                        .expect("an id is header text"),
                );
                Ok(response)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(body: &str) -> Result<(String, Option<Map<String, Value>>), Failure> {
        let mut bytes = Bytes::from(body.to_owned());
        let storage = take_storage(&mut bytes)?;
        Ok((String::from_utf8(bytes.to_vec()).unwrap(), storage.map(|storage| storage.metadata)))
    }

    #[test]
    fn a_body_without_store_is_left_byte_for_byte() {
        for body in [
            r#"{"version":1,"layout":{"text":"\"store\""}}"#,
            r#"{ "version" : 1 , "layout": 1.50 }"#,
            r#"[1, "store"]"#,
            "not json \"store\"",
        ] {
            assert_eq!(take(body).ok(), Some((body.to_owned(), None)), "{body}");
        }
    }

    #[test]
    fn store_and_metadata_are_taken_out_and_the_rest_kept_as_written() {
        let (body, metadata) = take(
            r#"{"version":1,"store":true,"layout":{"a": 1.50e0},"metadata":{"k":"v"},"x":[ 1 ]}"#,
        )
        .expect("accepted");
        assert_eq!(body, r#"{"version":1,"layout":{"a": 1.50e0},"x":[ 1 ]}"#);
        assert_eq!(metadata, Some(json!({"k": "v"}).as_object().unwrap().clone()));

        let (body, metadata) = take(r#"{"store":false,"version":1}"#).expect("accepted");
        assert_eq!((body.as_str(), metadata), (r#"{"version":1}"#, None));
        let (_, metadata) = take(r#"{"store":true}"#).expect("accepted");
        assert_eq!(metadata, Some(Map::new()));
    }

    #[test]
    fn metadata_is_bounded_and_refusals_name_the_rule_only() {
        let refused = |body: String| take(&body).expect_err("refused");
        let many: Map<String, Value> = (0..17).map(|i| (format!("k{i}"), json!("v"))).collect();
        let sixteen: Map<String, Value> = (0..16).map(|i| (format!("k{i}"), json!("v"))).collect();
        assert!(take(&json!({"store": true, "metadata": sixteen}).to_string()).is_ok());
        let longest = json!({"store": true, "metadata": {"é".repeat(64): "é".repeat(256)}});
        assert!(take(&longest.to_string()).is_ok(), "characters, not bytes");
        for body in [
            json!({"store": true, "metadata": many}),
            json!({"store": true, "metadata": {"secret-key": 1}}),
            json!({"store": true, "metadata": {"k": "x".repeat(257)}}),
            json!({"store": true, "metadata": {"k".repeat(65): "v"}}),
            json!({"store": true, "metadata": {"": "v"}}),
            json!({"store": true, "metadata": {"k": "a\u{0}b"}}),
            json!({"store": true, "metadata": {"k\u{0}": "v"}}),
            json!({"store": true, "metadata": null}),
            json!({"store": "yes"}),
            json!({"store": false, "metadata": {}}),
        ] {
            let failure = refused(body.to_string());
            assert_eq!((failure.status, failure.code), (400, "invalid_request"), "{body}");
            assert!(!failure.detail.unwrap().contains("secret-key"));
        }
        assert_eq!(refused(r#"{"store":true,"store":true}"#.into()).status, 400);
    }

    #[test]
    fn document_ids_are_128_random_bits_in_hexadecimal() {
        let id = new_id().expect("an id");
        assert!(valid_id(&id), "{id}");
        assert_ne!(id, new_id().expect("an id"));
        for id in [
            "doc_",
            "doc_0123",
            "DOC_00000000000000000000000000000000",
            "doc_0000000000000000000000000000000G",
            "doc_000000000000000000000000000000000",
        ] {
            assert!(!valid_id(id), "{id}");
        }
    }

    #[test]
    fn listing_takes_a_bounded_limit_and_a_document_cursor() {
        let after = format!("doc_{}", "a".repeat(32));
        assert_eq!(list_query(None).ok(), Some((String::new(), DEFAULT_LIMIT)));
        assert_eq!(
            list_query(Some(&format!("after={after}&limit=100"))).ok(),
            Some((after.clone(), 100))
        );
        for query in ["limit=0", "limit=101", "limit=", "after=doc_1", "limit=1&limit=2", "page=2"]
        {
            assert!(list_query(Some(query)).is_err(), "{query}");
        }
    }

    #[test]
    fn routes_take_only_document_ids() {
        let id = format!("doc_{}", "0".repeat(32));
        assert!(matches!(endpoint("/v1/documents"), Some(Endpoint::List)));
        assert!(matches!(endpoint(&format!("/v1/documents/{id}")), Some(Endpoint::Document(_))));
        assert!(matches!(endpoint(&format!("/v1/documents/{id}/pdf")), Some(Endpoint::Pdf(_))));
        for path in
            ["/v1/documents/", "/v1/documents/x", "/v1/documentsx", "/v1/documents/doc_1/pdf"]
        {
            assert!(endpoint(path).is_none(), "{path}");
        }
        assert!(matches("/v1/documents/x") && !matches("/v1/documentsx"));
    }
}
