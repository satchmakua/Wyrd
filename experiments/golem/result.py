"""The value an agent method returned, from what `golem --format json agent invoke` printed.

That is a sequence of JSON documents, one of them the invocation's result.

Usage: golem --format json agent invoke ... | python -I result.py > value.txt
"""
import json
import sys


def main() -> None:
    """Write the invocation's value, or exit saying there is none."""
    for line in sys.stdin:
        line = line.strip()
        if not line.startswith("{"):
            continue
        document = json.loads(line)
        if document.get("$type") == "agent.invoke":
            sys.stdout.write(document["resultJson"]["value"]["value"])
            return
    sys.exit("no invocation result in the output")


if __name__ == "__main__":
    main()
