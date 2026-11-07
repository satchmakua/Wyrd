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
//! - **Attenuation** — [`Broker::narrow`] derives a *strictly weaker* capability. A
//!   derived host set can only ever shrink: narrowing an already-narrow capability
//!   intersects, so no derivation can widen authority.
//! - **Metering** — [`Broker::meter`] attaches a budget consumed at use. Spend is not
//!   an effect; it is a metered facet of the capability that authorizes the spending.
//! - **Revocation** — [`Broker::revoke`] kills a capability *and its whole subtree*,
//!   immediately, by walking the derivation chain at every check. An agent's grants die
//!   with the decision to stop trusting it, not with a redeploy.
//!
//! Because derivation is a tree and every check walks to the root, an attenuation can
//! never escape its parent's limits and a revoked ancestor disables every descendant.

use std::collections::BTreeSet;

/// A handle into [`Broker`] state.
pub type CapId = usize;

/// Why the broker refused an operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Denial {
    /// The capability, or one it was derived from, has been revoked.
    Revoked { name: String },
    /// The target is outside the capability's allowlist.
    HostNotAllowed {
        name: String,
        host: String,
        allowed: Vec<String>,
    },
    /// The capability's budget is exhausted.
    BudgetExhausted { name: String },
    /// The capability does not declare this operation.
    UnknownOperation { name: String, operation: String },
}

impl std::fmt::Display for Denial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Denial::Revoked { name } => {
                write!(f, "capability `{name}` has been revoked")
            }
            Denial::HostNotAllowed {
                name,
                host,
                allowed,
            } => write!(
                f,
                "capability `{name}` does not authorize host `{host}` (allowed: {})",
                allowed.join(", ")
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
    /// Allowed hosts; `None` means unrestricted (a root grant).
    hosts: Option<BTreeSet<String>>,
    /// Remaining uses; `None` means unmetered.
    remaining: Option<u64>,
    revoked: bool,
    /// The capability this was derived from, if any — the revocation chain.
    parent: Option<CapId>,
}

/// The broker: it issues, attenuates, meters, and revokes, and it is consulted at
/// every operation that crosses to the world.
#[derive(Clone, Debug, Default)]
pub struct Broker {
    caps: Vec<CapState>,
}

