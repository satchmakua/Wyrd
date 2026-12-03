"""The second verifier, held to the format's specification and its conformance corpus.

`weft.journal` reads a journal with the standard library alone, BLAKE3 included. These
tests hold it to every verdict in `conformance/journal/`, its tables to the specification's
(`docs/spec/journal.md`), and its hash to BLAKE3's known answers. `wyrd journal verify` is
held to the same corpus, and to this verifier on the published journals, by
`crates/wyrd-cli/tests/conformance.rs`.

The verifier takes no key and opens nothing sealed. The last tests here do: they open every
sealed payload of the corpus under its published key, with ChaCha20-Poly1305 written out
below from RFC 8439 and the names and keys derived as the specification's section 18 says.
So that section is enough to read a sealed journal, for whoever holds its key.
"""

import base64
import json
import os
import struct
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
            "derived_from": verdict.derived_from, "key": verdict.key, "sealed": verdict.sealed,
            "shredded": verdict.shredded, "head": verdict.head}


# --- ChaCha20-Poly1305, from RFC 8439, for the tests that open what the corpus seals ---

_M32 = 0xFFFFFFFF


def _quarter(s, a, b, c, d):
    """RFC 8439 section 2.1: the quarter round, on four words of the state."""
    s[a] = (s[a] + s[b]) & _M32
    s[d] ^= s[a]
    s[d] = (s[d] << 16 | s[d] >> 16) & _M32
    s[c] = (s[c] + s[d]) & _M32
    s[b] ^= s[c]
    s[b] = (s[b] << 12 | s[b] >> 20) & _M32
    s[a] = (s[a] + s[b]) & _M32
    s[d] ^= s[a]
    s[d] = (s[d] << 8 | s[d] >> 24) & _M32
    s[c] = (s[c] + s[d]) & _M32
    s[b] ^= s[c]
    s[b] = (s[b] << 7 | s[b] >> 25) & _M32


def chacha20_block(key, counter, nonce):
    """RFC 8439 section 2.3: one 64-byte block of the key stream."""
    state = [*struct.unpack("<4I", b"expand 32-byte k"), *struct.unpack("<8I", key), counter,
             *struct.unpack("<3I", nonce)]
    work = list(state)
    for _ in range(10):
        _quarter(work, 0, 4, 8, 12)
        _quarter(work, 1, 5, 9, 13)
        _quarter(work, 2, 6, 10, 14)
        _quarter(work, 3, 7, 11, 15)
        _quarter(work, 0, 5, 10, 15)
        _quarter(work, 1, 6, 11, 12)
        _quarter(work, 2, 7, 8, 13)
        _quarter(work, 3, 4, 9, 14)
    return struct.pack("<16I", *((w + s) & _M32 for w, s in zip(work, state)))


def poly1305(key, message):
    """RFC 8439 section 2.5: the one-time authenticator's 16-byte tag."""
    r = int.from_bytes(key[:16], "little") & 0x0FFFFFFC0FFFFFFC0FFFFFFC0FFFFFFF
    s = int.from_bytes(key[16:], "little")
    acc = 0
    for at in range(0, len(message), 16):
        acc = (acc + int.from_bytes(message[at:at + 16] + b"\x01", "little")) * r % (2**130 - 5)
    return ((acc + s) % 2**128).to_bytes(16, "little")


