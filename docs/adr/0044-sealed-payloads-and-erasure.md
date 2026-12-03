# 44. Sealed payloads and erasure

- **Status:** Accepted
- **Date:** 2026-12-02

## Context

A journal is append-only and hash-chained, so that a change to it shows (§13.4). A record
like that keeps everything it was given, and some of what a run handles has to be erasable:
personal data, a customer's file, anything under a retention rule. The design reconciles
the two on purpose (§13.4):

> Payloads that may carry regulated data are stored **encrypted** and referenced by hash;
> erasure is **crypto-shredding** — destroy the key, retain the record's shape. A
> **tombstone** records that a redaction occurred, when, by whom, under what authority, and
> is itself journaled. Critically: raw content hashes of low-entropy values are reversible
> by enumeration, so payload references for label-carrying data use **keyed** hashing, and
> destroying the key destroys the correlation. Retaining "just the hash" of deleted
> personal data is not erasure and will not be described as such.

Neither half was built. Labels already say which data is regulated: a value carries them
from the place it was read ([ADR-0036](0036-labels-on-values.md)), and each recorded
interaction says which labels what it sent and what it was answered carried. But the
journal kept a labeled payload as it kept any other, in a `blob` in the clear. The ledger
([ADR-0029](0029-the-t0-ledger.md)), which keeps no payload, referred to it by its plain
BLAKE3 hash, and a plain hash of a short value gives the value to anyone who can guess it:
an email address, a yes or a no, a four-digit code. ADR-0036 and
[ADR-0041](0041-declassification.md) both say so and point here.

This record decides M35: where the key comes from and where it is kept, how a payload is
named and sealed, which payloads are sealed and which are not, what the format gains, how
each command reads a sealed record with and without its key, how a key is destroyed and
what the tombstone says, and what none of this shows.

## Decision

**A run that records a payload carrying a label makes one random key, keeps it in a file
apart from the record, and seals every such payload under it. The journal holds the payload
encrypted, and the journal and the ledger both refer to it by a hash keyed with that key.
`wyrd journal shred` destroys the key file and appends a tombstone that says what was
sealed, when the key was destroyed, by whom, and under what authority. A run that records
nothing labeled makes no key, and its record is byte for byte what it was.**

### The key

- **One key for each recorded run:** 32 random bytes from the operating system's
  generator. It is made the first time the run has a labeled payload to record, so a run
  with none never makes one. The run's journal and its ledger share it, and so name a
  payload alike. An execution of a preview is a run of its own, with a key of its own.
- **Its id** is the first 16 bytes, in hex, of BLAKE3's key derivation of the key under
  the context `wyrd.journal.v0 key id`. A record names its key by the id alone, in a `key`
  record. The key is never in a journal or a ledger.
- **It is kept in a file,** `<dir>/<id>.key`: one line, `wyrd.key.v0`, a space, and the key
  in hex. The directory is `.wyrd/keys` unless `--keys <dir>` names another, which is how a
  key is put on storage that deletes what it is told to. The file is created new and never
  written over, and it is on disk and synced before the `key` record or any sealed payload
  is written: nothing is ever sealed under a key that was not kept. On Unix the file is
  readable by its owner only. A key directory the toolchain makes holds a `.gitignore` of
  `*`, so a key is not committed by accident.
- **No passphrase, operating-system keystore, or key service** in this phase. The format
  names a key by its id and says nothing of where it is kept, and a recorder takes its key
  through one trait (`Keyring`), so another custody is an addition and not a change of
  format.

### Names and sealed payloads

Two more keys are derived from the run's key, each by BLAKE3's key derivation under a
context of its own: one names payloads (`wyrd.journal.v0 payload name`) and one seals them
(`wyrd.journal.v0 payload seal`).

- **A payload's keyed name** is `keyed:` and the hex of BLAKE3's keyed hash of its text
  under the naming key. A journal and a ledger write the same name. Without the key the
  name cannot be computed, so it cannot be held against a guess.
