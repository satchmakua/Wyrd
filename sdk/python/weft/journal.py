"""Checking a Weft journal with nothing but the standard library.

A journal is the record of a run: what the run was, and every interaction it had with the
world, each line chained to every line before it by a BLAKE3 hash. This module checks one
as ``wyrd journal verify`` does, but from the format's specification
(``docs/spec/journal.md`` in the Wyrd repository) rather than from Weft's code, with BLAKE3
written out in Python (``weft.blake3``). So a record can be checked without trusting the
program that wrote it. The two give the same verdict on every journal of the format's
conformance corpus, and on every journal the repository publishes.

    from weft import journal

    verdict = journal.verify_file("run.wyj")
    if verdict.intact:
        print("intact, head", verdict.head)
    else:
        print("broken at record", verdict.record, "by rule", verdict.rule, ":", verdict.reason)

Or from a shell, where the exit status is 1 for a broken journal:

    python -m weft.journal verify run.wyj [--json]

It checks the file's form: the chain, the records, their fields and order, and that every
payload a record refers to is there. It does not replay the run, and it does not hash
cited evidence again (``wyrd journal verify --evidence`` does that). It takes no key, so it
does not open a sealed payload: it checks that what carried a label is sealed and named by
a keyed hash, and not that a sealed payload holds what its name says, which only a reader
with the key can (``wyrd journal verify``, with the key at hand).
"""

import argparse
import base64
import io
import json
import math
import re
import sys
from collections.abc import Sequence
from dataclasses import asdict, dataclass
from typing import Any

from weft import blake3

__all__ = ["MAGIC", "RULES", "KINDS", "FIELDS", "OPS", "REFERENCES", "SEALS", "Verdict",
           "verify", "verify_file", "main"]

#: The first line of every journal: the format, and its version.
MAGIC = "wyrd.journal.v0"

#: Every rule a journal can break, by the name a verdict gives it, in the specification's
#: order, with when it is broken.
RULES: dict[str, str] = {
    "utf8": "the file is not UTF-8",
    "format": f"line 1 is not `{MAGIC}`",
    "line": "a line is not a link, one space, and a payload",
    "link-form": "a link is not 64 hexadecimal digits",
    "link": "a link is not the hash of the link before it and the payload",
    "record": "a payload is not a record",
    "after-end": "a record other than a tombstone comes after the end",
    "before-header": "an event, an intent, a resumption, an end, a key, or a tombstone "
                     "comes before the header",
    "second-header": "a header comes after the header",
    "ledger-blob": "a ledger holds a blob or a sealed payload, or a ledger's header comes "
                   "after a blob",
    "blob-hash": "a blob's text does not hash to its hash",
    "missing-blob": "a record refers to a blob or a sealed payload no record before it holds",
    "event-index": "an event's index is not the number of events before it",
    "intent-mismatch": "the event after an intent is not the act intended",
    "no-intent": "in a durable journal, an act has no intent before it",
    "not-durable": "an intent or a resumption is in a journal whose header is not durable",
    "intent-pending": "an intent comes while an act intended before it was never made",
    "intent-index": "an intent's index is not the number of events before it",
    "resumed-index": "a resumption's at_event is not the number of events before it",
    "end-count": "the end's events is not the number of events",
    "end-in-doubt": "the end comes while an act intended was never made",
    "no-header": "the file ends before its header",
    "no-key": "a sealed payload, a tombstone, or a keyed name comes before any key is named",
    "second-key": "a key comes after the key",
    "seal-form": "a key's id, a sealed payload's name, or what a sealed payload holds is "
                 "not of the form the format gives it",
    "unsealed": "a payload that carries a label is in the clear in a file that names a "
                "key, or a key is named after an event that keeps one in the clear",
    "tombstone-key": "a tombstone's key is not the id the file's key record gives",
    "after-tombstone": "a record comes after the tombstone",
}

#: The kinds of record.
KINDS = ("blob", "run", "event", "intent", "resumed", "end", "key", "sealed", "tombstone")

