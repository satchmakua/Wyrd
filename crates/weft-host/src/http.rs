//! HTTP, one request at a time.
//!
//! The host makes exactly the request it is given and reports exactly the response
//! that came back. Everything that is a decision stays with the interpreter and the
//! broker: redirects are not followed here (each hop has to be authorized as the
//! request it is), an error status is a response rather than a failure (what a 404
//! means is the program's business), and no proxy is taken from the environment
//! (where a run's traffic goes is decided by its grants, not by ambient
//! configuration).

use std::fmt;
use std::time::Duration;

use wyrd_eval::url::Url;
use wyrd_eval::{HttpRequest, HttpResponse};

/// How long one request may take by default, from connecting to the last byte of the
/// body. A run that waits on a silent server forever is a run that never reports; an
/// operator whose service answers slowly says so with `--net-timeout`.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// The largest response body read. A text body beyond this is not something a program
/// processes as a string.
const MAX_BODY_BYTES: u64 = 64 * 1024 * 1024;

/// A secret the host attaches to requests to one service, so that a program can use
/// the service without ever holding what authenticates it (§9.4). The program cannot
/// read it, the journal never records it, and it goes only to the authority it was
/// given for — never with a redirect elsewhere, and over plain HTTP only to this
/// machine.
#[derive(Clone)]
pub struct Credential {
    authority: String,
    header: String,
    value: String,
}

impl Credential {
    /// A credential sent as `header` to `authority` (`api.example.com`, or `host:port`
    /// for one port only).
    #[must_use]
    pub fn new(authority: &str, header: &str, value: String) -> Self {
        Credential {
            authority: authority.to_ascii_lowercase(),
            header: header.to_ascii_lowercase(),
            value,
        }
    }

    /// Whether a request to `url` gets this credential. An authority that names a port
    /// that cannot exist matches nothing, never every port.
    fn applies_to(&self, url: &Url) -> bool {
        let (host, port) = match self.authority.rsplit_once(':') {
            Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) => {
                match port.parse::<u16>() {
                    Ok(port) => (host, Some(port)),
                    Err(_) => return false,
                }
            }
            _ => (self.authority.as_str(), None),
        };
        let loopback = matches!(url.host.as_str(), "127.0.0.1" | "localhost" | "[::1]");
        url.host == host && port.is_none_or(|port| port == url.port) && (url.https || loopback)
    }
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credential")
            .field("authority", &self.authority)
            .field("header", &self.header)
            .field(
                "value",
                &format_args!("<{} bytes, not shown>", self.value.len()),
            )
            .finish()
    }
}

/// The agent every request of a run goes through.
pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        .user_agent(concat!("wyrd/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// The headers to send: the program's, with each credential that applies put in place
/// of any header of the same name the program set.
fn headers(request: &HttpRequest, credentials: &[Credential]) -> Vec<(String, String)> {
    let Ok(url) = Url::parse(&request.url) else {
        return request.headers.clone();
    };
    let attached: Vec<&Credential> = credentials.iter().filter(|c| c.applies_to(&url)).collect();
    let mut headers: Vec<(String, String)> = request
        .headers
        .iter()
        .filter(|(name, _)| {
            !attached
                .iter()
                .any(|c| name.eq_ignore_ascii_case(&c.header))
        })
        .cloned()
        .collect();
    headers.extend(attached.iter().map(|c| (c.header.clone(), c.value.clone())));
    headers
}

/// Make `request` and return the response, whatever its status.
pub(crate) fn request(
    agent: &ureq::Agent,
    request: &HttpRequest,
    credentials: &[Credential],
) -> Result<HttpResponse, String> {
    let headers = headers(request, credentials);
    // The method asked for is the method sent, or nothing is: a request of a kind this
    // host does not make is refused rather than made as some other kind.
    let outcome = match request.method {
        "POST" | "PUT" | "PATCH" => {
            let mut builder = match request.method {
                "PUT" => agent.put(&request.url),
                "PATCH" => agent.patch(&request.url),
                _ => agent.post(&request.url),
            };
            for (name, value) in &headers {
                builder = builder.header(name.as_str(), value.as_str());
            }
            builder.send(request.body.as_deref().unwrap_or_default())
        }
        "GET" | "DELETE" => {
            let mut builder = if request.method == "DELETE" {
                agent.delete(&request.url)
            } else {
                agent.get(&request.url)
            };
            for (name, value) in &headers {
                builder = builder.header(name.as_str(), value.as_str());
            }
            builder.call()
        }
        other => return Err(format!("this host does not make `{other}` requests")),
    };
    let mut response = outcome.map_err(|error| describe(&error))?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
            (name.as_str().to_ascii_lowercase(), value)
        })
        .collect();
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_string()
        .map_err(|error| describe(&error))?;
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

/// Why no response arrived, in fixed words where the cause is a common one.
fn describe(error: &ureq::Error) -> String {
    match error {
        ureq::Error::HostNotFound => "host not found".to_string(),
        ureq::Error::ConnectionFailed => "connection failed".to_string(),
        ureq::Error::Timeout(_) => "timed out".to_string(),
        ureq::Error::BodyExceedsLimit(limit) => {
            format!("the response body is larger than {limit} bytes")
        }
        ureq::Error::Io(io) => match io.kind() {
            std::io::ErrorKind::ConnectionRefused => "connection refused".to_string(),
            std::io::ErrorKind::ConnectionReset => "connection reset".to_string(),
            std::io::ErrorKind::InvalidData => "the response body is not UTF-8 text".to_string(),
            kind => format!("connection failed ({kind:?})"),
        },
        other => other.to_string(),
    }
}
