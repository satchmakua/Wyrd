"""Write a copy of a Kinescope bundle fit to publish (M31.7, ADR-0039).

The copy is the same run, with the response headers that name an account left out of every
event. Kinescope keeps each response's headers beside its event, and some say whose account
paid for the call: Anthropic's organization and workspace, OpenAI's organization and project.
A replay does not need them: it answers each call from the recorded body. The credentials
themselves are never in a bundle (Kinescope writes `<redacted>` in their place), so they need
no step here. This does for a bundle what `wyrd journal redact` does for a journal.

Usage: python -I redact_bundle.py <recorded.zip> <copy.zip>
"""

import json
import sys
import zipfile
from pathlib import Path

#: The response headers that name an account, lower-cased.
DROP = frozenset({"anthropic-organization-id", "anthropic-workspace-id",
                  "openai-organization", "openai-project"})


def redact(source: Path, target: Path) -> int:
    """Copy the bundle at `source` to `target` without the headers in DROP.

    Every other entry is copied byte for byte, in its order, with its date.

    Args:
        source: The bundle as Kinescope wrote it.
        target: Where to write the copy; it must not exist.

    Returns:
        How many headers were left out.

    Raises:
        FileExistsError: If `target` exists.
    """
    if target.exists():
        raise FileExistsError(f"{target} exists; the copy is written to a new file")
    dropped = 0
    with zipfile.ZipFile(source) as recorded, zipfile.ZipFile(target, "w") as copy:
        for entry in recorded.infolist():
            data = recorded.read(entry)
            if entry.filename == "manifest.json":
                manifest = json.loads(data)
                for event in manifest.get("events", []):
                    headers = event.get("meta", {}).get("resp_headers")
                    if isinstance(headers, dict):
                        for name in [n for n in headers if n.lower() in DROP]:
                            del headers[name]
                            dropped += 1
                data = json.dumps(manifest, indent=2, ensure_ascii=False).encode("utf-8")
            copy.writestr(entry, data, compress_type=entry.compress_type)
    return dropped


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    left_out = redact(Path(sys.argv[1]), Path(sys.argv[2]))
    print(f"{sys.argv[2]}: {left_out} response headers left out ({', '.join(sorted(DROP))})")