#: Each kind's fields, and those of the objects inside them, by table: each field's type
#: and when the writer writes it, as the specification's tables give them. A field typed
#: ``object`` or ``list of object`` holds the fields of the table named for it, as
#: ``run.program`` for the header's ``program``.
FIELDS: dict[str, dict[str, tuple[str, str]]] = {
    "blob": {
        "hash": ("string", "always"),
        "secret": ("boolean", "when true"),
        "text": ("string", "always"),
    },
    "run": {
        "wyrd": ("string", "always"),
        "recorded_at_ms": ("i64", "always"),
        "program": ("object", "always"),
        "entry": ("string", "always"),
        "grants": ("list of string", "always"),
        "env": ("list of object", "always"),
        "seed": ("u64", "always"),
        "max_steps": ("u64", "always"),
        "clock": ("object", "always"),
        "cwd": ("string", "always"),
        "principal": ("object or null", "when set"),
        "credentials": ("list of object", "when not empty"),
        "redacted": ("object or null", "when set"),
        "process": ("object or null", "when set"),
        "preview": ("boolean", "when true"),
        "durable": ("boolean", "when true"),
        "ledger": ("boolean", "when true"),
        "policies": ("list of object", "when not empty"),
        "labels": ("list of string", "when not empty"),
        "clearances": ("list of string", "when not empty"),
    },
    "run.program": {
        "path": ("string", "always"),
        "source": ("string", "always"),
        "definitions": ("list of object", "always"),
    },
    "run.program.definitions": {
        "kind": ("string", "always"),
        "name": ("string", "always"),
        "hash": ("string", "always"),
    },
    "run.env": {
        "name": ("string", "always"),
        "value": ("string or null", "always"),
    },
    "run.clock": {
        "real": ("boolean", "always"),
        "start_ms": ("i64", "always"),
    },
    "run.principal": {
        "chain": ("string", "always"),
        "id": ("string", "always"),
    },
    "run.credentials": {
        "authority": ("string", "always"),
        "header": ("string", "always"),
        "env": ("string", "always"),
    },
    "run.redacted": {
        "from_head": ("string", "always"),
        "dropped_response_headers": ("list of string", "always"),
    },
    "run.process": {
        "sdk": ("string", "always"),
        "ceiling": ("list of object", "always"),
        "net_requests": ("u64 or null", "when set"),
    },
    "run.process.ceiling": {
        "guarantee": ("string", "always"),
        "granularity": ("string", "always"),
    },
    "run.policies": {
        "name": ("string", "always"),
        "hash": ("string", "always"),
        "text": ("string", "always"),
    },
    "event": {
        "index": ("u64", "always"),
        "at_us": ("u64", "always"),
        "op": ("string", "always"),
        "provenance": ("object", "always"),
        "args": ("json", "always"),
        "result": ("json", "always"),
        "previewed": ("boolean", "when true"),
    },
    "event.provenance": {
        "operation": ("string", "always"),
        "target": ("string", "always"),
        "authority": ("list of string", "always"),
        "principal": ("string", "when not empty"),
        "actor": ("string", "when not empty"),
        "calls": ("list of string", "when not empty"),
        "ran": ("list of string", "when not empty"),
        "labels_in": ("list of string", "when not empty"),
        "labels_out": ("list of string", "when not empty"),
    },
    "intent": {
        "index": ("u64", "always"),
        "op": ("string", "always"),
        "args": ("json", "always"),
    },
    "resumed": {
        "at_event": ("u64", "always"),
        "at_ms": ("i64", "always"),
        "wyrd": ("string", "always"),
        "again": ("string or null", "when set"),
    },
    "end": {
        "events": ("u64", "always"),
        "status": ("string", "always"),
        "value": ("json or null", "always"),
        "error": ("string or null", "always"),
        "output": ("string", "always"),
        "performances": ("u64 or null", "always"),
        "duration_us": ("u64", "always"),
        "ran": ("list of string", "when not empty"),
    },
    "key": {
        "id": ("string", "always"),
    },
    "sealed": {
        "hash": ("string", "always"),
        "secret": ("boolean", "when true"),
        "text": ("string", "always"),
    },
    "tombstone": {
        "key": ("string", "always"),
        "at_ms": ("i64", "always"),
        "by": ("string", "always"),
        "authority": ("string", "always"),
        "payloads": ("u64", "always"),
        "labels": ("list of string", "always"),
        "wyrd": ("string", "always"),
    },
}

#: Every operation an event may name.
OPS = ("fs.resolve", "fs.read", "fs.write", "fs.list", "fs.exists", "http", "model", "env",
       "clock", "sleep", "tool", "cite", "declassify")

#: Where an event of each operation refers to payloads: ``args.<name>``, ``ok``, or
#: ``ok.<name>``. A reference is a string: a blob's hash, or a sealed payload's keyed
#: name. A null is none, and neither is a listing's answer that is a list.
REFERENCES: dict[str, tuple[str, ...]] = {
    "fs.read": ("ok",),
    "fs.write": ("args.text",),
    "fs.list": ("ok",),
    "http": ("args.headers", "args.body", "ok.headers", "ok.body"),
    "model": ("args.system", "args.prompt", "ok.text"),
    "env": ("ok",),
    "tool": ("args.args", "ok"),
    "declassify": ("args.value",),
}

#: Which of an event's references are keyed names in a file that names a key (section 18
#: of the specification): first those sealed when the event sent a label, then those
#: sealed when it was answered with one.
SEALS: dict[str, tuple[tuple[str, ...], tuple[str, ...]]] = {
    "fs.read": ((), ("ok",)),
    "fs.write": (("args.text",), ()),
    "fs.list": ((), ("ok",)),
    "http": (("args.headers", "args.body"), ("ok.headers", "ok.body")),
    "model": (("args.system", "args.prompt"), ("ok.text",)),
    "env": ((), ("ok",)),
    "tool": (("args.args",), ("ok",)),
    "declassify": (("args.value",), ()),
}

# What a keyed name begins with: the name of a payload kept sealed.
_KEYED = "keyed:"

# What a ledger writes in place of a secret payload: neither its text nor its hash.
_SECRET = "secret"

# How many bytes a sealed payload's tag takes, after its ciphertext.
_TAG = 16

_LOWER_HEX = frozenset("0123456789abcdef")

# The deepest a payload may nest arrays and objects, counting the record itself.
_DEEPEST = 127

