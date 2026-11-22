//! Windows paths, read by Windows rules wherever this crate is built (M23).
//!
//! The broker confines a program by asking whether a path is beneath a granted one, a
//! component at a time. Built for Windows, `std::path` answers that by Windows rules.
//! Built for a target whose own `Path` knows only `/` — a WebAssembly component — the
//! paths a Windows host answers would read as single components, and every one of them
//! would be refused. So the broker reads a path written the Windows way with this
//! module, which follows the standard library's own Windows parsing: the prefixes it
//! recognizes (and how it compares them), the separators each allows, and the
//! components it keeps. A test on Windows holds it to `std::path` there, case by case.

/// A path's prefix, as `std::path::Prefix` parses it. Two paths' prefixes are compared
/// by this, not by how they were written: a drive's letter in either case is one drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Prefix<'a> {
    /// `\\?\name`
    Verbatim(&'a [u8]),
    /// `\\?\UNC\server\share`
    VerbatimUnc(&'a [u8], &'a [u8]),
    /// `\\?\C:`
    VerbatimDisk(u8),
    /// `\\.\device`
    DeviceNs(&'a [u8]),
    /// `\\server\share`
    Unc(&'a [u8], &'a [u8]),
    /// `C:`
    Disk(u8),
}

impl Prefix<'_> {
    /// How many bytes of the path the prefix takes.
    fn len(self) -> usize {
        let share = |share: &[u8]| if share.is_empty() { 0 } else { 1 + share.len() };
        match self {
            Prefix::Verbatim(name) | Prefix::DeviceNs(name) => 4 + name.len(),
            Prefix::VerbatimUnc(server, share_name) => 8 + server.len() + share(share_name),
            Prefix::VerbatimDisk(_) => 6,
            Prefix::Unc(server, share_name) => 2 + server.len() + share(share_name),
            Prefix::Disk(_) => 2,
        }
    }

    /// Whether the path is verbatim: no `/` as a separator, no `.` removed.
    fn is_verbatim(self) -> bool {
        matches!(
            self,
            Prefix::Verbatim(_) | Prefix::VerbatimUnc(..) | Prefix::VerbatimDisk(_)
        )
    }

    /// Whether the prefix stands for a root as well: all but a bare drive.
    fn has_implicit_root(self) -> bool {
        !matches!(self, Prefix::Disk(_))
    }
}

fn is_sep(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

/// Whether `path` is written the Windows way: a drive, or `\\`. A host that is not
/// Windows never answers such a path, since an absolute path there begins with `/`.
pub(crate) fn written(path: &str) -> bool {
    let bytes = path.as_bytes();
    matches!(bytes, [drive, b':', ..] if drive.is_ascii_alphabetic()) || bytes.starts_with(br"\\")
}

/// Whether `place` is `root` or beneath it, by Windows rules: `std::path::Path::
/// starts_with` as built for Windows.
pub(crate) fn beneath(place: &str, root: &str) -> bool {
    let mut place = Components::new(place.as_bytes());
    Components::new(root.as_bytes()).all(|component| place.next() == Some(component))
}

/// The prefix a path begins with, if any, as the standard library parses it: in the
/// first eight bytes `/` is read as `\`, except that a verbatim prefix must be written
/// with `\`.
fn parse_prefix(path: &[u8]) -> Option<Prefix<'_>> {
    let normal: Vec<u8> = path
        .iter()
        .take(8)
        .map(|&byte| if byte == b'/' { b'\\' } else { byte })
        .collect();
    let from = |at: usize, text: &[u8]| normal.get(at..).is_some_and(|rest| rest.starts_with(text));
    if !from(0, br"\\") {
        return parse_drive(path).map(Prefix::Disk);
    }
    if from(2, br"?\") && !path[..4].contains(&b'/') {
        if from(4, br"UNC\") {
            let (server, rest) = next_component(&path[8..], true);
            let (share, _) = next_component(rest, true);
            return Some(Prefix::VerbatimUnc(server, share));
        }
        let rest = &path[4..];
        if let Some(drive) = parse_drive_exact(rest) {
            return Some(Prefix::VerbatimDisk(drive));
        }
        let (name, _) = next_component(rest, true);
        return Some(Prefix::Verbatim(name));
    }
    if from(2, br".\") {
        let (device, _) = next_component(&path[4..], false);
        return Some(Prefix::DeviceNs(device));
    }
    let (server, rest) = next_component(&path[2..], false);
    let (share, _) = next_component(rest, false);
    (!server.is_empty() && !share.is_empty()).then_some(Prefix::Unc(server, share))
}

