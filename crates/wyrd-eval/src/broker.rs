//! The capability broker — authority enforced at every operation (§9.4, §15.1).
//!
//! Effects are the *static* half of the trust interlock: they say what code may
//! attempt. Capabilities are the *dynamic* half: what an execution may actually do, to
//! which targets, how much. Neither alone suffices — "a static effect row without a
//! broker states intentions it cannot enforce."
//!
//! A capability **value** is only a handle; the authority lives here, in broker state,
//! which is what makes the three governing operations possible:
//!
//! - **Attenuation** — [`Broker::narrow`], [`Broker::confine`], and
//!   [`Broker::read_only`] derive a *strictly weaker* capability: to fewer hosts, to a
//!   directory, without writing.
//! - **Metering** — [`Broker::meter`] attaches a budget consumed at use. Spend is not
//!   an effect; it is a metered facet of the capability that authorizes the spending.
//! - **Revocation** — [`Broker::revoke`] kills a capability *and its whole subtree*,
//!   immediately. An agent's grants die with the decision to stop trusting it, not
//!   with a redeploy.
//!
//! Derivation is a tree, and every check walks from the capability to its root: an
//! operation goes ahead only if *every* capability on that chain admits it. So an
//! attenuation can never escape its parent's limits — narrowing to a host the parent
//! does not have yields a capability that reaches nothing — and a revoked ancestor
//! disables every descendant. A root's limit is the operator's grant (§9.4): the
//! program can narrow what it was given and can never widen it.
//!
//! The broker does no I/O. It is told the *real* location a path names (see
//! [`crate::host::Host::fs_resolve`]) and compares paths.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// A handle into [`Broker`] state.
pub type CapId = usize;

/// A filesystem location a capability may reach: a directory and everything beneath
/// it, or a single file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    /// The location as written: absolute, `.` and `..` removed from the text, and no
    /// link followed. What a path is held against before the filesystem is asked
    /// anything.
    pub lexical: PathBuf,
    /// The real location: absolute, with symbolic links and `..` resolved.
    pub real: PathBuf,
    /// The path as the operator or the program wrote it, for messages.
    pub written: String,
    pub read: bool,
    pub write: bool,
}

impl Root {
    fn describe(&self) -> String {
        let mode = match (self.read, self.write) {
            (true, true) => "read, write",
            (true, false) => "read",
            (false, true) => "write",
            (false, false) => "nothing",
        };
        format!("{} ({mode})", self.written)
    }
}

/// One capability's own restriction on what it may reach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Limit {
    /// Only these hosts, each written `host` (any port) or `host:port`.
    Hosts(BTreeSet<String>),
    /// Only these filesystem locations.
    Roots(Vec<Root>),
    /// No writing.
    ReadOnly,
}

/// What an operation reaches for, which the broker checks against the capability.
#[derive(Clone, Copy, Debug)]
pub enum Access<'a> {
    /// Nothing the broker can scope: only revocation and the budget apply.
    Operation,
    /// A network host. `port` is absent where the operation names none.
    Host { host: &'a str, port: Option<u16> },
    /// A filesystem path as written: where it points before any link is followed.
    /// Checked first, so that a path outside every granted directory is refused
    /// without the filesystem being consulted (see [`crate::host::Host::fs_locate`]).
    Written {
        place: &'a Path,
        written: &'a str,
        write: bool,
    },
    /// A filesystem location: where it really is, and the path as the program wrote
    /// it. A path has to be admitted both ways: as written, and as it resolves.
    Path {
        real: &'a Path,
        written: &'a str,
        write: bool,
    },
}

/// Why the broker refused an operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Denial {
    /// The capability, or one it was derived from, has been revoked.
    Revoked { name: String },
    /// The host is outside what the capability may reach. `granted` says whether the
    /// limit that refused it is the operator's grant, rather than the program's own
    /// narrowing.
    HostNotAllowed {
        name: String,
        host: String,
        allowed: Vec<String>,
        granted: bool,
    },
    /// The path is outside what the capability may reach, or may not be reached that
    /// way.
    PathNotAllowed {
        name: String,
        /// The path as the program wrote it.
        path: String,
        /// Where that path really is.
        real: String,
        write: bool,
        allowed: Vec<String>,
        granted: bool,
    },
    /// The capability was made read-only.
    ReadOnly { name: String, path: String },
    /// The capability's budget is exhausted.
    BudgetExhausted { name: String },
    /// The capability does not declare this operation.
    UnknownOperation { name: String, operation: String },
}

