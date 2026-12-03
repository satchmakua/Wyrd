//! What a run tells the policies it is held to (M29, ADR-0034): the facts of what was
//! granted, and of the principal acting, in the vocabulary
//! [`wyrd_check::policy::FACTS`] states.

use std::collections::BTreeSet;

use wyrd_check::policy::{Fact, Facts};
use wyrd_store::Principal;

use crate::grants::{FsGrant, Grants, NetGrant};

/// The facts of what was granted, which hold for the whole run. A budget the operator
/// did not set is unbounded (`None`); one on a capability not granted at all is 0.
#[must_use]
pub fn grant_facts(grants: &Grants) -> Facts {
    let mut facts = Facts::new();
    let net = grants.net.is_some();
    facts.insert(
        "net.hosts",
        match &grants.net {
            None => Fact::Set(Some(BTreeSet::new())),
            Some(NetGrant::Any) => Fact::Set(None),
            Some(NetGrant::Hosts(hosts)) => Fact::Set(Some(hosts.clone())),
        },
    );
    facts.insert(
        "net.methods",
        Fact::Set(if net {
            grants.net_methods.clone()
        } else {
            Some(BTreeSet::new())
        }),
    );
    facts.insert(
        "net.requests",
        Fact::Limit(if net { grants.net_requests } else { Some(0) }),
    );
    let paths = |pick: fn(&FsGrant) -> bool| {
        Fact::Set(Some(
            grants
                .fs
                .iter()
                .filter(|grant| pick(grant))
                .map(|grant| grant.path.clone())
                .collect(),
        ))
    };
    facts.insert("fs.read", paths(|grant| grant.read));
    facts.insert("fs.write", paths(|grant| grant.write));
    let model = !grants.models.is_empty();
    facts.insert("model.ids", Fact::Set(Some(grants.models.clone())));
    let budget = |value: Option<u64>| Fact::Limit(if model { value } else { Some(0) });
    facts.insert("model.calls", budget(grants.model_budget.calls));
    facts.insert("model.tokens", budget(grants.model_budget.tokens));
    facts.insert("model.usd", budget(grants.model_budget.nanodollars));
    // The labels a granted `Declassify` covers (M32): none, when none was granted.
    facts.insert(
        "declassify.labels",
        Fact::Set(Some(grants.declassify.clone())),
    );
    facts
}

/// A principal's own kind: `human`, `service`, `agent`, or `model`.
#[must_use]
pub fn kind_of(principal: &Principal) -> String {
    principal.link().kind().label().to_string()
}

/// The links of a principal's chain, each `kind:name` (a model's version left off, so a
/// policy can name the model whatever its version).
#[must_use]
pub fn chain_of(principal: &Principal) -> BTreeSet<String> {
    principal
        .lineage()
        .iter()
        .map(|link| format!("{}:{}", link.link().kind().label(), link.link().name()))
        .collect()
}

/// Add the facts of the principal acting: `principal.kind`, `.depth`, and `.chain`.
pub fn add_acting(principal: &Principal, facts: &mut Facts) {
    facts.insert("principal.kind", Fact::Text(kind_of(principal)));
    let depth = u64::try_from(principal.lineage().len()).unwrap_or(u64::MAX);
    facts.insert("principal.depth", Fact::Count(depth));
    facts.insert("principal.chain", Fact::Set(Some(chain_of(principal))));
}

/// Every fact of a run, for the principal acting.
#[must_use]
pub fn run_facts(grants: &Grants, principal: &Principal) -> Facts {
    let mut facts = grant_facts(grants);
    add_acting(principal, &mut facts);
    facts
}

#[cfg(test)]
mod tests {
    use super::*;
    use wyrd_check::policy::{Known, FACTS};

    #[test]
    fn a_run_states_every_run_fact_and_no_other() {
        let grants =
            Grants::parse(&["net=api.github.com", "fs.read=data", "model=anthropic/x"]).unwrap();
        let principal = Principal::parse("human:satchel/agent:reeve").unwrap();
        let stated: BTreeSet<&str> = run_facts(&grants, &principal).keys().copied().collect();
        let run: BTreeSet<&str> = FACTS
            .iter()
            .filter(|fact| fact.known == Known::Run)
            .map(|fact| fact.name)
            .collect();
        assert_eq!(stated, run);
    }

    #[test]
    fn what_was_not_granted_is_nothing_and_what_was_not_bounded_is_unbounded() {
        let none = grant_facts(&Grants::default());
        assert_eq!(none["model.usd"], Fact::Limit(Some(0)));
        assert_eq!(none["net.hosts"], Fact::Set(Some(BTreeSet::new())));
        let granted = grant_facts(&Grants::parse(&["net=*", "model=anthropic/x"]).unwrap());
        assert_eq!(granted["model.usd"], Fact::Limit(None));
        assert_eq!(granted["net.hosts"], Fact::Set(None));
        assert_eq!(granted["net.methods"], Fact::Set(None));
        let principal = Principal::parse("human:satchel/model:claude@2026-11-19").unwrap();
        let mut facts = Facts::new();
        add_acting(&principal, &mut facts);
        assert_eq!(facts["principal.kind"], Fact::Text("model".into()));
        assert_eq!(facts["principal.depth"], Fact::Count(2));
        assert_eq!(
            facts["principal.chain"],
            Fact::Set(Some(
                ["human:satchel".to_string(), "model:claude".to_string()].into()
            ))
        );
    }
}
