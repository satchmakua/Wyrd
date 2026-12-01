"""G3 on Reeve's workload (M28), with the T0 ledger and without.

The `g3-reads` plan's routine runs under its warrant against the real GitHub API, with
the ledger and without, alternating within each round. What the ledger cost each run is
the ledger's own count of the time it spent writing; the wall clock of each run is
measured here too.

Usage, from the repository's root, once `reeve plan g3-reads --from
crates/reeve/results/g3/g3-reads.wy` has made the plan:

    python -I crates/reeve/results/g3/measure.py . <out dir> <rounds> [<wyrd binary>]

The binary defaults to the release build. The GitHub token is read with `gh auth
token`, goes into each run's environment only, and is never printed. The ledgers are
written to <out dir>; they name the repository's issues, so they stay there.
"""
import json
import os
import statistics
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

repo = Path(sys.argv[1]).resolve()
out = Path(sys.argv[2]).resolve()
rounds = int(sys.argv[3])
out.mkdir(parents=True, exist_ok=True)

binary = "wyrd.exe" if os.name == "nt" else "wyrd"
wyrd = Path(sys.argv[4]) if len(sys.argv) > 4 else repo / "target" / "release" / binary
plan = repo / ".reeve" / "plans" / "g3-reads"
warrant = json.loads((plan / "warrant.json").read_text(encoding="utf-8"))
config = json.loads((repo / ".reeve" / "reeve.json").read_text(encoding="utf-8"))

token = subprocess.run(
    ["gh", "auth", "token"], capture_output=True, text=True, check=True
).stdout.strip()
env = dict(os.environ)
env["GITHUB_AUTH"] = "Bearer " + token
del token

base = [
    str(wyrd),
    "--json",
    "run",
    str(plan / "routine.wy"),
    "--as",
    config["principal"] + "/agent:reeve",
    "--env",
    "REEVE_API=" + config["api"],
]
for grant in warrant["grants"]:
    base += ["--grant", grant]
for credential in warrant["credentials"]:
    base += ["--credential", credential]


def once(arm: str, n: int) -> tuple[float, dict[str, Any]]:
    """Run the routine once, with the ledger or without.

    Args:
        arm: ``ledger`` or ``plain``.
        n: The round, which names the ledger.

    Returns:
        The run's wall clock in milliseconds, and its report.

    Raises:
        SystemExit: If the run gives no report, or does not finish.
    """
    args = list(base)
    if arm == "ledger":
        args += ["--ledger", str(out / f"run-{n:03}.wyl")]
    else:
        args += ["--no-ledger"]
    started = time.perf_counter()
    done = subprocess.run(args, capture_output=True, text=True, env=env, cwd=out)
    wall_ms = (time.perf_counter() - started) * 1000.0
    try:
        report = json.loads(done.stdout)
    except json.JSONDecodeError:
        said = (done.stdout + done.stderr).replace(env["GITHUB_AUTH"], "<token>")
        raise SystemExit(f"run {n} ({arm}) gave no report (exit {done.returncode}): {said[:600]}")
    if report.get("status") != "ok":
        raise SystemExit(f"run {n} ({arm}) did not finish: {report.get('status')} {report.get('error')}")
    return wall_ms, report


rows: list[dict[str, Any]] = []
for n in range(1, rounds + 1):
    order = ["ledger", "plain"] if n % 2 else ["plain", "ledger"]
    times: dict[str, tuple[float, dict[str, Any]]] = {}
    for arm in order:
        times[arm] = once(arm, n)
    wall_ledger, with_ledger = times["ledger"]
    wall_plain, _ = times["plain"]
    ledger = with_ledger["ledger"]
    rows.append({
        "round": n,
        "events": ledger["events"],
        "run_us": ledger["run_us"],
        "ledger_us": ledger["ledger_us"],
        "wall_ledger_ms": round(wall_ledger, 1),
        "wall_plain_ms": round(wall_plain, 1),
    })
    print(json.dumps(rows[-1]), flush=True)

share = [r["ledger_us"] / r["run_us"] * 100.0 for r in rows]
per_event = [r["ledger_us"] / r["events"] for r in rows]
diff = [r["wall_ledger_ms"] - r["wall_plain_ms"] for r in rows]
plain = [r["wall_plain_ms"] for r in rows]
summary = {
    "rounds": rounds,
    "events": sorted({r["events"] for r in rows}),
    "run_ms_median": round(statistics.median(r["run_us"] for r in rows) / 1000.0, 1),
    "ledger_us_median": statistics.median(r["ledger_us"] for r in rows),
    "ledger_us_max": max(r["ledger_us"] for r in rows),
    "ledger_share_median_pct": round(statistics.median(share), 4),
    "ledger_share_max_pct": round(max(share), 4),
    "ledger_us_per_event_median": round(statistics.median(per_event), 1),
    "wall_plain_ms_median": round(statistics.median(plain), 1),
    "wall_plain_ms_range": [round(min(plain), 1), round(max(plain), 1)],
    "wall_diff_ms_median": round(statistics.median(diff), 1),
    "wall_diff_ms_quartiles": [round(q, 1) for q in statistics.quantiles(diff, n=4)],
}
(out / "summary.json").write_text(
    json.dumps({"rows": rows, "summary": summary}, indent=2), encoding="utf-8"
)
print(json.dumps(summary, indent=2))
