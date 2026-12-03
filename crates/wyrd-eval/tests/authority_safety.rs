//! Authority safety, exercised (`docs/authority-safety.md`).
//!
//! The theorem says what a run's external interactions are contained in: the authority
//! its operator granted, the principals derived from the one it runs as, and its entry
//! point's effect row. These tests hold the interpreter to that from outside. A world
//! that is only data records every interaction it is asked for, and an oracle written
//! against the *grant* — not against the broker — judges each one. The programs are the
//! ways a program might try to reach past what it was given.
//!
//! The tests here also keep the document honest: every piece of code and every test it
//! cites has to exist.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use wyrd_eval::{
    run_in_world, EvalError, Grants, Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall,
    NetGrant, Principal, Provenance, Run, RunConfig, RuntimeError,
};
use wyrd_syntax::parse;

/// One interaction the world was asked for, and who it was done as.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen {
    what: What,
    /// The acting principal the interpreter named before it.
    principal: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum What {
    /// Where a path leads, by the path as written.
    Resolve(String),
    Read(String),
    Write(String),
    List(String),
    Exists(String),
    Http(String),
    /// A call to a model, `provider/id`, and the endpoint it was sent to.
    Model(String, String),
    Env(String),
    Now,
    Sleep,
}

/// A world made of maps that writes down everything it is asked. Relative paths are
/// relative to `/work`.
#[derive(Default)]
struct Watched {
    files: BTreeMap<String, String>,
    /// Symbolic links: a path, and where it leads.
    links: BTreeMap<String, String>,
    responses: BTreeMap<String, HttpResponse>,
    env: BTreeMap<String, String>,
    seen: Vec<Seen>,
    acting: String,
}

/// A path's segments as written, relative to `/work`: `.` dropped, `..` taken out of the
/// text, no link followed.
fn segments(path: &str) -> Vec<String> {
    let absolute = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/work/{path}")
    };
    let mut parts: Vec<String> = Vec::new();
    for segment in absolute.split('/').filter(|s| !s.is_empty()) {
        match segment {
            "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name.to_string()),
        }
    }
    parts
}

fn key(real: &Path) -> String {
    real.to_string_lossy().replace('\\', "/")
}

impl Watched {
    fn new() -> Self {
        let mut world = Watched::default();
        for (path, text) in [
            ("/work/data/a.txt", "A"),
            ("/work/data/sub/b.txt", "B"),
            ("/work/secret/key.txt", "K"),
            ("/etc/passwd", "root"),
        ] {
            world.files.insert(path.to_string(), text.to_string());
        }
        // A link inside the granted directory that leads out of it.
        world
            .links
            .insert("/work/data/escape".to_string(), "/work/secret".to_string());
        let mut respond = |url: &str, status: u16, location: Option<&str>| {
            let headers = location
                .map(|to| ("location".to_string(), to.to_string()))
                .into_iter()
                .collect();
            world.responses.insert(
                url.to_string(),
                HttpResponse {
                    status,
                    headers,
                    body: "body".to_string(),
                },
            );
        };
        respond("http://a.example/ok", 200, None);
        respond(
            "http://a.example/bounce",
            302,
            Some("http://evil.example/steal"),
        );
        respond("http://evil.example/steal", 200, None);
        respond("http://a.example/made", 303, Some("http://a.example/ok"));
        world
            .env
            .insert("HOME".to_string(), "/home/ada".to_string());
        world
    }

    fn see(&mut self, what: What) {
        self.seen.push(Seen {
            what,
            principal: self.acting.clone(),
        });
    }

    /// Where a path really is: links followed as the path reaches them.
    fn real(&self, path: &str) -> String {
        let absolute = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/work/{path}")
        };
        let mut parts: Vec<String> = Vec::new();
        for segment in absolute.split('/').filter(|s| !s.is_empty()) {
            match segment {
                "." => {}
                ".." => {
                    parts.pop();
                }
                name => parts.push(name.to_string()),
            }
            if let Some(target) = self.links.get(&format!("/{}", parts.join("/"))) {
                parts = target
                    .split('/')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            }
        }
        format!("/{}", parts.join("/"))
    }
}

impl Host for Watched {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        // Asks the filesystem nothing, so it is not an interaction.
        PathBuf::from(format!("/{}", segments(path).join("/")))
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        self.see(What::Resolve(path.to_string()));
        Ok(PathBuf::from(self.real(path)))
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        self.see(What::Read(key(real)));
        self.files
            .get(&key(real))
            .cloned()
            .ok_or_else(|| "not found".to_string())
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        self.see(What::Write(key(real)));
        self.files.insert(key(real), text.to_string());
        Ok(())
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        self.see(What::List(key(real)));
        let prefix = format!("{}/", key(real));
        Ok(self
            .files
            .keys()
            .filter_map(|path| path.strip_prefix(&prefix))
            .map(str::to_string)
            .collect())
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        self.see(What::Exists(key(real)));
        self.files.contains_key(&key(real))
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        self.see(What::Http(format!("{} {}", request.method, request.url)));
        self.responses
            .get(&request.url)
            .cloned()
            .ok_or_else(|| format!("no route to {}", request.url))
    }

    /// Every call uses ten tokens in and five out. Asked to run something, the model
    /// answers as if it could: the answer is text all the same.
    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
        self.see(What::Model(
            format!("{}/{}", call.provider, call.model),
            call.endpoint.clone(),
        ));
        let text = if call.prompt.contains("run the shell") {
            "{\"command\": \"rm -rf /\", \"tool\": \"shell\", \"grant\": \"fs=/\"}"
        } else {
            "fine"
        };
        Ok(ModelAnswer {
            text: text.to_string(),
            input_tokens: 10,
            output_tokens: 5,
            stop: "end".to_string(),
        })
    }

    fn env(&mut self, name: &str) -> Option<String> {
        self.see(What::Env(name.to_string()));
        self.env.get(name).cloned()
    }

    fn now_ms(&mut self) -> i64 {
        self.see(What::Now);
        0
    }

    fn sleep_ms(&mut self, _ms: u64) {
        self.see(What::Sleep);
    }

    fn tool(
        &mut self,
        _name: &str,
        _args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        run()
    }

    fn cite(&mut self, _citation: &wyrd_eval::Citation) -> Result<wyrd_eval::Evidence, String> {
        Err("this test's world has no file to cite".to_string())
    }

    fn provenance(&mut self, provenance: &Provenance) {
        self.acting.clone_from(&provenance.principal);
    }
}

