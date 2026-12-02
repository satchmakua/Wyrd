"""Tally a WyrdBench run's report into its README table (M31.7, ADR-0039).

One row per model: how many tasks converged in round 1, within three rounds, and within five,
cold and with the card, as G1 reports them, then the requests made and what they cost. A task
counts within five only when gatecheck's `command` grader passed it, judging the last program
again; a test checks that the trials' own verdicts agree, and that the README holds the table.

Usage: python -I tally.py [results/wyrdbench-1.json]
"""

import json
import sys
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
REPORT = HERE / "results" / "wyrdbench-1.json"
PROVIDERS = {"anthropic": "Anthropic", "gemini": "Google", "openai": "OpenAI",
             "ollama": "Ollama (local)"}
HEAD = ("| Model | Provider | Cold: round 1 | Cold: within 3 | Cold: within 5 "
        "| Card: round 1 | Card: within 5 | Requests | Cost |\n"
        "|---|---|---|---|---|---|---|---|---|")


def trials(report: dict[str, Any]) -> list[dict[str, Any]]:
    """Read every trial in a gatecheck report.

    Args:
        report: The report gatecheck wrote (`run-*.json`).

    Returns:
        Each trial as the target returned it, with the grader's verdict added as `graded`.

    Raises:
        ValueError: If a task has no trial, or a trial disagrees with its grader.
    """
    found = []
    for result in report["results"]:
        if not result.get("output"):
            raise ValueError(f"{result['task_id']} on {result['model']}: no trial "
                             f"({result.get('error')})")
        trial = json.loads(result["output"])
        trial["graded"] = all(grade["passed"] for grade in result["grades"])
        if trial["graded"] != (trial["status"] == "converged"):
            raise ValueError(f"{trial['task']} on {trial['model']}: the trial says "
                             f"{trial['status']} and the grader {trial['graded']}")
        found.append(trial)
    return found


def table(report: dict[str, Any]) -> str:
    """Write the README's table for a report.

    Args:
        report: The report gatecheck wrote.

    Returns:
        The table, in Markdown.
    """
    rows = [HEAD]
    models: list[str] = []
    every = trials(report)
    for trial in every:
        if trial["model"] not in models:
            models.append(trial["model"])
    for model in models:
        mine = [t for t in every if t["model"] == model]

        def count(condition: str, within: int, of: list[dict[str, Any]] = mine) -> str:
            held = [t for t in of if t["condition"] == condition]
            met = [t for t in held if t["graded"] and t["rounds"] <= within]
            return f"{len(met)}/{len(held)}"

        provider, _, name = model.partition(":")
        cost = sum(t["cost_usd"] for t in mine)
        rows.append(f"| `{name}` | {PROVIDERS.get(provider, provider)} "
                    f"| {count('cold', 1)} | {count('cold', 3)} | {count('cold', 5)} "
                    f"| {count('card', 1)} | {count('card', 5)} "
                    f"| {sum(t['requests'] for t in mine)} | ${cost:.3f} |")
    return "\n".join(rows)


if __name__ == "__main__":
    path = Path(sys.argv[1]) if len(sys.argv) > 1 else REPORT
    print(table(json.loads(path.read_text(encoding="utf-8"))))
