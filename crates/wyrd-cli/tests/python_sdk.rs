//! The Python SDK end to end (M11): its own tests, and its example recorded and then
//! replayed, against this build's `wyrd`. CI requires Python 3; elsewhere the test is
//! skipped, with a notice, when none is found (`WYRD_PYTHON` names one).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

fn sdk() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sdk/python")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn the_python_sdk_records_and_replays_its_tool_calls() {
    let Some(python) = python() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI needs Python 3 for the SDK's tests (WYRD_PYTHON names one)"
        );
        eprintln!("skipped: no Python 3 found; set WYRD_PYTHON to run the SDK's tests");
        return;
    };
    let wyrd = env!("CARGO_BIN_EXE_wyrd");

    // The SDK's own tests.
    let out = Command::new(&python)
        .args(["-m", "unittest", "discover", "-s", "tests", "-v"])
        .current_dir(sdk())
        .env("WYRD", wyrd)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("Ran 21 tests"), "{said}");

    // The example, recorded, then replayed with its issues gone.
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("python-triage");
    let _ = fs::remove_dir_all(&dir);
    copy_dir(&sdk().join("examples"), &dir);
    let triage = |mode: &str| {
        let out = Command::new(&python)
            .args(["triage.py", mode])
            .current_dir(&dir)
            .env("WYRD", wyrd)
            .env("PYTHONPATH", sdk())
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            out.status.success(),
            "{printed}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        printed
    };
    let recorded = triage("record");
    let report: Vec<&str> = recorded.lines().filter(|l| l.contains(".txt: ")).collect();
    assert_eq!(
        report,
        [
            "101-crash-on-save.txt: bug",
            "102-dark-mode.txt: feature",
            "103-config-location.txt: question"
        ]
    );
    assert!(recorded.contains("mode: record"), "{recorded}");
    assert_eq!(
        fs::read_to_string(dir.join("out/report.txt"))
            .unwrap()
            .lines()
            .count(),
        3
    );

    fs::remove_dir_all(dir.join("issues")).unwrap();
    fs::remove_dir_all(dir.join("out")).unwrap();
    let replayed = triage("replay");
    let again: Vec<&str> = replayed.lines().filter(|l| l.contains(".txt: ")).collect();
    assert_eq!(again, report, "the same report, from the record alone");
    assert!(replayed.contains("'matched': True"), "{replayed}");
    assert!(!dir.join("out").exists(), "a replay writes nothing");

    // Its journal verifies, and states the SDK's ceiling.
    let shown = Command::new(wyrd)
        .args(["journal", "show", "triage.wyj"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let shown = String::from_utf8_lossy(&shown.stdout);
    assert!(
        shown.contains("weft-python") && shown.contains("a process, not a Wyrd run"),
        "{shown}"
    );
    assert!(
        shown.contains("as       human:operator/agent:triage"),
        "{shown}"
    );
}
