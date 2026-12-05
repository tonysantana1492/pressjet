//! Workspace OIDC clients. Only operator-configured endpoints are used for outbound requests.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::{Url, form_urlencoded};
use zeroize::Zeroizing;

use crate::keys::{Digest32, KeyRing, Kind};

use super::{Project, digest, optional};

pub(super) type Providers = BTreeMap<String, Provider>;
type LoginResult<T> = Result<T, &'static str>;

const SETTINGS: &str = "PRESSJET_SIGNING_OIDC_FILE";
const TOKEN_REJECTED: &str = "oidc_token_rejected";
const PROVIDER_UNAVAILABLE: &str = "oidc_provider_unavailable";

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TokenAuth {
    ClientSecretBasic,
    ClientSecretPost,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Settings {
    label: String,
    project_key_id: Option<String>,
    public_signup: Option<bool>,
    public_methods: Option<PublicMethods>,
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    client_id: String,
    client_secret: String,
    token_auth: TokenAuth,
}

pub(super) struct Provider {
    pub label: String,
    pub scope: Scope,
    pub methods: PublicMethods,
    pub binding: String,
    pub issuer: String,
    authorization_endpoint: Url,
    token_endpoint: Url,
    jwks_uri: Url,
    redirect_uri: String,
    client_id: String,
    client_secret: Zeroizing<String>,
    token_auth: TokenAuth,
}

pub(super) enum Scope {
    Workspace { id: String, key: Digest32 },
    Public { signup: bool },
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Method {
    Google,
    Microsoft,
}

impl Method {
    pub const ALL: [Self; 2] = [Self::Google, Self::Microsoft];

    pub fn key(self) -> &'static str {
        match self {
            Self::Google => "google",
            Self::Microsoft => "microsoft",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Microsoft => "Microsoft",
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PublicMethods {
    google: Option<String>,
    microsoft: Option<String>,
}

impl PublicMethods {
    pub fn alias(&self, method: Method) -> Option<&str> {
        match method {
            Method::Google => self.google.as_deref(),
            Method::Microsoft => self.microsoft.as_deref(),
        }
    }

    pub fn enabled(&self) -> impl Iterator<Item = Method> + '_ {
        Method::ALL.into_iter().filter(|&method| self.alias(method).is_some())
    }
}

pub(super) fn signup_provider(providers: &Providers) -> Option<(&str, &Provider)> {
    providers.iter().find_map(|(id, provider)| {
        matches!(provider.scope, Scope::Public { signup: true }).then_some((id.as_str(), provider))
    })
}

fn bounded_ascii(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && value.bytes().all(|byte| byte.is_ascii_graphic())
}

fn endpoint(value: &str, allow_local: bool) -> Option<Url> {
    crate::webhook_transport::target(value).filter(|url| {
        (url.scheme() == "https" || allow_local) && url.query().is_none() && url.port() != Some(0)
    })
}

pub(super) fn read(
    panel_origin: &str,
    keys: &KeyRing,
    projects: &HashMap<String, Project>,
) -> Result<Providers, String> {
    let Some(path) = optional(SETTINGS)? else { return Ok(Providers::new()) };
    let text = Zeroizing::new(
        std::fs::read_to_string(path)
            .map_err(|error| format!("Cannot read {SETTINGS}: {error}"))?,
    );
    let entries: BTreeMap<String, Settings> =
        serde_json::from_str(&text).map_err(|error| format!("Invalid {SETTINGS}: {error}"))?;
    let mut providers = Providers::new();
    let local = panel_origin.starts_with("http://");
    for (id, settings) in entries {
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(format!("Invalid provider ID in {SETTINGS}"));
        }
        let invalid = |reason| format!("Invalid {SETTINGS} provider {id}: {reason}");
        let scope = match (&settings.project_key_id, settings.public_signup) {
            (Some(id), None) => {
                let key = keys
                    .find_id(id)
                    .filter(|key| key.kind == Kind::Secret)
                    .ok_or_else(|| invalid("projectKeyId must name an enabled secret key"))?;
                let project = projects
                    .get(id)
                    .filter(|grant| grant.team_admin || grant.organization_admin)
                    .ok_or_else(|| {
                        invalid("projectKeyId must have team administration for its workspace")
                    })?;
                Scope::Workspace { id: project.project.clone(), key: key.cache_scope }
            }
            (None, Some(signup)) => {
                if providers.values().any(|provider| matches!(provider.scope, Scope::Public { .. }))
                {
                    return Err(invalid("only one public provider can be configured"));
                }
                Scope::Public { signup }
            }
            _ => return Err(invalid("specify either projectKeyId or publicSignup")),
        };
        if settings.public_methods.is_some() && !matches!(scope, Scope::Public { .. }) {
            return Err(invalid("publicMethods require a public connection"));
        }
        let methods = settings.public_methods.unwrap_or_default();
        if methods.enabled().any(|method| {
            !methods.alias(method).is_some_and(|alias| {
                (1..=64).contains(&alias.len())
                    && alias
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
            })
        }) || methods.google.is_some() && methods.google == methods.microsoft
        {
            return Err(invalid("publicMethods must use distinct identity provider aliases"));
        }
        let label = settings.label.trim();
        if label.is_empty() || label.chars().count() > 80 || label.chars().any(char::is_control) {
            return Err(invalid("label must contain 1 to 80 display characters"));
        }
        if !bounded_ascii(&settings.client_id, 1024)
            || !bounded_ascii(&settings.client_secret, 4096)
        {
            return Err(invalid("clientId and clientSecret must be nonempty visible ASCII"));
        }
        endpoint(&settings.issuer, local).ok_or_else(|| invalid("invalid issuer URL"))?;
        let authorization_endpoint = endpoint(&settings.authorization_endpoint, local)
            .ok_or_else(|| invalid("invalid authorizationEndpoint URL"))?;
        let token_endpoint = endpoint(&settings.token_endpoint, local)
            .ok_or_else(|| invalid("invalid tokenEndpoint URL"))?;
        let jwks_uri =
            endpoint(&settings.jwks_uri, local).ok_or_else(|| invalid("invalid jwksUri URL"))?;
        // Fingerprint the security configuration so outstanding callbacks and sessions can be
        // invalidated by removing or reconfiguring a provider. Secret rotation preserves sessions.
        let redirect_uri = format!("{panel_origin}/v1/signing/oidc/{id}/callback");
        let binding = fingerprint(&[
            &id,
            match &scope {
                Scope::Workspace { id, .. } => id,
                Scope::Public { .. } => "",
            },
            settings.project_key_id.as_deref().unwrap_or(""),
            &settings.issuer,
            &settings.client_id,
            authorization_endpoint.as_str(),
            token_endpoint.as_str(),
            jwks_uri.as_str(),
            &redirect_uri,
        ]);
        providers.insert(
            id,
            Provider {
                label: label.to_owned(),
                scope,
                methods,
                binding,
                issuer: settings.issuer,
                authorization_endpoint,
                token_endpoint,
                jwks_uri,
                redirect_uri,
                client_id: settings.client_id,
                client_secret: Zeroizing::new(settings.client_secret),
                token_auth: settings.token_auth,
            },
        );
    }
    Ok(providers)
}

fn fingerprint(parts: &[&str]) -> String {
    digest(&serde_json::to_vec(parts).expect("strings have JSON representations"))
}

pub(super) fn valid_subject(value: &str) -> bool {
    bounded_ascii(value, 255)
}

impl Provider {
    pub fn workspace(&self) -> Option<&str> {
        match &self.scope {
            Scope::Workspace { id, .. } => Some(id),
            Scope::Public { .. } => None,
        }
    }

    // Sessions from OIDC cannot be mistaken for service-issued sessions by older servers.
    pub fn session_key(&self) -> Digest32 {
        match &self.scope {
            Scope::Workspace { key, .. } => crate::keys::digest(&format!(
                "oidc:{}:{}",
                self.binding,
                URL_SAFE_NO_PAD.encode(key)
            )),
            Scope::Public { .. } => crate::keys::digest(&format!("oidc-public:{}", self.binding)),
        }
    }

    pub fn external_id(&self, subject: &str) -> String {
        format!("oidc:{}", fingerprint(&[&self.issuer, &self.client_id, subject]))
    }

    pub fn authorization_url(
        &self,
        state: &str,
        nonce: &str,
        verifier: &str,
        alias: Option<&str>,
    ) -> Url {
        let mut url = self.authorization_endpoint.clone();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
        url.query_pairs_mut().extend_pairs([
            ("client_id", self.client_id.as_str()),
            ("redirect_uri", self.redirect_uri.as_str()),
            ("response_type", "code"),
            (
                "scope",
                if matches!(self.scope, Scope::Public { .. }) { "openid email" } else { "openid" },
            ),
            ("state", state),
            ("nonce", nonce),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ]);
        if let Some(alias) = alias {
            url.query_pairs_mut().append_pair("kc_idp_hint", alias);
        }
        url
    }

    pub fn authenticate(&self, code: &str, verifier: &str, nonce: &str) -> LoginResult<String> {
        let agent = crate::webhook_transport::agent(Duration::from_secs(5));
        let mut form = form_urlencoded::Serializer::new(String::new());
        form.extend_pairs([
            ("grant_type", "authorization_code"),
            ("redirect_uri", self.redirect_uri.as_str()),
            ("code", code),
            ("code_verifier", verifier),
        ]);
        let mut request = agent
            .post(self.token_endpoint.as_str())
            .header("Content-Type", "application/x-www-form-urlencoded");
        match self.token_auth {
            TokenAuth::ClientSecretBasic => {
                let encode =
                    |s: &str| form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
                let credentials = Zeroizing::new(format!(
                    "{}:{}",
                    encode(&self.client_id),
                    encode(&self.client_secret)
                ));
                request = request.header(
                    "Authorization",
                    format!("Basic {}", STANDARD.encode(credentials.as_bytes())),
                );
            }
            TokenAuth::ClientSecretPost => {
                form.append_pair("client_id", &self.client_id)
                    .append_pair("client_secret", &self.client_secret);
            }
        }
        let form = Zeroizing::new(form.finish());
        let response = request.send(form.as_bytes()).map_err(|error| match error {
            ureq::Error::StatusCode(400 | 401 | 403) => TOKEN_REJECTED,
            _ => PROVIDER_UNAVAILABLE,
        })?;
        let token: TokenResponse = read_json(response, TOKEN_REJECTED)?;
        if token.id_token.len() > 32768
            || token.access_token.is_empty()
            || !token.access_token.is_ascii()
            || !token.token_type.eq_ignore_ascii_case("bearer")
        {
            return Err(TOKEN_REJECTED);
        }
        let header = decode_header(&token.id_token).map_err(|_| TOKEN_REJECTED)?;
        if header.alg != Algorithm::RS256
            || header.crit.is_some()
            || header.extras.get::<bool>("b64").map_err(|_| TOKEN_REJECTED)? == Some(false)
        {
            return Err(TOKEN_REJECTED);
        }
        let response =
            agent.get(self.jwks_uri.as_str()).call().map_err(|_| PROVIDER_UNAVAILABLE)?;
        let jwks: Keys = read_json(response, PROVIDER_UNAVAILABLE)?;
        let mut candidates = jwks.keys.iter().filter(|jwk| jwk.matches(header.kid.as_deref()));
        let jwk = candidates.next().ok_or(TOKEN_REJECTED)?;
        if candidates.next().is_some() {
            return Err(TOKEN_REJECTED);
        }
        let modulus = jwk.n.as_deref().ok_or(TOKEN_REJECTED)?;
        let bytes = URL_SAFE_NO_PAD.decode(modulus).map_err(|_| TOKEN_REJECTED)?;
        if bytes.len() > 1024 || bytes.len() < 256 || (bytes.len() == 256 && bytes[0] < 128) {
            return Err(TOKEN_REJECTED);
        }
        let exponent = jwk.e.as_deref().filter(|e| e.len() <= 12).ok_or(TOKEN_REJECTED)?;
        let key =
            DecodingKey::from_rsa_components(modulus, exponent).map_err(|_| TOKEN_REJECTED)?;
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_issuer(&[&self.issuer]);
        validation.set_audience(&[&self.client_id]);
        validation.set_required_spec_claims(&["iss", "aud", "exp", "sub"]);
        validation.validate_nbf = true;
        validation.leeway = 30;
        let Claims { sub, iat, nonce: actual_nonce, aud, azp, at_hash, email, email_verified } =
            decode::<Claims>(&token.id_token, &key, &validation)
                .map_err(|_| TOKEN_REJECTED)?
                .claims;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        if !valid_subject(&sub)
            || !bool::from(nonce.as_bytes().ct_eq(actual_nonce.as_bytes()))
            || !(now - 600..=now + 30).contains(&iat)
            || !single_audience(&aud, &self.client_id)
            || azp.is_some_and(|party| party != self.client_id)
            || at_hash.is_some_and(|hash| {
                hash != URL_SAFE_NO_PAD.encode(&Sha256::digest(token.access_token)[..16])
            })
        {
            return Err(TOKEN_REJECTED);
        }
        if matches!(self.scope, Scope::Public { .. })
            && !(email_verified == Some(Value::Bool(true))
                && email.as_ref().and_then(Value::as_str).is_some_and(|email| {
                    email.len() <= 320
                        && email.split_once('@').is_some_and(|(name, host)| {
                            !name.is_empty()
                                && !host.is_empty()
                                && !email.chars().any(char::is_whitespace)
                        })
                }))
        {
            return Err("oidc_email_unverified");
        }
        Ok(sub)
    }
}

fn single_audience(value: &Value, client: &str) -> bool {
    value.as_str() == Some(client) || value.as_array()
        .is_some_and(|audiences| matches!(audiences.as_slice(), [audience] if audience.as_str() == Some(client)))
}

fn read_json<T: serde::de::DeserializeOwned>(
    mut response: ureq::http::Response<ureq::Body>,
    error: &'static str,
) -> LoginResult<T> {
    if response.status() != ureq::http::StatusCode::OK {
        return Err(error);
    }
    let bytes =
        response.body_mut().with_config().limit(256 * 1024).read_to_vec().map_err(|_| error)?;
    serde_json::from_slice(&bytes).map_err(|_| error)
}

#[derive(Deserialize)]
struct TokenResponse {
    id_token: String,
    access_token: String,
    token_type: String,
}

#[derive(Deserialize)]
struct Claims {
    sub: String,
    iat: i64,
    aud: Value,
    azp: Option<String>,
    nonce: String,
    at_hash: Option<String>,
    email: Option<Value>,
    email_verified: Option<Value>,
}

#[derive(Deserialize)]
struct Keys {
    keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Jwk {
    kty: String,
    kid: Option<String>,
    alg: Option<String>,
    #[serde(rename = "use")]
    purpose: Option<String>,
    key_ops: Option<Vec<String>>,
    n: Option<String>,
    e: Option<String>,
}

impl Jwk {
    fn matches(&self, kid: Option<&str>) -> bool {
        self.kty == "RSA"
            && kid.is_none_or(|id| self.kid.as_deref() == Some(id))
            && self.alg.as_deref().is_none_or(|alg| alg == "RS256")
            && self.purpose.as_deref().is_none_or(|purpose| purpose == "sig")
            && self.key_ops.as_ref().is_none_or(|ops| ops.iter().any(|op| op == "verify"))
    }
}
