//! What the operator grants a run (§9.4): the authority its entry point receives.
//!
//! The operator, not the program, decides what a run may touch. A grant is written
//! `kind=scope`, and nothing is granted by default:
//!
//! - `net=<host>` or `net=<host>:<port>` — HTTP to that host (any port, or that one).
//!   `net=*` grants every host, and has to be written out to mean it.
//! - `fs=<path>` — reading and writing beneath that directory (or that one file).
//! - `fs.read=<path>`, `fs.write=<path>` — one or the other.
//!
//! Grants of a kind accumulate. An entry point that asks for a capability no grant
//! supplies is refused before it runs ([`ungranted`]).

use std::collections::BTreeSet;

use wyrd_check::prelude;
use wyrd_syntax::ast::{Item, Module, Type};
use wyrd_syntax::Span;

use crate::url;

/// The network a run was granted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetGrant {
    /// Every host: `net=*`.
    Any,
    /// These hosts only, each `host` (any port) or `host:port`.
    Hosts(BTreeSet<String>),
}

/// One granted filesystem location: a directory and everything beneath it, or a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsGrant {
    /// The path as the operator wrote it.
    pub path: String,
    pub read: bool,
    pub write: bool,
}

/// Everything the operator granted a run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grants {
    /// The network granted, if any.
    pub net: Option<NetGrant>,
    /// The filesystem locations granted.
    pub fs: Vec<FsGrant>,
    /// The grants as written, in order, for reporting what a run ran under.
    pub written: Vec<String>,
}

/// The forms a grant can take, for error messages.
const FORMS: &str = "`net=<host>`, `net=<host>:<port>`, `net=*`, `fs=<path>`, \
                     `fs.read=<path>`, or `fs.write=<path>`";

impl Grants {
    /// Parse a list of `kind=scope` grants.
    ///
    /// # Errors
    ///
    /// Returns a message naming the first grant that is not one of the known forms.
    pub fn parse<S: AsRef<str>>(specs: &[S]) -> Result<Grants, String> {
        let mut grants = Grants::default();
        for spec in specs {
            grants.add(spec.as_ref())?;
        }
        Ok(grants)
    }

    /// Add one `kind=scope` grant.
    ///
    /// # Errors
    ///
    /// Returns a message saying why the grant is not one of the known forms.
    pub fn add(&mut self, spec: &str) -> Result<(), String> {
        let (kind, scope) = spec
            .split_once('=')
            .ok_or_else(|| format!("`{spec}` is not a grant: write {FORMS}"))?;
        if scope.is_empty() {
            return Err(format!("`{spec}` grants nothing: write {FORMS}"));
        }
        match kind {
            "net" => self.add_net(scope)?,
            "fs" => self.add_fs(scope, true, true),
            "fs.read" => self.add_fs(scope, true, false),
            "fs.write" => self.add_fs(scope, false, true),
            _ => return Err(format!("`{kind}` is not a kind of grant: write {FORMS}")),
        }
        self.written.push(spec.to_string());
        Ok(())
    }

    fn add_net(&mut self, scope: &str) -> Result<(), String> {
        if scope == "*" {
            self.net = Some(NetGrant::Any);
            return Ok(());
        }
        let (host, port) = url::split_authority(scope)
            .map_err(|why| format!("`net={scope}` does not name a host: {why}"))?;
        let entry = match port {
            Some(port) => format!("{host}:{port}"),
            None => host,
        };
        match &mut self.net {
            Some(NetGrant::Any) => {}
            Some(NetGrant::Hosts(hosts)) => {
                hosts.insert(entry);
            }
            None => self.net = Some(NetGrant::Hosts(BTreeSet::from([entry]))),
        }
        Ok(())
    }

    fn add_fs(&mut self, path: &str, read: bool, write: bool) {
        // Two grants of one path combine: `fs.read=x` and `fs.write=x` are `fs=x`.
        if let Some(existing) = self.fs.iter_mut().find(|g| g.path == path) {
            existing.read |= read;
            existing.write |= write;
        } else {
            self.fs.push(FsGrant {
                path: path.to_string(),
                read,
                write,
            });
        }
    }

    /// Whether some grant supplies the prelude capability `capability`.
    #[must_use]
    pub fn supplies(&self, capability: &str) -> bool {
        match capability {
            "Net" => self.net.is_some(),
            "Fs" => !self.fs.is_empty(),
            _ => false,
        }
    }
}

/// A capability the entry point asks for that no grant supplies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ungranted {
    /// The entry-point parameter that asks for it.
    pub parameter: String,
    /// The capability's name, `Fs` or `Net`.
    pub capability: &'static str,
    /// The kind of grant that supplies it, `fs` or `net`.
    pub grant: &'static str,
    pub span: Span,
}

