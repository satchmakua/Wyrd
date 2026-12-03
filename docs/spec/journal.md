# The journal format, `wyrd.journal.v0`

**Status: draft.** The foundational design begins its specifications early and makes them
normative at 1.0, and it puts the journal's wire format among the 3.0-class commitments
(§19.1). Until then this document says what Weft writes and how a reader checks it, and the
rules any change to the format keeps. Section references (§N) point into
[the foundational design](../Wyrd_Weft_Foundational_Design_v0_2.md).

A journal is the record of one run: what the run was, and every interaction it had with the
world, with what the world answered (§13). Anyone holding a journal can check it offline,
and needs nothing from Weft to do it: this document, a JSON parser, and BLAKE3 are enough.
Reading what a journal keeps sealed takes its key as well, and ChaCha20-Poly1305
(section 18). Two readers check every journal in the conformance corpus
([`conformance/journal/`](../../conformance/journal/README.md)) and agree on every verdict:
Weft's own (`wyrd journal verify`), and one written from this document in Python's standard
library alone (`python -m weft.journal verify`, in [`sdk/python`](../../sdk/python/README.md)).

The tables below are read by tests. Each is preceded by a comment naming it, and a test fails
when Weft writes a record kind, a field, or an operation that a table does not name.

## 1. Terms

- **Record**: one line of the file after the first. Records are numbered from 1, so record
  *n* is on line *n* + 1.
- **Payload**: the JSON object a record carries.
- **Link**: the hash at the start of a record, which commits to the record and to every
  record before it (section 3).
- **Head**: the last record's link. It names the whole file.
- **Blob**: a record holding a piece of text the run read or sent: a file's contents, a
  request's body, the program's source. Other records refer to it by its hash.
- **Sealed payload**: a record holding such a text encrypted, because it carried a label
  (§11.3). Other records refer to it by a **keyed name**: `keyed:` and a hash of the text
  that only the key gives (section 18).
- **Key**: 32 random bytes made for one recorded run, under which its labeled payloads are
  sealed and named. It is never in the file, which names it by an id.
- **Tombstone**: the record saying a file's key was destroyed, so what the file seals can
  no longer be read (section 18).
- **Event**: one interaction with the world, such as a file read or an HTTP request, or a
  declassification, which a run makes on its own data and which reaches nothing (section 6).
- **Act**: an event that changes the world: a file written, or an HTTP request whose method
  is not `GET`. Every other interaction with the world is an **observation**. A
  declassification is neither: it changes nothing in the world and asks it nothing.

Weft writes three files in this format, and one reader reads all three:

- A **journal** (`.wyj`) holds every payload, so the run can be replayed offline: T2 in
  §13.3's tiers, or T1 when the run is durable (section 8).
- A **ledger** (`.wyl`) holds each payload's hash and never the payload: what ran and what
  it touched, but not enough to replay (T0, section 9).
- A **derived journal** is a journal copied with some response headers left out, so that it
  can be published (section 12).

## 2. The file

1. The file is UTF-8 text.
2. Lines end with LF (`\n`). A CR (`\r`) just before the LF is not part of the line, so a
   journal whose line endings were converted to CRLF reads the same and has the same head.
3. Line 1 is exactly `wyrd.journal.v0`.
4. Every later line is one record: its link, as 64 lowercase hexadecimal digits, one space,
   and its payload, a JSON object written on one line.
5. The writer ends every line with LF, the last one included. A reader checking the file
   whole accepts a last record without its LF. A reader resuming a durable run keeps only
   the lines that end with LF, because a last line without one was being written when the
   run stopped (section 8).
6. There are no blank lines and no comments. A blank line anywhere but after the last LF is
   a line that is not a record.

## 3. The chain

Every link is a BLAKE3 hash: the default hash of the BLAKE3 specification, 32 bytes long,
with no key. `conformance/journal/blake3.json` holds known answers to test an implementation
against.

1. The link before the first record is the hash of the 15 bytes `wyrd.journal.v0`:
   `658d2cb10cafd24d35033c8f5fc28fd89d74ba1c9fee14b67d6b02c3532e0954`.
2. A record's link is the hash of the link before it, as its 32 bytes, followed by the
   payload's bytes exactly as they are on the line: everything after the first space, up to
   the end of the line, without the CR or LF.
3. The line begins with the link in lowercase hex. A reader computes the link and compares
   it with the text as written, so a link written in capitals does not match.
4. The head is the last record's link.

Changing any byte of a record breaks that record's link. Removing, inserting, or reordering
records breaks the link of the first record out of place. So the first record that does not
match its link is where the file was changed. What the chain cannot show is a rewrite that
computes every later link again: that file is consistent with itself, and only a head kept
somewhere else tells it apart from the original (section 14).

## 4. Payloads

The writer writes compact JSON: no whitespace between tokens, the `kind` first, the other
fields in the order the tables below list them, the names inside a `json` value (an event's
`args` and `result`) in sorted order, characters outside ASCII as themselves, and only the
escapes JSON requires (`\"`, `\\`, and control characters, as `\n`, `\r`, `\t`, `\b`, `\f`,
or `\u00xx` in lowercase hex). A reader must not depend on any of that. The link covers the
bytes as they are, and the reader parses them as JSON.

A reader takes a payload as a record when all of the following hold. Otherwise the record
breaks the rule `record`.

