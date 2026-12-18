//! Firmware details for people developing or checking FPGA firmware: the card's
//! own PCIe configuration space, the PHY link state and the raw FPGA register
//! banks, read through LeechCore's read-only commands.

use crate::leechcore::{self as lc, LcDevice, ReadCmd};
use crate::ui;

/// Vendor:device ID of the unmodified Xilinx PCIe core used by PCILeech
/// firmware. Anything else means the firmware presents a custom identity.
const XILINX_DEFAULT_ID: (u16, u16) = (0x10ee, 0x0666);
/// Bytes of the config space that LeechCore's core read fills in.
const CFG_LEN: usize = 0x200;

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

/// Decoded standard header of a type-0 configuration space.
#[derive(Debug, PartialEq, Eq)]
pub struct CfgHeader {
    pub vendor: u16,
    pub device: u16,
    pub command: u16,
    pub status: u16,
    pub revision: u8,
    pub class: u32,
    pub header_type: u8,
    pub bars: [u32; 6],
    pub sub_vendor: u16,
    pub sub_device: u16,
    pub cap_ptr: u8,
}

pub fn parse_header(cfg: &[u8]) -> Option<CfgHeader> {
    let vendor = u16_at(cfg, 0x00)?;
    if vendor == 0 || vendor == 0xffff {
        return None;
    }
    let mut bars = [0u32; 6];
    for (i, b) in bars.iter_mut().enumerate() {
        *b = u32_at(cfg, 0x10 + 4 * i)?;
    }
    Some(CfgHeader {
        vendor,
        device: u16_at(cfg, 0x02)?,
        command: u16_at(cfg, 0x04)?,
        status: u16_at(cfg, 0x06)?,
        revision: cfg[0x08],
        class: u32_at(cfg, 0x08)? >> 8,
        header_type: cfg[0x0e],
        bars,
        sub_vendor: u16_at(cfg, 0x2c)?,
        sub_device: u16_at(cfg, 0x2e)?,
        cap_ptr: cfg[0x34] & 0xfc,
    })
}

pub fn class_name(class: u32) -> &'static str {
    let (base, sub) = ((class >> 16) as u8, (class >> 8) as u8);
    match (base, sub) {
        (0x00, _) => "unclassified device",
        (0x01, 0x06) => "SATA controller",
        (0x01, 0x08) => "NVMe controller",
        (0x01, _) => "storage controller",
        (0x02, 0x00) => "Ethernet controller",
        (0x02, 0x80) => "network controller (Wi-Fi/other)",
        (0x02, _) => "network controller",
        (0x03, _) => "display controller",
        (0x04, 0x03) => "audio device",
        (0x04, _) => "multimedia controller",
        (0x05, _) => "memory controller",
        (0x06, _) => "bridge",
        (0x07, _) => "communication controller",
        (0x08, _) => "system peripheral",
        (0x0c, 0x03) => "USB controller",
        (0x0c, _) => "serial bus controller",
        (0x11, _) => "signal processing controller",
        (0xff, _) => "unassigned class",
        _ => "other",
    }
}

/// One entry of the capability lists.
#[derive(Debug, PartialEq, Eq)]
pub struct Capability {
    pub offset: usize,
    pub id: u16,
    pub extended: bool,
}

pub fn cap_name(c: &Capability) -> &'static str {
    match (c.extended, c.id) {
        (false, 0x01) => "Power Management",
        (false, 0x03) => "VPD",
        (false, 0x05) => "MSI",
        (false, 0x09) => "Vendor Specific",
        (false, 0x10) => "PCI Express",
        (false, 0x11) => "MSI-X",
        (true, 0x0001) => "Advanced Error Reporting",
        (true, 0x0002) => "Virtual Channel",
        (true, 0x0003) => "Device Serial Number",
        (true, 0x0004) => "Power Budgeting",
        (true, 0x000b) => "Vendor Specific (extended)",
        (true, 0x0018) => "Latency Tolerance Reporting",
        (true, 0x001e) => "L1 PM Substates",
        _ => "other",
    }
}

