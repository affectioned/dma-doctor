# Changelog

Each release's section is copied into its GitHub release notes under "What's new"
by `scripts/release-notes.sh`. Add a `## vX.Y.Z` section before tagging.

## v1.2.2

- The stress test's slowest-read explanation now matches the measurement: a read well above the expected time (but under the 2 s stall limit) is called out as a brief USB or system delay instead of being described as expected.
- The gen2 line in Firmware details is split in two: the plain-language status, and the raw PHY bits on their own line.

## v1.2.1

- **Full check includes firmware details.** The menu's Full check and `dma-doctor all` now run the whole firmware section: decoded config space, PHY state, LeechCore settings, shadow config space and register dumps. All of it is also included in exported reports.
- **Clearer gen2 line.** It now says which side keeps the link at gen1, for example "gen1 only: the card/firmware doesn't offer gen2 (the target slot supports it)". Before, it could wrongly blame the card when the target slot was the limit.
- **Clearer config space labels.** The decoded fields are marked as the Xilinx PCIe core's own config space, which the firmware's shadow values may override for the target. When the command register shows bus master or memory decode off, a note explains that this alone doesn't mean DMA is blocked.

## v1.2.0

- **Firmware details in every diagnosis:** the PCIe vendor/device and subsystem IDs the firmware presents, whether that is the stock Xilinx `10ee:0666`, and the PHY link state. LeechCore's device line, e.g. `[300,25,500] [v4.13,b500] [ASYNC,NORM,FWCUST]`, is explained in plain language.
- **New `firmware` command** and **Firmware details** menu option. It decodes the config space (IDs, class, BARs, capability lists, device serial number, max vs current link) and the PHY state. It also shows LeechCore's timing settings and the shadow config space, plus hex dumps of the FPGA core, PCIe and DRP registers.
- **Read-only:** only LeechCore's read commands are used. It also works when the PCIe link is down. Requires firmware v4 or newer.

## v1.1.2

- Report lines that look alarming but are expected now get an explanation: LeechCore's `ur=` read outcomes, MemProcFS's symbol download message, and the stress test's slowest read.
- Windows no longer lists the FT601 twice (USB composite parent plus FTDI interface).
- CI runs the unit tests.

## v1.1.1

- Releases stay unsigned: code signing needs a verified publisher identity. The README explains this and adds a privacy note.

## v1.1.0

- **Shareable reports:** `--report FILE` (Markdown, or JSON for `.json`) and the menu's **Export last report** save every check, including LeechCore/MemProcFS's own output, e.g. to paste into an issue or an LLM.
- The Microsoft symbol server is off by default, so MemProcFS no longer stops at Microsoft's license dialog. `--symbol-server` and a menu toggle turn it on.
- The stress test always stops after `--stress-secs` (default 60 s); Q still ends it early.
- Readable USB device names, Windows version info, and screenshots in the README.

## v1.0.0

- First release: a Rust rewrite of Lone's DMA Test Tool for Windows and Linux, with a step-by-step hardware diagnosis (libraries, USB, FPGA, PCIe link, raw DMA), latency, throughput and stress tests, MemProcFS 5.19, and single-file and portable downloads.
