"""Triage a folder of issue reports with a journaled, replayable agent loop.

    python triage.py           # live: nothing recorded
    python triage.py record    # record the run to triage.wyj
    python triage.py replay    # replay it: no file is read or written, and no tool runs

Every read, write, and tool call goes through the session and is held to its grants:
through Weft, this process may read `issues/` and write `out/`, and nothing else. Run
from this directory, with `wyrd` on PATH (or named by the WYRD environment variable).
"""

import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import weft  # noqa: E402

JOURNAL = "triage.wyj"


def triage(session: weft.Session) -> str:
    """Label every issue through the session, and write the report.

    Args:
        session: The session every read, write, and tool call goes through.

    Returns:
        The report: each issue's file and its label, a line each.
    """
    @session.tool
    def label(text: str) -> str:
        """Label an issue's text: ``bug``, ``feature``, or ``question``.

        Args:
            text: The issue's text.

        Returns:
            The label.
        """
        lowered = text.lower()
        if "crash" in lowered or "error" in lowered:
            return "bug"
        if "please add" in lowered or "would be nice" in lowered:
            return "feature"
        return "question"

    lines: list[str] = []
    for name in session.list("issues"):
        text = session.read(f"issues/{name}")
        lines.append(f"{name}: {label(text)}")
    report = "\n".join(lines)
    session.write("out/report.txt", report + "\n")
    return report


def main(mode: str) -> None:
    """Triage the issues live, recorded, or replayed.

    Args:
        mode: ``live``, ``record``, or ``replay``.
    """
    if mode == "replay":
        session = weft.Session(replay=JOURNAL)
    else:
        session = weft.Session(
            grants=["fs.read=issues", "fs.write=out"],
            principal="human:operator/agent:triage",
            record=JOURNAL if mode == "record" else None,
        )
    with session:
        print(f"mode: {session.mode} (replay holds {session.ceiling['replay']})")
        print(triage(session))
    print(f"summary: {session.summary}")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "live")
