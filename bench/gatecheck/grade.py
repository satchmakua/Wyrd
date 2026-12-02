"""gatecheck's `command` grader for WyrdBench (M31.7, ADR-0039).

It passes a task when the last program the model wrote converges by G1's rule: it checks,
fills every hole, keeps every definition, and `main` returns what the task expects in a
world that grants nothing. The program is judged again here, by judge.wy, apart from what
the trial concluded.

Usage: python -I grade.py --task <name> <trial.json>

It exits 0 when the program converges, and otherwise 1 with what is still wrong.
"""

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import wyrdbench  # noqa: E402


def main() -> int:
    """Grade the trial the command line names.

    Returns:
        0 when its program converges, and 1 otherwise.
    """
    parser = argparse.ArgumentParser(description="Grade one WyrdBench trial as G1 would.")
    parser.add_argument("--task", required=True)
    parser.add_argument("trial")
    args = parser.parse_args()
    trial = json.loads(Path(args.trial).read_text(encoding="utf-8"))
    task = wyrdbench.tasks()[args.task]
    if trial.get("task") != args.task:
        print(f"the trial is of `{trial.get('task')}`, not `{args.task}`")
        return 1
    if not trial.get("program"):
        print(f"no program: the trial ended `{trial.get('status')}` ({trial.get('note')})")
        return 1
    judged = wyrdbench.judge({"what": "grade", "task": task, "program": trial["program"]})
    if judged["feedback"]:
        print(briefly(judged["feedback"][0]))
        return 1
    print(f"converged: main returns {task['expected']}")
    return 0


def briefly(found: str) -> str:
    """Say what is still wrong in one short line.

    gatecheck shows the last 300 characters of what a grader says, so the compiler's
    diagnostics are named by code and message.

    Args:
        found: One thing the judge found still wrong.

    Returns:
        It, in at most 280 characters.
    """
    head, _, rest = found.partition("```json\n")
    if rest:
        try:
            listed = json.loads(rest.rpartition("```")[0])
            named = "; ".join(f"{d.get('code')} {d.get('message')}" for d in listed[:3])
            return f"{head.strip()} {named}"[:280]
        except ValueError:
            pass
    return " ".join(found.split())[:280]


if __name__ == "__main__":
    sys.exit(main())
