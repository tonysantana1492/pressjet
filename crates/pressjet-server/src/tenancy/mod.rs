//! Multi-tenant operation on PostgreSQL (`PRESSJET_AUTH=postgres`): organizations own projects,
//! projects own API keys and stored templates, and a plan limits each organization.
//!
//! A project is the unit of isolation. A request authenticated by a key of project A is filed
//! under project A everywhere (jobs, batches, documents, usage) and sees only A's templates;
//! nothing in a request names another project.
//!
//! Keys are stored as the SHA-256 of the secret and cached in memory for five seconds, so a key
//! revoked through the admin API stops working on every replica within five seconds, and at once
//! on the replica that handled the revocation. Usage is counted in memory and written in batches
//! every second; see [`quota`].

pub mod admin;
pub mod quota;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use deadpool_postgres::{Manager, Pool as Database, Runtime};
use pressjet_engine::Operation;
use subtle::ConstantTimeEq;
use tokio_postgres::NoTls;

use crate::keys::{
    Digest32, Key, Kind, RateLimit, default_operations, operation_from_name, operation_name,
};
use crate::pool::Failure;
use crate::template_registry::Entry;
use quota::{Ledger, Refusal};

/// How long a key, and a project's template, is trusted before the database is asked again.
pub const CACHE_TTL: Duration = Duration::from_secs(5);
/// How long an unknown secret is remembered as unknown, so a new key works at once while a flood
/// of wrong ones does not become a flood of queries.
const UNKNOWN_TTL: Duration = Duration::from_secs(1);
const MAXIMUM_CACHED_KEYS: usize = 50_000;
const MAXIMUM_CACHED_TEMPLATES: usize = 10_000;
const MAXIMUM_CACHED_TEMPLATE_BYTES: usize = 64 * 1024 * 1024;
const FLUSH_INTERVAL: Duration = Duration::from_secs(1);

/// What a key of the database knows of its place: the organization whose plan limits it and the
/// request size that plan allows.
#[derive(Debug, PartialEq, Eq)]
pub struct Tenant {
    pub org: String,
    pub max_request_bytes: usize,
}

struct CachedKey {
    at: Instant,
    key: Option<Arc<Key>>,
}

/// A project's template, or its absence, and when it was read.
type CachedTemplate = (Instant, Option<Arc<Entry>>);

#[derive(Default)]
struct TemplateCache {
    entries: HashMap<(String, String), CachedTemplate>,
    bytes: usize,
}

pub struct Tenancy {
    pub(crate) database: Database,
    keys: Mutex<HashMap<Digest32, CachedKey>>,
    templates: Mutex<TemplateCache>,
    ledger: Ledger,
    /// Held while usage is written, so two writes never overlap.
    gate: tokio::sync::Mutex<()>,
}

pub(crate) fn unavailable(error: impl std::fmt::Display) -> Failure {
    eprintln!("PressJet tenancy database: {error}");
    Failure::new(503, "server_busy")
}

/// The connection settings of a tenancy database URL: PostgreSQL over a Unix socket or loopback,
/// as the jobs database.
pub fn database_config(dsn: &str) -> Result<tokio_postgres::Config, String> {
    let mut config: tokio_postgres::Config = dsn
        .parse()
        .map_err(|_| "PRESSJET_TENANCY_DATABASE_URL is not a PostgreSQL connection string")?;

    if config.get_hosts().is_empty()
        || config.get_hosts().iter().any(|host| match host {
            tokio_postgres::config::Host::Tcp(host) => {
                !matches!(host.as_str(), "127.0.0.1" | "::1")
            }
            tokio_postgres::config::Host::Unix(_) => false,
        })
        || config.get_hostaddrs().iter().any(|address| !address.is_loopback())
    {
        return Err("PRESSJET_TENANCY_DATABASE_URL must use PostgreSQL over a Unix socket or \
                    loopback"
            .into());
    }

    config.connect_timeout(Duration::from_secs(5));

    Ok(config)
}