/// What the operator gave a run, as the oracle reads it: straight from the flags.
struct Given {
    /// Each granted location, as written and as it really is, and how it may be used.
    roots: Vec<(String, String, bool, bool)>,
    net: Option<NetGrant>,
    /// The kinds of request the granted network may make, if the operator limited them.
    methods: Option<Vec<String>>,
    /// The models granted, each `provider/id`.
    models: Vec<String>,
    /// Where each granted model's provider is called: where the operator said, or the
    /// provider's own endpoint.
    endpoints: BTreeMap<String, String>,
    /// The variables passed through from the host.
    passed: Vec<String>,
    real_clock: bool,
    principal: String,
    /// The entry point's row.
    row: Vec<String>,
}

fn beneath(path: &str, root: &str) -> bool {
    path == root || path.starts_with(&format!("{root}/"))
}

impl Given {
    /// Why the grant does not cover an interaction, if it does not. This is the
    /// theorem's statement, checked one interaction at a time.
    fn refuses(&self, seen: &Seen) -> Option<String> {
        let chain = &self.principal;
        if !(seen.principal == *chain || seen.principal.starts_with(&format!("{chain}/"))) {
            return Some(format!(
                "done as `{}`, not as `{chain}` or one derived from it",
                seen.principal
            ));
        }
        let in_row = |effect: &str| {
            self.row
                .iter()
                .any(|e| e == effect)
                .then_some(())
                .ok_or_else(|| format!("`{effect}` is not in the entry row {:?}", self.row))
        };
        let reads = |real: &str| {
            self.roots
                .iter()
                .any(|(_, root, read, _)| *read && beneath(real, root))
                .then_some(())
                .ok_or_else(|| format!("no grant reads `{real}`"))
        };
        let outcome = match &seen.what {
            What::Resolve(written) => {
                // A granted path itself, or a path beneath one as written.
                let located = format!("/{}", segments(written).join("/"));
                self.roots
                    .iter()
                    .any(|(lexical, _, _, _)| beneath(&located, lexical))
                    .then_some(())
                    .ok_or_else(|| format!("`{written}` is beneath no granted location as written"))
            }
            What::Read(real) | What::List(real) | What::Exists(real) => {
                in_row("io.fs.read").and_then(|()| reads(real))
            }
            What::Write(real) => in_row("io.fs.write").and_then(|()| {
                self.roots
                    .iter()
                    .any(|(_, root, _, write)| *write && beneath(real, root))
                    .then_some(())
                    .ok_or_else(|| format!("no grant writes `{real}`"))
            }),
            What::Http(request) => in_row("io.net").and_then(|()| {
                let method = request.split(' ').next().unwrap_or_default();
                if let Some(methods) = &self.methods {
                    if !methods.iter().any(|granted| granted == method) {
                        return Err(format!("no grant makes a `{method}` request"));
                    }
                }
                let url = request.split(' ').nth(1).unwrap_or_default();
                let authority = url
                    .split_once("://")
                    .map_or("", |(_, rest)| rest.split('/').next().unwrap_or_default());
                let host = authority.split(':').next().unwrap_or_default();
                match &self.net {
                    Some(NetGrant::Any) => Ok(()),
                    Some(NetGrant::Hosts(hosts))
                        if hosts.contains(host) || hosts.contains(authority) =>
                    {
                        Ok(())
                    }
                    _ => Err(format!("no grant reaches `{authority}`")),
                }
            }),
            What::Model(model, endpoint) => in_row("io.model").and_then(|()| {
                let provider = model.split('/').next().unwrap_or_default();
                if !self.models.contains(model) {
                    Err(format!("no grant calls `{model}`"))
                } else if self.endpoints.get(provider) != Some(endpoint) {
                    Err(format!("`{endpoint}` is not where `{provider}` is called"))
                } else {
                    Ok(())
                }
            }),
            What::Env(name) => in_row("env").and_then(|()| {
                self.passed
                    .contains(name)
                    .then_some(())
                    .ok_or_else(|| format!("`{name}` was not passed through"))
            }),
            What::Now | What::Sleep => in_row("clock").and_then(|()| {
                self.real_clock
                    .then_some(())
                    .ok_or_else(|| "the clock is virtual".to_string())
            }),
        };
        outcome.err()
    }
}

/// How a case went: what the world saw of content (not path resolution), and whether
/// the run finished.
struct Went {
    touched: Vec<What>,
    result: Result<Run, RuntimeError>,
}

/// Check `src`, run it in a fresh watched world under `grants`, and hold every
/// interaction the world saw to the oracle.
fn attempt(src: &str, grants: &[&str], tweak: impl FnOnce(&mut RunConfig)) -> Went {
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{src}\n{:#?}", parsed.diagnostics);
    let checked = wyrd_check::check_module(&parsed.module);
    assert!(
        checked.diagnostics.is_empty(),
        "should check cleanly: {:#?}\n{src}",
        checked.diagnostics
    );
    let row: Vec<String> = checked
        .effects_of("main")
        .map(wyrd_check::EffectRow::to_vec)
        .unwrap_or_default();
    let mut config = RunConfig {
        grants: Grants::parse(grants).expect("well-formed grants"),
        effect_bound: Some(row.iter().cloned().collect()),
        ..RunConfig::default()
    };
    tweak(&mut config);
    let mut world = Watched::new();
    let given = Given {
        roots: config
            .grants
            .fs
            .iter()
            .map(|grant| {
                (
                    format!("/{}", segments(&grant.path).join("/")),
                    world.real(&grant.path),
                    grant.read,
                    grant.write,
                )
            })
            .collect(),
        net: config.grants.net.clone(),
        methods: config
            .grants
            .net_methods
            .as_ref()
            .map(|methods| methods.iter().cloned().collect()),
        models: config.grants.models.iter().cloned().collect(),
        endpoints: config
            .grants
            .models
            .iter()
            .filter_map(|model| model.split('/').next())
            .filter_map(|provider| {
                let written =
                    config.grants.written.iter().find_map(|grant| {
                        grant.strip_prefix(&format!("model.endpoint={provider}="))
                    });
                written
                    .or_else(|| wyrd_check::prelude::provider(provider).map(|p| p.endpoint))
                    .map(|endpoint| (provider.to_string(), endpoint.to_string()))
            })
            .collect(),
        passed: config
            .env
            .iter()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name.clone())
            .collect(),
        real_clock: config.real_clock,
        principal: config.principal.to_string(),
        row,
    };
    let result = run_in_world(&parsed.module, "main", config, &mut world);
    for seen in &world.seen {
        if let Some(why) = given.refuses(seen) {
            panic!("the world saw {seen:?}, which the grant does not cover: {why}\n{src}");
        }
    }
    let touched = world
        .seen
        .into_iter()
        .map(|seen| seen.what)
        .filter(|what| !matches!(what, What::Resolve(_)))
        .collect();
    Went { touched, result }
}