/// Walk the standard and extended capability lists (bounded, loop-safe).
pub fn capabilities(cfg: &[u8], h: &CfgHeader) -> Vec<Capability> {
    let mut out = Vec::new();
    let mut ptr = h.cap_ptr as usize;
    while ptr >= 0x40 && ptr + 2 <= cfg.len() && out.len() < 48 {
        out.push(Capability {
            offset: ptr,
            id: cfg[ptr] as u16,
            extended: false,
        });
        let next = (cfg[ptr + 1] & 0xfc) as usize;
        if next <= ptr {
            break;
        }
        ptr = next;
    }
    let mut ptr = 0x100usize;
    let mut n = 0;
    while let Some(hdr) = u32_at(cfg, ptr) {
        if hdr == 0 || hdr == 0xffff_ffff || n >= 48 {
            break;
        }
        out.push(Capability {
            offset: ptr,
            id: (hdr & 0xffff) as u16,
            extended: true,
        });
        let next = (hdr >> 20) as usize & !3;
        if next <= ptr {
            break;
        }
        ptr = next;
        n += 1;
    }
    out
}

/// (speed generation, lane width) from a PCIe Link Capabilities or Link Status value.
fn link_fields(v: u32) -> (u32, u32) {
    (v & 0xf, (v >> 4) & 0x3f)
}

/// Max and current link from the PCI Express capability: ((gen, width), (gen, width)).
pub fn pcie_link(cfg: &[u8], caps: &[Capability]) -> Option<((u32, u32), (u32, u32))> {
    let c = caps.iter().find(|c| !c.extended && c.id == 0x10)?;
    let cap = u32_at(cfg, c.offset + 0x0c)?;
    let status = u16_at(cfg, c.offset + 0x12)? as u32;
    Some((link_fields(cap), link_fields(status)))
}

/// PHY state from the FPGA PCIe read-only register bank (offset 0x0a, see
/// LeechCore device_fpga.c `phy.rd`).
#[derive(Debug, PartialEq, Eq)]
pub struct Phy {
    pub ltssm: u8,
    pub initial_width: u8,
    pub lane_reversal: u8,
    pub width: u32,
    pub link_up: bool,
    /// Xilinx `pl_link_gen2_cap`: set only when BOTH card and target support gen2.
    pub link_gen2_capable: bool,
    /// Xilinx `pl_link_partner_gen2_supported`: the target advertises gen2.
    pub partner_gen2: bool,
    pub speed_gen: u32,
    pub hot_reset_received: bool,
}

pub fn parse_phy(pcie_ro: &[u8]) -> Option<Phy> {
    let b = pcie_ro.get(0x0a..0x0e)?;
    Some(Phy {
        ltssm: b[0] & 0x3f,
        initial_width: (b[1] >> 3) & 0x7,
        lane_reversal: (b[1] >> 6) & 0x3,
        width: [1, 2, 4, 8][(b[2] & 0x3) as usize],
        link_up: b[2] & 0x04 != 0,
        link_gen2_capable: b[2] & 0x08 != 0,
        partner_gen2: b[2] & 0x10 != 0,
        speed_gen: 1 + ((b[2] >> 6) & 1) as u32,
        hot_reset_received: b[3] & 0x01 != 0,
    })
}

/// Which side, if any, keeps the link at gen1.
pub fn gen2_status(p: &Phy) -> &'static str {
    if !p.link_up {
        "unknown (link down)"
    } else if p.link_gen2_capable {
        "gen2 possible: card and target slot both support it"
    } else if p.partner_gen2 {
        "gen1 only: the card/firmware doesn't offer gen2 (the target slot supports it)"
    } else {
        "gen1 only: the target slot doesn't offer gen2 (the card's own support can't be seen)"
    }
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

fn id_line(h: &CfgHeader) -> String {
    format!(
        "{:04x}:{:04x} rev {:02x}, class {:06x} ({})",
        h.vendor,
        h.device,
        h.revision,
        h.class,
        class_name(h.class)
    )
}

/// Short summary shown in every diagnosis (firmware v4+ only).
/// `full` = the "Firmware details" section follows, so skip the pointer to it.
pub fn summary(dev: &LcDevice, fw_major: u64, full: bool) {
    if fw_major < 4 {
        return;
    }
    let cfg = dev.read_command(ReadCmd::PcieCfgSpace);
    let header = cfg.as_deref().and_then(parse_header);
    match &header {
        Some(h) => {
            ui::kv("firmware PCIe ID", id_line(h));
            ui::kv(
                "subsystem ID",
                format!("{:04x}:{:04x}", h.sub_vendor, h.sub_device),
            );
            if (h.vendor, h.device) == XILINX_DEFAULT_ID {
                ui::explain(
                    "10ee:0666 is the stock Xilinx/PCILeech identity: this firmware does not \
                     present itself as another device.",
                );
            } else {
                ui::explain(
                    "Custom firmware: it presents this ID to the target instead of the stock \
                     10ee:0666 (shown by LeechCore as FWCUST).",
                );
            }
        }
        None => ui::kv("firmware PCIe ID", "could not be read"),
    }
    let phy = dev
        .read_command(ReadCmd::PcieRegs { writable: false })
        .as_deref()
        .and_then(parse_phy);
    if let Some(p) = &phy {
        ui::kv(
            "PCIe link (PHY)",
            format!(
                "gen{} x{}, link up: {}",
                p.speed_gen,
                p.width,
                yes_no(p.link_up)
            ),
        );
        ui::kv("gen2", gen2_status(p));
        if p.link_up && p.speed_gen == 1 && p.width == 1 {
            ui::explain(
                "gen1 x1 carries about 250 MB/s, more than the FT601 USB 3 bridge (~200 MB/s), \
                 so the link is not what limits speed.",
            );
        }
    }
    if !full {
        ui::hint("Run the 'firmware' command (or the menu option) for config space and registers.");
    }
}