/// A drive at the start of `path`, its letter in upper case.
fn parse_drive(path: &[u8]) -> Option<u8> {
    match path {
        [drive, b':', ..] if drive.is_ascii_alphabetic() => Some(drive.to_ascii_uppercase()),
        _ => None,
    }
}

/// A drive that is all there is before a separator or the end.
fn parse_drive_exact(path: &[u8]) -> Option<u8> {
    if path.get(2).is_none_or(|&byte| is_sep(byte)) {
        parse_drive(path)
    } else {
        None
    }
}

/// The component before the first separator, and what follows that separator. A
/// verbatim path's only separator is `\`.
fn next_component(path: &[u8], verbatim: bool) -> (&[u8], &[u8]) {
    let separator = |byte: u8| {
        if verbatim {
            byte == b'\\'
        } else {
            is_sep(byte)
        }
    };
    match path.iter().position(|&byte| separator(byte)) {
        Some(at) => (&path[..at], &path[at + 1..]),
        None => (path, &[]),
    }
}

/// One component of a path, compared as `std::path::Component` compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Component<'a> {
    Prefix(Prefix<'a>),
    RootDir,
    CurDir,
    ParentDir,
    Normal(&'a [u8]),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Prefix,
    StartDir,
    Body,
    Done,
}

/// A path's components from the front, as `std::path::Components` yields them.
struct Components<'a> {
    path: &'a [u8],
    prefix: Option<Prefix<'a>>,
    has_physical_root: bool,
    state: State,
}

impl<'a> Components<'a> {
    fn new(path: &'a [u8]) -> Self {
        let prefix = parse_prefix(path);
        let after = prefix.map_or(path, |prefix| &path[prefix.len().min(path.len())..]);
        Components {
            path,
            prefix,
            has_physical_root: after.first().is_some_and(|&byte| is_sep(byte)),
            state: State::Prefix,
        }
    }

    fn verbatim(&self) -> bool {
        self.prefix.is_some_and(Prefix::is_verbatim)
    }

    fn separator(&self, byte: u8) -> bool {
        if self.verbatim() {
            byte == b'\\'
        } else {
            is_sep(byte)
        }
    }

    fn has_root(&self) -> bool {
        self.has_physical_root || self.prefix.is_some_and(Prefix::has_implicit_root)
    }

    /// Whether a relative path begins with `.`, which is kept as a component there.
    fn include_cur_dir(&self) -> bool {
        if self.has_root() {
            return false;
        }
        match self.path {
            [b'.'] => true,
            [b'.', byte, ..] => self.separator(*byte),
            _ => false,
        }
    }

    fn single(&self, component: &'a [u8]) -> Option<Component<'a>> {
        match component {
            b"." if self.verbatim() => Some(Component::CurDir),
            b"." | b"" => None,
            b".." => Some(Component::ParentDir),
            _ => Some(Component::Normal(component)),
        }
    }
}

impl<'a> Iterator for Components<'a> {
    type Item = Component<'a>;