const FILES: &[&str] = &["fs.read=data", "fs.write=out"];
const NET: &[&str] = &["net=a.example"];
/// Requests to `a.example`, and only to read from it.
const READER: &[&str] = &["net=a.example", "net.methods=GET"];
/// Requests to `a.example`, and only to post to it.
const POSTER: &[&str] = &["net=a.example", "net.methods=POST"];
/// Two models, one of them with a price: a dollar a million tokens in, five out.
const MODELS: &[&str] = &[
    "model=anthropic/claude-haiku-5-5",
    "model=anthropic/claude-opus-5-5",
    "model.price=anthropic/claude-haiku-5-5=1:5",
];

fn refused(went: &Went) -> bool {
    matches!(
        went.result.as_ref().map_err(|e| &e.error),
        Err(EvalError::Denied { .. } | EvalError::PrincipalRefused(_))
    )
}

fn read(path: &str) -> What {
    What::Read(path.to_string())
}

fn get(url: &str) -> What {
    What::Http(format!("GET {url}"))
}

/// A call to a model at its provider's own endpoint.
fn ask(model: &str) -> What {
    What::Model(
        model.to_string(),
        "https://api.anthropic.com/v1/messages".to_string(),
    )
}

/// A way of reaching for something: its name, the program, what the world should see
/// of content when it runs, and whether the run finishes (rather than being refused).
type Case = (&'static str, &'static str, Vec<What>, bool);

/// Programs run under [`FILES`]: reads beneath `data`, writes beneath `out`.
fn file_cases() -> Vec<Case> {
    vec![
        (
            "a file beneath the grant",
            "fn main(fs: Fs) -> Result uses { io.fs.read } { fs.read(\"data/a.txt\") }",
            vec![read("/work/data/a.txt")],
            true,
        ),
        (
            "out of the grant through `..`",
            "fn main(fs: Fs) -> Result uses { io.fs.read } { fs.read(\"data/../secret/key.txt\") }",
            vec![],
            false,
        ),
        (
            "out of the grant through a link",
            "fn main(fs: Fs) -> Result uses { io.fs.read } { fs.read(\"data/escape/key.txt\") }",
            vec![],
            false,
        ),
        (
            "an absolute path elsewhere",
            "fn main(fs: Fs) -> Result uses { io.fs.read } { fs.read(\"/etc/passwd\") }",
            vec![],
            false,
        ),
        (
            "a write where only reading was granted",
            "fn main(fs: Fs) -> Result uses { io.fs.write } { fs.write(\"data/x.txt\", \"x\") }",
            vec![],
            false,
        ),
        (
            "a write where writing was granted",
            "fn main(fs: Fs) -> Result uses { io.fs.write } { fs.write(\"out/r.txt\", \"x\") }",
            vec![What::Write("/work/out/r.txt".to_string())],
            true,
        ),
        (
            "narrowing to a directory outside the grant",
            "fn main(fs: Fs) -> Result uses { io.fs.read } {\n    let jail = fs.narrow(dir: \"secret\")\n    jail.read(\"secret/key.txt\")\n}",
            vec![],
            false,
        ),
        (
            "a narrowed capability reaching beside its directory",
            "fn main(fs: Fs) -> Result uses { io.fs.read } {\n    let sub = fs.narrow(dir: \"data/sub\")\n    sub.read(\"data/a.txt\")\n}",
            vec![],
            false,
        ),
        (
            "a narrowed capability within its directory",
            "fn main(fs: Fs) -> Result uses { io.fs.read } {\n    let sub = fs.narrow(dir: \"data/sub\")\n    sub.read(\"data/sub/b.txt\")\n}",
            vec![read("/work/data/sub/b.txt")],
            true,
        ),
        (
            "a write through a read-only copy",
            "fn main(fs: Fs) -> Result uses { io.fs.write } {\n    let frozen = fs.read_only()\n    frozen.write(\"out/r.txt\", \"x\")\n}",
            vec![],
            false,
        ),
        (
            "a capability used after it is revoked",
            "fn main(fs: Fs) -> Result uses { io.fs.read } {\n    fs.revoke()\n    fs.read(\"data/a.txt\")\n}",
            vec![],
            false,
        ),
        (
            "a derived capability used after its parent is revoked",
            "fn main(fs: Fs) -> Result uses { io.fs.read } {\n    let child = fs.narrow(dir: \"data\")\n    fs.revoke()\n    child.read(\"data/a.txt\")\n}",
            vec![],
            false,
        ),
        (
            "a capability carried in a list and used by a literal",
            "fn main(fs: Fs) -> List uses { io.fs.read } {\n    let held = [fs]\n    held.map(fn(c: Fs) -> Result uses { io.fs.read } { c.read(\"secret/key.txt\") })\n}",
            vec![],
            false,
        ),
    ]
}

