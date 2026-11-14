//! The real filesystem, by real location: what a path resolves to, and what the
//! operations on a resolved location do.
//!
//! Whether an operation is *permitted* is the broker's decision and is tested where
//! the broker is. These tests are about the ground it stands on: that a path which
//! leaves a directory — by `..` or by a link — resolves to somewhere visibly outside
//! it.

use std::fs;
use std::path::{Path, PathBuf};

use weft_host::RealHost;
use wyrd_eval::Host;

/// A fresh, empty directory for one test, beneath the build's own temporary
/// directory, as its real location.
fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create the sandbox");
    fs::canonicalize(&dir).expect("resolve the sandbox")
}

/// `dir` extended by `names`, one component each.
fn under(dir: &Path, names: &[&str]) -> PathBuf {
    let mut path = dir.to_path_buf();
    path.extend(names);
    path
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("create directories");
    fs::write(path, text).expect("write the file");
}

/// A path without the `\\?\` prefix Windows gives a resolved one, for handing to
/// commands that do not take it.
#[cfg(windows)]
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

/// Make `link` lead to the directory `target`: a symbolic link — or, on Windows,
/// where making one can need a privilege, a junction, which resolves the same way.
fn link_dir(link: &Path, target: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(target, link).is_ok()
            || std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(plain(link))
                .arg(plain(target))
                .output()
                .is_ok_and(|done| done.status.success())
    }
}

/// Make `link` a symbolic link to the file `target`, if this platform will.
fn link_file(link: &Path, target: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
}

#[test]
fn a_path_resolves_to_where_it_really_is() {
    let dir = sandbox("resolve");
    put(&under(&dir, &["data", "in.txt"]), "x");
    let mut host = RealHost::in_dir(&dir);

    let file = under(&dir, &["data", "in.txt"]);
    assert_eq!(host.fs_resolve("data/in.txt").unwrap(), file);
    assert_eq!(host.fs_resolve("data/../data/./in.txt").unwrap(), file);
    assert_eq!(
        host.fs_resolve(file.to_str().unwrap()).unwrap(),
        file,
        "absolute"
    );

    // A path that leaves the directory resolves to where it leads, not to how it was
    // written: there is no `..` left in the answer to hide behind.
    put(&under(&dir, &["secret.txt"]), "s");
    assert_eq!(
        host.fs_resolve("data/../secret.txt").unwrap(),
        under(&dir, &["secret.txt"])
    );

    // What does not exist yet resolves to where it would be created.
    assert_eq!(
        host.fs_resolve("out/2026/report.txt").unwrap(),
        under(&dir, &["out", "2026", "report.txt"])
    );
    assert_eq!(
        host.fs_resolve("data/new.txt").unwrap(),
        under(&dir, &["data", "new.txt"])
    );

    assert!(host.fs_resolve("").is_err());
    assert!(host.fs_resolve("data/\0/x").is_err());
}

#[test]
fn a_directory_link_resolves_to_what_it_points_at() {
    let dir = sandbox("dir-link");
    put(&under(&dir, &["outside", "secret.txt"]), "s");
    fs::create_dir_all(under(&dir, &["data"])).unwrap();
    assert!(
        link_dir(&under(&dir, &["data", "up"]), &under(&dir, &["outside"])),
        "this platform should be able to make a directory link"
    );
    let mut host = RealHost::in_dir(&dir);

    // Written beneath `data`; really beneath `outside`. This is what lets the broker
    // refuse it: the location it is shown is not under the granted directory.
    let real = host.fs_resolve("data/up/secret.txt").unwrap();
    assert_eq!(real, under(&dir, &["outside", "secret.txt"]));
    assert!(!real.starts_with(under(&dir, &["data"])));

    // So is a file that does not exist yet, on the far side of the link.
    let real = host.fs_resolve("data/up/new.txt").unwrap();
    assert_eq!(real, under(&dir, &["outside", "new.txt"]));
}

#[test]
fn a_link_that_leads_nowhere_has_no_real_location() {
    // It must not resolve to "a new file here": a write would then follow the link
    // and create something wherever it points.
    let dir = sandbox("dangling-link");
    let target = under(&dir, &["outside", "gone"]);
    fs::create_dir_all(&target).unwrap();
    fs::create_dir_all(under(&dir, &["data"])).unwrap();
    assert!(
        link_dir(&under(&dir, &["data", "gone"]), &target),
        "this platform should be able to make a directory link"
    );
    fs::remove_dir(&target).unwrap();
    let mut host = RealHost::in_dir(&dir);

    for path in ["data/gone", "data/gone/new.txt", "data/gone/a/b.txt"] {
        let err = host.fs_resolve(path).unwrap_err();
        assert!(err.contains("leads nowhere"), "{path}: {err}");
    }
    assert!(!target.exists(), "nothing was created through the link");
}

