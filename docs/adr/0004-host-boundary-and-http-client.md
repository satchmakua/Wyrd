# 4. One host boundary for all real I/O, and `ureq` behind it

- **Status:** Accepted; one consequence corrected by
  [ADR-0005](0005-journal-format.md) (the journal needed two small interpreter hooks)
- **Date:** 2026-11-11

## Context

Until M8 a Wyrd program could compute, print, and draw seeded random numbers, and
nothing else: capability operations were authorized by the broker and then answered
with a placeholder. M8 makes file and network access real, which raises three
questions at once.

1. **Where does real I/O live?** The design forbids ambient authority in library code
   (§9.4), and the interpreter is library code. It also wants the journal (M9) to
   record *every* external interaction (§13.2), and wants Phase 1's services to sit
   behind interfaces an adapter could satisfy, so that the build-or-ride decision of
   §20.2.8 stays open.
2. **How is a filesystem path confined** beneath a granted directory, given that a
   path can leave it by `..` or by a symbolic link?
3. **What makes HTTP requests?** This is the workspace's first substantial runtime
   dependency, and TLS comes with it.

## Decision

**One interface, `wyrd_eval::Host`, is the only way a run reaches the world.** The
interpreter owns no file handle, socket, clock, or environment. Each external
interaction — resolve a path, read, write, list, make one HTTP request, read an
environment variable, read the real clock — is a method on a `Host` the embedder
passes in, called only after the broker has authorized it. `wyrd-eval` ships
`NoWorld`, a host that refuses everything, as the default.

**A new crate, `weft-host`, implements `Host` for the real world**, and is the one
crate in the workspace that performs I/O on a program's behalf. `wyrd-cli` constructs
it and hands it to the run together with the operator's grants.

**A path is checked twice, and used once.** First *as written* — made absolute, `.`
and `..` removed from the text, the filesystem untouched — against the granted
directories. Asking where a path really leads is itself an act (on Windows, a path
naming a network share contacts that server just to see whether a file is there), so a
path outside the grant on its face is refused without the question being asked. Then
*as it resolves* — every link and `..` followed by the operating system — against the
granted directories' real locations. The operation is then performed on that resolved
location, which has no link left in it to follow.

**HTTP is `ureq` 3.5 with `rustls` and the bundled Mozilla roots.** It is used one
request at a time: redirects off, error statuses returned as responses, no proxy taken
from the environment. The interpreter follows redirects itself, so that each hop is
authorized by the broker as the request it is. URLs are parsed once, strictly, in
`wyrd-eval`, and the client is given the URL *rebuilt from the parsed parts*, so
there is no second parser to read it differently than the broker did.

## Alternatives considered

- **I/O inside the interpreter, guarded by the broker.** Smaller, and it would have
  put ambient authority in a library and given the journal nothing to wrap.
- **`cap-std` for the filesystem.** It confines path resolution beneath a directory
  handle and resists a concurrent process swapping a directory for a link. Not taken:
  the threat M8 is built for is the *program*, which has no operation that creates a
  link or moves a directory, so it cannot change where a path leads between the check
  and the use. A process that can write inside a granted directory already holds more
  authority than the program. This is stated as a boundary below, and `cap-std` is the
  upgrade path if the model changes (actors, or mutually distrusting principals
  sharing a directory).
- **`reqwest`.** Asynchronous, with a runtime the interpreter does not otherwise need
  (direct mode, §9.6), and several times the dependency weight.
- **A hand-written HTTP/1.1 client.** No dependency, and no TLS — which makes it
  useless against real APIs.
- **The platform's TLS (`native-tls`).** Follows the operating system's trust store,
  which suits corporate networks, and makes builds differ by platform and need OpenSSL
  on Linux. `rustls` with bundled roots builds the same everywhere. The cost is that a
  private certificate authority is not trusted; `ureq`'s `platform-verifier` feature is
  the upgrade path.

## Consequences

- M9's journal is a `Host` that wraps another and records what passes through; replay
  is a `Host` that answers from the record. Neither needs the interpreter to change.
- Embedding (`libweft`, M11) supplies its own `Host`. A host that exposes other tools
  as capabilities is the same interface, widened.
- `wyrd-eval` stays free of I/O and of the HTTP client's dependency tree; only
  `weft-host` and the CLI build it.
- **Boundaries, stated plainly.** Confinement holds against the program, not against
  another process racing it inside a granted directory. A hard link inside a granted
  directory *is* the file it links to. TLS is exercised in tests only as far as a
  handshake against a local server that does not speak it; no test verifies a real
  certificate chain, because tests do not touch the public internet. Proxies are not
  supported, and grants name exact hosts — there are no wildcards for subdomains.