impl Broker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Mint an unrestricted root grant. Only the runtime does this — there is no way
    /// for program text to forge one, which is what makes authority unforgeable.
    pub fn root(&mut self, name: &str) -> CapId {
        self.caps.push(CapState {
            name: name.to_string(),
            hosts: None,
            remaining: None,
            revoked: false,
            parent: None,
        });
        self.caps.len() - 1
    }

    /// The capability's declared name.
    #[must_use]
    pub fn name_of(&self, id: CapId) -> &str {
        self.caps.get(id).map_or("?", |c| c.name.as_str())
    }

    /// Derive a capability restricted to `hosts`.
    ///
    /// Strictly weakening: if the parent already restricts hosts, the child gets the
    /// **intersection**, so a narrow capability can never be widened by narrowing it
    /// again with a broader list.
    pub fn narrow(&mut self, id: CapId, hosts: &[String]) -> CapId {
        let requested: BTreeSet<String> = hosts.iter().cloned().collect();
        let effective = match self.caps.get(id).and_then(|c| c.hosts.clone()) {
            Some(existing) => existing.intersection(&requested).cloned().collect(),
            None => requested,
        };
        let name = self.name_of(id).to_string();
        let remaining = self.caps.get(id).and_then(|c| c.remaining);
        self.caps.push(CapState {
            name,
            hosts: Some(effective),
            remaining,
            revoked: false,
            parent: Some(id),
        });
        self.caps.len() - 1
    }

    /// Derive a capability with a use budget, never exceeding the parent's remaining.
    pub fn meter(&mut self, id: CapId, requests: u64) -> CapId {
        let parent = self.caps.get(id);
        let name = parent.map_or_else(|| "?".to_string(), |c| c.name.clone());
        let hosts = parent.and_then(|c| c.hosts.clone());
        let remaining = Some(
            parent
                .and_then(|c| c.remaining)
                .map_or(requests, |r| r.min(requests)),
        );
        self.caps.push(CapState {
            name,
            hosts,
            remaining,
            revoked: false,
            parent: Some(id),
        });
        self.caps.len() - 1
    }

    /// Revoke a capability. Every capability derived from it is dead too, because
    /// authorization walks the chain.
    pub fn revoke(&mut self, id: CapId) {
        if let Some(cap) = self.caps.get_mut(id) {
            cap.revoked = true;
        }
    }

    /// Whether this capability or any ancestor is revoked.
    #[must_use]
    pub fn is_revoked(&self, id: CapId) -> bool {
        let mut cursor = Some(id);
        // The chain is finite and strictly decreasing (a child's parent is always an
        // earlier index), so this terminates.
        while let Some(current) = cursor {
            let Some(cap) = self.caps.get(current) else {
                return true;
            };
            if cap.revoked {
                return true;
            }
            cursor = cap.parent;
        }
        false
    }

    /// Whether every ancestor permits `host` (`None` target = no host constraint).
    fn host_denial(&self, id: CapId, host: Option<&str>) -> Option<Denial> {
        let host = host?;
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            let cap = self.caps.get(current)?;
            if let Some(allowed) = &cap.hosts {
                if !allowed.contains(host) {
                    return Some(Denial::HostNotAllowed {
                        name: cap.name.clone(),
                        host: host.to_string(),
                        allowed: allowed.iter().cloned().collect(),
                    });
                }
            }
            cursor = cap.parent;
        }
        None
    }

    /// Authorize one operation, consuming budget if the capability is metered.
    ///
    /// This is the single choke point: every capability operation goes through here
    /// before anything reaches the world.
    ///
    /// # Errors
    ///
    /// Returns the [`Denial`] explaining which limit refused the operation.
    pub fn authorize(&mut self, id: CapId, host: Option<&str>) -> Result<(), Denial> {
        if self.is_revoked(id) {
            return Err(Denial::Revoked {
                name: self.name_of(id).to_string(),
            });
        }
        if let Some(denial) = self.host_denial(id, host) {
            return Err(denial);
        }
        // Charge every metered capability on the derivation chain, so a budget cannot
        // be evaded by deriving a fresh unmetered child.
        let mut cursor = Some(id);
        let mut to_charge = Vec::new();
        while let Some(current) = cursor {
            let Some(cap) = self.caps.get(current) else {
                break;
            };
            if let Some(remaining) = cap.remaining {
                if remaining == 0 {
                    return Err(Denial::BudgetExhausted {
                        name: cap.name.clone(),
                    });
                }
                to_charge.push(current);
            }
            cursor = cap.parent;
        }
        for idx in to_charge {
            if let Some(cap) = self.caps.get_mut(idx) {
                cap.remaining = cap.remaining.map(|r| r.saturating_sub(1));
            }
        }
        Ok(())
    }

    /// Remaining budget, for reporting.
    #[must_use]
    pub fn remaining(&self, id: CapId) -> Option<u64> {
        self.caps.get(id).and_then(|c| c.remaining)
    }
}

/// The host of an absolute URL, for the allowlist check.
///
/// Deliberately tiny: authority decisions must not depend on a URL parser's quirks, so
/// this takes the authority component and nothing else.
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

    #[test]
    fn a_root_grant_is_unrestricted() {
        let mut b = Broker::new();
        let root = b.root("Net");
        assert!(b.authorize(root, Some("anywhere.example")).is_ok());
    }

    #[test]
    fn narrowing_restricts_and_cannot_be_widened() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let narrow = b.narrow(root, &["api.weather.gov".to_string()]);
        assert!(b.authorize(narrow, Some("api.weather.gov")).is_ok());
        assert!(b.authorize(narrow, Some("evil.example")).is_err());

        // Attempting to widen by re-narrowing with a broader list gains nothing.
        let widened = b.narrow(narrow, &["evil.example".to_string()]);
        assert!(
            b.authorize(widened, Some("evil.example")).is_err(),
            "attenuation must be strictly weakening"
        );
    }

    #[test]
    fn metering_is_consumed_and_then_denies() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let metered = b.meter(root, 2);
        assert!(b.authorize(metered, None).is_ok());
        assert!(b.authorize(metered, None).is_ok());
        assert!(matches!(
            b.authorize(metered, None),
            Err(Denial::BudgetExhausted { .. })
        ));
    }

    #[test]
    fn a_budget_cannot_be_evaded_by_deriving_a_child() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let metered = b.meter(root, 1);
        let child = b.narrow(metered, &["a.example".to_string()]);
        assert!(b.authorize(child, Some("a.example")).is_ok());
        assert!(
            b.authorize(child, Some("a.example")).is_err(),
            "the parent's budget must still bind"
        );
    }

    #[test]
    fn revoking_kills_the_whole_subtree() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let narrow = b.narrow(root, &["a.example".to_string()]);
        let grandchild = b.narrow(narrow, &["a.example".to_string()]);
        assert!(b.authorize(grandchild, Some("a.example")).is_ok());
        b.revoke(narrow);
        assert!(matches!(
            b.authorize(grandchild, Some("a.example")),
            Err(Denial::Revoked { .. })
        ));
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
}
