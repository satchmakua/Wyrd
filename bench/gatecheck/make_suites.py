"""Write gatecheck's suites for WyrdBench from WyrdBench's own (M31.7, ADR-0039).

suites/wyrd-cold.yaml and suites/wyrd-card.yaml hold the twelve authoring tasks of
bench/learnability-tasks.json, once cold and once with the card. Each task's input names
the task and the condition, and the target reads the task itself from the same file, so the
suites cannot drift from it. A test checks the suites are what this writes.

Usage: python -I make_suites.py
"""

import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
TASKS = HERE.parent / "learnability-tasks.json"

DESCRIPTIONS = {
    "cold": "WyrdBench's twelve authoring tasks, cold: the model is told only that Wyrd is a "
            "language it has not seen, given the task, and handed the compiler's diagnostics "
            "for up to five rounds, as in G1 (bench/learnability.wy).",
    "card": "WyrdBench's twelve authoring tasks with the card: as cold, with the one-page "
            "reference to Wyrd (bench/learnability-card.md) in the system prompt.",
}


def suite(condition: str, names: list[str]) -> str:
    """Write one suite's YAML.

    Args:
        condition: `cold`, or `card`.
        names: The tasks, in WyrdBench's order.

    Returns:
        The suite's text.
    """
    lines = [
        "# Written by make_suites.py from bench/learnability-tasks.json; a test holds it to that.",
        f"name: wyrd-{condition}",
        f"description: {json.dumps(DESCRIPTIONS[condition])}",
        "tasks:",
    ]
    for name in names:
        lines += [
            f"  - id: {name}",
            f"    input: {{task: {name}, condition: {condition}}}",
            "    graders:",
            "      - type: command",
            f"        command: {json.dumps(f'python -I grade.py --task {name} {{file}}')}",
            "        suffix: .json",
            "        timeout: 120",
        ]
    return "\n".join(lines) + "\n"


def suites() -> dict[str, str]:
    """Write both suites.

    Returns:
        Each suite's file name and text.
    """
    tasks = json.loads(TASKS.read_text(encoding="utf-8"))["tasks"]
    names = [task["name"] for task in tasks if task["kind"] == "author"]
    return {f"wyrd-{condition}.yaml": suite(condition, names) for condition in ("cold", "card")}


if __name__ == "__main__":
    for name, text in suites().items():
        (HERE / "suites" / name).write_bytes(text.encode("utf-8"))
        print(f"suites/{name}")
