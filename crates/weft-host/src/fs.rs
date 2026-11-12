//! The filesystem, by real location.
//!
//! [`resolve`] turns a path as a program wrote it into the location it really names;
//! the other functions act on a location `resolve` returned. Keeping the two apart is
//! what lets the broker sit between them: it is shown the real location, and nothing
//! is touched until it agrees.
//!
//! Failures are reported in fixed words (`not found`, `is a directory`), not the
//! operating system's, so a program sees the same message on every platform.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// The largest file `read` returns: the same bound the interpreter puts on any string.
const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// Where `path` points as written, relative to `cwd` if it is not absolute: `.` and
/// `..` are removed from the text, and the filesystem is not consulted.
pub(crate) fn locate(cwd: &Path, path: &str) -> PathBuf {
    let mut place = PathBuf::new();
    for component in cwd.join(path).components() {
        match component {
            Component::CurDir => {}
            // At the root there is nothing above to go to, and `pop` leaves it there.
            Component::ParentDir => {
                place.pop();
            }
            other => place.push(other),
        }
    }
    place
}

/// The real location `path` names, relative to `cwd` if it is not absolute.
///
/// The part of the path that exists is resolved by the operating system, which
/// follows every symbolic link and `..`. Whatever is left does not exist yet, so it
/// can only be the plain names of things to create, and is appended as written. The
/// result therefore has no link left in it to follow and no `..` left to climb: a
/// path that leads out of a directory, by either means, resolves to somewhere that is
/// visibly not beneath it.
pub(crate) fn resolve(cwd: &Path, path: &str) -> Result<PathBuf, String> {
    if path.is_empty() {
        return Err("the path is empty".to_string());
    }
    if path.contains('\0') {
        return Err("the path contains a NUL character".to_string());
    }
    let mut existing = cwd.join(path);
    let mut created: Vec<OsString> = Vec::new();
    // `symlink_metadata` does not follow a final link, so a link that leads nowhere
    // counts as existing here and then fails to resolve below. Treating it as absent
    // would let a write follow it and create a file wherever it points.
    while std::fs::symlink_metadata(&existing).is_err() {
        match existing.components().next_back() {
            Some(Component::Normal(name)) => {
                created.push(name.to_owned());
                existing.pop();
            }
            Some(Component::ParentDir) => {
                return Err("it climbs with `..` through something that does not exist".into())
            }
            _ => return Err("no part of it exists".to_string()),
        }
    }
    let mut real = std::fs::canonicalize(&existing).map_err(|error| {
        let is_link =
            std::fs::symlink_metadata(&existing).is_ok_and(|m| m.file_type().is_symlink());
        if is_link {
            "a symbolic link in it leads nowhere".to_string()
        } else {
            describe(&error)
        }
    })?;
    real.extend(created.into_iter().rev());
    Ok(real)
}

/// The text of the file at `real`.
pub(crate) fn read(real: &Path) -> Result<String, String> {
    let metadata = std::fs::metadata(real).map_err(|e| describe(&e))?;
    if metadata.is_dir() {
        return Err("is a directory".to_string());
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err(format!("is larger than {MAX_FILE_BYTES} bytes"));
    }
    let bytes = std::fs::read(real).map_err(|e| describe(&e))?;
    String::from_utf8(bytes).map_err(|_| "is not UTF-8 text".to_string())
}

/// Write `text` to the file at `real`, creating the directories above it.
pub(crate) fn write(real: &Path, text: &str) -> Result<(), String> {
    if real.is_dir() {
        return Err("is a directory".to_string());
    }
    if let Some(parent) = real.parent() {
        std::fs::create_dir_all(parent).map_err(|e| describe(&e))?;
    }
    std::fs::write(real, text).map_err(|e| describe(&e))
}

/// The names in the directory at `real`, sorted, each directory's ending in `/`.
pub(crate) fn list(real: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(real).map_err(|e| describe(&e))? {
        let entry = entry.map_err(|e| describe(&e))?;
        let mut name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            name.push('/');
        }
        names.push(name);
    }
    // The operating system lists in whatever order it likes; a program should not
    // behave differently for it.
    names.sort();
    Ok(names)
}

/// Whether something is at `real`.
pub(crate) fn exists(real: &Path) -> bool {
    std::fs::symlink_metadata(real).is_ok()
}

/// An I/O failure in fixed words.
fn describe(error: &std::io::Error) -> String {
    match error.kind() {
        ErrorKind::NotFound => "not found".to_string(),
        ErrorKind::PermissionDenied => "permission denied".to_string(),
        ErrorKind::IsADirectory => "is a directory".to_string(),
        ErrorKind::NotADirectory => "is not a directory".to_string(),
        ErrorKind::InvalidData => "is not UTF-8 text".to_string(),
        ErrorKind::StorageFull => "the disk is full".to_string(),
        ErrorKind::ReadOnlyFilesystem => "the filesystem is read-only".to_string(),
        kind => format!("failed ({kind:?})"),
    }
}