- **A sealed payload** is the text encrypted with ChaCha20-Poly1305 (RFC 8439) under the
  sealing key, with no associated data, and written as padded base64 of the ciphertext and
  its 16-byte tag. The nonce is the first 12 bytes of the hash in the payload's name.
- **Sealing is deterministic:** under one key a text has one name and one sealed form. A
  payload is therefore still written once however often it recurs, and a replay names what
  it sends without any nonce being stored. Two different payloads share a nonce only if 96
  bits of a keyed hash collide, which for *n* payloads under one key happens with
  probability about *n*²/2⁹⁷.
- **Opening** a sealed payload checks the tag, then that the text is UTF-8 and that its
  keyed name is the name it was kept under. A payload moved under another's name does not
  open.

### What is sealed

The writer and the reader use one table, which the specification holds and both verifiers
are tested against.

| Operation | Sealed when what it sent carried a label | Sealed when its answer carried a label |
|---|---|---|
| `fs.read` | | the text read |
| `fs.list` | | the names, as one payload |
| `fs.write` | the text written | |
| `http` | the request's headers and body | the response's headers and body |
| `model` | the system text and the prompt | the text returned |
| `tool` | the arguments | the result |
| `env` | | the value |
| `declassify` | the value, where it took a label off or put one on | |

Once a file names a key, its end is sealed whole: what the run printed, and the value it
returned. A run that handled labeled data may print it or give it back.

A side that carried no label stays a plain blob, so a file that names a key holds both. A
secret payload that carries a label (a value passed with `--env`, the headers a program
sent) is sealed in the journal and still marked secret. In a ledger it is still the word
`secret`, never a hash.

### What is not sealed

Sealing covers payloads. These stay in the clear in every record:

- Paths, URLs, hosts, and the names of environment variables, including the target each
  event's provenance names. Data a program writes into a path or a URL is recorded as the
  path or the URL.
- The header: the program's source, the grants, the labels and clearances, and each
  `--env` value as a secret blob, which is written before any key is made.
- Label names, and a declassification's labels and its reason.
- Whether a file exists, status codes, token counts and cost, and the size and hashes a
  cited file is recorded by.
- Times, and the size of every payload, a sealed one's included.
- Error messages: what an operation failed with, and what a run stopped with.
- That two sealed payloads under one key are the same payload.
- The tombstone.

And these are never sealed, because nothing in them carries a label when it is recorded:

- Data that a program labels only after reading it from an unlabeled place. Label the
  place the data comes from.
- Data that was declassified to no label and then sent on.
- Anything recorded through a session or the Python SDK, or by the component: values
  carry no labels there.
- A journal recorded before this decision. It keeps its labeled payloads in the clear, and
  no command seals them afterwards.

### The format

The format stays `wyrd.journal.v0` and gains three kinds of record:

- `key`, once, after the header and before the first sealed payload or keyed name: the
  key's id.
- `sealed`, in a journal only: a payload's keyed name, its sealed text, and whether it is
  secret.
- `tombstone`, last of all, after the end where there is one: the key's id, when it was
  destroyed, by whom, under what authority, how many payloads were sealed under it, the
  labels they carried, and the toolchain that wrote it.

A reader checks six more rules, each with a name: `no-key`, `second-key`, `seal-form`,
`unsealed`, `tombstone-key`, and `after-tombstone`. `unsealed` is the one that holds the
table above: in a file that names a key, a payload the table seals may not be referred to
by a plain hash, or written out as a list.

A verdict takes no key. It checks the chain and the form of every record, a sealed one's
included, and it reports three more facts: the key's id, how many payloads are referred to
by a keyed name, and whether the file holds a tombstone. So a record still verifies, by
either verifier, after its key is destroyed. Whether a sealed payload is what its name says
is checked only with the key.

A file that names no key is read exactly as before, so every journal in the field still
verifies and replays. An older reader refuses a sealed file at its `key` record, an
unknown kind, and misreads nothing. The first line did not change, since a new one would
have changed every recording, labeled or not.

### Recording is strict

