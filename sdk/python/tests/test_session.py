"""The Python SDK against a real `wyrd session`: the binary named by WYRD, or `wyrd`."""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import weft  # noqa: E402

# The repository's examples: a gatecheck report and a Kinescope bundle from one live run.
EXAMPLES = os.path.normpath(
    os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", "examples"))
EVIDENCE = os.path.join(EXAMPLES, "evidence")


class SessionTest(unittest.TestCase):
    def setUp(self):
        self.before = os.getcwd()
        self.dir = tempfile.mkdtemp(prefix="weft-")
        os.chdir(self.dir)
        os.makedirs("issues")
        for name, text in [("1.txt", "it crashes on start"), ("2.txt", "how do I log in?")]:
            with open(os.path.join("issues", name), "w", encoding="utf-8") as handle:
                handle.write(text)
        with open("secret.txt", "w", encoding="utf-8") as handle:
            handle.write("not for the agent")
        self.program = os.path.join(self.dir, "agent.py")
        with open(self.program, "w", encoding="utf-8") as handle:
            handle.write("print('an agent')\n")

    def tearDown(self):
        os.chdir(self.before)
        shutil.rmtree(self.dir, ignore_errors=True)

    def session(self, **kwargs):
        return weft.Session(program=self.program, **kwargs)

    def test_a_recorded_run_replays_with_no_tool_run_and_no_file_touched(self):
        labelled = []

        def run(session):
            @session.tool
            def label(text):
                labelled.append(text)
                return {"label": "bug" if "crash" in text else "question", "length": len(text)}

            names = session.list("issues")
            labels = [label(session.read(f"issues/{name}")) for name in names]
            session.write("out/labels.json", json.dumps(labels))
            return names, labels, session.now()

        with self.session(grants=["fs.read=issues", "fs.write=out"], principal="agent:test",
                          record="run.wyj") as recording:
            self.assertEqual(recording.mode, "record")
            self.assertEqual(recording.principal, "agent:test")
            recorded = run(recording)
        self.assertEqual(len(labelled), 2)
        self.assertEqual(recording.summary["mode"], "record")
        self.assertEqual(len(recording.summary["journal"]["head"]), 64)

        shutil.rmtree("issues")
        os.remove(os.path.join("out", "labels.json"))
        with self.session(replay="run.wyj") as replay:
            self.assertEqual(replay.mode, "replay")
            replayed = run(replay)
        self.assertEqual(replayed, recorded, "every answer comes from the record")
        self.assertEqual(len(labelled), 2, "a replay runs no tool")
        self.assertFalse(os.path.exists(os.path.join("out", "labels.json")), "a replay writes nothing")
        self.assertTrue(replay.summary["matched"])
        self.assertFalse(replay.summary["program_changed"])

    def test_the_ceiling_is_stated_to_the_process_and_in_its_journal(self):
        with self.session(grants=["fs.read=issues"], record="run.wyj") as session:
            self.assertIn("per call", session.ceiling["replay"])
            self.assertIn("per process", session.ceiling["capabilities"])
        shown = subprocess.run([os.environ.get("WYRD", "wyrd"), "journal", "show", "run.wyj"],
                               capture_output=True, text=True, encoding="utf-8")
        self.assertIn(weft.SDK, shown.stdout)
        self.assertIn("a process, not a Wyrd run", shown.stdout)

    def test_a_denial_is_not_an_ordinary_exception_and_ends_the_session(self):
        with self.session(grants=["fs.read=issues"]) as session:
            swallowed = False
            with self.assertRaises(weft.Denied) as denied:
                try:
                    session.read("secret.txt")
                except Exception:  # an ordinary handler does not see a denial
                    swallowed = True
            self.assertFalse(swallowed)
            self.assertTrue(denied.exception.grant.startswith("--grant fs.read="))
            with self.assertRaises(weft.Stopped):
                session.read("issues/1.txt")

    def test_a_failure_from_the_world_is_the_processs_to_handle(self):
        with self.session(grants=["fs.read=issues"]) as session:
            with self.assertRaises(weft.Failed):
                session.read("issues/missing.txt")
            self.assertEqual(session.read("issues/1.txt"), "it crashes on start")

    def test_a_replay_that_does_something_else_stops(self):
        with self.session(grants=["fs.read=issues"], record="run.wyj") as session:
            session.read("issues/1.txt")
        with self.session(replay="run.wyj") as replay:
            with self.assertRaises(weft.Stopped):
                replay.read("issues/2.txt")
        self.assertFalse(replay.summary["matched"])

    def test_a_tool_failure_is_recorded_and_raised_the_same_on_replay(self):
        def fail(session):
            @session.tool
            def parse(text):
                raise ValueError(f"not a number: {text}")

            with self.assertRaises(weft.Failed) as raised:
                parse("seven")
            return str(raised.exception)

        with self.session(record="run.wyj") as session:
            first = fail(session)
        with self.session(replay="run.wyj") as replay:
            second = fail(replay)
        self.assertEqual(first, second)
        self.assertIn("ValueError: not a number: seven", first)
        self.assertTrue(replay.summary["matched"])

    @unittest.skipUnless(os.path.isdir(EVIDENCE), "needs the repository's examples/evidence")
    def test_evidence_is_cited_by_hash_and_checked_with_the_standard_library(self):
        os.makedirs("evidence")
        for name in ("kinescope-run.zip", "gatecheck-run.json"):
            shutil.copy(os.path.join(EVIDENCE, name), os.path.join("evidence", name))

        def cite(session):
            return [session.cite("evidence/kinescope-run.zip", "kinescope.bundle"),
                    session.cite("evidence/gatecheck-run.json", "gatecheck.report")]

        with self.session(grants=["fs.read=evidence"], record="run.wyj",
                          ledger="run.wyl") as recording:
            cited = cite(recording)
            with self.assertRaises(weft.Denied):
                recording.cite("secret.txt", "a.secret")
        self.assertEqual(recording.summary["ledger"]["path"], "run.wyl")
        self.assertEqual([each.kind for each in cited], ["kinescope.bundle", "gatecheck.report"])
        # Each citation is held to the file's bytes with nothing but the standard library,
        # and so is the journal's record of it, read as JSON lines.
        for each in cited:
            with open(each.path, "rb") as handle:
                data = handle.read()
            self.assertEqual(each.size, len(data))
            self.assertEqual(each.sha256, hashlib.sha256(data).hexdigest())
        with open("run.wyj", encoding="utf-8") as handle:
            records = [json.loads(line[65:]) for line in handle.read().splitlines()[1:]]
        recorded = [record["result"]["ok"] for record in records if record.get("op") == "cite"]
        self.assertEqual([each["sha256"] for each in recorded], [each.sha256 for each in cited])

        # Replayed with the files gone, the record answers.
        shutil.rmtree("evidence")
        with self.session(replay="run.wyj") as replay:
            self.assertEqual(cite(replay), cited)
            with self.assertRaises(weft.Denied):
                replay.cite("secret.txt", "a.secret")
        self.assertTrue(replay.summary["matched"])

        # And `wyrd journal verify` finds them again in the repository's copy.
        verified = subprocess.run(
            [recording.wyrd, "journal", "verify", "run.wyj", "--evidence", EXAMPLES],
            capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(verified.returncode, 0, verified.stdout + verified.stderr)
        self.assertIn("2 citations — 2 match, 0 changed, 0 missing", verified.stdout)

    def test_a_session_that_cannot_start_says_why(self):
        with self.assertRaises(weft.WeftError) as raised:
            self.session(grants=["disk=everything"])
        self.assertIn("--grant", str(raised.exception))
        with self.assertRaises(weft.WeftError):
            weft.Session(replay="run.wyj", grants=["fs.read=issues"])


if __name__ == "__main__":
    unittest.main()
