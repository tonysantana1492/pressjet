//! The first-party signing pilot. Authenticated senders and invitees use distinct routes.

mod billing;
mod certificate_providers;
mod database;
mod email_access;
mod http;
mod invoicing;
mod mail;
mod oidc;
mod otp;
mod plans;
mod webhooks;

use std::collections::{HashMap, HashSet};
use std::env;
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::ConnectInfo;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use deadpool_postgres::{Manager, Pool as Database, Runtime};
use hmac::{Hmac, KeyInit, Mac};
use pressjet_engine::Operation;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio_postgres::NoTls;
use url::{Host, Url};

use crate::config::{self, Authentication, Config};
use crate::keys::{KeyRing, RateLimit};
use crate::limiter::Limiter;
use crate::pool::{Format, Payload, Pool};
use crate::template_registry::{self, Registry};

/// How long a request may wait for a free database connection.
const DATABASE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    project: String,
    templates: Vec<String>,
    #[serde(default, rename = "signerUi", deserialize_with = "read_signer_ui")]
    signer_ui: Option<SignerUi>,
    organization: Option<String>,
    #[serde(default, rename = "embedOrigins")]
    embed_origins: Vec<String>,
    #[serde(default, rename = "organizationAdmin")]
    organization_admin: bool,
    #[serde(default, rename = "teamAdmin")]
    team_admin: bool,
    #[serde(rename = "stripeCustomerId")]
    stripe_customer_id: Option<String>,
}

impl Project {
    fn registered(project: String) -> Self {
        Self {
            project,
            templates: Vec::new(),
            signer_ui: None,
            organization: None,
            embed_origins: Vec::new(),
            organization_admin: false,
            team_admin: false,
            stripe_customer_id: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct SignerUi {
    url: Url,
    origin: String,
}

fn read_signer_ui<'de, D>(deserializer: D) -> Result<Option<SignerUi>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let Some(value) = Option::<String>::deserialize(deserializer)? else { return Ok(None) };
    let error = || {
        serde::de::Error::custom(
            "signerUi must be a URL with HTTPS or loopback HTTP, without credentials, query or fragment",
        )
    };
    let url = Url::parse(&value).map_err(|_| error())?;
    let host = url.host().ok_or_else(error)?;
    let loopback = match host {
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
        Host::Domain(name) => name == "localhost",
    };
    if !(url.scheme() == "https" || (url.scheme() == "http" && loopback))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err(error());
    }
    let origin = url.origin().ascii_serialization();
    Ok(Some(SignerUi { url, origin }))
}

struct App {
    db: Database,
    keys: KeyRing,
    projects: HashMap<String, Project>,
    audit_readers: HashMap<String, String>,
    signer_origins: HashSet<String>,
    panel_origin: String,
    allow_panel_preview: bool,
    templates: Registry,
    renderer: Pool,
    link_secret: Vec<u8>,
    body_timeout: std::time::Duration,
    trusted_proxy: Option<TrustedProxy>,
    mail_mode: mail::Mode,
    email_access: email_access::Mode,
    /// Requests per client address, and per credential, that may reach the database.
    request_limit: RateLimit,
    limiter: Limiter,
    billing: billing::Billing,
    certificate_providers: certificate_providers::Providers,
    eid_identity: Option<http::eid_identity::Config>,
    hosted_signature: Option<http::hosted_signature::Config>,
    personal_archive_level: pressjet_pades::Level,
    invoicing: invoicing::UsageBilling,
    plans: plans::Plans,
    oidc: oidc::Providers,
}

fn cloud_signature_level(
    name: &str,
    services: &crate::config::SignatureServices,
) -> Result<pressjet_pades::Level, String> {
    use pressjet_pades::Level;
    let level = match optional(name)? {
        Some(value) => Level::parse(&value)
            .ok_or_else(|| format!("Invalid {name} (expected B-B, B-T, B-LT or B-LTA)"))?,
        None => Level::BB,
    };
    if level > Level::BB
        && !services
            .timestamp_url
            .as_deref()
            .is_some_and(|url| crate::webhook_transport::target(url).is_some())
    {
        return Err(format!("{name} requires a secure PRESSJET_TSA_URL"));
    }
    if level >= Level::BLT
        && (services.trust_anchors.is_none()
            || services.revocation_hosts.as_ref().is_none_or(Vec::is_empty))
    {
        return Err(format!(
            "{name} requires PRESSJET_TRUST_ANCHORS and PRESSJET_REVOCATION_HOSTS"
        ));
    }
    Ok(level)
}

/// Header on which the reverse proxy proves it is the source of `X-Real-IP`.
const PROXY_SECRET_HEADER: &str = "x-pressjet-proxy-secret";

/// The reverse proxy whose forwarded client address is believed: the loopback address it connects
/// from, and the secret it adds to every request.
#[derive(Clone)]
struct TrustedProxy {
    ip: IpAddr,
    secret: Vec<u8>,
}

fn optional(name: &str) -> Result<Option<String>, String> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(format!("Invalid {name}")),
    }
}

