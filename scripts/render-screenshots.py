"""Render the README screenshots (docs/images/*.png) from a DMA Doctor report.

Give it a report exported from a Full check on a real card (`--report FILE` or
the menu's "Export last report"), as JSON or Markdown:

    python scripts/render-screenshots.py REPORT.json            # writes docs/images
    python scripts/render-screenshots.py REPORT.md OUT_DIR

It draws three images, using the line formats of src/ui.rs and the Windows
Terminal "Campbell" colours:

  diagnose.png    Steps 2-5 of the hardware diagnosis
  firmware.png    "Firmware details" up to the start of the config-space dump
  benchmarks.png  MemProcFS initialization, the tests and the summary

What differs from a real screen capture:
  - MemProcFS's "[SYMBOL]" lines and their explanation are left out (compactness).
  - The stress test's live progress line is estimated from the final totals;
    reports don't keep it.
  - Step 1 is not drawn: on screen it shows the full library path.

JSON reports are read exactly. Markdown reports are parsed back from DMA Doctor's
own layout; there, plain "- text" lines are drawn as "[i]" lines.

Requires Pillow (pip install pillow).
"""
import json
import os
import re
import sys

from PIL import Image, ImageDraw, ImageFont

COLS = 112
LH = 21
PAD = 14
CONFIG_DUMP_ROWS = 7

BG = (12, 12, 12)
FG = (204, 204, 204)
DIM = (128, 128, 128)
CYAN = (58, 150, 221)
BCYAN = (97, 214, 214)
GREEN = (19, 161, 14)
YELLOW = (193, 156, 0)
RED = (197, 15, 31)
WHITE = (242, 242, 242)
BLACK = (12, 12, 12)


def load_font(size):
    """Cascadia Mono (Windows Terminal's font), else another monospace font."""
    for name in (
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\consola.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "DejaVuSansMono.ttf",
    ):
        try:
            return ImageFont.truetype(name, size)
        except OSError:
            continue
    sys.exit("No monospace TrueType font found (install Cascadia Mono or DejaVu Sans Mono).")


FONT = load_font(16)
CW = FONT.getlength("M")


# ---------------------------------------------------------------- reading ----

def read_report(path):
    """Return {"version", "sections": [{"title", "entries": [...]}]}."""
    with open(path, encoding="utf-8") as f:
        text = f.read()
    if path.lower().endswith(".json"):
        r = json.loads(text)
        return {"version": r.get("version", "?"), "sections": r["sections"]}
    return parse_markdown(text)


def parse_markdown(text):
    version = (re.search(r"DMA Doctor v(\S+)", text) or [None, "?"])[1]
    # The Markdown layout keeps the summary as tables at the top, not as a section.
    summary = [
        {"type": "result", "text": m[1], "grade": m[2]}
        for m in re.finditer(r"^\| ([^|*]+?) \| ([A-Z]+) \|$", text, re.M)
    ]
    if m := re.search(r"^\| \*\*Overall result\*\* \| \*\*([A-Z]+)\*\* \|$", text, re.M):
        summary.append({"type": "result", "text": "Overall result", "grade": m[1]})
    sections, cur = [], None
    lines = text.splitlines()
    i = 0
    while i < len(lines):
        l = lines[i]
        i += 1
        if l.startswith("## "):
            title = l[3:].strip()
            cur = None if title in ("Results", "Notes") else {"title": title, "entries": []}
            if cur:
                sections.append(cur)
            continue
        if cur is None:
            continue
        m = re.fullmatch(r"\*\*(.+)\*\*", l)
        if m and i + 1 < len(lines) and lines[i + 1].startswith("```"):
            body = []
            i += 2
            while i < len(lines) and not lines[i].startswith("```"):
                body.append(lines[i])
                i += 1
            i += 1
            cur["entries"].append({"type": "dump", "key": m[1], "text": "\n".join(body) + "\n"})
            continue
        e = parse_md_entry(l)
        if e:
            cur["entries"].append(e)
    if summary and not any(s["title"] == "Summary" for s in sections):
        sections.append({"title": "Summary", "entries": summary})
    return {"version": version, "sections": sections}


