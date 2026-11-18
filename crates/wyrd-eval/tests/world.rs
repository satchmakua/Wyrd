//! The prelude's capabilities, `Fs` and `Net`, and the ambient `env` and `clock`,
//! exercised through the language against a host that is only data.
//!
//! These test what the *interpreter and broker* decide: that nothing is granted by
//! default, that an operation is authorized against where a path really is and where
//! a request really goes, and that the host is asked only afterwards. Whether a real
//! filesystem path resolves the way this fake says is `weft-host`'s to test.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use wyrd_eval::{
    run_in_world, EvalError, Grants, Host, HttpRequest, HttpResponse, Run, RunConfig, RuntimeError,
    Value,
};
use wyrd_syntax::parse;

/// A world made of maps. Relative paths are relative to `/work`.
#[derive(Default)]
struct FakeWorld {
    /// Files, by real path.
    files: BTreeMap<String, String>,
    /// Symbolic links: a path, and where it leads.
    links: BTreeMap<String, String>,
    /// The response each URL gives.
    responses: BTreeMap<String, HttpResponse>,
    /// Every request made, in order.
    requests: Vec<HttpRequest>,
    /// Every path the filesystem was asked to resolve, in order.
    resolved: Vec<String>,
    env: BTreeMap<String, String>,
    now: i64,
    /// Every real wait asked for, in order.
    slept: Vec<u64>,
}

/// A path's segments, with `.` dropped and `..` taken out of the text.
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

impl FakeWorld {
    fn with_files(files: &[(&str, &str)]) -> Self {
        let mut world = FakeWorld::default();
        for (path, text) in files {
            world.files.insert((*path).to_string(), (*text).to_string());
        }
        world
    }

    fn link(&mut self, from: &str, to: &str) {
        self.links.insert(from.to_string(), to.to_string());
    }

    fn respond(&mut self, url: &str, status: u16, headers: &[(&str, &str)], body: &str) {
        let headers = headers
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect();
        let response = HttpResponse {
            status,
            headers,
            body: body.to_string(),
        };
        self.responses.insert(url.to_string(), response);
    }
}

impl Host for FakeWorld {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        PathBuf::from(format!("/{}", segments(path).join("/")))
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        self.resolved.push(path.to_string());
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
            // A link is followed as soon as the path reaches it.
            if let Some(target) = self.links.get(&format!("/{}", parts.join("/"))) {
                parts = target
                    .split('/')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            }
        }
        Ok(PathBuf::from(format!("/{}", parts.join("/"))))
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        self.files
            .get(&key(real))
            .cloned()
            .ok_or_else(|| "not found".to_string())
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        self.files.insert(key(real), text.to_string());
        Ok(())
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        let prefix = format!("{}/", key(real));
        let mut names: Vec<String> = self
            .files
            .keys()
            .filter_map(|path| path.strip_prefix(&prefix))
            .map(|rest| match rest.split_once('/') {
                Some((dir, _)) => format!("{dir}/"),
                None => rest.to_string(),
            })
            .collect();
        names.sort();
        names.dedup();
        if names.is_empty() {
            Err("not found".to_string())
        } else {
            Ok(names)
        }
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        let path = key(real);
        self.files
            .keys()
            .any(|file| *file == path || file.starts_with(&format!("{path}/")))
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        self.requests.push(request.clone());
        self.responses
            .get(&request.url)
            .cloned()
            .ok_or_else(|| format!("no route to {}", request.url))
    }

    fn env(&mut self, name: &str) -> Option<String> {
        self.env.get(name).cloned()
    }

    fn now_ms(&mut self) -> i64 {
        self.now
    }

    fn sleep_ms(&mut self, ms: u64) {
        self.slept.push(ms);
        self.now += i64::try_from(ms).unwrap();
    }

    fn tool(
        &mut self,
        _name: &str,
        _args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        run()
    }
}

