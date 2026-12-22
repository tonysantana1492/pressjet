//! Tenant-scoped attachments and bounded HTTPS resolution before worker dispatch.
use super::{Arc, Duration, Failure, HashMap, Instant, Mutex, Value};
use axum::body::Bytes;
use base64::{Engine, engine::general_purpose::STANDARD};
use pressjet_html::resources::{css, discover_usage};
use serde_json::{Map, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::net::IpAddr;
use ureq::unversioned::{
    resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
    transport::{DefaultConnector, NextTimeout},
};
use url::Url;

const INVALID: Failure = Failure::new(400, "invalid_request");
const MISSING: Failure = Failure::new(422, "missing_resource");
const LARGE: Failure = Failure::new(413, "payload_too_large");
const LIMIT: usize = 2 * 1024 * 1024;
const RESOURCE_BYTES: usize = 8 * 1024 * 1024;
type Scope = [u8; 32];

#[derive(Default)]
struct Cache {
    blobs: HashMap<(Scope, String), Bytes>,
    names: HashMap<(Scope, String), String>,
    urls: HashMap<(Scope, String), (Instant, String, Url)>,
    misses: HashMap<(Scope, String), Instant>,
    bytes: usize,
}

impl Cache {
    fn store(&mut self, scope: Scope, data: Bytes) -> Result<String, Failure> {
        let hash = crate::keys::hex(&Sha256::digest(&data));
        if !self.blobs.contains_key(&(scope, hash.clone())) {
            if self.bytes + data.len() > 64 * 1024 * 1024 || self.blobs.len() >= 1024 {
                return Err(Failure::new(503, "server_busy"));
            }
            self.bytes += data.len();
            self.blobs.insert((scope, hash.clone()), data);
        }
        Ok(hash)
    }
    fn lookup(&self, scope: Scope, id: &str) -> Option<Bytes> {
        let key = (scope, id.to_owned());
        self.blobs
            .get(&key)
            .or_else(|| self.blobs.get(&(scope, self.names.get(&key)?.clone())))
            .cloned()
    }
}

#[derive(Default)]
pub(super) struct Registry {
    registered: Mutex<Cache>,
    remote: Mutex<Cache>,
}

pub(super) fn needs_resolution(body: &[u8]) -> bool {
    std::str::from_utf8(body).is_ok_and(|s| s.contains("\"fetch\"") || s.contains("\"assets\""))
}

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 198 && matches!(b, 18 | 19))
                || (a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99)))
                || v.octets() == [168, 63, 129, 16])
        }
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            (0x2000..0x4000).contains(&a)
                && a != 0x2002
                && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
                && a != 0x3fff
        }
    }
}

/// Check the exact addresses given to the connector. No second DNS lookup.
#[derive(Debug)]
struct Public;
impl Resolver for Public {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addrs = DefaultResolver::default().resolve(uri, config, timeout)?;
        if addrs.iter().any(|addr| !public(addr.ip())) {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(addrs)
    }
}

fn allowed(url: &Url, hosts: &str) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url
            .domain()
            .is_some_and(|name| hosts.split(',').any(|host| name.eq_ignore_ascii_case(host.trim())))
        && url.as_str().len() <= 4096
}