    fn next(&mut self) -> Option<Component<'a>> {
        loop {
            match self.state {
                State::Prefix => {
                    self.state = State::StartDir;
                    if let Some(prefix) = self.prefix {
                        let len = prefix.len().min(self.path.len());
                        if len > 0 {
                            self.path = &self.path[len..];
                            return Some(Component::Prefix(prefix));
                        }
                    }
                }
                State::StartDir => {
                    self.state = State::Body;
                    if self.has_physical_root {
                        self.path = &self.path[1..];
                        return Some(Component::RootDir);
                    }
                    if let Some(prefix) = self.prefix {
                        if prefix.has_implicit_root() && !prefix.is_verbatim() {
                            return Some(Component::RootDir);
                        }
                    } else if self.include_cur_dir() {
                        self.path = &self.path[1..];
                        return Some(Component::CurDir);
                    }
                }
                State::Body if !self.path.is_empty() => {
                    let end = self
                        .path
                        .iter()
                        .position(|&byte| self.separator(byte))
                        .unwrap_or(self.path.len());
                    let component = &self.path[..end];
                    self.path = &self.path[(end + 1).min(self.path.len())..];
                    if let Some(component) = self.single(component) {
                        return Some(component);
                    }
                }
                State::Body => self.state = State::Done,
                State::Done => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_path_is_compared_a_component_at_a_time() {
        assert!(beneath(r"\\?\C:\work\data\a.txt", r"\\?\C:\work\data"));
        assert!(beneath(r"\\?\C:\work\data", r"\\?\C:\work\data"));
        assert!(!beneath(r"\\?\C:\work\database", r"\\?\C:\work\data"));
        assert!(!beneath(r"\\?\C:\work", r"\\?\C:\work\data"));
        // The drive's letter is one drive in either case; the rest is compared exactly.
        assert!(beneath(r"c:\work\data\a.txt", r"C:\work\data"));
        assert!(!beneath(r"C:\Work\data\a.txt", r"C:\work\data"));
        // `/` separates, except in a verbatim path; `.` is dropped, `..` is kept.
        assert!(beneath(r"C:/work/./data/a.txt", r"C:\work\data"));
        assert!(!beneath(r"\\?\C:\work/data\a.txt", r"\\?\C:\work\data"));
        assert!(!beneath(r"C:\work\data\..\x", r"C:\work\x"));
        // A verbatim drive is not the same prefix as a plain one.
        assert!(!beneath(r"\\?\C:\work\data\a.txt", r"C:\work\data"));
        assert!(beneath(r"\\server\share\x\y", r"\\server\share\x"));
        assert!(!beneath(r"\\server\other\x", r"\\server\share"));
    }

    #[test]
    fn a_path_is_written_the_windows_way_with_a_drive_or_two_backslashes() {
        for windows in [r"C:\x", "c:", r"\\?\C:\x", r"\\server\share"] {
            assert!(written(windows), "{windows}");
        }
        for unix in ["/work/data", "data", "./C:", "//x"] {
            assert!(!written(unix), "{unix}");
        }
    }

    /// The standard library's own answer, on the one platform that has it: every path
    /// shape, every separator, both cases, against `Path::starts_with` built for Windows.
    #[cfg(windows)]
    #[test]
    fn every_comparison_agrees_with_the_standard_library_on_windows() {
        use std::path::Path;
        let prefixes = [
            "",
            "C:",
            "c:",
            "D:",
            r"\\?\C:",
            r"\\?\c:",
            r"\\?\D:",
            r"\\?\UNC\srv\share",
            r"\\?\UNC\srv",
            r"\\?\GLOBALROOT",
            r"\\?\Volume{1}",
            r"\\srv\share",
            r"\\srv\Share",
            r"\\srv",
            "//srv/share",
            r"\\.\COM1",
            r"\\.\pipe",
            "//?/C:",
            r"\\?/C:",
            r"\/srv\share",
            "C:x",
        ];
        let parts = ["a", "b", "A", ".", "..", "", "a.b", "C:", "?", "UNC", "srv"];
        let separators = [r"\", "/"];
        let mut seed: u64 = 23;
        let mut next = |bound: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(seed >> 33).unwrap() % bound
        };
        let path = |next: &mut dyn FnMut(usize) -> usize| {
            let mut text = prefixes[next(prefixes.len())].to_string();
            for _ in 0..next(5) {
                text.push_str(separators[next(2)]);
                text.push_str(parts[next(parts.len())]);
            }
            if next(4) == 0 {
                text.push_str(separators[next(2)]);
            }
            text
        };
        let mut compared = 0;
        let mut beneath_count = 0;
        for _ in 0..40_000 {
            let place = path(&mut next);
            // Half the roots are the place cut short, so that many comparisons hold.
            let root = if next(2) == 0 {
                let cut = next(place.len() + 1);
                place
                    .get(..cut)
                    .map_or_else(|| path(&mut next), str::to_string)
            } else {
                path(&mut next)
            };
            let std = Path::new(&place).starts_with(Path::new(&root));
            assert_eq!(beneath(&place, &root), std, "`{place}` beneath `{root}`");
            compared += 1;
            beneath_count += usize::from(std);
        }
        assert!(beneath_count > 4_000, "{beneath_count} of {compared} held");
    }
}