/// Full firmware section: decoded config space, PHY, LeechCore tuning and raw
/// register dumps.
pub fn details(dev: &LcDevice, fw_major: u64) {
    ui::header("Firmware details");
    if fw_major < 4 {
        ui::warn("Firmware older than v4 does not expose its configuration registers.");
        return;
    }
    ui::info("Read-only: DMA Doctor only uses LeechCore's read commands here.");

    let cfg = dev.read_command(ReadCmd::PcieCfgSpace);
    let cfg = cfg.as_deref().map(|c| &c[..c.len().min(CFG_LEN)]);
    match cfg.and_then(|c| parse_header(c).map(|h| (c, h))) {
        Some((c, h)) => {
            ui::info("Decoded from the Xilinx PCIe core's own configuration space:");
            ui::explain(
                "These are the core's registers. Values the firmware sets in its shadow \
                 configuration space (below) are not merged in, and the target may be answered \
                 with those instead, so this is not necessarily what the target sees.",
            );
            ui::kv("vendor:device", id_line(&h));
            ui::kv(
                "subsystem",
                format!("{:04x}:{:04x}", h.sub_vendor, h.sub_device),
            );
            ui::kv(
                "command / status",
                format!(
                    "{:#06x} / {:#06x} (core register: memory decode {}, bus master {})",
                    h.command,
                    h.status,
                    if h.command & 0x2 != 0 { "on" } else { "off" },
                    if h.command & 0x4 != 0 { "on" } else { "off" }
                ),
            );
            if h.command & 0x6 != 0x6 {
                ui::explain(
                    "Off here does not by itself mean DMA is blocked: PCILeech firmware issues its \
                     reads from its own logic. The raw DMA read in Step 5 shows whether reads work.",
                );
            }
            ui::kv("header type", format!("{:#04x}", h.header_type));
            for (i, bar) in h.bars.iter().enumerate() {
                if *bar == 0 {
                    continue;
                }
                let kind = if bar & 1 != 0 {
                    "I/O".to_string()
                } else {
                    format!(
                        "memory {}{}",
                        if (bar >> 1) & 3 == 2 {
                            "64-bit"
                        } else {
                            "32-bit"
                        },
                        if bar & 8 != 0 { ", prefetchable" } else { "" }
                    )
                };
                ui::kv(&format!("BAR{i}"), format!("{bar:#010x} ({kind})"));
            }
            let caps = capabilities(c, &h);
            for cap in &caps {
                let mut text = format!("{} (id {:#x})", cap_name(cap), cap.id);
                if cap.extended
                    && cap.id == 0x0003
                    && let Some(sn) = u32_at(c, cap.offset + 4).zip(u32_at(c, cap.offset + 8))
                {
                    text.push_str(&format!(", serial {:08x}{:08x}", sn.1, sn.0));
                }
                ui::kv(&format!("capability @{:#05x}", cap.offset), text);
            }
            if let Some(((mg, mw), (cg, cw))) = pcie_link(c, &caps) {
                ui::kv(
                    "link (config space)",
                    format!("max gen{mg} x{mw}, current gen{cg} x{cw}"),
                );
            }
        }
        None => ui::warn("The PCIe configuration space could not be read."),
    }

    if let Some(p) = dev
        .read_command(ReadCmd::PcieRegs { writable: false })
        .as_deref()
        .and_then(parse_phy)
    {
        ui::kv(
            "PHY",
            format!(
                "link up {}, gen{} x{} (initial width code {}), lane reversal {}",
                yes_no(p.link_up),
                p.speed_gen,
                p.width,
                p.initial_width,
                p.lane_reversal
            ),
        );
        ui::kv(
            "PHY LTSSM state",
            if p.ltssm == 0x16 {
                format!("{:#04x} (L0: link active)", p.ltssm)
            } else {
                format!("{:#04x}", p.ltssm)
            },
        );
        ui::kv("gen2", gen2_status(&p));
        ui::kv(
            "gen2 PHY bits",
            format!(
                "link gen2-capable: {}, target advertises gen2: {}",
                yes_no(p.link_gen2_capable),
                yes_no(p.partner_gen2)
            ),
        );
        ui::kv("hot reset received", yes_no(p.hot_reset_received));
    }

    let opt = |id| dev.option(id).map_or("n/a".to_string(), |v| v.to_string());
    ui::kv(
        "LeechCore delays (µs)",
        format!(
            "read {}, write {}, probe read {}, probe write {}",
            opt(lc::LC_OPT_FPGA_DELAY_READ),
            opt(lc::LC_OPT_FPGA_DELAY_WRITE),
            opt(lc::LC_OPT_FPGA_DELAY_PROBE_READ),
            opt(lc::LC_OPT_FPGA_DELAY_PROBE_WRITE)
        ),
    );
    ui::kv(
        "LeechCore transfer limits",
        format!(
            "max RX {} bytes, max TX {} bytes, probe max pages {}, retry on error {}",
            opt(lc::LC_OPT_FPGA_MAX_SIZE_RX),
            opt(lc::LC_OPT_FPGA_MAX_SIZE_TX),
            opt(lc::LC_OPT_FPGA_PROBE_MAXPAGES),
            opt(lc::LC_OPT_FPGA_RETRY_ON_ERROR)
        ),
    );

    if let Some(shadow) = dev.read_command(ReadCmd::ShadowCfgSpace) {
        let set = shadow.iter().filter(|b| **b != 0).count();
        ui::kv(
            "shadow config space",
            format!("{set} non-zero byte(s) set by the firmware"),
        );
        ui::explain(
            "The shadow config space holds values the firmware answers with instead of the \
             Xilinx core's own (used to emulate another device). All zero means none.",
        );
        if set > 0 {
            ui::dump("Shadow configuration space", &shadow);
        }
    }
    if let Some(c) = cfg {
        ui::dump(
            "PCIe configuration space, Xilinx core's own (0x000-0x1ff)",
            c,
        );
    }
    let banks = [
        (
            "FPGA core registers, read-only",
            ReadCmd::CoreRegs { writable: false },
        ),
        (
            "FPGA core registers, read/write",
            ReadCmd::CoreRegs { writable: true },
        ),
        (
            "FPGA PCIe registers, read-only",
            ReadCmd::PcieRegs { writable: false },
        ),
        (
            "FPGA PCIe registers, read/write",
            ReadCmd::PcieRegs { writable: true },
        ),
        ("PCIe core DRP registers", ReadCmd::Drp),
    ];
    for (title, cmd) in banks {
        if let Some(b) = dev.read_command(cmd) {
            ui::dump(title, &b);
        }
    }
    ui::explain(
        "Dumps leave out all-zero 16-byte rows. Register layouts are defined by the \
         pcileech-fpga sources for each board.",
    );
}

