//! HTTP, one request at a time.
//!
//! The host makes exactly the request it is given and reports exactly the response
//! that came back. Everything that is a decision stays with the interpreter and the
//! broker: redirects are not followed here (each hop has to be authorized as the
//! request it is), an error status is a response rather than a failure (what a 404
//! means is the program's business), and no proxy is taken from the environment
//! (where a run's traffic goes is decided by its grants, not by ambient
//! configuration).

use std::time::Duration;

use wyrd_eval::{HttpRequest, HttpResponse};

/// How long one request may take, from connecting to the last byte of the body. A run
/// that waits on a silent server forever is a run that never reports.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The largest response body read. A text body beyond this is not something a program
/// processes as a string.
const MAX_BODY_BYTES: u64 = 64 * 1024 * 1024;

/// The agent every request of a run goes through.
pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        .user_agent(concat!("wyrd/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// Make `request` and return the response, whatever its status.
pub(crate) fn request(agent: &ureq::Agent, request: &HttpRequest) -> Result<HttpResponse, String> {
    let outcome = if request.method == "POST" {
        let mut builder = agent.post(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        builder.send(request.body.as_deref().unwrap_or_default())
    } else {
        let mut builder = agent.get(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        builder.call()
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