# The range of the integers a payload's numbers may be: past it, a number is a double.
_LOWEST = -(2**63)
_HIGHEST = 2**64 - 1

_HEX = frozenset("0123456789abcdefABCDEF")

# A `\u` escape that may be half of a surrogate pair: only then can a lone half appear.
_SURROGATE_ESCAPE = re.compile(r"\\u[dD][89a-fA-F]")
_SURROGATE = re.compile("[\ud800-\udfff]")


@dataclass(frozen=True)
class Verdict:
    """What a verifier found: where a journal is broken, or what an intact one holds.

    A broken journal's verdict is the record that breaks a rule, and the rule: the first a
    reader meets, checking in the specification's order. An intact one's is what it holds.

    Attributes:
        intact: Whether the journal breaks no rule.
        record: Where it is broken: the record, counted from 1, so record ``n`` is on line
            ``n + 1``; 0 is line 1. None when intact.
        rule: The rule it breaks, a key of ``RULES``. None when intact.
        reason: Why the record breaks it, in words. None when intact.
        records: How many records it holds.
        events: How many events.
        head: The last record's link.
        complete: Whether it has an end: a journal without one is of a run that stopped.
        durable: Whether its header says the run was durable.
        ledger: Whether its header says it is a ledger.
        in_doubt: The index of the act in flight when a durable run stopped, or None.
        resumptions: How many times the run was resumed.
        derived_from: The head of the recording a derived journal came from, or None.
        key: The id of the key the file's labeled payloads are under, or None when it
            names none. The key itself is never in the file.
        sealed: How many payloads its events and its end refer to by a keyed name.
        shredded: Whether it holds a tombstone: its key was destroyed, by its own word.
    """

    intact: bool
    record: int | None = None
    rule: str | None = None
    reason: str | None = None
    records: int = 0
    events: int = 0
    head: str | None = None
    complete: bool = False
    durable: bool = False
    ledger: bool = False
    in_doubt: int | None = None
    resumptions: int = 0
    derived_from: str | None = None
    key: str | None = None
    sealed: int = 0
    shredded: bool = False

    @property
    def line(self) -> int | None:
        """The line a broken record is on, or None when the journal is intact."""
        return None if self.record is None else self.record + 1


def _broken(record: int, rule: str, reason: str) -> Verdict:
    """The verdict on a journal broken at ``record``.

    Args:
        record: The record, counted from 1; 0 for line 1.
        rule: The rule broken.
        reason: Why, in words.

    Returns:
        The verdict.
    """
    return Verdict(intact=False, record=record, rule=rule, reason=reason)


class _Broken(Exception):
    """A record breaks a rule: raised where it is found, and made a verdict by ``verify``.

    Args:
        rule: The rule broken.
        reason: Why, in words.
    """

    def __init__(self, rule: str, reason: str) -> None:
        super().__init__(reason)
        self.rule = rule
        self.reason = reason


# --- Reading a payload ---------------------------------------------------------------


class _Object(dict[str, Any]):
    """A JSON object, as the parser reads one: a name given twice keeps its last value.

    Attributes:
        repeated: The names the object gives more than once.
    """

    __slots__ = ("repeated",)
    repeated: frozenset[str]


_NONE_REPEATED: frozenset[str] = frozenset()


def _object(pairs: list[tuple[str, Any]]) -> _Object:
    """A JSON object from its name and value pairs, as the parser reads them.

    Args:
        pairs: Each name and its value, in order.

    Returns:
        The object, noting any name given more than once.
    """
    made = _Object(pairs)
    if len(made) == len(pairs):
        made.repeated = _NONE_REPEATED
    else:
        seen: set[str] = set()
        repeated: set[str] = set()
        for name, _ in pairs:
            (repeated if name in seen else seen).add(name)
        made.repeated = frozenset(repeated)
    return made


def _integer(literal: str) -> int | float:
    """A number written with no fraction and no exponent: an integer within 64 bits.

    A number out of the 64-bit range is read as ``_double`` reads one, so one too large
    even for a double is refused there.

    Args:
        literal: The number as written.

    Returns:
        The integer, or a double for ``-0`` and a number out of the 64-bit range.
    """
    if literal == "-0":
        return -0.0
    value = int(literal)
    if _LOWEST <= value <= _HIGHEST:
        return value
    return _double(literal)


def _double(literal: str) -> float:
    """A number written with a fraction or an exponent: a double.

    Args:
        literal: The number as written.

    Returns:
        The double.

    Raises:
        ValueError: The number is too large for a double.
    """
    value = float(literal)
    if math.isinf(value):
        raise ValueError(f"the number {literal} is too large for a double")
    return value


def _constant(name: str) -> None:
    """Refuses ``NaN``, ``Infinity``, and ``-Infinity``, which JSON does not have.

    Args:
        name: The word as written.

    Raises:
        ValueError: Always.
    """
    raise ValueError(f"`{name}` is not JSON")


_DECODER = json.JSONDecoder(
    object_pairs_hook=_object, parse_int=_integer, parse_float=_double,
    parse_constant=_constant)


