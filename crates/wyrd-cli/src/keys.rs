//! Where a recording's key is kept, and `wyrd journal shred`, which destroys it (M35,
//! §13.4, ADR-0044).
//!
//! A run that records a payload carrying a label seals it under a key made for that run:
//! 32 random bytes, kept in a file of their own in a key directory (`.wyrd/keys`, unless
//! `--keys <dir>` names another) and never in the journal or the ledger, which name the
//! key by an id. Whoever holds the file reads what the run sealed, and nobody else does.
//!
//! Nothing here proves a key is gone. A key file that was copied, backed up, synced, or
//! kept by a filesystem that never overwrites in place outlives its deletion. `shred`
//! says what it did, and the documents say what that does not show.

use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use weft_journal::{
    is_key_id, read_tail, Cipher, Journal, Key, Keyring, Record, Sealer, Tombstone, Writer,
};
use zeroize::{Zeroize, Zeroizing};

use crate::journal::{plural, utc};
use crate::ledger::LEDGERS;
use crate::VERSION;

/// Where keys are kept unless the operator says otherwise: beside the store and the
/// ledgers, in the directory the run is made from.
pub const KEYS: &str = ".wyrd/keys";

/// The cipher sealed payloads are sealed with: the host's ChaCha20-Poly1305.
fn cipher() -> Cipher {
    Cipher {
        seal: weft_host::seal::seal,
        open: weft_host::seal::open,
    }
}

/// A key directory, and the key of the run it is lent to, once that run has one.
///
/// A run's journal and its ledger are given the same `Keys`, so they seal under one key
/// and name a payload alike. The key is made the first time either asks, and kept on
/// disk before it is given: nothing is ever sealed under a key that is not kept.
#[derive(Clone, Debug)]
pub struct Keys {
    dir: PathBuf,
    /// The run's key, or why none could be kept: settled once, at the first payload the
    /// run seals.
    held: Arc<Mutex<Option<Result<Sealer, String>>>>,
}

/// What became of opening a journal's sealed payloads with the key directory.
#[derive(Debug)]
pub(crate) enum Opened {
    /// The file names no key: nothing in it is sealed.
    Plain,
    /// Its key was found, and each sealed payload opened under it and is what its name
    /// says: how many.
    Open(usize),
    /// Its key was destroyed, and nothing is opened under it.
    Destroyed(Gone),
    /// Its key is not in the directory, and nothing says it was destroyed.
    Missing,
    /// The key file is not this key's, or a sealed payload does not open under it.
    Wrong(String),
}

/// What says a key was destroyed: the tombstone of the record read, or, where the record
/// holds none yet, the marker the destruction left in the key directory (a run's journal
/// and its ledger are under one key, and each is given its tombstone by a `shred` of its
/// own).
#[derive(Debug)]
pub(crate) struct Gone {
    /// When it was destroyed, in milliseconds since the Unix epoch.
    pub(crate) at_ms: i64,
    /// Who destroyed it: a principal chain.
    pub(crate) by: String,
    /// Under what authority, in the operator's words.
    pub(crate) authority: String,
    /// Whether the record itself says so, in a tombstone.
    pub(crate) marked: bool,
    /// A key file by the key's name found in the directory all the same: a copy that
    /// was kept or put back.
    pub(crate) kept: Option<PathBuf>,
}

impl Gone {
    /// When, by whom, and under what authority, as a sentence's end.
    pub(crate) fn said(&self) -> String {
        format!(
            "destroyed {} by {}, under: {}",
            utc(self.at_ms),
            self.by,
            self.authority
        )
    }
}

impl Keys {
    /// The key directory `dir`.
    #[must_use]
    pub fn in_dir(dir: impl Into<PathBuf>) -> Self {
        Keys {
            dir: dir.into(),
            held: Arc::default(),
        }
    }

    /// The key directory `--keys` names, or [`KEYS`].
    #[must_use]
    pub fn at(given: Option<&str>) -> Self {
        Keys::in_dir(given.unwrap_or(KEYS))
    }

    /// The same directory, with no key yet: each run has a key of its own.
    #[must_use]
    pub fn fresh(&self) -> Self {
        Keys::in_dir(&self.dir)
    }

    /// The directory, as a report shows it.
    pub(crate) fn shown(&self) -> String {
        self.dir.display().to_string()
    }