impl Tenancy {
    /// Connects, creates or completes the schema (once at a time across replicas) and starts the
    /// task that writes usage.
    pub async fn open(dsn: &str) -> std::io::Result<Arc<Tenancy>> {
        let config = database_config(dsn).map_err(std::io::Error::other)?;
        let database = Database::builder(Manager::new(config, NoTls))
            .max_size(8)
            .runtime(Runtime::Tokio1)
            .build()
            .map_err(std::io::Error::other)?;

        Self::migrate(&database).await?;

        let tenancy = Arc::new(Tenancy {
            database,
            keys: Mutex::default(),
            templates: Mutex::default(),
            ledger: Ledger::default(),
            gate: tokio::sync::Mutex::new(()),
        });

        tokio::spawn(write_usage(Arc::downgrade(&tenancy)));

        Ok(tenancy)
    }

    pub(crate) async fn migrate(database: &Database) -> std::io::Result<()> {
        let mut client = database.get().await.map_err(std::io::Error::other)?;
        let tx = client.transaction().await.map_err(std::io::Error::other)?;

        tx.query_one("SELECT pg_advisory_xact_lock(7531858892743146003)", &[])
            .await
            .map_err(std::io::Error::other)?;
        tx.batch_execute(include_str!("schema.sql")).await.map_err(std::io::Error::other)?;
        tx.commit().await.map_err(std::io::Error::other)
    }

    /// Forgets every cached key and template, so the next request asks the database. Used after
    /// an admin change, which then shows at once on this replica.
    pub(crate) fn forget(&self) {
        self.keys.lock().expect("key cache").clear();
        let mut templates = self.templates.lock().expect("template cache");

        templates.entries.clear();
        templates.bytes = 0;
    }

    /// The key whose secret has this digest, if it exists and is not revoked.
    pub async fn key(&self, digest: &Digest32) -> Result<Option<Arc<Key>>, Failure> {
        if let Some(cached) = self.keys.lock().expect("key cache").get(digest) {
            let ttl = if cached.key.is_some() { CACHE_TTL } else { UNKNOWN_TTL };

            if cached.at.elapsed() < ttl {
                return Ok(cached.key.clone());
            }
        }

        let key = self.load_key(digest).await?;
        let mut keys = self.keys.lock().expect("key cache");

        if keys.len() >= MAXIMUM_CACHED_KEYS {
            keys.retain(|_, cached| cached.at.elapsed() < CACHE_TTL);
        }
        if keys.len() < MAXIMUM_CACHED_KEYS {
            keys.insert(*digest, CachedKey { at: Instant::now(), key: key.clone() });
        }

        Ok(key)
    }

