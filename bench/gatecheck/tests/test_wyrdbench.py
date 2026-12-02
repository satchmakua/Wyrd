"""The WyrdBench target's own tests (M31.7), against a real `wyrd` (WYRD, or `wyrd` on PATH).

Most hold the trial loop to G1's with a scripted model, so they need no key and no network.
The last replays the recorded live run with gatecheck and Kinescope, offline and with no key,
and needs both installed (`pip install "gatecheck[record]"`); without them it is skipped.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))
import make_suites  # noqa: E402
import tally  # noqa: E402
import wyrdbench  # noqa: E402

#: The recorded live run, and the report it made.
RECORDING = HERE / "runs" / "wyrdbench-1.zip"
REPORT = HERE / "results" / "wyrdbench-1.json"


def fenced(program):
    """A reply holding `program`, which ends with a newline, as G1 reads one: the block is
    everything between the fences."""
    return f"Here is the program.\n\n```wyrd\n{program}```\n"


def scripted(*replies, output=900, cut_off=False):
    """A model that answers with `replies` in turn, reporting `output` tokens each time, and
    keeps every conversation it was given."""
    asked = []

    def ask(messages):
        asked.append([dict(message) for message in messages])
        reply = replies[min(len(asked), len(replies)) - 1]
        return reply, {"input": 1000, "output": output, "cut_off": cut_off}

    ask.asked = asked
    return ask


class TrialTest(unittest.TestCase):
    def setUp(self):
        self.task = wyrdbench.tasks()["sum-of-squares"]

    def test_the_twelve_authoring_tasks_are_there(self):
        self.assertEqual(len(wyrdbench.tasks()), 12)

    def test_a_model_that_writes_the_reference_converges_in_round_one(self):
        ask = scripted(fenced(self.task["reference"]))
        trial = wyrdbench.run_trial("claude_opus_5_5", self.task, "cold", ask)
        self.assertEqual(trial["status"], "converged")
        self.assertEqual((trial["rounds"], trial["attempts"], trial["requests"]), (1, 1, 1))
        self.assertEqual(trial["program"], self.task["reference"])
        # 1000 tokens in at $4 a million, 900 out at $20.
        self.assertAlmostEqual(trial["cost_usd"], 0.004 + 0.018)
        system, prompt = ask.asked[0][0]["content"], ask.asked[0][1]["content"]
        self.assertTrue(system.startswith("You are writing programs in Wyrd"))
        self.assertNotIn("A short reference to Wyrd", system, "cold: no card")
        self.assertTrue(prompt.startswith("Fill in every hole (`= ???`) in this Wyrd module so that "))
        self.assertIn(self.task["spec"], prompt)

    def test_with_the_card_the_system_prompt_carries_it(self):
        ask = scripted(fenced(self.task["reference"]))
        wyrdbench.run_trial("gemini_3_8_flash", self.task, "card", ask)
        system = ask.asked[0][0]["content"]
        self.assertIn("A short reference to Wyrd:\n\n" + wyrdbench.card(), system)

    def test_what_is_still_wrong_goes_back_as_g1_says_it_and_five_rounds_end_it(self):
        ask = scripted(fenced(self.task["source"]))
        trial = wyrdbench.run_trial("qwen2_5_1_5b", self.task, "cold", ask)
        self.assertEqual(trial["status"], "exhausted")
        self.assertEqual((trial["rounds"], trial["attempts"]), (0, 5))
        self.assertEqual(trial["note"], "It still has 1 hole(s) (`???`) to fill.")
        follow_up = ask.asked[1][-1]["content"]
        self.assertEqual(follow_up, "That does not do what was asked yet.\n\n"
                         "It still has 1 hole(s) (`???`) to fill.\n\n"
                         "Reply with the complete corrected program.")
        # The model's own reply is in the conversation it is asked again with.
        self.assertEqual(ask.asked[1][-2], {"role": "assistant", "content": fenced(self.task["source"])})
        self.assertEqual(trial["cost_usd"], 0.0, "a local model costs nothing")

    def test_a_wrong_answer_is_told_what_main_returned(self):
        wrong = self.task["reference"].replace("total += i * i", "total += i")
        trial = wyrdbench.run_trial("qwen2_5_1_5b", self.task, "cold", scripted(fenced(wrong)))
        self.assertEqual(trial["note"], "Running `main` returned `55`, which is not what the "
                                        "specification asks for.")

    def test_a_reply_with_no_program_is_told_so(self):
        trial = wyrdbench.run_trial("qwen2_5_1_5b", self.task, "cold", scripted("I would loop."))
        self.assertEqual(trial["note"], "Your reply had no fenced code block beginning with ```wyrd.")
        cut = wyrdbench.run_trial("qwen2_5_1_5b", self.task, "cold",
                                  scripted("I would", cut_off=True))
        self.assertTrue(cut["note"].startswith("Your reply reached the output limit"))
        self.assertEqual(cut["truncated"], 5)

    def test_no_request_starts_that_could_pass_the_budget(self):
        # A run that has nearly spent Claude's budget: the next request's worst case (8000
        # output tokens at $20 a million, $0.16) does not fit.
        budget = wyrdbench.MODELS["claude_opus_5_5"]["budget"]
        ask = scripted(fenced(self.task["reference"]))
        trial = wyrdbench.run_trial("claude_opus_5_5", self.task, "cold", ask, spent=budget - 0.1)
        self.assertEqual((trial["status"], trial["stop"], trial["attempts"]), ("not_run", "budget", 0))
        self.assertEqual(ask.asked, [], "the model was not asked")

    def test_a_model_that_cannot_be_reached_ends_the_trial(self):
        def ask(messages):
            raise ConnectionError("refused")

        trial = wyrdbench.run_trial("gemini_3_8_flash", self.task, "cold", ask)
        self.assertEqual((trial["status"], trial["note"]), ("error", "ConnectionError: refused"))


class UsageTest(unittest.TestCase):
    def test_each_providers_usage_is_read_thinking_included(self):
        claude = wyrdbench.usage_of("https://api.anthropic.com/v1/messages", {
            "stop_reason": "max_tokens",
            "usage": {"input_tokens": 10, "cache_read_input_tokens": 5, "output_tokens": 7}})
        self.assertEqual(claude, {"input": 15, "output": 7, "cut_off": True})
        gemini = wyrdbench.usage_of(
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.8-flash:generateContent",
            {"candidates": [{"finishReason": "STOP"}],
             "usageMetadata": {"promptTokenCount": 20, "candidatesTokenCount": 30,
                               "thoughtsTokenCount": 400}})
        self.assertEqual(gemini, {"input": 20, "output": 430, "cut_off": False})
        local = wyrdbench.usage_of("http://localhost:11434/api/chat",
                                   {"prompt_eval_count": 3, "eval_count": 4, "done_reason": "length"})
        self.assertEqual(local, {"input": 3, "output": 4, "cut_off": True})
        openai = wyrdbench.usage_of("https://api.openai.com/v1/chat/completions", {
            "choices": [{"finish_reason": "stop"}],
            "usage": {"prompt_tokens": 12, "completion_tokens": 900,
                      "completion_tokens_details": {"reasoning_tokens": 700}}})
        self.assertEqual(openai, {"input": 12, "output": 900, "cut_off": False})
        self.assertIsNone(wyrdbench.usage_of("https://example.com/other", {"ok": True}))

    def test_each_row_is_a_target(self):
        self.assertTrue(callable(wyrdbench.claude_opus_5_5))
        with self.assertRaises(AttributeError):
            wyrdbench.not_a_model  # noqa: B018


class GraderTest(unittest.TestCase):
    def grade(self, task, trial):
        with tempfile.TemporaryDirectory() as place:
            path = Path(place, "trial.json")
            path.write_text(json.dumps(trial), encoding="utf-8")
            done = subprocess.run([sys.executable, "-I", str(HERE / "grade.py"), "--task", task,
                                   str(path)], capture_output=True, text=True, encoding="utf-8")
        return done.returncode, done.stdout

    def test_the_grader_passes_a_program_that_converges_and_only_that(self):
        task = wyrdbench.tasks()["collatz"]
        code, said = self.grade("collatz", {"task": "collatz", "program": task["reference"]})
        self.assertEqual(code, 0, said)
        self.assertIn("converged: main returns [6, 3, 10, 5, 16, 8, 4, 2, 1]", said)
        code, said = self.grade("collatz", {"task": "collatz", "program": task["source"]})
        self.assertEqual(code, 1)
        self.assertIn("hole", said)
        code, said = self.grade("collatz", {"task": "fizzbuzz", "program": task["reference"]})
        self.assertEqual(code, 1, "a trial of another task")
        code, said = self.grade("collatz", {"task": "collatz", "status": "error", "program": ""})
        self.assertEqual(code, 1)


class SuiteTest(unittest.TestCase):
    def test_the_suites_are_what_make_suites_writes(self):
        for name, text in make_suites.suites().items():
            self.assertEqual((HERE / "suites" / name).read_bytes().decode("utf-8"), text, name)


class TallyTest(unittest.TestCase):
    def test_a_trial_its_grader_disagrees_with_is_refused(self):
        trial = {"task": "collatz", "model": "ollama:qwen2.5:1.5b-instruct", "condition": "cold",
                 "status": "converged", "rounds": 1, "requests": 1, "cost_usd": 0.0}
        report = {"results": [{"task_id": "collatz", "model": "python:wyrdbench:qwen2_5_1_5b",
                               "output": json.dumps(trial), "grades": [{"passed": False}]}]}
        with self.assertRaises(ValueError):
            tally.table(report)

    @unittest.skipUnless(REPORT.is_file(), "needs the recorded run's report")
    def test_the_readme_holds_the_runs_table(self):
        readme = (HERE / "README.md").read_text(encoding="utf-8")
        self.assertIn(tally.table(json.loads(REPORT.read_text(encoding="utf-8"))), readme)


def gatecheck_installed():
    try:
        import gatecheck  # noqa: F401
        import kinescope  # noqa: F401
    except ImportError:
        return False
    return True


@unittest.skipUnless(gatecheck_installed() and RECORDING.is_file(),
                     "needs gatecheck[record] and the recorded run")
class ReplayTest(unittest.TestCase):
    def test_the_recorded_run_replays_offline_to_the_same_results(self):
        out = Path(tempfile.mkdtemp(prefix="wyrdbench-replay-"))
        try:
            environ = {name: value for name, value in os.environ.items()
                       if not name.endswith("_API_KEY")}
            done = subprocess.run(
                [sys.executable, "-c",
                 "import sys; from gatecheck.cli import main; sys.exit(main(sys.argv[1:]))",
                 "run", "--suites", "suites", "--config", "gatecheck.config.yaml",
                 "--replay", str(RECORDING), "--out", str(out)],
                cwd=HERE, env=environ, capture_output=True, text=True, encoding="utf-8")
            self.assertEqual(done.returncode, 0, done.stdout[-2000:] + done.stderr[-2000:])
            self.assertIn("replayed with 0 divergences", done.stdout)
            replayed = json.loads(next(out.glob("run-*.json")).read_text(encoding="utf-8"))
        finally:
            shutil.rmtree(out, ignore_errors=True)
        recorded = json.loads(REPORT.read_text(encoding="utf-8"))

        def outcomes(report):
            return [(r["suite"], r["model"], r["task_id"], r.get("output"),
                     [g["passed"] for g in r["grades"]], r.get("error"))
                    for r in report["results"]]

        self.assertEqual(outcomes(replayed), outcomes(recorded))


if __name__ == "__main__":
    unittest.main()
