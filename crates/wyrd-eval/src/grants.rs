//! What the operator grants a run (§9.4): the authority its entry point receives.
//!
//! The operator, not the program, decides what a run may touch. A grant is written
//! `kind=scope`, and nothing is granted by default:
//!
//! - `net=<host>` or `net=<host>:<port>` — HTTP to that host (any port, or that one).
//!   `net=*` grants every host, and has to be written out to mean it.
//! - `fs=<path>` — reading and writing beneath that directory (or that one file).
//! - `fs.read=<path>`, `fs.write=<path>` — one or the other.
//! - `model=<provider>/<id>` — calls to that model, by its exact id.
//! - `declassify=<label>` — taking that label off values (§11.3, M32). One label to a
//!   flag: repeat it for more.
//!
//! Two more say what the operator knows about a model they granted, and grant nothing
//! by themselves:
//!
//! - `model.price=<provider>/<id>=<in>:<out>` — what it costs, in dollars per million
//!   input and output tokens. A budget in dollars can only be held to a model that has
//!   a price.
//! - `model.endpoint=<provider>=<url>` — where that provider's calls go, in place of
//!   the provider's own endpoint: a gateway, or a server on this machine.
//!
//! And some narrow what was granted before the program holds it, the way the program
//! itself could, so that an operator can hand over a capability already cut down:
//!
//! - `net.methods=<M>,<M>` — the granted `Net` may make only these kinds of request.
//! - `net.requests=<n>` — and at most this many.
//! - `model.calls=<n>`, `model.tokens=<n>`, `model.usd=<dollars>` — budgets on the
//!   granted `Model`.
//! - `<Capability>.<parameter>=<value>` — a capability the module declares may be given
//!   only that value for that parameter (several, if the flag is repeated). A value is
//!   compared exactly, so a comma in one is refused rather than guessed at: repeat the
//!   flag for several values, or write one that holds a comma as a JSON string,
//!   `Labels.label="needs, triage"` (ADR-0017).
//! - `<Capability>.uses=<n>` — a capability the module declares may be used for at most
//!   this many operations.
//!
//! Grants of a kind accumulate. An entry point that asks for a capability no grant
//! supplies is refused before it runs ([`ungranted`]).

use std::collections::{BTreeMap, BTreeSet};

use wyrd_check::prelude;
use wyrd_syntax::ast::{Item, Module, Type};
use wyrd_syntax::Span;

use crate::host::Price;
use crate::url;

/// The network a run was granted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetGrant {
    /// Every host: `net=*`.
    Any,
    /// These hosts only, each `host` (any port) or `host:port`.
    Hosts(BTreeSet<String>),
}

/// One granted filesystem location: a directory and everything beneath it, or a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsGrant {
    /// The path as the operator wrote it.
    pub path: String,
    /// Whether it may be read.
    pub read: bool,
    /// Whether it may be written.
    pub write: bool,
}

/// Budgets the operator set on a granted `Model`: whichever were given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelBudget {
    /// The most calls.
    pub calls: Option<u64>,
    /// The most tokens.
    pub tokens: Option<u64>,
    /// The most money, in nanodollars.
    pub nanodollars: Option<u64>,
}

impl ModelBudget {
    /// Whether the operator set any budget at all.
    #[must_use]
    pub fn is_set(&self) -> bool {
        self.calls.is_some() || self.tokens.is_some() || self.nanodollars.is_some()
    }
}

/// Everything the operator granted a run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grants {
    /// The network granted, if any.
    pub net: Option<NetGrant>,
    /// The filesystem locations granted.
    pub fs: Vec<FsGrant>,
    /// The models granted, each `provider/id`.
    pub models: BTreeSet<String>,
    /// The labels the run may take off values (M32, ADR-0041): what its `Declassify`
    /// covers.
    pub declassify: BTreeSet<String>,
    /// What the operator says a model costs, by `provider/id`.
    pub prices: BTreeMap<String, Price>,
    /// Where a provider's calls go, where that is not the provider's own endpoint.
    pub endpoints: BTreeMap<String, String>,
    /// The HTTP methods the granted `Net` may use, if the operator limited them.
    pub net_methods: Option<BTreeSet<String>>,
    /// The most requests the granted `Net` may make, if the operator set a budget.
    pub net_requests: Option<u64>,
    /// The budgets the operator set on the granted `Model`.
    pub model_budget: ModelBudget,
    /// What the operator narrows a capability the module declares to: for each
    /// capability and parameter, the values it may be given, as written. What kind of
    /// value each is depends on the parameter's declared type, which the run knows.
    pub narrowed: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
    /// The most operations the operator allows a capability the module declares, by
    /// capability: `Labels.uses=3`. (`uses` is a keyword, so no parameter is named it.)
    pub uses: BTreeMap<String, u64>,
    /// The grants as written, in order, for reporting what a run ran under.
    pub written: Vec<String>,
}

