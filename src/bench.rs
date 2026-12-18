//! OS-level checks and performance tests through MemProcFS (vmm).

use crate::native::NativeLibs;
use crate::ui::{self, Grade};
use memprocfs::{FLAG_NOCACHE, Vmm};
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub const LATENCY_READ: usize = 0x1000; // 4 KiB
pub const THROUGHPUT_READ: usize = 0x100_0000; // 16 MiB
pub const STRESS_THREADS: usize = 8;

/// Grading thresholds. These are heuristics for FT601 (USB 3) based boards;
/// tune them here if your hardware class differs.
mod limits {
    /// Average 4 KiB read latency (µs) upper bounds per grade.
    pub const LATENCY_US: [(f64, super::Grade); 4] = [
        (120.0, super::Grade::Perfect),
        (180.0, super::Grade::Excellent),
        (250.0, super::Grade::Good),
        (400.0, super::Grade::Acceptable),
    ];
    /// Throughput (MB/s, 1 MB = 10^6 bytes) lower bounds per grade.
    pub const THROUGHPUT_MBPS: [(f64, super::Grade); 4] = [
        (180.0, super::Grade::Perfect),
        (140.0, super::Grade::Excellent),
        (100.0, super::Grade::Good),
        (50.0, super::Grade::Acceptable),
    ];
    /// Below this the card is almost certainly running over USB 2.0.
    pub const USB2_MBPS: f64 = 45.0;
    /// A single read slower than this counts as a stall.
    pub const STALL: std::time::Duration = std::time::Duration::from_secs(2);
}

pub struct Session<'a> {
    pub vmm: Vmm<'a>,
    ranges: Vec<(u64, u64)>,
}

pub fn vmm_args(device: &str, verbose: u8, symbol_server: bool) -> Vec<String> {
    // -norefresh: no background refresh threads competing with the benchmark.
    let mut a: Vec<String> = [
        "-device",
        device,
        "-waitinitialize",
        "-norefresh",
        "-printf",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if !symbol_server {
        // Don't contact the Microsoft Symbol Server: on first use it pops up a
        // license dialog that blocks initialization. The offline info.db covers
        // most Windows kernels; --symbol-server opts back in.
        a.push("-disable-symbolserver".into());
    }
    for (lvl, flag) in [(1, "-v"), (2, "-vv"), (3, "-vvv")] {
        if verbose >= lvl {
            a.push(flag.into());
        }
    }
    a
}

/// Initialise MemProcFS, retrieve the memory map and look up a process.
/// Returns `None` (after explaining why) if MemProcFS cannot be used.
pub fn open_session<'a>(
    libs: &NativeLibs,
    device: &str,
    verbose: u8,
    symbol_server: bool,
) -> Option<Session<'a>> {
    ui::header("MemProcFS initialization");
    let args = vmm_args(device, verbose, symbol_server);
    ui::info(format!("Starting vmm with: {}", args.join(" ")));
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let vmm = match ui::capture_native(|| Vmm::new(&libs.vmm.to_string_lossy(), &argv)) {
        Ok(v) => v,
        Err(e) => {
            ui::flush();
            ui::fail(format!("MemProcFS initialization failed: {e:#}"));
            ui::hint(
                "If 'diagnose' passes, the card itself is fine and the problem is target OS analysis:",
            );
            ui::hint(
                "• MemProcFS fully supports Windows targets; other OSes have limited support.",
            );
            ui::hint("• VBS / HVCI / Hyper-V on the target can prevent locating the kernel.");
            ui::hint(
                "• If the target runs a very new Windows build, its symbols may not be in the",
            );
            ui::hint("  offline database: retry with --symbol-server (or enable it in the menu).");
            ui::hint("• Re-run with -vv to see where vmm stops.");
            return None;
        }
    };
    ui::flush();
    ui::ok("DMA initialization");
    let ver = |a, b, c| -> String {
        format!(
            "{}.{}.{}",
            vmm.get_config(a).unwrap_or(0),
            vmm.get_config(b).unwrap_or(0),
            vmm.get_config(c).unwrap_or(0)
        )
    };
    ui::kv(
        "vmm version",
        ver(
            memprocfs::CONFIG_OPT_CONFIG_VMM_VERSION_MAJOR,
            memprocfs::CONFIG_OPT_CONFIG_VMM_VERSION_MINOR,
            memprocfs::CONFIG_OPT_CONFIG_VMM_VERSION_REVISION,
        ),
    );

    ui::info("Retrieving physical memory map…");
    let ranges: Vec<(u64, u64)> = match vmm.map_memory() {
        Ok(m) => m
            .iter()
            .filter(|e| e.cb >= LATENCY_READ as u64)
            .map(|e| (e.pa, e.cb))
            .collect(),
        Err(e) => {
            ui::fail(format!("Could not read the memory map: {e:#}"));
            Vec::new()
        }
    };
    if ranges.is_empty() {
        ui::fail("Memory map is empty — cannot run memory tests.");
        return None;
    }
    let total: u64 = ranges.iter().map(|r| r.1).sum();
    ui::ok(format!(
        "Memory map: {} ranges, {} of RAM",
        ranges.len(),
        ui::fmt_bytes(total)
    ));

    process_lookup(&vmm);
    Some(Session { vmm, ranges })
}