def _depth(value: object) -> int:
    """How deeply arrays and objects nest in ``value``, counting it.

    Args:
        value: A parsed JSON value.

    Returns:
        0 for a scalar; otherwise 1 more than its deepest item.
    """
    if isinstance(value, dict):
        return 1 + max((_depth(item) for item in value.values()), default=0)
    if isinstance(value, list):
        return 1 + max((_depth(item) for item in value), default=0)
    return 0


def _strings(value: object) -> list[str]:
    """Every string in ``value``, names of objects included.

    Args:
        value: A parsed JSON value.

    Returns:
        The strings, in no particular order.
    """
    found: list[str] = []
    stack = [value]
    while stack:
        item = stack.pop()
        if isinstance(item, str):
            found.append(item)
        elif isinstance(item, dict):
            found.extend(item.keys())
            stack.extend(item.values())
        elif isinstance(item, list):
            stack.extend(item)
    return found


def _parse(payload: str) -> object:
    """A payload as JSON, held to what the specification counts as JSON (§4).

    Args:
        payload: The payload as it is on its line.

    Returns:
        The parsed value: objects as ``_Object``, integers as ``int``, other numbers as
        ``float``.

    Raises:
        _Broken: It is not JSON, nests too deeply, or escapes a lone surrogate.
    """
    try:
        value = _DECODER.decode(payload)
    except (ValueError, RecursionError) as error:
        raise _Broken("record", f"is not JSON: {error}") from None
    if (payload.count("{") + payload.count("[") >= _DEEPEST
            and _depth(value) > _DEEPEST):
        raise _Broken("record", f"nests arrays and objects more than {_DEEPEST} deep")
    if _SURROGATE_ESCAPE.search(payload) and any(
            _SURROGATE.search(text) for text in _strings(value)):
        raise _Broken("record", "escapes half of a surrogate pair, alone")
    return value


def _type_problem(value: object, kind: str, table: str) -> str | None:
    """Why ``value`` is not of type ``kind``, if it is not.

    Args:
        value: The field's value.
        kind: Its type, as the specification writes it: ``u64``, ``list of string``,
            ``object or null``.
        table: The table an ``object`` holds the fields of.

    Returns:
        What is wrong, or None.
    """
    if kind.endswith(" or null"):
        if value is None:
            return None
        kind = kind.removesuffix(" or null")
    if kind.startswith("list of "):
        if type(value) is not list:
            return "is not a list"
        item = kind.removeprefix("list of ")
        for each in value:
            problem = _type_problem(each, item, table)
            if problem:
                return f"holds an item that {problem}"
        return None
    if kind == "object":
        return _object_problem(value, table)
    if kind == "json":
        return None
    if kind == "string":
        return None if type(value) is str else "is not a string"
    if kind == "boolean":
        return None if type(value) is bool else "is not a boolean"
    # An integer type: `u64` or `i64`. A double is never one, nor is a boolean.
    if type(value) is not int:
        return f"is not an integer, as a {kind} is"
    low, high = (0, _HIGHEST) if kind == "u64" else (_LOWEST, 2**63 - 1)
    return None if low <= value <= high else f"is out of a {kind}'s range"


def _object_problem(value: object, table: str) -> str | None:
    """Why ``value`` does not hold the fields of ``table``, if it does not.

    Args:
        value: A parsed value.
        table: The table its fields are named in: a key of ``FIELDS``.

    Returns:
        What is wrong, or None.
    """
    if not isinstance(value, _Object):
        return "is not an object"
    fields = FIELDS[table]
    twice = sorted(value.repeated & fields.keys())
    if twice:
        return f"names `{twice[0]}` twice"
    for name, (kind, written) in fields.items():
        if name not in value:
            if written == "always" and not kind.endswith(" or null"):
                return f"has no `{name}`"
            continue
        problem = _type_problem(value[name], kind, f"{table}.{name}")
        if problem:
            return f"has a `{name}` that {problem}"
    return None


def _record(payload: str) -> _Object:
    """A payload as a record: JSON, of a kind the specification names, with its fields.

    Args:
        payload: The payload as it is on its line.

    Returns:
        The record.

    Raises:
        _Broken: It is not a record.
    """
    value = _parse(payload)
    if not isinstance(value, _Object):
        raise _Broken("record", "is not a JSON object")
    if "kind" in value.repeated:
        raise _Broken("record", "names `kind` twice")
    kind = value.get("kind")
    if type(kind) is not str or kind not in KINDS:
        raise _Broken("record", "is not of a kind the format names")
    problem = _object_problem(value, kind)
    if problem:
        raise _Broken("record", f"is a {kind} that {problem}")
    return value


# --- Reading the records in order ------------------------------------------------------


def _same(one: object, other: object) -> bool:
    """Whether two JSON values are the same (§4): an integer is never a double.

    Args:
        one: A parsed value.
        other: Another.

    Returns:
        Whether they are the same.
    """
    if type(one) is not type(other):
        return False
    if isinstance(one, dict) and isinstance(other, dict):
        return one.keys() == other.keys() and all(_same(one[k], other[k]) for k in one)
    if isinstance(one, list) and isinstance(other, list):
        return len(one) == len(other) and all(map(_same, one, other))
    return one == other


def _get(value: object, name: str) -> object:
    """A field of ``value`` if it is an object, else None.

    Args:
        value: A parsed value.
        name: The field.

    Returns:
        The field's value, or None.
    """
    return value.get(name) if isinstance(value, dict) else None