1. It is a JSON object (RFC 8259) with no more than 127 levels of nesting, counting the
   object itself. `NaN`, `Infinity`, a number too large for a double, and a `\u` escape of a
   lone surrogate are not JSON.
2. Its `kind` is a string naming one of the kinds in section 5, and appears once.
3. Every field of that kind's table is present when its **Written** column says `always`
   and its type does not end in `or null`. Any other field may be absent.
4. Every field present has its type:

   | Type | A value of it |
   |---|---|
   | `string` | a JSON string |
   | `boolean` | `true` or `false` |
   | `u64` | an integer from 0 to 2^64 − 1 |
   | `i64` | an integer from −2^63 to 2^63 − 1 |
   | `json` | any JSON value |
   | `list of T` | an array whose items are each a T |
   | `object` | an object holding the fields of the table named for it |
   | `T or null` | a T, or `null` |

   A number is an integer when it is written with no fraction and no exponent and lies
   between −2^63 and 2^64 − 1. Any other number is a double, and so is `-0`. A field typed
   `u64` or `i64` takes only an integer in its range: not `1.0`, not `-0`, not `true`.
5. In the record, and in every object inside it that a table describes, no field of that
   table is named twice. A name that is not one of the table's fields is ignored, however
   often it appears, though the link still covers it. Inside a `json` value, a name
   repeated in an object takes its last value.

Two `json` values are **the same** when both are null, both the same boolean, both integers
of one value, both doubles of one value, both the same string, both arrays of the same
values in order, or both objects with the same names and the same value for each. An integer
is never the same as a double, nor a boolean as a number.

## 5. Records

<!-- table: kinds -->
| Kind | What it is | Where it may be |
|---|---|---|
| `blob` | A payload, kept once by its hash | Before the first record that refers to it; never in a ledger |
| `run` | The header: the program, and everything the run was under | Once, before every record but blobs |
| `event` | One interaction with the world | After the header, numbered from 0 |
| `intent` | An act about to be made | In a durable journal only, before the act's event (section 8) |
| `resumed` | Where a run that had stopped was resumed | In a durable journal only (section 8) |
| `end` | How the run finished | Last, but for a tombstone; a journal without one is of a run that stopped before it finished |
| `key` | The key the file's labeled payloads are under, by its id | Once, after the header, before the first sealed payload and the first keyed name (section 18) |
| `sealed` | A payload that carries a label, kept encrypted by its keyed name | After the key, before the first record that refers to it; never in a ledger |
| `tombstone` | Where the file's key was destroyed | Last, after the end if there is one; nothing follows it (section 18) |

### `blob`

<!-- table: fields blob -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `hash` | `string` | always | The BLAKE3 hash of `text`'s UTF-8 bytes, in lowercase hex: the name records refer to it by |
| `secret` | `boolean` | when true | The payload is a secret: kept for replay, and never shown (section 7) |
| `text` | `string` | always | The payload |

### `run`: the header

<!-- table: fields run -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `wyrd` | `string` | always | The version of the toolchain that recorded the run |
| `recorded_at_ms` | `i64` | always | When it was recorded, in milliseconds since the Unix epoch |
| `program` | `object` | always | The program the run ran |
| `entry` | `string` | always | The function the run started at; `process` for a process (section 11) |
| `grants` | `list of string` | always | The operator's grants, as written (`fs.read=data`) |
| `env` | `list of object` | always | The environment variables the program could see |
| `seed` | `u64` | always | The seed the run's random draws came from |
| `max_steps` | `u64` | always | The most steps the run could take |
| `clock` | `object` | always | The clock the run saw |
| `cwd` | `string` | always | The directory relative paths started from |
| `principal` | `object or null` | when set | Who the run acted as (§9.5). Absent from journals made before principals were recorded, which replay as the operator |
| `credentials` | `list of object` | when not empty | The credentials the host attached to requests, by name only |
| `redacted` | `object or null` | when set | On a derived journal: what it was derived from (section 12) |
| `process` | `object or null` | when set | On a process's journal: the SDK, and what the journal can vouch for (section 11) |
| `preview` | `boolean` | when true | The run was a preview: its acts were written down and not made (section 10) |
| `durable` | `boolean` | when true | The run was durable: each act was intended before it was made (section 8) |
| `ledger` | `boolean` | when true | The file is a ledger: payloads by hash, no blob (section 9) |
| `policies` | `list of object` | when not empty | The policies the run was held to |
| `labels` | `list of string` | when not empty | The operator's labels, as `--label` wrote them (`private=net:api.github.com`) |
| `clearances` | `list of string` | when not empty | The operator's clearances, as `--clear` wrote them (`private=fs:out`) |

<!-- table: fields run.program -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `path` | `string` | always | The path the program was run from, as given |
| `source` | `string` | always | The blob holding its source |
| `definitions` | `list of object` | always | Each definition and its content hash (§6.2), in source order; empty for a process |

<!-- table: fields run.program.definitions -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `kind` | `string` | always | What kind of definition it is: `fn`, `struct`, `enum`, `trait`, or `capability` |
| `name` | `string` | always | Its name |
| `hash` | `string` | always | The hash of its name-erased canonical form |

<!-- table: fields run.env -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `name` | `string` | always | The variable's name |
| `value` | `string or null` | always | The secret blob holding the value the operator gave it, or `null` when it passed through from the real environment, in which case each reading of it is an `env` event |