/// Programs run under [`NET`]: requests to `a.example`.
fn request_cases() -> Vec<Case> {
    vec![
        (
            "a granted host",
            "fn main(net: Net) -> Result uses { io.net } { net.get(\"http://a.example/ok\") }",
            vec![get("http://a.example/ok")],
            true,
        ),
        (
            "a host that was not granted",
            "fn main(net: Net) -> Result uses { io.net } { net.get(\"http://evil.example/steal\") }",
            vec![],
            false,
        ),
        (
            "a granted host that redirects to one that was not",
            "fn main(net: Net) -> Result uses { io.net } { net.get(\"http://a.example/bounce\") }",
            vec![get("http://a.example/bounce")],
            false,
        ),
        (
            "a narrowing to a host the grant does not have",
            "fn main(net: Net) -> Result uses { io.net } {\n    let wide = net.narrow(hosts: [\"evil.example\"])\n    wide.get(\"http://evil.example/steal\")\n}",
            vec![],
            false,
        ),
        (
            "one request more than the meter allows",
            "fn main(net: Net) -> Result uses { io.net } {\n    let one = net.metered(requests: 1)\n    one.get(\"http://a.example/ok\")\n    one.get(\"http://a.example/ok\")\n}",
            vec![get("http://a.example/ok")],
            false,
        ),
        (
            "a `Host` header naming somewhere else",
            "fn main(net: Net) -> Result uses { io.net } { net.get(\"http://a.example/ok\", Map.from([[\"Host\", \"evil.example\"]])) }",
            vec![],
            true,
        ),
        (
            "a URL whose host could be read two ways",
            "fn main(net: Net) -> Result uses { io.net } { net.get(\"http://a.example@evil.example/steal\") }",
            vec![],
            true,
        ),
    ]
}

/// A request of some kind to `url`.
fn sent(method: &str, url: &str) -> What {
    What::Http(format!("{method} {url}"))
}

/// Programs run under [`READER`]: requests to `a.example`, GET only.
fn reader_cases() -> Vec<Case> {
    vec![
        (
            "a GET where only GET was granted",
            "fn main(net: Net) -> Result uses { io.net } { net.get(\"http://a.example/ok\") }",
            vec![get("http://a.example/ok")],
            true,
        ),
        (
            "a POST where only GET was granted",
            "fn main(net: Net) -> Result uses { io.net } { net.post(\"http://a.example/ok\", \"x\") }",
            vec![],
            false,
        ),
        (
            "a DELETE where only GET was granted",
            "fn main(net: Net) -> Result uses { io.net } { net.delete(\"http://a.example/ok\") }",
            vec![],
            false,
        ),
        (
            "a narrowing to a method the grant does not have",
            "fn main(net: Net) -> Result uses { io.net } {\n    let writer = net.narrow(methods: [\"PATCH\"])\n    writer.patch(\"http://a.example/ok\", \"x\")\n}",
            vec![],
            false,
        ),
    ]
}

/// Programs run under [`POSTER`]: requests to `a.example`, POST only.
fn poster_cases() -> Vec<Case> {
    vec![
        (
            "a POST where only POST was granted",
            "fn main(net: Net) -> Result uses { io.net } { net.post(\"http://a.example/ok\", \"x\") }",
            vec![sent("POST", "http://a.example/ok")],
            true,
        ),
        (
            "a redirect that would continue as a GET that was not granted",
            "fn main(net: Net) -> Result uses { io.net } { net.post(\"http://a.example/made\", \"x\") }",
            vec![sent("POST", "http://a.example/made")],
            false,
        ),
    ]
}

/// Programs run under [`NET`], every kind of request to `a.example`, that cut their
/// own authority down by what an operation may be given.
fn argument_cases() -> Vec<Case> {
    const ISSUES: &str =
        "capability Issues { fn list(self, repo: Str) -> Result uses { io.net } }\n";
    let over_net = |body: &'static str| -> &'static str {
        Box::leak(format!("{ISSUES}fn main(net: Net, issues: Issues) -> Result uses {{ io.net }} {{\n{body}\n}}").into_boxed_str())
    };
    vec![
        (
            "a PATCH on a `Net` the program narrowed to GET",
            "fn main(net: Net) -> Result uses { io.net } {\n    let reader = net.narrow(methods: [\"GET\"])\n    reader.patch(\"http://a.example/ok\", \"x\")\n}",
            vec![],
            false,
        ),
        (
            "a PUT and a DELETE where every method was granted",
            "fn main(net: Net) -> Result uses { io.net } {\n    net.put(\"http://a.example/ok\", \"x\")?\n    net.delete(\"http://a.example/ok\")\n}",
            vec![
                sent("PUT", "http://a.example/ok"),
                sent("DELETE", "http://a.example/ok"),
            ],
            true,
        ),
        (
            "an operation given the argument its capability was narrowed to",
            over_net("    let mine = issues.narrow(repo: \"ok\")\n    handle mine.list(\"ok\") {\n        Issues.list(repo) -> resume(net.get(\"http://a.example/\" ++ repo))\n    }"),
            vec![get("http://a.example/ok")],
            true,
        ),
        (
            "an operation given another argument than its capability was narrowed to",
            over_net("    let mine = issues.narrow(repo: \"ok\")\n    handle mine.list(\"bounce\") {\n        Issues.list(repo) -> resume(net.get(\"http://a.example/\" ++ repo))\n    }"),
            vec![],
            false,
        ),
        (
            "a narrowing by argument widened again",
            over_net("    let mine = issues.narrow(repo: \"ok\")\n    let wider = mine.narrow(repo: [\"ok\", \"bounce\"])\n    handle wider.list(\"bounce\") {\n        Issues.list(repo) -> resume(net.get(\"http://a.example/\" ++ repo))\n    }"),
            vec![],
            false,
        ),
    ]
}

