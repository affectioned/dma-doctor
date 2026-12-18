//! Step-by-step hardware diagnosis of a PCILeech-compatible FPGA card.
//!
//! The order narrows the fault down from the outside in:
//!   1. native libraries present and loadable
//!   2. FT60x USB bridge visible to the OS (cable / port / power / driver)
//!   3. LeechCore can talk to the FPGA (firmware / bitstream)
//!   4. PCIe link to the target is up (seating / BIOS / target powered)
//!   5. raw DMA reads of target RAM succeed (IOMMU / link stability)
//!
//! None of these steps needs the target OS to be analysed, so they also work
//! when MemProcFS cannot identify the target (e.g. a Linux target).

use crate::firmware;
use crate::leechcore::{self as lc, LcDevice, LcLib};
use crate::native::{self, NativeLibs};
use crate::ui::{self, Grade};
use crate::usb;

#[derive(Debug, Clone, Default)]
pub struct CardInfo {
    pub board: String,
    pub fpga_id: u64,
    pub version: (u64, u64),
    pub device_id: u64,
    pub tiny_algo: bool,
    pub addr_max: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Everything at the hardware level works.
    Healthy,
    /// Works, but with warnings worth looking at.
    HealthyWithWarnings,
    /// The FPGA answers over USB but the PCIe link to the target is down.
    PcieLinkDown,
    /// The FPGA answered and the link is up but DMA reads fail.
    DmaReadsFail,
    /// Could not reach the FPGA at all.
    NoFpga,
    /// Libraries are missing / not loadable.
    Setup,
}

impl Verdict {
    pub fn grade(self) -> Grade {
        match self {
            Verdict::Healthy => Grade::Perfect,
            Verdict::HealthyWithWarnings => Grade::Acceptable,
            _ => Grade::Fail,
        }
    }
    pub fn can_continue(self) -> bool {
        matches!(self, Verdict::Healthy | Verdict::HealthyWithWarnings)
    }
}

pub struct Diagnosis {
    pub verdict: Verdict,
    pub card: Option<CardInfo>,
}

fn is_fpga(device: &str) -> bool {
    device.trim().to_ascii_lowercase().starts_with("fpga")
}

/// Add a parameter to a LeechCore connection string (`fpga` -> `fpga://k=v`).
pub fn with_param(device: &str, param: &str) -> String {
    if device.contains("://") {
        format!("{device},{param}")
    } else {
        format!("{device}://{param}")
    }
}

pub fn lc_verbosity(level: u8) -> u32 {
    let mut v = lc::LC_CONFIG_PRINTF_ENABLED;
    if level >= 1 {
        v |= lc::LC_CONFIG_PRINTF_V;
    }
    if level >= 2 {
        v |= lc::LC_CONFIG_PRINTF_VV;
    }
    if level >= 3 {
        v |= lc::LC_CONFIG_PRINTF_VVV;
    }
    v
}