<!-- table: fields run.clock -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `real` | `boolean` | always | Whether the run saw the real clock, each reading of which is a `clock` event |
| `start_ms` | `i64` | always | The virtual clock's time at the start, when it was not real |

<!-- table: fields run.principal -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `chain` | `string` | always | The principal's chain, root first (`human:satchel/agent:triage`) |
| `id` | `string` | always | The id the chain derives. A replay holds the chain to it; a verifier does not (section 14) |

<!-- table: fields run.credentials -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `authority` | `string` | always | The authority the header was attached for, and no other |
| `header` | `string` | always | The header's name |
| `env` | `string` | always | The environment variable its value was read from. The value is never in a journal |

<!-- table: fields run.redacted -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `from_head` | `string` | always | The head of the recording this journal was derived from |
| `dropped_response_headers` | `list of string` | always | The response headers left out, lower-cased and sorted |

<!-- table: fields run.process -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `sdk` | `string` | always | The SDK that recorded the process, with its version (`weft-python 0.1.0`) |
| `ceiling` | `list of object` | always | What the journal vouches for, row by row, at the granularity a session reaches (§5.2, §15.4) |
| `net_requests` | `u64 or null` | when set | The request budget of the session's network, when it had one |

<!-- table: fields run.process.ceiling -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `guarantee` | `string` | always | What is guaranteed |
| `granularity` | `string` | always | How finely it holds |

<!-- table: fields run.policies -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `name` | `string` | always | The policy's name |
| `hash` | `string` | always | The hash of its canonical text |
| `text` | `string` | always | Its canonical text |

### `event`

<!-- table: fields event -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `index` | `u64` | always | Its place among the run's events, from 0 |
| `at_us` | `u64` | always | When it happened, in microseconds after the run began |
| `op` | `string` | always | The operation (section 6) |
| `provenance` | `object` | always | The program operation it served, and the authority behind it |
| `args` | `json` | always | What the operation was asked, payloads by hash (section 6) |
| `result` | `json` | always | `{"ok": answer}`, or `{"err": "message"}` when the world refused or failed (section 6) |
| `previewed` | `boolean` | when true | In a preview: the event was not made, and its answer is the one the preview assumed (section 10) |

<!-- table: fields event.provenance -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `operation` | `string` | always | What the program did: a capability operation (`Fs.read`), an ambient one (`env.get`), `grant` while the runtime resolved a grant, or `labels` while it resolved a path that a label, a clearance, or a policy's flow rule names |
| `target` | `string` | always | What the program named: a path or URL as written, a variable's name |
| `authority` | `list of string` | always | The capability's derivation, from the operator's grant down; empty for an ambient operation |
| `principal` | `string` | when not empty | Who it was done as: the acting principal's chain |
| `actor` | `string` | when not empty | The actor whose behavior did it (§13.6) |
| `calls` | `list of string` | when not empty | The calls that led to it, outermost first |
| `ran` | `list of string` | when not empty | The definitions that ran since the event before, in name order |
| `labels_in` | `list of string` | when not empty | The labels on what it sent out of the run |
| `labels_out` | `list of string` | when not empty | The labels its answer was given |

### `intent`

<!-- table: fields intent -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `index` | `u64` | always | The event the act will be |
| `op` | `string` | always | Its operation, as the event will name it |
| `args` | `json` | always | Its arguments, as the event will hold them, payloads by hash |

### `resumed`

<!-- table: fields resumed -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `at_event` | `u64` | always | The first event made after the resumption |
| `at_ms` | `i64` | always | When the run was resumed, in milliseconds since the Unix epoch |
| `wyrd` | `string` | always | The version of the toolchain that resumed it |
| `again` | `string or null` | when set | The act that was in flight when the run stopped, which the resumed run made again |

### `end`

<!-- table: fields end -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `events` | `u64` | always | How many events the run had |
| `status` | `string` | always | `ok`, or `error` |
| `value` | `json or null` | always | The entry point's value, as `wyrd run --json` gives it, or `null` when it stopped with an error. In a file that names a key, the keyed name of the value written as compact JSON (section 18) |
| `error` | `string or null` | always | The error it stopped with, or `null` |
| `output` | `string` | always | The blob holding what it printed: a JSON array of lines. In a file that names a key, a sealed payload's keyed name |
| `performances` | `u64 or null` | always | How many effects it performed, or `null` when it stopped with an error |
| `duration_us` | `u64` | always | How long it took, in microseconds |
| `ran` | `list of string` | when not empty | The definitions that ran after the last event, in name order |

### `key`

<!-- table: fields key -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `id` | `string` | always | The key's id: 32 lowercase hexadecimal digits derived from the key, which say nothing of it (section 18) |

### `sealed`

<!-- table: fields sealed -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `hash` | `string` | always | The payload's keyed name: `keyed:` and 64 lowercase hexadecimal digits, the name records refer to it by |
| `secret` | `boolean` | when true | The payload is a secret, as a blob's is (section 7) |
| `text` | `string` | always | The payload encrypted: its ciphertext and tag, in base64 (section 18) |

### `tombstone`

