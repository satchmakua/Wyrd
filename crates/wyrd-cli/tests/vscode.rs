//! The VS Code client (M28.8, ADR-0032) against this build's `wyrd lsp`.
//!
//! Under Node, `editors/vscode/test/client.test.js` hands the client a stand-in for VS
//! Code's API and plays the editor. CI requires Node; elsewhere the test is skipped, with
//! a notice, when none is found (`WYRD_NODE` names one). Inside VS Code itself, the
//! ignored test runs `editors/vscode/test/in-vscode.js`, on demand:
//! `cargo test -p wyrd-cli --test vscode -- --ignored` (`WYRD_VSCODE` names the
//! executable). It opens a VS Code window on a profile of its own, and closes it.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The repository, written without `..`: VS Code is handed paths beneath it.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

fn extension() -> PathBuf {
    root().join("editors").join("vscode")
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wyrd-vscode-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Node 18 or later: `node:test` and `--test-reporter` are needed.
fn node() -> Option<String> {
    if let Ok(node) = std::env::var("WYRD_NODE") {
        return Some(node);
    }
    let out = Command::new("node").arg("--version").output().ok()?;
    let said = String::from_utf8_lossy(&out.stdout);
    let major: u32 = said
        .trim()
        .trim_start_matches('v')
        .split('.')
        .next()?
        .parse()
        .ok()?;
    (out.status.success() && major >= 18).then(|| "node".to_string())
}

/// Run `command` to its end, or stop it after `limit`: whether it succeeded, and what it
/// said. Its output goes to files in `dir`, so a full pipe can never stall it.
fn run(mut command: Command, dir: &Path, limit: Duration) -> (bool, String) {
    let (out, err) = (dir.join("stdout.txt"), dir.join("stderr.txt"));
    let mut child = command
        .stdin(Stdio::null())
        .stdout(fs::File::create(&out).unwrap())
        .stderr(fs::File::create(&err).unwrap())
        .spawn()
        .unwrap();
    let begun = Instant::now();
    let (success, late) = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break (status.success(), false);
        }
        if begun.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            break (false, true);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut said = fs::read_to_string(&out).unwrap_or_default();
    said.push_str(&fs::read_to_string(&err).unwrap_or_default());
    if late {
        let _ = write!(said, "\n(stopped after {} s)", limit.as_secs());
    }
    (success, said)
}

#[test]
fn the_vscode_client_drives_the_server() {
    let Some(node) = node() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI needs Node.js 18 or later for the VS Code client's tests (WYRD_NODE names one)"
        );
        eprintln!("skipped: no Node.js 18 or later found; set WYRD_NODE to run the VS Code client's tests");
        return;
    };
    let dir = scratch("client");
    let mut command = Command::new(node);
    command
        .args(["--test", "--test-reporter=tap"])
        .arg(extension().join("test").join("client.test.js"))
        .env("WYRD", env!("CARGO_BIN_EXE_wyrd"));
    let (success, said) = run(command, &dir, Duration::from_mins(3));
    assert!(success, "{said}");
    let line = |wanted: &str| said.lines().any(|line| line.trim() == wanted);
    assert!(line("# pass 2") && line("# fail 0"), "{said}");
    let _ = fs::remove_dir_all(&dir);
}

/// VS Code's own executable, where it is usually installed.
fn vscode() -> Option<PathBuf> {
    if let Some(code) = std::env::var_os("WYRD_VSCODE") {
        return Some(code.into());
    }
    let local = std::env::var_os("LOCALAPPDATA").map(|dir| {
        PathBuf::from(dir)
            .join("Programs")
            .join("Microsoft VS Code")
            .join("Code.exe")
    });
    let installed = [
        "C:\\Program Files\\Microsoft VS Code\\Code.exe",
        "/usr/share/code/code",
        "/Applications/Visual Studio Code.app/Contents/MacOS/Electron",
    ]
    .map(PathBuf::from);
    local
        .into_iter()
        .chain(installed)
        .find(|path| path.is_file())
}

#[test]
#[ignore = "opens a VS Code window: cargo test -p wyrd-cli --test vscode -- --ignored"]
fn the_client_works_inside_vscode_itself() {
    let Some(code) = vscode() else {
        eprintln!("skipped: no VS Code found; set WYRD_VSCODE to its executable");
        return;
    };
    let dir = scratch("itself");
    // A profile of its own: no other extension, nothing sent anywhere, `wyrd` this build's.
    let profile = dir.join("profile");
    fs::create_dir_all(profile.join("User")).unwrap();
    let settings = serde_json::json!({
        "wyrd.path": env!("CARGO_BIN_EXE_wyrd"),
        "telemetry.telemetryLevel": "off",
        "update.mode": "none",
        "extensions.autoCheckUpdates": false,
        "extensions.autoUpdate": false,
        "workbench.startupEditor": "none",
        "security.workspace.trust.enabled": false,
    });
    fs::write(
        profile.join("User").join("settings.json"),
        settings.to_string(),
    )
    .unwrap();
    let folder = dir.join("folder");
    fs::create_dir_all(&folder).unwrap();
    let result = dir.join("result.json");
    let mut command = Command::new(code);
    command
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(format!(
            "--extensions-dir={}",
            dir.join("extensions").display()
        ))
        .arg("--disable-extensions")
        .arg(format!(
            "--extensionDevelopmentPath={}",
            extension().display()
        ))
        .arg(format!(
            "--extensionTestsPath={}",
            extension().join("test").join("in-vscode.js").display()
        ))
        .args([
            "--skip-welcome",
            "--skip-release-notes",
            "--disable-workspace-trust",
            "--new-window",
        ])
        .arg(&folder)
        .env("WYRD_VSCODE_FOLDER", &folder)
        .env("WYRD_VSCODE_RESULT", &result)
        .env_remove("ELECTRON_RUN_AS_NODE");
    let (success, said) = run(command, &dir, Duration::from_mins(5));
    let seen = fs::read_to_string(&result).unwrap_or_else(|_| "(nothing written)".into());
    assert!(success, "{seen}\n{said}");
    println!("{seen}");
}
