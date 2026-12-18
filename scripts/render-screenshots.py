"""Render the README screenshots (docs/images/*.png) as terminal-style images.

The values below are copied by hand from the exported report
(`--report` / menu "Export last report") of a real Full check on an Enigma X1
(DMA Doctor v1.2.2). The line formats match src/ui.rs (header, [i], [ OK ],
key/value, explanation, native, grade badge) and the colours are the Windows
Terminal "Campbell" scheme. The stress test's progress line is an estimate:
reports only keep the final totals.

To refresh the images for a new version: run a Full check on a card, export
the report, update the values below, then run

    python scripts/render-screenshots.py            # writes docs/images
    python scripts/render-screenshots.py OUT_DIR

Requires Pillow (pip install pillow).
"""
import os
import sys
from PIL import Image, ImageDraw, ImageFont

OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "..", "docs", "images"
)
COLS = 112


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
LH = 21
PAD = 14

BG = (12, 12, 12)
FG = (204, 204, 204)
DIM = (128, 128, 128)
CYAN = (58, 150, 221)
BCYAN = (97, 214, 214)
GREEN = (19, 161, 14)
YELLOW = (193, 156, 0)
BLACK = (12, 12, 12)

# A line is a list of (text, fg, bg, bold) segments.
def seg(t, fg=FG, bg=None, bold=False):
    return (t, fg, bg, bold)

class Console:
    def __init__(self):
        self.lines = []
    def raw(self, *segs):
        self.lines.append(list(segs))
    def blank(self):
        self.raw()
    def header(self, t):
        self.blank()
        self.raw(seg(f"== {t} ==", BCYAN, bold=True))
    def info(self, m):
        self.raw(seg("[i]", CYAN), seg(" " + m))
    def ok(self, m):
        self.raw(seg("[ OK ]", BLACK, GREEN), seg(" " + m))
    def kv(self, k, v):
        self.raw(seg("       "), seg(f"{k + ':':<22}", DIM), seg(" " + v))
    def explain(self, t):
        self.raw(seg("       "), seg("i", CYAN), seg(" " + t, DIM))
    def native(self, t):
        self.raw(seg(t, DIM))
    def result(self, name, grade):
        bg = {"PERFECT": CYAN, "GOOD": GREEN, "EXCELLENT": GREEN}[grade]
        self.raw(seg("[i]", CYAN), seg(f" {name}: "), seg(f" {grade} ", BLACK, bg))
    def dump_title(self, t):
        self.raw(seg("       "), seg(t, CYAN))
    def dump_line(self, t):
        self.raw(seg("       "), seg(t, DIM))

    def wrapped(self):
        """Hard-wrap at COLS like a terminal does."""
        out = []
        for line in self.lines:
            cur, n = [], 0
            for t, fg, bg, b in line:
                while t:
                    room = COLS - n
                    if room == 0:
                        out.append(cur)
                        cur, n = [], 0
                        room = COLS
                    piece, t = t[:room], t[room:]
                    cur.append((piece, fg, bg, b))
                    n += len(piece)
            out.append(cur)
        return out

    def save(self, path):
        rows = self.wrapped()
        w = int(PAD * 2 + CW * COLS)
        h = PAD * 2 + LH * len(rows)
        img = Image.new("RGB", (w, h), BG)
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


# ---- 1. hardware diagnosis (Steps 2-5 with the firmware summary) -----------
c = Console()
c.header("Step 2/5 · USB connection (FTDI FT60x bridge)")
c.ok("FT601 found: FTDI FT601 USB 3.0 Bridge Device")
c.kv("driver", "FTDIBUS3")
c.header("Step 3/5 · Connect to FPGA")
c.info("Opening 'fpga'…")
c.native("DEVICE: FPGA: Enigma X1 PCIe gen1 x1 [300,25,500] [v4.13,b500] [ASYNC,NORM,FWCUST]")
c.explain("[300,25,500]: LeechCore's read, write and probe delays in µs (300 / 25 / 500). [v4.13,b500]: "
          "firmware v4.13, card enumerated by the target at b5:00.0. [ASYNC,NORM,FWCUST]: ASYNC = "
          "asynchronous read engine (fast); NORM = normal read algorithm; FWCUST = firmware uses a "
          "custom PCIe vendor/device ID, not the stock 10ee:0666.")
c.ok("Connected (device type: fpga)")
c.kv("LeechCore version", "2.23.5")
c.kv("board profile", "Enigma X1 (id 9)")
c.kv("firmware version", "v4.13")
c.kv("PCIe device id", "b5:00.0")
c.kv("read algorithm", "normal")
c.kv("max phys address", "0x8bf800000 (~34.99 GiB)")
c.kv("firmware PCIe ID", "15b7:5011 rev 01, class 010802 (NVMe controller)")
c.kv("subsystem ID", "15b7:5011")
c.explain("Custom firmware: it presents this ID to the target instead of the stock 10ee:0666 "
          "(shown by LeechCore as FWCUST).")
c.kv("PCIe link (PHY)", "gen1 x1, link up: yes")
c.kv("gen2", "gen1 only: the card/firmware doesn't offer gen2 (the target slot supports it)")
c.explain("gen1 x1 carries about 250 MB/s, more than the FT601 USB 3 bridge (~200 MB/s), so the "
          "link is not what limits speed.")
c.header("Step 4/5 · PCIe link to target")
c.ok("Link up, card enumerated by target at b5:00.0")
c.header("Step 5/5 · Raw DMA read of target memory")
c.kv("pages read", "8/8")
c.ok("DMA reads return real data.")
c.lines.pop(0)
c.save(OUT + "/diagnose.png")

