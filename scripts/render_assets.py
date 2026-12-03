"""Render the SVG images the README shows, from the repository's own records.

    python -I scripts/render_assets.py

writes, under docs/assets/:

- flagship.svg: the flagship demonstration, abridged from
  examples/flagship/transcript.txt, the transcript CI holds the demonstration to. Every
  line shown is a line of that transcript; a line too long for the card has its runs
  of spaces narrowed, and a heads placeholder (`<journal>`, `<store>`, `<dir>`) is
  shown as `…`. It fails if a line it shows is no longer in the transcript.
- how-a-run-works.svg: the path every interaction takes, in light and dark.

The PNGs beside them are typeset from real output in the same colours, and this script
does not write them: banner.png and social-preview.png (the image GitHub shows for a
link to the repository); repairs.png, `wyrd check` on a program written in the habits of
other languages; audit.png, `wyrd audit examples/labels.wy` under the flags its card
shows; and g1.png, the measurements in bench/results/README.md.

Standard library only.
"""
from __future__ import annotations

import re
from pathlib import Path
from xml.sax.saxutils import escape

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "docs" / "assets"
TRANSCRIPT = ROOT / "examples" / "flagship" / "transcript.txt"

MONO = 'ui-monospace, SFMono-Regular, "SF Mono", Menlo, Consolas, "Liberation Mono", monospace'
SANS = '-apple-system, BlinkMacSystemFont, "Segoe UI", Helvetica, Arial, sans-serif'
SERIF = 'Georgia, "Iowan Old Style", "Palatino Linotype", "Book Antiqua", serif'

# The colours are the dyes of Wyrd's world: woad, madder and weld on undyed wool. The PNGs
# beside these images use the same ones.
WOAD_DEEP = "#121f36"
WOAD = "#2c4a78"
WOAD_LIGHT = "#6f8fbf"
WOAD_PALE = "#8fa9d1"
WOOL = "#efe6cf"
WOOL_TEXT = "#ddd3bb"
WOOL_DIM = "#b9b09a"
MADDER = "#c8513a"
MADDER_LIGHT = "#e07a5f"
WELD = "#d8b44a"
GREEN = "#7fa864"
INK = "#2a2118"

# --- the woven band -----------------------------------------------------------------------

# A card's edges carry a tablet-woven band: a running lozenge, one cell a square.
BAND_COLS, BAND_ROWS = 16, 9
BAND_COLOURS = {"Y": WELD, "R": MADDER, "W": WOOL}