    /// The file the key `id` is kept in, or one of the markers its destruction leaves
    /// (`shredding`, `shredded`). Written with `/`, as a ledger's path is, so that a
    /// report reads alike on every system.
    fn file(&self, id: &str, kind: &str) -> PathBuf {
        let dir = self.dir.display().to_string();
        let dir = dir.trim_end_matches(['/', '\\']);
        PathBuf::from(format!("{dir}/{id}.{kind}"))
    }

    /// The key the run made, by its id, and the file it is kept in, if the run sealed
    /// anything.
    pub(crate) fn made(&self) -> Option<(String, PathBuf)> {
        let held = self.held.lock().ok()?;
        let id = held.as_ref()?.as_ref().ok()?.key().id();
        drop(held);
        Some(self.named(&id))
    }

    /// The key `id`, and the file it is kept in here.
    pub(crate) fn named(&self, id: &str) -> (String, PathBuf) {
        (id.to_string(), self.file(id, "key"))
    }

    /// Whether the run asked for a key and none could be kept.
    fn unkept(&self) -> bool {
        self.held
            .lock()
            .is_ok_and(|held| matches!(held.as_ref(), Some(Err(_))))
    }

    /// Make a key and keep it: its file is written and synced before the key is given.
    fn make(&self) -> Result<Sealer, String> {
        let mut bytes = weft_host::seal::random_key()?;
        let key = Key::from_bytes(bytes);
        bytes.zeroize();
        let dir = &self.dir;
        if !dir.is_dir() {
            std::fs::create_dir_all(dir).map_err(|e| {
                format!(
                    "could not make the directory for keys, `{}`: {e} (`--keys <dir>` names \
                     another)",
                    dir.display()
                )
            })?;
            private(dir);
            // Everything in a key directory this toolchain makes is ignored by git, so a
            // key is not committed by accident.
            std::fs::write(dir.join(".gitignore"), "*\n")
                .map_err(|e| format!("could not write `{}/.gitignore`: {e}", dir.display()))?;
        }
        let path = self.file(&key.id(), "key");
        let unkept = |e: io::Error| {
            format!(
                "could not write the key file `{}`: {e} (`--keys <dir>` names another place)",
                path.display()
            )
        };
        let mut file = new_private_file(&path).map_err(unkept)?;
        let written = file
            .write_all(key.to_text().as_bytes())
            .and_then(|()| file.sync_all());
        if let Err(e) = written {
            drop(file);
            let _ = std::fs::remove_file(&path); // nothing half a key is left behind
            return Err(unkept(e));
        }
        Ok(Sealer::new(key, cipher()))
    }

    /// The key `id`, if its file is in the directory.
    ///
    /// # Errors
    ///
    /// Returns why a file that is there is not that key's.
    pub(crate) fn find(&self, id: &str) -> Result<Option<Sealer>, String> {
        if !is_key_id(id) {
            return Err(format!("`{id}` is not a key's id"));
        }
        let path = self.file(id, "key");
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => Zeroizing::new(text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(format!(
                    "the key file `{}` could not be read: {e}",
                    path.display()
                ))
            }
        };
        let key = Key::from_text(&text)
            .ok_or_else(|| format!("`{}` is not a key file", path.display()))?;
        if key.id() != id {
            return Err(format!(
                "`{}` does not hold the key `{id}`: it holds another",
                path.display()
            ));
        }
        Ok(Some(Sealer::new(key, cipher())))
    }

    /// What says the key `journal` is sealed under was destroyed, if anything does: the
    /// record's own tombstone, or the marker its destruction left in the directory.
    pub(crate) fn gone(&self, journal: &Journal) -> Option<Gone> {
        let id = journal.key.as_deref()?;
        let (at_ms, by, authority, marked) = if let Some(said) = &journal.tombstone {
            (said.at_ms, said.by.clone(), said.authority.clone(), true)
        } else {
            let said = marker(&self.file(id, "shredded"), id).ok()??;
            (said.at_ms, said.by, said.authority, false)
        };
        // Only a file that holds this key is a copy of it: one that holds another key
        // under its name contradicts nothing.
        let kept = matches!(self.find(id), Ok(Some(_))).then(|| self.file(id, "key"));
        Some(Gone {
            at_ms,
            by,
            authority,
            marked,
            kept,
        })
    }

    /// Open `journal`'s sealed payloads with its key, if the key is in the directory. A
    /// key that was destroyed is not looked for, whatever the directory holds.
    pub(crate) fn open(&self, journal: &mut Journal) -> Opened {
        let Some(id) = journal.key.clone() else {
            return Opened::Plain;
        };
        if let Some(gone) = self.gone(journal) {
            return Opened::Destroyed(gone);
        }
        match self.find(&id) {
            Ok(Some(sealer)) => match journal.open(&sealer) {
                Ok(opened) => Opened::Open(opened),
                Err(why) => Opened::Wrong(why),
            },
            Ok(None) => Opened::Missing,
            Err(why) => Opened::Wrong(why),
        }
    }

    /// Why what `journal` sealed cannot be read here, in words, and the flag that would
    /// let it be read, as data, where one would. `None` for a journal that is open, or
    /// that seals nothing.
    pub(crate) fn locked(&self, journal: &Journal, opened: &Opened) -> Option<(String, Value)> {
        let id = journal.key.as_deref()?;
        match opened {
            Opened::Plain | Opened::Open(_) => None,
            Opened::Destroyed(gone) => Some((
                format!(
                    "its key `{id}` was {}. What it sealed cannot be read again",
                    gone.said()
                ),
                Value::Null,
            )),
            Opened::Missing => Some((
                format!(
                    "it is sealed under the key `{id}`, which is not in `{}`: `--keys <dir>` \
                     names the directory that holds it",
                    self.shown()
                ),
                json!({
                    "description": "name the directory that holds the key",
                    "flag": "--keys",
                    "value": "<dir>",
                }),
            )),
            Opened::Wrong(why) => Some((why.clone(), Value::Null)),
        }
    }
}