impl Ungranted {
    /// The flag that would supply it, with the scope left for the operator to decide:
    /// what a run may touch is their decision, not the program's and not the
    /// toolchain's.
    #[must_use]
    pub fn flag(&self) -> String {
        match self.grant {
            "net" => "--grant net=<host>".to_string(),
            _ => format!("--grant {}=<path>", self.grant),
        }
    }
}

/// The prelude capability a type names, looking through `&` / `&mut`, unless the
/// module defines something else by that name.
pub(crate) fn prelude_capability(
    ty: &Type,
    defined: &BTreeSet<&str>,
) -> Option<&'static prelude::Capability> {
    match ty {
        Type::Named { path, .. } => {
            let name = path.dotted();
            if defined.contains(name.as_str()) {
                None
            } else {
                prelude::capability(&name)
            }
        }
        Type::Ref { inner, .. } => prelude_capability(inner, defined),
    }
}

/// The capabilities `entry` asks for, by the types of its parameters, that `grants`
/// does not supply. A run with any is refused before it starts (§9.4: default deny).
#[must_use]
pub fn ungranted(module: &Module, entry: &str, grants: &Grants) -> Vec<Ungranted> {
    let defined: BTreeSet<&str> = module.items.iter().filter_map(Item::name).collect();
    let Some(sig) = module.items.iter().find_map(|item| match item {
        Item::Fn { sig, .. } if sig.name.text == entry => Some(sig),
        _ => None,
    }) else {
        return Vec::new();
    };
    sig.params
        .iter()
        .filter_map(|param| {
            let capability = prelude_capability(param.ty.as_ref()?, &defined)?;
            (!grants.supplies(capability.name)).then(|| Ungranted {
                parameter: param.name.text.clone(),
                capability: capability.name,
                grant: capability.grant,
                span: param.span,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grants_parse_and_accumulate() {
        let grants = Grants::parse(&[
            "net=API.github.com",
            "net=localhost:8080",
            "fs.read=data",
            "fs=out",
            "fs.write=data",
        ])
        .unwrap();
        let hosts = BTreeSet::from(["api.github.com".to_string(), "localhost:8080".to_string()]);
        assert_eq!(grants.net, Some(NetGrant::Hosts(hosts)));
        assert_eq!(grants.fs.len(), 2, "two grants of `data` combine");
        assert!(grants.fs[0].read && grants.fs[0].write);
        assert_eq!(grants.written.len(), 5);
        assert!(grants.supplies("Net") && grants.supplies("Fs"));
    }

    #[test]
    fn every_host_has_to_be_asked_for_by_name() {
        assert_eq!(Grants::parse(&["net=*"]).unwrap().net, Some(NetGrant::Any));
        assert_eq!(Grants::default().net, None, "nothing is granted by default");
        assert!(!Grants::default().supplies("Net"));
    }

    #[test]
    fn a_malformed_grant_says_what_a_grant_looks_like() {
        for spec in [
            "net",
            "net=",
            "disk=/",
            "net=a b",
            "net=user@host",
            "net=host:port",
        ] {
            let err = Grants::parse(&[spec]).expect_err(spec);
            assert!(
                err.contains(spec.split('=').next().unwrap()),
                "{spec}: {err}"
            );
        }
    }

    #[test]
    fn an_entry_point_is_refused_what_no_grant_supplies() {
        let parsed = wyrd_syntax::parse(
            "module m\nfn main(fs: Fs, net: &Net, n: Int) { 1 }\nfn other(net: Net) { 2 }",
        );
        let missing = ungranted(&parsed.module, "main", &Grants::default());
        let names: Vec<_> = missing
            .iter()
            .map(|u| (u.parameter.as_str(), u.flag()))
            .collect();
        assert_eq!(
            names,
            [
                ("fs", "--grant fs=<path>".to_string()),
                ("net", "--grant net=<host>".to_string())
            ]
        );
        let granted = Grants::parse(&["net=a.example", "fs.read=."]).unwrap();
        assert!(ungranted(&parsed.module, "main", &granted).is_empty());
    }

    #[test]
    fn a_modules_own_capability_needs_no_grant() {
        // It reaches the world only through a handler, which needs real capabilities
        // of its own, so there is nothing for the operator to grant.
        let parsed = wyrd_syntax::parse(
            "module m\ncapability Net { fn get(self, u: Str) -> Str uses { io.net } }\n\
             fn main(net: Net) { 1 }",
        );
        assert!(ungranted(&parsed.module, "main", &Grants::default()).is_empty());
    }
}
