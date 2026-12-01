"""Render the images the README shows, from the repository's own records.

    python -I scripts/render_assets.py

writes, under docs/assets/:

- flagship.svg: the flagship demonstration, abridged from
  examples/flagship/transcript.txt, the transcript CI holds the demonstration to. Every
  line shown is a line of that transcript; a line too long for the card has its runs
  of spaces narrowed, and a heads placeholder (`<journal>`, `<store>`, `<dir>`) is
  shown as `…`. It fails if a line it shows is no longer in the transcript.
- how-a-run-works.svg: the path every interaction takes, in light and dark.
- social-preview.png: the image GitHub shows for a link to the repository
  (1280×640), when Pillow and the fonts are present.

Standard library only, except Pillow for the PNG.
"""
from __future__ import annotations

import re
import sys
from pathlib import Path
from xml.sax.saxutils import escape

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "docs" / "assets"
TRANSCRIPT = ROOT / "examples" / "flagship" / "transcript.txt"

MONO = 'ui-monospace, SFMono-Regular, "SF Mono", Menlo, Consolas, "Liberation Mono", monospace'
SANS = '-apple-system, BlinkMacSystemFont, "Segoe UI", Helvetica, Arial, sans-serif'

# --- the flagship card ----------------------------------------------------------------

# What the card shows, beat by beat: a caption of its own, then transcript lines, each
# found by its start. A command too long for one line is shown split where a shell
# would continue it.
BEATS = [
    ("1  rejected: the change reaches for the network, and its routine holds only an Fs", [
        "$ wyrd admit forecast.wy --patch patch-1.wy",
        "✗ REJECTED",
        "error[W0207]",
        "  repair: authority arrives as a value",
    ]),
    ("2  revised from the diagnostic, admitted, and on the record with its author's chain", [
        "$ wyrd admit forecast.wy --patch patch-2.wy",
        "✓ ACCEPTED",
        "  fn     fetch_obs            2ac719ba",
        "  author:",
        "  for:",
    ]),
    ("   nothing is granted by default", [
        "$ wyrd run forecast.wy --as human:satchel",
        "error[W2108]",
        "  repair: grant it when running",
    ]),
    ("3  run under the operator's grant, recorded", [
        "$ wyrd run forecast.wy --grant",
        "main -> PDX",
        "recorded run.wyj",
    ]),
    ("4  replayed offline, to the same result", [
        "$ wyrd replay run.wyj",
        "replayed run.wyj",
    ]),
    ("5  the causal answer for the output", [
        "$ wyrd why run.wyj --output out/forecast.txt",
        "    fn     fetch_obs          2ac719ba21c6e4b4",
        "    fn     main               0a634625533c4f7d",
        "  #0 `Fs` granted for",
    ]),
]

WIDTH_CHARS = 112
CHAR_W = 7.82  # at 13px in the usual monospace fonts
LINE_H = 19.5
PAD_X = 22
TOP = 46


def transcript_lines() -> list[str]:
    """The flagship transcript, line by line.

    Returns:
        Its lines.
    """
    return TRANSCRIPT.read_text(encoding="utf-8").splitlines()


def find(lines: list[str], start: str, after: int) -> int:
    """The first line at or after `after` that starts with `start`.

    The beats are in the transcript's order, so each line is looked for after the one before
    it.

    Args:
        lines: The transcript's lines.
        start: What the line starts with.
        after: The first line to look at.

    Returns:
        The line's index.

    Raises:
        SystemExit: If no line from `after` on starts with `start`.
    """
    for index in range(after, len(lines)):
        if lines[index].startswith(start):
            return index
    raise SystemExit(f"the transcript no longer has a line starting {start!r} where it was")


def fit(line: str) -> list[str]:
    """A transcript line as the card shows it.

    Placeholders are elided, wide columns narrowed, a long command continued on a second
    line, and a long line cut.

    Args:
        line: The transcript's line.

    Returns:
        The lines the card shows for it: one, or two for a continued command.
    """
    line = re.sub(r"<(journal|store|dir)>", "…", line)
    # The rows of `why`'s code table are set in narrower columns, alike, so they still
    # line up; the instruction a patch was written against is left out.
    row = re.match(r"^    fn +(\S+) +([0-9a-f]{16})  (by interaction \d+) +(.*)$", line)
    if row:
        name, digest, when, who = row.groups()
        line = f"    fn  {name:<11}{digest}  {when}  {who.split(', against instruction')[0]}"
    if len(line) <= WIDTH_CHARS:
        return [line]
    if line.startswith("$ ") and " --author " in line:
        first, rest = line.split(" --author ", 1)
        return [first + " \\", "    --author " + rest]
    narrowed = re.sub(r"(?<=\S)( {3,})", "  ", line)
    if len(narrowed) <= WIDTH_CHARS:
        return [narrowed]
    return [narrowed[: WIDTH_CHARS - 1] + "…"]


