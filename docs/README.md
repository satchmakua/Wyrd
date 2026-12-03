# docs/

Deeper and longer-form documentation that doesn't belong in the top-level files.

The three root docs (`README`, `DESIGN`, `ROADMAP`) stay lean and
authoritative. Everything long-form lives here.

## Using it

| Doc | What's in it |
|---|---|
| [`guide.md`](guide.md) | The manual: how to build and run the toolchain, every command, and each part of the language and runtime, with the examples to try it on. |
| [`authority-safety.md`](authority-safety.md) | The authority-safety theorem, on paper: what a run's interactions with the world are contained in, a proof sketch per lemma, and the code and tests behind each. |
| [`assets/`](assets/) | The README's images: the SVGs made from the repository's own records by `scripts/render_assets.py`, and the PNGs typeset from real output in the same colours. |

## The foundational design suite (source of truth)

This project was designed before it was built. These documents are the authoritative
spec; `DESIGN.md` at the repo root is the build-facing orientation that points into
them.

| Doc | What's in it |
|---|---|
| [`Wyrd_Weft_Foundational_Design_v0_2.md`](Wyrd_Weft_Foundational_Design_v0_2.md) | **The authoritative foundational design** (current version). The full thesis, kernel, strata, runtime, phases, gates, and risks. |
| [`Wyrd_Weft_Technical_Primer_v0_1.md`](Wyrd_Weft_Technical_Primer_v0_1.md) | Technical primer on the key concepts. |
| [`Wyrd_Weft_Landscape_v0_1.md`](Wyrd_Weft_Landscape_v0_1.md) | Competitive / prior-art landscape. |
| [`Wyrd_Weft_Adversarial_Review_v0.0.md`](Wyrd_Weft_Adversarial_Review_v0.0.md) | Adversarial stress-test of the design. |
| [`Wyrd_Weft_Meta_Review_v0.0.md`](Wyrd_Weft_Meta_Review_v0.0.md) | Meta-review of the review. |
| [`Wyrd_Weft_Resolutions_v0.0.md`](Wyrd_Weft_Resolutions_v0.0.md) | Resolutions folded back into the design. |
| [`archive/`](archive/) | Superseded versions of the foundational design (v0.0, v0.1). Kept for history; **do not build from these.** |

When the foundational design advances to a new version, add the new file, move the
prior one to `archive/`, and update the pointer here and in `DESIGN.md`.

## Applications

| Doc | What's in it |
|---|---|
| [`reeve.md`](reeve.md) | Reeve, the first application built on Wyrd: an agent that acts in a person's accounts under a warrant they approve, previews exactly what it will do, and keeps a replayable account. Built through ROADMAP M15–M18 (`crates/reeve`). |

## Architecture Decision Records

- **`adr/`** — one short file per significant, hard-to-reverse decision, capturing
  the context, the choice, and the consequences. See
  [`adr/0001-record-architecture-decisions.md`](adr/0001-record-architecture-decisions.md).
