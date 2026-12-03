//! The first-party signing pilot. Authenticated senders and invitees use distinct routes.

mod database;
mod http;
mod mail;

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
use crate::keys::KeyRing;
use crate::pool::{Format, Payload, Pool};
use crate::template_registry::{self, Registry};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    project: String,
    templates: Vec<String>,
    #[serde(default, rename = "signerUi", deserialize_with = "read_signer_ui")]
    signer_ui: Option<SignerUi>,
}

#[derive(PartialEq, Eq)]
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
    signer_origins: HashSet<String>,
    panel_origin: String,
    allow_panel_preview: bool,
    templates: Registry,
    renderer: Pool,
    link_secret: Vec<u8>,
    body_timeout: std::time::Duration,
    trusted_proxy_ip: Option<IpAddr>,
    notify_by_email: bool,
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

async fn worker_job(
    pool: &Pool,
    operation: Operation,
    project: &str,
    body: Bytes,
) -> Result<Bytes, crate::pool::Failure> {
    let payload = Payload { body, images: Default::default(), format: Format::Json };
    pool.submit_served(operation, &crate::keys::digest(project), payload, ())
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
        Authentication::Disabled { .. } => Err("The signing pilot requires API keys".into()),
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
        return Err("The signing pilot requires PostgreSQL on loopback or a Unix socket".into());
    }
    database.connect_timeout(std::time::Duration::from_secs(5));
    let db = Database::builder(Manager::new(database, NoTls))
        .max_size(12)
        .runtime(Runtime::Tokio1)
        .build()
        .map_err(|error| error.to_string())?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(async {
        database::initialize(&db).await.map_err(|error| error.to_string())?;
        if mode == "mail" {
            let mail = mail::LocalMail::from_environment(link_secret()?)?;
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
            // Leave time to publish before the database lease expires.
            config.timeout = config.timeout.min(std::time::Duration::from_secs(60));
            config.cache_bytes = 0;
            let pool = Pool::new(Arc::new(config)).map_err(|error| error.to_string())?;
            pool.warm();
            tokio::select! {
                () = crate::stop_signal() => {}
                () = database::close_pending(&db, &pool) => {}
            }
            pool.close();
            return Ok(());
        }

        let keys = load_keys(&config)?;
        let projects: HashMap<String, Project> =
            serde_json::from_str(&required("PRESSJET_SIGNING_PROJECTS")?)
                .map_err(|error| format!("Invalid PRESSJET_SIGNING_PROJECTS: {error}"))?;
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
        let notify_by_email = match env::var("PRESSJET_SIGNING_EMAIL").as_deref() {
            Err(_) | Ok("off") => false,
            Ok("local") => true,
            Ok(_) => return Err("PRESSJET_SIGNING_EMAIL must be off or local".into()),
        };
        let trusted_proxy_ip =
            match env::var("PRESSJET_SIGNING_TRUSTED_PROXY_IP") {
                Ok(value) => Some(IpAddr::V4(
                    value.parse::<Ipv4Addr>().ok().filter(Ipv4Addr::is_loopback).ok_or(
                        "PRESSJET_SIGNING_TRUSTED_PROXY_IP must be one loopback IPv4 address",
                    )?,
                )),
                Err(env::VarError::NotPresent) => None,
                Err(_) => return Err("Invalid PRESSJET_SIGNING_TRUSTED_PROXY_IP".into()),
            };
        let config = Arc::new(config);
        let renderer = Pool::new(config.clone()).map_err(|error| error.to_string())?;
        renderer.warm();
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))
            .await
            .map_err(|error| error.to_string())?;
        let bound = listener.local_addr().map_err(|error| error.to_string())?;
        let (panel_origin, allow_panel_preview) = panel_origin(bound.port())?;
        let app = Arc::new(App {
            db,
            keys,
            projects,
            signer_origins,
            panel_origin,
            allow_panel_preview,
            templates,
            renderer: renderer.clone(),
            link_secret,
            body_timeout: config.body_timeout,
            trusted_proxy_ip,
            notify_by_email,
        });
        eprintln!("PressJet signing listening on {bound}");
        let limits = crate::listener::Limits {
            maximum_connections: config.maximum_connections,
            header_timeout: config.header_timeout,
            write_timeout: config.write_timeout,
        };
        let router = http::router(app);
        crate::listener::serve(
            listener,
            |peer| router.clone().layer(axum::Extension(ConnectInfo(peer))),
            limits,
            crate::stop_signal(),
        )
        .await
        .map_err(|error| error.to_string())?;
        renderer.close();
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use pressjet_engine::envelope;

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