/// `full_firmware` adds the "Firmware details" section (config space, registers).
pub fn run(libs: &NativeLibs, device: &str, verbose: u8, full_firmware: bool) -> Diagnosis {
    let mut warnings = 0u32;

    // ---- 1. libraries --------------------------------------------------
    ui::header("Step 1/5 · Native libraries");
    ui::kv("library folder", libs.dir.display());
    if !native::check_companions(libs) && is_fpga(device) {
        return Diagnosis {
            verdict: Verdict::Setup,
            card: None,
        };
    }
    let lib = match LcLib::load(&libs.leechcore) {
        Ok(l) => l,
        Err(e) => {
            native::explain_load_error(&libs.leechcore, &e);
            return Diagnosis {
                verdict: Verdict::Setup,
                card: None,
            };
        }
    };
    ui::ok("LeechCore loaded");

    // ---- 2. USB --------------------------------------------------------
    ui::header("Step 2/5 · USB connection (FTDI FT60x bridge)");
    let usb_devices = if is_fpga(device) {
        scan_usb(&mut warnings)
    } else {
        ui::info(format!(
            "Device '{device}' is not an FPGA connection — skipping USB check."
        ));
        None
    };

    // ---- 3. FPGA -------------------------------------------------------
    ui::header("Step 3/5 · Connect to FPGA");
    ui::info(format!("Opening '{device}'…"));
    let verbosity = lc_verbosity(verbose.max(1));
    let opened = ui::capture_native(|| lib.open(device, verbosity));
    let dev = match opened {
        Ok(d) => d,
        Err(e) => {
            if let Some(t) = &e.user_text {
                ui::kv("LeechCore says", t);
            }
            return diagnose_open_failure(
                &lib,
                device,
                verbosity,
                usb_devices.as_deref(),
                full_firmware,
            );
        }
    };
    ui::ok(format!(
        "Connected (device type: {})",
        if dev.device_name.is_empty() {
            "?"
        } else {
            &dev.device_name
        }
    ));
    ui::kv(
        "LeechCore version",
        format!(
            "{}.{}.{}",
            dev.option(lc::LC_OPT_CORE_VERSION_MAJOR).unwrap_or(0),
            dev.option(lc::LC_OPT_CORE_VERSION_MINOR).unwrap_or(0),
            dev.option(lc::LC_OPT_CORE_VERSION_REVISION).unwrap_or(0)
        ),
    );
    let card = if is_fpga(device) {
        Some(read_card_info(&dev))
    } else {
        None
    };
    if let Some(c) = &card {
        print_card(c);
        warnings += check_card(c);
        firmware::summary(&dev, c.version.0, full_firmware);
    }

    // ---- 4. PCIe link --------------------------------------------------
    ui::header("Step 4/5 · PCIe link to target");
    match &card {
        Some(c) if c.device_id == 0 => {
            // LeechCore normally refuses to open without a device ID; seeing 0
            // here means the user passed pcienotconnected/bdf themselves.
            ui::fail("FPGA reports no PCIe device ID — the target has not enumerated the card.");
            pcie_down_hints();
            return Diagnosis {
                verdict: Verdict::PcieLinkDown,
                card,
            };
        }
        Some(c) => ui::ok(format!(
            "Link up, card enumerated by target at {}",
            lc::fmt_bdf(c.device_id)
        )),
        None => ui::info("Not an FPGA device — skipped."),
    }

    // ---- 5. raw DMA read ----------------------------------------------
    ui::header("Step 5/5 · Raw DMA read of target memory");
    let reads_ok = raw_read_check(&dev, &mut warnings);
    if full_firmware && let Some(c) = &card {
        firmware::details(&dev, c.version.0);
    }
    // Closing the device makes LeechCore print its read statistics.
    ui::capture_native(|| drop(dev));
    if !reads_ok {
        return Diagnosis {
            verdict: Verdict::DmaReadsFail,
            card,
        };
    }

    let verdict = if warnings == 0 {
        Verdict::Healthy
    } else {
        Verdict::HealthyWithWarnings
    };
    Diagnosis { verdict, card }
}

fn scan_usb(warnings: &mut u32) -> Option<Vec<usb::UsbDevice>> {
    match usb::scan() {
        Err(e) => {
            ui::warn(format!("Could not scan USB devices: {e}"));
            None
        }
        Ok(list) if list.is_empty() => {
            ui::warn("No FTDI FT600/FT601 USB device found.");
            ui::hint(
                "Expected for boards with a different USB chip or custom USB IDs; otherwise the",
            );
            ui::hint("card is not visible over USB at all (see Step 3 for what to check).");
            *warnings += 1;
            Some(list)
        }
        Ok(list) => {
            for d in &list {
                ui::ok(format!(
                    "{} found: {}",
                    usb::chip_name(d.pid),
                    d.description
                ));
                if let Some(drv) = &d.driver {
                    ui::kv("driver", drv);
                }
                if let Some(speed) = d.speed_mbps {
                    let label = match speed {
                        s if s >= 5000 => format!("{s} Mbit/s (USB 3)"),
                        480 => "480 Mbit/s (USB 2.0!)".to_string(),
                        s => format!("{s} Mbit/s"),
                    };
                    ui::kv("link speed", label);
                    if speed < 5000 {
                        *warnings += 1;
                        ui::warn(
                            "The card is connected at USB 2.0 speed — throughput will be ~10x lower.",
                        );
                        ui::hint(
                            "Use a USB 3 (blue / SS) port directly on the motherboard, not a hub or front panel.",
                        );
                        ui::hint(
                            "Use a short, data-capable USB 3 cable; try flipping USB-C connectors.",
                        );
                    }
                }
                if let Some(false) = d.accessible {
                    *warnings += 1;
                    ui::warn("No permission to open the USB device node.");
                    ui::hint(
                        "Run with sudo, or install the udev rule: sudo cp packaging/99-pcileech-ft601.rules /etc/udev/rules.d/",
                    );
                    ui::hint(
                        "then: sudo udevadm control --reload-rules && sudo udevadm trigger, and replug the card.",
                    );
                }
                if let Some(p) = &d.problem {
                    *warnings += 1;
                    ui::warn(p);
                    #[cfg(windows)]
                    ui::hint(
                        "Install the FTDI D3XX driver (https://ftdichip.com/drivers/d3xx-drivers/) and replug.",
                    );
                }
            }
            Some(list)
        }
    }
}

