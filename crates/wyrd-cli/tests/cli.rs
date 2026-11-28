//! End-to-end tests: run the built `wyrd` binary the way an agent or a human would.
//!
//! Cargo sets `CARGO_BIN_EXE_wyrd` to the path of the compiled binary for
//! integration tests, so no extra test-harness dependency is needed.

use std::path::PathBuf;
use std::process::Command;

/// The binary. A run made from the crate's directory passes `--no-ledger`, so that no
/// ledger is written into the source tree (M28).
fn wyrd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
}

/// Absolute path to the repo's canonical example, independent of cwd.
fn example() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/forecast.wy"
    ))
}

/// Absolute path to another file under `examples/`.
fn example_named(name: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/")).join(name)
}

#[test]
fn version_runs() {
    let out = wyrd().arg("version").output().expect("spawn wyrd");
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("wyrd"));
    assert!(stdout.contains("Phase 0"));
}

#[test]
fn hash_of_example_is_json_parseable() {
    let out = wyrd()
        .args(["hash", "--json"])
        .arg(example())
        .output()
        .expect("spawn wyrd");
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["algorithm"], "blake3");
    assert_eq!(v["hash"].as_str().unwrap().len(), 64);
}

#[test]
fn tokens_of_example_lex_cleanly() {
    let out = wyrd()
        .args(["tokens", "--json"])
        .arg(example())
        .output()
        .expect("spawn wyrd");
    // The canonical example is valid surface syntax → exit 0, no diagnostics.
    assert!(out.status.success(), "example should lex without errors");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["diagnostics"].as_array().unwrap().len(), 0);
    let tokens = v["tokens"].as_array().unwrap();
    assert!(
        tokens.len() > 50,
        "example has many tokens, got {}",
        tokens.len()
    );
    assert_eq!(tokens[0]["label"], "module");
}

#[test]
fn parse_of_example_is_clean_json() {
    let out = wyrd()
        .args(["parse", "--json"])
        .arg(example())
        .output()
        .expect("spawn wyrd");
    assert!(out.status.success(), "example should parse without errors");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], "wyrd.parse.v0");
    assert_eq!(v["module"]["name"]["segments"][0]["text"], "forecast");
    assert_eq!(v["diagnostics"].as_array().unwrap().len(), 0);
    let items = v["module"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 10, "5 use + struct + enum + trait + 2 fn");
    assert_eq!(items[5]["kind"], "struct");
    assert_eq!(items[5]["name"]["text"], "Site");
}

#[test]
fn fmt_of_example_is_idempotent_and_exit_zero() {
    let first = wyrd()
        .arg("fmt")
        .arg(example())
        .output()
        .expect("spawn wyrd");
    assert!(first.status.success());
    // Feed the formatted output back in via stdin-as-a-tempfile is overkill; instead
    // reformat by writing to a temp file next to the example.
    let out_dir = std::env::temp_dir();
    let tmp = out_dir.join("wyrd_fmt_roundtrip.wy");
    std::fs::write(&tmp, &first.stdout).unwrap();
    let second = wyrd().arg("fmt").arg(&tmp).output().expect("spawn wyrd");
    assert!(second.status.success());
    assert_eq!(
        first.stdout, second.stdout,
        "fmt must be idempotent on the example"
    );
    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn effects_of_example_infers_io_net_for_fetch_obs() {
    let out = wyrd()
        .args(["effects", "--json"])
        .arg(example())
        .output()
        .expect("spawn wyrd");
    assert!(out.status.success(), "the example should check cleanly");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], "wyrd.effects.v0");
    let fns = v["functions"].as_array().unwrap();
    let fetch = fns
        .iter()
        .find(|f| f["name"] == "fetch_obs")
        .expect("fetch_obs");
    let effects: Vec<_> = fetch["effects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e.as_str().unwrap())
        .collect();
    assert!(
        effects.contains(&"io.net"),
        "fetch_obs must carry io.net, got {effects:?}"
    );
    assert_eq!(v["diagnostics"].as_array().unwrap().len(), 0);
}

#[test]
fn defs_of_example_lists_five_definitions() {
    let out = wyrd()
        .args(["defs", "--json"])
        .arg(example())
        .output()
        .expect("spawn wyrd");
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], "wyrd.defs.v0");
    let defs = v["definitions"].as_array().unwrap();
    assert_eq!(
        defs.len(),
        5,
        "struct + enum + trait + 2 fn (uses excluded)"
    );
    // Every listed hash is a full 64-char blake3 digest.
    for d in defs {
        assert_eq!(d["hash"].as_str().unwrap().len(), 64);
    }
}

#[test]
fn check_reports_every_diagnostic_with_its_repair_as_json() {
    let out = wyrd()
        .args(["check", "--json"])
        .arg(example_named("capability.wy"))
        .output()
        .expect("spawn wyrd");
    assert_eq!(out.status.code(), Some(1), "diagnostics mean exit 1");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], "wyrd.check.v0");
    assert_eq!(v["ok"], false);
    let diags = v["diagnostics"].as_array().unwrap();
    assert_eq!(diags.len(), 2);
    assert!(diags
        .iter()
        .all(|d| d["code"] == "W2107" && d["repair"].is_object()));
    assert_eq!(v["with_repair"], 2);
}