impl Keyring for Keys {
    fn sealer(&mut self) -> Result<Sealer, String> {
        let mut held = self
            .held
            .lock()
            .map_err(|_| "the run's key was being made when the run failed".to_string())?;
        if let Some(settled) = held.as_ref() {
            return settled.clone();
        }
        let made = self.make();
        *held = Some(made.clone());
        made
    }
}

/// Give a recording the run's keys, if the run has anywhere to keep one.
pub(crate) fn lend<H: wyrd_eval::Host, W: Write>(
    recorder: weft_journal::Recorder<H, W>,
    keys: Option<&Keys>,
) -> weft_journal::Recorder<H, W> {
    match keys {
        Some(keys) => recorder.with_keys(Box::new(keys.clone())),
        None => recorder,
    }
}

/// Add to a run's report the key it sealed under, if it sealed anything: its id, and the
/// file it is kept in. A run that was stopped because its key could not be kept is given
/// its repair instead: the flag that names another place for one.
pub(crate) fn with_key(report: String, json: bool, keys: Option<&Keys>) -> String {
    if keys.is_some_and(Keys::unkept) {
        return with_repair(report, json);
    }
    under_key(report, json, keys.and_then(Keys::made))
}

/// The repair of a run that could not keep its key, added to its report.
fn with_repair(report: String, json: bool) -> String {
    const REPAIR: &str = "keep the run's key in a directory that can be written";
    if json {
        if let Ok(Value::Object(mut facts)) = serde_json::from_str(&report) {
            facts.entry("repair").or_insert_with(
                || json!({ "description": REPAIR, "flag": "--keys", "value": "<dir>" }),
            );
            return Value::Object(facts).to_string();
        }
        return report;
    }
    format!("{report}  repair: {REPAIR}: `--keys <dir>`\n")
}

/// Add to a run's report the key its record is sealed under, if it is under one: the
/// key's id, and the file it is kept in.
pub(crate) fn under_key(report: String, json: bool, key: Option<(String, PathBuf)>) -> String {
    let Some((id, file)) = key else {
        return report;
    };
    if json {
        if let Ok(Value::Object(mut facts)) = serde_json::from_str(&report) {
            facts.insert(
                "sealed".into(),
                json!({ "key": id, "file": file.display().to_string() }),
            );
            return Value::Object(facts).to_string();
        }
        return report;
    }
    format!(
        "{report}sealed: what carried a label is recorded under the key {id}, kept in {}\n",
        file.display()
    )
}

/// Keep a directory this toolchain made to its owner, where the system has such a thing.
#[cfg(unix)]
fn private(dir: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
}

/// Keep a directory this toolchain made to its owner, where the system has such a thing:
/// here it takes the permissions of the directory it is made in.
#[cfg(not(unix))]
fn private(_dir: &Path) {}