/// Check and run `src` in `world` under `grants`, as `wyrd run` does: the entry
/// point's row bounds the run.
fn run_with(
    src: &str,
    world: &mut FakeWorld,
    grants: &[&str],
    tweak: impl FnOnce(&mut RunConfig),
) -> Result<Run, RuntimeError> {
    let parsed = parse(src);
    assert!(
        !parsed.has_errors(),
        "should parse: {:#?}",
        parsed.diagnostics
    );
    let checked = wyrd_check::check_module(&parsed.module);
    assert!(
        checked.diagnostics.is_empty(),
        "should check cleanly: {:#?}\n{src}",
        checked.diagnostics
    );
    let mut config = RunConfig {
        grants: Grants::parse(grants).expect("well-formed grants"),
        effect_bound: checked
            .effects_of("main")
            .map(|row| row.to_vec().into_iter().collect()),
        ..RunConfig::default()
    };
    tweak(&mut config);
    run_in_world(&parsed.module, "main", config, world)
}

fn run(src: &str, world: &mut FakeWorld, grants: &[&str]) -> Result<Run, RuntimeError> {
    run_with(src, world, grants, |_| {})
}

fn value(src: &str, world: &mut FakeWorld, grants: &[&str]) -> Value {
    run(src, world, grants)
        .unwrap_or_else(|e| panic!("run should succeed, got: {e}\n{src}"))
        .value
}

/// The denial a run ended in: its message, and the grant that would have allowed it.
fn denied(result: Result<Run, RuntimeError>) -> (String, Option<String>) {
    match result.expect_err("the broker should refuse").error {
        EvalError::Denied { message, grant } => (message, grant),
        other => panic!("expected a denial, got {other:?}"),
    }
}

fn strs(items: &[&str]) -> Value {
    Value::list(items.iter().map(|s| Value::str(*s)).collect())
}

// --- Default deny -------------------------------------------------------------------