impl Registry {
    pub(super) fn upload(&self, scope: Scope, body: &[u8]) -> Result<String, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Upload {
            name: Option<String>,
            data: String,
        }
        let upload: Upload = serde_json::from_slice(body).map_err(|_| INVALID)?;
        let data = STANDARD.decode(upload.data).map_err(|_| INVALID)?;
        if data.is_empty() || data.len() > LIMIT {
            return Err(LARGE);
        }
        let mut cache = self.registered.lock().unwrap();
        if let Some(name) = &upload.name
            && (name.is_empty()
                || name.len() > 128
                || name.len() == 64
                || cache.names.len() >= 2048)
        {
            return Err(INVALID);
        }
        let hash = cache.store(scope, data.into())?;
        if let Some(name) = upload.name {
            cache.names.insert((scope, name), hash.clone());
        }
        Ok(json!({"sha256":hash}).to_string())
    }

    fn cached(
        &self,
        scope: Scope,
        url: &Url,
        hosts: &str,
    ) -> Option<Result<(Bytes, Url), Failure>> {
        if !allowed(url, hosts) {
            return None;
        }
        let key = (scope, url.to_string());
        let cache = self.remote.lock().unwrap();
        if cache.misses.get(&key).is_some_and(|until| *until > Instant::now()) {
            return Some(Err(MISSING));
        }
        let (at, id, last) = cache.urls.get(&key)?;
        if at.elapsed() >= Duration::from_secs(60) || !allowed(last, hosts) {
            return None;
        }
        Some(Ok((cache.lookup(scope, id)?, last.clone())))
    }

    fn remember(&self, key: &(Scope, String), seconds: u64) {
        if seconds == 0 {
            return;
        }
        let mut cache = self.remote.lock().unwrap();
        if cache.misses.len() >= 512 {
            cache.misses.clear()
        }
        cache.misses.insert(key.clone(), Instant::now() + Duration::from_secs(seconds));
    }

    fn fetch(
        &self,
        scope: Scope,
        mut url: Url,
        hosts: &str,
        deadline: Instant,
        agent: &ureq::Agent,
    ) -> Result<(Bytes, Url), Failure> {
        let key = (scope, url.to_string());
        let end = deadline.min(Instant::now() + Duration::from_secs(3));
        for _ in 0..=4 {
            if !allowed(&url, hosts) {
                return Err(MISSING);
            }
            let on_error = |err| {
                if matches!(err, ureq::Error::Timeout(_)) && end < deadline {
                    self.remember(&key, 30);
                }
                MISSING
            };
            let timeout = end.checked_duration_since(Instant::now()).ok_or(MISSING)?;
            // Reuse TLS connections only within one document. The global
            // deadline is recalculated on every hop, including redirects.
            let mut response = agent
                .get(url.as_str())
                .config()
                .timeout_global(Some(timeout))
                .build()
                .call()
                .map_err(on_error)?;
            if matches!(response.status().as_u16(), 403 | 404 | 410) {
                self.remember(&key, error_ttl(response.headers()));
                return Err(MISSING);
            }
            if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                let location = response
                    .headers()
                    .get("location")
                    .and_then(|h| h.to_str().ok())
                    .ok_or(MISSING)?;
                url = url.join(location).map_err(|_| MISSING)?;
                continue;
            }
            if response.status().as_u16() != 200 {
                return Err(MISSING);
            }
            let data: Bytes = response
                .body_mut()
                .with_config()
                .limit(LIMIT as u64)
                .read_to_vec()
                .map_err(on_error)?
                .into();
            let mut cache = self.remote.lock().unwrap();
            if cache.bytes + data.len() > 64 * 1024 * 1024
                || cache.urls.len() >= 1024
                || cache.blobs.len() >= 1024
            {
                *cache = Cache::default()
            }
            let id = cache.store(scope, data.clone())?;
            cache.misses.remove(&key);
            cache.urls.insert(key, (Instant::now(), id, url.clone()));
            return Ok((data, url));
        }
        Err(MISSING)
    }

    pub(super) async fn prepare(
        self: &Arc<Self>,
        body: Bytes,
        scope: Scope,
        permitted: bool,
        limit: usize,
        mut supplied: HashSet<String>,
    ) -> Result<(Bytes, usize, BTreeMap<String, Bytes>), Failure> {
        let registry = self.clone();
        tokio::task::spawn_blocking(move || {
            if body.len() > limit {
                return Err(LARGE);
            }
            let Ok(Value::Object(mut fields)) = serde_json::from_slice(&body) else {
                return Ok((body, 0, BTreeMap::new()));
            };
            if !fields.contains_key("html")
                || (!fields.contains_key("fetch") && !fields.contains_key("assets"))
            {
                return Ok((body, 0, BTreeMap::new()));
            }
            if !permitted {
                return Err(Failure::new(403, "forbidden"));
            }
            let fetch =
                fields.remove("fetch").map_or(Some(false), |v| v.as_bool()).ok_or(INVALID)?;
            let assets = match fields.remove("assets") {
                Some(Value::Object(map)) => map,
                None => Map::new(),
                _ => return Err(INVALID),
            };
            if assets.len() > 64 {
                return Err(LARGE);
            }
            let hosts = if fetch {
                std::env::var("PRESSJET_FETCH_ALLOW").unwrap_or_default()
            } else {
                String::new()
            };
            if let Some(inline) = fields.get("images").and_then(Value::as_object) {
                supplied.extend(inline.keys().cloned());
            }
            let mut loader = Loader {
                supplied,
                tolerant: matches!(
                    fields.get("onMissingResource").and_then(Value::as_str),
                    Some("browser" | "omit")
                ),
                registry: &registry,
                scope,
                hosts,
                assets,
                aliases: HashMap::new(),
                client: None,
                attachments: BTreeMap::new(),
                hits: 0,
                pending: Vec::new(),
                seen: Default::default(),
                remaining: RESOURCE_BYTES,
                count: 0,
                deadline: Instant::now() + Duration::from_secs(8),
            };
            let (base, mut refs, mut usage) =
                discover_usage(fields["html"].as_str().ok_or(INVALID)?).map_err(|_| INVALID)?;
            let base = base.and_then(|s| Url::parse(&s).ok());
            if let Some(family) = fields.get("fontFamily").and_then(Value::as_str) {
                usage.styles(family);
            }
            for key in ["headerTemplate", "footerTemplate"] {
                if let Some(template) = fields
                    .get(key)
                    .or_else(|| fields.get("options")?.get(key))
                    .and_then(Value::as_str)
                {
                    usage.styles(template);
                }
            }
            if let Some(sheets) = fields.get("stylesheets").and_then(Value::as_array) {
                for sheet in sheets.iter().filter_map(Value::as_str) {
                    usage.styles(sheet);
                    refs.extend(css(sheet).take(65))
                }
            }
            let mut sheets = Map::new();
            for r in refs.iter().filter(|r| r.stylesheet) {
                if !sheets.contains_key(&r.name) {
                    let sheet = loader.sheet(&r.name, base.as_ref(), 0)?;
                    usage.styles(&sheet);
                    sheets.insert(r.name.clone(), Value::String(sheet));
                }
            }
            // Resolve URLs after all imports and sheets have contributed their
            // declarations. Keep the original registry alias for relative URLs.
            let mut scanned = 0;
            for sheet in sheets.values().filter_map(Value::as_str) {
                for r in css(sheet).filter(|r| !r.stylesheet) {
                    scanned += 1;
                    if scanned > 256 {
                        return Err(LARGE);
                    }
                    if !usage.needs(sheet, r.span.start) {
                        continue;
                    }
                    let alias =
                        loader.aliases.get(&r.name).cloned().unwrap_or_else(|| r.name.clone());
                    loader.image(&alias, Url::parse(&r.name).ok().as_ref(), &r.name)?;
                }
            }
            for r in refs.into_iter().filter(|r| !r.stylesheet) {
                loader.image(&r.name, base.as_ref(), &r.name)?;
            }
            loader.flush()?;
            if !sheets.is_empty() {
                fields.insert("linkedStyles".into(), Value::Object(sheets));
            }
            drop(usage);
            // Admission limits the original JSON independently of the downloaded bytes.
            // Account for JSON escaping in linked CSS, separately from the request limit.
            let capacity = body.len();
            drop(body);
            let mut encoded = Vec::with_capacity(capacity);
            serde_json::to_writer(&mut encoded, &fields).map_err(|_| INVALID)?;
            if encoded.len() > limit.saturating_add(RESOURCE_BYTES * 6) {
                return Err(LARGE);
            }
            Ok((encoded.into(), loader.hits, loader.attachments))
        })
        .await
        .map_err(|_| Failure::new(503, "server_busy"))?
    }
}