/// A new file only its owner reads, where the system has such a thing. It fails if the
/// file is there already: a key file is never written over.
fn new_private_file(path: &Path) -> io::Result<std::fs::File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

// --- wyrd journal shred --------------------------------------------------------------

/// What a key's destruction leaves in the key directory, in place of the key: who
/// destroyed it, when, and under what authority. Each record sealed under the key takes
/// its tombstone from this, so a run's journal and its ledger say the same.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Marker {
    /// The marker's format and version: `wyrd.key.shred.v0`.
    schema: String,
    /// The id of the key destroyed.
    key: String,
    /// When, in milliseconds since the Unix epoch.
    at_ms: i64,
    /// Who destroyed it: a principal chain.
    by: String,
    /// Under what authority, in the operator's words.
    authority: String,
    /// The toolchain that destroyed it.
    wyrd: String,
}

/// The format of a marker.
const MARKER: &str = "wyrd.key.shred.v0";

/// The marker of the key `id`, read from `path`, if one is there.
fn marker(path: &Path, id: &str) -> Result<Option<Marker>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("`{}` could not be read: {e}", path.display())),
    };
    let marker: Marker = serde_json::from_str(&text).map_err(|e| {
        format!(
            "`{}` is not a marker of a destroyed key: {e}",
            path.display()
        )
    })?;
    if marker.schema != MARKER {
        return Err(format!(
            "`{}` is not a marker this toolchain reads: it reads {MARKER}",
            path.display()
        ));
    }
    if marker.key != id {
        return Err(format!(
            "`{}` is the marker of another key, `{}`",
            path.display(),
            marker.key
        ));
    }
    Ok(Some(marker))
}

/// Why a file was not shredded.
struct Refused {
    /// One word for it, in the report's `why`.
    why: &'static str,
    reason: String,
    /// The flags that would let it be, as data, where there are any.
    repair: Value,
}

impl Refused {
    fn plain(why: &'static str, reason: impl Into<String>) -> Self {
        Refused {
            why,
            reason: reason.into(),
            repair: Value::Null,
        }
    }
}

/// What `wyrd journal shred` did.
struct Shredded {
    /// `shredded`: this command destroyed the key and wrote the tombstone. `marked`: the
    /// key was destroyed before, through another record of the run, and this command
    /// wrote the tombstone. `already`: the file held its tombstone, and nothing was done.
    status: &'static str,
    tombstone: Tombstone,
    /// The key file this command overwrote and deleted, if it did.
    destroyed: Option<PathBuf>,
    records: usize,
    head: String,
    /// The ledgers in `.wyrd/ledger` that name the key and hold no tombstone yet.
    also: Vec<PathBuf>,
}

/// Destroy the key the record at `path` is sealed under, and append a tombstone that says
/// what was sealed under it, when it was destroyed, by whom, and under what authority
/// (§13.4). `by` and `authority` are needed to destroy a key; a record whose key was
/// destroyed already, through the run's other record, takes its tombstone from what was
/// said then. Returns the report and whether nothing was done.
#[must_use]
pub fn shred_report(
    path: &str,
    bytes: &[u8],
    by: Option<&str>,
    authority: Option<&str>,
    keys: &Keys,
    json: bool,
) -> (String, bool) {
    match shred(path, bytes, by, authority, keys) {
        Ok(done) => (done.report(path, keys, json), false),
        Err(refused) => (refused.report(path, json), true),
    }
}

