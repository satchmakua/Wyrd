//! HTTP against a server on a loopback port — never the public internet.
//!
//! The host makes the request it is given and reports the response that came back:
//! no redirect followed, no error status turned into a failure, nothing added to the
//! request but what the transport needs.

mod common;

use std::io::Write;
use std::net::TcpListener;
use std::time::Duration;

use common::{reply, reply_bytes, sent_header, serve};
use weft_host::RealHost;
use wyrd_eval::{Host, HttpRequest, HttpResponse};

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

#[test]
fn put_patch_and_delete_are_sent_as_what_they_are() {
    let server = serve(|_| reply("200 OK", &[], "done"));
    let json = [("content-type", "application/json")];
    for (method, body) in [
        ("PUT", Some("{\"whole\":true}")),
        ("PATCH", Some("{\"part\":true}")),
        ("DELETE", None),
    ] {
        let url = format!("{}/things/7", server.base);
        let response = send(&request(method, url, &json, body)).expect("a response");
        assert_eq!(response.status, 200, "{method}");
    }
    let seen = server.requests();
    assert!(
        seen[0].starts_with("PUT /things/7 HTTP/1.1\r\n"),
        "{}",
        seen[0]
    );
    assert!(seen[0].ends_with("\r\n\r\n{\"whole\":true}"), "{}", seen[0]);
    assert!(
        seen[1].starts_with("PATCH /things/7 HTTP/1.1\r\n"),
        "{}",
        seen[1]
    );
    assert!(seen[1].ends_with("\r\n\r\n{\"part\":true}"), "{}", seen[1]);
    assert!(
        seen[2].starts_with("DELETE /things/7 HTTP/1.1\r\n"),
        "{}",
        seen[2]
    );
    assert!(
        seen[2].ends_with("\r\n\r\n"),
        "a DELETE has no body: {}",
        seen[2]
    );
    assert_eq!(
        sent_header(&seen[1], "content-type"),
        Some("application/json")
    );

    // A kind of request this host does not make is refused, not made as another kind.
    let url = format!("{}/things/7", server.base);
    let err = send(&request("TRACE", url, &[], None)).unwrap_err();
    assert_eq!(err, "this host does not make `TRACE` requests");
    assert_eq!(server.requests().len(), 3, "nothing was sent for it");
}