/// The forms a grant can take, for error messages.
const FORMS: &str = "`net=<host>`, `net=<host>:<port>`, `net=*`, `fs=<path>`, \
                     `fs.read=<path>`, `fs.write=<path>`, `model=<provider>/<id>`, or \
                     `declassify=<label>`; or, to \
                     narrow what is granted, `net.methods=<M>,<M>`, `net.requests=<n>`, \
                     `model.calls=<n>`, `model.tokens=<n>`, `model.usd=<dollars>`, \
                     `<Capability>.<parameter>=<value>`, or `<Capability>.uses=<n>`";

/// An amount of dollars as written, to the billionth, in nanodollars.
fn nanodollars(written: &str) -> Option<u64> {
    let (whole, fraction) = written.split_once('.').unwrap_or((written, ""));
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || fraction.len() > 9 || !(fraction.is_empty() || digits(fraction)) {
        return None;
    }
    let billionths = format!("{fraction:0<9}").parse::<u64>().ok()?;
    whole
        .parse::<u64>()
        .ok()?
        .checked_mul(1_000_000_000)?
        .checked_add(billionths)
}

/// A name as a program writes one: a letter or `_`, then letters, digits, and `_`.
fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A price as written — dollars per million tokens, to the thousandth — in nanodollars
/// a token.
fn nanodollars_a_token(written: &str) -> Option<u64> {
    let (whole, fraction) = written.split_once('.').unwrap_or((written, ""));
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || fraction.len() > 3 || !(fraction.is_empty() || digits(fraction)) {
        return None;
    }
    let thousandths = format!("{fraction:0<3}").parse::<u64>().ok()?;
    whole
        .parse::<u64>()
        .ok()?
        .checked_mul(1_000)?
        .checked_add(thousandths)
}

/// The provider and the id of a model written `provider/id`.
fn model_parts(written: &str) -> Option<(&str, &str)> {
    let (provider, id) = written.split_once('/')?;
    let plain = |text: &str| !text.is_empty() && !text.chars().any(char::is_whitespace);
    (plain(provider) && plain(id) && !provider.contains('=')).then_some((provider, id))
}

/// Why `name` is not a provider a grant can name.
fn unknown_provider(name: &str) -> String {
    let known: Vec<&str> = prelude::PROVIDERS.iter().map(|p| p.name).collect();
    format!(
        "`{name}` is not a provider this toolchain speaks to (it speaks to: {})",
        known.join(", ")
    )
}

impl Grants {
    /// Parse a list of `kind=scope` grants.
    ///
    /// # Errors
    ///
    /// Returns a message naming the first grant that is not one of the known forms.
    pub fn parse<S: AsRef<str>>(specs: &[S]) -> Result<Grants, String> {
        let mut grants = Grants::default();
        for spec in specs {
            grants.add(spec.as_ref())?;
        }
        // A flag that narrows a capability the run was not granted narrows nothing,
        // and is more likely a mistake than a wish.
        if grants.net.is_none() && (grants.net_methods.is_some() || grants.net_requests.is_some()) {
            return Err(
                "`net.methods` and `net.requests` narrow a `Net`, and this run grants none: \
                 add `net=<host>`"
                    .to_string(),
            );
        }
        if grants.models.is_empty() && grants.model_budget.is_set() {
            return Err(
                "`model.calls`, `model.tokens`, and `model.usd` are budgets on a `Model`, and \
                 this run grants none: add `model=<provider>/<id>`"
                    .to_string(),
            );
        }
        Ok(grants)
    }