fn shred(
    path: &str,
    bytes: &[u8],
    by: Option<&str>,
    authority: Option<&str>,
    keys: &Keys,
) -> Result<Shredded, Refused> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| Refused::plain("broken", "the file is not UTF-8 text"))?;
    // A line the run was writing when it stopped is not a record, as for a resumption.
    let (journal, kept) = read_tail(text)
        .map_err(|broken| Refused::plain("broken", format!("the file is broken at {broken}")))?;
    let Some(id) = journal.key.clone() else {
        let clear = journal.in_the_clear().map_or_else(String::new, |event| {
            format!(
                ". It was recorded before payloads that carry a label were sealed, and keeps \
                 them in the clear (event {event} is the first): no command takes them out of \
                 it"
            )
        });
        return Err(Refused::plain(
            "unsealed",
            format!(
                "it names no key: nothing in it is sealed, so there is no key to destroy{clear}"
            ),
        ));
    };
    if let Some(tombstone) = journal.tombstone.clone() {
        // The file says its key is gone already. A key file found by that key's name
        // was kept or put back since: it is destroyed again, under what the tombstone
        // says, and nothing is written, since nothing follows a tombstone.
        return Ok(Shredded {
            status: "already",
            tombstone,
            destroyed: destroy_again(&id, keys)?,
            records: journal.records,
            head: journal.head.clone(),
            also: others(&id, path),
        });
    }
    let (marker, destroyed) = destroy(&id, by, authority, keys)?;
    let tombstone = Tombstone {
        key: id.clone(),
        at_ms: marker.at_ms,
        by: marker.by,
        authority: marker.authority,
        payloads: journal.keyed,
        labels: journal.sealed_labels(),
        wyrd: VERSION.to_string(),
    };
    let unwritable = |e: io::Error| {
        Refused::plain(
            "unwritable",
            format!(
                "the key `{id}` is destroyed, and the tombstone could not be written to \
                 `{path}`: {e}. Run the command again to write it"
            ),
        )
    };
    let mut file = OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(unwritable)?;
    file.set_len(u64::try_from(kept).unwrap_or(u64::MAX))
        .and_then(|()| file.seek(SeekFrom::End(0)))
        .map_err(unwritable)?;
    let mut writer = Writer::continuing(&mut file, &journal).map_err(unwritable)?;
    writer
        .write(&Record::Tombstone(tombstone.clone()))
        .and_then(|()| writer.flush())
        .map_err(unwritable)?;
    let (records, head) = (journal.records + 1, writer.head());
    drop(writer);
    file.sync_all().map_err(unwritable)?;
    Ok(Shredded {
        status: if destroyed.is_some() {
            "shredded"
        } else {
            "marked"
        },
        tombstone,
        destroyed,
        records,
        head,
        also: others(&id, path),
    })
}

/// Destroy the key `id`: say so in a marker first, then overwrite its file, sync it, and
/// delete it. Gives the marker, and the file destroyed if this call destroyed one. A key
/// destroyed before, or one whose destruction was begun and not finished, is taken from
/// where it stands.
fn destroy(
    id: &str,
    by: Option<&str>,
    authority: Option<&str>,
    keys: &Keys,
) -> Result<(Marker, Option<PathBuf>), Refused> {
    let key_file = keys.file(id, "key");
    let (shredding, shredded) = (keys.file(id, "shredding"), keys.file(id, "shredded"));
    let unread = |why: String| Refused::plain("unreadable", why);
    if let Some(done) = marker(&shredded, id).map_err(unread)? {
        // Destroyed before, through the run's other record.
        return Ok((done, destroy_again(id, keys)?));
    }
    let marker = if let Some(begun) = marker(&shredding, id).map_err(unread)? {
        begun
    } else {
        begin(id, by, authority, keys)?
    };
    // From here the key's destruction has been said, and it is finished whatever stopped
    // it before: the file is this key's (held to its id before the marker was written),
    // or what an overwrite that was cut short left of it.
    let destroyed = key_file.is_file();
    if destroyed {
        erase(&key_file).map_err(|e| unfinished("the key file could not be destroyed", &e))?;
    }
    std::fs::rename(&shredding, &shredded).map_err(|e| {
        unfinished(
            "the key is destroyed, and its marker could not be renamed",
            &e,
        )
    })?;
    Ok((marker, destroyed.then_some(key_file)))
}

/// Why a destruction that was begun stopped short of its end.
fn unfinished(what: &str, e: &io::Error) -> Refused {
    Refused::plain(
        "unwritable",
        format!("{what}: {e}. Run the command again to finish"),
    )
}