fn process_lookup(vmm: &Vmm) {
    for name in ["explorer.exe", "winlogon.exe", "csrss.exe"] {
        ui::info(format!("Locating process {name}…"));
        let Ok(p) = vmm.process_from_name(name) else {
            continue;
        };
        ui::ok(format!("Process {name} found (PID {})", p.pid));
        match p.map_module(false, false) {
            Ok(m) if !m.is_empty() => ui::ok(format!("Enumerated {} modules", m.len())),
            _ => ui::warn("Could not enumerate modules (paging / partial reads)."),
        }
        return;
    }
    ui::warn("No well-known process found — OS analysis is limited. Memory tests still run.");
    ui::hint("A very new Windows build may need online symbols: use --symbol-server.");
}

/// Tiny xorshift PRNG; good enough to spread reads over RAM.
struct Rng(u64);
impl Rng {
    fn new() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        Rng(seed | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

impl Session<'_> {
    /// Random page-aligned address with `len` readable bytes.
    fn random_addr(&self, rng: &mut Rng, len: usize) -> Option<u64> {
        let len = len as u64;
        let fits: Vec<&(u64, u64)> = self.ranges.iter().filter(|r| r.1 >= len).collect();
        let total: u64 = fits.iter().map(|r| r.1 - len + 1).sum();
        if total == 0 {
            return None;
        }
        let mut off = rng.next() % total;
        for r in fits {
            let span = r.1 - len + 1;
            if off < span {
                return Some((r.0 + off) & !0xfff);
            }
            off -= span;
        }
        None
    }

    fn read(&self, pa: u64, buf: &mut [u8]) -> bool {
        matches!(self.vmm.mem_read_into(pa, FLAG_NOCACHE, buf), Ok(n) if n == buf.len())
    }
}

#[derive(Default)]
struct Stats {
    reads: u64,
    failed: u64,
    bytes: u64,
    min: Option<Duration>,
    max: Duration,
    busy: Duration,
}

impl Stats {
    fn record(&mut self, d: Duration, ok: bool, bytes: usize) {
        self.reads += 1;
        if ok {
            self.bytes += bytes as u64;
        } else {
            self.failed += 1;
        }
        self.min = Some(self.min.map_or(d, |m| m.min(d)));
        self.max = self.max.max(d);
        self.busy += d;
    }
    fn fail_rate(&self) -> f64 {
        if self.reads == 0 {
            0.0
        } else {
            self.failed as f64 / self.reads as f64
        }
    }
}

fn grade_by_failures(base: Grade, s: &Stats) -> Grade {
    let r = s.fail_rate();
    if s.reads == 0 || r > 0.01 {
        Grade::Fail
    } else if r > 0.001 {
        base.max(Grade::Acceptable)
    } else if r > 0.0 {
        base.max(Grade::Good)
    } else {
        base
    }
}

pub fn latency_test(s: &Session, secs: u64) -> Grade {
    ui::header(&format!("Latency test · 4 KiB reads · {secs} s"));
    let mut rng = Rng::new();
    let mut buf = vec![0u8; LATENCY_READ];
    let mut st = Stats::default();
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        let Some(pa) = s.random_addr(&mut rng, LATENCY_READ) else {
            break;
        };
        let t = Instant::now();
        let ok = s.read(pa, &mut buf);
        st.record(t.elapsed(), ok, buf.len());
    }
    let avg_us = st.busy.as_secs_f64() * 1e6 / st.reads.max(1) as f64;
    ui::kv("total reads", st.reads);
    ui::kv(
        "failed reads",
        format!("{} ({:.3}%)", st.failed, st.fail_rate() * 100.0),
    );
    ui::kv(
        "reads / second",
        format!("{:.0}", st.reads as f64 / secs.max(1) as f64),
    );
    ui::kv(
        "fastest read",
        ui::fmt_duration_us(st.min.unwrap_or_default().as_secs_f64() * 1e6),
    );
    ui::kv(
        "slowest read",
        ui::fmt_duration_us(st.max.as_secs_f64() * 1e6),
    );
    ui::kv("average read", ui::fmt_duration_us(avg_us));

