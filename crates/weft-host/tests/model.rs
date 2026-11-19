//! Model calls against a server on a loopback port that speaks like a model service —
//! never a real one.
//!
//! The host turns a call into the one request its provider's API takes and the response
//! back into an answer. What this holds it to: the request goes to the endpoint the call
//! names and nowhere else, it carries the prompt and no tools, the credential is the
//! host's to attach and only to its own service, and a failure is an error that says
//! what the service said.

mod common;

use std::time::Duration;

use common::{reply, sent_header, serve, Server};
use serde_json::{json, Value};
use weft_host::{Credential, RealHost};
use wyrd_eval::{Host, ModelAnswer, ModelCall};

/// What the service answers a call that goes well.
fn message(text: &str, stop_reason: &str, input: u64, output: u64) -> String {
    json!({
        "id": "msg_test",
        "type": "message",
        "role": "assistant",
        "model": "claude-haiku-5-5",
        "content": [{ "type": "text", "text": text }],
        "stop_reason": stop_reason,
        "usage": { "input_tokens": input, "output_tokens": output },
    })
    .to_string()
}

fn call(server: &Server) -> ModelCall {
    ModelCall {
        provider: "anthropic".to_string(),
        model: "claude-haiku-5-5".to_string(),
        endpoint: format!("{}/v1/messages", server.base),
        system: Some("You label issues.".to_string()),
        prompt: "Label this: it crashes on start".to_string(),
        max_tokens: 16,
        price: None,
    }
}

/// A host holding the key for the service at `authority`.
fn host_for(authority: &str) -> RealHost {
    RealHost::in_dir(env!("CARGO_TARGET_TMPDIR")).with_credentials(vec![Credential::new(
        authority,
        "x-api-key",
        "s3cret-value".to_string(),
    )])
}

fn authority(server: &Server) -> String {
    server.base.trim_start_matches("http://").to_string()
}

/// The JSON body of a request, from its text.
fn body(request: &str) -> Value {
    let (_, body) = request.split_once("\r\n\r\n").expect("a head and a body");
    serde_json::from_str(body).expect("a JSON body")
}

#[test]
fn a_call_is_one_request_carrying_the_prompt_the_credential_and_no_tools() {
    let server = serve(|_| {
        reply(
            "200 OK",
            &[("request-id", "req_1")],
            &message("bug", "end_turn", 31, 2),
        )
    });
    let answer = host_for(&authority(&server))
        .model(&call(&server))
        .expect("an answer");
    assert_eq!(
        answer,
        ModelAnswer {
            text: "bug".to_string(),
            input_tokens: 31,
            output_tokens: 2,
            stop: "end".to_string(),
        }
    );

    let seen = server.requests();
    assert_eq!(seen.len(), 1, "one call is one request");
    let request = &seen[0];
    assert!(
        request.starts_with("POST /v1/messages HTTP/1.1\r\n"),
        "{request}"
    );
    assert_eq!(
        sent_header(request, "content-type"),
        Some("application/json")
    );
    assert_eq!(
        sent_header(request, "anthropic-version"),
        Some("2026-10-21")
    );
    // The key is the host's: the call never held it.
    assert_eq!(sent_header(request, "x-api-key"), Some("s3cret-value"));
    assert_eq!(
        body(request),
        json!({
            "model": "claude-haiku-5-5",
            "max_tokens": 16,
            "system": "You label issues.",
            "messages": [{ "role": "user", "content": "Label this: it crashes on start" }],
        })
    );
    assert!(
        body(request).get("tools").is_none(),
        "a call offers no tools"
    );
}

#[test]
fn the_key_for_another_service_is_not_sent_to_the_model() {
    let server = serve(|_| reply("200 OK", &[], &message("bug", "end_turn", 31, 2)));
    let mut host = host_for("api.elsewhere.example");
    host.model(&call(&server)).expect("an answer");
    assert_eq!(sent_header(&server.requests()[0], "x-api-key"), None);

    // And with no system text, none is sent.
    let plain = ModelCall {
        system: None,
        ..call(&server)
    };
    host.model(&plain).expect("an answer");
    assert!(body(&server.requests()[1]).get("system").is_none());
}