impl Denial {
    /// The grant that would permit what was refused, when it was the operator's grant
    /// that refused it. Granting it is the operator's decision; this names the flag.
    #[must_use]
    pub fn grant_flag(&self) -> Option<String> {
        match self {
            Denial::HostNotAllowed {
                host,
                granted: true,
                ..
            } => Some(format!("--grant net={host}")),
            Denial::PathNotAllowed {
                path,
                write,
                granted: true,
                ..
            } => {
                let kind = if *write { "fs.write" } else { "fs.read" };
                Some(format!("--grant {kind}={path}"))
            }
            _ => None,
        }
    }
}

impl std::fmt::Display for Denial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Denial::Revoked { name } => {
                write!(f, "capability `{name}` has been revoked")
            }
            Denial::HostNotAllowed {
                name,
                allowed,
                granted: true,
                ..
            } if allowed.is_empty() => write!(f, "this run was not granted `{name}`"),
            Denial::HostNotAllowed {
                name,
                host,
                allowed,
                granted,
            } => {
                let (whose, list) = if *granted {
                    ("this run's grant of", "granted")
                } else {
                    ("capability", "allowed")
                };
                write!(
                    f,
                    "{whose} `{name}` does not authorize host `{host}` ({list}: {})",
                    allowed.join(", ")
                )
            }
            Denial::PathNotAllowed {
                name,
                allowed,
                granted: true,
                ..
            } if allowed.is_empty() => write!(f, "this run was not granted `{name}`"),
            Denial::PathNotAllowed {
                name,
                path,
                real,
                write,
                allowed,
                granted,
            } => {
                let (whose, list) = if *granted {
                    ("this run's grant of", "granted")
                } else {
                    ("capability", "allowed")
                };
                let verb = if *write { "writing" } else { "reading" };
                write!(
                    f,
                    "{whose} `{name}` does not authorize {verb} `{path}`, which is {real} \
                     ({list}: {})",
                    allowed.join(", ")
                )
            }
            Denial::ReadOnly { name, path } => write!(
                f,
                "capability `{name}` is read-only and does not authorize writing `{path}`"
            ),
            Denial::BudgetExhausted { name } => {
                write!(f, "capability `{name}` has exhausted its budget")
            }
            Denial::UnknownOperation { name, operation } => {
                write!(f, "capability `{name}` has no operation `{operation}`")
            }
        }
    }
}

/// The authority a single capability carries.
#[derive(Clone, Debug)]
struct CapState {
    name: String,
    /// This capability's own restriction; `None` restricts nothing further.
    limit: Option<Limit>,
    /// Whether `limit` is the operator's grant rather than the program's narrowing.
    granted: bool,
    /// Remaining uses; `None` means unmetered.
    remaining: Option<u64>,
    /// The budget it was metered with, for describing how it came to be.
    budget: Option<u64>,
    revoked: bool,
    /// The capability this was derived from, if any — the derivation chain.
    parent: Option<CapId>,
}

impl CapState {
    /// What this step of a derivation did, in words.
    fn describe(&self) -> String {
        let name = &self.name;
        let places = |roots: &[Root]| -> String {
            let described: Vec<String> = roots.iter().map(Root::describe).collect();
            described.join(", ")
        };
        let hosts = |hosts: &BTreeSet<String>| -> String {
            hosts.iter().cloned().collect::<Vec<_>>().join(", ")
        };
        match (self.parent, &self.limit) {
            (None, _) if !self.granted => format!("`{name}` minted for the entry point"),
            (None, None) => format!("`{name}` granted in full"),
            (None, Some(Limit::Hosts(allowed))) if allowed.is_empty() => {
                format!("`{name}` not granted")
            }
            (None, Some(Limit::Roots(roots))) if roots.is_empty() => {
                format!("`{name}` not granted")
            }
            (None, Some(Limit::Hosts(allowed))) => {
                format!("`{name}` granted for {}", hosts(allowed))
            }
            (None, Some(Limit::Roots(roots))) => format!("`{name}` granted for {}", places(roots)),
            (_, Some(Limit::Hosts(allowed))) => format!("narrowed to {}", hosts(allowed)),
            (_, Some(Limit::Roots(roots))) => format!("confined to {}", places(roots)),
            (_, Some(Limit::ReadOnly)) => "made read-only".to_string(),
            (_, None) => match self.budget {
                Some(budget) => format!("metered to {budget} uses"),
                None => "derived".to_string(),
            },
        }
    }
}

