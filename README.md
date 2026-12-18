# DMA Doctor

A cross-platform (Windows + Linux) tester and troubleshooter for
**PCILeech-compatible FPGA DMA cards**, built on
[MemProcFS / LeechCore](https://github.com/ufrisk/MemProcFS) 5.19.

It answers two questions:

1. **Is my card working — and if not, *where* does it break?** USB cable, driver,
   FPGA firmware, PCIe link, or the target blocking DMA.
2. **How good is it?** 4 KiB read latency, 16 MiB throughput, and an 8-thread stress test.

> [!WARNING]
> **Disclaimer — educational and research purposes only.**
> This software is meant for learning about PCIe DMA, hardware debugging and
> memory forensics. Only use it on computers and hardware you own or are
> explicitly authorised to test. Using DMA hardware against systems you do not
> own, or to violate software terms of service, may be illegal. The software is
> provided "AS IS", without warranty of any kind; the authors are not liable for
> any damage or misuse. See [LICENSE](LICENSE).

DMA Doctor replaces [dma-speed-test](https://github.com/affectioned/dma-speed-test), which is now archived.
Its tests are modelled on *Lone's DMA Test Tool* (C#/.NET, MIT licensed, no longer
online). The code is a from-scratch Rust implementation that adds staged hardware diagnostics.

## Screenshots

DMA Doctor v1.2.2 output, rendered from the report of a real Full check on an Enigma X1
board (firmware v4.13). Some repeated lines are left out.
[`scripts/render-screenshots.py`](scripts/render-screenshots.py) draws them from an exported
report: run a Full check on a card, export the report, then
`python scripts/render-screenshots.py dma-doctor-report-….json` (or `.md`).

Hardware diagnosis: USB, FPGA connection with the firmware summary, PCIe link and raw DMA:

![Hardware diagnosis](docs/images/diagnose.png)

Firmware details: decoded configuration space, PHY state, LeechCore settings and register dumps:

![Firmware details](docs/images/firmware.png)

MemProcFS initialization, latency, throughput and stress tests, and the summary:

![Benchmarks](docs/images/benchmarks.png)

## Quick start

1. Download the build for your OS from **Releases**:
   - **Windows:** `dma-doctor-windows-x64.zip` (recommended). Unzip it and run `dma-doctor.exe`.
     The single-file `dma-doctor-windows-x64-standalone.exe` also works, but see
     [Antivirus false positives](#antivirus-false-positives) first.
   - **Linux:** `dma-doctor-linux-x64-standalone`, then `chmod +x` it and run it with `sudo` (or install the udev rule below).
     The `.tar.gz` holds the same thing as a folder.
2. Connect the card: PCIe side in the **target** PC (powered on), USB side to a
   **USB 3** port of the PC running this tool.
3. Run it. Without arguments you get an interactive menu. Pick **Full check**.

The standalone build unpacks the MemProcFS libraries once to
`%LOCALAPPDATA%\dma-doctor\` (Windows) or `~/.cache/dma-doctor/` (Linux).

## What the diagnosis checks

| Step | Checks | Typical fixes it points you to |
|---|---|---|
| 1. Native libraries | vmm / leechcore / FT601 driver library present and loadable | missing DLLs, VC++ runtime, wrong architecture, libusb on Linux |
| 2. USB | FTDI FT600/FT601 bridge visible to the OS, driver bound, Device Manager problem codes, **USB 2 vs 3 link speed** (Linux), device permissions (Linux) | cable, port, hub, driver install, udev rule |
| 3. FPGA | LeechCore can talk to the FPGA; board profile and firmware version | power, data port, corrupt or wrong firmware, device held by another program |
| 4. PCIe link | target has enumerated the card (bus:dev.fn) | seating, risers/M.2 adapters, BIOS ASPM/Gen settings, cold boot |
| 5. Raw DMA | reads real data from low physical memory | IOMMU / VT-d / Kernel DMA Protection, unstable link |

When opening the card fails, the tool retries with LeechCore's `pcienotconnected=1`
option. If the FPGA answers then, USB and firmware are fine and the fault is on the
**PCIe side**. If it still doesn't answer, the fault is **USB, power or firmware**.

Steps 1–5 don't need the target OS to be analysed, so `diagnose` works with any target.
The latency/throughput/stress tests use MemProcFS's physical memory map and need a
Windows target.

## Command line

```
dma-doctor                     # interactive menu
dma-doctor diagnose            # hardware diagnosis only
dma-doctor test                # diagnose + latency + throughput
dma-doctor all --stress-secs 120   # full check, includes firmware details
dma-doctor usb                 # list FT60x USB devices
dma-doctor firmware --report fw.md   # firmware details for firmware developers
dma-doctor -d "fpga://algo=1" -vv diagnose --log report.txt
```

| Option | Meaning |
|---|---|
| `-d, --device` | LeechCore connection string (default `fpga`). See the [LeechCore wiki](https://github.com/ufrisk/LeechCore/wiki). |
| `-v / -vv / -vvv` | More LeechCore/MemProcFS output (`-vvv` traces every TLP). |
| `--report FILE` | Save a structured report of the run: Markdown, or JSON if `FILE` ends in `.json`. See [Sharing a report](#sharing-a-report). |
| `--log FILE` | Mirror the full console output to a plain-text file. |
| `--symbol-server` | Let MemProcFS download debug symbols from Microsoft (off by default; only needed for very new Windows builds on the target). |
| `--lib-dir DIR` | Use MemProcFS libraries from `DIR` (or set `DMA_DOCTOR_LIB_DIR`). |
| `--latency-secs`, `--throughput-secs`, `--stress-secs` | Test durations (defaults 10 / 10 / 60 s). In a terminal, Q ends the stress test early. |

Exit codes: `0` passed, `1` a test failed, `2` could not run (e.g. libraries missing).

### Grades

Grades are heuristics for FT601 (USB 3) boards. You can tune them in `src/bench.rs` (`mod limits`).

| Test | PERFECT | EXCELLENT | GOOD | ACCEPTABLE |
|---|---|---|---|---|
| Latency (avg 4 KiB read) | ≤ 120 µs | ≤ 180 µs | ≤ 250 µs | ≤ 400 µs |
| Throughput (16 MiB reads) | ≥ 180 MB/s | ≥ 140 MB/s | ≥ 100 MB/s | ≥ 50 MB/s |

Any failed reads lower the grade. More than 1 % failed reads is a FAIL. Throughput under ~45 MB/s
usually means a USB 2.0 connection.

### Firmware details

For people developing or checking their own FPGA firmware. Every diagnosis shows a short
summary: the PCIe vendor/device and subsystem IDs the firmware presents to the target,
whether it is the stock Xilinx `10ee:0666` identity, and the PHY link state (gen, width,
and whether card and target slot support gen2). LeechCore's own device line, such as
`[300,25,500] [v4.13,b500] [ASYNC,NORM,FWCUST]`, is explained in plain language.

The **Full check** (`dma-doctor all`), `dma-doctor firmware` and **Firmware details** in the
menu add a full section:

- the decoded configuration space: IDs, class, command/status, BARs, the capability and
  extended capability lists (including the device serial number), and the link's maximum
  and current speed and width;
- the PHY's LTSSM state, lane reversal and received hot reset;
- LeechCore's timing and transfer settings for the board;
- the shadow configuration space (values the firmware answers with to emulate another
  device);
- hex dumps of the configuration space and of the FPGA core, PCIe and DRP register banks.

It only uses LeechCore's read commands, so nothing on the card is changed. It also works
when the PCIe link is down, which helps when link training is the problem. Requires
firmware v4 or newer.

## Sharing a report

Every check can be exported, so you can paste the result into a GitHub issue,
a forum post, or an LLM ("what is wrong with my DMA card?"):

- **Menu:** run a check, then choose **Export last report**. It writes
  `dma-doctor-report-<time>.md` and `.json` to the current folder.
- **Command line:** `dma-doctor all --report report.md` (or `report.json`).

A report contains the tool version, host OS, settings, every step with its
values, warnings and hints, the grades, and the lines LeechCore/MemProcFS print
themselves (board, PCIe link, read statistics). It opens with a short
explanation of the tool, so an LLM has the context it needs. Your home folder is
replaced by `~`, and no host or user names are collected.

## Antivirus false positives

Microsoft Defender currently flags the **unsigned single-file** Windows build as
`Trojan:Win32/RemcosRAT.Z!MTB`. This is a machine-learning false positive. An
unsigned exe that unpacks DLLs into `%LOCALAPPDATA%` and loads them looks like a
malware dropper to the heuristic, even though here the DLLs are the official
MemProcFS libraries. The `.zip` build does the same work without unpacking anything
and is not flagged.

- Every release is built by GitHub Actions from the tagged commit, and its
  `SHA256SUMS.txt` lets you check that your download matches.
- Releases are not code-signed. Every certificate that Defender trusts requires the
  publisher's verified identity, which this project does not publish.
- You can report a detection to Microsoft yourself at
  <https://www.microsoft.com/wdsi/filesubmission> ("Incorrectly detected as malware").
- Don't turn off your antivirus. If you'd rather not add an exclusion, use the `.zip` build.

## Privacy

DMA Doctor does not send any information over the network. The only exception is
`--symbol-server`, which lets MemProcFS download debug symbols from Microsoft's
symbol server.

## Linux notes

- Install libusb: `sudo apt install libusb-1.0-0` (Debian/Ubuntu).
- Either run as root, or install the udev rule and replug the card:
  ```sh
  sudo cp packaging/99-pcileech-ft601.rules /etc/udev/rules.d/
  sudo udevadm control --reload-rules && sudo udevadm trigger
  ```

## Building from source

Requires Rust (stable, 2024 edition).

```sh
cargo build --release
# libraries next to the exe (or in ./memprocfs):
scripts/fetch-memprocfs.sh target/release          # Linux
pwsh scripts/fetch-memprocfs.ps1 -Dest target/release   # Windows
```

Single-file build with the libraries embedded:

```sh
scripts/fetch-memprocfs.sh memprocfs
DMA_DOCTOR_BUNDLE_DIR=$PWD/memprocfs cargo build --release
```

Pushing a `v*` tag runs `.github/workflows/release.yml`, which builds both
variants for Windows and Linux and publishes a GitHub Release. Its notes take
"What's new" from the tag's `## vX.Y.Z` section in [CHANGELOG.md](CHANGELOG.md), so add
that section before tagging.

## License

MIT for this project's code. See [LICENSE](LICENSE). Release packages also contain
third-party binaries under their own licenses: MemProcFS/LeechCore (AGPL-3.0,
© Ulf Frisk) and the FTDI D3XX library (FTDI license).
