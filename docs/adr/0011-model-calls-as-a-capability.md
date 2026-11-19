# 11. Model calls as a capability

- **Status:** Accepted
- **Date:** 2026-11-18

## Context

Until M15 a Wyrd program could ask a model something in one way: as an HTTP request,
through a `Net` (the learnability harness, `bench/learnability.wy`, does exactly that).
It works, and everything about it is the wrong shape for what comes next:

- **The row says `io.net`.** An auditor reading rows cannot tell a function that asks a
  model something from one that fetches a page.
- **The grant is a host.** `net=api.anthropic.com` admits every model at that host,
  and anything else the host serves.
- **The budget is requests.** What a model call costs is tokens, and then money; one
  request can be a cent or ten dollars.
- **The program writes the request.** So the program decides what the request offers
  the model, tools included, and what the answer is taken to be.
- **`why` shows a POST.** That an output came after a model's answer, and which
  model's, has to be read out of a request body.

Reeve's planner is specified as a Wyrd program "holding only a narrowed, metered
`Model`" ([`docs/reeve.md`](../reeve.md)), and the design's position on what a model
says is that it is data and never authority (§14.5). Neither can be said of a POST.

The constraints are the standing ones: no kernel primitive (§8.1), no static promise
the checker cannot keep (§2.2), no ambient authority (§9.4), every call on the record
(§13), and nothing that changes a diagnostic the published G1 journals depend on.

## Decision

**A prelude capability, `Model`, with two operations and its own effect.**

```wyrd
fn triage(model: Model, text: Str) -> Result uses { io.model } {
    let one = model.metered(calls: 2, tokens: 6000)
    one.extract(text, Map.from([["title", "Str"], ["priority", "Int"], ["component", "Str?"]]))
}
```

- `model.complete(prompt)` gives `Ok(text)`, or `Err(why)` if the call failed, the
  model declined, or the answer was cut off. `system: text` says what the model is
  told first; `max_tokens: n` caps the answer (4096 if the call does not say).
- `model.extract(text, shape)` gives `Ok(map)` holding exactly the fields the shape
  names, each of the type it names, or `Err(why)`. A shape is a value: a map from each
  field's name to `"Str"`, `"Int"`, `"Float"`, or `"Bool"`, with `?` after it if the
  text may not say; a list holding one shape; or a map, for a nested one.
- Both perform `io.model`, so a row shows which functions call a model, and the entry
  point's row bounds a run as it does for every other effect.

**Granted per model, by exact id.** `--grant model=<provider>/<id>`. The provider's name
says how the model is spoken to; the toolchain speaks to the ones in
`prelude::PROVIDERS` (one so far: `anthropic`, the Messages API), and a grant naming
any other is refused when it is parsed. An id is compared as text: no prefix, no
family, no alias.

**Which model a call goes to is authority, not an argument.** A call names no model. It
goes to the one model every limit on its capability's chain names. An operator who
grants one model has chosen; a program handed several chooses by narrowing —
`model.narrow(models: ["anthropic/claude-haiku-5-5"])` — and a call on a capability
that could reach several is refused, with the narrowing to write. So the choice is in
the capability's lineage, where the journal records it, and it can only shrink.

**Budgets of calls, tokens, and money, held before the call.**
`model.metered(calls: 20, tokens: 40000, usd: 0.40)`, any of the three. Before a call
the interpreter reckons the most it could take: a token for every byte it sends, 64
more for what frames a prompt, and all of the output the call allows. The call is made
only if every budget of tokens on the chain has that much left, and every budget of
money has that much at the model's price. Afterwards every budget on the chain is
charged what the service says the call used. A budget of calls is the use budget every
capability has. A program stays within a budget by asking for shorter answers
(`max_tokens`), not by hoping.

**What a model costs, and where it is, are the operator's to say.**
`--grant model.price=<provider>/<id>=<in>:<out>` gives dollars per million input and
output tokens, and `--grant model.endpoint=<provider>=<url>` sends that provider's
calls to a gateway or a local server instead of the provider. Neither grants anything.
A budget of money on a model with no price refuses every call, with the flag that would
give one, because a cost that is not known cannot be held to a budget. Both are grants
so that a journal's header pins them and a replay reads them back.

**The key stays with the host.** Nothing new: `--credential
x-api-key@api.anthropic.com=ANTHROPIC_API_KEY` attaches the key to requests to that
authority and only that one (ADR-0007). A program holding a `Model` holds no key, and
sending a provider's calls elsewhere does not send the key there.

**One call is one interaction.** The host interface gains
`Host::model(&ModelCall) -> Result<ModelAnswer, String>`, with no default, so every
host says what a model is: the real host makes one request, a recording host writes it
down, a replaying host answers from the record. A journal's `model` event holds the
provider, model, and endpoint, the prompt and what framed it as payloads, the answer as
a payload, the tokens in and out, and the cost at the operator's price. Replay asks no
one: it is a replay of what was answered, not the inference run again (§13.7).

**The request offers no tools, and the answer is read as data.** `ModelCall` has no
field for tools, so there is nothing for the service to ask the run to do. `complete`
returns text. `extract` tells the model the fields and that the text is something to
read, not to obey; then it does not rely on having been listened to. The answer is
parsed, checked field by field, and everything that was not asked for is left behind.