    /// Add one `kind=scope` grant.
    ///
    /// # Errors
    ///
    /// Returns a message saying why the grant is not one of the known forms.
    pub fn add(&mut self, spec: &str) -> Result<(), String> {
        let (kind, scope) = spec
            .split_once('=')
            .ok_or_else(|| format!("`{spec}` is not a grant: write {FORMS}"))?;
        if scope.is_empty() {
            return Err(format!("`{spec}` grants nothing: write {FORMS}"));
        }
        match kind {
            "net" => self.add_net(scope)?,
            "fs" => self.add_fs(scope, true, true),
            "fs.read" => self.add_fs(scope, true, false),
            "fs.write" => self.add_fs(scope, false, true),
            "model" => self.add_model(scope)?,
            "declassify" => self.add_declassify(scope)?,
            "model.price" => self.add_price(scope)?,
            "model.endpoint" => self.add_endpoint(scope)?,
            "net.methods" => self.add_methods(scope)?,
            "net.requests" => self.net_requests = Some(count(kind, scope)?),
            "model.calls" => self.model_budget.calls = Some(count(kind, scope)?),
            "model.tokens" => self.model_budget.tokens = Some(count(kind, scope)?),
            "model.usd" => {
                self.model_budget.nanodollars = Some(nanodollars(scope).ok_or_else(|| {
                    format!("`model.usd={scope}` is not an amount: write dollars, as `0.40`")
                })?);
            }
            _ => match kind.split_once('.') {
                // A capability the module declares, metered: at most this many of its
                // operations, whichever they are.
                Some((capability, "uses"))
                    if capability.starts_with(|c: char| c.is_ascii_uppercase())
                        && is_name(capability) =>
                {
                    self.uses
                        .insert(capability.to_string(), count(kind, scope)?);
                }
                // A capability the module declares, narrowed by one of its parameters.
                // Whether the module has one is known when the run starts.
                Some((capability, parameter))
                    if capability.starts_with(|c: char| c.is_ascii_uppercase())
                        && is_name(capability)
                        && is_name(parameter) =>
                {
                    let value = narrowing_value(kind, scope)?;
                    self.narrowed
                        .entry(capability.to_string())
                        .or_default()
                        .entry(parameter.to_string())
                        .or_default()
                        .insert(value);
                }
                _ => return Err(format!("`{kind}` is not a kind of grant: write {FORMS}")),
            },
        }
        self.written.push(spec.to_string());
        Ok(())
    }

    fn add_methods(&mut self, scope: &str) -> Result<(), String> {
        let known: Vec<&str> = prelude::HTTP_METHODS.iter().map(|(m, _)| *m).collect();
        for written in scope.split(',') {
            let method = prelude::http_method(written.trim()).ok_or_else(|| {
                format!(
                    "`net.methods={scope}`: `{}` is not a method a `Net` can use (it can use: \
                     {})",
                    written.trim(),
                    known.join(", ")
                )
            })?;
            self.net_methods
                .get_or_insert_with(BTreeSet::new)
                .insert(method.to_string());
        }
        Ok(())
    }

    fn add_model(&mut self, scope: &str) -> Result<(), String> {
        let (provider, _) = model_parts(scope).ok_or_else(|| {
            format!("`model={scope}` does not name a model: write `model=<provider>/<id>`")
        })?;
        if prelude::provider(provider).is_none() {
            return Err(format!("`model={scope}`: {}", unknown_provider(provider)));
        }
        self.models.insert(scope.to_string());
        Ok(())
    }

    /// `declassify=<label>`: one label, a name. A comma is refused, as it is in a label
    /// or a clearance: whether it parts two labels cannot be assumed of an authority.
    fn add_declassify(&mut self, scope: &str) -> Result<(), String> {
        if scope.contains(',') {
            let each: Vec<String> = scope
                .split(',')
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(|label| format!("--grant declassify={label}"))
                .collect();
            return Err(format!(
                "`declassify={scope}`: one label to a flag; repeat it for more, `{}`",
                each.join(" ")
            ));
        }
        if !is_name(scope) {
            return Err(format!(
                "`declassify={scope}` does not name a label: a label is a name, like \
                 `internal`"
            ));
        }
        self.declassify.insert(scope.to_string());
        Ok(())
    }

