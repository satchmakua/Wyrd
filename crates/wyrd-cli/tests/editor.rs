//! What an editor relies on (M28.7): the grammar in `editors/vscode` highlights exactly
//! the lexer's keywords, its manifest names files that exist, and `wyrd fmt --write`
//! rewrites a file in canonical form with its comments, or leaves it alone.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn json_file(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The words of an alternation written `\b(?:a|b|c)\b`.
fn words(pattern: &str) -> Vec<String> {
    pattern
        .trim_start_matches("\\b(?:")
        .trim_end_matches(")\\b")
        .split('|')
        .map(str::to_string)
        .collect()
}

#[test]
fn the_grammar_highlights_exactly_the_lexers_keywords() {
    let grammar = json_file(&root().join("editors/vscode/syntaxes/wyrd.tmLanguage.json"));
    assert_eq!(grammar["scopeName"], "source.wyrd");
    let highlighted: BTreeSet<String> = grammar["repository"]["keyword"]["patterns"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|pattern| words(pattern["match"].as_str().unwrap()))
        .collect();
    let constants: BTreeSet<String> =
        words(grammar["repository"]["constant"]["match"].as_str().unwrap())
            .into_iter()
            .collect();
    let lexed: BTreeSet<String> = wyrd_syntax::KEYWORDS
        .iter()
        .map(|(word, _)| (*word).to_string())
        .collect();
    let booleans: BTreeSet<String> = ["true", "false"].map(str::to_string).into();
    assert_eq!(constants, booleans);
    assert_eq!(
        highlighted,
        lexed.difference(&booleans).cloned().collect(),
        "the grammar's keywords and the lexer's differ"
    );
    // Every pattern the grammar includes is one it defines.
    for include in grammar["patterns"].as_array().unwrap() {
        let name = include["include"].as_str().unwrap().trim_start_matches('#');
        assert!(
            grammar["repository"][name].is_object(),
            "#{name} is not defined"
        );
    }
}

#[test]
fn the_extension_manifest_names_files_that_exist() {
    let dir = root().join("editors/vscode");
    let manifest = json_file(&dir.join("package.json"));
    let language = &manifest["contributes"]["languages"][0];
    assert_eq!(language["id"], "wyrd");
    assert_eq!(language["extensions"], serde_json::json!([".wy"]));
    let configuration = json_file(&dir.join(language["configuration"].as_str().unwrap()));
    assert_eq!(configuration["comments"]["lineComment"], "//");
    let grammar = &manifest["contributes"]["grammars"][0];
    assert_eq!(grammar["scopeName"], "source.wyrd");
    assert!(dir.join(grammar["path"].as_str().unwrap()).is_file());
    // The extension's version is the toolchain's.
    assert_eq!(manifest["version"], wyrd_cli::VERSION);
}

fn wyrd(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .args(args)
        .output()
        .expect("spawn wyrd")
}

fn scratch(name: &str, text: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("editor");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, text).unwrap();
    path
}

#[test]
fn fmt_write_rewrites_a_file_in_canonical_form_with_its_comments() {
    let source = "module m\n// Why it is.\nfn f() -> Int {   let x = 1 // the start\n    x }\n";
    let path = scratch("write.wy", source);
    let file = path.to_str().unwrap();
    let out = wyrd(&["fmt", "--write", file]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("formatted {file}")
    );
    let written = fs::read_to_string(&path).unwrap();
    let parsed = wyrd_syntax::parse(source);
    assert_eq!(written, wyrd_syntax::format_source(&parsed.module, source));
    assert!(written.contains("// Why it is.\nfn f() -> Int {\n    let x = 1 // the start\n"));
    // Written once, it is canonical: a second run changes nothing, and says so.
    let again = wyrd(&["--json", "fmt", "--write", file]);
    let report: Value = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(report["schema"], "wyrd.fmt.v0");
    assert_eq!(report["written"], false);
    assert_eq!(report["changed"], false);
    assert_eq!(fs::read_to_string(&path).unwrap(), written);
}

#[test]
fn fmt_write_leaves_a_file_that_does_not_parse_as_it_is() {
    let source = "module m\nfn f() -> Int {\n    let x = \n";
    let path = scratch("broken.wy", source);
    let out = wyrd(&["fmt", "--write", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("not formatted"));
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
}