/// Begin destroying the key `id`: hold its file to its id, then say who destroys it and
/// under what authority in a marker, written and synced before anything is destroyed.
fn begin(
    id: &str,
    by: Option<&str>,
    authority: Option<&str>,
    keys: &Keys,
) -> Result<Marker, Refused> {
    if !keys.file(id, "key").is_file() {
        return Err(Refused {
            why: "no-key",
            reason: format!(
                "the key `{id}` is not in `{}`, and nothing there says it was destroyed: \
                 nothing was done, and no tombstone was written, since this command cannot \
                 say the key is gone. `--keys <dir>` names the directory that holds it",
                keys.shown()
            ),
            repair: json!({
                "description": "name the directory that holds the key",
                "flag": "--keys",
                "value": "<dir>",
            }),
        });
    }
    let (Some(by), Some(authority)) = (by, authority) else {
        return Err(Refused {
            why: "unsaid",
            reason: "a tombstone says who destroyed the key and under what authority: say \
                     both, with `--as <principal>` and `--authority <text>`. Nothing was done"
                .to_string(),
            repair: json!({
                "description": "say who destroys the key, and under what authority",
                "flags": ["--as", "--authority"],
            }),
        });
    };
    let by = wyrd_eval::Principal::parse(by)
        .map_err(|why| Refused::plain("principal", format!("--as: {why}")))?;
    if authority.trim().is_empty() {
        return Err(Refused::plain(
            "unsaid",
            "--authority is empty: say under what authority the key is destroyed",
        ));
    }
    // The file has to be this key's: a tombstone never speaks of another's.
    keys.find(id)
        .map_err(|why| Refused::plain("wrong-key", format!("{why}. Nothing was done")))?;
    let marker = Marker {
        schema: MARKER.to_string(),
        key: id.to_string(),
        at_ms: now_ms(),
        by: by.to_string(),
        authority: authority.to_string(),
        wyrd: VERSION.to_string(),
    };
    let text = serde_json::to_string(&marker).unwrap_or_default();
    let shredding = keys.file(id, "shredding");
    new_private_file(&shredding)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_all()
        })
        .map_err(|e| {
            Refused::plain(
                "unwritable",
                format!(
                    "`{}` could not be written: {e}. Nothing was destroyed",
                    shredding.display()
                ),
            )
        })?;
    Ok(marker)
}

/// Destroy a key file found by the name of a key that was destroyed before: a copy that
/// was kept or put back. Only a file that holds that key is touched: one that holds
/// something else under its name is not the key, and is left as it is. Gives the file,
/// if one was destroyed.
fn destroy_again(id: &str, keys: &Keys) -> Result<Option<PathBuf>, Refused> {
    if !matches!(keys.find(id), Ok(Some(_))) {
        return Ok(None);
    }
    let file = keys.file(id, "key");
    erase(&file).map_err(|e| unfinished("the key file could not be destroyed", &e))?;
    Ok(Some(file))
}