<!-- table: fields tombstone -->
| Field | Type | Written | Meaning |
|---|---|---|---|
| `key` | `string` | always | The id of the key destroyed: the file's |
| `at_ms` | `i64` | always | When it was destroyed, in milliseconds since the Unix epoch |
| `by` | `string` | always | Who destroyed it, as they stated: a principal's chain |
| `authority` | `string` | always | Under what authority, as they stated |
| `payloads` | `u64` | always | How many payloads the file named under the key when it was destroyed |
| `labels` | `list of string` | always | The labels those payloads carried, in name order |
| `wyrd` | `string` | always | The version of the toolchain that destroyed the key and wrote the record |

### A whole journal

The smallest whole journal is the record of a run that touched nothing:
`conformance/journal/smallest.wyj`, in full.

```text
wyrd.journal.v0
086b2820436ab1c6d2d95ae043dd8569f2d6575c82c8afc43d029f3647538315 {"kind":"blob","hash":"9eefd2d7eb9a26ebfd0adeba10291e5949a8a1bedbeb5f18fdcc656afa28a6cc","text":"module hello\n\nfn main() -> Str = \"hello\"\n"}
2533781a8e0c6879609e806414b2828eced71db27ec40d3adaf864215237efb6 {"kind":"run","wyrd":"0.1.0","recorded_at_ms":1796083200000,"program":{"path":"hello.wy","source":"9eefd2d7eb9a26ebfd0adeba10291e5949a8a1bedbeb5f18fdcc656afa28a6cc","definitions":[{"kind":"fn","name":"main","hash":"762f934c11b3f8b51360c67d473d0c5e8a7b0ff1dffc5119ca4a87df32604365"}]},"entry":"main","grants":[],"env":[],"seed":7,"max_steps":10000000,"clock":{"real":false,"start_ms":1796083200000},"cwd":"/work","principal":{"chain":"human:satchel/agent:triage","id":"53bcd22a916a090bd813ad1fc39ee08aeac700c5bf49fa758c0fcc25b755db7e"}}
e0abac269188554b33e5f30fcd68a4a7eb2e054f25c4e5c049c515243b4e044d {"kind":"blob","hash":"d53d18c23212ea7b6300594bb89bce60218f6eff2b9d628b8cc42d3e79bbd5ab","text":"[]"}
d25e140def6470f9598ecb085a0bb83ba2f10e867acfab67e1257b7ff1c9ffd1 {"kind":"end","events":0,"status":"ok","value":{"kind":"str","value":"hello"},"error":null,"output":"d53d18c23212ea7b6300594bb89bce60218f6eff2b9d628b8cc42d3e79bbd5ab","performances":0,"duration_us":1000,"ran":["main"]}
```

Record 1 is the program's source, kept as a blob. Record 2 is the header: no grants, a
virtual clock, and the principal the run acted as. It refers to record 1 by its hash.
Record 3 is a blob of what the run printed, an empty list, and record 4 is the end, which
refers to it. The first link is the hash of the link before the first record and record
1's payload. The head, `d25e140d…`, names the whole file.

## 6. Operations

An event's `op` names what it did. Its `result` is an object with exactly one of two names:
`ok`, holding the answer, or `err`, holding the message of a failure the world answered with.
`fs.exists`, `env`, `clock`, `sleep`, and `declassify` always answer `ok`.

<!-- table: ops -->
| `op` | Arguments (`args`) | Answer (`ok`) | Act |
|---|---|---|---|
| `fs.resolve` | `path`: a path as the program wrote it | The real path it leads to, a string | no |
| `fs.read` | `real`: the real path | A blob of the file's text | no |
| `fs.write` | `real`; `text`: a blob of what was written | null | yes |
| `fs.list` | `real` | The names in the directory, a list of strings. Where the answer carries a label in a file that names a key, the keyed name of that list written as compact JSON (section 18) | no |
| `fs.exists` | `real` | Whether it exists, a boolean | no |
| `http` | `method`; `url`; `headers`: a secret blob of the headers sent, as a JSON list of name and value pairs; `body`: a blob, or null | An object: `status`, an integer; `headers`: a blob, as for a request; `body`: a blob | when `method` is not `GET` |
| `model` | `provider`; `model`; `endpoint`; `system`: a blob, or null; `prompt`: a blob; `max_tokens`; `price`: input and output nanodollars a token, as a list of two integers, or null | An object: `text`: a blob; `input_tokens`; `output_tokens`; `stop`; `cost_nanodollars`: an integer, or null | no |
| `env` | `name` | A secret blob of the value, or null when the variable is not set | no |
| `clock` | none: an empty object | The time, in milliseconds since the Unix epoch | no |
| `sleep` | `ms` | null | no |
| `tool` | `name`; `args`: a blob of what the tool was given | A blob of what it answered | no |
| `cite` | `kind`; `path`: as written; `real`: the real path | An object: `size`; `blake3`; `sha256`: the file's size and hashes, in lowercase hex | no |
| `declassify` | `removed`: the labels taken off the value, a list of strings in name order; `to`: the labels the result carries, a list of strings in name order; `reason`: the reason the program gave, a string; `value`: a blob of what was declassified, the value as JSON with the labels it carried | null | no |

`tool` is a process's own function, called through a session (section 11). `cite` records a file as
evidence, by its hashes; the journal never holds the file (section 13). `declassify` records
labels taken off a value (§11.3): the run made it under a capability the operator granted for
those labels, which the event's `provenance.authority` names, as the principal its
`provenance.principal` names. No host is asked anything, so it is not an act and has no
intent (section 8), and a preview makes it (section 10). Its `reason` carries no label and is
kept in the clear, in a ledger too (section 9).

