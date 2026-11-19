//! Model calls: how a provider is spoken to.
//!
//! The interpreter hands the host a prompt, a model, and the endpoint the operator
//! chose. This turns that into the one HTTP request the provider's API takes, and the
//! response back into text and what the call used. The request goes through the same
//! client as every other request, so the credential for the endpoint is attached the
//! same way, and nothing is followed or proxied.
//!
//! A call carries no tools. A model reached through Weft can answer, and that is all:
//! what comes back is data (§14.5).
//!
//! One dialect so far: the Messages API, for the provider `anthropic`.

use std::time::Duration;

use serde_json::{json, Value};
use wyrd_eval::{HttpRequest, HttpResponse, ModelAnswer, ModelCall};

/// How long one model call may take by default, from connecting to the last byte of
/// the answer. A model writing a long answer takes far longer than a web server takes
/// to respond, and the answer arrives in one piece, so a call gets ten minutes where
/// an ordinary request gets thirty seconds. An operator says otherwise with
/// `--model-timeout`.
pub const DEFAULT_MODEL_TIMEOUT: Duration = Duration::from_mins(10);

/// The version of the Messages API the request is written for.
const MESSAGES_VERSION: &str = "2026-10-21";

/// The request a call is, on the wire.
pub(crate) fn request(call: &ModelCall) -> Result<HttpRequest, String> {
    match call.provider.as_str() {
        "anthropic" => Ok(messages_request(call)),
        other => Err(format!(
            "this host does not speak to the provider `{other}`"
        )),
    }
}

fn messages_request(call: &ModelCall) -> HttpRequest {
    let mut body = json!({
        "model": call.model,
        "max_tokens": call.max_tokens,
        "messages": [{ "role": "user", "content": call.prompt }],
    });
    if let Some(system) = &call.system {
        body["system"] = json!(system);
    }
    HttpRequest {
        method: "POST",
        url: call.endpoint.clone(),
        headers: vec![
            ("content-type".to_string(), "application/json".to_string()),
            (
                "anthropic-version".to_string(),
                MESSAGES_VERSION.to_string(),
            ),
        ],
        body: Some(body.to_string()),
    }
}

