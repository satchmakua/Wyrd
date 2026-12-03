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
cited evidence again (``wyrd journal verify --evidence`` does that).
"""

import argparse
import io
import json
import math
import re
import sys
from collections.abc import Sequence
from dataclasses import asdict, dataclass
from typing import Any

from weft import blake3

__all__ = ["MAGIC", "RULES", "KINDS", "FIELDS", "OPS", "REFERENCES", "Verdict", "verify",
           "verify_file", "main"]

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
    "after-end": "a record comes after the end",
    "before-header": "an event, an intent, a resumption, or an end comes before the header",
    "second-header": "a header comes after the header",
    "ledger-blob": "a ledger holds a blob, or a ledger's header comes after one",
    "blob-hash": "a blob's text does not hash to its hash",
    "missing-blob": "a record refers to a blob no record before it holds",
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
}

#: The kinds of record.
KINDS = ("blob", "run", "event", "intent", "resumed", "end")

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
}

#: Every operation an event may name.
OPS = ("fs.resolve", "fs.read", "fs.write", "fs.list", "fs.exists", "http", "model", "env",
       "clock", "sleep", "tool", "cite", "declassify")

#: Where an event of each operation refers to blobs: ``args.<name>``, ``ok``, or
#: ``ok.<name>``. A reference is a string; a null is none.
REFERENCES: dict[str, tuple[str, ...]] = {
    "fs.read": ("ok",),
    "fs.write": ("args.text",),
    "http": ("args.headers", "args.body", "ok.headers", "ok.body"),
    "model": ("args.system", "args.prompt", "ok.text"),
    "env": ("ok",),
    "tool": ("args.args", "ok"),
    "declassify": ("args.value",),
}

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


def _references(event: _Object) -> list[str]:
    """The blobs an event refers to, by the ``REFERENCES`` table.

    Args:
        event: The event.

    Returns:
        Each blob's hash.
    """
    found = []
    for place in REFERENCES.get(event["op"], ()):
        root, _, name = place.partition(".")
        value = event["args"] if root == "args" else _get(event["result"], "ok")
        if name:
            value = _get(value, name)
        if type(value) is str:
            found.append(value)
    return found


# Each kind that comes after the header, as a message names it.
_NOUNS = {"event": "an event", "intent": "an intent", "resumed": "a resumption",
          "end": "the end of a run"}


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

    @property
    def durable(self) -> bool:
        """Whether the header, read already, says the run was durable."""
        return self.header is not None and self.header.get("durable") is True

    @property
    def ledger(self) -> bool:
        """Whether the header, read already, says the file is a ledger."""
        return self.header is not None and self.header.get("ledger") is True

    def refers(self, hashes: Sequence[str]) -> None:
        """Checks each hash names a blob already read; none, in a ledger.

        Args:
            hashes: The references.

        Raises:
            _Broken: One names no blob read.
        """
        if self.ledger:
            return
        for name in hashes:
            if name not in self.blobs:
                raise _Broken("missing-blob",
                              f"refers to blob {name[:8]}, which no record before it holds")

    def add(self, number: int, record: _Object) -> None:
        """Takes the next record.

        Args:
            number: Its number, from 1.
            record: The record.

        Raises:
            _Broken: It breaks a rule.
        """
        if self.ended:
            raise _Broken("after-end", "comes after the end of the run")
        kind = record["kind"]
        if kind == "blob":
            self.blob(record)
        elif kind == "run":
            self.run(record)
        elif self.header is None:
            raise _Broken("before-header", f"is {_NOUNS[kind]} before the header")
        elif kind == "event":
            self.event(record)
        elif kind == "intent":
            self.intent(record)
        elif kind == "resumed":
            self.resumed(record)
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
        self.refers([record["output"]])
        self.ended = True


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
        "in_doubt", "resumptions")}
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