    async fn load_key(&self, digest: &Digest32) -> Result<Option<Arc<Key>>, Failure> {
        let today = quota::today();
        let client = self.database.get().await.map_err(unavailable)?;
        let row = client
            .query_opt(
                "SELECT k.id, k.hash, k.project, k.kind, k.operations, k.allowed_origins,
                        k.rate_per_minute, p.org, pl.monthly_operations, pl.max_request_bytes,
                        (SELECT COALESCE(SUM(u.operations), 0)::bigint FROM pressjet_usage u
                          JOIN pressjet_projects q ON q.id = u.project
                          WHERE q.org = p.org AND u.day >= $2::text::date) AS used
                 FROM pressjet_api_keys k
                 JOIN pressjet_projects p ON p.id = k.project
                 JOIN pressjet_orgs o ON o.id = p.org
                 JOIN pressjet_plans pl ON pl.id = o.plan
                 WHERE k.hash = $1 AND k.revoked_at IS NULL",
                &[&digest.as_slice(), &quota::show(quota::first_of_month(today))],
            )
            .await
            .map_err(unavailable)?;
        drop(client);

        let Some(row) = row else { return Ok(None) };
        let stored: Vec<u8> = row.get("hash");

        // The lookup was by digest; the comparison does not depend on how much of it matches.
        if !bool::from(stored.as_slice().ct_eq(digest.as_slice())) {
            return Ok(None);
        }

        let kind = match row.get::<_, &str>("kind") {
            "publishable" => Kind::Publishable,
            _ => Kind::Secret,
        };
        let operations = match row.get::<_, Option<Vec<String>>>("operations") {
            None => default_operations(kind),
            Some(names) => names.iter().filter_map(|name| operation_from_name(name)).collect(),
        };
        let rate_limit = row.get::<_, Option<i32>>("rate_per_minute").map(|per_minute| {
            let per_minute = per_minute.max(1) as u32;

            RateLimit { per_minute, burst: per_minute.div_ceil(6) }
        });
        let org: String = row.get("org");
        let project: String = row.get("project");
        let limit =
            row.get::<_, Option<i64>>("monthly_operations").map(|limit| limit.max(0) as u64);
        let used = row.get::<_, i64>("used").max(0) as u64;

        self.ledger.load(&org, &project, limit, quota::month_of(today), used);

        Ok(Some(Arc::new(Key {
            cache_scope: *digest,
            id: project,
            kind,
            operations,
            allowed_origins: row.get("allowed_origins"),
            rate_limit,
            maximum_concurrent: None,
            sign_verification_codes: kind == Kind::Secret,
            rate_scope: Some(row.get("id")),
            tenant: Some(Arc::new(Tenant {
                org,
                max_request_bytes: row.get::<_, i32>("max_request_bytes").max(1) as usize,
            })),
        })))
    }

    /// The active revision of a project's template, if it has one.
    pub async fn template(&self, project: &str, id: &str) -> Result<Option<Arc<Entry>>, Failure> {
        let name = (project.to_owned(), id.to_owned());

        if let Some((at, entry)) = self.templates.lock().expect("template cache").entries.get(&name)
            && at.elapsed() < CACHE_TTL
        {
            return Ok(entry.clone());
        }

        let client = self.database.get().await.map_err(unavailable)?;
        let row = client
            .query_opt(
                "SELECT source FROM pressjet_templates
                 WHERE project = $1 AND id = $2 AND active",
                &[&project, &id],
            )
            .await
            .map_err(unavailable)?;
        drop(client);

        let entry = match row {
            None => None,
            Some(row) => {
                let source: String = row.get("source");

                // Revisions are checked before they are stored; one that no longer compiles
                // (the engine moved on) answers as a missing template, not as a server error.
                Entry::from_bytes(source.into_bytes()).ok().map(Arc::new)
            }
        };
        let mut cache = self.templates.lock().expect("template cache");
        let size = entry.as_ref().map_or(0, |entry| entry.size());

        if cache.entries.len() >= MAXIMUM_CACHED_TEMPLATES
            || cache.bytes + size > MAXIMUM_CACHED_TEMPLATE_BYTES
        {
            cache.entries.clear();
            cache.bytes = 0;
        }

        let replaced = cache.entries.insert(name, (Instant::now(), entry.clone()));

        cache.bytes += size;
        cache.bytes = cache
            .bytes
            .saturating_sub(replaced.and_then(|(_, old)| old).map_or(0, |old| old.size()));

        Ok(entry)
    }

    /// Takes one operation of the month for a request about to render; the returned guard counts
    /// it when [`Quota::commit`] is called and gives it back when dropped. `None` for a key that
    /// has no organization.
    pub fn reserve(self: &Arc<Self>, key: &Key) -> Result<Option<Quota>, Failure> {
        let Some(tenant) = &key.tenant else { return Ok(None) };
        let today = quota::today();

        self.ledger.reserve(&tenant.org, today).map_err(refused)?;

        Ok(Some(Quota {
            tenancy: self.clone(),
            org: tenant.org.clone(),
            project: key.id.clone(),
            month: quota::month_of(today),
            open: true,
        }))
    }