def _is_act(op: object, args: object) -> bool:
    """Whether an event of ``op`` with ``args`` changes the world.

    Args:
        op: The event's operation.
        args: Its arguments.

    Returns:
        True for a write, and for a request whose method is not ``GET``.
    """
    return op == "fs.write" or (op == "http" and _get(args, "method") != "GET")


def _named(args: object, result: object, places: Sequence[str]) -> list[str]:
    """The references at ``places`` of an interaction: each string found there.

    Args:
        args: The interaction's arguments.
        result: Its result, or None for an intent, which has none yet.
        places: Where to look: ``args.<name>``, ``ok``, or ``ok.<name>``.

    Returns:
        Each reference, in the order of the places.
    """
    found = []
    for place in places:
        root, _, name = place.partition(".")
        value = args if root == "args" else _get(result, "ok")
        if name:
            value = _get(value, name)
        if type(value) is str:
            found.append(value)
    return found


def _references(event: _Object) -> list[str]:
    """The payloads an event refers to, by the ``REFERENCES`` table.

    Args:
        event: The event.

    Returns:
        Each payload's name: a blob's hash, or a sealed payload's keyed name.
    """
    return _named(event["args"], event["result"], REFERENCES.get(event["op"], ()))


def _is_keyed(name: str) -> bool:
    """Whether a reference is a keyed name: that of a payload kept sealed.

    Args:
        name: The reference.

    Returns:
        Whether it begins ``keyed:``.
    """
    return name.startswith(_KEYED)


def _short(name: str) -> str:
    """The start of a payload's name, for a message.

    Args:
        name: A blob's hash, or a keyed name.

    Returns:
        Its first eight digits, after ``keyed:`` if it is keyed.
    """
    return name[:len(_KEYED) + 8] if _is_keyed(name) else name[:8]


def _is_key_id(text: str) -> bool:
    """Whether ``text`` is a key's id as a record writes one.

    Args:
        text: The id.

    Returns:
        Whether it is 32 lowercase hexadecimal digits.
    """
    return len(text) == 32 and _LOWER_HEX.issuperset(text)


def _is_keyed_name(text: str) -> bool:
    """Whether ``text`` is a keyed name as a record writes one.

    Args:
        text: The name.

    Returns:
        Whether it is ``keyed:`` and 64 lowercase hexadecimal digits.
    """
    digits = text.removeprefix(_KEYED)
    return _is_keyed(text) and len(digits) == 64 and _LOWER_HEX.issuperset(digits)


def _is_sealed_text(text: str) -> bool:
    """Whether ``text`` is what a sealed payload holds: a ciphertext and its tag, in base64.

    The base64 is RFC 4648's, with its padding, and written one way only: a text another
    decoder would read as the same bytes, with a line break or a bit set past the last
    byte, is not it. What the bytes decrypt to is not checked: that takes the key.

    Args:
        text: The sealed record's ``text``.

    Returns:
        Whether it is base64 of at least the 16 bytes of a tag.
    """
    try:
        held = base64.b64decode(text.encode("ascii"), validate=True)
    except ValueError:  # not ASCII, or not base64
        return False
    return len(held) >= _TAG and base64.b64encode(held).decode("ascii") == text


def _labeled(event: _Object) -> tuple[bool, bool]:
    """Whether an event sent a label, and whether it was answered with one.

    Args:
        event: The event.

    Returns:
        The two, in that order. A declassification that took a label off, or left one
        on, sent one, whatever its provenance says.
    """
    provenance = event["provenance"]
    declassified = event["op"] == "declassify" and any(
        isinstance(listed, list) and listed
        for listed in (_get(event["args"], "removed"), _get(event["args"], "to")))
    return (declassified or bool(provenance.get("labels_in")),
            bool(provenance.get("labels_out")))


def _in_the_clear(event: _Object, ledger: bool) -> bool:
    """Whether an event keeps in the clear a payload that a file with a key seals.

    That is a payload that carried a label, named by a hash anyone can compute, or a
    listing's names written in the event itself. In a ledger, the word that stands for a
    secret payload is neither.

    Args:
        event: The event.
        ledger: Whether its file is a ledger.

    Returns:
        Whether it does.
    """
    def clear(name: str) -> bool:
        return not (_is_keyed(name) or (ledger and name == _SECRET))

    sent, answered = _labeled(event)
    sends, answers = SEALS.get(event["op"], ((), ()))
    args, result = event["args"], event["result"]
    if sent and any(map(clear, _named(args, result, sends))):
        return True
    if not answered:
        return False
    listed = event["op"] == "fs.list" and isinstance(_get(result, "ok"), list)
    return listed or any(map(clear, _named(args, result, answers)))


# Each kind that comes after the header, as a message names it.
_NOUNS = {"event": "an event", "intent": "an intent", "resumed": "a resumption",
          "end": "the end of a run", "key": "a key", "tombstone": "a tombstone"}


