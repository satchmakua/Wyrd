# 3. Registry namespaces and when to publish

- **Status:** Accepted (publishing timing) / Open (final names — see §21.2)
- **Date:** 2026-08-03

## Context

Two questions came up together: *should the project publish to crates.io now?* and
*are the names actually available?* They turned out to be the same question.

The foundational design (§21.2) already flags the names as provisional — "Wyrd" and
"Weft" are "adopted pending a trademark and domain sweep plus a buyer-facing name
test," with fallbacks on file in order: **Loam**, then **Koine + Stoa**. That sweep was
scoped to *trademarks and domains*. It did not cover **package-registry namespaces**,
which matter more than usual here because the adoption strategy (§5.3) ships **Python
and TypeScript SDKs first** — so PyPI and npm are the primary storefronts, not crates.io.

### The sweep (2026-08-03)

| Name | crates.io | PyPI | npm |
|---|---|---|---|
| `wyrd` | taken — ECS, v0.1.0, last touched **Dec 2020** | taken — "Domain driven security" helpers, v0.8.1, **Oct 2021** | taken — perf-measurement tool, v0.1.3, **May 2022** |
| `weft` | taken — HTML templating, v0.1.2, Nov 2023 | **taken — see below** | taken — Google Web Fonts wrapper, v1.3.1, Jun 2022 |
| `loam` | taken — file-based tree storage, v0.6.2, **actively maintained (May 2026)** | — | — |
| `koine` | **free** | — | — |
| `stoa` | taken — v0.1.0, description literally "Name reservation", 3 lines, Feb 2026 | — | — |
| `wyrd-lang` | **free** | — | — |

**The material finding is PyPI `weft`.** It is not an abandoned squat: v0.9.94, released
May 2026, described as *"The durable task substrate for agent systems. Persistent
managers, multiprocess isolation, comprehensive observability."* That is Weft's exact
lane — Lane 3 agent infrastructure (§5.1), overlapping the kernel's journal, durable
execution, and isolation-backend responsibilities (§15.1). An actively-developed
package with a near-identical name in a near-identical problem space is a different
class of problem from a dead ECS crate, and it lands squarely on the *trademark* half of
the §21.2 action item rather than the *availability* half.

Everything else is either abandoned (`wyrd` everywhere; `weft` on crates.io/npm) or an
explicit squat (`stoa`). Registry name transfers are possible in principle but the
crates.io team reassigns names rarely; none of this should be planned around.

### On publishing now

Arguments against, independent of naming:

1. **Nothing runs yet.** M0–M3 deliver lex → parse → canonical form → content-addressed
   hashing → effect inference. The interpreter (`wyrd run`) is M4. Publishing something
   presented as a systems language that cannot execute a program is the kind of
   overclaim §11.1 and §15.4 exist to prevent.
2. **It inverts the adoption sequence.** §5.3 is "Weft before Wyrd" — runtime plus SDKs
   are the wedge; the language follows. crates.io is not where the first users are.
3. **The compatibility surfaces are still moving.** §19.1 governs diagnostic codes and
   `--json` schemas like an ABI. Definition hashes changed twice during M2–M3 alone (the
   `_N` → `#N` placeholder fix, then match-arm shadowing and `uses {}`). Publishing
   invites dependencies on things still under correction.
4. **Registry publishing is permanent.** Versions can be yanked; crate names cannot be
   deleted or released. The only argument *for* publishing early — reserving a short
   name — is already foreclosed by the table above.

## Decision

1. **Do not publish to any package registry yet.** Revisit at the end of Phase 0 (after
   M5: holes + WyrdBench) or with Phase 1, when `wyrd run` works and there is a
   published learnability number (§7.1, G1) to ship alongside it — the point at which
   the flagship demonstration (§1.5) has beats worth showing.
2. **Fold package registries into the §21.2 name sweep**, alongside trademarks and
   domains, and treat PyPI/npm as first-class because of the SDK-first strategy.
3. **Escalate the `weft` collision to the trademark review** rather than treating it as
   a naming inconvenience. The final name decision stays open and stays with the §21.2
   process (counsel + buyer test); this ADR supplies evidence, not a verdict.
4. **If the names survive review**, publish under a namespaced crate — `wyrd-lang` is
   free — rather than contesting the abandoned `wyrd`. A crate's package name does not
   constrain its binary name: a crate published as `wyrd-lang` can ship a `[[bin]]`
   named `wyrd`, so `cargo install wyrd-lang` still yields a `wyrd` executable. The
   internal crates are already namespaced (`wyrd-syntax`, `wyrd-store`, `wyrd-check`,
   `wyrd-cli`), so no restructuring is implied.

## Consequences

- No public artifact exists yet that can be depended upon, so the `--json` schemas,
  diagnostic codes, and definition hashes stay free to change through Phase 0 — which
  they demonstrably still need.
- The naming risk is now *identified and evidenced* rather than latent. The cost of
  discovering the PyPI `weft` overlap later — after a public launch — would have been
  far higher than discovering it now.
- The short names `wyrd` and `weft` are not obtainable on the major registries by
  default. Any plan that assumed them needs the namespaced fallback or a rename.
- Making the **GitHub repository public** remains a separate, lower-stakes, reversible
  decision, and is the cheaper way to get the work in front of people before registry
  publication is appropriate.
- This ADR should be revisited when §21.2's trademark sweep and buyer test conclude;
  if the names change, mark it superseded rather than editing the history.