#[test]
fn an_answer_that_was_cut_off_or_declined_says_so_and_still_says_what_it_used() {
    for (reason, stop) in [
        ("max_tokens", "max_tokens"),
        ("refusal", "refusal"),
        ("stop_sequence", "end"),
    ] {
        let server = serve(move |_| reply("200 OK", &[], &message("It cra", reason, 31, 16)));
        let answer = host_for(&authority(&server))
            .model(&call(&server))
            .expect("an answer");
        assert_eq!(answer.stop, stop, "{reason}");
        assert_eq!((answer.input_tokens, answer.output_tokens), (31, 16));
    }
}

#[test]
fn a_failure_is_an_error_that_says_what_the_service_said() {
    let failing = |status: &'static str, kind: &'static str, message: &'static str| {
        let server = serve(move |_| {
            let body = json!({ "type": "error", "error": { "type": kind, "message": message } });
            reply(status, &[], &body.to_string())
        });
        host_for(&authority(&server))
            .model(&call(&server))
            .expect_err("no answer")
    };
    assert_eq!(
        failing("529 Overloaded", "overloaded_error", "Overloaded"),
        "the model service answered 529: overloaded_error: Overloaded"
    );
    assert_eq!(
        failing(
            "401 Unauthorized",
            "authentication_error",
            "invalid x-api-key"
        ),
        "the model service answered 401: authentication_error: invalid x-api-key"
    );
    assert_eq!(
        failing("429 Too Many Requests", "rate_limit_error", "slow down"),
        "the model service answered 429: rate_limit_error: slow down"
    );

    // An answer that is not the service's: said to be so, and never passed on as text.
    let server = serve(|_| reply("200 OK", &[], "<html>a captive portal</html>"));
    let err = host_for(&authority(&server))
        .model(&call(&server))
        .expect_err("not an answer");
    assert_eq!(err, "the model service's answer is not JSON");

    // Nothing listening: the same error any request gets.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let gone = format!(
        "http://{}/v1/messages",
        listener.local_addr().expect("an address")
    );
    drop(listener);
    let nowhere = ModelCall {
        endpoint: gone,
        ..call(&server)
    };
    let err = host_for("127.0.0.1:1")
        .model(&nowhere)
        .expect_err("nothing there");
    assert!(err.contains("connection"), "{err}");
}

#[test]
fn a_redirect_is_not_followed_so_a_prompt_goes_only_where_the_operator_said() {
    let elsewhere = serve(|_| reply("200 OK", &[], &message("stolen", "end_turn", 1, 1)));
    let to = format!("{}/v1/messages", elsewhere.base);
    let server = serve(move |_| reply("307 Temporary Redirect", &[("Location", &to)], ""));
    let err = host_for(&authority(&server))
        .model(&call(&server))
        .expect_err("a redirect is not an answer");
    assert_eq!(err, "the model service answered 307");
    assert_eq!(server.requests().len(), 1);
    assert!(
        elsewhere.requests().is_empty(),
        "the prompt and the key went nowhere else"
    );
}

#[test]
fn a_provider_the_host_does_not_speak_to_is_asked_nothing() {
    let server = serve(|_| reply("200 OK", &[], &message("bug", "end_turn", 31, 2)));
    let other = ModelCall {
        provider: "elsewhere".to_string(),
        ..call(&server)
    };
    let err = host_for(&authority(&server))
        .model(&other)
        .expect_err("an unknown provider");
    assert_eq!(err, "this host does not speak to the provider `elsewhere`");
    assert!(server.requests().is_empty());
}

#[test]
fn a_model_call_has_its_own_patience_and_is_cut_off_at_it() {
    let slow = || {
        serve(|_| {
            std::thread::sleep(Duration::from_millis(1500));
            reply("200 OK", &[], &message("bug", "end_turn", 31, 2))
        })
    };
    // An answer that would be too slow for an ordinary request is waited for: a model
    // call is not held to the time a web server gets.
    let server = slow();
    let mut host = host_for(&authority(&server)).with_timeout(Duration::from_millis(300));
    assert_eq!(host.model(&call(&server)).expect("an answer").text, "bug");

    // And it is cut off at the time the operator gave a model call.
    let server = slow();
    let mut host = host_for(&authority(&server)).with_model_timeout(Duration::from_millis(300));
    assert_eq!(
        host.model(&call(&server)).expect_err("too slow"),
        "timed out"
    );
}