/// Reads the proxy settings. A proxy address without a secret of at least
/// `MINIMUM_SECRET_LENGTH` visible ASCII characters is refused, and so is a secret without an
/// address.
fn trusted_proxy(ip: Option<&str>, secret: Option<&str>) -> Result<Option<TrustedProxy>, String> {
    let Some(ip) = ip else {
        return match secret {
            None => Ok(None),
            Some(_) => {
                Err("PRESSJET_SIGNING_PROXY_SECRET needs PRESSJET_SIGNING_TRUSTED_PROXY_IP".into())
            }
        };
    };
    let ip = ip
        .parse::<Ipv4Addr>()
        .ok()
        .filter(Ipv4Addr::is_loopback)
        .ok_or("PRESSJET_SIGNING_TRUSTED_PROXY_IP must be one loopback IPv4 address")?;
    let secret = secret
        .filter(|secret| {
            secret.len() >= config::MINIMUM_SECRET_LENGTH
                && secret.bytes().all(|byte| byte.is_ascii_graphic())
        })
        .ok_or_else(|| {
            format!(
                "PRESSJET_SIGNING_TRUSTED_PROXY_IP needs PRESSJET_SIGNING_PROXY_SECRET of at least \
                 {} visible ASCII characters",
                config::MINIMUM_SECRET_LENGTH
            )
        })?;

    Ok(Some(TrustedProxy { ip: IpAddr::V4(ip), secret: secret.as_bytes().to_vec() }))
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>()
}

fn new_id() -> Result<String, getrandom::Error> {
    let mut bytes = [0; 24];
    getrandom::fill(&mut bytes)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn invitation(secret: &[u8], id: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC accepts this key length");
    mac.update(b"pressjet-signing-invitation-v1\0");
    mac.update(id.as_bytes());
    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

fn assigned_invitation(secret: &[u8], id: &str, nonce: Option<&str>, version: i32) -> String {
    let raw = match nonce {
        Some(nonce) => invitation(secret, &format!("{id}:{nonce}")),
        None => invitation(secret, id),
    };
    // Older servers recognize 43-character links only, so a rolling deployment
    // cannot let those servers process an invitation with a policy they lack.
    match version {
        4 => format!("v4_{raw}"),
        3 => format!("v3_{raw}"),
        2 => format!("v2_{raw}"),
        _ => raw,
    }
}

/// Runs a signing job for `project`. With `verification_codes`, the verification codes its
/// documents carry are signed for the project's scope; otherwise they are left unsigned.
async fn worker_job(
    pool: &Pool,
    operation: Operation,
    project: &str,
    verification_codes: bool,
    body: Bytes,
) -> Result<Bytes, crate::pool::Failure> {
    let payload = Payload {
        body,
        images: Default::default(),
        format: Format::Json,
        certify: false,
        engine: None,
        spool: None,
        strip_storage: false,
    };
    let tenant = crate::pool::Tenant::counted(project);
    let scope = crate::keys::digest(project);
    let verification = verification_codes.then(|| crate::keys::verification_scope(&scope));

    pool.submit_served(operation, &scope, verification, tenant, payload, ())
        .await
        .map(|(bytes, _)| bytes)
}

fn unbundle(bytes: Bytes) -> Option<(Bytes, Bytes)> {
    let len = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let end = 4usize.checked_add(len)?;
    (end <= bytes.len()).then(|| (bytes.slice(4..end), bytes.slice(end..)))
}

fn required(name: &str) -> Result<String, String> {
    env::var(name).map_err(|_| format!("{name} must be set"))
}

fn load_keys(config: &Config) -> Result<KeyRing, String> {
    match &config.authentication {
        Authentication::Single { key, rate_limit } => Ok(KeyRing::single(key, *rate_limit)),
        Authentication::File(path) => KeyRing::read(path),
        Authentication::Disabled { .. } | Authentication::Tenancy { .. } => {
            Err("The signing pilot requires API keys from PRESSJET_API_KEY or a key file".into())
        }
    }
}

fn link_secret() -> Result<Vec<u8>, String> {
    URL_SAFE_NO_PAD
        .decode(required("PRESSJET_SIGNING_LINK_SECRET")?)
        .ok()
        .filter(|secret| secret.len() == 32)
        .ok_or_else(|| {
            "PRESSJET_SIGNING_LINK_SECRET must encode 32 random bytes as base64url".into()
        })
}

fn panel_origin(local_port: u16) -> Result<(String, bool), String> {
    let Ok(value) = env::var("PRESSJET_SIGNING_PANEL_ORIGIN") else {
        return Ok((format!("http://127.0.0.1:{local_port}"), true));
    };
    let invalid =
        || "PRESSJET_SIGNING_PANEL_ORIGIN must be an HTTPS or loopback HTTP origin".to_owned();
    let url = Url::parse(&value).map_err(|_| invalid())?;
    let origin = url.origin().ascii_serialization();
    if value.trim_end_matches('/') != origin
        || !(url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))))
        || url.port() == Some(0)
    {
        return Err(invalid());
    }
    Ok((origin, false))
}