fn agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .build();
    ureq::Agent::with_parts(config, DefaultConnector::default(), Public)
}

fn error_ttl(headers: &ureq::http::HeaderMap) -> u64 {
    let mut ttl = 60;
    for value in headers.get_all("cache-control") {
        let Ok(value) = value.to_str() else { return 0 };
        for directive in value.split(',') {
            let (key, value) = directive.trim().split_once('=').unwrap_or((directive.trim(), ""));
            match key.trim().to_ascii_lowercase().as_str() {
                "no-store" | "no-cache" | "private" => return 0,
                "max-age" | "s-maxage" => {
                    ttl = ttl.min(value.trim().trim_matches('"').parse::<u64>().unwrap_or(0))
                }
                _ => {}
            }
        }
    }
    ttl.saturating_sub(headers.get("age").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0))
}

struct Loader<'a> {
    tolerant: bool,
    registry: &'a Registry,
    scope: Scope,
    hosts: String,
    assets: Map<String, Value>,
    attachments: BTreeMap<String, Bytes>,
    supplied: HashSet<String>,
    aliases: HashMap<String, String>,
    client: Option<ureq::Agent>,
    hits: usize,
    pending: Vec<(String, Url)>,
    seen: std::collections::HashSet<String>,
    remaining: usize,
    count: usize,
    deadline: Instant,
}
impl Loader<'_> {
    fn charge(&mut self, bytes: usize) -> Result<(), Failure> {
        let measured = RESOURCE_BYTES.saturating_sub(self.remaining).saturating_add(bytes);
        self.remaining = self.remaining.checked_sub(bytes).ok_or_else(|| {
            let mut error = LARGE;
            error.detail = Some(format!("Fetched resource bytes: measured {measured}, fixed limit {RESOURCE_BYTES} (no configuration variable)").into());
            error
        })?;
        Ok(())
    }

    fn load(&mut self, name: &str, base: Option<&Url>) -> Result<(Bytes, Option<Url>), Failure> {
        self.count += 1;
        if self.count > 64 || name.len() > 4096 || Instant::now() >= self.deadline {
            return Err(LARGE);
        }
        let url = Url::options().base_url(base).parse(name).ok();
        let (data, url) = if let Some(id) =
            self.assets.get(name).or_else(|| self.assets.get(url.as_ref()?.as_str()))
        {
            let data = self
                .registry
                .registered
                .lock()
                .unwrap()
                .lookup(self.scope, id.as_str().ok_or(INVALID)?)
                .ok_or(MISSING)?;
            (data, url)
        } else {
            let url = url.ok_or(MISSING)?;
            let (data, url) =
                if let Some(result) = self.registry.cached(self.scope, &url, &self.hosts) {
                    self.hits += 1;
                    result?
                } else {
                    self.registry.fetch(
                        self.scope,
                        url,
                        &self.hosts,
                        self.deadline,
                        self.client.get_or_insert_with(agent),
                    )?
                };
            (data, Some(url))
        };
        self.charge(data.len())?;
        Ok((data, url))
    }
    fn image(&mut self, name: &str, base: Option<&Url>, key: &str) -> Result<(), Failure> {
        if self.supplied.contains(key) || !self.seen.insert(key.into()) {
            return Ok(());
        }
        if name.len() > 4096 || self.count >= 64 || Instant::now() >= self.deadline {
            return Err(LARGE);
        }
        if let Ok(url) = Url::options().base_url(base).parse(name)
            && !self.assets.contains_key(name)
            && !self.assets.contains_key(url.as_str())
            && allowed(&url, &self.hosts)
        {
            self.count += 1;
            if let Some(result) = self.registry.cached(self.scope, &url, &self.hosts) {
                self.hits += 1;
                return self.add(key, result);
            }
            self.pending.push((key.into(), url));
            if self.pending.len() == 3 {
                self.flush()?
            }
            return Ok(());
        }
        match self.load(name, base) {
            Err(e) if self.tolerant && e.status == 422 => Ok(()),
            result => {
                self.attach(key, result?.0);
                Ok(())
            }
        }
    }
    fn add(&mut self, key: &str, result: Result<(Bytes, Url), Failure>) -> Result<(), Failure> {
        let data = match result {
            Err(e) if self.tolerant && e.status == 422 => return Ok(()),
            result => result?.0,
        };
        self.charge(data.len())?;
        self.attach(key, data);
        Ok(())
    }
    /// Pass native attachments as compressed bytes outside the JSON. The worker
    /// assigns content-digest references before compiling the HTML.
    fn attach(&mut self, key: &str, data: Bytes) {
        self.attachments.insert(key.into(), data);
    }
    // Keep imports ordered. Only independent cold resources need extra threads.
    fn flush(&mut self) -> Result<(), Failure> {
        let mut jobs = std::mem::take(&mut self.pending).into_iter();
        let Some((key, url)) = jobs.next() else { return Ok(()) };
        let client = self.client.get_or_insert_with(agent).clone();
        let (registry, scope, hosts, deadline) =
            (self.registry, self.scope, &self.hosts, self.deadline);
        let fetch = |url| registry.fetch(scope, url, hosts, deadline, &client);
        let busy = || Failure::new(503, "server_busy");
        let results = std::thread::scope(|threads| {
            let mut handles = Vec::new();
            for (key, url) in jobs {
                let f = &fetch;
                handles.push((
                    key,
                    std::thread::Builder::new()
                        .spawn_scoped(threads, move || f(url))
                        .map_err(|_| busy())?,
                ));
            }
            let mut results = vec![(key, fetch(url))];
            for (key, handle) in handles {
                results.push((key, handle.join().map_err(|_| busy())?));
            }
            Ok::<_, Failure>(results)
        })?;
        for (key, result) in results {
            self.add(&key, result)?
        }
        Ok(())
    }
    fn sheet(&mut self, name: &str, base: Option<&Url>, depth: u8) -> Result<String, Failure> {
        if depth > 8 {
            return Err(LARGE);
        }
        let (bytes, url) = match self.load(name, base) {
            Err(e) if self.tolerant && e.status == 422 => return Ok(String::new()),
            result => result?,
        };
        let text = std::str::from_utf8(&bytes).map_err(|_| MISSING)?;
        let mut output = String::new();
        let mut at = 0;
        for r in css(text) {
            output.push_str(&text[at..r.span.start]);
            if r.stylesheet {
                output.push_str(&self.sheet(&r.name, url.as_ref(), depth + 1)?)
            } else {
                let key = url
                    .as_ref()
                    .and_then(|u| u.join(&r.name).ok())
                    .map_or_else(|| r.name.clone(), |u| u.to_string());
                if key.contains(['"', '\\', '\n', '\r']) || key.len() > 4096 {
                    return Err(INVALID);
                }
                self.charge(key.len())?;
                if self.assets.contains_key(&r.name) {
                    self.aliases.insert(key.clone(), r.name);
                }
                if self.aliases.len() > 64 {
                    return Err(LARGE);
                }
                output.push_str(&format!("url(\"{key}\")"));
            }
            at = r.span.end;
        }
        output.push_str(&text[at..]);
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restricts_each_hop_and_the_connector() {
        for url in [
            "http://cdn.example",
            "https://cdn.example:8443",
            "https://cdn.example.bad",
            "https://user@cdn.example",
            "https://127.0.0.1",
        ] {
            assert!(!allowed(&Url::parse(url).unwrap(), "cdn.example"));
        }
        assert!(allowed(
            &Url::parse("https://cdn.example/a").unwrap(),
            "other.example, cdn.example"
        ));
        for address in [
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "fc00::1",
            "fe80::2",
            "2002::1",
            "64:ff9b::1",
            "10.0.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "100.100.100.200",
            "192.168.1.1",
            "172.31.0.1",
            "168.63.129.16",
        ] {
            assert!(!public(address.parse().unwrap()), "{address}");
        }
        assert!(public("1.1.1.1".parse().unwrap()));
    }
    #[tokio::test]
    async fn linked_styles_resolve_relative_assets_after_imports() {
        let registry = Arc::new(Registry::default());
        let scope = [1; 32];
        let store = |bytes| {
            registry.registered.lock().unwrap().store(scope, Bytes::from_static(bytes)).unwrap()
        };
        let sheet = store(b"@import 'sub/theme.css'; .absent {background:url(missing.png)}");
        let theme = store(b".card {background:url(pattern.png)}");
        let image = store(b"texture");
        let data = json!({"html":"<link rel=stylesheet href='https://example.org/main.css'><div class=card></div>",
            "assets":{"https://example.org/main.css":sheet,"sub/theme.css":theme,"pattern.png":image}});
        let (body, _, attachments) = registry
            .prepare(Bytes::from(data.to_string()), scope, true, 65536, HashSet::new())
            .await
            .unwrap();
        let resolved: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            attachments["https://example.org/sub/pattern.png"],
            Bytes::from_static(b"texture")
        );
        assert!(resolved.get("images").is_none());
    }

    #[tokio::test]
    async fn linked_styles_do_not_refetch_explicit_images() {
        let registry = Arc::new(Registry::default());
        let scope = [1; 32];
        let sheet = registry
            .registered
            .lock()
            .unwrap()
            .store(
                scope,
                Bytes::from_static(b".card{background:url(https://example.org/pattern.png)}"),
            )
            .unwrap();
        let data = json!({
            "html":"<link rel=stylesheet href='theme.css'><div class=card></div>",
            "assets":{"theme.css":sheet},
            "images":{"https://example.org/pattern.png":"aW1hZ2U="}
        });
        let (_, _, attachments) = registry
            .prepare(Bytes::from(data.to_string()), scope, true, 65536, HashSet::new())
            .await
            .unwrap();
        assert!(attachments.is_empty());
    }

    #[test]
    fn registry_is_scoped_and_bounded() {
        let registry = Registry::default();
        let scope = [1; 32];
        assert!(
            registry
                .upload(
                    scope,
                    &serde_json::to_vec(&json!({"data":STANDARD.encode(vec![0;LIMIT+1])})).unwrap()
                )
                .is_err()
        );
        let mut cache = registry.registered.lock().unwrap();
        let hash = cache.store(scope, Bytes::from_static(b"data")).unwrap();
        cache.store(scope, Bytes::from_static(b"data")).unwrap();
        assert_eq!(cache.bytes, 4);
        assert!(cache.lookup([2; 32], &hash).is_none());
    }

    #[test]
    fn failed_assets_obey_origin_and_scope() {
        let mut h = ureq::http::HeaderMap::new();
        assert_eq!(error_ttl(&h), 60);
        h.insert("cache-control", "public, max-age=12".parse().unwrap());
        h.insert("age", "4".parse().unwrap());
        assert_eq!(error_ttl(&h), 8);
        h.append("cache-control", "No-Store".parse().unwrap());
        assert_eq!(error_ttl(&h), 0);
        let registry = Registry::default();
        let url = Url::parse("https://cdn.example/a").unwrap();
        let key = ([1; 32], url.to_string());
        registry.remember(&key, 30);
        assert!(registry.cached(key.0, &url, "cdn.example").unwrap().is_err());
        assert!(registry.cached([2; 32], &url, "cdn.example").is_none());
        assert!(registry.cached(key.0, &url, "").is_none());
        registry.remote.lock().unwrap().misses.insert(key.clone(), Instant::now());
        assert!(registry.cached(key.0, &url, "cdn.example").is_none());
    }

    #[tokio::test]
    async fn binary_fonts_have_a_separate_resource_budget() {
        let registry = Arc::new(Registry::default());
        let scope = [1; 32];
        let font = Bytes::from_static(b"wOF2test-font");
        let id = registry.registered.lock().unwrap().store(scope, font.clone()).unwrap();
        let data = json!({"html":"<style>@font-face{font-family:F;src:url(f.woff2)}</style>","assets":{"f.woff2":id}});
        let body = Bytes::from(data.to_string());
        let (compact, _, fonts) =
            registry.prepare(body.clone(), scope, true, body.len(), HashSet::new()).await.unwrap();
        assert_eq!(fonts["f.woff2"], font);
        assert!(compact.len() < body.len());
        assert_eq!(
            registry
                .prepare(body.clone(), scope, true, body.len() - 1, HashSet::new())
                .await
                .unwrap_err()
                .status,
            413
        );
    }
}