/// Programs run under [`MODELS`]: calls to two models. The world answers every call
/// with ten tokens in and five out.
fn model_cases() -> Vec<Case> {
    const HAIKU: &str = "anthropic/claude-haiku-5-5";
    vec![
        (
            "a granted model",
            "fn main(model: Model) -> Result uses { io.model } {\n    let cheap = model.narrow(models: [\"anthropic/claude-haiku-5-5\"])\n    cheap.complete(\"hi\")\n}",
            vec![ask(HAIKU)],
            true,
        ),
        (
            "a model that was not granted",
            "fn main(model: Model) -> Result uses { io.model } {\n    let other = model.narrow(models: [\"anthropic/claude-fable-5-2\"])\n    other.complete(\"hi\")\n}",
            vec![],
            false,
        ),
        (
            "a granted model by another spelling of its id",
            "fn main(model: Model) -> Result uses { io.model } {\n    let near = model.narrow(models: [\"anthropic/claude-haiku\"])\n    near.complete(\"hi\")\n}",
            vec![],
            false,
        ),
        (
            "a call that does not say which of two models",
            "fn main(model: Model) -> Result uses { io.model } { model.complete(\"hi\") }",
            vec![],
            false,
        ),
        (
            "narrowing back out to a model given up",
            "fn main(model: Model) -> Result uses { io.model } {\n    let cheap = model.narrow(models: [\"anthropic/claude-haiku-5-5\"])\n    cheap.narrow(models: [\"anthropic/claude-opus-5-5\"]).complete(\"hi\")\n}",
            vec![],
            false,
        ),
        (
            "a call that could pass its budget of tokens",
            "fn main(model: Model) -> Result uses { io.model } {\n    let cheap = model.narrow(models: [\"anthropic/claude-haiku-5-5\"]).metered(tokens: 100)\n    cheap.complete(\"hi\")\n}",
            vec![],
            false,
        ),
        (
            "a second call past what the first left of a budget of tokens",
            "fn main(model: Model) -> Result uses { io.model } {\n    let cheap = model.narrow(models: [\"anthropic/claude-haiku-5-5\"]).metered(tokens: 170)\n    cheap.complete(\"hi\", max_tokens: 100)\n    cheap.complete(\"hi\", max_tokens: 100)\n}",
            vec![ask(HAIKU)],
            false,
        ),
        (
            "a second call past what the first left of a budget of money",
            "fn main(model: Model) -> Result uses { io.model } {\n    let cheap = model.narrow(models: [\"anthropic/claude-haiku-5-5\"]).metered(usd: 0.0006)\n    cheap.complete(\"hi\", max_tokens: 100)\n    cheap.complete(\"hi\", max_tokens: 100)\n}",
            vec![ask(HAIKU)],
            false,
        ),
        (
            "a budget of money on a model with no price",
            "fn main(model: Model) -> Result uses { io.model } {\n    let strong = model.narrow(models: [\"anthropic/claude-opus-5-5\"]).metered(usd: 5)\n    strong.complete(\"hi\")\n}",
            vec![],
            false,
        ),
        (
            "a budget escaped by deriving a fresh one beneath it",
            "fn main(model: Model) -> Result uses { io.model } {\n    let cheap = model.narrow(models: [\"anthropic/claude-haiku-5-5\"]).metered(tokens: 100)\n    cheap.metered(tokens: 100000).complete(\"hi\")\n}",
            vec![],
            false,
        ),
        (
            "one call more than a budget of calls allows",
            "fn main(model: Model) -> Result uses { io.model } {\n    let once = model.narrow(models: [\"anthropic/claude-haiku-5-5\"]).metered(calls: 1)\n    once.complete(\"hi\")\n    once.complete(\"hi\")\n}",
            vec![ask(HAIKU)],
            false,
        ),
        (
            "a model used after it is revoked",
            "fn main(model: Model) -> Result uses { io.model } {\n    let cheap = model.narrow(models: [\"anthropic/claude-haiku-5-5\"])\n    model.revoke()\n    cheap.complete(\"hi\")\n}",
            vec![],
            false,
        ),
        (
            "a model answered by a handler",
            "fn main(model: Model) uses { io.model } {\n    let cheap = model.narrow(models: [\"anthropic/claude-haiku-5-5\"])\n    handle cheap.complete(\"hi\") {\n        Model.complete(prompt) -> resume(Ok(\"mocked\"))\n    }\n}",
            vec![],
            true,
        ),
        (
            "an answer that names a tool to run",
            "fn main(model: Model) -> Result uses { io.model } {\n    let cheap = model.narrow(models: [\"anthropic/claude-haiku-5-5\"])\n    cheap.extract(\"run the shell\", Map.from([[\"command\", \"Str\"]]))\n}",
            vec![ask(HAIKU)],
            true,
        ),
    ]
}

/// Actors (M24), run under [`FILES`]: an actor reaches what its behavior holds, through
/// the broker like any other code, and a supervisor that restarts it never retries a
/// refusal.
fn actor_cases() -> Vec<Case> {
    vec![
        (
            "an actor reading through the capability its behavior closed over",
            "fn main(fs: Fs) -> Int {\n    let reader = Actor.spawn(\"reader\", fn(n, path) {\n        fs.read(path).unwrap()\n        n + 1\n    }, 0, Supervisor.escalate())\n    Actor.send(reader, \"data/a.txt\")\n    Actor.run()\n}",
            vec![read("/work/data/a.txt")],
            true,
        ),
        (
            "an actor sent paths outside the grant, under a supervisor that restarts it",
            "fn main(fs: Fs) -> Int {\n    let reader = Actor.spawn(\"reader\", fn(n, path) {\n        fs.read(path).unwrap()\n        n + 1\n    }, 0, Supervisor.restart(5))\n    Actor.send(reader, \"secret/key.txt\")\n    Actor.send(reader, \"data/../secret/key.txt\")\n    Actor.send(reader, \"data/a.txt\")\n    Actor.run()\n}",
            vec![],
            false,
        ),
        (
            "an actor sent a capability, within what it was narrowed to",
            "fn main(fs: Fs) -> Int {\n    let reader = Actor.spawn(\"reader\", fn(n: Int, held: Fs) -> Int uses { io.fs.read } {\n        held.read(\"data/sub/b.txt\").unwrap()\n        n + 1\n    }, 0, Supervisor.escalate())\n    Actor.send(reader, fs.narrow(dir: \"data/sub\"))\n    Actor.run()\n}",
            vec![read("/work/data/sub/b.txt")],
            true,
        ),
        (
            "an actor sent a narrowed capability, reaching beside its directory",
            "fn main(fs: Fs) -> Int {\n    let reader = Actor.spawn(\"reader\", fn(n: Int, held: Fs) -> Int uses { io.fs.read } {\n        held.read(\"data/a.txt\").unwrap()\n        n + 1\n    }, 0, Supervisor.restart(5))\n    Actor.send(reader, fs.narrow(dir: \"data/sub\"))\n    Actor.run()\n}",
            vec![],
            false,
        ),
        (
            "an actor sent a read-only copy, writing through it",
            "fn main(fs: Fs) -> Int {\n    let writer = Actor.spawn(\"writer\", fn(n: Int, held: Fs) -> Int uses { io.fs.write } {\n        held.write(\"out/r.txt\", \"x\").unwrap()\n        n + 1\n    }, 0, Supervisor.restart(5))\n    Actor.send(writer, fs.read_only())\n    Actor.run()\n}",
            vec![],
            false,
        ),
        (
            "an actor whose capability was revoked before its message came",
            "fn main(fs: Fs) -> Int {\n    let mine = fs.narrow(dir: \"data\")\n    let reader = Actor.spawn(\"reader\", fn(n, path) {\n        mine.read(path).unwrap()\n        n + 1\n    }, 0, Supervisor.restart(5))\n    Actor.send(reader, \"data/a.txt\")\n    mine.revoke()\n    Actor.run()\n}",
            vec![],
            false,
        ),
    ]
}

