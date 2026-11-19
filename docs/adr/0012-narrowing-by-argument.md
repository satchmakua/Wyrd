# 12. Narrowing by what an operation is given, and grants that arrive narrowed

- **Status:** Accepted
- **Date:** 2026-11-18

## Context

Until M16 a capability could be narrowed by *where* it reaches: a `Net` to hosts, an
`Fs` to a directory, a `Model` to models. That is not enough for the first thing built
on Wyrd. Reeve hands a model-written plan a capability the module declares — `Issues`,
implemented by a handler over `Net` ([`docs/reeve.md`](../reeve.md)) — and the limit
that matters there is not a host. Every repository is at the same host. What has to be
bounded is *which repository an operation is given*, and whether a request reads or
writes. The design names both as attenuation: "narrow to hosts, paths, methods,
schemas" (§9.4).

Two further gaps showed in M15. An operator could grant a model but could not cap what
it spent: a budget was something only the program holding the capability could set
(ADR-0011). And `Net` made two kinds of request, GET and POST, where an API that edits
and deletes needs PUT, PATCH, and DELETE, with JSON bodies.

The constraints are the standing ones. No kernel primitive (§8.1). No static promise
the checker cannot keep (§2.2). Attenuation stays strictly weakening. And nothing
that changes what an existing journal's interactions look like: the lineage of a
capability is recorded text, and a replay compares it.

## Decision

**A `Net` is narrowed by method.** `net.narrow(methods: ["GET"])`, alone or with
`hosts:`. The broker checks a request's method before it checks where the request
goes, on every hop: a redirect that would continue as a GET is refused by a capability
that may only POST.

**A capability a module declares is narrowed by argument.**

```wyrd
capability Issues {
    fn list(self, repo: Str) -> Result uses { io.net }
    fn comment(self, repo: Str, number: Int, body: Str) -> Result uses { io.net }
    fn search(self, query: Str) -> Result uses { io.net }
}

let mine = issues.narrow(repo: "satchel/wyrd")
```

`mine` admits an operation only if it is given `repo: "satchel/wyrd"`. Three rules make
that mean what it says:

- **Exact.** A value is compared as the value it is: text by its characters, a number
  as a number, a `Bool` as a `Bool`. No case folding, trimming, path arithmetic, or
  decoding, so no other spelling of a repository is the repository, and the text `"7"`
  is not the number `7`. A list in a narrowing is "any of these". Only text, whole
  numbers, and `Bool`s can be narrowed to, because only they compare exactly.
- **An operation that does not take the parameter is refused.** `mine.search(…)` takes
  no `repo`, so nothing could hold it to one. A narrowing by a name no operation has
  therefore reaches nothing, rather than narrowing nothing: a mistyped parameter
  fails closed. The checker says so before the program runs (`W0220`, with the nearest
  parameter as the repair).
- **What is judged is what the operation receives.** The broker reads an argument by
  its parameter's name; a handler's arm receives arguments by position. On a
  capability narrowed by argument, an argument named for one parameter and put in
  another's place is refused, so the two can never be looking at different values.

Limits intersect along the chain as every other limit does, so narrowing again can
only shrink: to another value, the result reaches neither.

**The operator can hand over a capability already narrowed.** The same derivations a
program could write, made by the runtime before the program holds anything, and
written as grants so that a journal's header pins them:

| Flag | What the entry point receives |
|---|---|
| `--grant net.methods=GET,POST` | a `Net` that may make only those kinds of request |
| `--grant net.requests=<n>` | and at most that many |
| `--grant model.calls=<n>`, `model.tokens=<n>`, `model.usd=<dollars>` | a `Model` with those budgets |
| `--grant <Capability>.<parameter>=<value>` | a capability the module declares, narrowed to that value of that parameter (repeat for several) |

A limit the operator set is recorded as theirs. A refusal by it says "this run's grant
of …" and names the flag that would change it; a refusal by the program's own narrowing
names no flag, because no flag would help. A flag that narrows something the run does
not have — a `Net` it was not granted, a capability the module does not declare, a
parameter no operation takes, a value that is not of the parameter's type — stops the
run before it starts (`W2112`), with the flag that was probably meant where there is a
near one. A limit the operator asked for and nothing would be held to is a mistake to
report, not a wish to ignore.

**A refusal carries its limit as data.** Beside the sentence, `wyrd run --json` gives a
`limit` object: the capability, the kind of limit (`host`, `path`, `method`,
`argument`, `budget`, …), who set it (`operator` or `program`), what it allows, and
what was asked. Reeve derives a warrant from grants, which are already data; this is
the same for what a run was refused.