    fn add_price(&mut self, scope: &str) -> Result<(), String> {
        let shape = || {
            format!(
                "`model.price={scope}` is not a price: write \
                 `model.price=<provider>/<id>=<in>:<out>`, in dollars per million input and \
                 output tokens, to the thousandth"
            )
        };
        let (model, price) = scope.rsplit_once('=').ok_or_else(shape)?;
        let (input, output) = price.split_once(':').ok_or_else(shape)?;
        model_parts(model).ok_or_else(shape)?;
        let price = Price {
            input: nanodollars_a_token(input).ok_or_else(shape)?,
            output: nanodollars_a_token(output).ok_or_else(shape)?,
        };
        self.prices.insert(model.to_string(), price);
        Ok(())
    }

    fn add_endpoint(&mut self, scope: &str) -> Result<(), String> {
        let (provider, endpoint) = scope.split_once('=').ok_or_else(|| {
            format!(
                "`model.endpoint={scope}` is not an endpoint: write \
                 `model.endpoint=<provider>=<url>`"
            )
        })?;
        if prelude::provider(provider).is_none() {
            return Err(format!(
                "`model.endpoint={scope}`: {}",
                unknown_provider(provider)
            ));
        }
        let parsed = url::Url::parse(endpoint)
            .map_err(|why| format!("`model.endpoint={scope}` does not name a URL: {why}"))?;
        self.endpoints
            .insert(provider.to_string(), parsed.to_string());
        Ok(())
    }

    /// Where calls to `provider` go: where the operator said, or else the provider's
    /// own endpoint.
    #[must_use]
    pub fn model_endpoint(&self, provider: &str) -> Option<String> {
        self.endpoints
            .get(provider)
            .cloned()
            .or_else(|| prelude::provider(provider).map(|p| p.endpoint.to_string()))
    }

    fn add_net(&mut self, scope: &str) -> Result<(), String> {
        if scope == "*" {
            self.net = Some(NetGrant::Any);
            return Ok(());
        }
        let (host, port) = url::split_authority(scope)
            .map_err(|why| format!("`net={scope}` does not name a host: {why}"))?;
        let entry = match port {
            Some(port) => format!("{host}:{port}"),
            None => host,
        };
        match &mut self.net {
            Some(NetGrant::Any) => {}
            Some(NetGrant::Hosts(hosts)) => {
                hosts.insert(entry);
            }
            None => self.net = Some(NetGrant::Hosts(BTreeSet::from([entry]))),
        }
        Ok(())
    }

    fn add_fs(&mut self, path: &str, read: bool, write: bool) {
        // Two grants of one path combine: `fs.read=x` and `fs.write=x` are `fs=x`.
        if let Some(existing) = self.fs.iter_mut().find(|g| g.path == path) {
            existing.read |= read;
            existing.write |= write;
        } else {
            self.fs.push(FsGrant {
                path: path.to_string(),
                read,
                write,
            });
        }
    }

    /// Whether some grant supplies the prelude capability `capability`.
    #[must_use]
    pub fn supplies(&self, capability: &str) -> bool {
        match capability {
            "Net" => self.net.is_some(),
            "Fs" => !self.fs.is_empty(),
            "Model" => !self.models.is_empty(),
            "Declassify" => !self.declassify.is_empty(),
            _ => false,
        }
    }
}

/// The value a narrowing flag gives, as it will be compared: what follows the `=`,
/// exactly, or the text of a JSON string written there. A comma anywhere else is
/// refused (ADR-0017): whether it parts two values or belongs to one cannot be told,
/// and each reading allows something the other refuses.
fn narrowing_value(kind: &str, scope: &str) -> Result<String, String> {
    if scope.starts_with('"') {
        return serde_json::from_str::<String>(scope).map_err(|_| {
            format!(
                "`{kind}={scope}` begins with `\"` and is not a JSON string: write the value \
                 as it is, or all of it as a JSON string"
            )
        });
    }
    if !scope.contains(',') {
        return Ok(scope.to_string());
    }
    let each: Vec<String> = scope
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| format!("--grant {kind}={}", flag_value(value)))
        .collect();
    Err(format!(
        "`{kind}={scope}` holds a comma, and a narrowing's value is compared whole, so \
         whether it names one value or several cannot be told: to allow each of several, \
         repeat the flag, `{}`; for one value with a comma in it, write it as a JSON \
         string, `--grant {kind}={}`",
        each.join(" "),
        flag_value(scope)
    ))
}