class _Reader:
    """A journal as it is read, record by record, held to the rules of its kinds."""

    def __init__(self) -> None:
        self.header: _Object | None = None
        self.ended = False
        self.blobs: set[str] = set()
        self.events = 0
        self.records = 0
        self.pending: _Object | None = None
        self.resumptions = 0
        # The id of the key the file names, the sealed payloads it holds, and the keyed
        # names its events and its end refer to.
        self.key: str | None = None
        self.sealed: set[str] = set()
        self.keyed: set[str] = set()
        self.shredded = False
        # The first event, in a file that names no key yet, that keeps in the clear a
        # payload a key would seal.
        self.clear: int | None = None

    @property
    def durable(self) -> bool:
        """Whether the header, read already, says the run was durable."""
        return self.header is not None and self.header.get("durable") is True

    @property
    def ledger(self) -> bool:
        """Whether the header, read already, says the file is a ledger."""
        return self.header is not None and self.header.get("ledger") is True

    def refers(self, names: Sequence[str]) -> None:
        """Holds a record's references.

        One by a keyed name needs the key named before it, in a journal and a ledger
        alike. In a journal each names a payload already read: a blob, or for a keyed
        name a sealed payload. A ledger's are to payloads it never kept.

        Args:
            names: The references.

        Raises:
            _Broken: One is keyed with no key named, or names no payload read.
        """
        if self.key is None and any(map(_is_keyed, names)):
            raise _Broken("no-key", "refers to a payload by a keyed hash, and no key is "
                                    "named before it")
        if not self.ledger:
            for name in names:
                held, what = ((self.sealed, "sealed payload") if _is_keyed(name)
                              else (self.blobs, "blob"))
                if name not in held:
                    raise _Broken("missing-blob", f"refers to {what} {_short(name)}, which "
                                                  "no record before it holds")
        self.keyed.update(filter(_is_keyed, names))

    def add(self, number: int, record: _Object) -> None:
        """Takes the next record.

        Args:
            number: Its number, from 1.
            record: The record.

        Raises:
            _Broken: It breaks a rule.
        """
        kind = record["kind"]
        if self.shredded:
            raise _Broken("after-tombstone", "comes after the tombstone: nothing is written "
                                             "once a key is destroyed")
        # The one record that may follow the end is the tombstone of a run that ended.
        if self.ended and kind != "tombstone":
            raise _Broken("after-end", "comes after the end of the run")
        if kind == "blob":
            self.blob(record)
        elif kind == "run":
            self.run(record)
        elif kind == "sealed":
            self.sealed_payload(record)
        elif self.header is None:
            raise _Broken("before-header", f"is {_NOUNS[kind]} before the header")
        elif kind == "event":
            self.event(record)
        elif kind == "intent":
            self.intent(record)
        elif kind == "resumed":
            self.resumed(record)
        elif kind == "key":
            self.key_named(record)
        elif kind == "tombstone":
            self.tombstone(record)
        else:
            self.end(record)
        self.records = number

    def blob(self, record: _Object) -> None:
        """A payload, kept by its hash.

        Args:
            record: The blob.

        Raises:
            _Broken: It is in a ledger, or its text does not hash to its name.
        """
        if self.ledger:
            raise _Broken("ledger-blob", "is a blob, and a ledger keeps no payload")
        if blake3.hexdigest(record["text"].encode("utf-8")) != record["hash"]:
            raise _Broken("blob-hash", f"blob {record['hash'][:8]} does not match its text")
        self.blobs.add(record["hash"])

    def run(self, record: _Object) -> None:
        """The header.

        Args:
            record: The header.

        Raises:
            _Broken: A second header, a ledger's after a blob, or a reference to a blob
                not read.
        """
        if self.header is not None:
            raise _Broken("second-header", "is a second header")
        if record.get("ledger") is True and self.blobs:
            raise _Broken("ledger-blob", "begins a ledger after blobs")
        self.header = record
        given = [each["value"] for each in record["env"] if each.get("value") is not None]
        self.refers([record["program"]["source"], *given])

    def event(self, record: _Object) -> None:
        """An interaction with the world.

        Args:
            record: The event.

        Raises:
            _Broken: Out of order, referring to a blob not read, or not the act intended.
        """
        if record["index"] != self.events:
            raise _Broken("event-index",
                          f"is event {record['index']}, where event {self.events} belongs")
        self.refers(_references(record))
        # A payload that carries a label, by a hash anyone can compute: a file that names
        # a key holds none, and one that names none is not given a key later.
        if _in_the_clear(record, self.ledger):
            if self.key is not None:
                raise _Broken("unsealed", "keeps in the clear a payload that carries a "
                                          "label, in a file that names a key to seal it under")
            if self.clear is None:
                self.clear = record["index"]
        intent, self.pending = self.pending, None
        if intent is not None:
            if intent["op"] != record["op"] or not _same(intent["args"], record["args"]):
                raise _Broken("intent-mismatch",
                              f"is not the act intended before it: `{intent['op']}`")
        elif self.durable and _is_act(record["op"], record["args"]):
            raise _Broken("no-intent", "is an act a durable run made with no intent before it")
        self.events += 1

    def intent(self, record: _Object) -> None:
        """An act about to be made.

        Args:
            record: The intent.

        Raises:
            _Broken: Not in a durable journal, while another is pending, or out of order.
        """
        if not self.durable:
            raise _Broken("not-durable", "is an intent, which only a durable journal holds")
        if self.pending is not None:
            raise _Broken("intent-pending",
                          "intends an act before the one intended before it was made")
        if record["index"] != self.events:
            raise _Broken("intent-index",
                          f"intends event {record['index']}, where event {self.events} is next")
        # What it will send is not written yet, only named: by a keyed name, only under a
        # key the file has named.
        sends, _ = SEALS.get(record["op"], ((), ()))
        if self.key is None and any(map(_is_keyed, _named(record["args"], None, sends))):
            raise _Broken("no-key", "intends an act by a keyed hash, and no key is named "
                                    "before it")
        self.pending = record

    def resumed(self, record: _Object) -> None:
        """Where a stopped run was resumed: it settles an act in doubt.

        Args:
            record: The resumption.

        Raises:
            _Broken: Not in a durable journal, or out of order.
        """
        if not self.durable:
            raise _Broken("not-durable", "resumes a run whose journal is not durable")
        if record["at_event"] != self.events:
            raise _Broken("resumed-index", f"resumes at event {record['at_event']}, "
                                           f"where event {self.events} is next")
        self.pending = None
        self.resumptions += 1

    def end(self, record: _Object) -> None:
        """How the run finished.

        Args:
            record: The end.

        Raises:
            _Broken: Miscounting, with an act in doubt, or referring to a blob not read.
        """
        if record["events"] != self.events:
            raise _Broken("end-count", f"counts {record['events']} events, "
                                       f"and the journal holds {self.events}")
        if self.pending is not None:
            raise _Broken("end-in-doubt", "ends the run while an act it intended was not made")
        # Where the file names a key, what the run returned is a payload too, sealed like
        # what it printed: a run that handled what carries a label may give it back.
        keyed = self.key is not None
        value = record["value"]
        named = value if keyed and type(value) is str and _is_keyed(value) else None
        self.refers([record["output"]] + ([] if named is None else [named]))
        if keyed and not _is_keyed(record["output"]):
            raise _Broken("unsealed", "keeps what the run printed in the clear, in a file "
                                      "that names a key to seal it under")
        if keyed and value is not None and named is None:
            raise _Broken("unsealed", "keeps what the run returned in the clear, in a file "
                                      "that names a key to seal it under")
        self.ended = True

    def key_named(self, record: _Object) -> None:
        """The key the file's labeled payloads are under, by its id.

        Args:
            record: The key record.

        Raises:
            _Broken: A second key, an id that is not one, or a key named after an event
                that keeps a labeled payload in the clear.
        """
        if self.key is not None:
            raise _Broken("second-key", "names a second key: a file is sealed under one")
        if not _is_key_id(record["id"]):
            raise _Broken("seal-form", "names a key by an id that is not 32 hexadecimal digits")
        if self.clear is not None:
            raise _Broken("unsealed", f"names a key after event {self.clear}, which keeps in "
                                      "the clear a payload that carries a label")
        self.key = record["id"]

    def sealed_payload(self, record: _Object) -> None:
        """A payload kept sealed under the file's key. What it holds is not checked.

        Args:
            record: The sealed payload.

        Raises:
            _Broken: It is in a ledger, no key is named before it, or its name or its
                text is not of the form the format gives it.
        """
        if self.ledger:
            raise _Broken("ledger-blob", "is a sealed payload, and a ledger keeps no payload")
        if self.key is None:
            raise _Broken("no-key", "is a sealed payload, and no key is named before it")
        if not _is_keyed_name(record["hash"]):
            raise _Broken("seal-form", "is a sealed payload whose name is not `keyed:` and "
                                       "64 hexadecimal digits")
        if not _is_sealed_text(record["text"]):
            raise _Broken("seal-form", f"sealed payload {_short(record['hash'])} does not "
                                       "hold a ciphertext and its tag, in base64")
        self.sealed.add(record["hash"])

    def tombstone(self, record: _Object) -> None:
        """Where the file's key was destroyed.

        Args:
            record: The tombstone.

        Raises:
            _Broken: The file names no key, or the tombstone is for another.
        """
        if self.key is None:
            raise _Broken("no-key", "is a tombstone, and the file names no key to have "
                                    "been destroyed")
        if record["key"] != self.key:
            raise _Broken("tombstone-key", f"is a tombstone for the key `{record['key']}`, "
                                           f"and the file is sealed under `{self.key}`")
        self.shredded = True