A recorder never writes a labeled payload in the clear. Where the run has no place to keep
a key, or the key cannot be kept, the recording fails at that interaction and the run
stops. Nothing of the interaction is written, and where it would have sent labeled data
the key is kept before the act is made, so an act whose record could not be sealed is not
made. The report carries the repair: `--keys <dir>`, a directory that can be written.

A run that records nothing needs no key and runs as it always did.

### Reading a sealed record

Every command that reads a record takes `--keys <dir>` and looks there for the key by its
id.

- **`wyrd journal verify`** with the key opens every sealed payload and holds it to its
  name. A payload that does not open fails the check. Without the key the record is
  reported intact, with what was not opened and the flag that would open it.
- **`wyrd journal show`** gives a sealed payload's size and its keyed name, never its
  text. The run's value and output are shown only with the key.
- **`wyrd replay`** with the key replays the whole run. Without it, the replay runs and
  compares every interaction before the first sealed payload and stops there with the
  status `sealed`: it neither diverged nor finished, and it says which event stopped it.
- **`wyrd why`** shows a sealed result only with the key. From the ledgers, it can hold a
  file to what a run wrote only with the key, and without it says that it cannot tell.
- **`wyrd run --execute`** and **`wyrd durable resume`** go on only with the key: both
  answer from the record, and what they answer with is sealed.
- **`wyrd journal redact`** copies the key record, the sealed payloads, and the tombstone
  as they are. A response whose headers are sealed is left whole and counted.

### Erasure

`wyrd journal shred <file> --as <principal> --authority <text> [--keys <dir>]` destroys
the key the file names. In order:

1. The file is verified, and the key file is held to the id the record names.
2. A marker, `<id>.shredding`, is written and synced in the key directory: who, when, and
   under what authority.
3. The key file is overwritten with zeros, synced, and deleted.
4. The marker is renamed `<id>.shredded`.
5. The tombstone is appended to the file and synced.

A command that stops partway is finished by running it again: the marker says what was
begun. The run's other record names the same key, and `shred` on it writes its tombstone
from the marker (status `marked`), needing no flags. The report lists the ledgers in
`.wyrd/ledger` that name the key and hold no tombstone yet, each with its command.

Once a tombstone or a marker says a key was destroyed, no command looks for the key. A key
file that holds that key and is found all the same is a copy that was kept or put back:
`journal verify` fails and names it, and `shred` destroys it again. A file under the key's
name that holds another key is never taken for it, and never destroyed.

`shred` does nothing, and says why, where the file is broken, names no key, the key is
not in the directory and nothing says it was destroyed, either flag is missing, the
principal does not parse, or the key file holds another key. A file recorded before
payloads were sealed is refused with the first event that keeps a labeled payload in the
clear, and the plain statement that no command takes it out.

### What erasure shows, and what it does not

After the key is destroyed, what was sealed cannot be read from the record, and a keyed
name cannot be held against a guess. The record's chain and form still verify.

It is not shown that the key is gone. Overwriting and deleting a file does not reach a
backup, a synced folder, a snapshot, or the old blocks of a filesystem or a device that
keeps them, and whoever holds a copy of the key reads everything sealed under it. The
tombstone is the operator's statement that the key was destroyed, by whom, and under what
authority. It is unsigned, like the rest of the record. A key destroyed by hand, outside
the command, leaves no tombstone. What `shred` prints for a person says these limits each
time.

### Diagnostics

No diagnostic code was added or changed. A run that cannot keep its key stops through the
run's existing error path, and every other refusal here is a report about a record, like a
divergence or a broken link. Where one flag would fix a refusal, the `--json` report
carries it as data (`repair`, with the flag and its value). A destroyed key has no repair,
by design. Leaving the registry alone also leaves the published G1 journals replaying.

### The corpus and the second verifier

The conformance corpus holds a labeled run in two forms. Cases named `sealed…` and
`shredded…` are as Weft records one now, under a key the corpus publishes (`seal.json`,
with known answers for the derived keys, the keyed hash, and five payloads). Nothing real
is recorded under that key. Every other case is the earlier form, byte for byte what the
corpus held, so that a reader is still held to the journals already in the field.

