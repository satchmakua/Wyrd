//! The warrant: what a routine may do, derived — not declared — from the plan's own
//! signature, the limits proposed for it, and the operator's settings.
//!
//! It cannot understate what the plan does: the checker holds the plan to its signature
//! and effect row, and the broker holds the run to the grants the warrant is turned
//! into. What a person reads here is what the run is held to.

use std::fmt::Write as _;

use anyhow::{bail, Result};
use serde::Serialize;

use crate::routine::Routine;
use crate::workspace::{Config, Limits, ModelConfig};

/// What one of the library's capabilities reads and does.
#[derive(Clone, Copy, Debug)]
pub struct Tool {
    /// The capability's name in the library.
    pub name: &'static str,
    /// The repository's text it gives a plan, which anyone may have written; empty if
    /// none.
    pub reads: &'static str,
    /// Whether it changes the repository.
    pub acts: bool,
    /// What it sends text out as, where others will read it; empty if nothing.
    pub outbound: &'static str,
    /// The HTTP methods its operations use.
    pub methods: &'static [&'static str],
    /// Whether it is narrowed to the labels proposed for the plan.
    pub by_label: bool,
}

/// The library's capabilities, as data.
pub const TOOLS: &[Tool] = &[
    Tool {
        name: "Issues",
        reads: "issue titles and bodies",
        acts: false,
        outbound: "",
        methods: &["GET"],
        by_label: false,
    },
    Tool {
        name: "Filing",
        reads: "",
        acts: true,
        outbound: "new issues",
        methods: &["POST"],
        by_label: false,
    },
    Tool {
        name: "Labels",
        reads: "",
        acts: true,
        outbound: "",
        methods: &["POST", "DELETE"],
        by_label: true,
    },
    Tool {
        name: "Comments",
        reads: "",
        acts: true,
        outbound: "comments",
        methods: &["POST"],
        by_label: false,
    },
    Tool {
        name: "States",
        reads: "",
        acts: true,
        outbound: "",
        methods: &["PATCH"],
        by_label: false,
    },
    Tool {
        name: "Pulls",
        reads: "pull request titles",
        acts: false,
        outbound: "",
        methods: &["GET"],
        by_label: false,
    },
    Tool {
        name: "Releases",
        reads: "release notes",
        acts: true,
        outbound: "release notes",
        methods: &["GET", "POST"],
        by_label: false,
    },
];

/// The most acts a plan is allowed when it proposes no number.
pub const DEFAULT_WRITES: u64 = 10;

/// A capability the plan holds, and what it is held to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Holding {
    /// The plan's parameter that holds it.
    pub parameter: String,
    /// The capability.
    pub capability: String,
    /// The repository it is held to, `owner/name`.
    pub repo: String,
    /// The labels it may add or remove, for a capability that works by label.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// The most acts it allows, for a capability that acts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uses: Option<u64>,
    /// Whether it gives the plan text from the repository, which anyone may have written.
    pub reads: bool,
    /// Whether it changes the repository.
    pub acts: bool,
}

/// The model a plan holds, and its budgets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModelScope {
    /// The plan's parameter that holds it.
    pub parameter: String,
    /// The model, `provider/id`.
    pub id: String,
    /// The most calls a run may make.
    pub calls: u64,
    /// The most tokens a run may use.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// The most dollars a run may spend.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd: Option<String>,
}

/// Something a person should see before approving.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Flag {
    /// What kind of flag it is: `private-data`, `untrusted-input`, `outbound-channel`, or
    /// `unnamed-scope`.
    pub kind: &'static str,
    /// What it is about, in a sentence.
    pub detail: String,
}

/// What a routine may do.
#[derive(Clone, Debug, Serialize)]
pub struct Warrant {
    /// The warrant's schema.
    pub schema: &'static str,
    /// The plan's name.
    pub plan: String,
    /// The request the plan was written for.
    pub request: String,
    /// The repository every capability is held to, `owner/name`.
    pub repo: String,
    /// `private` or `public`, as the operator states it.
    pub visibility: String,
    /// Each capability the plan holds, and what it is held to.
    pub holds: Vec<Holding>,
    /// The model the plan holds, if any, and its budgets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelScope>,
    /// The effects the routine may perform.
    pub effects: Vec<String>,
    /// What a person should see before approving.
    pub flags: Vec<Flag>,
    /// Whether approving it takes `--accept-flows`: private data, untrusted input, and
    /// an outbound channel together, or a scope the request does not name.
    pub needs_acceptance: bool,
    /// The grants a run is given, exactly as `wyrd run` takes them.
    pub grants: Vec<String>,
    /// The credentials the host attaches, by header, authority, and variable.
    pub credentials: Vec<String>,
    /// The routine's hash.
    pub routine: String,
    /// A hash over everything above that is authority.
    pub hash: String,
}