    /// Refuses a request that cannot fit `records` operations in the month's quota.
    pub fn check_room(&self, key: &Key, records: u64) -> Result<(), Failure> {
        let Some(tenant) = &key.tenant else { return Ok(()) };

        self.ledger.has_room(&tenant.org, quota::today(), records).map_err(refused)
    }

    /// Counts a job that succeeded, for the project that queued it.
    pub fn record_job(&self, project: &str, operation: Operation, pages: u64, bytes: u64) {
        self.ledger.commit(project, None, None, operation_name(operation), pages, bytes);
    }

    /// Writes the usage counted so far; the next call retries what a failed one left.
    pub async fn flush(&self) -> Result<(), String> {
        let _writing = self.gate.lock().await;
        let batch = self.ledger.snapshot();

        if batch.is_empty() {
            return Ok(());
        }

        // One row per project, day and operation, whatever was counted in between.
        let mut projects = Vec::with_capacity(batch.len());
        let mut days = Vec::with_capacity(batch.len());
        let mut names = Vec::with_capacity(batch.len());
        let (mut operations, mut pages, mut bytes) = (Vec::new(), Vec::new(), Vec::new());

        for (slot, counts) in &batch {
            projects.push(slot.project.as_str());
            days.push(quota::show(slot.day));
            names.push(slot.operation);
            operations.push(counts.operations as i64);
            pages.push(counts.pages as i64);
            bytes.push(counts.bytes as i64);
        }

        let client = self.database.get().await.map_err(|error| error.to_string())?;

        client
            .execute(
                "INSERT INTO pressjet_usage (project, day, operation, operations, pages, bytes)
                 SELECT project, day::date, operation, operations, pages, bytes
                 FROM unnest($1::text[], $2::text[], $3::text[], $4::bigint[], $5::bigint[],
                             $6::bigint[]) AS t(project, day, operation, operations, pages, bytes)
                 ON CONFLICT (project, day, operation) DO UPDATE SET
                     operations = pressjet_usage.operations + EXCLUDED.operations,
                     pages = pressjet_usage.pages + EXCLUDED.pages,
                     bytes = pressjet_usage.bytes + EXCLUDED.bytes",
                &[&projects, &days, &names, &operations, &pages, &bytes],
            )
            .await
            .map_err(|error| error.to_string())?;
        self.ledger.written(&batch);

        Ok(())
    }
}

fn refused(refusal: Refusal) -> Failure {
    Failure { quota: Some(Arc::new(refusal)), ..Failure::new(429, "quota_exceeded") }
}

/// One operation of the month, reserved before a render. Dropped without [`Quota::commit`], it is
/// given back, so a render that fails is not counted.
pub struct Quota {
    tenancy: Arc<Tenancy>,
    org: String,
    project: String,
    month: u32,
    open: bool,
}

impl Quota {
    /// Counts the operation as succeeded, with the pages and bytes of its answer.
    pub fn commit(mut self, operation: Operation, pages: u64, bytes: u64) {
        self.open = false;
        self.tenancy.ledger.commit(
            &self.project,
            Some(&self.org),
            Some(self.month),
            operation_name(operation),
            pages,
            bytes,
        );
    }
}

impl Drop for Quota {
    fn drop(&mut self) {
        if self.open {
            self.tenancy.ledger.release(&self.org, self.month);
        }
    }
}

/// Writes the counted usage every second until the tenancy is gone.
async fn write_usage(tenancy: Weak<Tenancy>) {
    let mut ticks = tokio::time::interval(FLUSH_INTERVAL);

    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        ticks.tick().await;

        let Some(tenancy) = tenancy.upgrade() else { return };

        if let Err(error) = tenancy.flush().await {
            eprintln!("PressJet tenancy database: usage not written yet ({error})");
        }
    }
}

#[cfg(test)]
mod tests;