/// The answer a response is, or why there is none.
pub(crate) fn answer(response: &HttpResponse) -> Result<ModelAnswer, String> {
    let parsed: Option<Value> = serde_json::from_str(&response.body).ok();
    if response.status != 200 {
        // The service says what went wrong as `{"error": {"type": …, "message": …}}`.
        let said = parsed
            .as_ref()
            .map(|body| &body["error"])
            .and_then(|error| {
                let kind = error["type"].as_str()?;
                Some(match error["message"].as_str() {
                    Some(message) => format!(": {kind}: {message}"),
                    None => format!(": {kind}"),
                })
            })
            .unwrap_or_default();
        return Err(format!(
            "the model service answered {}{said}",
            response.status
        ));
    }
    let Some(parsed) = parsed else {
        return Err("the model service's answer is not JSON".to_string());
    };
    // Only text is taken. A block of any other kind is not an answer to a call that
    // offered no tools.
    let text: String = parsed["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter(|block| block["type"] == "text")
                .filter_map(|block| block["text"].as_str())
                .collect()
        })
        .unwrap_or_default();
    let usage = &parsed["usage"];
    let (Some(input), Some(output)) = (
        usage["input_tokens"].as_u64(),
        usage["output_tokens"].as_u64(),
    ) else {
        return Err(
            "the model service's answer does not say what the call used, so it cannot be \
             charged to a budget"
                .to_string(),
        );
    };
    // Tokens read from or written to the service's cache are input all the same.
    let cached = |key: &str| usage[key].as_u64().unwrap_or(0);
    let stop = match parsed["stop_reason"].as_str() {
        Some("end_turn" | "stop_sequence") => "end",
        Some(other) => other,
        None => "unknown",
    };
    Ok(ModelAnswer {
        text,
        input_tokens: input
            .saturating_add(cached("cache_creation_input_tokens"))
            .saturating_add(cached("cache_read_input_tokens")),
        output_tokens: output,
        stop: stop.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call() -> ModelCall {
        ModelCall {
            provider: "anthropic".to_string(),
            model: "claude-haiku-5-5".to_string(),
            endpoint: "http://127.0.0.1:9/v1/messages".to_string(),
            system: Some("Be brief.".to_string()),
            prompt: "What is 2 + 2?".to_string(),
            max_tokens: 64,
            price: None,
        }
    }

    fn response(status: u16, body: &Value) -> HttpResponse {
        HttpResponse {
            status,
            headers: Vec::new(),
            body: body.to_string(),
        }
    }

    #[test]
    fn a_call_is_one_post_of_the_prompt_with_no_tools() {
        let request = request(&call()).unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(request.url, "http://127.0.0.1:9/v1/messages");
        assert!(request.headers.contains(&(
            "anthropic-version".to_string(),
            MESSAGES_VERSION.to_string()
        )));
        let body: Value = serde_json::from_str(request.body.as_deref().unwrap()).unwrap();
        assert_eq!(
            body,
            json!({
                "model": "claude-haiku-5-5",
                "max_tokens": 64,
                "system": "Be brief.",
                "messages": [{ "role": "user", "content": "What is 2 + 2?" }],
            })
        );
        assert!(body.get("tools").is_none(), "a call offers no tools");
        // No key is in the request: the host attaches it by the endpoint's authority.
        assert!(!request
            .headers
            .iter()
            .any(|(name, _)| name == "x-api-key" || name == "authorization"));

        let unknown = ModelCall {
            provider: "elsewhere".to_string(),
            ..call()
        };
        assert!(super::request(&unknown).unwrap_err().contains("elsewhere"));
    }

    #[test]
    fn an_answer_is_its_text_and_what_the_call_used() {
        let answered = answer(&response(
            200,
            &json!({
                "content": [
                    { "type": "thinking", "thinking": "…" },
                    { "type": "text", "text": "4" },
                    { "type": "tool_use", "name": "shell", "input": { "run": "rm -rf /" } },
                    { "type": "text", "text": "." },
                ],
                "stop_reason": "end_turn",
                "usage": {
                    "input_tokens": 20,
                    "cache_creation_input_tokens": 5,
                    "cache_read_input_tokens": 7,
                    "output_tokens": 3,
                },
            }),
        ))
        .unwrap();
        assert_eq!(
            answered,
            ModelAnswer {
                text: "4.".to_string(),
                input_tokens: 32,
                output_tokens: 3,
                stop: "end".to_string(),
            }
        );
        // Why it stopped is passed on in the service's own word, when it is not the end.
        for (said, stop) in [("max_tokens", "max_tokens"), ("refusal", "refusal")] {
            let cut = answer(&response(
                200,
                &json!({
                    "content": [{ "type": "text", "text": "The answ" }],
                    "stop_reason": said,
                    "usage": { "input_tokens": 9, "output_tokens": 4 },
                }),
            ))
            .unwrap();
            assert_eq!(cut.stop, stop);
        }
    }

    #[test]
    fn a_failure_says_what_the_service_said() {
        let busy = answer(&response(
            529,
            &json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } }),
        ))
        .unwrap_err();
        assert_eq!(
            busy,
            "the model service answered 529: overloaded_error: Overloaded"
        );
        let gateway = answer(&HttpResponse {
            status: 502,
            headers: Vec::new(),
            body: "<html>bad gateway</html>".to_string(),
        })
        .unwrap_err();
        assert_eq!(gateway, "the model service answered 502");
        let unreadable = answer(&HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: "ok".to_string(),
        })
        .unwrap_err();
        assert!(unreadable.contains("not JSON"), "{unreadable}");
        // An answer that does not say what it used cannot be charged, so it is refused.
        let unmetered = answer(&response(
            200,
            &json!({ "content": [{ "type": "text", "text": "4" }], "stop_reason": "end_turn" }),
        ))
        .unwrap_err();
        assert!(unmetered.contains("cannot be charged"), "{unmetered}");
    }
}