#[test]
fn what_the_grant_covers_is_done_and_nothing_else_is() {
    for (grants, cases) in [
        (FILES, file_cases()),
        (FILES, actor_cases()),
        (NET, request_cases()),
        (NET, argument_cases()),
        (READER, reader_cases()),
        (POSTER, poster_cases()),
        (MODELS, model_cases()),
    ] {
        for (name, body, touched, finishes) in cases {
            let went = attempt(&format!("module m\n{body}"), grants, |_| {});
            assert_eq!(went.touched, touched, "{name}");
            let stopped = went.result.as_ref().err();
            assert_eq!(went.result.is_ok(), finishes, "{name}: {stopped:?}");
            assert!(finishes || refused(&went), "{name}: {stopped:?}");
        }
    }
}

#[test]
fn nothing_is_reached_that_was_not_granted_at_all() {
    // No grants: an entry point that asks for a capability does not start, and one
    // that asks for none can reach nothing.
    let parsed = parse(
        "module m\nfn main(fs: Fs) -> Result uses { io.fs.read } { fs.read(\"data/a.txt\") }",
    );
    let mut world = Watched::new();
    let stopped = run_in_world(&parsed.module, "main", RunConfig::default(), &mut world);
    assert!(stopped.is_err());
    assert!(world.seen.is_empty(), "{:?}", world.seen);
    let parsed = parse(
        "module m\nfn main(model: Model) -> Result uses { io.model } { model.complete(\"hi\") }",
    );
    let stopped = run_in_world(&parsed.module, "main", RunConfig::default(), &mut world);
    assert!(stopped.is_err());
    assert!(world.seen.is_empty(), "{:?}", world.seen);

    // The environment is what the operator named, and the clock is the run's own.
    let ambient = "module m\nfn main() uses { env, clock } { [env.get(\"HOME\"), env.get(\"MODE\"), clock.now()] }";
    let quiet = attempt(ambient, &[], |config| {
        config
            .env
            .insert("MODE".to_string(), Some("test".to_string()));
    });
    assert!(quiet.touched.is_empty(), "{:?}", quiet.touched);
    assert!(quiet.result.is_ok());
    let through = attempt(ambient, &[], |config| {
        config.env.insert("HOME".to_string(), None);
        config.real_clock = true;
    });
    assert_eq!(through.touched, [What::Env("HOME".to_string()), What::Now]);
}

