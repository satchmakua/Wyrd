r"""Compare two journals of the same run made in different places.

The header, every interaction with its provenance, and the end are compared, with each
run's granted directories read as the same names, and times aside.

Two runs of one program in two filesystems resolve its grants to different real
directories (`/data` in the agent, `C:\...\data` on a Windows host). Each journal says
where its own grants resolved, in its first interactions, so each one's paths are read
relative to those, and the rest has to match exactly.

Usage: python -I compare.py <a.wyj> <b.wyj>     (exit 0 when they agree)
"""
import json
import sys
from typing import Any

# Times, and where the run was made: different by design between two runs.
UNTIMED = {"at_us", "recorded_at_ms", "duration_us", "cwd"}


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


def roots(found: list[dict[str, Any]]) -> dict[str, str]:
    """Where each grant resolved: `grant fs.read=data` -> the answer to resolving `data`.

    Args:
        found: A journal's records.

    Returns:
        Each resolved root, and the name it is read as: ``<data>``.
    """
    named: dict[str, str] = {}
    for record in found:
        if record["kind"] != "event":
            continue
        provenance = record.get("provenance", {})
        if provenance.get("operation") == "grant" and record["op"] == "fs.resolve":
            answer = record["result"].get("ok")
            if answer:
                named[answer] = "<" + record["args"]["path"] + ">"
    return named


def portable(value: Any, named: dict[str, str]) -> Any:
    """`value` with each path under a granted root written relative to the root's name.

    Times, and where the run was made, are left out.

    Args:
        value: A record, or a value in one.
        named: Each resolved root, and its name.

    Returns:
        The value, portable between the two places.
    """
    if isinstance(value, dict):
        return {key: portable(inner, named) for key, inner in value.items() if key not in UNTIMED}
    if isinstance(value, list):
        return [portable(inner, named) for inner in value]
    if isinstance(value, str):
        for root, name in sorted(named.items(), key=lambda item: -len(item[0])):
            if value == root or value.startswith(root + "/") or value.startswith(root + "\\"):
                return name + value[len(root):].replace("\\", "/")
    return value


def main() -> None:
    """Print whether the two journals agree, and exit 1, with the first difference, if not."""
    a, b = records(sys.argv[1]), records(sys.argv[2])
    pa = [portable(record, roots(a)) for record in a]
    pb = [portable(record, roots(b)) for record in b]
    kinds = ([record["kind"] for record in a], [record["kind"] for record in b])
    report = {
        "records": [len(a), len(b)],
        "same_kinds_in_order": kinds[0] == kinds[1],
        "header": [r for r in pa if r["kind"] == "run"] == [r for r in pb if r["kind"] == "run"],
        "events": [r for r in pa if r["kind"] == "event"] == [r for r in pb if r["kind"] == "event"],
        "blobs": [r for r in pa if r["kind"] == "blob"] == [r for r in pb if r["kind"] == "blob"],
        "end": [r for r in pa if r["kind"] == "end"] == [r for r in pb if r["kind"] == "end"],
    }
    print(json.dumps(report))
    if not all(value for key, value in report.items() if key != "records"):
        for x, y in zip(pa, pb):
            if x != y:
                print("first difference:\n  " + json.dumps(x)[:600] + "\n  " + json.dumps(y)[:600])
                break
        sys.exit(1)


if __name__ == "__main__":
    main()