def spans(line: str) -> str:
    """One line, coloured by what it is.

    Args:
        line: The line, as the card shows it.

    Returns:
        The line as SVG text, escaped, in coloured spans.
    """
    text = escape(line)
    if line.startswith("$ "):
        return f'<tspan class="prompt">$</tspan><tspan class="cmd">{text[1:]}</tspan>'
    if line.startswith("    --author"):
        return f'<tspan class="cmd">{text}</tspan>'
    if line.startswith("✗"):
        return f'<tspan class="bad">{text}</tspan>'
    if line.startswith("✓"):
        return f'<tspan class="good">{text}</tspan>'
    if line.startswith("error["):
        code, _, rest = text.partition("]")
        return f'<tspan class="bad">{code}]</tspan>{rest}'
    if line.lstrip().startswith("repair:"):
        lead = text[: len(text) - len(text.lstrip())]
        return f'{lead}<tspan class="repair">repair:</tspan>{text.lstrip()[len("repair:"):]}'
    if line.startswith(("recorded ", "replayed ")):
        word, _, rest = text.partition(" ")
        return f'<tspan class="note">{word}</tspan> {rest}'
    return text


def flagship_svg() -> str:
    """The flagship card: each beat's caption, then its lines from the transcript.

    A line the card shows that is no longer in the transcript stops the script.

    Returns:
        The SVG.
    """
    lines = transcript_lines()
    rows: list[tuple[str, str]] = []
    cursor = 0
    for caption, starts in BEATS:
        if rows:
            rows.append(("gap", ""))
        rows.append(("caption", caption))
        for start in starts:
            cursor = find(lines, start, cursor)
            for shown in fit(lines[cursor]):
                rows.append(("line", shown))
            cursor += 1
    width = round(PAD_X * 2 + WIDTH_CHARS * CHAR_W)
    height = round(TOP + 14 + sum(10 if kind == "gap" else LINE_H for kind, _ in rows) + 18)
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="img" '
        'aria-label="The flagship demonstration: a change rejected by grant, repaired from the '
        'diagnostic, admitted on the record, run recorded, replayed offline, and explained by wyrd why">',
        "<style>",
        f"text {{ font-family: {MONO}; font-size: 13px; fill: #c9d1d9; white-space: pre; }}",
        ".prompt { fill: #7ee787; font-weight: 700; } .cmd { fill: #e6edf3; font-weight: 600; }",
        ".bad { fill: #ff7b72; font-weight: 700; } .good { fill: #7ee787; font-weight: 700; }",
        ".repair { fill: #d2a8ff; font-weight: 700; } .note { fill: #79c0ff; }",
        ".caption { fill: #8b949e; font-style: italic; }",
        f".title {{ font-family: {SANS}; font-size: 12px; fill: #8b949e; }}",
        "</style>",
        f'<rect x="0.5" y="0.5" width="{width - 1}" height="{height - 1}" rx="10" '
        'fill="#0d1117" stroke="#30363d"/>',
        f'<path d="M0.5 32 H{width - 0.5}" stroke="#30363d"/>',
        '<circle cx="20" cy="16" r="5.5" fill="#ff5f56"/>',
        '<circle cx="38" cy="16" r="5.5" fill="#ffbd2e"/>',
        '<circle cx="56" cy="16" r="5.5" fill="#27c93f"/>',
        f'<text class="title" x="{width / 2}" y="20" text-anchor="middle">'
        "the flagship, end to end · abridged from examples/flagship/transcript.txt</text>",
    ]
    y: float = TOP + 14
    for kind, text in rows:
        if kind == "gap":
            y += 10
            continue
        if kind == "caption":
            out.append(
                f'<text class="caption" x="{PAD_X}" y="{y}" xml:space="preserve">'
                f"# {escape(text)}</text>"
            )
        else:
            out.append(f'<text x="{PAD_X}" y="{y}" xml:space="preserve">{spans(text)}</text>')
        y += LINE_H
    out.append("</svg>")
    return "\n".join(out) + "\n"


# --- how a run works ----------------------------------------------------------------------

