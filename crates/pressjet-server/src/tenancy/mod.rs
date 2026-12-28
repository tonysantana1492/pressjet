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
/// Unknown secrets and missing templates remembered, in caches of their own so a flood of wrong
/// ones never displaces what valid requests use.
const MAXIMUM_UNKNOWN: usize = 1_024;
const MAXIMUM_MISSING_TEMPLATES: usize = 4_096;
/// Lookups of a key or template that missed the cache, at once; a miss beyond them waits briefly
/// and is then answered as busy, so wrong secrets cannot take every database connection.
const CONCURRENT_LOOKUPS: usize = 4;
const LOOKUP_WAIT: Duration = Duration::from_millis(250);
const POOL_SIZE: usize = 8;
const POOL_WAIT: Duration = Duration::from_secs(2);
const POOL_CREATE: Duration = Duration::from_secs(5);
const POOL_RECYCLE: Duration = Duration::from_secs(2);
const MAXIMUM_CACHED_TEMPLATES: usize = 10_000;
const MAXIMUM_CACHED_TEMPLATE_BYTES: usize = 64 * 1024 * 1024;
const FLUSH_INTERVAL: Duration = Duration::from_secs(1);
/// Days of usage the database keeps; older rows are removed.
pub const USAGE_RETENTION_DAYS: i32 = 400;
const PRUNE_EVERY_TICKS: u64 = 3600;

/// What a key of the database knows of its place: the organization whose plan limits it and the
/// request size that plan allows.
#[derive(Debug, PartialEq, Eq)]
pub struct Tenant {
    pub org: String,
    pub max_request_bytes: usize,
}

struct CachedKey {
    at: Instant,
    key: Arc<Key>,
}

/// A project's template and when it was read.
type CachedTemplate = (Instant, Arc<Entry>);

#[derive(Default)]
struct TemplateCache {
    entries: HashMap<(String, String), CachedTemplate>,
    /// Templates known to be missing, and when that was learned.
    missing: HashMap<(String, String), Instant>,
    bytes: usize,
}

impl TemplateCache {
    fn remove(&mut self, name: &(String, String)) {
        if let Some((_, old)) = self.entries.remove(name) {
            self.bytes = self.bytes.saturating_sub(old.size());
        }
    }

    /// Makes room for one more entry of `size` bytes by dropping what is stale, then the oldest.
    fn make_room(&mut self, size: usize) {
        if self.entries.len() < MAXIMUM_CACHED_TEMPLATES
            && self.bytes + size <= MAXIMUM_CACHED_TEMPLATE_BYTES
        {
            return;
        }

        let stale: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, (at, _))| at.elapsed() >= CACHE_TTL)
            .map(|(name, _)| name.clone())
            .collect();

        for name in stale {
            self.remove(&name);
        }

        while !self.entries.is_empty()
            && (self.entries.len() >= MAXIMUM_CACHED_TEMPLATES
                || self.bytes + size > MAXIMUM_CACHED_TEMPLATE_BYTES)
        {
            let Some(oldest) =
                self.entries.iter().min_by_key(|(_, (at, _))| *at).map(|(name, _)| name.clone())
            else {
                break;
            };

            self.remove(&oldest);
        }
    }
}

/// Adds `name` to a map of timestamps holding at most `maximum` of them, dropping the stale and
/// then the oldest to make room.
fn remember<K: std::hash::Hash + Eq + Clone>(
    map: &mut HashMap<K, Instant>,
    maximum: usize,
    name: K,
    ttl: Duration,
) {
    if map.len() >= maximum && !map.contains_key(&name) {
        map.retain(|_, at| at.elapsed() < ttl);

        while map.len() >= maximum {
            let Some(oldest) = map.iter().min_by_key(|(_, at)| **at).map(|(name, _)| name.clone())
            else {
                break;
            };

            map.remove(&oldest);
        }
    }

    map.insert(name, Instant::now());
}

/// The lookup of one digest in flight; later ones wait for it and then find its answer cached.
struct Flight<'a> {
    flights: &'a Mutex<HashMap<Digest32, Arc<tokio::sync::Mutex<()>>>>,
    digest: Digest32,
    gate: Arc<tokio::sync::Mutex<()>>,
}

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        let mut flights = self.flights.lock().expect("key flights");

        // The map and this guard hold it; any other holder is waiting its turn.
        if Arc::strong_count(&self.gate) <= 2 {
            flights.remove(&self.digest);
        }
    }
}