fn tool(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

/// `https://api.github.com/x` → `api.github.com`; `http://127.0.0.1:5000` → `127.0.0.1:5000`.
#[must_use]
pub fn authority(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split('/').next().unwrap_or(rest).to_string()
}

/// The grants and credentials for a model, as `wyrd run` takes them.
#[must_use]
pub fn model_grants(model: &ModelConfig) -> (Vec<String>, String) {
    let provider = model.id.split('/').next().unwrap_or_default();
    let mut grants = vec![format!("model={}", model.id)];
    if let Some(endpoint) = &model.endpoint {
        grants.push(format!("model.endpoint={provider}={endpoint}"));
    }
    if let Some(price) = &model.price {
        grants.push(format!("model.price={}={price}", model.id));
    }
    grants.push(format!("model.calls={}", model.calls));
    if let Some(tokens) = model.tokens {
        grants.push(format!("model.tokens={tokens}"));
    }
    if let Some(usd) = &model.usd {
        grants.push(format!("model.usd={usd}"));
    }
    let host = model
        .endpoint
        .as_deref()
        .map_or_else(|| "api.anthropic.com".to_string(), authority);
    (grants, format!("x-api-key@{host}={}", model.credential))
}

/// Derive the warrant for a checked routine.
///
/// # Errors
///
/// When the plan holds what this workspace cannot scope: a `Model` with none
/// configured, or `Labels` with no label proposed.
pub fn derive(
    name: &str,
    config: &Config,
    request: &str,
    routine: &Routine,
    limits: &Limits,
) -> Result<Warrant> {
    let writes = limits
        .writes
        .unwrap_or(DEFAULT_WRITES)
        .min(config.max_writes);
    let mut holds = Vec::new();
    let mut model = None;
    for parameter in &routine.parameters {
        if parameter.capability == "Model" {
            let Some(configured) = &config.model else {
                bail!(
                    "the plan asks for a `Model`, and this workspace gives plans none: name one \
                     with `reeve init --model <provider/id> …`"
                );
            };
            model = Some((parameter.name.clone(), configured.clone()));
            continue;
        }
        let Some(tool) = tool(&parameter.capability) else {
            bail!(
                "`{}` is not one of the library's capabilities",
                parameter.capability
            );
        };
        if tool.by_label && limits.labels.is_empty() {
            bail!(
                "the plan holds `{}` and proposes no label for it: a `Labels` narrowed to no \
                 label could do nothing",
                parameter.capability
            );
        }
        holds.push(Holding {
            parameter: parameter.name.clone(),
            capability: tool.name.to_string(),
            repo: config.repo.clone(),
            labels: if tool.by_label {
                limits.labels.clone()
            } else {
                Vec::new()
            },
            uses: tool.acts.then_some(writes),
            reads: !tool.reads.is_empty(),
            acts: tool.acts,
        });
    }
    let (flags, needs_acceptance) = flags(config, request, &holds, model.as_ref().map(|(_, m)| m));
    let (grants, credentials) = grants(config, &holds, model.as_ref().map(|(_, m)| m));
    let mut warrant = Warrant {
        schema: "reeve.warrant.v0",
        plan: name.to_string(),
        request: request.trim().to_string(),
        repo: config.repo.clone(),
        visibility: config.visibility.clone(),
        holds,
        model: model.map(|(parameter, m)| ModelScope {
            parameter,
            id: m.id,
            calls: m.calls,
            tokens: m.tokens,
            usd: m.usd,
        }),
        effects: routine.effects.clone(),
        flags,
        needs_acceptance,
        grants,
        credentials,
        routine: routine.hash.clone(),
        hash: String::new(),
    };
    warrant.hash = authority_hash(&warrant);
    Ok(warrant)
}

/// The hash of what the warrant allows: everything but the request's wording, the
/// plan's name, and the hash itself.
fn authority_hash(warrant: &Warrant) -> String {
    let authority = serde_json::json!({
        "repo": warrant.repo,
        "visibility": warrant.visibility,
        "holds": warrant.holds,
        "model": warrant.model,
        "effects": warrant.effects,
        "needs_acceptance": warrant.needs_acceptance,
        "grants": warrant.grants,
        "credentials": warrant.credentials,
    });
    blake3::hash(authority.to_string().as_bytes())
        .to_hex()
        .to_string()
}

fn flags(
    config: &Config,
    request: &str,
    holds: &[Holding],
    model: Option<&ModelConfig>,
) -> (Vec<Flag>, bool) {
    let mut flags = Vec::new();
    let private = config.visibility != "public";
    if private {
        flags.push(Flag {
            kind: "private-data",
            detail: format!("{} is {}", config.repo, config.visibility),
        });
    }
    let mut untrusted = false;
    let mut outbound = false;
    for holding in holds {
        let Some(tool) = tool(&holding.capability) else {
            continue;
        };
        if !tool.reads.is_empty() {
            untrusted = true;
            flags.push(Flag {
                kind: "untrusted-input",
                detail: format!("{}, from `{}`", tool.reads, tool.name),
            });
        }
        if !tool.outbound.is_empty() {
            outbound = true;
            flags.push(Flag {
                kind: "outbound-channel",
                detail: format!("{}, by `{}`", tool.outbound, tool.name),
            });
        }
    }
    if let Some(model) = model {
        outbound = true;
        flags.push(Flag {
            kind: "outbound-channel",
            detail: format!("what it asks a model ({})", model.id),
        });
    }
    let mut unnamed = false;
    for holding in holds {
        for label in &holding.labels {
            if !request.contains(label.as_str()) {
                unnamed = true;
                flags.push(Flag {
                    kind: "unnamed-scope",
                    detail: format!(
                        "the label `{label}` is proposed, and the request does not name it"
                    ),
                });
            }
        }
    }
    (flags, (private && untrusted && outbound) || unnamed)
}

fn grants(
    config: &Config,
    holds: &[Holding],
    model: Option<&ModelConfig>,
) -> (Vec<String>, Vec<String>) {
    let api = authority(&config.api);
    let mut methods: Vec<&str> = holds
        .iter()
        .filter_map(|h| tool(&h.capability))
        .flat_map(|t| t.methods.iter().copied())
        .collect();
    methods.sort_unstable();
    methods.dedup();
    let mut grants = vec![format!("net={api}")];
    if !methods.is_empty() {
        grants.push(format!("net.methods={}", methods.join(",")));
    }
    for holding in holds {
        // Each value written so it reads back as exactly itself: a label with a comma
        // in it is one label, not two (ADR-0017).
        let value = wyrd_eval::grants::flag_value;
        grants.push(format!(
            "{}.repo={}",
            holding.capability,
            value(&holding.repo)
        ));
        for label in &holding.labels {
            grants.push(format!("{}.label={}", holding.capability, value(label)));
        }
        if let Some(uses) = holding.uses {
            grants.push(format!("{}.uses={uses}", holding.capability));
        }
    }
    let mut credentials = vec![format!("authorization@{api}={}", config.github_credential)];
    if let Some(model) = model {
        let (more, credential) = model_grants(model);
        grants.extend(more);
        credentials.push(credential);
    }
    (grants, credentials)
}

/// The warrant as a person reads it.
#[must_use]
pub fn render(warrant: &Warrant) -> String {
    let mut out = format!("warrant for \"{}\"\n", warrant.request);
    for holding in &warrant.holds {
        let mut scope = vec![holding.repo.clone()];
        scope.push(match (holding.reads, holding.acts) {
            (true, true) => "read and act".to_string(),
            (true, false) => "read".to_string(),
            _ => "act".to_string(),
        });
        if !holding.labels.is_empty() {
            scope.push(format!("labels {}", holding.labels.join(", ")));
        }
        if let Some(uses) = holding.uses {
            scope.push(format!("at most {uses}"));
        }
        let _ = writeln!(out, "  {:<9} {}", holding.capability, scope.join(" · "));
    }
    if let Some(model) = &warrant.model {
        let mut budget = vec![format!("at most {} calls", model.calls)];
        if let Some(tokens) = model.tokens {
            budget.push(format!("{tokens} tokens"));
        }
        if let Some(usd) = &model.usd {
            budget.push(format!("${usd}"));
        }
        let _ = writeln!(out, "  {:<9} {} · {}", "Model", model.id, budget.join(", "));
    }
    let _ = writeln!(out, "  {:<9} {}", "effects", warrant.effects.join(", "));
    if warrant.flags.is_empty() {
        let _ = writeln!(out, "  {:<9} none", "flags");
    } else {
        let names: Vec<String> = warrant
            .flags
            .iter()
            .map(|f| format!("{}: {}", f.kind.replace('-', " "), f.detail))
            .collect();
        let _ = writeln!(out, "  {:<9} {}", "flags", names.join("\n            + "));
    }
    if warrant.needs_acceptance {
        let _ = writeln!(
            out,
            "  approving it takes `reeve approve {} --accept-flows`",
            warrant.plan
        );
    }
    let _ = write!(
        out,
        "  routine {} · warrant {}",
        &warrant.routine[..12],
        &warrant.hash[..12]
    );
    out
}

#[cfg(test)]
mod tests {
    use super::{authority, TOOLS};

    #[test]
    fn the_table_of_tools_is_the_librarys_capabilities() {
        let mut named: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
        named.push("Model");
        assert_eq!(named, crate::routine::capabilities());
    }

    #[test]
    fn an_authority_is_a_url_without_its_scheme_or_path() {
        assert_eq!(authority("https://api.github.com"), "api.github.com");
        assert_eq!(
            authority("http://127.0.0.1:5000/v1/messages"),
            "127.0.0.1:5000"
        );
    }
}
