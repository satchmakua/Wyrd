//! What a run's model calls came to, and what it declassified.
//!
//! Counted where the run meets its host, so the report is of calls that were really
//! made — not ones a handler answered in a model's place — and it is there whether the
//! run finished or was stopped. The tokens are the service's own count and the money is
//! that count at the prices the operator gave (`--grant model.price=…`): an account of
//! the run, not the provider's bill (§11.1).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use wyrd_eval::{dollars, Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall, Provenance};

/// What a run's model calls used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelUse {
    /// Calls that reached the host, answered or not.
    pub calls: u64,
    /// Of those, the ones that got no answer: the service was not reached, or refused.
    pub unanswered: u64,
    /// Input tokens, as the service counted them.
    pub input_tokens: u64,
    /// Output tokens, as the service counted them.
    pub output_tokens: u64,
    /// Nanodollars, over the answered calls to models the operator gave a price for.
    pub cost_nanodollars: u64,
    /// Answered calls to a model with no price: what they cost is not in the total.
    pub unpriced: u64,
}

impl ModelUse {
    /// Whether any answered call had a price, so that there is a cost to state.
    fn priced(&self) -> u64 {
        self.calls - self.unanswered - self.unpriced
    }

    /// The use as a report's `models` object.
    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "calls": self.calls,
            "unanswered": self.unanswered,
            "input_tokens": self.input_tokens,
            "output_tokens": self.output_tokens,
            "cost_nanodollars": (self.priced() > 0).then_some(self.cost_nanodollars),
            "unpriced_calls": self.unpriced,
        })
    }

    /// The use in a line: `models: 2 calls, 61 input and 4 output tokens, $0.000082`.
    #[must_use]
    pub fn line(&self) -> String {
        let mut out = format!(
            "models: {} call{}",
            self.calls,
            if self.calls == 1 { "" } else { "s" }
        );
        if self.unanswered > 0 {
            let _ = write!(out, " ({} with no answer)", self.unanswered);
        }
        let _ = write!(
            out,
            ", {} input and {} output tokens",
            self.input_tokens, self.output_tokens
        );
        match (self.priced(), self.unpriced) {
            (0, 0) => {}
            (0, _) => out.push_str("; no price was given, so what they cost is not known"),
            (_, 0) => {
                let _ = write!(out, ", {}", dollars(self.cost_nanodollars));
            }
            (priced, _) => {
                let _ = write!(
                    out,
                    ", {} for the {priced} to a model with a price",
                    dollars(self.cost_nanodollars)
                );
            }
        }
        out
    }
}

/// What a run declassified (M32): how many values, and every label it took off one.
/// Each declassification is in the run's journal and its ledger, with its reason; this
/// is what the run's own report says of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Declassified {
    /// How many declassifications the run made.
    pub count: u64,
    /// Every label one of them took off a value, in name order.
    pub removed: std::collections::BTreeSet<String>,
}

impl Declassified {
    /// What was declassified, as a report's `declassified` object.
    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({ "count": self.count, "removed": self.removed })
    }

    /// What was declassified, in a line: `declassified: 2 values, taking off {pii}`.
    #[must_use]
    pub fn line(&self) -> String {
        let labels: Vec<&str> = self.removed.iter().map(String::as_str).collect();
        format!(
            "declassified: {} value{}, taking off {}",
            self.count,
            if self.count == 1 { "" } else { "s" },
            if labels.is_empty() {
                "no label".to_string()
            } else {
                format!("{{{}}}", labels.join(", "))
            }
        )
    }
}

/// A host that counts the model calls and the declassifications passing through it and
/// changes nothing.
pub(crate) struct Counted<H> {
    host: H,
    pub(crate) models: ModelUse,
    pub(crate) declassified: Declassified,
}

impl<H> Counted<H> {
    pub(crate) fn new(host: H) -> Self {
        Counted {
            host,
            models: ModelUse::default(),
            declassified: Declassified::default(),
        }
    }
}

impl<H: Host> Host for Counted<H> {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        self.host.fs_locate(path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        self.host.fs_resolve(path)
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        self.host.fs_read(real)
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        self.host.fs_write(real, text)
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        self.host.fs_list(real)
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        self.host.fs_exists(real)
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        self.host.http(request)
    }

    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
        let answer = self.host.model(call);
        let models = &mut self.models;
        models.calls += 1;
        match &answer {
            Ok(answer) => {
                models.input_tokens = models.input_tokens.saturating_add(answer.input_tokens);
                models.output_tokens = models.output_tokens.saturating_add(answer.output_tokens);
                match call.price {
                    Some(price) => {
                        models.cost_nanodollars = models
                            .cost_nanodollars
                            .saturating_add(price.of(answer.input_tokens, answer.output_tokens));
                    }
                    None => models.unpriced += 1,
                }
            }
            Err(_) => models.unanswered += 1,
        }
        answer
    }

    fn env(&mut self, name: &str) -> Option<String> {
        self.host.env(name)
    }

    fn now_ms(&mut self) -> i64 {
        self.host.now_ms()
    }

    fn sleep_ms(&mut self, ms: u64) {
        self.host.sleep_ms(ms);
    }

    fn tool(
        &mut self,
        name: &str,
        args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        self.host.tool(name, args, run)
    }

    fn cite(&mut self, citation: &wyrd_eval::Citation) -> Result<wyrd_eval::Evidence, String> {
        self.host.cite(citation)
    }

    fn declassify(&mut self, act: &wyrd_eval::Declassification) {
        self.declassified.count += 1;
        self.declassified
            .removed
            .extend(act.removed.iter().cloned());
        self.host.declassify(act);
    }

    fn provenance(&mut self, provenance: &Provenance) {
        self.host.provenance(provenance);
    }

    fn halted(&mut self) -> Option<String> {
        self.host.halted()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runs_model_use_reads_as_what_was_asked_and_what_it_cost() {
        let mut models = ModelUse {
            calls: 1,
            input_tokens: 31,
            output_tokens: 2,
            cost_nanodollars: 41_000,
            ..ModelUse::default()
        };
        assert_eq!(
            models.line(),
            "models: 1 call, 31 input and 2 output tokens, $0.000041"
        );
        assert_eq!(models.json()["cost_nanodollars"], 41_000);

        // A call that got no answer used nothing the service reported.
        models.calls = 3;
        models.unanswered = 1;
        models.unpriced = 1;
        models.input_tokens = 90;
        models.output_tokens = 9;
        assert_eq!(
            models.line(),
            "models: 3 calls (1 with no answer), 90 input and 9 output tokens, $0.000041 for \
             the 1 to a model with a price"
        );

        // With no price, a cost is not made up.
        let unpriced = ModelUse {
            calls: 2,
            unpriced: 2,
            input_tokens: 60,
            output_tokens: 4,
            ..ModelUse::default()
        };
        assert_eq!(
            unpriced.line(),
            "models: 2 calls, 60 input and 4 output tokens; no price was given, so what they \
             cost is not known"
        );
        assert_eq!(unpriced.json()["cost_nanodollars"], serde_json::Value::Null);
        assert_eq!(unpriced.json()["unpriced_calls"], 2);
    }
}
