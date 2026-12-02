//! `WyrdBench` through gatecheck (M31.7, ADR-0039): the judge holds to G1's own words, and the
//! target's tests pass against this build's `wyrd`. CI requires Python 3; elsewhere the
//! Python part is skipped, with a notice, when none is found (`WYRD_PYTHON` names one). The
//! target's replay of the recorded run needs gatecheck and Kinescope installed, and skips
//! itself otherwise.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn bench() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench")
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A top-level function's text: from `fn name(` to the first line that is `}`.
fn function(source: &str, name: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.starts_with(&format!("fn {name}(")))
        .unwrap_or_else(|| panic!("no `fn {name}`"));
    let end = (start..lines.len())
        .find(|&at| lines[at] == "}")
        .unwrap_or_else(|| panic!("`fn {name}` never ends"));
    lines[start..=end].join("\n")
}

#[test]
fn the_judge_says_what_g1_says_word_for_word() {
    let g1 = read(&bench().join("learnability.wy"));
    let judge = read(&bench().join("gatecheck/judge.wy"));
    for name in [
        "system_prompt",
        "first_prompt",
        "problems",
        "code_in",
        "without_tag",
    ] {
        assert_eq!(
            function(&judge, name),
            function(&g1, name),
            "judge.wy's `{name}` is not G1's"
        );
    }
    // The two things `run_trial` says inline: a reply with no program, and the next prompt.
    for said in [
        "\"Your reply reached the output limit before its program was complete. Reply with only the complete program, in a single fenced code block beginning with ```wyrd.\"",
        "\"Your reply had no fenced code block beginning with ```wyrd.\"",
        "\"That does not do what was asked yet.\\n\\n\" ++ feedback.join(\"\\n\\n\") ++ \"\\n\\nReply with the complete corrected program.\"",
    ] {
        assert!(g1.contains(said), "G1 no longer says {said}");
        assert!(judge.contains(said), "the judge does not say {said}");
    }
}

#[test]
fn the_judge_checks_cleanly() {
    let out = Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .args(["check", "--json"])
        .arg(bench().join("gatecheck/judge.wy"))
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["diagnostics"].as_array().map(Vec::len), Some(0));
}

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
fn the_targets_own_tests_pass_on_this_build() {
    let Some(python) = python() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI needs Python 3 for the gatecheck target's tests (WYRD_PYTHON names one)"
        );
        eprintln!("skipped: no Python 3 found; set WYRD_PYTHON to run the target's tests");
        return;
    };
    let out = Command::new(&python)
        .args(["-m", "unittest", "discover", "-s", "tests", "-v"])
        .current_dir(bench().join("gatecheck"))
        .env("WYRD", env!("CARGO_BIN_EXE_wyrd"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("Ran 15 tests"), "{said}");
}