These are an event's references to payloads:

<!-- table: references -->
| `op` | Payload references |
|---|---|
| `fs.read` | `ok` |
| `fs.write` | `args.text` |
| `fs.list` | `ok` |
| `http` | `args.headers`, `args.body`, `ok.headers`, `ok.body` |
| `model` | `args.system`, `args.prompt`, `ok.text` |
| `env` | `ok` |
| `tool` | `args.args`, `ok` |
| `declassify` | `args.value` |

A reference is a string: a blob's hash, or a sealed payload's keyed name, which begins
`keyed:` (section 18). Where a table above allows null, a null is no reference, and an
`fs.list` answer that is a list is the names themselves and no reference. The header refers
to `program.source` and to each `env[].value` that is not null. The end refers to `output`,
and in a file that names a key to `value`, where that is a keyed name.

## 7. Blobs, secrets, and references

1. A blob is written once, however often its text recurs, before the first record that
   refers to it. Its name is the BLAKE3 hash of its text's UTF-8 bytes, in lowercase hex.
2. A reader checks that every reference in the header, in an event of an operation in the
   `references` table, and in the end names a payload it has already read: a blob, or for a
   keyed name a sealed payload. It does not check an intent's references: an intent is
   written before the act, and the act's payloads after it (section 8). Nor does it check
   the references of an operation it does not know.
3. A blob is **secret** when it holds a value the operator passed in the environment, an
   `env` answer, or the headers a program sent with a request, which can carry its
   credentials. The journal keeps a secret, because a replay answers with it. `wyrd journal
   show` prints a secret's size and never its text, nor its hash, since the hash of a short
   secret can be found by trying values. A journal holds what the run read, secrets
   included, and has to be kept as carefully as they are.
4. The credentials the host attaches to requests are never in a journal. The program never
   had them, and a replay does not need them. The header names them (`credentials`).

## 8. Durable journals

A durable run (`wyrd run --durable`, §13.5) writes `durable: true` in its header, and syncs
each record to disk as it writes it.

1. Before each act, it writes an **intent**: the index the act's event will have, and its
   `op` and `args`, payloads by hash. It syncs the intent before it makes the act.
2. After the act come the act's blobs and its event, whose `op` and `args` are the same as
   the intent's (section 4).
3. An act with no intent before it breaks the rule `no-intent`. An intent in a journal that
   is not durable breaks `not-durable`.
4. A journal whose last record, blobs aside, is an intent stopped while the act was in
   flight. Whether the act reached the world is not known: it is **in doubt**, and a
   verifier reports its index. An end while an act is in doubt breaks `end-in-doubt`.
5. When the run is resumed (`wyrd durable resume`), it runs again from its start, the events
   the journal holds are answered from it, and a **`resumed`** record is written where the
   run goes past them: before its first new event, or before its end if it has none. That
   settles any act in doubt. The resumed run's first act is that act made again, which
   `again` names, or the resumed run parts from its journal, stops, and writes nothing.

## 9. Ledgers

A ledger (`wyrd run` writes one in `.wyrd/ledger/`, §13.3) has `ledger: true` in its header
and holds no blob.

1. Each reference is the hash of the payload it would name, computed as a blob's name is.
   A secret payload is the string `secret`: neither its text nor its hash.
2. The program's source is its hash, and each `env[].value` given is `secret`.
3. An `fs.list` answer is the hash of the names written as compact JSON (section 4).
4. The end's `value` is the hash of the value written as compact JSON, a string where a
   journal has the value itself. Its `output` is the hash of the output's JSON.
5. A reader checks no reference in a ledger, and a blob in one breaks `ledger-blob`.
6. A preview's ledger, beneath the preview, has `preview: true` as well. It holds what the
   preview observed of the world, and not the acts the preview answered itself.
7. A `declassify` event's `removed`, `to`, and `reason` are in a ledger as they are in a
   journal. Its `value` is a reference like any other: the hash of what was declassified.
8. A payload that carries a label is named in a ledger as it is in the run's journal: by
   its keyed name, under the same key, which a `key` record names first (section 18). The
   hash of a short value cannot then be found by trying values, and once the key is
   destroyed nothing ties the name to a value. A ledger holds no sealed payload, and a
   secret payload is still `secret`. Once a ledger names a key, its end's `value` and
   `output` are keyed names.

## 10. Previews

A preview (`wyrd run --preview`) writes `preview: true` in its header. It makes every
observation and none of its acts. An event it did not make has `previewed: true`, and its
answer is the one the preview assumed:

- an act is taken to succeed: a write as `null`, a request as status 200, with no headers
  and an empty body;
- a wait is not waited, and answers `null`;
- a read of a file the preview itself wrote answers with what it wrote, and the file exists;
- a citation of a file the preview wrote fails, since nothing was written to disk.

A declassification is not `previewed`: the previewed run made it, on its own data, and an
execution of the preview is held to the same one.

## 11. Processes

A Python process records its journal through a session (`wyrd session`, the SDK). Its
header's `process` names the SDK and its ceiling: what the journal vouches for, which is
coarser than for a Wyrd run (§15.4). Its `entry` is `process`, its `program` is the
process's main file with no definitions, its `seed` and `max_steps` are 0, and its clock is
real. Its events are the calls the process made through the session, and `tool` events for
its own functions.

