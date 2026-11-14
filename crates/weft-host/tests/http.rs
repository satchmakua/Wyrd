//! HTTP against a server on a loopback port — never the public internet.
//!
//! The host makes the request it is given and reports the response that came back:
//! no redirect followed, no error status turned into a failure, nothing added to the
//! request but what the transport needs.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use weft_host::RealHost;
use wyrd_eval::{Host, HttpRequest, HttpResponse};

/// A small HTTP/1.1 server on a loopback port. It answers each request with whatever
/// `respond` returns for the request's text, and keeps what it was sent.
struct Server {
    /// `http://127.0.0.1:<port>`
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn requests(&self) -> Vec<String> {
        self.requests
            .lock()
            .expect("no test panicked holding it")
            .clone()
    }
}

fn serve(respond: impl Fn(&str) -> Vec<u8> + Send + 'static) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let base = format!("http://{}", listener.local_addr().expect("a local address"));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    // The thread ends with the test process; it holds nothing that outlives it.
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some(request) = read_request(&mut stream) else {
                continue;
            };
            let reply = respond(&request);
            seen.lock()
                .expect("no test panicked holding it")
                .push(request);
            let _ = stream.write_all(&reply);
            let _ = stream.flush();
        }
    });
    Server { base, requests }
}

/// Read one request: its head, and as much body as `Content-Length` says.
fn read_request(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let count = stream.read(&mut buffer).ok()?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..count]);
        let text = String::from_utf8_lossy(&bytes);
        if let Some(head_end) = text.find("\r\n\r\n") {
            let length = text[..head_end]
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if bytes.len() >= head_end + 4 + length {
                break;
            }
        }
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn reply_bytes(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

fn reply(status: &str, headers: &[(&str, &str)], body: &str) -> Vec<u8> {
    reply_bytes(status, headers, body.as_bytes())
}

fn request(
    method: &'static str,
    url: String,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> HttpRequest {
    HttpRequest {
        method,
        url,
        headers: headers
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect(),
        body: body.map(str::to_string),
    }
}

fn send(request: &HttpRequest) -> Result<HttpResponse, String> {
    RealHost::in_dir(env!("CARGO_TARGET_TMPDIR")).http(request)
}

/// The value of a header in a request's text.
fn sent_header<'r>(request: &'r str, name: &str) -> Option<&'r str> {
    request
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(header, _)| header.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

#[test]
fn a_get_returns_the_status_headers_and_body() {
    let server = serve(|_| reply("200 OK", &[("X-Thing", "Value")], "hello"));
    let response = send(&request(
        "GET",
        format!("{}/a?b=1", server.base),
        &[("accept", "text/plain")],
        None,
    ))
    .expect("a response");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, "hello");
    assert_eq!(
        response.header("x-thing"),
        Some("Value"),
        "names are lower-case"
    );

    let seen = server.requests();
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0].starts_with("GET /a?b=1 HTTP/1.1\r\n"),
        "{}",
        seen[0]
    );
    assert_eq!(sent_header(&seen[0], "accept"), Some("text/plain"));
    let agent = sent_header(&seen[0], "user-agent").expect("a user agent");
    assert!(agent.starts_with("wyrd/"), "{agent}");
}

#[test]
fn a_header_the_program_sets_is_the_one_sent() {
    let server = serve(|_| reply("200 OK", &[], ""));
    send(&request(
        "GET",
        format!("{}/", server.base),
        &[("user-agent", "report-bot/2")],
        None,
    ))
    .expect("a response");
    let seen = server.requests();
    assert_eq!(sent_header(&seen[0], "user-agent"), Some("report-bot/2"));
}

#[test]
fn a_post_sends_the_body() {
    let server = serve(|_| reply("201 Created", &[], "made"));
    let response = send(&request(
        "POST",
        format!("{}/submit", server.base),
        &[("content-type", "application/json")],
        Some("{\"n\":1}"),
    ))
    .expect("a response");
    assert_eq!(response.status, 201);
    assert_eq!(response.body, "made");

    let seen = server.requests();
    assert!(
        seen[0].starts_with("POST /submit HTTP/1.1\r\n"),
        "{}",
        seen[0]
    );
    assert!(seen[0].ends_with("\r\n\r\n{\"n\":1}"), "{}", seen[0]);
    assert_eq!(
        sent_header(&seen[0], "content-type"),
        Some("application/json")
    );
    assert_eq!(sent_header(&seen[0], "content-length"), Some("7"));
}

#[test]
fn an_error_status_is_a_response_not_a_failure() {
    let server = serve(|request| {
        if request.starts_with("GET /missing") {
            reply("404 Not Found", &[], "no such thing")
        } else {
            reply("500 Internal Server Error", &[], "broken")
        }
    });
    let missing = send(&request(
        "GET",
        format!("{}/missing", server.base),
        &[],
        None,
    ))
    .unwrap();
    assert_eq!(
        (missing.status, missing.body.as_str()),
        (404, "no such thing")
    );
    let broken = send(&request("GET", format!("{}/x", server.base), &[], None)).unwrap();
    assert_eq!((broken.status, broken.body.as_str()), (500, "broken"));
}