def verify(data: bytes) -> Verdict:
    """Checks a journal, or a ledger, from its file's bytes.

    Args:
        data: The file's bytes.

    Returns:
        The verdict: where it is broken, or what it holds.
    """
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError as error:
        return _broken(data[:error.start].count(b"\n"), "utf8", "is not UTF-8 text")
    lines = text.split("\n")
    first = lines[0].removesuffix("\r")
    if first != MAGIC:
        if first.startswith("wyrd.journal."):
            reason = f"`{first}` is a journal format this verifier does not read: {MAGIC}"
        else:
            reason = f"this is not a journal: the first line should be `{MAGIC}`"
        return _broken(0, "format", reason)
    rest = lines[1:]
    link = blake3.digest(MAGIC.encode("ascii"))
    reader = _Reader()
    for i, raw in enumerate(rest):
        number = i + 1
        line = raw.removesuffix("\r")
        if not line and number == len(rest):
            break  # the LF that ends the last record
        stored, space, payload = line.partition(" ")
        if not space:
            return _broken(number, "line", "is not a link followed by a record")
        if len(stored) != 64 or not _HEX.issuperset(stored):
            return _broken(number, "link-form", "does not begin with a 64-character link")
        link = blake3.digest(link + payload.encode("utf-8"))
        if link.hex() != stored:
            return _broken(number, "link", "does not match its link: the record, or the "
                                           "link it begins with, was changed")
        try:
            reader.add(number, _record(payload))
        except _Broken as broken:
            return _broken(number, broken.rule, broken.reason)
    if reader.header is None:
        return _broken(reader.records + 1, "no-header", "the journal ends before its header")
    redacted = reader.header.get("redacted")
    return Verdict(
        intact=True,
        records=reader.records,
        events=reader.events,
        head=link.hex(),
        complete=reader.ended,
        durable=reader.durable,
        ledger=reader.ledger,
        in_doubt=None if reader.pending is None else reader.pending["index"],
        resumptions=reader.resumptions,
        derived_from=redacted["from_head"] if isinstance(redacted, dict) else None,
        key=reader.key,
        sealed=len(reader.keyed),
        shredded=reader.shredded,
    )