#[test]
fn an_entry_point_that_asks_for_an_ungranted_capability_does_not_run() {
    let src = "module m
fn main(net: Net) uses { io.net, io.print } {
    io.print(\"started\")
    net.get(\"http://a.example/\")
}";
    let mut world = FakeWorld::default();
    let err = run(src, &mut world, &[]).expect_err("nothing is granted by default");
    assert_eq!(
        err.error,
        EvalError::Ungranted {
            capability: "Net".into(),
            parameter: "net".into(),
            grant: "net".into(),
        }
    );
    assert!(err.output.is_empty(), "the program never started");
    assert!(world.requests.is_empty());
}

// --- Fs -----------------------------------------------------------------------------

#[test]
fn files_are_read_and_written_beneath_the_granted_roots() {
    let src = "module m
fn main(fs: Fs) uses { io.fs.read, io.fs.write } {
    let text = fs.read(\"data/in.txt\")?
    fs.write(\"out/2026/report.txt\", text.upper())?
    [fs.exists(\"data/in.txt\"), fs.exists(\"data/nope.txt\"), fs.list(\"data\"), fs.read(\"data/nope.txt\")]
}";
    let mut world = FakeWorld::with_files(&[
        ("/work/data/in.txt", "hello"),
        ("/work/data/sub/deep.txt", "x"),
    ]);
    let got = value(src, &mut world, &["fs.read=data", "fs.write=out"]);
    assert_eq!(
        got,
        Value::list(vec![
            Value::bool(true),
            Value::bool(false),
            Value::ok(strs(&["in.txt", "sub/"])),
            Value::err(Value::str("not found")),
        ])
    );
    assert_eq!(world.files["/work/out/2026/report.txt"], "HELLO");
}

#[test]
fn reading_outside_the_grant_is_denied_however_the_path_is_spelled() {
    let mut world = FakeWorld::with_files(&[
        ("/work/data/in.txt", "fine"),
        ("/work/secret.txt", "secret"),
    ]);
    world.link("/work/data/link.txt", "/work/secret.txt");
    world.link("/work/data/up", "/work");

    for path in [
        "secret.txt",
        "data/../secret.txt",
        "/work/secret.txt",
        "data/link.txt",
        "data/up/secret.txt",
    ] {
        let src =
            format!("module m\nfn main(fs: Fs) uses {{ io.fs.read }} {{ fs.read(\"{path}\") }}");
        let (message, grant) = denied(run(&src, &mut world, &["fs.read=data"]));
        assert!(
            message.contains(&format!("reading `{path}`, which is /work/secret.txt")),
            "{path}: {message}"
        );
        assert_eq!(
            grant,
            Some(format!("--grant fs.read={path}")),
            "the denial names the grant that is missing"
        );
    }

    // What matters is where a path leads, not how it is written: one that leaves the
    // directory and comes back is inside it.
    let src = "module m\nfn main(fs: Fs) uses { io.fs.read } { fs.read(\"data/../data/in.txt\") }";
    assert_eq!(
        value(src, &mut world, &["fs.read=data"]),
        Value::ok(Value::str("fine"))
    );
}

#[test]
fn a_read_grant_does_not_write() {
    let src = "module m\nfn main(fs: Fs) uses { io.fs.write } { fs.write(\"data/x.txt\", \"x\") }";
    let mut world = FakeWorld::default();
    let (message, grant) = denied(run(src, &mut world, &["fs.read=data"]));
    assert!(message.contains("writing `data/x.txt`"), "{message}");
    assert!(message.contains("data (read)"), "{message}");
    assert_eq!(grant.as_deref(), Some("--grant fs.write=data/x.txt"));
    assert!(world.files.is_empty(), "nothing was written");
}

#[test]
fn a_program_can_confine_and_freeze_what_it_hands_on() {
    let mut world = FakeWorld::default();
    let ok = "module m
fn main(fs: Fs) uses { io.fs.read, io.fs.write } {
    let reports = fs.narrow(dir: \"out/reports\")
    reports.write(\"out/reports/a.txt\", \"a\")?
    reports.read_only().read(\"out/reports/a.txt\")
}";
    assert_eq!(
        value(ok, &mut world, &["fs=out"]),
        Value::ok(Value::str("a"))
    );

    // The confinement is the program's own: no grant would lift it, so none is named.
    let confined = "module m
fn main(fs: Fs) uses { io.fs.write } {
    fs.narrow(dir: \"out/reports\").write(\"out/other.txt\", \"x\")
}";
    let (message, grant) = denied(run(confined, &mut world, &["fs=out"]));
    assert!(message.contains("allowed: out/reports"), "{message}");
    assert_eq!(grant, None);

    let frozen = "module m
fn main(fs: Fs) uses { io.fs.write } { fs.read_only().write(\"out/a.txt\", \"x\") }";
    let (message, _) = denied(run(frozen, &mut world, &["fs=out"]));
    assert!(message.contains("read-only"), "{message}");

    // Confining to somewhere the grant does not cover reaches nothing, and the
    // filesystem is never asked about it.
    world.resolved.clear();
    let escape = "module m
fn main(fs: Fs) uses { io.fs.read } { fs.narrow(dir: \"/etc\").read(\"/etc/passwd\") }";
    let (_, grant) = denied(run(escape, &mut world, &["fs=out"]));
    assert_eq!(grant.as_deref(), Some("--grant fs.read=/etc/passwd"));
    assert_eq!(
        world.resolved,
        ["out"],
        "only the granted directory was looked up"
    );
}

#[test]
fn a_path_outside_the_grant_as_written_is_refused_without_asking_the_filesystem() {
    // Asking where a path leads is itself an act: a path naming a network share makes
    // the machine contact that server, just to see whether the file is there. So the
    // path as written is held against the grant first, and one that is outside it on
    // its face is refused with the filesystem untouched.
    let mut world = FakeWorld::default();
    for path in [
        "//attacker.example/share/x",
        "/etc/passwd",
        "../outside.txt",
    ] {
        let src =
            format!("module m\nfn main(fs: Fs) uses {{ io.fs.read }} {{ fs.exists(\"{path}\") }}");
        let (_, grant) = denied(run(&src, &mut world, &["fs.read=data"]));
        assert_eq!(grant, Some(format!("--grant fs.read={path}")));
    }
    assert_eq!(
        world.resolved,
        ["data", "data", "data"],
        "each run looked up the granted directory and nothing else"
    );
}

// --- Net ----------------------------------------------------------------------------

const GET: &str = "module m
fn main(net: Net) uses { io.net } {
    match net.get(\"URL\") {
        Ok(response) -> [response.status, response.body],
        Err(why) -> [why],
    }
}";

fn get(url: &str) -> String {
    GET.replace("URL", url)
}

#[test]
fn a_granted_host_is_fetched_and_the_response_is_a_record() {
    let src = "module m
fn main(net: Net) uses { io.net } {
    match net.get(\"http://API.example/items?page=1#top\") {
        Ok(response) -> [response.status, response.body, response.headers.get(\"content-type\")],
        Err(why) -> [why],
    }
}";
    let mut world = FakeWorld::default();
    world.respond(
        "http://api.example/items?page=1",
        200,
        &[("content-type", "application/json")],
        "[1,2]",
    );
    assert_eq!(
        value(src, &mut world, &["net=api.example"]),
        Value::list(vec![
            Value::int(200),
            Value::str("[1,2]"),
            Value::some(Value::str("application/json")),
        ])
    );
    // The host is asked for the URL as the broker read it: lower-case host, no
    // fragment. There is no second reading of what the program wrote.
    assert_eq!(world.requests.len(), 1);
    assert_eq!(world.requests[0].method, "GET");
    assert_eq!(world.requests[0].url, "http://api.example/items?page=1");
}

#[test]
fn an_error_status_is_still_a_response() {
    let mut world = FakeWorld::default();
    world.respond("http://api.example/missing", 404, &[], "no such thing");
    assert_eq!(
        value(
            &get("http://api.example/missing"),
            &mut world,
            &["net=api.example"]
        ),
        Value::list(vec![Value::int(404), Value::str("no such thing")])
    );
    // No response at all is an `Err` the program can handle.
    assert_eq!(
        value(
            &get("http://api.example/down"),
            &mut world,
            &["net=api.example"]
        ),
        strs(&["no route to http://api.example/down"])
    );
}

#[test]
fn an_ungranted_host_is_denied_and_the_denial_names_the_grant() {
    let mut world = FakeWorld::default();
    let result = run(
        &get("https://evil.example/x"),
        &mut world,
        &["net=api.example"],
    );
    let (message, grant) = denied(result);
    assert!(message.contains("host `evil.example`"), "{message}");
    assert!(message.contains("granted: api.example"), "{message}");
    assert_eq!(grant.as_deref(), Some("--grant net=evil.example"));
    assert!(world.requests.is_empty(), "nothing was sent");

    // A grant of one port is for that port.
    let result = run(
        &get("http://local.example:9090/"),
        &mut world,
        &["net=local.example:8080"],
    );
    let (_, grant) = denied(result);
    assert_eq!(grant.as_deref(), Some("--grant net=local.example:9090"));

    // `net=*` is every host, and has to be written out.
    world.respond("https://anywhere.example/", 200, &[], "ok");
    assert_eq!(
        value(&get("https://anywhere.example/"), &mut world, &["net=*"]),
        Value::list(vec![Value::int(200), Value::str("ok")])
    );
}

#[test]
fn a_post_sends_its_body_and_headers() {
    let src = "module m
fn main(net: Net) uses { io.net } {
    let headers = Map.from([[\"content-type\", \"application/json\"], [\"authorization\", \"Bearer t\"]])
    net.post(\"http://api.example/submit\", \"{}\", headers: headers).is_ok()
}";
    let mut world = FakeWorld::default();
    world.respond("http://api.example/submit", 201, &[], "");
    assert_eq!(
        value(src, &mut world, &["net=api.example"]),
        Value::bool(true)
    );
    let request = &world.requests[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.body.as_deref(), Some("{}"));
    assert_eq!(
        request.headers,
        [
            ("authorization".to_string(), "Bearer t".to_string()),
            ("content-type".to_string(), "application/json".to_string()),
        ]
    );
}

#[test]
fn a_redirect_is_followed_only_to_a_granted_host() {
    let redirecting = || {
        let mut world = FakeWorld::default();
        world.respond(
            "http://a.example/start",
            302,
            &[("location", "http://b.example/next")],
            "",
        );
        world.respond("http://b.example/next", 200, &[], "done");
        world
    };
    let src = get("http://a.example/start");

    let mut world = redirecting();
    assert_eq!(
        value(&src, &mut world, &["net=a.example", "net=b.example"]),
        Value::list(vec![Value::int(200), Value::str("done")])
    );
    assert_eq!(world.requests.len(), 2);

    // A granted host cannot bounce a request to one that was not granted: the second
    // hop is authorized like any request, and refused before it is made.
    let mut world = redirecting();
    let (message, grant) = denied(run(&src, &mut world, &["net=a.example"]));
    assert!(message.contains("host `b.example`"), "{message}");
    assert_eq!(grant.as_deref(), Some("--grant net=b.example"));
    assert_eq!(world.requests.len(), 1, "only the first hop was made");
}

#[test]
fn credentials_do_not_follow_a_redirect_to_another_origin() {
    let src = "module m
fn main(net: Net) uses { io.net } {
    let headers = Map.from([[\"Authorization\", \"Bearer secret\"], [\"accept\", \"text/plain\"]])
    net.get(\"http://a.example/START\", headers).is_ok()
}"
    .to_string();
    let names = |request: &HttpRequest| -> Vec<String> {
        request
            .headers
            .iter()
            .map(|(name, _)| name.clone())
            .collect()
    };

    let mut world = FakeWorld::default();
    world.respond(
        "http://a.example/start",
        307,
        &[("location", "http://b.example/")],
        "",
    );
    world.respond("http://b.example/", 200, &[], "");
    let cross = src.replace("START", "start");
    assert_eq!(value(&cross, &mut world, &["net=*"]), Value::bool(true));
    assert_eq!(names(&world.requests[0]), ["Authorization", "accept"]);
    assert_eq!(
        names(&world.requests[1]),
        ["accept"],
        "the credential stayed behind"
    );

    let mut world = FakeWorld::default();
    world.respond("http://a.example/old", 301, &[("location", "/new")], "");
    world.respond("http://a.example/new", 200, &[], "");
    let same = src.replace("START", "old");
    assert_eq!(value(&same, &mut world, &["net=*"]), Value::bool(true));
    assert_eq!(names(&world.requests[1]), ["Authorization", "accept"]);
}

#[test]
fn a_303_turns_a_post_into_a_get_and_a_307_repeats_it() {
    let post = |status: u16| {
        let src = "module m
fn main(net: Net) uses { io.net } { net.post(\"http://a.example/form\", \"data\").is_ok() }";
        let mut world = FakeWorld::default();
        world.respond(
            "http://a.example/form",
            status,
            &[("location", "/done")],
            "",
        );
        world.respond("http://a.example/done", 200, &[], "");
        assert_eq!(
            value(src, &mut world, &["net=a.example"]),
            Value::bool(true)
        );
        let second = world.requests[1].clone();
        (second.method, second.body)
    };
    assert_eq!(post(303), ("GET", None));
    assert_eq!(post(302), ("GET", None));
    assert_eq!(post(307), ("POST", Some("data".to_string())));
    assert_eq!(post(308), ("POST", Some("data".to_string())));
}

#[test]
fn redirects_do_not_go_on_forever() {
    let mut world = FakeWorld::default();
    world.respond("http://a.example/loop", 302, &[("location", "/loop")], "");
    assert_eq!(
        value(
            &get("http://a.example/loop"),
            &mut world,
            &["net=a.example"]
        ),
        strs(&["more than 5 redirects"])
    );
    assert_eq!(world.requests.len(), 6, "the request and five redirects");
}

#[test]
fn every_hop_is_charged_to_the_meter() {
    let src = "module m
fn main(net: Net) uses { io.net } {
    net.metered(requests: 1).get(\"http://a.example/start\").is_ok()
}";
    let mut world = FakeWorld::default();
    world.respond("http://a.example/start", 302, &[("location", "/next")], "");
    world.respond("http://a.example/next", 200, &[], "");
    let (message, grant) = denied(run(src, &mut world, &["net=a.example"]));
    assert!(message.contains("budget"), "{message}");
    assert_eq!(grant, None);
    assert_eq!(world.requests.len(), 1, "the redirect was a second request");
}

#[test]
fn a_url_that_could_be_read_two_ways_is_an_error_not_a_request() {
    let mut world = FakeWorld::default();
    for url in [
        "http://api.example@evil.example/",
        "http://evil.example\\\\@api.example/",
        "ftp://api.example/",
        "api.example/x",
    ] {
        let got = value(&get(url), &mut world, &["net=api.example"]);
        let Value::List { items } = got else {
            panic!("expected the error arm's list");
        };
        assert!(
            items[0].to_string().contains("is not a usable URL"),
            "{url}: {}",
            items[0]
        );
    }
    assert!(world.requests.is_empty(), "nothing was sent");
}

#[test]
fn a_request_goes_where_its_url_says_and_nowhere_a_header_says() {
    // The URL is what the broker authorized. A `Host` header naming another site
    // would reach it on the same server, and a framing header or a line break in a
    // value could split one request into two.
    let with = |name: &str, text: &str| {
        format!(
            "module m
fn main(net: Net) uses {{ io.net }} {{
    match net.get(\"http://api.example/\", headers: Map.from([[\"{name}\", \"{text}\"]])) {{
        Ok(response) -> \"sent\",
        Err(why) -> why,
    }}
}}"
        )
    };
    let mut world = FakeWorld::default();
    world.respond("http://api.example/", 200, &[], "ok");
    for (name, text, problem) in [
        ("Host", "other.example", "decided by the request's URL"),
        ("content-length", "0", "decided by the request's URL"),
        (
            "Transfer-Encoding",
            "chunked",
            "decided by the request's URL",
        ),
        ("x-note", "a\\r\\nHost: other.example", "line break"),
        ("bad name", "v", "is not a header name"),
    ] {
        let got = value(&with(name, text), &mut world, &["net=api.example"]);
        assert!(got.to_string().contains(problem), "{name}: {got}");
    }
    assert!(world.requests.is_empty(), "none of those was sent");

    let got = value(
        &with("accept", "text/plain"),
        &mut world,
        &["net=api.example"],
    );
    assert_eq!(got, Value::str("sent"), "an ordinary header goes through");
}

#[test]
fn a_handler_can_stand_in_for_the_network() {
    // Mocking a network is a handler (§9.3): the code under test is unchanged, and
    // the host is never asked. The broker is still asked first.
    let src = "module m
fn fetch(net: Net, url: Str) -> Result uses { io.net } { net.get(url) }
fn main(net: Net) uses { io.net } {
    handle fetch(net, \"URL\") {
        Net.get(url) -> resume(Ok(Response { status: 200, headers: Map.new(), body: \"mocked \" ++ url }))
    }
}";
    let mut world = FakeWorld::default();
    let got = value(
        &src.replace("URL", "http://api.example/x"),
        &mut world,
        &["net=api.example"],
    );
    let Value::Variant { payload, .. } = got else {
        panic!("expected Ok(response)");
    };
    let Value::Record { fields, .. } = &payload[0] else {
        panic!("expected a Response record");
    };
    assert_eq!(fields[2].1, Value::str("mocked http://api.example/x"));
    assert!(world.requests.is_empty(), "the handler answered");

    let result = run(
        &src.replace("URL", "http://evil.example/x"),
        &mut world,
        &["net=api.example"],
    );
    let (message, _) = denied(result);
    assert!(message.contains("evil.example"), "{message}");
}

#[test]
fn the_entry_row_bounds_capability_operations_too() {
    // The checker would reject this program; a host that skipped checking still
    // cannot run it past the row it was given.
    let parsed = parse("module m\nfn main(net: Net) { net.get(\"http://a.example/\") }");
    let config = RunConfig {
        grants: Grants::parse(&["net=a.example"]).unwrap(),
        effect_bound: Some(["io.print".to_string()].into()),
        ..RunConfig::default()
    };
    let mut world = FakeWorld::default();
    let err =
        run_in_world(&parsed.module, "main", config, &mut world).expect_err("outside the row");
    assert_eq!(
        err.error,
        EvalError::EffectOutsideRow {
            effect: "io.net".into(),
            row: "io.print".into(),
        }
    );
    assert!(world.requests.is_empty(), "stopped before the request");
}

// --- The environment and the clock ----------------------------------------------------

#[test]
fn the_environment_is_what_the_operator_named() {
    let src = "module m
fn main() uses { env } { [env.get(\"HOME\"), env.get(\"MODE\"), env.get(\"SECRET\")] }";
    let mut world = FakeWorld::default();
    world.env.insert("HOME".into(), "/home/x".into());
    world.env.insert("SECRET".into(), "hunter2".into());
    let run = run_with(src, &mut world, &[], |config| {
        config.env.insert("HOME".into(), None); // passed through from the host
        config.env.insert("MODE".into(), Some("test".into())); // given a value
    });
    assert_eq!(
        run.expect("runs").value,
        Value::list(vec![
            Value::some(Value::str("/home/x")),
            Value::some(Value::str("test")),
            Value::none(), // real, but not named: it does not exist for the program
        ])
    );
}

#[test]
fn the_clock_is_virtual_unless_the_operator_says_otherwise() {
    let src = "module m\nfn main() uses { clock } { clock.now() }";
    let mut world = FakeWorld {
        now: 1_700_000_000_000,
        ..FakeWorld::default()
    };
    assert_eq!(value(src, &mut world, &[]), Value::int(0));
    let real = run_with(src, &mut world, &[], |config| config.real_clock = true);
    assert_eq!(real.expect("runs").value, Value::int(1_700_000_000_000));
}

#[test]
fn a_wait_is_real_only_on_the_real_clock() {
    let src = "module m\nfn main() -> Int uses { clock } {\n    let before = clock.now()\n    clock.sleep(1500)\n    clock.sleep(0)\n    clock.now() - before\n}";
    // On the run's own clock, a wait moves that clock and nothing else.
    let mut world = FakeWorld::default();
    let started = std::time::Instant::now();
    assert_eq!(value(src, &mut world, &[]), Value::int(1500));
    assert!(started.elapsed().as_millis() < 1000, "no real wait");
    assert!(world.slept.is_empty(), "the host was not asked");
    // On the real clock, the host waits.
    let real = run_with(src, &mut world, &[], |config| config.real_clock = true);
    assert_eq!(real.expect("runs").value, Value::int(1500));
    assert_eq!(world.slept, vec![1500, 0]);
    // A wait is a whole number of milliseconds, at most ten minutes.
    // The wait reaches `clock.sleep` through a parameter that declares no type: a
    // `Str` passed straight to it is caught before the program runs.
    for bad in ["-1", "600001", "\"soon\""] {
        let src = format!(
            "module m\nfn nap(ms) uses {{ clock }} {{ clock.sleep(ms) }}\nfn main() uses {{ clock }} {{ nap({bad}) }}"
        );
        let refused = run(&src, &mut world, &[]).expect_err("refused");
        assert!(refused.to_string().contains("clock.sleep"), "{refused}");
    }
    assert_eq!(world.slept, vec![1500, 0], "a refused wait asks nothing");
}

// --- RootCaps, and a module's own declarations ----------------------------------------

#[test]
fn root_caps_holds_what_was_granted_and_nothing_else() {
    let mut world = FakeWorld::with_files(&[("/work/data/in.txt", "x")]);
    world.respond("http://api.example/x", 200, &[], "ok");
    let net = "module m
fn main(root: RootCaps) uses { io.net } { root.net.get(\"http://api.example/x\").is_ok() }";
    assert_eq!(
        value(net, &mut world, &["net=api.example"]),
        Value::bool(true)
    );

    // The run starts, since `RootCaps` asks for nothing in particular; the capability
    // that was not granted reaches nothing.
    let fs = "module m
fn main(root: RootCaps) uses { io.fs.read } { root.fs.read(\"data/in.txt\") }";
    let (message, grant) = denied(run(fs, &mut world, &["net=api.example"]));
    assert_eq!(message, "this run was not granted `Fs`");
    assert_eq!(grant.as_deref(), Some("--grant fs.read=data/in.txt"));
}

#[test]
fn a_modules_own_net_is_not_the_preludes() {
    let src = "module m
capability Net { fn get(self, url: Str) -> Str uses { io.net } }
fn main(net: Net) uses { io.net } { net.get(\"http://a.example/\") }";
    let mut world = FakeWorld::default();
    let err = run(src, &mut world, &[]).expect_err("nothing implements it");
    assert!(
        matches!(err.error, EvalError::Unimplemented { .. }),
        "{:?}",
        err.error
    );
    assert!(world.requests.is_empty(), "it never reaches the world");
}
