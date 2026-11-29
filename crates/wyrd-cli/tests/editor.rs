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
    // The client (M28.8): the file VS Code loads, and the one setting it reads.
    assert!(dir.join(manifest["main"].as_str().unwrap()).is_file());
    let setting = &manifest["contributes"]["configuration"]["properties"]["wyrd.path"];
    assert_eq!(setting["default"], "wyrd");
    // The extension's version is the toolchain's.
    assert_eq!(manifest["version"], wyrd_cli::VERSION);
}

#[test]
fn the_client_needs_nothing_but_vscode_and_node() {
    let dir = root().join("editors/vscode");
    let manifest = json_file(&dir.join("package.json"));
    assert!(manifest.get("dependencies").is_none(), "{manifest}");
    for file in ["extension.js", "client.js"] {
        let text = fs::read_to_string(dir.join(file)).unwrap();
        let mut required = Vec::new();
        for (at, _) in text.match_indices("require(") {
            let rest = &text[at + "require(".len()..];
            let named = rest.split(')').next().unwrap().trim_matches(['\'', '"']);
            assert!(
                named == "vscode" || named == "child_process" || named.starts_with("./"),
                "{file} requires `{named}`"
            );
            required.push(named);
        }
        assert!(!required.is_empty(), "{file} requires nothing?");
    }
}

/// A Python 3 to run the packaging script with (`WYRD_PYTHON` names one).
fn python() -> Option<String> {
    if let Ok(python) = std::env::var("WYRD_PYTHON") {
        return Some(python);
    }
    ["python3", "python"].into_iter().find_map(|candidate| {
        let out = Command::new(candidate).arg("--version").output().ok()?;
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.success() && said.starts_with("Python 3")).then(|| candidate.to_string())
    })
}

#[test]
fn the_vsix_carries_the_extension_and_not_its_tests() {
    let Some(python) = python() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI needs Python 3 to package the extension (WYRD_PYTHON names one)"
        );
        eprintln!("skipped: no Python 3 found; set WYRD_PYTHON to package the extension");
        return;
    };
    let out_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("vsix");
    let _ = fs::remove_dir_all(&out_dir);
    let packed = Command::new(&python)
        .args(["-I", "scripts/package.py", "vsix"])
        .arg(&out_dir)
        .current_dir(root())
        .output()
        .unwrap();
    assert!(
        packed.status.success(),
        "{}",
        String::from_utf8_lossy(&packed.stderr)
    );
    let vsix = out_dir.join(format!("wyrd-vscode-{}.vsix", wyrd_cli::VERSION));
    // The package's entries, and its package.json, read back by Python's zipfile.
    let listed = Command::new(&python)
        .args([
            "-I",
            "-c",
            "import sys, zipfile; z = zipfile.ZipFile(sys.argv[1]); \
             print('\\n'.join(z.namelist())); print(z.read('extension/package.json').decode())",
        ])
        .arg(&vsix)
        .output()
        .unwrap();
    assert!(listed.status.success());
    let said = String::from_utf8_lossy(&listed.stdout);
    let (names, manifest) = said.split_once("\n{").unwrap();
    let names: BTreeSet<&str> = names.lines().map(str::trim_end).collect();
    let expected: BTreeSet<&str> = [
        "[Content_Types].xml",
        "extension.vsixmanifest",
        "extension/LICENSE.txt",
        "extension/client.js",
        "extension/extension.js",
        "extension/language-configuration.json",
        "extension/package.json",
        "extension/syntaxes/wyrd.tmLanguage.json",
    ]
    .into();
    assert_eq!(names, expected);
    let packed: Value = serde_json::from_str(&format!("{{{manifest}")).unwrap();
    assert_eq!(
        packed,
        json_file(&root().join("editors/vscode/package.json"))
    );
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