BOXES = [
    ("program", ["a module of", "definitions"]),
    ("checker", ["names · types · effects", "capabilities · cases"]),
    ("the run", ["interpreter, with", "native code"]),
    ("broker", ["grants · principal", "limits · budgets"]),
    ("host", ["files · HTTP", "models · clock"]),
    ("the world", ["", ""]),
]


def how_svg() -> str:
    """The path every interaction takes, in light and dark.

    Returns:
        The SVG.
    """
    width, height = 980, 312
    box_w, box_h, gap, x0, y0 = 134, 70, 31, 14, 116
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="img" '
        'aria-label="How a run works: the checker rejects with a repair; every interaction goes '
        "through the broker, which holds it to the operator's grants and the principal; what "
        'reaches the world is written to the ledger and, when asked, the journal, which wyrd why '
        'and wyrd replay read">',
        "<style>",
        f"text {{ font-family: {SANS}; fill: #1f2328; }}",
        ".box { fill: #f6f8fa; stroke: #d0d7de; } .world { fill: #ffffff; stroke: #8c959f; stroke-dasharray: 4 3; }",
        ".rec { fill: #ddf4ff; stroke: #54aeff; } .line { stroke: #57606a; fill: none; stroke-width: 1.6; }",
        ".head { fill: #57606a; } .deny { fill: #cf222e; } .denyline { stroke: #cf222e; fill: none; stroke-width: 1.4; }",
        ".denyhead { fill: #cf222e; } .small { font-size: 12px; fill: #59636e; } .title { font-size: 15px; font-weight: 700; }",
        ".grant { fill: #1a7f37; } .grantline { stroke: #1a7f37; fill: none; stroke-width: 1.4; } .granthead { fill: #1a7f37; }",
        "@media (prefers-color-scheme: dark) {",
        "  text { fill: #e6edf3; } .box { fill: #161b22; stroke: #30363d; } .world { fill: #0d1117; stroke: #6e7681; }",
        "  .rec { fill: #0c2d6b; stroke: #1f6feb; } .line { stroke: #8b949e; } .head { fill: #8b949e; }",
        "  .deny { fill: #ff7b72; } .denyline { stroke: #ff7b72; } .denyhead { fill: #ff7b72; } .small { fill: #9198a1; }",
        "  .grant { fill: #3fb950; } .grantline { stroke: #3fb950; } .granthead { fill: #3fb950; }",
        "}",
        "</style>",
        "<defs>",
        '<marker id="a" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path class="head" d="M0 0 L10 5 L0 10 z"/></marker>',
        '<marker id="d" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path class="denyhead" d="M0 0 L10 5 L0 10 z"/></marker>',
        '<marker id="g" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path class="granthead" d="M0 0 L10 5 L0 10 z"/></marker>',
        "</defs>",
    ]
    centers: list[float] = []
    for i, (title, sub) in enumerate(BOXES):
        x = x0 + i * (box_w + gap)
        cls = "world" if title == "the world" else "box"
        out.append(f'<rect class="{cls}" x="{x}" y="{y0}" width="{box_w}" height="{box_h}" rx="8"/>')
        cx = x + box_w / 2
        centers.append(cx)
        ty = y0 + (box_h / 2 + 5 if not any(sub) else 26)
        out.append(f'<text class="title" x="{cx}" y="{ty}" text-anchor="middle">{escape(title)}</text>')
        for j, s in enumerate(s for s in sub if s):
            out.append(
                f'<text class="small" x="{cx}" y="{y0 + 45 + j * 15}" text-anchor="middle">{escape(s)}</text>'
            )
        if i:
            x_from = x - gap + 2
            out.append(
                f'<path class="line" d="M{x_from} {y0 + box_h / 2} H{x - 3}" marker-end="url(#a)"/>'
            )
    # The checker rejects, and the broker denies, each with a code and a repair.
    for i, label in ((1, "rejected:"), (3, "denied:")):
        cx = centers[i]
        out.append(
            f'<path class="denyline" d="M{cx} {y0 + box_h} V{y0 + box_h + 38}" marker-end="url(#d)"/>'
        )
        out.append(f'<text class="deny" x="{cx}" y="{y0 + box_h + 56}" text-anchor="middle" font-size="13">{label}</text>')
        out.append(f'<text class="deny" x="{cx}" y="{y0 + box_h + 72}" text-anchor="middle" font-size="13">a code + a repair</text>')
    # The operator's grants come in from above, into the broker.
    gx = centers[3]
    out.append(f'<path class="grantline" d="M{gx} {y0 - 44} V{y0 - 4}" marker-end="url(#g)"/>')
    out.append(f'<text class="grant" x="{gx}" y="{y0 - 66}" text-anchor="middle" font-size="13">the operator\'s grants</text>')
    out.append(f'<text class="grant" x="{gx}" y="{y0 - 50}" text-anchor="middle" font-size="13">--grant · --as</text>')
    # What reaches the world is written down: a box under the host and the world.
    hx = centers[4]
    rx = x0 + 4 * (box_w + gap)
    rw = box_w * 2 + gap
    ry, rh = y0 + box_h + 28, 84
    out.append(f'<path class="line" d="M{hx} {y0 + box_h} V{ry - 3}" marker-end="url(#a)"/>')
    out.append(f'<rect class="rec" x="{rx}" y="{ry}" width="{rw}" height="{rh}" rx="8"/>')
    out.append(
        f'<text class="title" x="{rx + rw / 2}" y="{ry + 23}" text-anchor="middle">written down</text>'
    )
    for j, line in enumerate(
        ["the ledger, on every run", "the journal, with --record", "read by wyrd why · wyrd replay"]
    ):
        out.append(
            f'<text class="small" x="{rx + rw / 2}" y="{ry + 42 + j * 15}" text-anchor="middle">'
            f"{escape(line)}</text>"
        )
    # A caption.
    out.append(
        f'<text class="small" x="{x0}" y="22">Every interaction a program has with the world goes '
        "through one broker, as the principal the run acts as, within what the operator granted.</text>"
    )
    out.append("</svg>")
    return "\n".join(out) + "\n"


