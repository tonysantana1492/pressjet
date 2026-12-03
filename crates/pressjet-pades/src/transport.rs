//! How the crate reaches time-stamp authorities, OCSP responders, CRL distribution points and
//! cloud key services. The core never opens a connection itself: it is given a [`Transport`].
//! That keeps it usable in WebAssembly and in sandboxed workers, and lets a deployment decide
//! which hosts a validation may contact.

use crate::error::{Error, Result};

#[derive(Clone, Debug)]
pub struct Response {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

impl Response {
    /// The body of a 2xx response, or an error naming the status.
    pub fn into_success(self, what: &str) -> Result<Vec<u8>> {
        if (200..300).contains(&self.status) {
            Ok(self.body)
        } else {
            Err(Error::Network(format!("{what} answered HTTP {}", self.status)))
        }
    }
}

pub trait Transport: Send + Sync {
    fn post(
        &self,
        url: &str,
        content_type: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<Response>;
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Response>;
}

/// The host of an `http` or `https` URL, lowercased, without port or credentials.
pub fn url_host(url: &str) -> Option<(bool, String)> {
    let (secure, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else {
        (false, url.strip_prefix("http://")?)
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains('@') {
        return None;
    }
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed.split(']').next()?
    } else {
        authority.split(':').next()?
    };
    (!host.is_empty()).then(|| (secure, host.to_ascii_lowercase()))
}

/// Which URLs a transport may reach.
#[derive(Clone, Debug, Default)]
pub struct Destinations {
    /// Exact host names; `None` allows every host. Validation of untrusted PDFs should always
    /// set this, because their certificates choose the OCSP, CRL and issuer URLs.
    pub allowed_hosts: Option<Vec<String>>,
    pub https_only: bool,
}

impl Destinations {
    pub fn check(&self, url: &str) -> Result<()> {
        let (secure, host) = url_host(url)
            .ok_or_else(|| Error::Network("only plain http(s) URLs are allowed".into()))?;
        if self.https_only && !secure {
            return Err(Error::Network(format!("{host} must be reached over https")));
        }
        if let Some(allowed) = &self.allowed_hosts
            && !allowed.iter().any(|candidate| candidate.eq_ignore_ascii_case(&host))
        {
            return Err(Error::Network(format!("{host} is not an allowed destination")));
        }
        Ok(())
    }
}

/// A blocking HTTP transport with timeouts, a response size limit, no redirects and a
/// destination allowlist.
#[cfg(feature = "network")]
pub struct HttpTransport {
    agent: ureq::Agent,
    destinations: Destinations,
    maximum_response: u64,
}

#[cfg(feature = "network")]
impl HttpTransport {
    pub fn new(destinations: Destinations, timeout: std::time::Duration) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent(concat!("pressjet-pades/", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Self { agent, destinations, maximum_response: 16 * 1024 * 1024 }
    }

    fn read(&self, response: ureq::http::Response<ureq::Body>) -> Result<Response> {
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = response
            .into_body()
            .with_config()
            .limit(self.maximum_response)
            .read_to_vec()
            .map_err(|_| Error::Network("the response could not be read".into()))?;
        Ok(Response { status, content_type, body })
    }
}

#[cfg(feature = "network")]
impl Transport for HttpTransport {
    fn post(
        &self,
        url: &str,
        content_type: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<Response> {
        self.destinations.check(url)?;
        let mut request = self.agent.post(url).header("content-type", content_type);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request.send(body).map_err(|error| {
            Error::Network(format!("request failed: {}", redact(&error.to_string())))
        })?;
        self.read(response)
    }

    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Response> {
        self.destinations.check(url)?;
        let mut request = self.agent.get(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request.call().map_err(|error| {
            Error::Network(format!("request failed: {}", redact(&error.to_string())))
        })?;
        self.read(response)
    }
}

/// Error text from the HTTP stack may echo a URL; query strings can carry credentials.
#[cfg(feature = "network")]
fn redact(text: &str) -> String {
    text.split_whitespace()
        .map(|word| match word.find('?') {
            Some(index) if word.contains("://") => format!("{}?…", &word[..index]),
            _ => word.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_are_checked_by_exact_host_and_scheme() {
        let open = Destinations::default();
        assert!(open.check("http://ocsp.example.test/path").is_ok());
        assert!(open.check("ftp://example.test").is_err());
        assert!(open.check("http://user:pass@example.test/").is_err());
        let strict =
            Destinations { allowed_hosts: Some(vec!["tsa.example.test".into()]), https_only: true };
        assert!(strict.check("https://TSA.example.test:8443/x").is_ok());
        assert!(strict.check("http://tsa.example.test/").is_err());
        assert!(strict.check("https://tsa.example.test.evil.test/").is_err());
        assert!(strict.check("https://169.254.169.254/").is_err());
        assert_eq!(url_host("http://[::1]:80/"), Some((false, "::1".into())));
    }
}
