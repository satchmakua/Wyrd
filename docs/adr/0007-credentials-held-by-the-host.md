# 7. Credentials held by the host, attached at egress

- **Status:** Accepted
- **Date:** 2026-11-13

## Context

M13 measures G1 with a model behind an API key, and the measurement's evidence is its
journal: the published number comes with a run anyone can replay offline (ROADMAP,
M13). That journal has to be publishable, and as ADR-0005 left things, it could not be
if the program used the key:

- A value a program reads with `env.get` is recorded, because replay needs it; marked
  secret, it is hidden from `show`, but the file still holds it.
- The headers a program sends are recorded the same way, for the same reason.

More generally, a program that holds a credential can leak it: print it, send it to
another host, put it in a URL. The design's answer to authority is that the broker
holds it and the program holds only what it was granted (§9.4, §13.8). A credential is
authority over an account; it belongs with the broker too. Reeve needs exactly this
— the repository token must never enter a plan's values or the journal
([`docs/reeve.md`](../reeve.md)) — so the mechanism is not a benchmark convenience.

The constraints: no new language surface before M13's number is in (ROADMAP), nothing
that blurs what the journal guarantees, and nothing a program can use to learn the
value.

## Decision

**The operator names a credential; the host attaches it.**
`wyrd run --credential HEADER@HOST[:PORT]=ENV` reads the variable `ENV` when the run
starts — it must be set and non-empty, or the run does not start — and the host sends
its value as the header `HEADER` on every request to exactly that authority.

- **The program never has it.** The value is not in the program's environment (a
  variable named both with `--credential` and with `--env` is refused before the run),
  not in any value, and not in any answer the program receives.
- **The recorder never sees it.** The recorder wraps the real host (ADR-0005), and the
  real host attaches the header beneath it: the journal records the request as the
  program made it.
- **Exact authority.** The host must match exactly; the port must match when one is
  given. A credential goes only over HTTPS, except to a loopback address (`127.0.0.1`,
  `localhost`, `[::1]`), so tests and local services can use one. It never follows a
  redirect, because the host follows none (ADR-0004).
- **The operator's value wins.** A header the program set with the same name is
  dropped, so a request carries one value for it, the operator's.
- **The journal says what was attached, not what it was.** The header lists each
  credential's header, authority, and variable name, and `wyrd journal show` prints
  it: `credential x-api-key@api.anthropic.com from ANTHROPIC_API_KEY — attached by the
  host; the program never had it`. A credential's debug form shows its size only.

A model request can take minutes, so `--net-timeout SECONDS` (30 by default) sets how
long the host waits for any one response.

## Alternatives considered

- **The program reads the key from its environment and sends it.** The journal holds
  the key, so it cannot be published, and the program can leak it. This is what the
  decision exists to avoid.
- **Redact the header from the journal.** Replay compares each request by its payloads'
  hashes; a redacted record no longer matches the request the program makes, so the
  journal would replay only for someone who has the key. And the program still holds
  it.
- **A `Secret` value in the language** — opaque, usable only as a header. More general,
  and it is where secret labels lead (§11.3, Phase 4). But it adds language surface
  before M13's number is in, which the roadmap rules out, and a value the program holds
  is a value it can try to move. The broker-held form needs no language change.
- **A local proxy that adds the header.** One more moving part, and the journal would
  show requests to the proxy, not to the authority they reached.

## Consequences

- The M13 journal can be published. A CI test checks that a credentialed run's
  journal holds no byte of the value and names the variable, that every request
  carried the key, and that a program cannot read it with `env.get`.
- Replay needs no credential: it answers from the record.
- **Boundaries, stated plainly.** The value lives in the operator's environment and in
  the host process; whoever can read those has it. Attachment is per authority, not
  per capability: every request the program makes to that authority uses the
  operator's account, so the grant (`net=HOST`), the request meter, and the program's
  own budget are what bound its use. Header credentials only — no keys in query
  strings, no request signing, no token refresh. Reeve's model capability (M15) will
  need attachment per capability and a meter in money, not requests.