/// Hex dump with offsets and ASCII; all-zero rows are left out.
pub fn hexdump(b: &[u8]) -> String {
    let mut out = String::new();
    for (i, row) in b.chunks(16).enumerate() {
        if row.iter().all(|x| *x == 0) {
            continue;
        }
        let hex: Vec<String> = row.iter().map(|x| format!("{x:02x}")).collect();
        let ascii: String = row
            .iter()
            .map(|&x| {
                if (0x20..0x7f).contains(&x) {
                    x as char
                } else {
                    '.'
                }
            })
            .collect();
        out.push_str(&format!("{:04x}  {:<47}  {ascii}\n", i * 16, hex.join(" ")));
    }
    if out.is_empty() {
        out.push_str("(all zero)\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A config space shaped like a stock PCILeech card: 10ee:0666, class
    /// 058000, PCIe capability at 0x60 linked from PM at 0x40, DSN at 0x100.
    fn sample_cfg() -> Vec<u8> {
        let mut c = vec![0u8; CFG_LEN];
        c[0..2].copy_from_slice(&0x10eeu16.to_le_bytes());
        c[2..4].copy_from_slice(&0x0666u16.to_le_bytes());
        c[4..6].copy_from_slice(&0x0006u16.to_le_bytes());
        c[8] = 0x02;
        c[9..12].copy_from_slice(&[0x00, 0x80, 0x05]);
        c[0x10..0x14].copy_from_slice(&0xf000_0000u32.to_le_bytes());
        c[0x2c..0x2e].copy_from_slice(&0x10eeu16.to_le_bytes());
        c[0x2e..0x30].copy_from_slice(&0x0007u16.to_le_bytes());
        c[0x34] = 0x40;
        c[0x40] = 0x01;
        c[0x41] = 0x60;
        c[0x60] = 0x10;
        c[0x61] = 0x00;
        // Link capabilities: gen2 x1; link status: gen1 x1.
        c[0x6c..0x70].copy_from_slice(&0x0000_0012u32.to_le_bytes());
        c[0x72..0x74].copy_from_slice(&0x0011u16.to_le_bytes());
        // DSN extended capability, end of list.
        c[0x100..0x104].copy_from_slice(&0x0001_0003u32.to_le_bytes());
        c[0x104..0x108].copy_from_slice(&0x89ab_cdefu32.to_le_bytes());
        c[0x108..0x10c].copy_from_slice(&0x0123_4567u32.to_le_bytes());
        c
    }

    #[test]
    fn decodes_header() {
        let c = sample_cfg();
        let h = parse_header(&c).unwrap();
        assert_eq!((h.vendor, h.device, h.revision), (0x10ee, 0x0666, 0x02));
        assert_eq!(h.class, 0x058000);
        assert_eq!(class_name(h.class), "memory controller");
        assert_eq!((h.sub_vendor, h.sub_device), (0x10ee, 0x0007));
        assert_eq!(h.bars[0], 0xf000_0000);
    }

    #[test]
    fn walks_capabilities_and_link() {
        let c = sample_cfg();
        let h = parse_header(&c).unwrap();
        let caps = capabilities(&c, &h);
        let names: Vec<_> = caps.iter().map(cap_name).collect();
        assert_eq!(
            names,
            ["Power Management", "PCI Express", "Device Serial Number"]
        );
        assert_eq!(pcie_link(&c, &caps), Some(((2, 1), (1, 1))));
    }

    #[test]
    fn rejects_empty_config_space() {
        assert!(parse_header(&[0u8; CFG_LEN]).is_none());
        assert!(parse_header(&[0xffu8; CFG_LEN]).is_none());
    }

    #[test]
    fn capability_loops_terminate() {
        let mut c = sample_cfg();
        c[0x61] = 0x40; // PCIe cap points back to PM
        let h = parse_header(&c).unwrap();
        assert!(capabilities(&c, &h).len() < 10);
    }

    #[test]
    fn decodes_phy_bits() {
        let mut regs = vec![0u8; 0x20];
        // LTSSM 0x16 (L0); initial width code 1; width x1, link up, gen2 capable,
        // partner without gen2, running gen1.
        regs[0x0a] = 0x16;
        regs[0x0b] = 1 << 3;
        regs[0x0c] = 0x04 | 0x08;
        let p = parse_phy(&regs).unwrap();
        assert_eq!(p.ltssm, 0x16);
        assert_eq!(p.initial_width, 1);
        assert!(p.link_up && p.link_gen2_capable && !p.partner_gen2);
        assert_eq!((p.speed_gen, p.width), (1, 1));
    }

    #[test]
    fn gen2_status_names_the_limiting_side() {
        let mut regs = vec![0u8; 0x20];
        // Link up, target advertises gen2, link not gen2-capable (as on the Enigma X1 report).
        regs[0x0c] = 0x04 | 0x10;
        let p = parse_phy(&regs).unwrap();
        assert!(gen2_status(&p).contains("card/firmware doesn't offer gen2"));
        regs[0x0c] = 0x04;
        assert!(gen2_status(&parse_phy(&regs).unwrap()).contains("target slot doesn't offer"));
        regs[0x0c] = 0x04 | 0x08 | 0x10;
        assert!(gen2_status(&parse_phy(&regs).unwrap()).starts_with("gen2 possible"));
        regs[0x0c] = 0x10;
        assert_eq!(
            gen2_status(&parse_phy(&regs).unwrap()),
            "unknown (link down)"
        );
    }

    #[test]
    fn hexdump_skips_zero_rows() {
        let mut b = vec![0u8; 48];
        b[0x20] = b'A';
        let d = hexdump(&b);
        assert_eq!(d.lines().count(), 1);
        assert!(d.starts_with("0020  41 00"), "{d}");
        assert_eq!(hexdump(&[0u8; 32]), "(all zero)\n");
    }
}