/// A value as a narrowing flag writes it, so that it reads back as exactly that value:
/// as it is, or as a JSON string where it holds a comma or begins with a quote.
#[must_use]
pub fn flag_value(value: &str) -> String {
    if value.contains(',') || value.starts_with('"') {
        serde_json::Value::from(value).to_string()
    } else {
        value.to_string()
    }
}

/// A whole number a grant gives: a budget.
fn count(kind: &str, written: &str) -> Result<u64, String> {
    written
        .parse::<u64>()
        .map_err(|_| format!("`{kind}={written}` is not a whole number"))
}

/// A capability the entry point asks for that no grant supplies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ungranted {
    /// The entry-point parameter that asks for it.
    pub parameter: String,
    /// The capability's name: `Fs`, `Net`, `Model`, or `Declassify`.
    pub capability: &'static str,
    /// The kind of grant that supplies it: `fs`, `net`, `model`, or `declassify`.
    pub grant: &'static str,
    /// Where the parameter is declared.
    pub span: Span,
}

impl Ungranted {
    /// The flag that would supply it, with the scope left for the operator to decide:
    /// what a run may touch is their decision, not the program's and not the
    /// toolchain's.
    #[must_use]
    pub fn flag(&self) -> String {
        match self.grant {
            "net" => "--grant net=<host>".to_string(),
            "model" => "--grant model=<provider>/<id>".to_string(),
            "declassify" => "--grant declassify=<label>".to_string(),
            _ => format!("--grant {}=<path>", self.grant),
        }
    }
}

/// The prelude capability a type names, looking through `&` / `&mut`, unless the
/// module defines something else by that name.
pub(crate) fn prelude_capability(
    ty: &Type,
    defined: &BTreeSet<&str>,
) -> Option<&'static prelude::Capability> {
    match ty {
        Type::Named { path, .. } => {
            let name = path.dotted();
            if defined.contains(name.as_str()) {
                None
            } else {
                prelude::capability(&name)
            }
        }
        Type::Ref { inner, .. } => prelude_capability(inner, defined),
    }
}