**`Net` makes the other kinds of request.** `net.put`, `net.patch`, and `net.delete`
join `get` and `post`, each performing `io.net`. A body that is text is sent as
written; a map, a list, or a record is sent as JSON with `content-type:
application/json`, unless the program names a content type itself. The real host sends
the method it is asked for or nothing: a kind of request it does not make is refused,
not made as some other kind. Response headers have been in `Response` since M8.

### Scored against the Checkable Surface Law (§2.2)

| | decidable | learnable | purchasable |
|---|---|---|---|
| a narrowing names something the capability can be narrowed by | static: the names are the prelude's, or the parameters the module declares (`W0220`) | the repair is the nearest name | a table and a walk over signatures |
| the value fits the parameter's type | static where both are stated (`W0214`); otherwise at run time | the existing conversion repairs | the existing type walk |
| an operation's arguments are within the narrowing | no: arguments are values. **Enforced by the broker** at every operation | a refusal that quotes both values | a map of sets on a capability |
| a request's method is within the narrowing | no: which capability a call is made on is a value. **Enforced by the broker** on every hop | a refusal that lists what is allowed | a set on a capability |

No kernel primitive. Both limits are data on a capability in the broker, checked where
every other limit is.

## Alternatives considered

- **Normalize before comparing** — fold case, trim, resolve `..`. Each rule is a guess
  about what some service treats as the same name, and a wrong guess is an escape.
  Exact comparison errs toward refusing, and the refusal quotes both spellings.
- **Let an operation without the parameter through.** Then a capability narrowed to one
  repository would still search every repository. Refusing is the only reading under
  which the narrowing is a bound.
- **Patterns** (`repo: "satchel/*"`). Useful, and one more matcher to get wrong. A list
  of exact values covers what Reeve needs first; patterns can be added as another kind
  of limit without changing this one.
- **Per-host methods in the grant** (`net.get=<host>`), after `fs.read=<path>`. More
  precise than one set of methods for the whole `Net`, and it would have changed how
  an existing grant's limit is recorded, which a replay compares. The operator's set
  applies to the capability; a program that needs two hosts under two rules derives
  two capabilities.
- **A separate flag** (`--narrow`). The grants are already what a journal's header
  pins and what a replay reads back; a second list would be a second thing to pin.
- **Bind named arguments by name at the call.** That changes how every call to a
  declared operation is evaluated. Requiring a name to be in its parameter's place,
  and only on a narrowed capability, changes nothing for a program that narrows
  nothing.

## Consequences

- Reeve's tool library can be handed out per repository, and its `Net` per method;
  an operator can cap a run's model spend without reading the program. The boundary
  ADR-0011 stated — budgets only from the program — is closed by this.
- `examples/issues.wy` is the shape: a declared capability, implemented over a `Net`
  in one handler, narrowed by the operator to one repository.
- New codes: `W0220` (a narrowing by something the capability cannot be narrowed by)
  and `W2112` (a grant that narrows nothing). `wyrd.run.v0` gains an optional `limit`
  object on a refusal. `RootCaps` is unchanged.
- The lineage text of every existing grant and narrowing is unchanged, and the third
  G1 journal replays to the same 514 interactions.

**Boundaries, stated plainly.**

- **The narrowing bounds what a handler is asked, not what it does.** An arm that
  ignores its `repo` and acts elsewhere is bounded by the capabilities the arm itself
  holds, as before. Narrowing by argument is as good as the handler's use of the
  argument, which is why Reeve's tool library is a person's code, admitted on the
  record.
- **Exact means exact.** Two spellings a service treats as one name are two values
  here. The safe direction, and sometimes an inconvenient one.
- **One set of methods for the operator's `Net`**, not one per host.
- **Text, whole numbers, and `Bool`s only.** A narrowing by a record, a list as a
  value, or a `Float` is refused where it is written.
- **An operator's `<Capability>.<parameter>` reads its value by the parameter's
  declared type**: `Int` and `Bool` are parsed, anything else is text. A parameter
  with no declared type is taken as text.
- **A session holds `net.methods` and `net.requests`**, and refuses a narrowing by
  argument, since a process declares no capabilities. The Python SDK's `Net` still
  makes only GET and POST.
- **No HEAD or OPTIONS**, and no streaming or binary bodies.