# --- the social preview ---------------------------------------------------------------------


def social_png(path: Path) -> bool:
    """Write the image GitHub shows for a link to the repository, if Pillow is installed.

    A font it needs that is missing stops the script.

    Args:
        path: Where to write it.

    Returns:
        Whether it was written.
    """
    try:
        from PIL import Image, ImageDraw, ImageFont
    except ImportError:
        print("no Pillow: social-preview.png not written", file=sys.stderr)
        return False
    fonts = Path("C:/Windows/Fonts")
    candidates = {
        "bold": [fonts / "segoeuib.ttf", Path("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf")],
        "sans": [fonts / "segoeui.ttf", Path("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")],
        "mono": [fonts / "consola.ttf", Path("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf")],
    }

    def font(kind: str, size: int) -> ImageFont.FreeTypeFont:
        """The first font of a kind that is installed, at a size.

        Args:
            kind: ``bold``, ``sans``, or ``mono``.
            size: The size, in pixels.

        Returns:
            The font.

        Raises:
            SystemExit: If no font of the kind is installed.
        """
        for candidate in candidates[kind]:
            if candidate.exists():
                return ImageFont.truetype(str(candidate), size)
        raise SystemExit(f"no {kind} font found for the social preview")

    image = Image.new("RGB", (1280, 640), "#0d1117")
    draw = ImageDraw.Draw(image)
    draw.text((80, 92), "Wyrd + Weft", font=font("bold", 92), fill="#e6edf3")
    draw.text(
        (84, 214),
        "The language machines write and humans can trust,",
        font=font("sans", 36),
        fill="#9198a1",
    )
    draw.text((84, 260), "and the runtime that holds every run to its grants.", font=font("sans", 36), fill="#9198a1")
    draw.rounded_rectangle((80, 352, 1200, 556), radius=14, fill="#161b22", outline="#30363d", width=2)
    mono = font("mono", 27)
    rows = [
        ("error[W0207]", "#ff7b72", ": `net` is not defined"),
        ("  repair:", "#d2a8ff", " authority arrives as a value: add `net: Net` as a parameter"),
        ("recorded", "#79c0ff", " run.wyj: 6 interactions · replayed offline · explained by why"),
    ]
    for i, (lead, colour, rest) in enumerate(rows):
        y = 382 + i * 52
        draw.text((112, y), lead, font=mono, fill=colour)
        width = draw.textlength(lead, font=mono)
        draw.text((112 + width, y), rest, font=mono, fill="#c9d1d9")
    image.save(path, optimize=True)
    return True


def main() -> None:
    """Write every image under docs/assets/."""
    ASSETS.mkdir(parents=True, exist_ok=True)
    for name, text in (("flagship.svg", flagship_svg()), ("how-a-run-works.svg", how_svg())):
        (ASSETS / name).write_bytes(text.encode("utf-8"))
        print("wrote", (ASSETS / name).relative_to(ROOT))
    if social_png(ASSETS / "social-preview.png"):
        print("wrote", (ASSETS / "social-preview.png").relative_to(ROOT))


if __name__ == "__main__":
    main()