def aead_open(key, nonce, sealed, aad=b""):
    """RFC 8439 section 2.8: the text of a ciphertext and its tag, or None if the tag fails."""
    ciphertext, tag = sealed[:-16], sealed[-16:]

    def padded(data):
        return data + b"\0" * (-len(data) % 16)

    authenticated = padded(aad) + padded(ciphertext) + struct.pack("<QQ", len(aad),
                                                                   len(ciphertext))
    if poly1305(chacha20_block(key, 0, nonce)[:32], authenticated) != tag:
        return None
    stream = b"".join(chacha20_block(key, 1 + at // 64, nonce)
                      for at in range(0, len(ciphertext), 64))
    return bytes(a ^ b for a, b in zip(ciphertext, stream))


class Sealer:
    """A key, as section 18 of the specification derives everything from it."""

    def __init__(self, key):
        self.id = blake3.derive_key("wyrd.journal.v0 key id", key)[:16].hex()
        self.naming = blake3.derive_key("wyrd.journal.v0 payload name", key)
        self.sealing = blake3.derive_key("wyrd.journal.v0 payload seal", key)

    def name(self, text):
        """The keyed name of a payload's text."""
        return "keyed:" + blake3.keyed_digest(self.naming, text.encode("utf-8")).hex()

    def open(self, name, sealed):
        """The text a sealed record holds under `name`, or None if it is not that."""
        nonce = bytes.fromhex(name.removeprefix("keyed:"))[:12]
        opened = aead_open(self.sealing, nonce, base64.b64decode(sealed, validate=True))
        if opened is None:
            return None
        try:
            text = opened.decode("utf-8")
        except UnicodeDecodeError:
            return None
        return text if self.name(text) == name else None


def records_of(path):
    """A journal's records, as parsed JSON, in order."""
    with open(path, encoding="utf-8", newline="") as handle:
        lines = handle.read().split("\n")[1:]
    return [json.loads(line.partition(" ")[2]) for line in lines if line]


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
        seals = {ticked(row[0])[0]: (tuple(ticked(row[1])), tuple(ticked(row[2])))
                 for row in table(self.spec, "seals")}
        self.assertEqual(seals, journal.SEALS)
        # Every reference is sealed with what an event sent or with what it was answered.
        self.assertEqual({op: tuple(sorted(sent + answered)) for op, (sent, answered)
                          in journal.SEALS.items()},
                         {op: tuple(sorted(places)) for op, places in journal.REFERENCES.items()})
        rules = [ticked(row[0])[0] for row in table(self.spec, "rules")]
        self.assertEqual(rules, list(journal.RULES))


class SealingTest(unittest.TestCase):
    def setUp(self):
        with open(os.path.join(CORPUS, "seal.json"), encoding="utf-8") as handle:
            self.answers = json.load(handle)
        self.key = bytes.fromhex(self.answers["key"])
        self.sealer = Sealer(self.key)

    def test_the_cipher_written_here_is_rfc_8439_s(self):
        # Section 2.3.2: the block function's test vector.
        block = chacha20_block(bytes(range(32)), 1, bytes.fromhex("000000090000004a00000000"))
        self.assertEqual(block[:16].hex(), "10f1e7e4d13b5915500fdd1fa32071c4")
        # Section 2.5.2: the authenticator's.
        key = bytes.fromhex("85d6be7857556d337f4452fe42d506a8"
                            "0103808afb0db2fd4abff6af4149f51b")
        self.assertEqual(poly1305(key, b"Cryptographic Forum Research Group").hex(),
                         "a8061dc1305136c6c22b8baf0c0127a9")

    def test_blake3_s_keyed_modes_give_the_corpus_s_known_answers(self):
        # Each value derived from the key, under its context string.
        self.assertEqual([each["name"] for each in self.answers["derived"]],
                         ["id", "name", "seal"])
        for each in self.answers["derived"]:
            self.assertEqual(blake3.derive_key(each["context"], self.key).hex(), each["bytes"])
        self.assertEqual(self.sealer.id, self.answers["id"])
        self.assertEqual(self.answers["key_file"], f"wyrd.key.v0 {self.key.hex()}\n")
        # The keyed hash, past one block and past one chunk.
        self.assertEqual(len(self.answers["keyed"]), 9)
        for each in self.answers["keyed"]:
            data = bytes(i % 251 for i in range(each["length"]))
            self.assertEqual(blake3.keyed_digest(self.sealer.naming, data).hex(), each["hash"],
                             each["length"])
        # A keyed hash is not the hash anyone can compute, nor another key's.
        self.assertNotEqual(blake3.keyed_digest(self.sealer.naming, b"").hex(),
                            blake3.hexdigest(b""))
        self.assertNotEqual(blake3.keyed_digest(self.sealer.naming, b""),
                            blake3.keyed_digest(self.sealer.sealing, b""))
        with self.assertRaises(ValueError):
            blake3.keyed_digest(b"short", b"")

    def test_a_payload_is_named_and_opened_as_the_specification_says(self):
        self.assertEqual(len(self.answers["payloads"]), 5)
        for each in self.answers["payloads"]:
            self.assertEqual(self.sealer.name(each["text"]), each["name"])
            self.assertEqual(self.sealer.open(each["name"], each["sealed"]), each["text"])
        # Under another payload's name, or another key, it does not open.
        first, second = self.answers["payloads"][:2]
        self.assertIsNone(self.sealer.open(first["name"], second["sealed"]))
        self.assertIsNone(Sealer(bytes(32)).open(first["name"], first["sealed"]))

    def test_every_sealed_payload_of_the_corpus_opens_under_its_key(self):
        with open(os.path.join(CORPUS, "verdicts.json"), encoding="utf-8") as handle:
            cases = json.load(handle)["cases"]
        sealed = [case["file"] for case in cases
                  if case["verdict"]["intact"] and case["verdict"]["key"] is not None]
        self.assertEqual(len(sealed), 10)
        opened, secrets, listings = 0, 0, 0
        for file in sealed:
            self.assertEqual(journal.verify_file(os.path.join(CORPUS, file)).key, self.sealer.id)
            records = records_of(os.path.join(CORPUS, file))
            held = {record["hash"]: record for record in records if record["kind"] == "sealed"}
            texts = {name: self.sealer.open(name, record["text"])
                     for name, record in held.items()}
            if file == "sealed-rewritten.wyj":
                # Intact to a verdict, which takes no key. With the key, one payload is
                # found not to be what its name says.
                self.assertEqual(list(texts.values()).count(None), 1)
                continue
            self.assertNotIn(None, texts.values(), file)
            opened += len(texts)
            secrets += sum(1 for record in held.values() if record.get("secret"))
            # A ledger holds no payload; a journal holds every one it names.
            self.assertEqual(len(held) == 0, file.endswith(".wyl"), file)
            for record in records:
                if held and record["kind"] == "event" and record["op"] == "fs.list":
                    # A listing that carried a label is a payload: its names, as JSON.
                    self.assertEqual(json.loads(texts[record["result"]["ok"]]),
                                     ["1.txt", "2.txt"])
                    listings += 1
        self.assertEqual((opened, listings), (65, 3))
        self.assertGreater(secrets, 0)
        # What a sealed journal holds of a labeled read is nowhere in its bytes.
        with open(os.path.join(CORPUS, "sealed.wyj"), "rb") as handle:
            self.assertNotIn(b"crash on start", handle.read())
        with open(os.path.join(CORPUS, "every-operation.wyj"), "rb") as handle:
            self.assertIn(b"crash on start", handle.read())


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

    def test_it_says_what_a_journal_seals_and_that_it_opens_none_of_it(self):
        sealed = os.path.join(CORPUS, "sealed.wyj")
        gone = os.path.join(CORPUS, "shredded.wyj")
        plain = os.path.join(CORPUS, "base.wyj")
        done = self.run_verify("--json", sealed, gone, plain)
        self.assertEqual(done.returncode, 0, done.stderr)
        first, second, third = (json.loads(line) for line in done.stdout.splitlines())
        self.assertEqual(len(first["key"]), 32)
        self.assertEqual((first["sealed"], first["shredded"]), (15, False))
        self.assertEqual((second["key"], second["sealed"], second["shredded"]),
                         (first["key"], 15, True))
        self.assertEqual(second["records"], first["records"] + 1)
        self.assertEqual((third["key"], third["sealed"], third["shredded"]), (None, 0, False))
        done = self.run_verify(sealed, gone)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stdout.count("not opened"), 2)
        self.assertEqual(done.stdout.count("a tombstone says the key was destroyed"), 1)
        done = self.run_verify(os.path.join(CORPUS, "unsealed-answer.wyj"))
        self.assertEqual(done.returncode, 1)
        self.assertIn("[unsealed]", done.stdout)
        with tempfile.TemporaryDirectory() as scratch:
            empty = os.path.join(scratch, "empty.wyj")
            open(empty, "wb").close()
            done = self.run_verify(empty)
            self.assertEqual(done.returncode, 1)
            self.assertIn("line 1", done.stdout)


if __name__ == "__main__":
    unittest.main()