pub struct Tenancy {
    pub(crate) database: Database,
    keys: Mutex<HashMap<Digest32, CachedKey>>,
    /// Secrets known to match no key, and when that was learned.
    unknown: Mutex<HashMap<Digest32, Instant>>,
    flights: Mutex<HashMap<Digest32, Arc<tokio::sync::Mutex<()>>>>,
    lookups: tokio::sync::Semaphore,
    /// Keys read from the database, for the tests that count them.
    #[cfg(test)]
    loads: std::sync::atomic::AtomicU64,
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
        let tenancy = Self::connect(dsn).await?;
        tokio::spawn(write_usage(Arc::downgrade(&tenancy)));
        Ok(tenancy)
    }

    /// Initialize the database and caches before scheduling periodic work.
    async fn connect(dsn: &str) -> std::io::Result<Arc<Tenancy>> {
        let config = database_config(dsn).map_err(std::io::Error::other)?;
        let database = Database::builder(Manager::new(config, NoTls))
            .max_size(POOL_SIZE)
            .runtime(Runtime::Tokio1)
            .wait_timeout(Some(POOL_WAIT))
            .create_timeout(Some(POOL_CREATE))
            .recycle_timeout(Some(POOL_RECYCLE))
            .build()
            .map_err(std::io::Error::other)?;

        Self::migrate(&database).await?;

        Ok(Arc::new(Tenancy {
            database,
            keys: Mutex::default(),
            unknown: Mutex::default(),
            flights: Mutex::default(),
            lookups: tokio::sync::Semaphore::new(CONCURRENT_LOOKUPS),
            #[cfg(test)]
            loads: std::sync::atomic::AtomicU64::new(0),
            templates: Mutex::default(),
            ledger: Ledger::default(),
            gate: tokio::sync::Mutex::new(()),
        }))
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
        self.unknown.lock().expect("unknown cache").clear();
        let mut templates = self.templates.lock().expect("template cache");

        templates.entries.clear();
        templates.missing.clear();
        templates.bytes = 0;
    }

    /// The key cached for this digest, and whether the digest is cached as unknown.
    fn cached(&self, digest: &Digest32) -> Option<Option<Arc<Key>>> {
        if let Some(cached) = self.keys.lock().expect("key cache").get(digest)
            && cached.at.elapsed() < CACHE_TTL
        {
            return Some(Some(cached.key.clone()));
        }

        match self.unknown.lock().expect("unknown cache").get(digest) {
            Some(at) if at.elapsed() < UNKNOWN_TTL => Some(None),
            _ => None,
        }
    }

    /// Leave to run one lookup that missed the cache, within the limit on them.
    async fn lookup_permit(&self) -> Result<tokio::sync::SemaphorePermit<'_>, Failure> {
        match tokio::time::timeout(LOOKUP_WAIT, self.lookups.acquire()).await {
            Ok(Ok(permit)) => Ok(permit),
            _ => Err(Failure::new(503, "server_busy")),
        }
    }

    /// The key whose secret has this digest, if it exists and is not revoked.
    ///
    /// A miss asks the database once however many requests present the digest, and at most a few
    /// misses ask at a time; the rest are answered as busy rather than queueing for a connection.
    pub async fn key(&self, digest: &Digest32) -> Result<Option<Arc<Key>>, Failure> {
        if let Some(known) = self.cached(digest) {
            return Ok(known);
        }

        let gate = self.flights.lock().expect("key flights").entry(*digest).or_default().clone();
        let flight = Flight { flights: &self.flights, digest: *digest, gate };
        let _turn = flight.gate.lock().await;

        // Whoever held the turn before has asked already.
        if let Some(known) = self.cached(digest) {
            return Ok(known);
        }

        let permit = self.lookup_permit().await?;
        let key = self.load_key(digest).await?;

        drop(permit);

        match &key {
            Some(key) => {
                let mut keys = self.keys.lock().expect("key cache");

                if keys.len() >= MAXIMUM_CACHED_KEYS {
                    keys.retain(|_, cached| cached.at.elapsed() < CACHE_TTL);
                }
                if keys.len() < MAXIMUM_CACHED_KEYS {
                    keys.insert(*digest, CachedKey { at: Instant::now(), key: key.clone() });
                }
            }
            None => remember(
                &mut self.unknown.lock().expect("unknown cache"),
                MAXIMUM_UNKNOWN,
                *digest,
                UNKNOWN_TTL,
            ),
        }

        Ok(key)
    }

    async fn load_key(&self, digest: &Digest32) -> Result<Option<Arc<Key>>, Failure> {
        #[cfg(test)]
        self.loads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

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
        let mut operations = match row.get::<_, Option<Vec<String>>>("operations") {
            None => default_operations(kind),
            Some(names) => names.iter().filter_map(|name| operation_from_name(name)).collect(),
        };

        // The admin API refuses these for a publishable key; a row written by other means does
        // not get them either.
        if kind == Kind::Publishable {
            operations.retain(|operation| {
                !matches!(
                    operation,
                    Operation::Sign | Operation::Signing | Operation::TemplateRender
                )
            });
        }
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
        // No stored template has an id of another shape, so none is asked for.
        if !crate::template_registry::valid_id(id) {
            return Ok(None);
        }

        let name = (project.to_owned(), id.to_owned());

        {
            let cache = self.templates.lock().expect("template cache");

            if let Some((at, entry)) = cache.entries.get(&name)
                && at.elapsed() < CACHE_TTL
            {
                return Ok(Some(entry.clone()));
            }
            if cache.missing.get(&name).is_some_and(|at| at.elapsed() < CACHE_TTL) {
                return Ok(None);
            }
        }

        let permit = self.lookup_permit().await?;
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
        drop(permit);

        // Revisions are checked before they are stored; one that no longer compiles (the engine
        // moved on) answers as a missing template, not as a server error.
        let entry = row
            .and_then(|row| Entry::from_bytes(row.get::<_, String>("source").into_bytes()).ok())
            .map(Arc::new);
        let mut cache = self.templates.lock().expect("template cache");

        match &entry {
            Some(entry) => {
                cache.remove(&name);
                cache.missing.remove(&name);
                cache.make_room(entry.size());
                cache.bytes += entry.size();
                cache.entries.insert(name, (Instant::now(), entry.clone()));
            }
            None => {
                cache.remove(&name);
                remember(&mut cache.missing, MAXIMUM_MISSING_TEMPLATES, name, CACHE_TTL);
            }
        }

        Ok(entry)
    }

    /// The ids of an organization's projects, and `project` whatever the database says (a
    /// project is known to exist by the key that names it).
    pub async fn projects_with(&self, org: &str, project: &str) -> Result<Vec<String>, Failure> {
        let client = self.database.get().await.map_err(unavailable)?;
        let rows = client
            .query("SELECT id FROM pressjet_projects WHERE org = $1", &[&org])
            .await
            .map_err(unavailable)?;

        let mut projects: Vec<String> = rows.iter().map(|row| row.get(0)).collect();

        if !projects.iter().any(|known| known == project) {
            projects.push(project.to_owned());
        }

        Ok(projects)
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

    /// Refuses a request that cannot fit `records` operations in the month's quota, counting
    /// the work the organization has queued and not finished (`outstanding`), which will count
    /// when it succeeds.
    pub fn check_room(&self, key: &Key, records: u64, outstanding: u64) -> Result<(), Failure> {
        let Some(tenant) = &key.tenant else { return Ok(()) };

        self.ledger
            .has_room(&tenant.org, quota::today(), records.saturating_add(outstanding))
            .map_err(refused)
    }

    /// Counts a job that succeeded, for the project that queued it.
    pub fn record_job(&self, project: &str, operation: Operation, pages: u64, bytes: u64) {
        self.ledger.commit(project, None, None, operation_name(operation), pages, bytes);
    }

    /// Removes usage older than [`USAGE_RETENTION_DAYS`]; returns the rows removed.
    pub async fn prune_usage(&self) -> Result<u64, String> {
        let client = self.database.get().await.map_err(|error| error.to_string())?;

        client
            .execute(
                "DELETE FROM pressjet_usage
                 WHERE day < (now() AT TIME ZONE 'UTC')::date - $1::int",
                &[&USAGE_RETENTION_DAYS],
            )
            .await
            .map_err(|error| error.to_string())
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
    /// Counts the operation as succeeded, with the pages and bytes of its answer. The pages may
    /// be added afterwards with [`Counted::pages`], so counting the operation never waits for
    /// them.
    pub fn commit(mut self, operation: Operation, pages: u64, bytes: u64) -> Counted {
        self.open = false;
        self.tenancy.ledger.commit(
            &self.project,
            Some(&self.org),
            Some(self.month),
            operation_name(operation),
            pages,
            bytes,
        );

        Counted {
            tenancy: self.tenancy.clone(),
            project: std::mem::take(&mut self.project),
            operation: operation_name(operation),
        }
    }
}

/// An operation already counted, which can still take its pages.
pub struct Counted {
    tenancy: Arc<Tenancy>,
    project: String,
    operation: &'static str,
}

impl Counted {
    pub fn pages(self, pages: u64) {
        self.tenancy.ledger.add_pages(&self.project, self.operation, pages);
    }
}

impl Drop for Quota {
    fn drop(&mut self) {
        if self.open {
            self.tenancy.ledger.release(&self.org, self.month);
        }
    }
}

/// Writes the counted usage every second until the tenancy is gone, and removes usage older than
/// [`USAGE_RETENTION_DAYS`] once an hour.
async fn write_usage(tenancy: Weak<Tenancy>) {
    let mut ticks = tokio::time::interval(FLUSH_INTERVAL);
    let mut count = 0_u64;

    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        ticks.tick().await;

        let Some(tenancy) = tenancy.upgrade() else { return };

        if let Err(error) = tenancy.flush().await {
            eprintln!("PressJet tenancy database: usage not written yet ({error})");
        }
        if count.is_multiple_of(PRUNE_EVERY_TICKS)
            && let Err(error) = tenancy.prune_usage().await
        {
            eprintln!("PressJet tenancy database: old usage not removed ({error})");
        }

        count += 1;
    }
}

#[cfg(test)]
mod tests;