**The operator sees what it came to.** A run that called a model ends its report with
`models: 6 calls, 476 input and 144 output tokens, $0.001196` (and a `models` object
under `--json`), whether it finished or was stopped. `wyrd why` lists the model calls
before an output among what it observed, names the models, and gives them as `models`
under `--json`. A model call has its own time limit, `--model-timeout` (ten minutes),
because an answer takes longer than a web page.

### Scored against the Checkable Surface Law (§2.2)

| | decidable | learnable | purchasable |
|---|---|---|---|
| `io.model` in a row | static, as every effect is | one more effect name | data: two rows of the prelude |
| which model | no: the grant is known when the run starts. **Enforced by the broker**, with no static promise | a refusal that gives the line to write | a limit on a capability, as hosts are |
| budgets | no: usage is known after a call. **Enforced by the broker** before it | named arguments; a refusal that says what was left and what was needed | counters on a capability |
| the shape of an `extract` | no: a shape is a value, and there are no type parameters to carry it. **Checked at run time**, on every answer | data, in the vocabulary of the language's own types | a parser and a validator |

Nothing here is a kernel primitive. `Model` is a capability like `Fs` and `Net`: rows of
data in the prelude, a limit and three counters in the broker, one method on the host.
An operation on it is an effect performance, which Stratum 0 already has.

## Alternatives considered

- **Leave model calls as requests.** The five problems in the context.
- **Name the model in the call** (`complete(prompt, model: "…")`). Then which model is a
  value, computed by whatever code — or whatever injected text — reaches the call. As a
  narrowing it is a fact about the capability, visible in every record of the call,
  and a holder can only give it up.
- **Charge after the call and stop at the next one.** A budget that can be passed by
  one call is not a bound, and one call can be the expensive one. Holding the worst
  case costs something real: a call that would have fit is refused when its worst case
  would not. A program answers that with `max_tokens`.
- **Count tokens exactly**, with a tokenizer in the toolchain or the provider's counting
  endpoint. A tokenizer is a large dependency that is wrong for the next model; the
  endpoint is another request before every request. The bound needs neither and holds
  for any tokenizer whose tokens are at least a byte each.
- **Prices in the toolchain.** Wrong the day they change, and a journal would not say
  which prices a run was held to. Stated by the operator, they are in the header.
- **The provider's own structured output.** It constrains what the model writes, for
  one provider. The answer would still have to be checked here, since it is input from
  outside. It can be added beneath `extract` later without changing what a program sees.
- **Tools, with the program as their executor.** An agent loop inside a call puts what
  the model asks for one step from running. A Wyrd program that calls a model, reads
  the answer as data, and then acts with capabilities it holds is that loop written
  down, with every act authorized like any other.

## Consequences

- An operator can grant a model without granting a host, see which code can ask it
  anything, and read what a run spent. Reeve's planner can be handed a `Model`
  narrowed to one model and metered, and nothing else (M18).
- A journal with model calls replays offline, and holds no key. The stand-in service in
  CI records that every request carried the key and that the journal has no byte of it.
- A `model` event records what the answer said and what it used, and none of the
  response's headers. Identifiers of the operator's account that a service sends in
  them do not reach the journal, where a request through `Net` records them and
  `wyrd journal redact` exists to take them out again.
- `RootCaps` gains a `model` field. `wyrd.run.v0` gains an optional `models` object and
  `wyrd.why.v0` a `models` array: additions, so the versions stand.
- The third G1 journal still replays to the same 514 interactions: no diagnostic it
  depends on changed.

**Boundaries, stated plainly.**

- **One provider, one request shape.** One user message of text, an optional system
  text, a limit on the answer. No streaming, images, documents, conversations, sampling
  settings, or thinking settings. A second provider is a row in the prelude and a
  function in the host.
- **The bound is as good as the service's counting.** It assumes a token is never less
  than a byte, that framing costs no more than 64 tokens, and that the service stops an
  answer at its limit. If a service reports more than the bound, the budget goes to
  zero rather than below it, and the next call is refused. None of this has been
  measured against a real service: the tests never touch the public internet.
- **Money is an account, not a bill.** It is the service's reported tokens at the price
  the operator stated. Cached input, batch pricing, and price changes are not in it. A
  call that failed or timed out is charged a use and no tokens, whatever the service
  charged.
- **As decided here, a budget is set by the program that holds the capability.** Grant
  flags that hand over a `Model` already metered — `model.calls`, `model.tokens`,
  `model.usd` — came with M16 ([ADR-0012](0012-narrowing-by-argument.md)).
- **A granted model is a way out for data.** A prompt can carry anything the program
  can read. There is no noninterference claim here or anywhere (§11.3).
- **An answer is checked for form, never for truth.** Text that tells a model to lie can
  change what the fields say. It cannot add a field, a tool, or a grant.
- **`Model` is not the only way to reach a model.** A program granted the provider's
  host as a `Net` can still write the request itself. An operator who wants calls
  metered grants the model and not the host.
- **Sessions do not broker model calls.** A process using Weft through `wyrd session`
  or the Python SDK calls its model itself; a session refuses `--grant model=…` rather
  than accept a limit it could not hold anything to.
- **A shape is checked when the call is made**, not before the program runs, and a
  refusal by a budget carries no machine-applicable repair: which of the budget and the
  answer's limit to change is the author's decision.