def parse_md_entry(l):
    for prefix, kind in (("  - hint: ", "hint"), ("  - explanation: ", "explain")):
        if l.startswith(prefix):
            return {"type": kind, "text": l[len(prefix):]}
    if m := re.fullmatch(r"  - (.+?): `(.*)`", l):
        return {"type": "value", "key": m[1], "text": m[2]}
    if m := re.fullmatch(r"- native: `(.*)`", l):
        return {"type": "native", "text": m[1]}
    if m := re.fullmatch(r"- \*\*(.+): (\w+)\*\*", l):
        return {"type": "result", "text": m[1], "grade": m[2]}
    if l.startswith("- OK: "):
        return {"type": "ok", "text": l[6:]}
    if l.startswith("- **WARNING:** "):
        return {"type": "warn", "text": l[15:]}
    if l.startswith("- **FAIL:** "):
        return {"type": "fail", "text": l[12:]}
    if l.startswith("- "):
        return {"type": "info", "text": l[2:]}
    return None


# ---------------------------------------------------------------- drawing ----

def seg(t, fg=FG, bg=None, bold=False):
    return (t, fg, bg, bold)


BADGE = {
    "PERFECT": (BLACK, CYAN),
    "EXCELLENT": (BLACK, GREEN),
    "GOOD": (BLACK, GREEN),
    "ACCEPTABLE": (BLACK, YELLOW),
    "FAIL": (WHITE, RED),
}


class Console:
    """Collects lines in the same formats as src/ui.rs."""

    def __init__(self):
        self.lines = []

    def raw(self, *segs):
        self.lines.append(list(segs))

    def header(self, t):
        self.raw()
        self.raw(seg(f"== {t} ==", BCYAN, bold=True))

    def entry(self, e):
        k, t = e["type"], e.get("text", "")
        if k == "info":
            self.raw(seg("[i]", CYAN), seg(" " + t))
        elif k == "ok":
            self.raw(seg("[ OK ]", BLACK, GREEN), seg(" " + t))
        elif k == "warn":
            self.raw(seg("[WARN]", BLACK, YELLOW), seg(" " + t))
        elif k == "fail":
            self.raw(seg("[FAIL]", WHITE, RED, True), seg(" " + t))
        elif k == "hint":
            self.raw(seg("       "), seg("->", YELLOW), seg(" " + t))
        elif k == "value":
            self.raw(seg("       "), seg(f"{e['key'] + ':':<22}", DIM), seg(" " + t))
        elif k == "explain":
            self.raw(seg("       "), seg("i", CYAN), seg(" " + t, DIM))
        elif k == "note":
            self.raw(seg("       " + t))
        elif k == "native":
            self.raw(seg(t, DIM))
        elif k == "result":
            fg, bg = BADGE.get(e["grade"], (BLACK, GREEN))
            self.raw(seg("[i]", CYAN), seg(f" {t}: "), seg(f" {e['grade']} ", fg, bg))
        elif k == "dump":
            self.dump(e, None)

    def dump(self, e, max_rows):
        title = e["key"]
        if "(0x000-0x1ff)" in title:
            title += " (512 bytes)"
        self.raw(seg("       "), seg(title, CYAN))
        rows = e["text"].splitlines()
        for r in rows[:max_rows] if max_rows else rows:
            self.raw(seg("       "), seg(r, DIM))

    def wrapped(self):
        """Hard-wrap at COLS like a terminal does."""
        out = []
        for line in self.lines:
            cur, n = [], 0
            for t, fg, bg, b in line:
                while t:
                    if n == COLS:
                        out.append(cur)
                        cur, n = [], 0
                    piece, t = t[: COLS - n], t[COLS - n:]
                    cur.append((piece, fg, bg, b))
                    n += len(piece)
            out.append(cur)
        return out

    def save(self, path):
        while self.lines and not self.lines[0]:
            self.lines.pop(0)
        rows = self.wrapped()
        img = Image.new("RGB", (int(PAD * 2 + CW * COLS), PAD * 2 + LH * len(rows)), BG)
        d = ImageDraw.Draw(img)
        for i, row in enumerate(rows):
            x, y = PAD, PAD + i * LH
            for t, fg, bg, bold in row:
                tw = CW * len(t)
                if bg:
                    d.rectangle([x, y, x + tw, y + LH - 1], fill=bg)
                d.text((x, y + 1), t, font=FONT, fill=fg)
                if bold:
                    d.text((x + 0.6, y + 1), t, font=FONT, fill=fg)
                x += tw
        img.save(path, optimize=True)
        print(path, img.size, len(rows), "rows")