#[test]
fn check_of_wordfreq_is_clean() {
    let out = wyrd()
        .args(["check", "--json"])
        .arg(example_named("wordfreq.wy"))
        .output()
        .expect("spawn wyrd");
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["diagnostics"].as_array().unwrap().len(), 0);
}

#[test]
fn check_says_how_much_was_typed() {
    // JSON: the expressions typed and those left to the run, in all and per function.
    let out = wyrd()
        .args(["check", "--json"])
        .arg(example_named("wordfreq.wy"))
        .output()
        .expect("spawn wyrd");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let counted = &v["types"];
    let count = |value: &serde_json::Value| value.as_u64().expect("a count");
    let (expressions, known) = (count(&counted["expressions"]), count(&counted["typed"]));
    assert!(
        expressions > 0 && known > 0 && known <= expressions,
        "{counted}"
    );
    assert_eq!(
        count(&counted["at_run_time"]),
        expressions - known,
        "{counted}"
    );
    let functions = counted["functions"].as_array().expect("per function");
    assert!(functions.iter().any(|f| f["name"] == "main"), "{counted}");
    assert_eq!(
        functions
            .iter()
            .map(|f| count(&f["expressions"]))
            .sum::<u64>(),
        expressions
    );
    assert_eq!(
        functions.iter().map(|f| count(&f["typed"])).sum::<u64>(),
        known
    );
    // The text face says the same, after the verdict.
    let text = wyrd()
        .arg("check")
        .arg(example_named("wordfreq.wy"))
        .output()
        .expect("spawn wyrd");
    let text = String::from_utf8_lossy(&text.stdout).into_owned();
    assert!(text.contains("ok, no diagnostics"), "{text}");
    assert!(
        text.contains(&format!(
            "types: {known} of {expressions} expressions typed"
        )),
        "{text}"
    );

    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("check-types");
    std::fs::create_dir_all(&dir).unwrap();
    let json_of = |name: &str, source: &str| -> serde_json::Value {
        let path = dir.join(name);
        std::fs::write(&path, source).unwrap();
        let out = wyrd()
            .args(["check", "--json"])
            .arg(&path)
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    };
    // Everything stated: nothing is left to the run, and a type error is found before
    // it, with its repair.
    let stated = json_of(
        "stated.wy",
        "module m\nfn label(n: Int) -> Str { n }\nfn main() -> Str { label(7) }\n",
    );
    assert_eq!(stated["types"]["at_run_time"], 0, "{stated}");
    assert_eq!(stated["diagnostics"][0]["code"], "W0214", "{stated}");
    assert_eq!(
        stated["diagnostics"][0]["repair"]["replacement"], ".to_str()",
        "{stated}"
    );
    // Nothing stated: the same mistake is the run's to find.
    let unstated = json_of(
        "unstated.wy",
        "module m\nfn label(n) { n }\nfn main() { label(7) }\n",
    );
    assert_eq!(unstated["ok"], true, "{unstated}");
    assert!(count(&unstated["types"]["at_run_time"]) > 0, "{unstated}");
    // A tree the parser patched around is not checked, so nothing is counted.
    let gap = json_of("gap.wy", "module m\nfn main() { g(1 }\n");
    assert!(gap["types"].is_null(), "{gap}");
}

#[test]
fn wordfreq_counts_words_and_prints_the_top_entries() {
    // The roadmap's M7 test: a loop and a map over real text, sorted by frequency with
    // ties broken alphabetically.
    let out = wyrd()
        .args(["run", "--json", "--no-ledger"])
        .arg(example_named("wordfreq.wy"))
        .output()
        .expect("spawn wyrd");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["status"], "ok");
    let lines: Vec<&str> = v["output"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            "distinct words: 33",
            "9  the",
            "5  program",
            "3  asks",
            "3  for",
            "3  is",
        ]
    );
}

#[test]
fn a_runtime_error_is_reported_with_its_code_and_repair() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("runtime-repair");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("insert.wy");
    std::fs::write(
        &path,
        "module m\nfn add(var m) {\n    m.insert(\"a\", 1)\n    m\n}\nfn main() -> Map {\n    add(Map.new())\n}\n",
    )
    .unwrap();
    let out = wyrd()
        .args(["run", "--json", "--no-ledger"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["status"], "error");
    assert_eq!(v["code"], "W3001");
    assert_eq!(v["error"], "`.insert` is not a method of Map");
    assert_eq!(v["repair"]["replacement"], "set");
    assert_eq!(v["repair"]["line"], 3);
    assert_eq!(v["repair"]["column"], 7);
    assert_eq!(v["repair"]["end_column"], 13);
    let text = wyrd()
        .args(["run", "--no-ledger"])
        .arg(&path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(
        text.contains("runtime error[W3001]: `.insert` is not a method of Map"),
        "{text}"
    );
    assert!(
        text.contains("  repair: call `set`, Map's method for it"),
        "{text}"
    );
}
