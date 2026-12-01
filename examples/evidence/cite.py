"""Cite another tool's evidence from a Weft session (M31.6).

The evidence is a gatecheck report, and the Kinescope bundle that recorded the same run's
model calls.

Run it from the repository's root, with the SDK installed (or ``sdk/python`` on
``PYTHONPATH``):

    python examples/evidence/cite.py

It records ``out/evidence.wyj`` and writes ``out/evidence.txt``. Then:

    wyrd journal show out/evidence.wyj
    wyrd journal verify out/evidence.wyj --evidence .
    wyrd why out/evidence.wyj --output out/evidence.txt
"""

import json
import os

import weft

os.makedirs("out", exist_ok=True)

with weft.Session(grants=["fs.read=examples/evidence", "fs.write=out"],
                  record="out/evidence.wyj") as session:
    report = session.cite("examples/evidence/gatecheck-run.json", "gatecheck.report")
    bundle = session.cite("examples/evidence/kinescope-run.zip", "kinescope.bundle")
    summary = json.loads(session.read("examples/evidence/gatecheck-run.json"))["summary"][0]
    session.write("out/evidence.txt",
                  f"{summary['suite']} on {summary['model']}: "
                  f"{summary['passed']} of {summary['tasks']} passed\n"
                  f"report  {report.size} bytes, sha256 {report.sha256}\n"
                  f"bundle  {bundle.size} bytes, sha256 {bundle.sha256}\n")

print(session.summary["journal"]["head"])
