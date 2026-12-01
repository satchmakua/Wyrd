//! The Python SDK as a wheel (M31.5): `scripts/package.py wheel` packs this build's `wyrd`
//! with the SDK, pip installs the wheel into a fresh virtual environment from its file, and
//! a session there records, replays, and has its journal verified with no `WYRD` set and no
//! `wyrd` on `PATH`: the SDK runs the binary its own wheel installed. CI requires Python 3
//! with `venv`; elsewhere the test is skipped, with a notice, without one (`WYRD_PYTHON`
//! names one).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn python() -> Option<String> {
    if let Ok(python) = std::env::var("WYRD_PYTHON") {
        return Some(python);
    }
    ["python3", "python"].into_iter().find_map(|candidate| {
        let out = Command::new(candidate).arg("--version").output().ok()?;
        (out.status.success() && said(&out).starts_with("Python 3")).then(|| candidate.to_string())
    })
}

/// The wheel this platform gets, if it gets one.
fn target() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("x86_64-pc-windows-msvc")
    } else if cfg!(all(
        target_os = "linux",
        target_arch = "x86_64",
        target_env = "gnu"
    )) {
        Some("x86_64-unknown-linux-gnu")
    } else {
        None
    }
}

fn skip(why: &str) {
    assert!(
        std::env::var_os("CI").is_none(),
        "CI needs the wheel's test to run: {why}"
    );
    eprintln!("skipped: {why}");
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// A `PATH` with no `wyrd` on it.
fn bare_path() -> String {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        format!(r"{root}\System32;{root}")
    } else {
        "/usr/bin:/bin".into()
    }
}

/// A session recorded, or replayed from its journal, that says which `wyrd` it ran.
const SESSION: &str = r#"import json
import sys

import weft

if sys.argv[1] == "record":
    session = weft.Session(grants=["fs.read=data"], record="run.wyj")
else:
    session = weft.Session(replay="run.wyj")
with session:
    text = session.read("data/note.txt")
print(json.dumps({"wyrd": session.wyrd, "text": text, "summary": session.summary}))
"#;

#[test]
fn a_wheel_installs_with_pip_and_its_session_runs_the_wyrd_it_carries() {
    let Some(python) = python() else {
        return skip("no Python 3 found; set WYRD_PYTHON to run the wheel's test");
    };
    let Some(target) = target() else {
        eprintln!("skipped: no wheel is made for this platform");
        return;
    };
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("wheel");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data")).unwrap();

    // Packed twice from the same build, the same bytes.
    let pack = |into: &str| -> PathBuf {
        let out = Command::new(&python)
            .args(["-I", "scripts/package.py", "wheel", target])
            .arg(dir.join(into))
            .args(["--binary", env!("CARGO_BIN_EXE_wyrd")])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", said(&out));
        let printed = String::from_utf8_lossy(&out.stdout).into_owned();
        PathBuf::from(printed.lines().next().unwrap().trim())
    };
    let wheel = pack("dist");
    assert_eq!(
        fs::read(&wheel).unwrap(),
        fs::read(pack("again")).unwrap(),
        "the same build packs to the same bytes"
    );
    let name = wheel.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("wyrd_weft-") && name.contains("-py3-none-"),
        "{name}"
    );

    // A fresh virtual environment, and the wheel installed into it from its file.
    let venv = dir.join("venv");
    let made = Command::new(&python)
        .args(["-m", "venv"])
        .arg(&venv)
        .output()
        .unwrap();
    if !made.status.success() {
        return skip(&format!("`{python} -m venv` failed: {}", said(&made)));
    }
    let (scripts, exe) = if cfg!(windows) {
        ("Scripts", ".exe")
    } else {
        ("bin", "")
    };
    let venv_python = venv.join(scripts).join(format!("python{exe}"));
    let installed = Command::new(&venv_python)
        .args(["-m", "pip", "install", "--no-index", "--no-deps"])
        .args(["--disable-pip-version-check", "--quiet"])
        .arg(&wheel)
        .output()
        .unwrap();
    assert!(installed.status.success(), "{}", said(&installed));
    let wyrd = venv.join(scripts).join(format!("wyrd{exe}"));
    assert!(
        wyrd.is_file(),
        "pip puts `wyrd` among the environment's scripts"
    );

    // No WYRD, and no `wyrd` on PATH: the session runs the one the wheel installed.
    fs::write(dir.join("data/note.txt"), "a note").unwrap();
    fs::write(dir.join("session.py"), SESSION).unwrap();
    let session = |mode: &str| -> serde_json::Value {
        let out = Command::new(&venv_python)
            .args(["session.py", mode])
            .current_dir(&dir)
            .env_remove("WYRD")
            .env("PATH", bare_path())
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", said(&out));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let recorded = session("record");
    assert_eq!(recorded["text"], "a note");
    assert_eq!(recorded["summary"]["mode"], "record");
    let ran = PathBuf::from(recorded["wyrd"].as_str().unwrap());
    assert_eq!(
        fs::canonicalize(ran).unwrap(),
        fs::canonicalize(&wyrd).unwrap(),
        "the session ran the `wyrd` its wheel installed"
    );

    fs::remove_dir_all(dir.join("data")).unwrap();
    let replayed = session("replay");
    assert_eq!(
        replayed["text"], "a note",
        "answered from the record, with the file gone"
    );
    assert_eq!(replayed["summary"]["matched"], true);

    // The environment's own `wyrd` verifies the journal.
    let verified = Command::new(&wyrd)
        .args(["journal", "verify", "run.wyj"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(verified.status.success(), "{}", said(&verified));
    assert!(said(&verified).contains("intact"), "{}", said(&verified));
}