pub fn command(mode: &str) -> Result<(), String> {
    let mut config = config::read_signing(mode == "serve", mode == "worker")?;
    let connections = config::integer("PRESSJET_SIGNING_DB_CONNECTIONS", 12, 4, 128)?;
    let threads = config::integer("PRESSJET_SIGNING_RUNTIME_THREADS", 2, 1, 32)?;
    let parallel =
        config::integer("PRESSJET_CLOUD_COMMAND_SLOTS", 1, 1, config.workers.min(connections / 2))?;
    let mut database: tokio_postgres::Config =
        required("PRESSJET_SIGNING_DATABASE_URL")?
            .parse()
            .map_err(|_| "Invalid PRESSJET_SIGNING_DATABASE_URL")?;
    if database.get_hosts().is_empty()
        || database.get_hosts().iter().any(|host| match host {
            tokio_postgres::config::Host::Tcp(host) => {
                !matches!(host.as_str(), "127.0.0.1" | "::1")
            }
            tokio_postgres::config::Host::Unix(_) => false,
        })
        || database.get_hostaddrs().iter().any(|address| !address.is_loopback())
    {
        return Err("The signing service requires PostgreSQL on loopback or a Unix socket".into());
    }
    database.connect_timeout(std::time::Duration::from_secs(5));
    let db = Database::builder(Manager::new(database, NoTls))
        .max_size(connections)
        // A request that cannot get a connection soon is answered 503 instead of queueing.
        .wait_timeout(Some(DATABASE_WAIT))
        .runtime(Runtime::Tokio1)
        .build()
        .map_err(|error| error.to_string())?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads)
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(async {
        database::initialize(&db).await.map_err(|error| error.to_string())?;
        if mode == "mail" {
            let mail = mail::Mail::from_environment(link_secret()?)?;
            tokio::select! {
                () = crate::stop_signal() => {}
                () = mail.run(&db) => {}
            }
            return Ok(());
        }
        if mode == "worker" {
            if config.signer.is_none() {
                return Err("The signing worker requires a PKCS#12 identity".into());
            }
            let seal_level = cloud_signature_level("PRESSJET_CLOUD_SEAL_LEVEL", &config.signatures)?;
            let personal_level = cloud_signature_level("PRESSJET_CLOUD_PERSONAL_ARCHIVE_LEVEL", &config.signatures)?;
            let signatures = config.signatures.clone();
            // Leave time to publish before the database lease expires.
            config.timeout = config.timeout.min(std::time::Duration::from_secs(60));
            config.cache_bytes = 0;
            let pool = Pool::new(Arc::new(config)).map_err(|error| error.to_string())?;
            pool.warm().await;
            tokio::select! {
                () = crate::stop_signal() => {}
                () = database::close_pending(&db, &pool, seal_level, personal_level, &signatures) => {}
                () = database::maintain_retention(&db) => {}
                () = database::publish_expirations(&db) => {}
            }
            pool.close();
            return Ok(());
        }

        let keys = load_keys(&config)?;
        let projects: HashMap<String, Project> =
            serde_json::from_str(&required("PRESSJET_SIGNING_PROJECTS")?)
                .map_err(|error| format!("Invalid PRESSJET_SIGNING_PROJECTS: {error}"))?;
        let audit_readers: HashMap<String, String> = optional("PRESSJET_CLOUD_AUDIT_READERS")?
            .map(|value| serde_json::from_str(&value))
            .transpose()
            .map_err(|error| format!("Invalid PRESSJET_CLOUD_AUDIT_READERS: {error}"))?
            .unwrap_or_default();
        if audit_readers.iter().any(|(key, project)| project.is_empty() || projects.contains_key(key)) {
            return Err("Audit reader keys must have a workspace and no signing project grant".into());
        }
        if projects.values().any(|project| {
            project.embed_origins.len() > 32
                || project.embed_origins.iter().any(|origin| http::embed::origin(origin).is_none())
        }) {
            return Err("embedOrigins must contain exact HTTPS or loopback HTTP origins".into());
        }
        let billing = billing::Billing::from_environment()?;
        let invoicing = invoicing::UsageBilling::read(billing.live, projects.values())?;
        let plans = plans::Plans::read(projects.values())?;
        billing::register_workspaces(&db, projects.values())
            .await
            .map_err(|error| error.to_string())?;
        let webhook_targets = webhooks::Targets::read().map_err(|error| error.to_string())?;
        webhook_targets
            .register(&db, projects.values())
            .await
            .map_err(|error| error.to_string())?;
        let mut by_project = HashMap::new();
        for grant in projects.values() {
            if let Some(previous) = by_project.insert(&grant.project, grant.signer_ui.as_ref())
                && previous != grant.signer_ui.as_ref()
            {
                return Err("All signing keys for a project must use the same signerUi".into());
            }
        }
        let signer_origins = projects
            .values()
            .filter_map(|grant| grant.signer_ui.as_ref().map(|ui| ui.origin.clone()))
            .collect();
        let templates = template_registry::load(Path::new(&required("PRESSJET_TEMPLATE_DIR")?))
            .map_err(|error| error.to_string())?;
        let link_secret = link_secret()?;
        let mail_mode = mail::Mode::read(mail::Mode::Off)?;
        let email_access = email_access::Mode::read(mail_mode)?;
        if mail_mode.smtp() {
            mail::smtp_origin()?;
            if projects
                .values()
                .filter_map(|grant| grant.signer_ui.as_ref())
                .any(|ui| ui.url.scheme() != "https")
            {
                return Err("Signing projects must use HTTPS signerUi in smtp mode".into());
            }
        }
        let trusted_proxy = trusted_proxy(
            optional("PRESSJET_SIGNING_TRUSTED_PROXY_IP")?.as_deref(),
            optional("PRESSJET_SIGNING_PROXY_SECRET")?.as_deref(),
        )?;
        let per_minute =
            config::integer("PRESSJET_SIGNING_RATE_LIMIT_PER_MINUTE", 600, 1, 1_000_000)?;
        let burst = config::integer(
            "PRESSJET_SIGNING_RATE_LIMIT_BURST",
            per_minute.div_ceil(6),
            1,
            1_000_000,
        )?;
        let request_limit = RateLimit { per_minute: per_minute as u32, burst: burst as u32 };
        let config = Arc::new(config);
        let renderer = Pool::new(config.clone()).map_err(|error| error.to_string())?;
        renderer.warm().await;
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))
            .await
            .map_err(|error| error.to_string())?;
        let bound = listener.local_addr().map_err(|error| error.to_string())?;
        let (panel_origin, allow_panel_preview) = panel_origin(bound.port())?;
        let oidc = oidc::read(&panel_origin, &keys, &projects)?;
        let certificate_providers = certificate_providers::read(&panel_origin)?;
        let eid_identity = http::eid_identity::Config::read(&panel_origin)?;
        let hosted_signature = http::hosted_signature::Config::read(&panel_origin)?;
        let personal_archive_level = cloud_signature_level("PRESSJET_CLOUD_PERSONAL_ARCHIVE_LEVEL", &config.signatures)?;
        if oidc::signup_providers(&oidc).any(|provider| provider.method.is_some())
            && !mail_mode.enabled()
        {
            return Err("Direct public signup requires signing email delivery".into());
        }
        if allow_panel_preview
            && (oidc::signup_providers(&oidc).next().is_some() || email_access.enabled())
        {
            return Err("Public Cloud registration requires PRESSJET_SIGNING_PANEL_ORIGIN".into());
        }
        let app = Arc::new(App {
            db,
            keys,
            projects,
            audit_readers,
            signer_origins,
            panel_origin,
            allow_panel_preview,
            templates,
            renderer: renderer.clone(),
            link_secret,
            body_timeout: config.body_timeout,
            trusted_proxy: trusted_proxy.clone(),
            mail_mode,
            email_access,
            request_limit,
            limiter: Limiter::default(),
            billing,
            certificate_providers,
            eid_identity,
            hosted_signature,
            personal_archive_level,
            invoicing,
            plans,
            oidc,
        });
        eprintln!("PressJet signing listening on {bound}");
        if trusted_proxy.is_none() {
            eprintln!(
                "pressjet: PRESSJET_SIGNING_TRUSTED_PROXY_IP and PRESSJET_SIGNING_PROXY_SECRET \
                 are not set, so requests through a reverse proxy share one rate-limit allowance \
                 and receipts record no signer address"
            );
        }
        crate::listener::warn_about_broad_proxy_ranges(&config.proxy_addresses);
        let limits = crate::listener::Limits {
            maximum_connections: config.maximum_connections,
            maximum_per_address: config.maximum_connections_per_address,
            // Proxies carry many clients' connections.
            exempt: config
                .proxy_addresses
                .iter()
                .copied()
                .chain(
                    trusted_proxy.as_ref().map(|proxy| crate::listener::Network::single(proxy.ip)),
                )
                .collect(),
            first_byte_timeout: config.first_byte_timeout,
            header_timeout: config.header_timeout,
            write_timeout: config.write_timeout,
            response_deadline: config.response_write,
            minimum_write_rate: config.minimum_write_rate,
            // This listener's cuts are not reported anywhere.
            cuts: Arc::default(),
        };
        let commands = tokio::spawn(http::cloud_commands::run(app.clone(), parallel));
        let webhooks = tokio::spawn(webhook_targets.run(app.db.clone()));
        let router = http::router(app);
        let result = crate::listener::serve(
            listener,
            |peer| router.clone().layer(axum::Extension(ConnectInfo(peer))),
            limits,
            crate::stop_signal(),
        )
        .await;
        commands.abort();
        webhooks.abort();
        result.map_err(|error| error.to_string())?;
        renderer.close();
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::SocketAddr;

    use pressjet_engine::envelope;

    use super::*;

    const TEST_SECRET: &str = "0123456789abcdef0123456789abcdef";

    /// The allowance the tests give each address and each credential.
    const LIMIT: RateLimit = RateLimit { per_minute: 60, burst: 3 };

    /// An allowance that earns nothing back while a test runs.
    const SLOW_LIMIT: RateLimit = RateLimit { per_minute: 1, burst: 3 };

    /// A signing service whose database is expected at `database_port` on loopback. On port 1
    /// nothing listens, so every request that gets past the limits fails at the database.
    fn app(trusted_proxy_ip: Option<IpAddr>, database_port: u16, limit: RateLimit) -> Arc<App> {
        let trusted_proxy =
            trusted_proxy_ip.map(|ip| TrustedProxy { ip, secret: TEST_SECRET.as_bytes().to_vec() });
        let config = Arc::new(config::read_signing(false, false).expect("a configuration"));
        let database: tokio_postgres::Config =
            format!("host=127.0.0.1 port={database_port} user=pressjet dbname=pressjet")
                .parse()
                .expect("a database");
        let db = Database::builder(Manager::new(database, NoTls))
            .max_size(2)
            .wait_timeout(Some(DATABASE_WAIT))
            .runtime(Runtime::Tokio1)
            .build()
            .expect("a pool");

        Arc::new(App {
            db,
            keys: KeyRing::single("0123456789abcdef0123456789abcdef", None),
            projects: HashMap::new(),
            audit_readers: HashMap::new(),
            signer_origins: HashSet::new(),
            panel_origin: "http://127.0.0.1".into(),
            allow_panel_preview: false,
            templates: Registry::new(),
            renderer: Pool::new(config.clone()).expect("a pool"),
            link_secret: vec![0; 32],
            body_timeout: std::time::Duration::from_secs(5),
            trusted_proxy,
            mail_mode: mail::Mode::Off,
            email_access: email_access::Mode::Off,
            request_limit: limit,
            limiter: Limiter::default(),
            billing: billing::Billing::default(),
            certificate_providers: certificate_providers::Providers::default(),
            eid_identity: None,
            hosted_signature: None,
            personal_archive_level: pressjet_pades::Level::BB,
            invoicing: invoicing::UsageBilling::default(),
            plans: plans::Plans::default(),
            oidc: oidc::Providers::new(),
        })
    }

    /// Serves the signing routes with no database behind them.
    fn start(trusted_proxy_ip: Option<IpAddr>) -> (tokio::runtime::Runtime, SocketAddr) {
        start_app(app(trusted_proxy_ip, 1, LIMIT))
    }

    /// Serves `app` on a free loopback port; the runtime must outlive the test.
    fn start_app(app: Arc<App>) -> (tokio::runtime::Runtime, SocketAddr) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime");
        let address = runtime.block_on(async {
            let listener =
                tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.expect("a port");
            let address = listener.local_addr().expect("an address");
            let router = http::router(app);
            let limits = crate::listener::Limits {
                maximum_connections: 64,
                maximum_per_address: 64,
                exempt: Vec::new(),
                first_byte_timeout: std::time::Duration::from_secs(2),
                header_timeout: std::time::Duration::from_secs(5),
                write_timeout: std::time::Duration::from_secs(5),
                response_deadline: std::time::Duration::from_secs(5),
                minimum_write_rate: 0,
                cuts: Arc::default(),
            };

            tokio::spawn(crate::listener::serve(
                listener,
                move |peer| router.clone().layer(axum::Extension(ConnectInfo(peer))),
                limits,
                std::future::pending(),
            ));
            address
        });

        (runtime, address)
    }

    /// Sends one request for the invitation on behalf of `client`; returns the status and the
    /// whole answer.
    fn send(address: SocketAddr, method: &str, client: &str, token: &str) -> (u16, String) {
        let stream = std::net::TcpStream::connect(address).expect("a connection");

        exchange(stream, method, client, token)
    }

    /// Sends one request for the invitation on `stream`; returns the status and the whole answer.
    fn exchange(
        mut stream: std::net::TcpStream,
        method: &str,
        client: &str,
        token: &str,
    ) -> (u16, String) {
        write!(
            stream,
            "{method} /v1/signing/invitation HTTP/1.1\r\nHost: x\r\n\
             Authorization: Bearer {token}\r\nX-Real-IP: {client}\r\n\
             X-Pressjet-Proxy-Secret: {TEST_SECRET}\r\n\
             Origin: https://elsewhere.example\r\nAccess-Control-Request-Method: GET\r\n\
             Connection: close\r\n\r\n"
        )
        .expect("a request");

        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        let status = answer.split(' ').nth(1).and_then(|code| code.parse().ok()).expect("a status");

        (status, answer.to_ascii_lowercase())
    }

    /// Asks for an invitation as the trusted proxy would on behalf of `client`; returns the status.
    fn ask(address: SocketAddr, client: &str, token: &str) -> u16 {
        send(address, "GET", client, token).0
    }

    /// Runs `count` requests and checks them against `LIMIT`: the burst is allowed, at most one
    /// more request per second (and one for rounding) gets through, and some are refused.
    fn assert_limited(count: usize, mut request: impl FnMut(usize) -> u16) {
        let started = std::time::Instant::now();
        let statuses: Vec<u16> = (0..count).map(&mut request).collect();
        let elapsed = started.elapsed().as_secs_f64().ceil() as usize;
        let allowed = statuses.iter().filter(|&&status| status != 429).count();

        assert!(statuses[..3].iter().all(|&status| status != 429), "{statuses:?}");
        assert!(allowed <= 3 + elapsed + 1, "{statuses:?} in {elapsed} s");
        assert!(statuses.contains(&429), "{statuses:?}");
    }

    #[test]
    fn signing_requests_are_rate_limited_per_address() {
        let (_runtime, address) = start(Some(IpAddr::V4(Ipv4Addr::LOCALHOST)));

        // A request that cannot reach the database is told when to try again.
        let (status, answer) = send(address, "GET", "198.51.100.9", &format!("{:0>43}", 99));

        assert_eq!(status, 503, "{answer}");
        assert!(answer.contains("\r\nretry-after: "), "{answer}");

        // Fresh credentials from one address: the address runs out, whatever the credential.
        assert_limited(12, |index| ask(address, "198.51.100.1", &format!("{index:0>43}")));

        // A CORS preflight does not reach the database and is not counted against the address.
        assert_ne!(send(address, "OPTIONS", "198.51.100.1", "").0, 429);

        // Another address keeps its own allowance.
        assert_ne!(ask(address, "198.51.100.2", &format!("{:0>43}", 100)), 429);

        // One credential from many addresses runs out too.
        let token = "t".repeat(43);
        assert_limited(12, |index| ask(address, &format!("203.0.113.{index}"), &token));
    }

    #[test]
    fn a_refusal_for_the_address_does_not_spend_the_credential() {
        let (_runtime, address) =
            start_app(app(Some(IpAddr::V4(Ipv4Addr::LOCALHOST)), 1, SLOW_LIMIT));
        let token = "t".repeat(43);

        // The address runs out on other credentials, then refuses this one.
        for index in 0..3 {
            assert_ne!(ask(address, "198.51.100.1", &format!("{index:0>43}")), 429);
        }
        for _ in 0..5 {
            assert_eq!(ask(address, "198.51.100.1", &token), 429);
        }

        // The credential's own allowance is untouched.
        assert_ne!(ask(address, "198.51.100.2", &token), 429);
    }

    /// Another loopback address is no client address either: without a trusted proxy it shares
    /// the allowance of requests that have none.
    #[cfg(target_os = "linux")]
    #[test]
    fn other_loopback_addresses_share_the_allowance_without_an_address() {
        let (runtime, address) = start_app(app(None, 1, SLOW_LIMIT));
        let statuses: Vec<u16> =
            (0..40).map(|index| ask(address, "198.51.100.1", &format!("{index:0>43}"))).collect();

        assert_eq!(statuses.last(), Some(&429), "{statuses:?}");

        let stream = runtime
            .block_on(async {
                let socket = tokio::net::TcpSocket::new_v4()?;
                socket.bind(SocketAddr::from((Ipv4Addr::new(127, 0, 0, 2), 0)))?;
                socket.connect(address).await?.into_std()
            })
            .expect("a connection from 127.0.0.2");
        stream.set_nonblocking(false).expect("a blocking connection");

        let (status, answer) = exchange(stream, "GET", "198.51.100.2", &format!("{:0>43}", 99));

        assert_eq!(status, 429, "{answer}");
    }

    #[test]
    fn a_request_that_waits_too_long_for_the_database_is_told_to_retry() {
        // A database that accepts connections and never answers: each connection being opened
        // holds one of the pool's two slots.
        let database = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port");
        let database_port = database.local_addr().expect("an address").port();
        let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = accepted.clone();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in database.incoming().flatten() {
                held.push(stream);
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        let (_runtime, address) = start_app(app(None, database_port, LIMIT));

        let mut waiting = Vec::new();
        for index in 0..2 {
            let mut stream = std::net::TcpStream::connect(address).expect("a connection");
            write!(
                stream,
                "GET /v1/signing/invitation HTTP/1.1\r\nHost: x\r\n\
                 Authorization: Bearer {index:0>43}\r\nConnection: close\r\n\r\n"
            )
            .expect("a request");
            waiting.push(stream);
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while accepted.load(std::sync::atomic::Ordering::SeqCst) < 2 {
            assert!(std::time::Instant::now() < deadline, "the pool never opened two connections");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let started = std::time::Instant::now();
        let (status, answer) = send(address, "GET", "198.51.100.1", &format!("{:0>43}", 2));
        let waited = started.elapsed();

        assert_eq!(status, 503, "{answer}");
        assert!(answer.contains("\"database_unavailable\""), "{answer}");
        assert!(answer.contains("\r\nretry-after: "), "{answer}");
        assert!(
            waited >= DATABASE_WAIT - std::time::Duration::from_secs(1)
                && waited <= DATABASE_WAIT + std::time::Duration::from_secs(1),
            "{waited:?}"
        );
        drop(waiting);
    }

    #[test]
    fn requests_without_a_client_address_share_one_allowance() {
        // Without a trusted proxy every request comes from loopback, which has no address of its
        // own to count against; fresh credentials still run out of a shared allowance.
        let (_runtime, address) = start_app(app(None, 1, SLOW_LIMIT));
        let statuses: Vec<u16> =
            (0..40).map(|index| ask(address, "198.51.100.1", &format!("{index:0>43}"))).collect();

        assert_ne!(statuses[0], 429, "{statuses:?}");
        assert_eq!(statuses.last(), Some(&429), "{statuses:?}");
    }

    #[test]
    fn a_forwarded_address_without_the_proxy_secret_shares_the_allowance_without_an_address() {
        let (_runtime, address) =
            start_app(app(Some(IpAddr::V4(Ipv4Addr::LOCALHOST)), 1, SLOW_LIMIT));
        // Distinct claimed addresses and credentials, but no proof the proxy sent them.
        let statuses: Vec<u16> = (0..40)
            .map(|index| {
                let mut stream = std::net::TcpStream::connect(address).expect("a connection");
                write!(
                    stream,
                    "GET /v1/signing/invitation HTTP/1.1\r\nHost: x\r\n\
                     Authorization: Bearer {index:0>43}\r\nX-Real-IP: 198.51.100.{}\r\n\
                     Connection: close\r\n\r\n",
                    index % 250
                )
                .expect("a request");
                let mut answer = String::new();
                let _ = stream.read_to_string(&mut answer);
                answer.split(' ').nth(1).and_then(|code| code.parse().ok()).expect("a status")
            })
            .collect();

        assert_ne!(statuses[0], 429, "{statuses:?}");
        assert_eq!(statuses.last(), Some(&429), "{statuses:?}");
    }

    #[test]
    fn a_trusted_proxy_needs_a_long_enough_secret() {
        let secret = "0123456789abcdef0123456789abcdef";
        assert!(trusted_proxy(None, None).unwrap().is_none());
        assert!(trusted_proxy(Some("127.0.0.2"), Some(secret)).unwrap().is_some());
        assert!(trusted_proxy(Some("127.0.0.2"), None).is_err());
        assert!(trusted_proxy(Some("127.0.0.2"), Some("short")).is_err());
        assert!(trusted_proxy(None, Some(secret)).is_err());
        assert!(trusted_proxy(Some("198.51.100.1"), Some(secret)).is_err());
    }

    #[test]
    fn a_proxy_secret_is_visible_ascii() {
        let refusal = "PRESSJET_SIGNING_TRUSTED_PROXY_IP needs PRESSJET_SIGNING_PROXY_SECRET of at \
                       least 32 visible ASCII characters";
        let edges = format!("{}{}", "!".repeat(16), "~".repeat(16));
        assert!(trusted_proxy(Some("127.0.0.2"), Some(&edges)).unwrap().is_some());

        for secret in [
            "0123456789abcdef 123456789abcdef",
            "0123456789abcdef0123456789abcd\u{e9}",
            "0123456789abcdef0123456789abcde",
        ] {
            assert_eq!(
                trusted_proxy(Some("127.0.0.2"), Some(secret)).err().as_deref(),
                Some(refusal)
            );
        }
    }

    /// The pilot shows and records the module's consent: these are the strings it always used.
    #[test]
    fn the_consent_is_the_one_the_pilot_always_used() {
        assert_eq!(
            envelope::CONSENT,
            "I have reviewed this version of the agreement and agree to sign it electronically."
        );
        assert_eq!(envelope::CONSENT_VERSION, "pressjet-en-v1");
    }

    /// The pilot's envelopes default to the module's lifetime, through `schema.sql`'s column
    /// default rather than the module's `open`: the two must stay equal.
    #[test]
    fn the_default_lifetime_is_the_one_the_schema_applies() {
        assert_eq!(envelope::DEFAULT_LIFETIME_DAYS, 7);
        let default = format!(
            "expires_at timestamptz NOT NULL DEFAULT (clock_timestamp() + interval '{} days')",
            envelope::DEFAULT_LIFETIME_DAYS
        );
        assert!(include_str!("signing/schema.sql").contains(&default));
    }
}