The Python verifier checks a sealed file's form, as a verdict does, and takes no key. Its
BLAKE3 gained the keyed hash and key derivation. Its tests carry a ChaCha20-Poly1305
written from RFC 8439, which opens every sealed payload in the corpus: the sealing is
described well enough to be read by code that shares nothing with Weft.

## Alternatives considered

- **A passphrase, the operating system's keystore, or a key service.** Each is a better
  home for a key than a file, and each adds a prompt, a platform, or a service. A file
  works on every system the toolchain runs on and in CI, and `--keys` puts it where the
  operator's storage does the deleting. The `Keyring` trait is where another custody goes.
- **One long-lived key for an installation.** One run could not be erased without erasing
  all of them, and the same payload would have the same name in every record, which links
  records by what they hold. A key for each run gives up nothing I need.
- **A key for each payload, or for each label.** Finer erasure, at the cost of a key file
  per payload, or a rule for a payload that carries two labels and a tombstone that speaks
  for part of a record. A run is the unit a retention rule acts on. The format holds one
  key to a file (`second-key`), and a later version could name more.
- **Sealing every payload.** A recording with no labels would no longer be byte for byte
  what it was, every replay would need a key, and the published journals would stop
  verifying against their heads. Labels are how an operator says which data is regulated.
- **A random nonce stored with each payload.** It would hide that two payloads are equal.
  It would also make a payload's sealed form differ each time it is written, so a journal
  could not keep it once, and a replay could not name what it sends. Under one run's key,
  equality is a small thing to show.
- **HMAC-SHA-256 for names, AES-GCM for sealing.** BLAKE3 is already the journal's hash,
  its keyed mode and key derivation are part of its specification, and the Python verifier
  has it in a few hundred lines. ChaCha20-Poly1305 needs no hardware support to be fast or
  constant-time, and is short enough to write out in a test.
- **A new first line, `wyrd.journal.v1`.** It would have changed every recording. The
  durable kinds were added to `v0` the same way.
- **Diagnostic codes for the refusals.** A change to the registry is a change to what a
  model is shown, and costs a G1 measurement. Nothing here is a fact about a program.
- **Sealing the journals already recorded.** A command that rewrote an old journal would
  give it a new head and leave the old file's bytes wherever they had been copied. It
  would read as erasure and not be one, so it is not offered.

## Consequences

- A labeled payload is no longer in a journal in the clear, and a ledger no longer holds a
  hash of one that anyone can compute. ADR-0036's and ADR-0041's statements to the contrary
  hold only for records made before this decision.
- A recorded run that handles labeled data now depends on a second file. Lose the key file
  and the record still verifies, and nothing sealed in it is read again. That is the
  mechanism, and it is also a way to lose a record by accident: the key directory wants
  the care the journal gets, kept apart from it.
- These are now compatibility surfaces, and a change to any of them stops existing sealed
  records from opening or verifying: the three context strings, the `keyed:` name, the
  sealed text's encoding, the key file's one line, the 28 rule names, and the kinds and
  fields of the three records. The reports `wyrd.journal.shred.v0` and the marker
  `wyrd.key.shred.v0` are versioned like every other `--json` face.
- The journal crate gains two dependencies, `base64` and `zeroize`, and the host one,
  `ring`. All three were already in the lock file, through the HTTPS client. The journal
  is one of the crates the WebAssembly component is built from, so its two are on the
  list a test holds those crates to: neither opens a file, a socket, a clock, or a source
  of randomness, and the component still imports only what a run reaches. The cipher and
  the key's random bytes stay in the host, which lends them.
- A recording with no labels is unchanged. The six G1 journals, the planner's, and the
  Golem experiment's verify with the heads they had, and the sixth G1 journal replays.
- Sealing costs a keyed hash and an encryption for each labeled payload. The cost is not
  measured here: G5 measures labels off and on, on Reeve's workload (M37).
- Not built: signing (M36), so a record rewritten with every link computed again still
  verifies, a tombstone included; any custody but a file; erasing part of a run; sealing
  what the list above leaves in the clear; and a review of this design by counsel, which
  the phase's gate asks for and a build cannot do (M37).