/// Overwrite a key file with zeros, sync it, and delete it. Whether the bytes it held
/// are gone from the disk is the filesystem's and the device's to say, not this
/// function's.
fn erase(path: &Path) -> io::Result<()> {
    let len = usize::try_from(std::fs::metadata(path)?.len()).unwrap_or(0);
    let mut file = OpenOptions::new().write(true).open(path)?;
    file.write_all(&vec![0_u8; len])?;
    file.sync_all()?;
    drop(file);
    std::fs::remove_file(path)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// The ledgers in `.wyrd/ledger` that name the key `id` and hold no tombstone, other than
/// the file at `path`: the run's other record, which is marked by shredding it too.
fn others(id: &str, path: &str) -> Vec<PathBuf> {
    let this = std::fs::canonicalize(path).ok();
    crate::ledger::newest_first(Path::new(LEDGERS))
        .into_iter()
        .filter(|ledger| std::fs::canonicalize(ledger).ok() != this)
        .filter(|ledger| {
            let Ok(text) = std::fs::read_to_string(ledger) else {
                return false;
            };
            text.contains(id)
                && read_tail(&text).is_ok_and(|(journal, _)| {
                    journal.key.as_deref() == Some(id) && journal.tombstone.is_none()
                })
        })
        .collect()
}

/// A tombstone, as a report gives it.
pub(crate) fn tombstone_json(tombstone: &Tombstone) -> Value {
    json!({
        "key": tombstone.key,
        "at_ms": tombstone.at_ms,
        "by": tombstone.by,
        "authority": tombstone.authority,
        "payloads": tombstone.payloads,
        "labels": tombstone.labels,
        "wyrd": tombstone.wyrd,
    })
}

/// The same, in a sentence: what was sealed, and who destroyed its key, when, and under
/// what authority.
pub(crate) fn tombstone_line(tombstone: &Tombstone) -> String {
    let labels = if tombstone.labels.is_empty() {
        String::new()
    } else {
        format!(" carrying {{{}}}", tombstone.labels.join(", "))
    };
    format!(
        "{}{labels}, under the key `{}`, destroyed {} by {}, under: {}",
        plural(tombstone.payloads, "sealed payload"),
        tombstone.key,
        utc(tombstone.at_ms),
        tombstone.by,
        tombstone.authority
    )
}

/// What destroying a key file shows, and what it does not.
const LIMITS: &str = "without the key, what was sealed cannot be read, and a keyed hash cannot \
                      be held against a guess. A copy of the key file (a backup, a synced \
                      folder, a filesystem that keeps old blocks) is not reached, and what the \
                      record keeps in the clear is still in it: paths, sizes, times, label \
                      names\n";

impl Shredded {
    fn report(&self, path: &str, keys: &Keys, json: bool) -> String {
        let command = |ledger: &PathBuf| format!("wyrd journal shred {}", ledger.display());
        if json {
            let also: Vec<Value> = self
                .also
                .iter()
                .map(|ledger| json!({ "path": ledger.display().to_string(), "command": command(ledger) }))
                .collect();
            return json!({
                "schema": "wyrd.journal.shred.v0",
                "journal": path,
                "ok": true,
                "status": self.status,
                "key": self.tombstone.key,
                "keys": keys.shown(),
                "destroyed": self.destroyed.as_ref().map(|file| file.display().to_string()),
                "tombstone": tombstone_json(&self.tombstone),
                "records": self.records,
                "head": self.head,
                "also": also,
            })
            .to_string();
        }
        let mut out = String::new();
        match (self.status, &self.destroyed) {
            ("already", None) => {
                let _ = writeln!(
                    out,
                    "{path}: its key was destroyed already; nothing was done"
                );
            }
            ("already", Some(file)) => {
                let _ = writeln!(
                    out,
                    "{path}: it says its key was destroyed already, and the key file {} was \
                     there all the same; it was overwritten and deleted",
                    file.display()
                );
            }
            (_, Some(file)) => {
                let _ = writeln!(
                    out,
                    "{path}: the key file {} was overwritten and deleted",
                    file.display()
                );
            }
            (_, None) => {
                let _ = writeln!(
                    out,
                    "{path}: its key was destroyed before, through another record of the run; \
                     this one now says so"
                );
            }
        }
        let _ = writeln!(out, "tombstone: {}", tombstone_line(&self.tombstone));
        let _ = writeln!(out, "head {}", self.head);
        out.push_str(LIMITS);
        for ledger in &self.also {
            let _ = writeln!(
                out,
                "{} names the same key and does not say it was destroyed: `{}` marks it",
                ledger.display(),
                command(ledger)
            );
        }
        out
    }
}

impl Refused {
    fn report(&self, path: &str, json: bool) -> String {
        if json {
            return json!({
                "schema": "wyrd.journal.shred.v0",
                "journal": path,
                "ok": false,
                "status": "refused",
                "why": self.why,
                "reason": self.reason,
                "repair": self.repair,
            })
            .to_string();
        }
        format!("{path}: not shredded: {}\n", self.reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty directory of one test's own, under the system's temporary one.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wyrd-keys-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        dir
    }

    #[test]
    fn a_key_file_is_never_written_over() {
        let dir = scratch("never-written-over");
        let path = dir.join("a.key");
        let mut first = new_private_file(&path).expect("a new file");
        first.write_all(b"the first key").expect("write it");
        drop(first);
        // A second key under the same name is refused, and the first is as it was.
        let again = new_private_file(&path).expect_err("the file is there already");
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).expect("read it"), b"the first key");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path)
                .expect("its metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "only its owner reads a key file");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_runs_made_from_the_same_options_have_a_key_each() {
        let dir = scratch("a-key-each");
        let mut options = crate::RunOptions::new("main");
        options.keys = Some(Keys::in_dir(&dir));
        // `run_report` makes each run's options from those it is given. A library that
        // runs twice with one set of options gets two runs, and two keys.
        let first = options.for_one_run().keys.expect("the first run's keys");
        let mut second = options.for_one_run().keys.expect("the second run's keys");
        // A run's journal and its ledger are each lent its keys, and share one key.
        let (mut journal, mut ledger) = (first.clone(), first.clone());
        let one = journal.sealer().expect("the first run's key").key().id();
        let again = ledger.sealer().expect("the first run's key").key().id();
        assert_eq!(one, again, "a run's journal and ledger are under one key");
        let two = second.sealer().expect("the second run's key").key().id();
        assert_ne!(one, two, "two runs made from the same options share a key");
        // Both are kept in the one directory the options name.
        assert_eq!(first.made().map(|(id, _)| id), Some(one.clone()));
        assert!(dir.join(format!("{one}.key")).is_file());
        assert!(dir.join(format!("{two}.key")).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