# ---- 2. firmware details ----------------------------------------------------
c = Console()
c.header("Firmware details")
c.info("Read-only: DMA Doctor only uses LeechCore's read commands here.")
c.info("Decoded from the Xilinx PCIe core's own configuration space:")
c.explain("These are the core's registers. Values the firmware sets in its shadow configuration "
          "space (below) are not merged in, and the target may be answered with those instead, so "
          "this is not necessarily what the target sees.")
c.kv("vendor:device", "15b7:5011 rev 01, class 010802 (NVMe controller)")
c.kv("subsystem", "15b7:5011")
c.kv("command / status", "0x0400 / 0x0010 (core register: memory decode off, bus master off)")
c.explain("Off here does not by itself mean DMA is blocked: PCILeech firmware issues its reads "
          "from its own logic. The raw DMA read in Step 5 shows whether reads work.")
c.kv("header type", "0x00")
c.kv("BAR0", "0x71ffc004 (memory 64-bit)")
c.kv("capability @0x040", "Power Management (id 0x1)")
c.kv("capability @0x050", "MSI (id 0x5)")
c.kv("capability @0x070", "PCI Express (id 0x10)")
c.kv("capability @0x0b0", "MSI-X (id 0x11)")
c.kv("capability @0x100", "Advanced Error Reporting (id 0x1)")
c.kv("link (config space)", "max gen1 x1, current gen1 x1")
c.kv("PHY", "link up yes, gen1 x1 (initial width code 1), lane reversal 0")
c.kv("PHY LTSSM state", "0x16 (L0: link active)")
c.kv("gen2", "gen1 only: the card/firmware doesn't offer gen2 (the target slot supports it)")
c.kv("gen2 PHY bits", "link gen2-capable: no, target advertises gen2: yes")
c.kv("hot reset received", "no")
c.kv("LeechCore delays (µs)", "read 300, write 25, probe read 500, probe write 150")
c.kv("LeechCore transfer limits", "max RX 114688 bytes, max TX 1008 bytes, probe max pages 1024, retry on error 1")
c.kv("shadow config space", "129 non-zero byte(s) set by the firmware")
c.dump_title("PCIe configuration space, Xilinx core's own (0x000-0x1ff) (512 bytes)")
for l in [
    "0000  b7 15 11 50 00 04 10 00 01 02 08 01 10 00 00 00  ...P............",
    "0010  04 c0 ff 71 00 00 00 00 00 00 00 00 00 00 00 00  ...q............",
    "0020  00 00 00 00 00 00 00 00 00 00 00 00 b7 15 11 50  ...............P",
    "0030  00 00 00 00 40 00 00 00 00 00 00 00 ff 01 00 00  ....@...........",
    "0040  01 50 02 c0 00 00 00 64 00 00 00 00 00 00 00 00  .P.....d........",
    "0050  05 70 8a 00 00 00 00 00 00 00 00 00 00 00 00 00  .p..............",
    "0070  10 b0 01 00 a0 0f 00 00 10 28 09 00 11 6c 23 00  .........(...l#.",
]:
    c.dump_line(l)
c.lines.pop(0)
c.save(OUT + "/firmware.png")

# ---- 3. MemProcFS, benchmarks, summary --------------------------------------
c = Console()
c.header("MemProcFS initialization")
c.info("Starting vmm with: -device fpga -waitinitialize -norefresh -printf -disable-symbolserver")
c.native("Initialized 64-bit Windows 10.0.26100")
c.ok("DMA initialization")
c.kv("vmm version", "5.19.6")
c.info("Retrieving physical memory map…")
c.ok("Memory map: 5 ranges, 31.75 GiB of RAM")
c.info("Locating process explorer.exe…")
c.ok("Process explorer.exe found (PID 9420)")
c.ok("Enumerated 387 modules")
c.header("Latency test · 4 KiB reads · 10 s")
for k, v in [("total reads", "49989"), ("failed reads", "0 (0.000%)"), ("reads / second", "4999"),
             ("fastest read", "143 µs"), ("slowest read", "735 µs"), ("average read", "200 µs")]:
    c.kv(k, v)
c.result("Latency test", "GOOD")
c.header("Throughput test · 16 MiB reads · 10 s")
for k, v in [("total reads", "119"), ("failed reads", "0 (0.000%)"), ("data read", "1.86 GiB"),
             ("throughput", "199.6 MB/s")]:
    c.kv(k, v)
c.result("Throughput test", "PERFECT")
c.header("Stress test · 16 MiB reads × 8 threads")
c.info("Running for 60 s…")
c.raw(seg("Press 'Q' to stop early", YELLOW))
c.raw(seg("     60 / 60 s   reads     714   failed     0     199.7 MB/s   "))
c.info("Ending test…")
for k, v in [("duration", "60.7 s"), ("total reads", "722"), ("failed reads", "0"),
             ("throughput", "199.7 MB/s"), ("slowest read", "694.28 ms")]:
    c.kv(k, v)
c.explain("8 threads share 200 MB/s, so a single 16 MiB read takes about 672 ms. The slowest read "
          "is in line with that; only reads over 2 s count as stalls.")
c.result("Stress test", "PERFECT")
c.header("Summary")
c.result("Hardware diagnosis", "PERFECT")
c.result("Latency test", "GOOD")
c.result("Throughput test", "PERFECT")
c.result("Stress test", "PERFECT")
c.blank()
c.result("Overall result", "GOOD")
c.lines.pop(0)
c.save(OUT + "/benchmarks.png")