/// The broker: it issues, attenuates, meters, and revokes, and it is consulted at
/// every operation that crosses to the world.
#[derive(Clone, Debug, Default)]
pub struct Broker {
    caps: Vec<CapState>,
}

/// A real path in the form people write, without the `\\?\` prefix Windows gives a
/// resolved one.
fn display_path(real: &Path) -> String {
    let text = real.display().to_string();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

impl Broker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn issue(&mut self, name: &str, limit: Option<Limit>, granted: bool) -> CapId {
        self.caps.push(CapState {
            name: name.to_string(),
            limit,
            granted,
            remaining: None,
            budget: None,
            revoked: false,
            parent: None,
        });
        self.caps.len() - 1
    }

    fn derive(&mut self, id: CapId, limit: Option<Limit>, remaining: Option<u64>) -> CapId {
        let name = self.name_of(id).to_string();
        self.caps.push(CapState {
            name,
            limit,
            granted: false,
            remaining,
            budget: remaining,
            revoked: false,
            parent: Some(id),
        });
        self.caps.len() - 1
    }

    /// How a capability came to be, from the operator's grant down: one entry per step
    /// of its derivation, `#id` and what that step did. A journal records this as the
    /// authority behind each interaction (§13.4).
    #[must_use]
    pub fn lineage(&self, id: CapId) -> Vec<String> {
        let mut steps: Vec<String> = self
            .chain(id)
            .map(|(id, cap)| format!("#{id} {}", cap.describe()))
            .collect();
        steps.reverse();
        steps
    }

    /// Mint an unrestricted root. Only the runtime does this — there is no way for
    /// program text to forge one, which is what makes authority unforgeable.
    pub fn root(&mut self, name: &str) -> CapId {
        self.issue(name, None, false)
    }

    /// Mint a root limited to what the operator granted (`None`: everything of its
    /// kind). A program holding it can narrow it and can never widen it.
    pub fn grant(&mut self, name: &str, limit: Option<Limit>) -> CapId {
        self.issue(name, limit, true)
    }

    /// The capability's declared name.
    #[must_use]
    pub fn name_of(&self, id: CapId) -> &str {
        self.caps.get(id).map_or("?", |c| c.name.as_str())
    }

    /// Derive a capability restricted to `hosts`, each `host` or `host:port`.
    ///
    /// Strictly weakening: the parent's limits still apply, so naming a host the
    /// parent cannot reach gains nothing.
    pub fn narrow(&mut self, id: CapId, hosts: &[String]) -> CapId {
        let hosts = hosts.iter().map(|h| h.to_ascii_lowercase()).collect();
        self.derive(id, Some(Limit::Hosts(hosts)), None)
    }

    /// Derive a capability restricted to one filesystem location and what is beneath
    /// it. The parent's limits still apply.
    pub fn confine(&mut self, id: CapId, root: Root) -> CapId {
        self.derive(id, Some(Limit::Roots(vec![root])), None)
    }

    /// Derive a capability that cannot write.
    pub fn read_only(&mut self, id: CapId) -> CapId {
        self.derive(id, Some(Limit::ReadOnly), None)
    }

    /// Derive a capability with a use budget. The parent's budget still applies:
    /// every metered capability on the chain is charged for every use.
    pub fn meter(&mut self, id: CapId, requests: u64) -> CapId {
        self.derive(id, None, Some(requests))
    }

    /// Revoke a capability. Every capability derived from it is dead too, because
    /// authorization walks the chain.
    pub fn revoke(&mut self, id: CapId) {
        if let Some(cap) = self.caps.get_mut(id) {
            cap.revoked = true;
        }
    }

    /// The capability and its ancestors, nearest first. The chain is finite: a
    /// capability's parent always has a smaller id.
    fn chain(&self, id: CapId) -> impl Iterator<Item = (CapId, &CapState)> {
        let mut cursor = Some(id);
        std::iter::from_fn(move || {
            let current = cursor?;
            let cap = self.caps.get(current)?;
            cursor = cap.parent;
            Some((current, cap))
        })
    }

    /// Whether this capability or any ancestor is revoked. An unknown id counts as
    /// revoked: it authorizes nothing.
    #[must_use]
    pub fn is_revoked(&self, id: CapId) -> bool {
        id >= self.caps.len() || self.chain(id).any(|(_, cap)| cap.revoked)
    }

    /// The first limit on the chain that does not admit `access`, as a denial.
    fn scope_denial(&self, id: CapId, access: Access) -> Option<Denial> {
        for (_, cap) in self.chain(id) {
            let Some(limit) = &cap.limit else { continue };
            let name = cap.name.clone();
            match (limit, access) {
                (Limit::Hosts(allowed), Access::Host { host, port }) => {
                    let with_port = port.map(|p| format!("{host}:{p}"));
                    let admitted = allowed.contains(host)
                        || with_port.as_ref().is_some_and(|hp| allowed.contains(hp));
                    if !admitted {
                        // Name the host as the narrowest grant that would admit it:
                        // with its port when that is not a web default, or when the
                        // limit is already port-specific for that host.
                        let specific = allowed.iter().any(|a| {
                            a.rsplit_once(':').is_some_and(|(h, p)| {
                                h == host && p.chars().all(|c| c.is_ascii_digit())
                            })
                        });
                        let unusual = port.is_some_and(|p| !matches!(p, 80 | 443));
                        let shown = match with_port {
                            Some(with_port) if specific || unusual => with_port,
                            _ => host.to_string(),
                        };
                        return Some(Denial::HostNotAllowed {
                            name,
                            host: shown,
                            allowed: allowed.iter().cloned().collect(),
                            granted: cap.granted,
                        });
                    }
                }
                (Limit::Roots(roots), Access::Written { .. } | Access::Path { .. }) => {
                    let (place, written, write, lexical) = match access {
                        Access::Written {
                            place,
                            written,
                            write,
                        } => (place, written, write, true),
                        Access::Path {
                            real,
                            written,
                            write,
                        } => (real, written, write, false),
                        _ => continue,
                    };
                    let admitted = roots.iter().any(|root| {
                        let within = if lexical { &root.lexical } else { &root.real };
                        place.starts_with(within) && if write { root.write } else { root.read }
                    });
                    if !admitted {
                        return Some(Denial::PathNotAllowed {
                            name,
                            path: written.to_string(),
                            real: display_path(place),
                            write,
                            allowed: roots.iter().map(Root::describe).collect(),
                            granted: cap.granted,
                        });
                    }
                }
                (
                    Limit::ReadOnly,
                    Access::Written {
                        written,
                        write: true,
                        ..
                    }
                    | Access::Path {
                        written,
                        write: true,
                        ..
                    },
                ) => {
                    return Some(Denial::ReadOnly {
                        name,
                        path: written.to_string(),
                    });
                }
                // A limit of one kind says nothing about an access of another.
                _ => {}
            }
        }
        None
    }

    /// Whether the capability admits `access`, without spending any budget: the
    /// check made before something preliminary is done on an operation's behalf,
    /// such as asking the filesystem where a path leads.
    ///
    /// # Errors
    ///
    /// Returns the [`Denial`] explaining which limit refuses it.
    pub fn check(&self, id: CapId, access: Access) -> Result<(), Denial> {
        if self.is_revoked(id) {
            return Err(Denial::Revoked {
                name: self.name_of(id).to_string(),
            });
        }
        self.scope_denial(id, access).map_or(Ok(()), Err)
    }

    /// Whether `place`, a path as written, is beneath a location the capability may
    /// reach in some way, at every limit on its chain. Narrowing to a directory
    /// outside that reaches nothing, whatever is there.
    #[must_use]
    pub fn reaches(&self, id: CapId, place: &Path) -> bool {
        !self.is_revoked(id)
            && self.chain(id).all(|(_, cap)| match &cap.limit {
                Some(Limit::Roots(roots)) => {
                    roots.iter().any(|root| place.starts_with(&root.lexical))
                }
                _ => true,
            })
    }

    /// Authorize one operation, consuming budget if the capability is metered.
    ///
    /// This is the single choke point: every capability operation goes through here
    /// before anything reaches the world.
    ///
    /// # Errors
    ///
    /// Returns the [`Denial`] explaining which limit refused the operation.
    pub fn authorize(&mut self, id: CapId, access: Access) -> Result<(), Denial> {
        if self.is_revoked(id) {
            return Err(Denial::Revoked {
                name: self.name_of(id).to_string(),
            });
        }
        if let Some(denial) = self.scope_denial(id, access) {
            return Err(denial);
        }
        // Charge every metered capability on the derivation chain, so a budget cannot
        // be evaded by deriving a fresh unmetered child.
        let metered: Vec<CapId> = self
            .chain(id)
            .filter(|(_, cap)| cap.remaining.is_some())
            .map(|(id, _)| id)
            .collect();
        if let Some(spent) = metered
            .iter()
            .find(|&&id| self.caps[id].remaining == Some(0))
        {
            return Err(Denial::BudgetExhausted {
                name: self.caps[*spent].name.clone(),
            });
        }
        for id in metered {
            let cap = &mut self.caps[id];
            cap.remaining = cap.remaining.map(|r| r.saturating_sub(1));
        }
        Ok(())
    }

    /// Remaining budget, for reporting.
    #[must_use]
    pub fn remaining(&self, id: CapId) -> Option<u64> {
        self.caps.get(id).and_then(|c| c.remaining)
    }
}