fn read_card_info(dev: &LcDevice) -> CardInfo {
    let fpga_id = dev.option(lc::LC_OPT_FPGA_FPGA_ID).unwrap_or(u64::MAX);
    CardInfo {
        board: if fpga_id == u64::MAX {
            "unknown".into()
        } else {
            lc::fpga_board_name(fpga_id).into()
        },
        fpga_id,
        version: (
            dev.option(lc::LC_OPT_FPGA_VERSION_MAJOR).unwrap_or(0),
            dev.option(lc::LC_OPT_FPGA_VERSION_MINOR).unwrap_or(0),
        ),
        device_id: dev.option(lc::LC_OPT_FPGA_DEVICE_ID).unwrap_or(0),
        tiny_algo: dev.option(lc::LC_OPT_FPGA_ALGO_TINY).unwrap_or(0) != 0,
        addr_max: dev.option(lc::LC_OPT_CORE_ADDR_MAX).unwrap_or(0),
    }
}

fn print_card(c: &CardInfo) {
    ui::kv("board profile", format!("{} (id {})", c.board, c.fpga_id));
    ui::kv(
        "firmware version",
        format!("v{}.{}", c.version.0, c.version.1),
    );
    ui::kv(
        "PCIe device id",
        if c.device_id == 0 {
            "none".into()
        } else {
            lc::fmt_bdf(c.device_id)
        },
    );
    ui::kv(
        "read algorithm",
        if c.tiny_algo { "TINY (slow)" } else { "normal" },
    );
    if c.addr_max != 0 {
        ui::kv(
            "max phys address",
            format!("{:#x} (~{})", c.addr_max, ui::fmt_bytes(c.addr_max)),
        );
    }
}

/// Warnings about an otherwise working card. Returns the warning count.
fn check_card(c: &CardInfo) -> u32 {
    let mut w = 0;
    if c.tiny_algo {
        w += 1;
        ui::warn("TINY PCIe TLP read algorithm is active — reads will be much slower.");
        ui::hint(
            "The firmware or LeechCore fell back to small TLPs. This usually means the firmware's",
        );
        ui::hint(
            "max read request / completion handling is broken. Reflash a known-good firmware.",
        );
    }
    if c.version.0 > 0 && c.version.0 < 4 {
        w += 1;
        ui::warn(format!(
            "Firmware v{}.{} is very old.",
            c.version.0, c.version.1
        ));
        ui::hint("Update to a current pcileech-fpga build for your board.");
    }
    w
}

/// After a failed open, find out *where* it failed.
fn diagnose_open_failure(
    lib: &LcLib,
    device: &str,
    verbosity: u32,
    usb: Option<&[usb::UsbDevice]>,
    full_firmware: bool,
) -> Diagnosis {
    ui::fail("LeechCore could not open the device.");
    if !is_fpga(device) {
        ui::hint("Check the connection string syntax: https://github.com/ufrisk/LeechCore/wiki");
        return Diagnosis {
            verdict: Verdict::NoFpga,
            card: None,
        };
    }
    let low = device.to_ascii_lowercase();
    if !(low.contains("pcienotconnected") || low.contains("nc=")) {
        // Retry without requiring a PCIe link: if this works, USB + FPGA are
        // fine and the problem is on the PCIe side.
        let probe = with_param(device, "pcienotconnected=1");
        ui::info(format!(
            "Retrying as '{probe}' to test the FPGA without a PCIe link…"
        ));
        let r = ui::capture_native(|| lib.open(&probe, verbosity));
        if let Ok(dev) = r {
            let card = read_card_info(&dev);
            ui::ok("The FPGA answers over USB — USB cable, driver and firmware are alive.");
            print_card(&card);
            // The PHY state shows how far link training got: useful when it is down.
            firmware::summary(&dev, card.version.0, full_firmware);
            ui::header("Step 4/5 · PCIe link to target");
            ui::fail("PCIe link is DOWN — the target computer has not enumerated the card.");
            pcie_down_hints();
            if full_firmware {
                firmware::details(&dev, card.version.0);
            }
            ui::capture_native(|| drop(dev));
            return Diagnosis {
                verdict: Verdict::PcieLinkDown,
                card: Some(card),
            };
        }
    }
    ui::fail("The FPGA does not answer at all.");
    let usb_seen = usb.map(|l| !l.is_empty());
    match usb_seen {
        Some(false) => {
            ui::hint("The USB bridge is not visible to this computer:");
            ui::hint(
                "• Most cards are powered by the target's PCIe slot — the TARGET PC must be ON.",
            );
            ui::hint(
                "• Plug the USB cable into the card's data port (some boards have a separate JTAG/power port).",
            );
            ui::hint("• Try another USB 3 cable and another port (rear motherboard port, no hub).");
            ui::hint("• Check the card's LEDs: no LEDs usually means no power / dead board.");
        }
        Some(true) => {
            ui::hint("The USB bridge is visible, but the FPGA behind it does not respond:");
            ui::hint("• The FPGA bitstream may be missing/corrupt — reflash the firmware.");
            ui::hint(
                "• Firmware for a different board was flashed (check the exact model, e.g. 35T vs 75T).",
            );
            ui::hint(
                "• Another program (MemProcFS, pcileech, a game tool) may already hold the device — close it.",
            );
            ui::hint(
                "• Unplug the USB cable for 10 s and power-cycle the target to reset the FPGA.",
            );
        }
        None => {
            ui::hint("• Is the target PC powered on (most cards draw power from its PCIe slot)?");
            ui::hint("• Is the USB cable in the card's data port, on a USB 3 port of this PC?");
            ui::hint("• Is the FT601 driver installed and no other program using the card?");
            ui::hint("• If all of that is fine, the firmware may be corrupt — reflash it.");
        }
    }
    ui::hint("Re-run with -vv for LeechCore's detailed log.");
    Diagnosis {
        verdict: Verdict::NoFpga,
        card: None,
    }
}