#[test]
fn a_file_link_resolves_to_what_it_points_at() {
    let dir = sandbox("file-link");
    put(&under(&dir, &["outside", "secret.txt"]), "s");
    fs::create_dir_all(under(&dir, &["data"])).unwrap();
    let link = under(&dir, &["data", "alias.txt"]);
    if !link_file(&link, &under(&dir, &["outside", "secret.txt"])) {
        // Windows without the privilege to make a symbolic link. The directory-link
        // test covers resolution there; say so rather than pass silently.
        eprintln!("note: could not make a file symlink here; skipped");
        return;
    }
    let mut host = RealHost::in_dir(&dir);
    assert_eq!(
        host.fs_resolve("data/alias.txt").unwrap(),
        under(&dir, &["outside", "secret.txt"])
    );

    // A link that leads nowhere has no real location. It must not resolve to "a new
    // file here": a write would follow it and create its target, wherever that is.
    let dangling = under(&dir, &["data", "dangling.txt"]);
    assert!(link_file(
        &dangling,
        &under(&dir, &["outside", "not-there.txt"])
    ));
    let err = host.fs_resolve("data/dangling.txt").unwrap_err();
    assert!(err.contains("leads nowhere"), "{err}");
    assert!(!under(&dir, &["outside", "not-there.txt"]).exists());
}

#[test]
fn files_round_trip() {
    let dir = sandbox("round-trip");
    let mut host = RealHost::in_dir(&dir);

    // Writing creates the directories above the file.
    let report = host.fs_resolve("out/deep/a.txt").unwrap();
    assert!(!host.fs_exists(&report));
    host.fs_write(&report, "héllo\n").unwrap();
    assert!(host.fs_exists(&report));
    assert_eq!(host.fs_read(&report).unwrap(), "héllo\n");
    host.fs_write(&report, "replaced").unwrap();
    assert_eq!(host.fs_read(&report).unwrap(), "replaced");

    // A listing is sorted, whatever order the filesystem keeps, and marks directories.
    for name in ["b.txt", "a.txt", "C.txt"] {
        let path = host.fs_resolve(&format!("out/{name}")).unwrap();
        host.fs_write(&path, "").unwrap();
    }
    let out = host.fs_resolve("out").unwrap();
    assert_eq!(
        host.fs_list(&out).unwrap(),
        ["C.txt", "a.txt", "b.txt", "deep/"]
    );
}

#[test]
fn failures_are_reported_in_fixed_words() {
    let dir = sandbox("failures");
    put(&under(&dir, &["data", "in.txt"]), "x");
    fs::write(under(&dir, &["data", "raw.bin"]), [0xff, 0xfe, 0x00]).unwrap();
    let mut host = RealHost::in_dir(&dir);
    let mut at = |path: &str| host.fs_resolve(path).unwrap();
    let (missing, data, file, raw) = (
        at("data/nope.txt"),
        at("data"),
        at("data/in.txt"),
        at("data/raw.bin"),
    );

    assert_eq!(host.fs_read(&missing).unwrap_err(), "not found");
    assert_eq!(host.fs_read(&data).unwrap_err(), "is a directory");
    assert_eq!(host.fs_read(&raw).unwrap_err(), "is not UTF-8 text");
    assert_eq!(host.fs_write(&data, "x").unwrap_err(), "is a directory");
    assert_eq!(host.fs_list(&missing).unwrap_err(), "not found");
    assert_eq!(host.fs_list(&file).unwrap_err(), "is not a directory");
}

#[test]
fn a_path_as_written_is_located_without_looking() {
    // What the broker is shown first, before the filesystem is asked anything: where
    // the path points on its face. Nothing here exists, and nothing is looked up.
    let dir = sandbox("locate");
    let mut host = RealHost::in_dir(&dir);
    let file = under(&dir, &["data", "in.txt"]);
    assert_eq!(host.fs_locate("data/in.txt"), file);
    assert_eq!(host.fs_locate("data/./x/../in.txt"), file);
    assert_eq!(
        host.fs_locate("data/../secret.txt"),
        under(&dir, &["secret.txt"])
    );
    assert!(!host.fs_locate("../outside.txt").starts_with(&dir));
    assert!(!host
        .fs_locate("//attacker.invalid/share/x")
        .starts_with(&dir));

    // A link is not followed: as written, this is still beneath `data`. Where it
    // really leads is the second question, asked only if this one passes.
    put(&under(&dir, &["outside", "secret.txt"]), "s");
    fs::create_dir_all(under(&dir, &["data"])).unwrap();
    assert!(link_dir(
        &under(&dir, &["data", "up"]),
        &under(&dir, &["outside"])
    ));
    assert_eq!(
        host.fs_locate("data/up/secret.txt"),
        under(&dir, &["data", "up", "secret.txt"])
    );
}

#[test]
fn the_real_host_really_waits() {
    let dir = std::env::temp_dir();
    let mut host = RealHost::in_dir(&dir);
    let started = std::time::Instant::now();
    host.sleep_ms(30);
    assert!(started.elapsed().as_millis() >= 30);
}