# ---------------------------------------------------------------- images -----

def section(report, prefix):
    for s in report["sections"]:
        if s["title"].startswith(prefix):
            return s
    sys.exit(f"Report has no '{prefix}' section: export it from a Full check on a working card.")


def draw_diagnose(report, out):
    c = Console()
    for prefix in ("Step 2/5", "Step 3/5", "Step 4/5", "Step 5/5"):
        s = section(report, prefix)
        c.header(s["title"])
        for e in s["entries"]:
            c.entry(e)
    c.save(os.path.join(out, "diagnose.png"))


def draw_firmware(report, out):
    c = Console()
    s = section(report, "Firmware details")
    c.header(s["title"])
    entries = s["entries"]
    for e in entries:
        if e["type"] == "dump":
            break
        c.entry(e)
    for e in entries:
        if e["type"] == "dump" and "configuration space" in e["key"] and "Shadow" not in e["key"]:
            c.dump(e, CONFIG_DUMP_ROWS)
            break
    c.save(os.path.join(out, "firmware.png"))


def progress_line(stress):
    """Estimate the last live progress line from the stress test's totals."""
    v = {e.get("key"): e["text"] for e in stress["entries"] if e["type"] == "value"}
    running = next((e["text"] for e in stress["entries"] if e["text"].startswith("Running for ")), "")
    m = re.search(r"(\d+) s", running)
    secs = int(m[1]) if m else 60
    duration = float(v.get("duration", f"{secs} s").split()[0])
    reads = int(v.get("total reads", "0"))
    shown = int(reads * secs / duration) if duration else reads
    failed = v.get("failed reads", "0").split()[0]
    mbps = float(v.get("throughput", "0 MB/s").split()[0])
    return f"  {secs:>5} / {secs} s   reads {shown:>7}   failed {failed:>5}   {mbps:>7.1f} MB/s   "


def draw_benchmarks(report, out):
    c = Console()
    titles = [s["title"] for s in report["sections"]]
    start = titles.index(section(report, "MemProcFS initialization")["title"])
    for s in report["sections"][start:]:
        if s["title"] in ("Diagnosis", "Notes"):
            continue
        c.header(s["title"])
        skip_explain = False
        for e in s["entries"]:
            if e["type"] == "native" and e["text"].startswith("[SYMBOL]"):
                skip_explain = True
                continue
            if skip_explain and e["type"] == "explain":
                skip_explain = False
                continue
            skip_explain = False
            if s["title"] == "Summary" and e["type"] == "result" and e["text"] == "Overall result":
                c.raw()
            c.entry(e)
            if s["title"].startswith("Stress test") and e["type"] == "info" and e["text"].startswith("Running for "):
                c.raw(seg("Press 'Q' to stop early", YELLOW))
                c.raw(seg(progress_line(s)))
        if s["title"] == "Summary":
            break
    c.save(os.path.join(out, "benchmarks.png"))


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    report = read_report(sys.argv[1])
    out = sys.argv[2] if len(sys.argv) > 2 else os.path.join(
        os.path.dirname(os.path.abspath(__file__)), "..", "docs", "images"
    )
    # Check every section first, so an unsuitable report writes nothing.
    for prefix in ("Step 2/5", "Step 3/5", "Step 4/5", "Step 5/5", "Firmware details",
                   "MemProcFS initialization", "Latency test", "Throughput test",
                   "Stress test", "Summary"):
        section(report, prefix)
    os.makedirs(out, exist_ok=True)
    print(f"DMA Doctor v{report['version']} report")
    draw_diagnose(report, out)
    draw_firmware(report, out)
    draw_benchmarks(report, out)


if __name__ == "__main__":
    main()
