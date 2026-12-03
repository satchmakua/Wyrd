# The journal conformance corpus

Journals and ledgers in the format [`docs/spec/journal.md`](../../docs/spec/journal.md)
specifies, each with the verdict a reader must give it. A reader conforms when it gives
every verdict here.

- **`verdicts.json`** lists every file, says what it is (`about`), and gives its verdict.
  For a broken file, the verdict is the record that breaks a rule, counted from 1 (0 is line
  1), and the rule's name. For an intact one, it is what the file holds: its `records`,
  `events`, `head`, and whether it is `complete`, `durable`, or a `ledger`, the act
  `in_doubt` (an event's index, or `null`), how many `resumptions` it has, the head of
  the recording it was `derived_from` (or `null`), the id of the `key` it names (or
  `null`), how many payloads it names by a keyed name (`sealed`), and whether it holds a
  tombstone (`shredded`).
- **`blake3.json`** holds BLAKE3 known answers, so a reader's hash can be tested before its
  journals: the hash of an input whose byte *i* is *i* mod 251, for 25 lengths from 0 to
  102,400 bytes.
- **`seal.json`** holds sealing known answers (section 18 of the specification): a key, its
  id, and the three values derived from it, each with its context string; the keyed hash,
  under the key that names payloads, of an input whose byte *i* is *i* mod 251, for nine
  lengths from 0 to 5,121 bytes; and five payloads with the keyed name and the sealed text
  each has under the key. Every sealed case here is under that key. It is published so that
  a second reader can open what the corpus seals, and nothing real is ever recorded under
  it.
- **`*.wyj`** are journals and **`*.wyl`** ledgers. The valid ones were written by Weft
  from a world that answers every operation the same way each time. Between them they hold
  every kind of record, every operation, and every field the specification names. Each
  broken one was made from a valid one, a rule at a time. Some were changed byte by byte, as
  a stray edit would change them. Others were rewritten with every link computed again, as
  anyone who can write the file could rewrite it, so only the format's rules catch them.

A run that handled labeled data is here in two forms. The files whose names begin `sealed`
or `shredded` are as Weft records one now: each payload that carried a label is sealed
under the key, and named by a keyed hash. `shredded` ones end with the tombstone that
says the key was destroyed. Every other file is as Weft recorded one before payloads were
sealed, with those payloads in the clear. They are byte for byte what this corpus held
then, and a reader gives them the verdicts it gave: a journal in the field is read as it
always was. `sealed-rewritten.wyj` is intact to any verdict, and a reader that opens it
with the key finds a payload that is not what its name says.

The files are kept byte for byte (`.gitattributes`): a CRLF line end, a missing last LF, and
a byte that is not UTF-8 are each a case.

## Checking a reader against it

Two readers are held to every verdict, and to each other on the journals this repository
publishes:

```
wyrd journal verify --json conformance/journal/base.wyj
python -m weft.journal verify --json conformance/journal/base.wyj
```

The first is Weft's own. The second is written from the specification in Python's standard
library alone, BLAKE3 included (`sdk/python/weft/journal.py`). Both print the rule a broken
file breaks under `broken.rule`.

## Making it again

Weft's tests make every case again and hold these files to what they make, byte for byte
(`crates/weft-journal/tests/conformance.rs`). After a deliberate change to the format, with
the specification changed to match:

```
WYRD_BLESS=1 cargo test -p weft-journal --test conformance
```

Then read the difference before keeping it. A change to an existing file is a change to the
format, and a reader in the field reads the journals made before it.