def band_cell(col: int, row: int) -> str:
    """The thread that shows at one cell of the band's repeating tile.

    Args:
        col: The cell's column in the tile.
        row: The cell's row in the tile.

    Returns:
        ``Y`` (weld), ``R`` (madder), ``W`` (wool), or ``.`` for the woad ground.
    """
    if row in (0, BAND_ROWS - 1):
        return "Y"
    dy = abs(row - BAND_ROWS // 2)
    lozenge = abs(col - 7) + dy
    if lozenge == 0:
        return "Y"
    if lozenge == 1:
        return "W"
    if lozenge <= 3:
        return "R"
    cross = min((col - 15) % BAND_COLS, (15 - col) % BAND_COLS)
    if cross + dy <= 1:
        return "W"
    if cross == 0 and dy == 3:
        return "Y"
    return "."


def band_pattern(cell: int) -> str:
    """The band's tile as an SVG pattern, `#band`, for a fill to repeat.

    Args:
        cell: The side of one cell, in pixels.

    Returns:
        The `<pattern>` element.
    """
    width, height = BAND_COLS * cell, BAND_ROWS * cell
    out = [
        f'<pattern id="band" width="{width}" height="{height}" patternUnits="userSpaceOnUse">',
        f'<rect width="{width}" height="{height}" fill="{WOAD}"/>',
    ]
    for row in range(BAND_ROWS):
        col = 0
        while col < BAND_COLS:
            thread = band_cell(col, row)
            run = 1
            while col + run < BAND_COLS and band_cell(col + run, row) == thread:
                run += 1
            if thread != ".":
                out.append(
                    f'<rect x="{col * cell}" y="{row * cell}" width="{run * cell}" '
                    f'height="{cell}" fill="{BAND_COLOURS[thread]}"/>'
                )
            col += run
    out.append("</pattern>")
    return "".join(out)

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
BAND_CELL = 2
BAND_H = BAND_ROWS * BAND_CELL
TOP = BAND_H + 44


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
    height = round(
        TOP + 14 + sum(10 if kind == "gap" else LINE_H for kind, _ in rows) + 16 + BAND_H
    )
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="img" '
        'aria-label="The flagship demonstration: a change rejected by grant, repaired from the '
        'diagnostic, admitted on the record, run recorded, replayed offline, and explained by wyrd why">',
        "<style>",
        f"text {{ font-family: {MONO}; font-size: 13px; fill: {WOOL_TEXT}; white-space: pre; }}",
        f".prompt {{ fill: {WELD}; font-weight: 700; }} .cmd {{ fill: {WOOL}; font-weight: 600; }}",
        f".bad {{ fill: {MADDER_LIGHT}; font-weight: 700; }} .good {{ fill: {GREEN}; font-weight: 700; }}",
        f".repair {{ fill: {WELD}; font-weight: 700; }} .note {{ fill: {WOAD_PALE}; }}",
        f".caption {{ fill: {WOOL_DIM}; font-style: italic; }}",
        f".title {{ font-family: {SERIF}; font-size: 14px; font-style: italic; fill: {WOOL_DIM}; }}",
        "</style>",
        f"<defs>{band_pattern(BAND_CELL)}</defs>",
        f'<rect width="{width}" height="{height}" fill="{WOAD_DEEP}"/>',
        f'<rect width="{width}" height="{BAND_H}" fill="url(#band)"/>',
        # The pattern tiles from the origin of the user space it is used in, so the bottom
        # band is drawn in a space moved down to it, and shows whole rows.
        f'<g transform="translate(0 {height - BAND_H})">'
        f'<rect width="{width}" height="{BAND_H}" fill="url(#band)"/></g>',
        f'<text class="title" x="{width / 2}" y="{BAND_H + 25}" text-anchor="middle">'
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
        # Light: woad, madder and weld darkened to read on a white page; dark: as on the cards.
        f"text {{ font-family: {SANS}; fill: {INK}; }}",
        ".box { fill: #f6f1e4; stroke: #d6cab0; } .world { fill: #ffffff; stroke: #8c8471; stroke-dasharray: 4 3; }",
        f".rec {{ fill: #e4ebf6; stroke: {WOAD}; }} .line {{ stroke: #6b6352; fill: none; stroke-width: 1.6; }}",
        ".head { fill: #6b6352; } .deny { fill: #b0412c; } .denyline { stroke: #b0412c; fill: none; stroke-width: 1.4; }",
        ".denyhead { fill: #b0412c; } .small { font-size: 12px; fill: #6b6352; }",
        f".title {{ font-family: {SERIF}; font-size: 15px; font-weight: 700; }}",
        ".grant { fill: #4a7a2e; } .grantline { stroke: #4a7a2e; fill: none; stroke-width: 1.4; } .granthead { fill: #4a7a2e; }",
        "@media (prefers-color-scheme: dark) {",
        f"  text {{ fill: {WOOL}; }} .box {{ fill: #172a48; stroke: {WOAD}; }} .world {{ fill: {WOAD_DEEP}; stroke: {WOAD_LIGHT}; }}",
        f"  .rec {{ fill: #1d3560; stroke: {WOAD_LIGHT}; }} .line {{ stroke: {WOOL_DIM}; }} .head {{ fill: {WOOL_DIM}; }}",
        f"  .deny {{ fill: {MADDER_LIGHT}; }} .denyline {{ stroke: {MADDER_LIGHT}; }} .denyhead {{ fill: {MADDER_LIGHT}; }}",
        f"  .small {{ fill: {WOOL_DIM}; }}",
        f"  .grant {{ fill: {GREEN}; }} .grantline {{ stroke: {GREEN}; }} .granthead {{ fill: {GREEN}; }}",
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


def main() -> None:
    """Write the SVG images under docs/assets/."""
    ASSETS.mkdir(parents=True, exist_ok=True)
    for name, text in (("flagship.svg", flagship_svg()), ("how-a-run-works.svg", how_svg())):
        (ASSETS / name).write_bytes(text.encode("utf-8"))
        print("wrote", (ASSETS / name).relative_to(ROOT))


if __name__ == "__main__":
    main()
