"""The second verifier, held to the format's specification and its conformance corpus.

`weft.journal` reads a journal with the standard library alone, BLAKE3 included. These
tests hold it to every verdict in `conformance/journal/`, its tables to the specification's
(`docs/spec/journal.md`), and its hash to BLAKE3's known answers. `wyrd journal verify` is
held to the same corpus, and to this verifier on the published journals, by
`crates/wyrd-cli/tests/conformance.rs`.
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from weft import blake3, journal  # noqa: E402

REPO = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", ".."))
CORPUS = os.path.join(REPO, "conformance", "journal")
SPEC = os.path.join(REPO, "docs", "spec", "journal.md")


def table(spec, name):
    """The rows of the specification's table `name`, each a list of cells."""
    lines = spec.splitlines()
    start = lines.index(f"<!-- table: {name} -->") + 1
    rows = []
    for line in lines[start:]:
        if not line.startswith("|"):
            break
        rows.append([cell.strip() for cell in line.strip().strip("|").split("|")])
    return rows[2:]


def ticked(cell):
    """The names in backticks in a cell."""
    return cell.split("`")[1::2]


def verdict_of(verdict):
    """A verdict as the corpus writes one."""
    if not verdict.intact:
        return {"intact": False, "record": verdict.record, "rule": verdict.rule}
    return {"intact": True, "records": verdict.records, "events": verdict.events,
            "complete": verdict.complete, "durable": verdict.durable, "ledger": verdict.ledger,
            "in_doubt": verdict.in_doubt, "resumptions": verdict.resumptions,
            "derived_from": verdict.derived_from, "head": verdict.head}


class Blake3Test(unittest.TestCase):
    def test_it_gives_blake3_s_known_answers(self):
        with open(os.path.join(CORPUS, "blake3.json"), encoding="utf-8") as handle:
            answers = json.load(handle)["cases"]
        self.assertEqual(len(answers), 25)
        for answer in answers:
            data = bytes(i % 251 for i in range(answer["length"]))
            self.assertEqual(blake3.hexdigest(data), answer["hash"], answer["length"])
        self.assertEqual(blake3.hexdigest(b"abc"),
                         "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85")
        # The link before a journal's first record (§3).
        self.assertEqual(blake3.hexdigest(journal.MAGIC.encode()),
                         "658d2cb10cafd24d35033c8f5fc28fd89d74ba1c9fee14b67d6b02c3532e0954")


class CorpusTest(unittest.TestCase):
    def test_every_verdict_in_the_corpus(self):
        with open(os.path.join(CORPUS, "verdicts.json"), encoding="utf-8") as handle:
            cases = json.load(handle)["cases"]
        files = sorted(name for name in os.listdir(CORPUS) if name.endswith((".wyj", ".wyl")))
        self.assertEqual(sorted(case["file"] for case in cases), files)
        for case in cases:
            found = verdict_of(journal.verify_file(os.path.join(CORPUS, case["file"])))
            self.assertEqual(found, case["verdict"], case["file"])
        # Every rule is broken by a case, and some cases are intact.
        broken = {case["verdict"].get("rule") for case in cases}
        self.assertEqual(broken - {None}, set(journal.RULES))
        self.assertIn(None, broken)

    def test_a_journal_is_checked_from_its_bytes_alone(self):
        with open(os.path.join(CORPUS, "base.wyj"), "rb") as handle:
            data = handle.read()
        self.assertTrue(journal.verify(data).intact)
        # One byte changed, anywhere in a record, breaks that record's link.
        lines = data.split(b"\n")
        at = len(lines[0]) + 1 + len(lines[1]) + 1 + 70  # line 3, inside its payload
        changed = data[:at] + bytes([data[at] ^ 1]) + data[at + 1:]
        verdict = journal.verify(changed)
        self.assertEqual((verdict.intact, verdict.record, verdict.rule), (False, 2, "link"))
        self.assertEqual(verdict.line, 3)


class SpecificationTest(unittest.TestCase):
    def setUp(self):
        with open(SPEC, encoding="utf-8") as handle:
            self.spec = handle.read()

    def test_its_tables_are_the_specification_s(self):
        kinds = [ticked(row[0])[0] for row in table(self.spec, "kinds")]
        self.assertEqual(tuple(kinds), journal.KINDS)
        named = [line.removeprefix("<!-- table: fields ").removesuffix(" -->")
                 for line in self.spec.splitlines() if line.startswith("<!-- table: fields ")]
        self.assertEqual(named, list(journal.FIELDS))
        for name in named:
            fields = {ticked(row[0])[0]: (ticked(row[1])[0], row[2])
                      for row in table(self.spec, f"fields {name}")}
            self.assertEqual(fields, journal.FIELDS[name], name)
        ops = [ticked(row[0])[0] for row in table(self.spec, "ops")]
        self.assertEqual(tuple(ops), journal.OPS)
        references = {ticked(row[0])[0]: tuple(ticked(row[1]))
                      for row in table(self.spec, "references")}
        self.assertEqual(references, journal.REFERENCES)
        rules = [ticked(row[0])[0] for row in table(self.spec, "rules")]
        self.assertEqual(rules, list(journal.RULES))


class ShellTest(unittest.TestCase):
    def run_verify(self, *args):
        return subprocess.run(
            [sys.executable, "-m", "weft.journal", "verify", *args], capture_output=True,
            text=True, encoding="utf-8",
            cwd=os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

    def test_it_says_intact_or_where_and_how_a_journal_is_broken(self):
        intact = os.path.join(CORPUS, "durable-in-doubt.wyj")
        broken = os.path.join(CORPUS, "act-without-intent.wyj")
        done = self.run_verify("--json", intact, broken)
        self.assertEqual(done.returncode, 1, done.stderr)
        first, second = (json.loads(line) for line in done.stdout.splitlines())
        self.assertEqual(first["schema"], "weft.journal.verify.v0")
        self.assertTrue(first["ok"])
        self.assertEqual((first["in_doubt"], first["complete"], first["broken"]), (2, False, None))
        self.assertFalse(second["ok"])
        self.assertEqual(second["broken"]["rule"], "no-intent")
        self.assertEqual(second["broken"]["line"], second["broken"]["record"] + 1)
        done = self.run_verify(intact)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("intact", done.stdout)
        self.assertIn("in flight", done.stdout)
        done = self.run_verify(broken)
        self.assertIn("[no-intent]", done.stdout)
        with tempfile.TemporaryDirectory() as scratch:
            empty = os.path.join(scratch, "empty.wyj")
            open(empty, "wb").close()
            done = self.run_verify(empty)
            self.assertEqual(done.returncode, 1)
            self.assertIn("line 1", done.stdout)


if __name__ == "__main__":
    unittest.main()