/// The capabilities `entry` asks for, by the types of its parameters, that `grants`
/// does not supply. A run with any is refused before it starts (§9.4: default deny).
#[must_use]
pub fn ungranted(module: &Module, entry: &str, grants: &Grants) -> Vec<Ungranted> {
    let defined: BTreeSet<&str> = module.items.iter().filter_map(Item::name).collect();
    let Some(sig) = module.items.iter().find_map(|item| match item {
        Item::Fn { sig, .. } if sig.name.text == entry => Some(sig),
        _ => None,
    }) else {
        return Vec::new();
    };
    sig.params
        .iter()
        .filter_map(|param| {
            let capability = prelude_capability(param.ty.as_ref()?, &defined)?;
            (!grants.supplies(capability.name)).then(|| Ungranted {
                parameter: param.name.text.clone(),
                capability: capability.name,
                grant: capability.grant,
                span: param.span,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grants_parse_and_accumulate() {
        let grants = Grants::parse(&[
            "net=API.github.com",
            "net=localhost:8080",
            "fs.read=data",
            "fs=out",
            "fs.write=data",
        ])
        .unwrap();
        let hosts = BTreeSet::from(["api.github.com".to_string(), "localhost:8080".to_string()]);
        assert_eq!(grants.net, Some(NetGrant::Hosts(hosts)));
        assert_eq!(grants.fs.len(), 2, "two grants of `data` combine");
        assert!(grants.fs[0].read && grants.fs[0].write);
        assert_eq!(grants.written.len(), 5);
        assert!(grants.supplies("Net") && grants.supplies("Fs"));
    }

    #[test]
    fn a_model_is_granted_by_its_exact_id_with_what_the_operator_knows_of_it() {
        let grants = Grants::parse(&[
            "model=anthropic/claude-opus-5-5",
            "model=anthropic/claude-haiku-5-5",
            "model.price=anthropic/claude-opus-5-5=4:20",
            "model.price=anthropic/claude-haiku-5-5=0.25:1.125",
            "model.endpoint=anthropic=http://127.0.0.1:8080/v1/messages",
        ])
        .unwrap();
        assert!(grants.supplies("Model"));
        assert_eq!(grants.models.len(), 2);
        // Dollars per million tokens are thousands of nanodollars a token.
        assert_eq!(
            grants.prices["anthropic/claude-opus-5-5"],
            Price {
                input: 4_000,
                output: 20_000
            }
        );
        assert_eq!(
            grants.prices["anthropic/claude-haiku-5-5"],
            Price {
                input: 250,
                output: 1_125
            }
        );
        assert_eq!(
            grants.model_endpoint("anthropic").as_deref(),
            Some("http://127.0.0.1:8080/v1/messages")
        );
        // Without the operator's word, a provider's calls go to the provider.
        assert_eq!(
            Grants::default().model_endpoint("anthropic").as_deref(),
            Some("https://api.anthropic.com/v1/messages")
        );
        assert_eq!(Grants::default().model_endpoint("elsewhere"), None);
        // A price and an endpoint grant nothing by themselves.
        let only = Grants::parse(&["model.price=anthropic/claude-opus-5-5=4:20"]).unwrap();
        assert!(!only.supplies("Model"));
        assert_eq!(grants.written.len(), 5);
    }

    #[test]
    fn a_grant_can_be_narrowed_before_the_program_holds_it() {
        let grants = Grants::parse(&[
            "net=api.example",
            "net.methods=get,PATCH",
            "net.methods=Delete",
            "net.requests=20",
            "model=anthropic/claude-haiku-5-5",
            "model.calls=10",
            "model.tokens=40000",
            "model.usd=0.40",
            "Issues.repo=satchel/wyrd",
            "Issues.repo=satchel/weft",
            "Issues.number=7",
        ])
        .unwrap();
        let methods: Vec<&str> = grants
            .net_methods
            .as_ref()
            .unwrap()
            .iter()
            .map(String::as_str)
            .collect();
        assert_eq!(methods, ["DELETE", "GET", "PATCH"]);
        assert_eq!(grants.net_requests, Some(20));
        assert_eq!(
            grants.model_budget,
            ModelBudget {
                calls: Some(10),
                tokens: Some(40_000),
                nanodollars: Some(400_000_000),
            }
        );
        let issues = &grants.narrowed["Issues"];
        assert_eq!(issues["repo"].len(), 2);
        assert!(issues["number"].contains("7"));
        // A value with a comma in it, written as a JSON string, is that one value; and
        // `flag_value` writes any value so that it reads back as itself.
        let labels = Grants::parse(&["Labels.label=\"needs, triage\"", "Labels.label=bug"])
            .unwrap()
            .narrowed["Labels"]["label"]
            .clone();
        assert_eq!(
            labels.into_iter().collect::<Vec<_>>(),
            ["bug", "needs, triage"]
        );
        for value in ["bug", "needs, triage", "\"quoted\"", "a\\b", "x=y"] {
            let flag = format!("Labels.label={}", flag_value(value));
            let read = Grants::parse(&[flag.as_str()]).unwrap().narrowed["Labels"]["label"].clone();
            assert_eq!(read.into_iter().collect::<Vec<_>>(), [value], "{flag}");
        }
        // Narrowing grants nothing by itself.
        assert!(!Grants::parse(&["Issues.repo=satchel/wyrd"])
            .unwrap()
            .supplies("Net"));
        assert_eq!(grants.written.len(), 11);
    }

    #[test]
    fn a_narrowing_that_is_malformed_or_narrows_nothing_is_refused() {
        for (specs, says) in [
            (
                vec!["net=a.example", "net.methods=GET,FETCH"],
                "`FETCH` is not a method",
            ),
            (
                vec!["net=a.example", "net.requests=many"],
                "is not a whole number",
            ),
            (
                vec!["net.methods=GET"],
                "this run grants none: add `net=<host>`",
            ),
            (vec!["net.requests=5"], "this run grants none"),
            (vec!["model.tokens=100"], "add `model=<provider>/<id>`"),
            (
                vec!["model=anthropic/claude-haiku-5-5", "model.usd=cheap"],
                "is not an amount",
            ),
            (
                vec!["model=anthropic/claude-haiku-5-5", "model.usd=0.0000000001"],
                "is not an amount",
            ),
            (vec!["issues.repo=a/b"], "is not a kind of grant"),
            (vec!["Issues.=a/b"], "is not a kind of grant"),
            (vec!["Issues.repo.name=a/b"], "is not a kind of grant"),
            // A comma is refused, with the two ways to say what was meant (ADR-0017).
            (
                vec!["Labels.label=bug,question"],
                "repeat the flag, `--grant Labels.label=bug --grant Labels.label=question`",
            ),
            (
                vec!["Labels.label=bug, question"],
                "for one value with a comma in it, write it as a JSON string, \
                 `--grant Labels.label=\"bug, question\"`",
            ),
            (vec!["Labels.label=\"bug"], "is not a JSON string"),
        ] {
            let err = Grants::parse(&specs).expect_err(specs[specs.len() - 1]);
            assert!(err.contains(says), "{specs:?}: {err}");
        }
    }

    #[test]
    fn a_malformed_model_grant_says_what_one_looks_like() {
        for (spec, says) in [
            ("model=claude-opus-5-5", "<provider>/<id>"),
            ("model=/claude", "<provider>/<id>"),
            (
                "model=elsewhere/some-model",
                "not a provider this toolchain speaks to",
            ),
            ("model.price=anthropic/claude-opus-5-5", "is not a price"),
            ("model.price=anthropic/claude-opus-5-5=4", "is not a price"),
            (
                "model.price=anthropic/claude-opus-5-5=4:x",
                "is not a price",
            ),
            (
                "model.price=anthropic/claude-opus-5-5=0.0001:1",
                "to the thousandth",
            ),
            ("model.endpoint=anthropic", "<provider>=<url>"),
            (
                "model.endpoint=elsewhere=http://127.0.0.1/",
                "not a provider",
            ),
            ("model.endpoint=anthropic=not a url", "does not name a URL"),
        ] {
            let err = Grants::parse(&[spec]).expect_err(spec);
            assert!(err.contains(says), "{spec}: {err}");
        }
    }

    #[test]
    fn every_host_has_to_be_asked_for_by_name() {
        assert_eq!(Grants::parse(&["net=*"]).unwrap().net, Some(NetGrant::Any));
        assert_eq!(Grants::default().net, None, "nothing is granted by default");
        assert!(!Grants::default().supplies("Net"));
    }

    #[test]
    fn a_malformed_grant_says_what_a_grant_looks_like() {
        for spec in [
            "net",
            "net=",
            "disk=/",
            "net=a b",
            "net=user@host",
            "net=host:port",
        ] {
            let err = Grants::parse(&[spec]).expect_err(spec);
            assert!(
                err.contains(spec.split('=').next().unwrap()),
                "{spec}: {err}"
            );
        }
    }

    #[test]
    fn an_entry_point_is_refused_what_no_grant_supplies() {
        let parsed = wyrd_syntax::parse(
            "module m\nfn main(fs: Fs, net: &Net, n: Int) { 1 }\nfn other(net: Net) { 2 }",
        );
        let missing = ungranted(&parsed.module, "main", &Grants::default());
        let names: Vec<_> = missing
            .iter()
            .map(|u| (u.parameter.as_str(), u.flag()))
            .collect();
        assert_eq!(
            names,
            [
                ("fs", "--grant fs=<path>".to_string()),
                ("net", "--grant net=<host>".to_string())
            ]
        );
        let granted = Grants::parse(&["net=a.example", "fs.read=."]).unwrap();
        assert!(ungranted(&parsed.module, "main", &granted).is_empty());
    }

    #[test]
    fn a_modules_own_capability_needs_no_grant() {
        // It reaches the world only through a handler, which needs real capabilities
        // of its own, so there is nothing for the operator to grant.
        let parsed = wyrd_syntax::parse(
            "module m\ncapability Net { fn get(self, u: Str) -> Str uses { io.net } }\n\
             fn main(net: Net) { 1 }",
        );
        assert!(ungranted(&parsed.module, "main", &Grants::default()).is_empty());
    }
}
