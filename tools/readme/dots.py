"""Draw the README's dot-matrix pictures (docs/readme/*.svg) in the
VoxelBase design language: ink ground with a faint 24 px dot grid, paper
dots for type, the signal red only as a dot. Run: python3 tools/readme/dots.py"""
import pathlib

INK, PAPER, GREY, LIVE = "#040404", "#F4F4F4", "#858787", "#C8102E"
OUT = pathlib.Path(__file__).resolve().parents[2] / "docs" / "readme"

# 5 x 7 glyphs, "#" on.
G = {
    "A": [".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"],
    "B": ["####.", "#...#", "#...#", "####.", "#...#", "#...#", "####."],
    "E": ["#####", "#....", "#....", "####.", "#....", "#....", "#####"],
    "L": ["#....", "#....", "#....", "#....", "#....", "#....", "#####"],
    "M": ["#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#"],
    "O": [".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."],
    "S": [".####", "#....", "#....", ".###.", "....#", "....#", "####."],
    "V": ["#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#.."],
    "X": ["#...#", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "#...#"],
    "0": [".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###."],
    "1": ["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."],
    "2": [".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"],
    "3": ["####.", "....#", "....#", ".###.", "....#", "....#", "####."],
    "4": ["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."],
    "5": ["#####", "#....", "####.", "....#", "....#", "#...#", ".###."],
    "6": [".###.", "#....", "#....", "####.", "#...#", "#...#", ".###."],
    "7": ["#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#..."],
    "8": [".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###."],
    "9": [".###.", "#...#", "#...#", ".####", "....#", "....#", ".###."],
    ".": ["...", "...", "...", "...", "...", "...", ".#."],
    " ": ["..", "..", "..", "..", "..", "..", ".."],
}


def grid(w, h):
    return (
        f'<defs><pattern id="g" width="24" height="24" patternUnits="userSpaceOnUse">'
        f'<circle cx="12" cy="12" r="1" fill="{PAPER}" opacity="0.07"/></pattern></defs>'
        f'<rect width="{w}" height="{h}" rx="8" fill="{INK}"/>'
        f'<rect width="{w}" height="{h}" rx="8" fill="url(#g)"/>'
    )


def word(text, x, y, pitch, r, fill=PAPER, off=0.0):
    """Dots for text from its top-left; returns (svg, width)."""
    out, cx = [], x
    for ch in text:
        rows = G[ch]
        for j, row in enumerate(rows):
            for i, bit in enumerate(row):
                if bit == "#":
                    out.append(f'<circle cx="{cx + i * pitch:.1f}" cy="{y + j * pitch:.1f}" r="{r}" fill="{fill}"/>')
                elif off:
                    out.append(f'<circle cx="{cx + i * pitch:.1f}" cy="{y + j * pitch:.1f}" r="{r}" fill="{fill}" opacity="{off}"/>')
        cx += (len(rows[0]) + 1) * pitch
    return "".join(out), cx - x - pitch


def mono(text, x, y, size, fill, anchor="start", spacing=0.08):
    return (
        f'<text x="{x}" y="{y}" fill="{fill}" font-size="{size}" text-anchor="{anchor}" '
        f'letter-spacing="{size * spacing:.2f}" font-family="Geist Mono, SF Mono, Menlo, Consolas, monospace">{text}</text>'
    )


def header():
    w, h = 1200, 300
    pitch, r = 11, 3.6
    _, tw = word("VOXELBASE", 0, 0, pitch, r)
    x0, y0 = (w - tw) / 2, 92
    dots, _ = word("VOXELBASE", x0, y0, pitch, r, off=0.14)
    svg = [grid(w, h), dots]
    # The one red dot: live, here.
    svg.append(f'<circle cx="{x0 - 30}" cy="{y0 + 3 * pitch}" r="5" fill="{LIVE}"/>')
    svg.append(mono("MRI VIEWER · SEGMENTATION · TOGETHER", w / 2, 222, 15, GREY, "middle"))
    return w, h, "".join(svg)


def stats():
    items = [("0.5", "S", "WINDOW SHOWN"), ("0.4", "S", "FIRST FRAME"), ("95", "MB", "MEMORY"), ("60", "MS", "STROKE RE-MESH")]
    w, h = 1200, 220
    col = w / len(items)
    pitch, r = 7, 2.4
    svg = [grid(w, h)]
    for k, (num, unit, label) in enumerate(items):
        dots, nw = word(num, 0, 0, pitch, r)
        x0 = k * col + 48
        dots, nw = word(num, x0, 70, pitch, r)
        svg.append(dots)
        svg.append(mono(unit, x0 + nw + 12, 70 + 6 * pitch, 14, GREY))
        svg.append(mono(f"0{k + 1} / {label}", x0, 54, 12, GREY))
        if k:
            svg.append(f'<line x1="{k * col}" y1="40" x2="{k * col}" y2="{h - 40}" stroke="{PAPER}" stroke-opacity="0.08"/>')
    svg.append(mono("7T MP2RAGE · 240×320×320 @ 0.7 MM", 48, h - 36, 12, GREY))
    return w, h, "".join(svg)


for name, make in [("header", header), ("stats", stats)]:
    w, h, body = make()
    (OUT / f"{name}.svg").write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">{body}</svg>\n'
    )
    print(OUT / f"{name}.svg")