    let base = limits::LATENCY_US
        .iter()
        .find(|(lim, _)| avg_us <= *lim)
        .map_or(Grade::Fail, |x| x.1);
    let g = grade_by_failures(base, &st);
    if st.max >= limits::STALL {
        ui::warn(format!(
            "At least one read stalled for {}.",
            ui::fmt_duration_us(st.max.as_secs_f64() * 1e6)
        ));
        ui::hint(
            "Stalls point to an unstable PCIe link or USB resets; check seating, risers, cable.",
        );
    }
    if st.failed > 0 {
        failed_reads_hint();
    }
    ui::result("Latency test", g);
    g
}

pub fn throughput_test(s: &Session, secs: u64) -> Grade {
    ui::header(&format!("Throughput test · 16 MiB reads · {secs} s"));
    let mut rng = Rng::new();
    let mut buf = vec![0u8; THROUGHPUT_READ];
    let mut st = Stats::default();
    let start = Instant::now();
    let end = start + Duration::from_secs(secs);
    while Instant::now() < end {
        let Some(pa) = s.random_addr(&mut rng, THROUGHPUT_READ) else {
            ui::fail("No memory range is large enough for 16 MiB reads.");
            return Grade::Fail;
        };
        let t = Instant::now();
        let ok = s.read(pa, &mut buf);
        st.record(t.elapsed(), ok, buf.len());
    }
    let elapsed = start.elapsed().as_secs_f64();
    let mbps = st.bytes as f64 / 1e6 / elapsed;
    ui::kv("total reads", st.reads);
    ui::kv(
        "failed reads",
        format!("{} ({:.3}%)", st.failed, st.fail_rate() * 100.0),
    );
    ui::kv("data read", ui::fmt_bytes(st.bytes));
    ui::kv("throughput", format!("{mbps:.1} MB/s"));

    let base = limits::THROUGHPUT_MBPS
        .iter()
        .find(|(lim, _)| mbps >= *lim)
        .map_or(Grade::Fail, |x| x.1);
    let g = grade_by_failures(base, &st);
    if mbps > 1.0 && mbps < limits::USB2_MBPS {
        ui::warn("Throughput indicates a USB 2.0 connection.");
        ui::hint("Use a USB 3 port directly on the motherboard and a good USB 3 cable.");
    } else if g == Grade::Fail || g == Grade::Acceptable {
        ui::hint(
            "Low throughput with USB 3: check for the TINY algorithm warning, a Gen1 x1 link,",
        );
        ui::hint("or a USB controller shared with other busy devices.");
    }
    if st.failed > 0 {
        failed_reads_hint();
    }
    ui::result("Throughput test", g);
    g
}

