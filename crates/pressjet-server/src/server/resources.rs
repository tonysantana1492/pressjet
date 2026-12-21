//! Tenant-scoped attachments and bounded HTTPS resolution before worker dispatch.
use super::{Arc, Duration, Failure, HashMap, Instant, Mutex, Value};
use axum::body::Bytes;
use base64::{Engine, engine::general_purpose::STANDARD};
use pressjet_html::resources::{css, discover_usage};
use serde_json::{Map, json};
use sha2::{Digest, Sha256};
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

    fn fetch(
        &self,
        scope: Scope,
        mut url: Url,
        hosts: &str,
        deadline: Instant,
        client: &mut Option<ureq::Agent>,
    ) -> Result<(Bytes, Url), Failure> {
        let key = (scope, url.to_string());
        let end = deadline.min(Instant::now() + Duration::from_secs(3));
        for hop in 0..=4 {
            if !allowed(&url, hosts) {
                return Err(MISSING);
            }
            if hop == 0 {
                let cache = self.remote.lock().unwrap();
                if cache.misses.get(&key).is_some_and(|at| at.elapsed() < Duration::from_secs(60)) {
                    return Err(MISSING);
                }
                if let Some((at, id, last)) = cache.urls.get(&key)
                    && at.elapsed() < Duration::from_secs(60)
                    && allowed(last, hosts)
                    && let Some(data) = cache.lookup(scope, id)
                {
                    return Ok((data, last.clone()));
                }
            }
            let timeout = end.checked_duration_since(Instant::now()).ok_or(MISSING)?;
            // Reuse TLS connections only within one document. The global
            // deadline is recalculated on every hop, including redirects.
            let agent = client.get_or_insert_with(|| {
                let config = ureq::Agent::config_builder()
                    .proxy(None)
                    .max_redirects(0)
                    .max_redirects_will_error(false)
                    .build();
                ureq::Agent::with_parts(config, DefaultConnector::default(), Public)
            });
            let mut response = agent
                .get(url.as_str())
                .config()
                .timeout_global(Some(timeout))
                .build()
                .call()
                .map_err(|err| {
                    // Never retain transient network errors or a depleted deadline.
                    if !matches!(err, ureq::Error::StatusCode(404 | 410)) {
                        return MISSING;
                    }
                    let mut cache = self.remote.lock().unwrap();
                    if cache.misses.len() >= 512 {
                        cache.misses.clear();
                    }
                    cache.misses.insert(key.clone(), Instant::now());
                    MISSING
                })?;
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
                .map_err(|_| MISSING)?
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
    ) -> Result<Bytes, Failure> {
        // SIMD substring search on the common path without resource resolution.
        if std::str::from_utf8(&body)
            .is_ok_and(|s| !s.contains("\"fetch\"") && !s.contains("\"assets\""))
        {
            return Ok(body);
        }
        let registry = self.clone();
        tokio::task::spawn_blocking(move || {
            let Ok(Value::Object(mut fields)) = serde_json::from_slice(&body) else {
                return Ok(body);
            };
            if !fields.contains_key("html")
                || (!fields.contains_key("fetch") && !fields.contains_key("assets"))
            {
                return Ok(body);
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
            let mut loader = Loader {
                tolerant: matches!(
                    fields.get("onMissingResource").and_then(Value::as_str),
                    Some("browser" | "omit")
                ),
                registry: &registry,
                scope,
                hosts,
                assets,
                images: Map::new(),
                aliases: HashMap::new(),
                client: None,
                remaining: limit.min(8 * 1024 * 1024),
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
                if fields.get("images").and_then(|v| v.get(&r.name)).is_none() {
                    loader.image(&r.name, base.as_ref(), &r.name)?;
                }
            }
            if !loader.images.is_empty() {
                fields
                    .entry("images")
                    .or_insert(json!({}))
                    .as_object_mut()
                    .ok_or(INVALID)?
                    .extend(loader.images)
            }
            if !sheets.is_empty() {
                fields.insert("linkedStyles".into(), Value::Object(sheets));
            }
            drop(usage);
            let capacity = body.len().saturating_add(limit.min(8 * 1024 * 1024) - loader.remaining);
            drop(body);
            let mut encoded = Vec::with_capacity(limit.min(capacity));
            serde_json::to_writer(&mut encoded, &fields).map_err(|_| INVALID)?;
            if encoded.len() > limit {
                return Err(LARGE);
            }
            Ok(encoded.into())
        })
        .await
        .map_err(|_| Failure::new(503, "server_busy"))?
    }
}

struct Loader<'a> {
    tolerant: bool,
    registry: &'a Registry,
    scope: Scope,
    hosts: String,
    assets: Map<String, Value>,
    images: Map<String, Value>,
    aliases: HashMap<String, String>,
    client: Option<ureq::Agent>,
    remaining: usize,
    count: usize,
    deadline: Instant,
}
impl Loader<'_> {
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
            let (data, url) = self.registry.fetch(
                self.scope,
                url.ok_or(MISSING)?,
                &self.hosts,
                self.deadline,
                &mut self.client,
            )?;
            (data, Some(url))
        };
        self.remaining = self.remaining.checked_sub(data.len()).ok_or(LARGE)?;
        Ok((data, url))
    }
    fn image(&mut self, name: &str, base: Option<&Url>, key: &str) -> Result<(), Failure> {
        if !self.images.contains_key(key) {
            let (data, _) = match self.load(name, base) {
                Err(e) if self.tolerant && e.status == 422 => return Ok(()),
                result => result?,
            };
            self.images.insert(key.into(), Value::String(STANDARD.encode(data)));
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
                self.remaining = self.remaining.checked_sub(key.len()).ok_or(LARGE)?;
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
        let body =
            registry.prepare(Bytes::from(data.to_string()), scope, true, 65536).await.unwrap();
        let resolved: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            resolved["images"]["https://example.org/sub/pattern.png"],
            STANDARD.encode(b"texture")
        );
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
}