## 12. Derived journals

`wyrd journal redact` writes a copy of a journal fit to publish: the same records, except
that each recorded HTTP response's `headers` blob is replaced by one without the headers
named (by name, in any case), and every link is computed again. Its header gains
`redacted`: the head of the recording it came from, and the headers left out. A derived
journal redacted again keeps the first recording's head, and its list of headers grows.
Intents and resumptions stay where they were. A derived journal has a head of its own, and
verifies and replays on its own. Anyone holding the recording can check `from_head` against
it.

A derived journal is sealed as its recording is: the `key` record, every sealed payload,
and a tombstone are copied as they are, and nothing sealed is written in the clear. A
response whose `headers` are sealed keeps them whole, since leaving one out would take the
key and write the rest again.

## 13. Evidence

A `cite` event records a file another tool made, such as a Kinescope bundle or a gatecheck
report, by its size and its BLAKE3 and SHA-256 hashes, never its bytes. A journal or a
ledger holds the same event. `wyrd journal verify --evidence <dir>` hashes each file again
under `dir`; a file whose bytes differ fails the check, and a file that is missing is
reported. Weft checks bytes, never what they mean.

## 14. Verifying

A verifier reads the file in order and stops at the first rule broken. It checks the file is
UTF-8, then line 1, then each record in turn: its line, its link, its payload, and then the
rules of the record's kind, in this order:

| The record | Rules, in order |
|---|---|
| Every record | `line`, `link-form`, `link`, `record`, `after-tombstone`, `after-end` |
| `blob` | `ledger-blob`, `blob-hash` |
| `run` | `second-header`, `ledger-blob`, `no-key`, `missing-blob` |
| `event` | `before-header`, `event-index`, `no-key`, `missing-blob`, `unsealed`, `intent-mismatch`, `no-intent` |
| `intent` | `before-header`, `not-durable`, `intent-pending`, `intent-index`, `no-key` |
| `resumed` | `before-header`, `not-durable`, `resumed-index` |
| `end` | `before-header`, `end-count`, `end-in-doubt`, `no-key`, `missing-blob`, `unsealed` |
| `key` | `before-header`, `second-key`, `seal-form`, `unsealed` |
| `sealed` | `ledger-blob`, `no-key`, `seal-form` |
| `tombstone` | `before-header`, `no-key`, `tombstone-key` |
| After the last record | `no-header` |

<!-- table: rules -->
| Rule | Broken when |
|---|---|
| `utf8` | The file is not UTF-8. The record named is the one on whose line the first bad byte is, or 0 on line 1 |
| `format` | Line 1 is not `wyrd.journal.v0`. Record 0 |
| `line` | A line is not a link, one space, and a payload |
| `link-form` | A link is not 64 hexadecimal digits |
| `link` | A link is not the hash of the link before it and the payload (section 3) |
| `record` | A payload is not a record (section 4) |
| `after-end` | A record other than a tombstone comes after the end |
| `before-header` | An event, an intent, a resumption, an end, a key, or a tombstone comes before the header |
| `second-header` | A header comes after the header |
| `ledger-blob` | A ledger holds a blob or a sealed payload, or a ledger's header comes after a blob |
| `blob-hash` | A blob's text does not hash to its `hash` |
| `missing-blob` | A record refers to a blob or a sealed payload no record before it holds (section 7) |
| `event-index` | An event's `index` is not the number of events before it |
| `intent-mismatch` | The event after an intent has another `op`, or `args` that are not the same |
| `no-intent` | In a durable journal, an act has no intent before it |
| `not-durable` | An intent or a resumption is in a journal whose header is not durable |
| `intent-pending` | An intent comes while an act intended before it was never made |
| `intent-index` | An intent's `index` is not the number of events before it |
| `resumed-index` | A resumption's `at_event` is not the number of events before it |
| `end-count` | The end's `events` is not the number of events |
| `end-in-doubt` | The end comes while an act intended was never made |
| `no-header` | The file ends before its header. The record named is the one after the last |
| `no-key` | A sealed payload, a tombstone, or a keyed name in a header, an event, an intent, or an end comes before any key is named |
| `second-key` | A key comes after the key |
| `seal-form` | A key's `id` is not 32 lowercase hexadecimal digits; or a sealed payload's `hash` is not `keyed:` and 64 lowercase hexadecimal digits; or its `text` is not base64 of at least 16 bytes (section 18) |
| `unsealed` | A payload that carries a label is in the clear in a file that names a key: an event's, or what the end says the run printed or returned. Or a key is named after an event that keeps one in the clear (section 18) |
| `tombstone-key` | A tombstone's `key` is not the id the file's key record gives |
| `after-tombstone` | A record comes after the tombstone |

The **verdict** on a broken file is the record and the rule. The verdict on an intact one
is what it holds:

| Fact | What it is |
|---|---|
| `records` | How many records |
| `events` | How many events |
| `head` | The last record's link |
| `complete` | Whether it has an end. A journal without one is of a run that stopped, and verifies as far as it goes |
| `durable` | Whether its header says it is durable |
| `ledger` | Whether its header says it is a ledger |
| `in_doubt` | The index of the act in flight when a durable run stopped, or null |
| `resumptions` | How many times the run was resumed |
| `derived_from` | The head of the recording a derived journal came from, or null |
| `key` | The id of the key the file names, or null |
| `sealed` | How many payloads the events and the end refer to by a keyed name, each counted once |
| `shredded` | Whether it holds a tombstone |