/// Runs for `secs` seconds. With `allow_quit` (interactive terminal) pressing
/// Q / Esc / Ctrl+C ends it early.
pub fn stress_test(s: &Session, secs: u64, allow_quit: bool) -> Grade {
    ui::header(&format!(
        "Stress test · 16 MiB reads × {STRESS_THREADS} threads"
    ));
    let secs = secs.max(1);
    let interactive = allow_quit && std::io::IsTerminal::is_terminal(&std::io::stdin());
    let reads = AtomicU64::new(0);
    let failed = AtomicU64::new(0);
    let bytes = AtomicU64::new(0);
    let max_us = AtomicU64::new(0);
    let stop = AtomicBool::new(false);
    let start = Instant::now();

    ui::info(format!("Running for {secs} s…"));
    if interactive {
        ui::line(format!(
            "{}",
            console::style("Press 'Q' to stop early").yellow()
        ));
    }
    let raw = interactive && crossterm::terminal::enable_raw_mode().is_ok();

    std::thread::scope(|sc| {
        for _ in 0..STRESS_THREADS {
            sc.spawn(|| {
                let mut rng = Rng::new();
                // decorrelate thread seeds
                for _ in 0..(reads.load(Relaxed) % 97) {
                    rng.next();
                }
                let mut buf = vec![0u8; THROUGHPUT_READ];
                while !stop.load(Relaxed) {
                    let Some(pa) = s.random_addr(&mut rng, THROUGHPUT_READ) else {
                        break;
                    };
                    let t = Instant::now();
                    let ok = s.read(pa, &mut buf);
                    max_us.fetch_max(t.elapsed().as_micros() as u64, Relaxed);
                    reads.fetch_add(1, Relaxed);
                    if ok {
                        bytes.fetch_add(buf.len() as u64, Relaxed);
                    } else {
                        failed.fetch_add(1, Relaxed);
                    }
                }
            });
        }
        let mut last_print = Instant::now();
        loop {
            if start.elapsed() >= Duration::from_secs(secs) {
                break;
            }
            if interactive {
                use crossterm::event::{Event, KeyCode, KeyEventKind, poll, read};
                if poll(Duration::from_millis(200)).unwrap_or(false)
                    && let Ok(Event::Key(k)) = read()
                {
                    let is_ctrl_c = k.code == KeyCode::Char('c')
                        && k.modifiers
                            .contains(crossterm::event::KeyModifiers::CONTROL);
                    if k.kind == KeyEventKind::Press
                        && (matches!(
                            k.code,
                            KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc
                        ) || is_ctrl_c)
                    {
                        break;
                    }
                }
            } else {
                std::thread::sleep(Duration::from_millis(200));
            }
            if last_print.elapsed() >= Duration::from_secs(1) {
                last_print = Instant::now();
                let el = start.elapsed().as_secs_f64();
                let _ = write!(
                    std::io::stdout(),
                    "\r  {:>5.0} / {secs} s   reads {:>7}   failed {:>5}   {:>7.1} MB/s   ",
                    el,
                    reads.load(Relaxed),
                    failed.load(Relaxed),
                    bytes.load(Relaxed) as f64 / 1e6 / el
                );
                ui::flush();
            }
        }
        stop.store(true, Relaxed);
        ui::flush();
    });
    if raw {
        let _ = crossterm::terminal::disable_raw_mode();
    }
    ui::line("");
    ui::info("Ending test…");

    let elapsed = start.elapsed().as_secs_f64();
    let (r, f, b) = (
        reads.load(Relaxed),
        failed.load(Relaxed),
        bytes.load(Relaxed),
    );
    let max = Duration::from_micros(max_us.load(Relaxed));
    ui::kv("duration", format!("{elapsed:.1} s"));
    ui::kv("total reads", r);
    ui::kv("failed reads", f);
    ui::kv(
        "throughput",
        format!("{:.1} MB/s", b as f64 / 1e6 / elapsed.max(0.001)),
    );
    ui::kv("slowest read", ui::fmt_duration_us(max.as_secs_f64() * 1e6));
    let mbps = b as f64 / 1e6 / elapsed.max(0.001);
    if r > 0 && mbps > 0.0 && max < limits::STALL {
        ui::explain(&slowest_read_explanation(max.as_secs_f64() * 1e3, mbps));
    }

    let rate = if r == 0 { 1.0 } else { f as f64 / r as f64 };
    let mut g = if r == 0 || rate > 0.001 {
        Grade::Fail
    } else if f > 0 {
        Grade::Acceptable
    } else {
        Grade::Perfect
    };
    if max >= limits::STALL {
        g = g.max(Grade::Acceptable);
        ui::warn("Reads stalled under load.");
        ui::hint(
            "Stalls under sustained load often mean overheating, weak power (risers/adapters)",
        );
        ui::hint("or USB resets. Check the card's temperature and power source.");
    }
    if f > 0 {
        failed_reads_hint();
    }
    ui::result("Stress test", g);
    g
}

/// Explain the stress test's slowest read (below the stall limit) against the
/// time one 16 MiB read needs when all threads share the measured bandwidth.
fn slowest_read_explanation(max_ms: f64, mbps: f64) -> String {
    // All threads share the link, so one read waits for the others' data too.
    let expected_ms = (STRESS_THREADS * THROUGHPUT_READ) as f64 / 1e6 / mbps * 1e3;
    let stall = limits::STALL.as_secs();
    let share = format!(
        "{STRESS_THREADS} threads share {mbps:.0} MB/s, so a single 16 MiB read takes about \
         {expected_ms:.0} ms"
    );
    if max_ms <= expected_ms * 1.5 {
        format!(
            "{share}. The slowest read is in line with that; only reads over {stall} s count as stalls."
        )
    } else {
        format!(
            "{share}; the slowest read took longer. A one-off delay like this, below the {stall} s \
             stall limit, is usually a brief USB or operating-system hiccup and does not lower \
             the grade. Repeated reads over {stall} s would count as stalls."
        )
    }
}

fn failed_reads_hint() {
    ui::hint(
        "Failed reads: an unstable PCIe link (seating, riser, M.2 adapter), the target's IOMMU,",
    );
    ui::hint("or firmware timing problems. Try another slot and run 'diagnose' with -vv.");
}

#[cfg(test)]
mod tests {
    use super::slowest_read_explanation;

    #[test]
    fn slowest_read_near_expected_is_in_line() {
        // Enigma X1 report: 688 ms at 200 MB/s (expected ~671 ms).
        let e = slowest_read_explanation(688.0, 200.0);
        assert!(e.contains("about 671 ms") && e.contains("in line"), "{e}");
    }

    #[test]
    fn slowest_read_well_above_expected_is_called_out() {
        // Enigma X1 report: 1.52 s at 199.5 MB/s (expected ~673 ms).
        let e = slowest_read_explanation(1520.0, 199.5);
        assert!(
            e.contains("about 673 ms") && e.contains("took longer"),
            "{e}"
        );
        assert!(!e.contains("in line"), "{e}");
    }
}