#[test]
fn a_redirect_is_reported_not_followed() {
    // Following it is a new request to wherever it points, which has to be
    // authorized as one. That is the interpreter's and the broker's to do.
    let server = serve(|_| {
        reply(
            "302 Found",
            &[("Location", "http://elsewhere.invalid/")],
            "",
        )
    });
    let response = send(&request("GET", format!("{}/start", server.base), &[], None)).unwrap();
    assert_eq!(response.status, 302);
    assert_eq!(
        response.header("location"),
        Some("http://elsewhere.invalid/")
    );
    assert_eq!(server.requests().len(), 1, "one request, and no second");
}

#[test]
fn a_body_that_is_not_text_is_an_error() {
    let server = serve(|_| reply_bytes("200 OK", &[], &[0xff, 0xfe, 0xfd]));
    let err = send(&request("GET", format!("{}/raw", server.base), &[], None)).unwrap_err();
    assert_eq!(err, "the response body is not UTF-8 text");
}

#[test]
fn no_response_is_an_error_the_program_can_handle() {
    // A port that was open a moment ago and is not now.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let address = listener.local_addr().expect("a local address");
    drop(listener);
    let err = send(&request("GET", format!("http://{address}/"), &[], None)).unwrap_err();
    assert!(err.contains("connection"), "{err}");
}

#[test]
fn https_to_a_server_that_does_not_speak_tls_is_an_error_not_a_crash() {
    // This builds and uses the TLS client without the public internet: the handshake
    // starts, meets a server answering in plain text, and fails as an error the
    // program can handle. It does not show that a real certificate verifies.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let address = listener.local_addr().expect("a local address");
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
        }
    });
    let err = send(&request("GET", format!("https://{address}/"), &[], None)).unwrap_err();
    assert!(!err.is_empty());
}

#[test]
fn a_credential_goes_to_its_own_authority_and_nowhere_else() {
    let server = serve(|_| reply("200 OK", &[], "ok"));
    let authority = server.base.trim_start_matches("http://").to_string();
    let host = |authority: &str| {
        RealHost::in_dir(env!("CARGO_TARGET_TMPDIR")).with_credentials(vec![
            weft_host::Credential::new(authority, "X-Api-Key", "s3cret-value".to_string()),
        ])
    };

    // Attached to the authority it is for, in place of any header of the same name the
    // program set.
    let program_set = request(
        "GET",
        format!("{}/v1", server.base),
        &[("x-api-key", "forged"), ("accept", "text/plain")],
        None,
    );
    host(&authority).http(&program_set).expect("a response");
    // Not attached when it is for another port of the same host, nor when its port
    // cannot exist.
    let port: u16 = authority.rsplit_once(':').unwrap().1.parse().unwrap();
    let other = if port < u16::MAX { port + 1 } else { port - 1 };
    host(&format!("127.0.0.1:{other}"))
        .http(&program_set)
        .expect("a response");
    host("127.0.0.1:99999")
        .http(&program_set)
        .expect("a response");

    let seen = server.requests();
    assert_eq!(sent_header(&seen[0], "x-api-key"), Some("s3cret-value"));
    assert_eq!(seen[0].matches("x-api-key").count(), 1, "{}", seen[0]);
    assert_eq!(sent_header(&seen[0], "accept"), Some("text/plain"));
    assert_eq!(sent_header(&seen[1], "x-api-key"), Some("forged"));
    assert_eq!(sent_header(&seen[2], "x-api-key"), Some("forged"));

    // Its debug form names the service, never the value.
    let shown = format!(
        "{:?}",
        weft_host::Credential::new("api.example.com", "x-api-key", "s3cret-value".to_string())
    );
    assert!(shown.contains("api.example.com"), "{shown}");
    assert!(!shown.contains("s3cret"), "{shown}");
}

#[test]
fn a_credential_for_one_name_is_not_sent_to_another() {
    // `localhost` and `127.0.0.1` reach the same server, but a credential is for the
    // authority named, not whatever happens to answer there.
    let server = serve(|_| reply("200 OK", &[], "ok"));
    let authority = server.base.trim_start_matches("http://").to_string();
    let mut host = RealHost::in_dir(env!("CARGO_TARGET_TMPDIR")).with_credentials(vec![
        weft_host::Credential::new(
            &authority.replace("127.0.0.1", "localhost"),
            "x-api-key",
            "v".to_string(),
        ),
    ]);
    host.http(&request("GET", format!("{}/", server.base), &[], None))
        .expect("a response");
    assert_eq!(sent_header(&server.requests()[0], "x-api-key"), None);
}

#[test]
fn a_slow_answer_is_cut_off_at_the_configured_timeout() {
    let server = serve(|_| {
        std::thread::sleep(Duration::from_millis(1500));
        reply("200 OK", &[], "late")
    });
    let mut host =
        RealHost::in_dir(env!("CARGO_TARGET_TMPDIR")).with_timeout(Duration::from_millis(300));
    let err = host
        .http(&request("GET", format!("{}/", server.base), &[], None))
        .unwrap_err();
    assert_eq!(err, "timed out");
}