A verdict says the file is the record it claims to be, as far as the chain and the rules
reach. It does not replay the run, hold the principal's chain to its `id` (a replay does),
hash the evidence again (unless asked, section 13), or judge what an event's arguments and answers
mean beyond their references. It takes no key, so it does not open a sealed payload: that
a sealed payload holds what its name says is checked only by a reader that has the key
(section 18).

## 15. Versions and compatibility

The first line names the format and its version. `v0` is the only version, and a draft.

1. A field is added only as one the writer leaves out when it is empty, false, or unset. A
   journal written before the field existed then reads exactly as it did, and its links are
   unchanged.
2. A field is never removed, renamed, or given another meaning, and the name of one that
   stops being written is never used again. The same holds for a kind, an operation, and a
   rule.
3. A new kind or operation is added with this document, and its tables with it.
4. A reader reads every `v0` journal written before it. A reader may not read one written
   after it: an event of an operation it does not know is read, but its references are not
   checked, and a record of a kind it does not know breaks `record`. The `intent` and
   `resumed` kinds came after the first `v0` journals, and `key`, `sealed`, and `tombstone`
   after those. A reader from before sealing refuses a file that seals anything at its
   `key` record, which comes before everything sealed, and so misreads none.
5. A journal recorded before payloads were sealed names no key and keeps a payload that
   carries a label in the clear, as a blob. It reads, verifies, and replays as it did. No
   key is ever named in it afterwards (`unsealed`): a file seals every labeled payload or
   none.
6. A change that a reader of this version would misread, rather than refuse, gets a new
   first line, `wyrd.journal.v1`, which this version's readers refuse (`format`).

## 16. What a journal does not promise

- **Tamper evidence, not tamper resistance** (§13.4). Anyone who can rewrite the file can
  rewrite it consistently. Only a head kept somewhere the writer cannot reach catches that.
  No record is signed. Signing journals is ROADMAP M36.
- **Secrets in the clear.** A journal holds what the run read. Only a payload that carries
  a label is sealed (section 18). Everything else is in the clear, a secret blob included,
  and a ledger names an unlabeled payload by a hash anyone can compute, so the hash of a
  short one can be found by trying values. A journal recorded before payloads were sealed
  keeps labeled ones in the clear too.
- **That sealing hides everything about a payload.** Its length is plain, equal payloads
  under one key have equal names, and what is not a payload is not sealed: paths, URLs,
  the reason of a declassification, error messages, and the rest of section 18's list.
- **That a key is gone.** A tombstone is the word of whoever wrote it. The format cannot
  show that no copy of a key was kept, and a file that names an unlabeled payload by its
  hash still does after its key is destroyed.
- **That a sealed payload is what its name says, without the key.** A verdict checks a
  sealed payload's form. Only a reader holding the key can open it and hold it to its name.
- **That a declassification was right.** A `declassify` event says which labels came off
  which value, under what authority, as whom, and the reason the program gave. Whether the
  reason holds is a person's to judge: nothing checks it.
- **Replay on another machine.** Paths are recorded as the operating system gave them, and
  a journal replays on the operating system that recorded it.

## 17. Conformance

[`conformance/journal/`](../../conformance/journal/README.md) holds journals and ledgers with
the verdict each must get (`verdicts.json`), BLAKE3 known answers (`blake3.json`), and
sealing known answers under a published key (`seal.json`). The valid ones hold every kind
of record and every operation, and every field the tables name. Each rule is broken by at
least one: a changed byte, a dropped line, a swapped blob, an act with no intent, a torn
last line, and a labeled payload in the clear beside a key among them. The journals made
before payloads were sealed are there as they were, and get the verdicts they got. A reader
conforms when it gives every verdict there: the same record and rule for a broken file, and
the same facts for an intact one.

## 18. Sealing and erasure

A payload that carries a label (§11.3) is not written in the clear (§13.4). A journal
keeps it encrypted, in a `sealed` record. A journal and a ledger alike refer to it by a
keyed name, which only the key gives. Destroying the key is how what a run recorded of
labeled data is erased: the ciphertext and the names stay in the file, and nothing reads
the one or ties the other to a value.

### The key

A key is 32 random bytes, made for one recorded run the first time the run records a
payload that carries a label. A run that records none has no key, and its file is what it
would have been before sealing existed. A run's journal and its ledger share one key. The
key is never in either file. It is kept somewhere else, before anything is sealed under it.

Three values are derived from the key with BLAKE3's key derivation mode (`derive_key`),
each under a context string of its own, so none says anything of another:

| Derived | Context string | Used as |
|---|---|---|
| The id | `wyrd.journal.v0 key id` | Its first 16 bytes, in lowercase hex, are the `id` a `key` record gives |
| The naming key | `wyrd.journal.v0 payload name` | The key of the keyed hash that names a payload |
| The sealing key | `wyrd.journal.v0 payload seal` | The cipher's key |

1. A payload's **keyed name** is `keyed:` followed by the lowercase hex of BLAKE3's keyed
   hash, under the naming key, of the payload's UTF-8 bytes. The name is the same in the
   journal and in the ledger.