fn pcie_down_hints() {
    ui::hint("• Is the target PC powered on and past POST? (the link trains during boot)");
    ui::hint("• Reseat the card; try another PCIe slot. M.2 adapters/risers are a frequent cause.");
    ui::hint(
        "• In the target BIOS: disable ASPM / PCIe power saving; try forcing the slot to Gen1/Gen2.",
    );
    ui::hint("• Try a cold boot of the target with the card already inserted.");
    ui::hint(
        "• Firmware built for another board or with broken PCIe core settings will never link up.",
    );
    ui::hint(
        "• On some boards a jumper/switch selects PCIe vs. USB power — check the board's manual.",
    );
}

/// Read a handful of low physical pages that are RAM on every PC.
fn raw_read_check(dev: &LcDevice, warnings: &mut u32) -> bool {
    const PAGES: &[u64] = &[
        0x1000, 0x2000, 0x8000, 0x10000, 0x90000, 0x100000, 0x200000, 0x1000000,
    ];
    let mut buf = vec![0u8; 0x1000];
    let (mut ok, mut all_ff, mut all_zero) = (0usize, 0usize, 0usize);
    for &pa in PAGES {
        buf.fill(0xcc);
        if dev.read(pa, &mut buf) {
            ok += 1;
            if buf.iter().all(|&b| b == 0xff) {
                all_ff += 1;
            } else if buf.iter().all(|&b| b == 0) {
                all_zero += 1;
            }
        }
    }
    ui::kv("pages read", format!("{ok}/{}", PAGES.len()));
    if ok == 0 {
        ui::fail("Every DMA read failed even though the link is up.");
        iommu_hints();
        ui::hint("• An unstable link (bad riser / adapter / slot) can also drop every completion.");
        ui::hint(
            "• Try a different read algorithm: -d \"fpga://algo=1\" (tiny) or \"fpga://algo=2\" (sync).",
        );
        return false;
    }
    if all_ff == ok {
        ui::fail(
            "All pages read back as 0xFF — the target is not answering DMA reads with real data.",
        );
        iommu_hints();
        return false;
    }
    if ok < PAGES.len() {
        *warnings += 1;
        ui::warn("Some DMA reads failed — the link may be unstable.");
        ui::hint("Reseat the card, avoid risers/adapters, and run the stress test.");
    } else if all_zero == ok {
        *warnings += 1;
        ui::warn("All sampled pages were zero — unusual; DMA may be filtered.");
        iommu_hints();
    } else {
        ui::ok("DMA reads return real data.");
    }
    true
}

fn iommu_hints() {
    ui::hint("• The target may block DMA with an IOMMU: disable VT-d / AMD-Vi (IOMMU) in BIOS,");
    ui::hint("  and on Windows check 'Kernel DMA Protection' (msinfo32) and Core Isolation / VBS.");
}

/// Print the final diagnosis summary.
pub fn summarize(d: &Diagnosis) {
    ui::header("Diagnosis");
    let text = match d.verdict {
        Verdict::Healthy => "Card hardware looks healthy.",
        Verdict::HealthyWithWarnings => "Card works, but see the warnings above.",
        Verdict::PcieLinkDown => "USB side OK, PCIe link to the target is down.",
        Verdict::DmaReadsFail => "Card is connected but cannot read target memory.",
        Verdict::NoFpga => "Cannot communicate with the FPGA.",
        Verdict::Setup => "Software setup problem (libraries) — fix this first.",
    };
    if let Some(c) = &d.card {
        ui::kv(
            "board",
            format!("{} · firmware v{}.{}", c.board, c.version.0, c.version.1),
        );
    }
    ui::note(text);
    ui::result("Hardware diagnosis", d.verdict.grade());
}
