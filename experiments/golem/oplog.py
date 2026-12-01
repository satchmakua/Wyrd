"""What an agent's oplog holds, from `golem --format json agent oplog <agent>`.

That is each entry's kind, and for each host call the function it named, in order, with
the invocation it belongs to.

Usage: python -I oplog.py oplog.jsonl
"""
import collections
import json
import sys
from typing import Any


def main() -> None:
    """Print each entry, then the host calls by invocation and function."""
    entries: list[dict[str, Any]] = []
    with open(sys.argv[1], encoding="utf-8") as lines:
        for line in lines:
            line = line.strip()
            if line.startswith("{"):
                document = json.loads(line)
                if document.get("$type") == "agent.oplog":
                    entries.append(document)
    kinds = collections.Counter(entry["entry"]["type"] for entry in entries)
    print(f"{len(entries)} entries:", ", ".join(f"{kind} {count}" for kind, count in kinds.most_common()))
    invocation = "-"
    calls: collections.Counter[tuple[str, Any]] = collections.Counter()
    for entry in entries:
        body = entry["entry"]
        kind = body["type"]
        if kind in ("PendingAgentInvocation", "AgentInvocationStarted"):
            inner = body.get("invocation", {}) or {}
            invocation = inner.get("methodName") or inner.get("functionName") or inner.get("type", "?")
        name = body.get("functionName") or body.get("hostFunctionName") or body.get("name")
        if kind.endswith("Start") or kind in ("ImportedFunctionInvoked", "HostCallStarted", "Start"):
            calls[(invocation, name)] += 1
        detail = f" {name}" if name else ""
        print(f"  #{entry['index']:03} {kind}{detail}  [{invocation}]")
    print("host calls by invocation and function:")
    for (where, name), count in calls.most_common():
        print(f"  {count:3}  {where}: {name}")


if __name__ == "__main__":
    main()