/// The host of a URL or bare host name, for a capability a module declares, whose
/// operations the broker knows only by their arguments.
///
/// Deliberately tiny and lenient: it finds a host to hold against a narrowing. The
/// prelude's `Net` does not use it — its URLs are parsed strictly (see [`crate::url`])
/// because there the answer decides what is contacted.
#[must_use]
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .filter(|s| !s.is_empty())?;
    // Strip userinfo and port; neither participates in an allowlist decision.
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    Some(
        authority
            .split_once(':')
            .map_or(authority, |(h, _)| h)
            .to_ascii_lowercase(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(host: &str) -> Access<'_> {
        Access::Host { host, port: None }
    }

    fn hosts(names: &[&str]) -> Limit {
        Limit::Hosts(names.iter().map(ToString::to_string).collect())
    }

    fn root(path: &str, read: bool, write: bool) -> Root {
        Root {
            lexical: PathBuf::from(path),
            real: PathBuf::from(path),
            written: path.to_string(),
            read,
            write,
        }
    }

    fn reading(path: &str) -> Access<'_> {
        Access::Path {
            real: Path::new(path),
            written: path,
            write: false,
        }
    }

    fn writing(path: &str) -> Access<'_> {
        Access::Path {
            real: Path::new(path),
            written: path,
            write: true,
        }
    }

    /// Random derivation trees over a small world of hosts and directories, with the
    /// seeded generator a run uses for `random`: the same trees every time.
    struct Trees {
        rng: crate::effects::SplitMix64,
    }

    const HOSTS: [&str; 4] = ["a.example", "b.example", "c.example", "d.example"];
    const DIRS: [&str; 5] = ["/w", "/w/in", "/w/in/deep", "/w/out", "/elsewhere"];

    impl Trees {
        fn pick(&mut self, n: usize) -> usize {
            let bound = i64::try_from(n).expect("a small bound");
            usize::try_from(self.rng.next_int(bound)).expect("non-negative")
        }

        /// A root the operator might grant, or an unrestricted one.
        fn root(&mut self, broker: &mut Broker) -> CapId {
            match self.pick(3) {
                0 => broker.root("Any"),
                1 => {
                    let some: Vec<&str> = HOSTS
                        .iter()
                        .copied()
                        .filter(|_| self.pick(2) == 0)
                        .collect();
                    broker.grant("Net", Some(hosts(&some)))
                }
                _ => {
                    let mut roots = Vec::new();
                    for dir in DIRS {
                        if self.pick(3) == 0 {
                            roots.push(root(dir, self.pick(2) == 0, self.pick(2) == 0));
                        }
                    }
                    broker.grant("Fs", Some(Limit::Roots(roots)))
                }
            }
        }

        /// One step of what a program can do with a capability it holds.
        fn derive(&mut self, broker: &mut Broker, from: CapId) -> CapId {
            match self.pick(4) {
                0 => {
                    let some: Vec<String> = HOSTS
                        .iter()
                        .filter(|_| self.pick(2) == 0)
                        .map(ToString::to_string)
                        .collect();
                    broker.narrow(from, &some)
                }
                1 => broker.confine(from, root(DIRS[self.pick(DIRS.len())], true, true)),
                2 => broker.read_only(from),
                _ => broker.meter(from, 1 + self.pick(3) as u64),
            }
        }

        fn access(&mut self) -> (usize, bool, bool) {
            (
                self.pick(HOSTS.len().max(DIRS.len())),
                self.pick(2) == 0,
                self.pick(2) == 0,
            )
        }
    }

    /// Whether the capability admits the access: a host, or a path read or written.
    fn admits(broker: &Broker, id: CapId, (which, is_host, write): (usize, bool, bool)) -> bool {
        if is_host {
            broker.check(id, host(HOSTS[which % HOSTS.len()])).is_ok()
        } else {
            let path = format!("{}/file", DIRS[which % DIRS.len()]);
            let access = Access::Path {
                real: Path::new(&path),
                written: &path,
                write,
            };
            broker.check(id, access).is_ok()
        }
    }

    #[test]
    fn a_derived_capability_admits_nothing_an_ancestor_refuses() {
        // Monotone attenuation, over 2,000 random trees: whatever a capability admits,
        // every capability it was derived from admits too.
        let mut trees = Trees {
            rng: crate::effects::SplitMix64::new(14),
        };
        let mut compared = 0;
        for _ in 0..2_000 {
            let mut broker = Broker::new();
            let mut held = vec![trees.root(&mut broker)];
            for _ in 0..6 {
                let from = held[trees.pick(held.len())];
                held.push(trees.derive(&mut broker, from));
            }
            for _ in 0..12 {
                let access = trees.access();
                for &id in &held {
                    if !admits(&broker, id, access) {
                        continue;
                    }
                    for (ancestor, _) in broker.chain(id) {
                        assert!(
                            admits(&broker, ancestor, access),
                            "#{id} admits {access:?} and its ancestor #{ancestor} does not: {:?}",
                            broker.lineage(id)
                        );
                        compared += 1;
                    }
                }
            }
        }
        assert!(
            compared > 10_000,
            "the trees admit enough to compare: {compared}"
        );
    }

    #[test]
    fn a_revocation_takes_the_whole_subtree_and_nothing_else() {
        // Total revocation, over 2,000 random trees: once a capability is revoked,
        // it and everything derived from it admit nothing, and the rest are as they
        // were.
        let mut trees = Trees {
            rng: crate::effects::SplitMix64::new(15),
        };
        for _ in 0..2_000 {
            let mut broker = Broker::new();
            let mut held = vec![trees.root(&mut broker)];
            for _ in 0..7 {
                let from = held[trees.pick(held.len())];
                held.push(trees.derive(&mut broker, from));
            }
            let accesses: Vec<_> = (0..10).map(|_| trees.access()).collect();
            let before: Vec<Vec<bool>> = held
                .iter()
                .map(|&id| accesses.iter().map(|&a| admits(&broker, id, a)).collect())
                .collect();
            let revoked = held[trees.pick(held.len())];
            broker.revoke(revoked);
            for (index, &id) in held.iter().enumerate() {
                let beneath = broker.chain(id).any(|(ancestor, _)| ancestor == revoked);
                for (which, &access) in accesses.iter().enumerate() {
                    let now = admits(&broker, id, access);
                    if beneath {
                        assert!(
                            !now,
                            "#{id} is beneath the revoked #{revoked} and still admits"
                        );
                        assert!(broker.authorize(id, Access::Operation).is_err());
                    } else {
                        assert_eq!(now, before[index][which], "#{id} is not beneath #{revoked}");
                    }
                }
            }
        }
    }

    #[test]
    fn an_unrestricted_root_reaches_anything() {
        let mut b = Broker::new();
        let root = b.root("Net");
        assert!(b.authorize(root, host("anywhere.example")).is_ok());
    }

    #[test]
    fn narrowing_restricts_and_cannot_be_widened() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let narrow = b.narrow(root, &["api.weather.gov".to_string()]);
        assert!(b.authorize(narrow, host("api.weather.gov")).is_ok());
        assert!(b.authorize(narrow, host("evil.example")).is_err());

        // Attempting to widen by re-narrowing with a broader list gains nothing.
        let widened = b.narrow(narrow, &["evil.example".to_string()]);
        assert!(
            b.authorize(widened, host("evil.example")).is_err(),
            "attenuation must be strictly weakening"
        );
    }

    #[test]
    fn a_grant_bounds_everything_derived_from_it() {
        let mut b = Broker::new();
        let granted = b.grant("Net", Some(hosts(&["api.example", "local.example:8080"])));
        assert!(b.authorize(granted, host("api.example")).is_ok());
        let with_port = |host, port| Access::Host {
            host,
            port: Some(port),
        };
        assert!(b.authorize(granted, with_port("api.example", 8443)).is_ok());
        assert!(b
            .authorize(granted, with_port("local.example", 8080))
            .is_ok());

        // A port-specific grant is for that port; the denial names what to grant.
        let denial = b
            .authorize(granted, with_port("local.example", 9090))
            .unwrap_err();
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant net=local.example:9090")
        );

        // Narrowing to a host the grant does not include reaches nothing, and the
        // limit that refuses is the grant, so the denial says which grant is missing.
        let wider = b.narrow(granted, &["evil.example".to_string()]);
        let denial = b.authorize(wider, host("evil.example")).unwrap_err();
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant net=evil.example")
        );
    }

    #[test]
    fn a_narrowing_that_refuses_names_no_grant() {
        // The operator granted both hosts; the program chose to hold only one. No
        // flag changes that, so none is suggested.
        let mut b = Broker::new();
        let granted = b.grant("Net", Some(hosts(&["a.example", "b.example"])));
        let narrow = b.narrow(granted, &["a.example".to_string()]);
        let denial = b.authorize(narrow, host("b.example")).unwrap_err();
        assert_eq!(denial.grant_flag(), None);
        assert!(
            denial.to_string().contains("allowed: a.example"),
            "{denial}"
        );
    }

    #[test]
    fn a_capability_granted_nothing_reaches_nothing() {
        let mut b = Broker::new();
        let dead = b.grant("Net", Some(hosts(&[])));
        let denial = b.authorize(dead, host("a.example")).unwrap_err();
        assert_eq!(denial.to_string(), "this run was not granted `Net`");
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant net=a.example")
        );
    }

    #[test]
    fn paths_are_admitted_beneath_a_root_in_its_mode() {
        let mut b = Broker::new();
        let roots = Limit::Roots(vec![
            root("/work/data", true, false),
            root("/work/out", true, true),
        ]);
        let fs = b.grant("Fs", Some(roots));
        assert!(b.authorize(fs, reading("/work/data/a.csv")).is_ok());
        assert!(
            b.authorize(fs, reading("/work/data")).is_ok(),
            "the root itself"
        );
        assert!(b.authorize(fs, writing("/work/out/deep/r.txt")).is_ok());

        let denial = b.authorize(fs, writing("/work/data/a.csv")).unwrap_err();
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant fs.write=/work/data/a.csv")
        );
        assert!(b.authorize(fs, reading("/work/secret")).is_err());
        // A sibling whose name merely starts the same way is not beneath the root.
        assert!(b.authorize(fs, reading("/work/data-private/x")).is_err());
    }

    #[test]
    fn confining_and_read_only_only_ever_weaken() {
        let mut b = Broker::new();
        let fs = b.grant(
            "Fs",
            Some(Limit::Roots(vec![root("/work/out", true, true)])),
        );

        let reports = b.confine(fs, root("/work/out/reports", true, true));
        assert!(b.authorize(reports, writing("/work/out/reports/a")).is_ok());
        let denial = b
            .authorize(reports, writing("/work/out/other"))
            .unwrap_err();
        assert_eq!(denial.grant_flag(), None, "the program's own confinement");

        // Confining to somewhere the parent cannot reach reaches nothing.
        let escaped = b.confine(fs, root("/etc", true, true));
        assert!(b.authorize(escaped, reading("/etc/passwd")).is_err());

        let frozen = b.read_only(fs);
        assert!(b.authorize(frozen, reading("/work/out/a")).is_ok());
        assert!(matches!(
            b.authorize(frozen, writing("/work/out/a")),
            Err(Denial::ReadOnly { .. })
        ));
    }

    #[test]
    fn a_path_is_held_to_the_grant_as_written_before_it_is_resolved() {
        let mut b = Broker::new();
        // The granted directory is reached through a link: written `/work/data`,
        // really `/mnt/data`.
        let grant = Root {
            lexical: PathBuf::from("/work/data"),
            real: PathBuf::from("/mnt/data"),
            written: "data".to_string(),
            read: true,
            write: false,
        };
        let fs = b.grant("Fs", Some(Limit::Roots(vec![grant])));
        let written = |place| Access::Written {
            place: Path::new(place),
            written: place,
            write: false,
        };
        assert!(b.check(fs, written("/work/data/a.csv")).is_ok());
        assert!(b.check(fs, written("/work/secret")).is_err());
        assert!(b.check(fs, written("//attacker.example/share/x")).is_err());
        // The second half is the real location, held against the real root.
        assert!(b.authorize(fs, reading("/mnt/data/a.csv")).is_ok());
        assert!(b.authorize(fs, reading("/work/data/a.csv")).is_err());

        assert!(b.reaches(fs, Path::new("/work/data/sub")));
        assert!(!b.reaches(fs, Path::new("/etc")));
        // `check` spends nothing.
        let metered = b.meter(fs, 1);
        assert!(b.check(metered, written("/work/data/a.csv")).is_ok());
        assert_eq!(b.remaining(metered), Some(1));
    }

    #[test]
    fn metering_is_consumed_and_then_denies() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let metered = b.meter(root, 2);
        assert!(b.authorize(metered, Access::Operation).is_ok());
        assert!(b.authorize(metered, Access::Operation).is_ok());
        assert!(matches!(
            b.authorize(metered, Access::Operation),
            Err(Denial::BudgetExhausted { .. })
        ));
    }

    #[test]
    fn a_budget_cannot_be_evaded_by_deriving_a_child() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let metered = b.meter(root, 1);
        let child = b.narrow(metered, &["a.example".to_string()]);
        assert!(b.authorize(child, host("a.example")).is_ok());
        assert!(
            b.authorize(child, host("a.example")).is_err(),
            "the parent's budget must still bind"
        );
        // Nor by re-metering with a bigger budget.
        let generous = b.meter(metered, 100);
        assert!(b.authorize(generous, Access::Operation).is_err());
    }

    #[test]
    fn a_refused_operation_spends_no_budget() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let metered = b.meter(root, 1);
        let narrow = b.narrow(metered, &["a.example".to_string()]);
        assert!(b.authorize(narrow, host("b.example")).is_err());
        assert_eq!(b.remaining(metered), Some(1));
    }

    #[test]
    fn revoking_kills_the_whole_subtree() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let narrow = b.narrow(root, &["a.example".to_string()]);
        let grandchild = b.narrow(narrow, &["a.example".to_string()]);
        assert!(b.authorize(grandchild, host("a.example")).is_ok());
        b.revoke(narrow);
        assert!(matches!(
            b.authorize(grandchild, host("a.example")),
            Err(Denial::Revoked { .. })
        ));
        assert!(
            b.authorize(root, host("a.example")).is_ok(),
            "the parent lives"
        );
    }

    #[test]
    fn host_extraction_handles_the_shapes_that_matter() {
        assert_eq!(
            host_of("https://api.weather.gov/obs/PDX").as_deref(),
            Some("api.weather.gov")
        );
        assert_eq!(
            host_of("http://Example.COM:8080/x").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            host_of("https://user@host.example/p").as_deref(),
            Some("host.example")
        );
        assert_eq!(
            host_of("api.weather.gov").as_deref(),
            Some("api.weather.gov")
        );
        assert_eq!(host_of(""), None);
    }

    #[test]
    fn a_lineage_reads_from_the_grant_down() {
        let mut b = Broker::new();
        let fs = b.grant(
            "Fs",
            Some(Limit::Roots(vec![
                root("data", true, false),
                root("out", true, true),
            ])),
        );
        let reports = b.confine(fs, root("out/reports", true, true));
        let frozen = b.read_only(reports);
        let metered = b.meter(frozen, 20);
        assert_eq!(
            b.lineage(metered),
            [
                "#0 `Fs` granted for data (read), out (read, write)",
                "#1 confined to out/reports (read, write)",
                "#2 made read-only",
                "#3 metered to 20 uses",
            ]
        );

        let net = b.grant("Net", None);
        let narrow = b.narrow(net, &["API.example".to_string()]);
        assert_eq!(
            b.lineage(narrow),
            ["#4 `Net` granted in full", "#5 narrowed to api.example"]
        );
        let declared = b.root("Mail");
        assert_eq!(
            b.lineage(declared),
            ["#6 `Mail` minted for the entry point"]
        );
        let withheld = b.grant("Net", Some(Limit::Hosts(BTreeSet::new())));
        assert_eq!(b.lineage(withheld), ["#7 `Net` not granted"]);
    }
}