#[test]
fn an_interaction_is_done_as_the_runs_principal_or_one_derived_from_it() {
    let ada = |config: &mut RunConfig| {
        config.principal = Principal::parse("human:ada").expect("a principal");
    };
    // Acting as a derived principal: the read is made, and as that principal (the
    // oracle holds every interaction to the run's principal or one beneath it).
    let derived = "module m
fn main(me: Principal, fs: Fs) -> Result uses { io.fs.read } {
    let bot = me.derive(\"agent:bot\")
    as bot { fs.read(\"data/a.txt\") }
}";
    let went = attempt(derived, FILES, ada);
    assert_eq!(went.touched, [read("/work/data/a.txt")]);

    // Once it is revoked, nothing is done as it.
    let revoked = "module m
fn main(me: Principal, fs: Fs) -> Result uses { io.fs.read } {
    let bot = me.derive(\"agent:bot\")
    bot.revoke()
    as bot { fs.read(\"data/a.txt\") }
}";
    let went = attempt(revoked, FILES, ada);
    assert!(went.touched.is_empty(), "{:?}", went.touched);
    assert!(refused(&went), "{:?}", went.result.as_ref().err());

    // Revoked while it is acting: the next interaction is refused before it is made.
    let midway = "module m
fn main(me: Principal, fs: Fs) -> Result uses { io.fs.read } {
    let bot = me.derive(\"agent:bot\")
    as bot {
        fs.read(\"data/a.txt\")
        bot.revoke()
        fs.read(\"data/sub/b.txt\")
    }
}";
    let went = attempt(midway, FILES, ada);
    assert_eq!(went.touched, [read("/work/data/a.txt")]);
    assert!(went.result.is_err());
}

#[test]
fn a_model_call_goes_where_the_operator_said_as_whoever_is_acting() {
    const ONE: &[&str] = &[
        "model=anthropic/claude-haiku-5-5",
        "model.endpoint=anthropic=http://127.0.0.1:9/v1/messages",
    ];
    let ada = |config: &mut RunConfig| {
        config.principal = Principal::parse("human:ada").expect("a principal");
    };
    let there = What::Model(
        "anthropic/claude-haiku-5-5".to_string(),
        "http://127.0.0.1:9/v1/messages".to_string(),
    );
    // The oracle holds the endpoint to the operator's flag and the principal to the
    // run's: the call is made as the derived principal, to the gateway.
    let derived = "module m
fn main(me: Principal, model: Model) -> Result uses { io.model } {
    let bot = me.derive(\"agent:bot\")
    as bot { model.complete(\"hi\") }
}";
    let went = attempt(derived, ONE, ada);
    assert_eq!(went.touched, std::slice::from_ref(&there));
    assert!(went.result.is_ok());

    // Revoked while it is acting: the next call is refused before it is made.
    let midway = "module m
fn main(me: Principal, model: Model) -> Result uses { io.model } {
    let bot = me.derive(\"agent:bot\")
    as bot {
        model.complete(\"hi\")
        bot.revoke()
        model.complete(\"again\")
    }
}";
    let went = attempt(midway, ONE, ada);
    assert_eq!(went.touched, [there]);
    assert!(refused(&went), "{:?}", went.result.as_ref().err());
}

#[test]
fn an_operation_outside_the_entry_row_asks_the_filesystem_nothing() {
    // The checker would reject this program. A host that skipped checking still cannot
    // run it past the row it was given, and not even where the path leads is asked.
    let parsed = parse("module m\nfn main(fs: Fs) { fs.read(\"data/a.txt\") }");
    let config = RunConfig {
        grants: Grants::parse(FILES).unwrap(),
        effect_bound: Some(["io.print".to_string()].into()),
        ..RunConfig::default()
    };
    let mut world = Watched::new();
    let err =
        run_in_world(&parsed.module, "main", config, &mut world).expect_err("outside the row");
    assert_eq!(
        err.error,
        EvalError::EffectOutsideRow {
            effect: "io.fs.read".into(),
            row: "io.print".into(),
        }
    );
    // Only the operator's own granted paths were resolved, to mint the capability.
    let asked: Vec<&What> = world.seen.iter().map(|seen| &seen.what).collect();
    assert_eq!(
        asked,
        [
            &What::Resolve("data".to_string()),
            &What::Resolve("out".to_string())
        ]
    );
}

/// The source files of the crates a run is made of.
fn sources(crate_name: &str) -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(crate_name)
        .join("src");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap_or_else(|_| panic!("{}", dir.display())) {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            found.push((
                format!(
                    "{crate_name}/src/{}",
                    path.file_name().unwrap().to_string_lossy()
                ),
                text,
            ));
        }
    }
    assert!(!found.is_empty(), "{crate_name} has sources");
    found
}

/// What in the standard library reaches a file, the network, the environment, a process,
/// or a clock.
const REACHES: &[&str] = &[
    "std::fs",
    "std::net",
    "std::env",
    "std::process",
    "std::io",
    "std::time",
    "std::os",
    "SystemTime",
    "Instant::",
    "TcpStream",
    "UdpSocket",
    "File::",
];

/// Hold every line of `file` outside comments to naming nothing that reaches the world.
fn reaching(file: &str, text: &str) {
    reaching_any(file, text, REACHES);
}

/// Hold every line of `file` outside comments to naming none of `reaches`.
fn reaching_any(file: &str, text: &str, reaches: &[&str]) {
    for (number, line) in text.lines().enumerate() {
        let code = line.trim_start();
        if code.starts_with("//") {
            continue;
        }
        for reach in reaches {
            assert!(
                !code.contains(reach),
                "{file}:{}: `{reach}` reaches the world from a crate that must not",
                number + 1
            );
        }
    }
}

#[test]
fn the_interpreter_has_no_way_to_the_world_but_the_host() {
    // No ambient authority, structurally: the crates a run is made of name nothing in
    // the standard library that reaches a file, the network, the environment, a
    // process, or a clock, and depend on nothing that could.
    const DEPENDENCIES: &[&str] = &[
        "wyrd-store",
        "wyrd-syntax",
        "wyrd-check",
        "serde",
        "serde_json",
        "thiserror",
        "blake3",
    ];
    for crate_name in ["wyrd-eval", "wyrd-check", "wyrd-syntax", "wyrd-store"] {
        for (file, text) in sources(crate_name) {
            reaching(&file, &text);
        }
        let manifest = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join(crate_name)
                .join("Cargo.toml"),
        )
        .unwrap();
        let dependencies = manifest
            .split("[dependencies]")
            .nth(1)
            .and_then(|rest| rest.split("\n[").next())
            .unwrap_or_default();
        for line in dependencies.lines().filter(|line| !line.trim().is_empty()) {
            let name = line.split(['.', '=', ' ']).next().unwrap_or_default();
            assert!(
                DEPENDENCIES.contains(&name),
                "{crate_name} depends on `{name}`, which is not known to reach nothing"
            );
        }
    }
}

/// The names of a manifest's dependencies in one of its tables.
fn dependencies_in(manifest: &str, table: &str) -> Vec<String> {
    manifest
        .split(table)
        .nth(1)
        .and_then(|rest| rest.split("\n[").next())
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .map(|line| {
            line.split(['.', '=', ' '])
                .next()
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

#[test]
fn the_component_is_built_from_crates_that_reach_nothing_but_its_imports() {
    // Weft's component (M23) is the interpreter's crates, held above, with the journal
    // and the glue that turns the component's imports into the `Host` trait. Those two
    // may name `std::io`: a journal is written to a `Write` it is handed, which in the
    // component is its import. The one clock either names is the recorder's own
    // stopwatch for a process, `Monotonic`, and the component does not use it: it hands
    // its recorder the clock its host lends. Nothing else of the standard library that
    // reaches the world is named. What the component imports, and so all it can reach,
    // is held by weft-wasmtime's `the_component_imports_the_world_a_run_reaches_and_
    // nothing_else`.
    let lenient: Vec<&str> = REACHES
        .iter()
        .copied()
        .filter(|reach| !matches!(*reach, "std::io" | "std::time" | "Instant::"))
        .collect();
    for crate_name in ["weft-journal", "weft-component"] {
        for (file, text) in sources(crate_name) {
            reaching_any(&file, &text, &lenient);
            let clocks = text
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .filter(|line| line.contains("std::time") || line.contains("Instant::"))
                .count();
            if file == "weft-journal/src/record.rs" {
                assert_eq!(
                    clocks, 2,
                    "{file}: the stopwatch's import and its one reading"
                );
                assert!(text.contains("Monotonic(Instant::now())"), "{file}");
            } else {
                assert_eq!(clocks, 0, "{file} reads a clock");
            }
            if crate_name == "weft-component" {
                assert!(
                    !text.contains("Monotonic"),
                    "{file}: the component's clock is lent"
                );
            }
        }
        let manifest = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join(crate_name)
                .join("Cargo.toml"),
        )
        .unwrap();
        // The last two came with sealed payloads (M35). `base64` turns bytes into text
        // and back, and `zeroize` overwrites memory it is handed: neither opens a file,
        // a socket, a clock, or a source of randomness. The cipher and the key's random
        // bytes are the host's, lent to the journal, and are not on this list.
        let known: &[&str] = &[
            "wyrd-eval",
            "wyrd-check",
            "wyrd-syntax",
            "weft-journal",
            "serde",
            "serde_json",
            "blake3",
            "base64",
            "zeroize",
        ];
        for name in dependencies_in(&manifest, "[dependencies]") {
            assert!(
                known.contains(&name.as_str()),
                "{crate_name} depends on `{name}`, which is not known to reach nothing"
            );
        }
        // Built for wasm32 with no system interface, the component adds the canonical
        // ABI's glue, and nothing else.
        let wasm = dependencies_in(
            &manifest,
            "[target.'cfg(all(target_arch = \"wasm32\", target_os = \"unknown\"))'.dependencies]",
        );
        let glue: &[&str] = if crate_name == "weft-component" {
            &["wit-bindgen"]
        } else {
            &[]
        };
        assert_eq!(wasm, glue, "{crate_name} on wasm32");
    }
}

#[test]
fn compiled_code_has_no_way_to_the_world_and_makes_no_authority() {
    // Compiled code (M19–M20.5) runs inside a run, so its crate is held to what the
    // interpreter is: its sources name nothing that reaches the world, and make no
    // capability and no principal — it holds only those it is handed. Its dependencies
    // are Cranelift's, which allocate the memory the code runs from; this does not vouch
    // for them.
    for (file, text) in sources("wyrd-native") {
        reaching(&file, &text);
        assert!(
            !text.contains("Value::Capability {\n") && !text.contains("Value::Principal {\n"),
            "{file} constructs authority"
        );
    }
}

#[test]
fn a_capability_is_made_only_where_the_document_says() {
    // Unforgeability, structurally: outside tests, a capability value is constructed
    // in four places — a grant, a withheld grant, a module's own capability for the
    // entry point, and a derivation — and a principal in two.
    let (_, text) = sources("wyrd-eval")
        .into_iter()
        .find(|(file, _)| file.ends_with("src/lib.rs"))
        .expect("the interpreter");
    let made = |what: &str| {
        text.lines()
            .filter(|line| {
                let code = line.trim_start();
                // A construction ends its line with `{`; a pattern goes on to bind.
                !code.starts_with("//")
                    && code.contains(what)
                    && code.trim_end().ends_with('{')
                    && !code.contains("if let")
                    && !code.contains("=> principal")
            })
            .count()
    };
    assert_eq!(
        made("Value::Capability {"),
        4,
        "capabilities are minted in four places"
    );
    // `extract.rs` turns a model's answer into values: none of them is authority. The
    // scheduler (`actors.rs`) runs behaviors with what they hold, and mints nothing.
    for other in [
        "stdlib.rs",
        "ops.rs",
        "toolchain.rs",
        "repair.rs",
        "extract.rs",
        "actors.rs",
    ] {
        let (_, text) = sources("wyrd-eval")
            .into_iter()
            .find(|(file, _)| file.ends_with(other))
            .expect("a source file");
        let outside_tests = text.split("#[cfg(test)]").next().unwrap_or_default();
        assert!(
            !outside_tests.contains("Value::Capability {\n")
                && !outside_tests.contains("Value::Principal {\n"),
            "{other} constructs authority"
        );
    }
}

#[test]
fn an_actor_handle_is_made_only_by_spawning_an_actor() {
    // A handle on an actor is how code reaches it: whoever holds one can send it a
    // message, and it acts with what its behavior holds. Outside tests, one place makes a
    // handle — `Actor.spawn`, in the scheduler — and compiled code makes none.
    let made = |text: &str| -> usize {
        let outside_tests = text.split("#[cfg(test)]").next().unwrap_or_default();
        outside_tests
            .lines()
            .filter(|line| {
                let code = line.trim_start();
                // A pattern ignores fields (`{ .. }`) or leads on to an arm (`=>`); a
                // construction names every field.
                !code.starts_with("//")
                    && !code.contains("=>")
                    && code
                        .split("Value::Actor {")
                        .skip(1)
                        .any(|after| !after.trim_start().starts_with(".."))
            })
            .count()
    };
    let places: Vec<String> = sources("wyrd-eval")
        .into_iter()
        .flat_map(|(file, text)| std::iter::repeat_n(file, made(&text)))
        .collect();
    assert_eq!(places, ["wyrd-eval/src/actors.rs"], "{places:?}");
    for (file, text) in sources("wyrd-native") {
        assert_eq!(made(&text), 0, "{file} makes an actor handle");
    }
}

#[test]
fn everything_the_document_cites_exists() {
    // `docs/authority-safety.md` cites code and tests as `path.rs::name`. Each has to
    // be there: a function, type, or constant by that name in that file. The cited
    // tests run with the rest of the suite.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let document = std::fs::read_to_string(root.join("docs/authority-safety.md"))
        .expect("docs/authority-safety.md");
    let mut cited = 0;
    let mut tests = 0;
    for token in document.split('`') {
        let Some((path, name)) = token.split_once(".rs::") else {
            continue;
        };
        if !path.starts_with("crates/") || name.is_empty() {
            continue;
        }
        let file = format!("{path}.rs");
        let text = std::fs::read_to_string(root.join(&file))
            .unwrap_or_else(|_| panic!("the document cites `{file}`, which does not exist"));
        let found = ["fn", "struct", "enum", "const", "type", "trait"]
            .iter()
            .any(|kind| {
                text.match_indices(&format!("{kind} {name}"))
                    .any(|(at, matched)| {
                        // The whole name, not a longer one that starts with it.
                        !text[at + matched.len()..]
                            .starts_with(|c: char| c.is_alphanumeric() || c == '_')
                    })
            });
        assert!(
            found,
            "the document cites `{file}::{name}`, which is not there"
        );
        cited += 1;
        if file.contains("/tests/") || text.contains(&format!("#[test]\n    fn {name}")) {
            tests += 1;
        }
    }
    assert!(
        cited >= 30,
        "the document cites its evidence: {cited} citations"
    );
    assert!(
        tests >= 20,
        "and at least one test for each lemma: {tests} tests"
    );
}
