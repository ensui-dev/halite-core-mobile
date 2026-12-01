//! HTTP requests, through a [`Transport`]: the real one ([`Https`]: rustls with the
//! bundled Mozilla roots, HTTPS only, no redirects, bounded bodies) or the in-memory fake
//! Halite ID in tests and on the desktop.
//!
//! Requests block: the app makes them on a worker thread and hands the result to the UI.

use std::fmt;
use std::time::Duration;

/// Largest response body read, in bytes: API answers are small.
pub const MAX_BODY: u64 = 1 << 20;
/// Longest a whole request may take.
pub const TIMEOUT: Duration = Duration::from_secs(20);

/// An HTTP method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// GET.
    Get,
    /// POST.
    Post,
    /// DELETE.
    Delete,
}

/// A request.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    /// The method.
    pub method: Method,
    /// The full `https://` URL.
    pub url: String,
    /// Extra headers.
    pub headers: Vec<(String, String)>,
    /// The body, with its content type.
    pub body: Option<(String, Vec<u8>)>,
}

impl fmt::Debug for Request {
    // Bodies and headers carry codes and tokens: never in logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let url = self.url.split('?').next().unwrap_or_default();
        write!(f, "Request({:?} {url})", self.method)
    }
}

impl Request {
    /// A GET.
    #[must_use]
    pub fn get(url: impl Into<String>) -> Self {
        Self { method: Method::Get, url: url.into(), headers: Vec::new(), body: None }
    }

    /// A POST of a form.
    #[must_use]
    pub fn post_form(url: impl Into<String>, pairs: &[(&str, &str)]) -> Self {
        let body = crate::form::encode_pairs(pairs).into_bytes();
        Self {
            method: Method::Post,
            url: url.into(),
            headers: Vec::new(),
            body: Some(("application/x-www-form-urlencoded".into(), body)),
        }
    }

    /// The value of a form field in the body, decoded (for the fake server).
    #[must_use]
    pub fn form_field(&self, name: &str) -> Option<String> {
        let (_, body) = self.body.as_ref()?;
        let pairs = crate::form::parse_pairs(std::str::from_utf8(body).ok()?)?;
        pairs.into_iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }
}

/// A response.
#[derive(Clone, PartialEq, Eq)]
pub struct Response {
    /// The status code.
    pub status: u16,
    /// The headers (names in lower case).
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Response({}, {} bytes)", self.status, self.body.len())
    }
}

impl Response {
    /// A JSON response (for the fake server).
    #[must_use]
    pub fn json(status: u16, value: &serde_json::Value) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: value.to_string().into_bytes(),
        }
    }

    /// Whether the status is 2xx.
    #[must_use]
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// A header's value.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Why a request got no response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    /// No connection: offline, the name didn't resolve, or it timed out.
    Unreachable(String),
    /// The TLS handshake failed (e.g. a certificate that doesn't check out).
    Tls(String),
    /// Not an `https://` URL.
    Insecure,
    /// The body was larger than [`MAX_BODY`].
    TooLarge,
    /// Anything else.
    Other(String),
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(e) => write!(f, "can't reach the server ({e})"),
            Self::Tls(e) => write!(f, "the secure connection failed ({e})"),
            Self::Insecure => f.write_str("only secure (https) connections are allowed"),
            Self::TooLarge => f.write_str("the server's answer is too large"),
            Self::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for NetError {}

/// Sends requests.
pub trait Transport: Send + Sync {
    /// Sends `request` and returns the response, whatever its status.
    ///
    /// # Errors
    /// When there's no response; see [`NetError`].
    fn send(&self, request: &Request) -> Result<Response, NetError>;
}

/// The real transport.
pub struct Https {
    agent: ureq::Agent,
}

impl fmt::Debug for Https {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Https")
    }
}

impl Default for Https {
    fn default() -> Self {
        Self::new()
    }
}

impl Https {
    /// A transport with the limits above.
    #[must_use]
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(TIMEOUT))
            .user_agent("Halite app")
            .build()
            .new_agent();
        Self { agent }
    }
}

fn error(e: ureq::Error) -> NetError {
    match e {
        ureq::Error::RequireHttpsOnly(_) => NetError::Insecure,
        ureq::Error::BodyExceedsLimit(_) => NetError::TooLarge,
        ureq::Error::Timeout(_) => NetError::Unreachable("timed out".into()),
        ureq::Error::HostNotFound => NetError::Unreachable("unknown host".into()),
        ureq::Error::ConnectionFailed => NetError::Unreachable("connection failed".into()),
        ureq::Error::Io(e) => NetError::Unreachable(e.kind().to_string()),
        ureq::Error::Rustls(e) => NetError::Tls(e.to_string()),
        other => NetError::Other(other.to_string()),
    }
}

fn with_headers<B>(mut builder: ureq::RequestBuilder<B>, request: &Request) -> ureq::RequestBuilder<B> {
    for (k, v) in &request.headers {
        builder = builder.header(k.as_str(), v.as_str());
    }
    builder
}

impl Transport for Https {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        if !request.url.starts_with("https://") {
            return Err(NetError::Insecure);
        }
        let response = match (request.method, &request.body) {
            (Method::Get, _) => with_headers(self.agent.get(&request.url), request).call(),
            (Method::Delete, _) => with_headers(self.agent.delete(&request.url), request).call(),
            (Method::Post, Some((kind, body))) => with_headers(self.agent.post(&request.url), request)
                .header("content-type", kind.as_str())
                .send(&body[..]),
            (Method::Post, None) => with_headers(self.agent.post(&request.url), request).send_empty(),
        };
        let mut response = response.map_err(error)?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_ascii_lowercase(), v.to_str().ok()?.to_owned())))
            .collect();
        let body = response.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(error)?;
        Ok(Response { status, headers, body })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_is_refused_before_connecting() {
        assert_eq!(Https::new().send(&Request::get("http://example.net/")), Err(NetError::Insecure));
    }

    #[test]
    fn debug_output_hides_queries_and_bodies() {
        let r = Request::post_form("https://id.example/token?x=secret", &[("code", "secret")]);
        assert_eq!(format!("{r:?}"), "Request(Post https://id.example/token)");
        assert_eq!(r.form_field("code").as_deref(), Some("secret"));
    }
}
