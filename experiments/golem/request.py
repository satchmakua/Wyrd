"""A `weft.run.v0` request for the agent, made from a journal's header.

It is the run the journal recorded, asked for again with the same program, grants,
environment, seed, budget, clock, and principal, from the agent's own root directory.

Usage: python -I request.py <journal.wyj> > request.json
"""
import json
import sys
from typing import Any


def records(path: str) -> list[dict[str, Any]]:
    """A journal's records, in order: every line after the magic is `<link> <record>`.

    Args:
        path: The journal.

    Returns:
        Its records.
    """
    with open(path, encoding="utf-8") as journal:
        lines = journal.read().splitlines()
    return [json.loads(line.split(" ", 1)[1]) for line in lines[1:]]


def main() -> None:
    """Print the request for the journal the arguments name."""
    found = records(sys.argv[1])
    blobs = {record["hash"]: record["text"] for record in found if record["kind"] == "blob"}
    header = next(record for record in found if record["kind"] == "run")
    source = blobs[header["program"]["source"]]
    env = [
        [var["name"], blobs[var["value"]] if var.get("value") else None]
        for var in header.get("env", [])
    ]
    principal = (header.get("principal") or {}).get("chain", "human:operator")
    recording = {
        "wyrd": header["wyrd"],
        "recorded_at_ms": header["recorded_at_ms"],
        "program_path": header["program"]["path"],
        "source": source,
        "definitions": header["program"]["definitions"],
        "entry": header["entry"],
        "grants": header["grants"],
        "env": env,
        "seed": header["seed"],
        "max_steps": header["max_steps"],
        "clock": header["clock"],
        "cwd": "/",
        "principal": principal,
        "credentials": header.get("credentials", []),
        "process": None,
        "durable": False,
    }
    request = {
        "schema": "weft.run.v0",
        "source": source,
        "entry": header["entry"],
        "seed": header["seed"],
        "max_steps": header["max_steps"],
        "grants": header["grants"],
        "env": env,
        "real_clock": header["clock"]["real"],
        "clock_start_ms": header["clock"]["start_ms"],
        "principal": principal,
        "recording": recording,
    }
    json.dump(request, sys.stdout)


if __name__ == "__main__":
    main()