def verify_file(path: str) -> Verdict:
    """Checks the journal, or the ledger, at ``path``.

    Args:
        path: The file.

    Returns:
        The verdict.
    """
    with open(path, "rb") as handle:
        return verify(handle.read())


# --- From a shell --------------------------------------------------------------------


def _as_json(path: str, verdict: Verdict) -> dict[str, Any]:
    """A verdict as ``--json`` gives it, with ``wyrd journal verify --json``'s names.

    Args:
        path: The journal, as given.
        verdict: Its verdict.

    Returns:
        The report, schema ``weft.journal.verify.v0``.
    """
    facts = asdict(verdict)
    if not verdict.intact:
        broken = {"record": verdict.record, "line": verdict.line, "rule": verdict.rule,
                  "reason": verdict.reason}
        return {"schema": "weft.journal.verify.v0", "journal": path, "ok": False,
                "broken": broken}
    shown = {name: facts[name] for name in (
        "complete", "records", "events", "head", "derived_from", "durable", "ledger",
        "in_doubt", "resumptions", "key", "sealed", "shredded")}
    return {"schema": "weft.journal.verify.v0", "journal": path, "ok": True, **shown,
            "broken": None}


def _as_text(path: str, verdict: Verdict) -> str:
    """A verdict in words, as ``wyrd journal verify`` gives it, with the rule named.

    Args:
        path: The journal, as given.
        verdict: Its verdict.

    Returns:
        One or more lines.
    """
    if not verdict.intact:
        where = "line 1" if verdict.record == 0 else (
            f"record {verdict.record} (line {verdict.line})")
        return f"{path}: broken at {where}: {verdict.reason} [{verdict.rule}]\n"
    if verdict.complete:
        finished = "the run finished"
    elif verdict.in_doubt is not None:
        finished = f"the run stopped with event {verdict.in_doubt} in flight"
    elif verdict.durable:
        finished = "the run stopped before it finished, and can be resumed"
    else:
        finished = "the recording stops before the run finished"
    plural = "" if verdict.records == 1 else "s"
    interactions = "interaction" if verdict.events == 1 else "interactions"
    out = (f"{path}: intact — {verdict.records} record{plural}, {verdict.events} "
           f"{interactions}; {finished}\nhead {verdict.head}\n")
    if verdict.derived_from:
        out += f"derived from {verdict.derived_from}\n"
    if verdict.ledger:
        out += "a ledger: each payload by its hash; it does not replay\n"
    if verdict.key:
        payloads = "payload" if verdict.sealed == 1 else "payloads"
        out += (f"sealed: {verdict.sealed} {payloads} under the key `{verdict.key}`; not "
                "opened: this checks a sealed payload's form, and takes no key\n")
    if verdict.shredded:
        out += "a tombstone says the key was destroyed\n"
    return out


def main(argv: Sequence[str] | None = None) -> int:
    """Checks journals named on the command line: ``verify FILE... [--json]``.

    Args:
        argv: The arguments; ``sys.argv[1:]`` when omitted.

    Returns:
        0 when every journal is intact, 1 when one is broken.
    """
    parser = argparse.ArgumentParser(
        prog="python -m weft.journal",
        description="Check Weft journals and ledgers with nothing but the standard library.")
    commands = parser.add_subparsers(dest="command", required=True)
    check = commands.add_parser("verify", help="check each file's chain and records")
    check.add_argument("files", nargs="+", metavar="FILE")
    check.add_argument("--json", action="store_true", help="one JSON object a line")
    args = parser.parse_args(argv)
    # UTF-8 whatever the console's code page, as `wyrd` writes it.
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8")
    broken = False
    for path in args.files:
        verdict = verify_file(path)
        broken = broken or not verdict.intact
        if args.json:
            sys.stdout.write(json.dumps(_as_json(path, verdict)) + "\n")
        else:
            sys.stdout.write(_as_text(path, verdict))
    return 1 if broken else 0


if __name__ == "__main__":
    sys.exit(main())