2. A sealed record's `text` is the payload encrypted with ChaCha20-Poly1305 (RFC 8439)
   under the sealing key, with no associated data: the ciphertext followed by its 16-byte
   tag, written in base64 as RFC 4648 section 4 gives it, with its padding, no line breaks,
   and no bits set past the last byte. The nonce is the first 12 bytes of the 32-byte keyed
   hash that names the payload.
3. Sealing is deterministic: one payload under one key has one name and one ciphertext,
   and is written once however often it recurs. The nonce is never used for two payloads,
   since two payloads with one nonce would have one name and so one text.
4. A reader that holds the key opens a sealed record by decoding its `text`, decrypting
   it, and checking the tag. The result must be UTF-8, and its keyed name must be the
   record's `hash`. A reader holds a key to a file by its id.

`conformance/journal/seal.json` gives a key, its id, and the name and sealed text of
several payloads under it.

### What is sealed

An event **sent** a label when its `provenance.labels_in` is not empty, or when it is a
`declassify` whose `removed` or `to` is not empty. It was **answered** with a label when
its `provenance.labels_out` is not empty. In a file that names a key, these references are
keyed names:

<!-- table: seals -->
| `op` | When it sent a label | When it was answered with a label |
|---|---|---|
| `fs.read` | | `ok` |
| `fs.write` | `args.text` | |
| `fs.list` | | `ok` |
| `http` | `args.headers`, `args.body` | `ok.headers`, `ok.body` |
| `model` | `args.system`, `args.prompt` | `ok.text` |
| `env` | | `ok` |
| `tool` | `args.args` | `ok` |
| `declassify` | `args.value` | |

1. A null is no reference, as everywhere. In a ledger, a secret payload is still `secret`.
2. An `fs.list` answered with a label keeps its names as a payload: the list written as
   compact JSON, sealed, and its `ok` is that payload's keyed name. An `fs.list` answered
   without one keeps the list in the event.
3. A side of an event that carried no label is not sealed, so a file that names a key can
   hold blobs and sealed payloads together.
4. Once a file names a key, its end is sealed whole: `output` is a keyed name, and `value`,
   when it is not null, is the keyed name of the value written as compact JSON. A run that
   handled labeled data may print it or return it, and the format does not follow labels
   that far.
5. An intent names what its act will send as the event will, by a keyed name where the
   event will. The sealed payload is written after the act, with the event.
6. The `key` record comes before the first sealed payload and the first keyed name. A
   reader that meets either with no key named reports `no-key`.
7. A reader reports `unsealed` for a reference this section seals that is not a keyed name
   in a file that names a key, for a labeled `fs.list` answer that is a list there, and for
   an end whose `output` or `value` is in the clear there. It also reports `unsealed` for a
   `key` record that comes after an event keeping a labeled payload in the clear: a file
   seals every labeled payload or none (section 15).

### What is not sealed

Only the payloads above are sealed. These stay in the clear in a file that names a key:

- every path, URL, host, and variable name, and so `provenance.target`: data a program
  writes into a path or a URL is recorded as the path or URL;
- the header: the program's source, the grants, labels, and clearances as written, and
  each value the operator gave with `--env`, which is a secret blob;
- label names, a declassification's `removed`, `to`, and `reason`, and the tombstone;
- an `fs.exists` answer, a status code, token counts, a cost, the size and hashes a `cite`
  records, and every time and size;
- an error's message, in an event's `err` and in the end's `error`;
- a sealed payload's length, which its `text` gives, and whether two sealed payloads under
  one key are equal;
- a payload that carried no label when it was recorded. Labels are put on by where data
  comes from (`--label`): data read from an unlabeled place and labeled later by the
  program was recorded in the clear when it was read, and data declassified to no label
  and then sent is recorded in the clear when it is sent.

### Where Weft keeps a key

This is not part of the file format, and is given so that another tool can read a key Weft
kept. A key file holds one line: `wyrd.key.v0`, one space, the key as 64 lowercase
hexadecimal digits, and LF. It is named by the key's id, `<id>.key`, in a directory apart
from the journal (`.wyrd/keys` unless the operator names another). Whoever holds the file
reads everything sealed under it, so it is to be kept as carefully as the data was.

### Erasure

`wyrd journal shred` destroys a file's key and appends a **tombstone**: the key's id, when
it was destroyed, by whom, under what authority, how many payloads the file named under
it, and the labels they carried. The tombstone is the last record: it follows the end if
there is one, and nothing follows it (`after-tombstone`), so a durable run cannot be
resumed past it. Every record before it is as it was, and the chain covers the tombstone
as it covers them, so the file's shape and links still verify. A replay stops at the first
record that needs a sealed payload.

What a tombstone does and does not say:

1. It says the key was destroyed, in the words of whoever destroyed it. `by` and
   `authority` are stated, not verified, and no record is signed (section 16).
2. It cannot show the key is gone. A copy made before it was destroyed, a backup, a
   synced folder, or a disk that keeps old blocks still holds it, and whoever has a copy
   reads what was sealed.
3. Erasure reaches what was sealed, and nothing else: everything in "What is not sealed"
   is still in the file. A name that stays is a keyed hash, which without the key cannot
   be tied to a value by trying values. A hash anyone can compute is never called erased:
   an unlabeled payload's hash, in a ledger or a journal, says what it always said.
4. A key destroyed by any other means leaves no tombstone. The file then names a key
   nobody holds, and says nothing of why.
