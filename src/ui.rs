//! Console output helpers.
//!
//! Every line printed through this module is also appended (without ANSI
//! colour codes) to the optional report file, so users can attach a complete
//! log when asking for help with a misbehaving card.

use crate::report::{self, Kind};
use console::{StyledObject, style};
use std::fmt::Display;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::sync::Mutex;

static LOG: Mutex<Option<File>> = Mutex::new(None);

/// Start mirroring all output into `path` (plain text, overwritten).
pub fn set_log_file(path: &Path) -> io::Result<()> {
    let f = File::create(path)?;
    *LOG.lock().unwrap() = Some(f);
    Ok(())
}

/// Write a line to stdout and the report file.
pub fn line(s: impl AsRef<str>) {
    let s = s.as_ref();
    // Ignore write errors (e.g. output piped into `head`) instead of panicking.
    let _ = writeln!(io::stdout(), "{s}");
    log_only(s);
}

/// Write a line to the report file only.
pub fn log_only(s: &str) {
    if let Some(f) = LOG.lock().unwrap().as_mut() {
        let _ = writeln!(f, "{}", console::strip_ansi_codes(s));
    }
}

/// Flush Rust's stdout so output from native libraries (which uses the C
/// runtime's own stdout) appears in the right order.
pub fn flush() {
    let _ = io::stdout().flush();
    unsafe extern "C" {
        fn fflush(stream: *mut std::ffi::c_void) -> i32;
    }
    // SAFETY: fflush(NULL) flushes every open C stdio stream. LeechCore and
    // vmm share the C runtime with this process (ucrt / glibc), so this makes
    // their printf output appear before ours when stdout is redirected.
    unsafe {
        fflush(std::ptr::null_mut());
    }
}

/// Run `f` (which calls into LeechCore / MemProcFS) while capturing what the
/// native libraries print to the C runtime's stdout. The captured text is then
/// echoed to the console, the --log file and the report, so exported reports
/// include LeechCore's own device lines (PCIe gen/width, firmware, errors).
pub fn capture_native<R>(f: impl FnOnce() -> R) -> R {
    flush();
    let Some(cap) = native_capture::Capture::start() else {
        // Capturing is best effort; fall back to letting it print directly.
        let r = f();
        flush();
        return r;
    };
    let r = f();
    flush();
    let text = cap.finish();
    for l in text.lines().map(str::trim_end).filter(|l| !l.is_empty()) {
        report::push(Kind::Native, l, None);
        line(format!("{}", style(l).dim()));
        if let Some(text) = explain_native(l) {
            explain(&text);
        }
    }
    r
}

/// Plain-language explanation for native LeechCore / MemProcFS lines that look
/// alarming but are usually harmless.
fn explain_native(l: &str) -> Option<String> {
    if l.starts_with("DEVICE: FPGA:") && !l.contains("ERROR") {
        return explain_device_line(l);
    }
    if l.contains("FPGA read outcomes") {
        let field = |name: &str| -> u64 {
            l.split([' ', '[', ']', ','])
                .find_map(|t| t.strip_prefix(&format!("{name}=")))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        };
        let (ur, exhausted, protocol) = (field("ur"), field("exhausted"), field("protocol"));
        if exhausted > 0 || protocol > 0 {
            return Some(format!(
                "LeechCore counted {exhausted} read(s) that failed after all retries and {protocol} \
                 protocol error(s). That points at an unstable USB or PCIe link; \
                 see the failed-read counts in the tests."
            ));
        }
        if ur > 0 {
            return Some(format!(
                "ur={ur}: the target answered \"unsupported request\" for addresses that are not \
                 RAM (device memory or gaps that LeechCore probes). This is normal and not a card \
                 fault; only failed reads in the tests count."
            ));
        }
        return None;
    }
    if l.contains("Unable to download kernel symbols") {
        return Some(
            "Expected: DMA Doctor keeps the Microsoft symbol server off by default, so MemProcFS \
             uses its offline symbol database. The DMA tests don't need full symbols. Only if \
             the process lookup below fails, try --symbol-server."
                .to_string(),
        );
    }
    None
}

mod native_capture {
    use std::ffi::c_int;
    use std::fs::File;
    use std::io::Read;
    use std::path::PathBuf;

    #[cfg(windows)]
    unsafe extern "C" {
        #[link_name = "_dup"]
        fn dup(fd: c_int) -> c_int;
        #[link_name = "_dup2"]
        fn dup2(src: c_int, dst: c_int) -> c_int;
        #[link_name = "_close"]
        fn close(fd: c_int) -> c_int;
        fn _open_osfhandle(handle: isize, flags: c_int) -> c_int;
    }
    #[cfg(unix)]
    unsafe extern "C" {
        fn dup(fd: c_int) -> c_int;
        fn dup2(src: c_int, dst: c_int) -> c_int;
        fn close(fd: c_int) -> c_int;
    }

    pub struct Capture {
        saved: c_int,
        path: PathBuf,
    }

    impl Capture {
        pub fn start() -> Option<Self> {
            let path = std::env::temp_dir().join(format!("dma-doctor-{}.out", std::process::id()));
            let file = File::create(&path).ok()?;
            // SAFETY: plain CRT descriptor juggling on fd 1; every descriptor
            // created here is closed again in finish() or on the error paths.
            unsafe {
                #[cfg(windows)]
                let fd = {
                    use std::os::windows::io::IntoRawHandle;
                    _open_osfhandle(file.into_raw_handle() as isize, 0)
                };
                #[cfg(unix)]
                let fd = {
                    use std::os::unix::io::IntoRawFd;
                    file.into_raw_fd()
                };
                if fd < 0 {
                    return None;
                }
                let saved = dup(1);
                if saved < 0 || dup2(fd, 1) < 0 {
                    close(fd);
                    if saved >= 0 {
                        close(saved);
                    }
                    return None;
                }
                close(fd);
                Some(Capture { saved, path })
            }
        }

        pub fn finish(self) -> String {
            // SAFETY: restores the descriptor saved in start().
            unsafe {
                dup2(self.saved, 1);
                close(self.saved);
            }
            let mut s = String::new();
            if let Ok(mut f) = File::open(&self.path) {
                let mut bytes = Vec::new();
                let _ = f.read_to_end(&mut bytes);
                s = String::from_utf8_lossy(&bytes).into_owned();
            }
            let _ = std::fs::remove_file(&self.path);
            s
        }
    }
}

pub fn blank() {
    line("");
}

pub fn header(title: &str) {
    report::section(title);
    blank();
    line(format!("{}", style(format!("== {title} ==")).cyan().bold()));
}

pub fn info(msg: impl Display) {
    report::push(Kind::Info, &msg.to_string(), None);
    line(format!("{} {msg}", style("[i]").cyan()));
}

pub fn ok(msg: impl Display) {
    report::push(Kind::Ok, &msg.to_string(), None);
    line(format!("{} {msg}", style("[ OK ]").black().on_green()));
}

pub fn warn(msg: impl Display) {
    report::push(Kind::Warn, &msg.to_string(), None);
    line(format!("{} {msg}", style("[WARN]").black().on_yellow()));
}

pub fn fail(msg: impl Display) {
    report::push(Kind::Fail, &msg.to_string(), None);
    line(format!("{} {msg}", style("[FAIL]").white().on_red().bold()));
}

/// An actionable suggestion, indented under the preceding status line.
pub fn hint(msg: impl Display) {
    report::push(Kind::Hint, &msg.to_string(), None);
    line(format!("       {} {msg}", style("->").yellow()));
}

/// A labelled value, indented.
pub fn kv(key: &str, value: impl Display) {
    report::push(Kind::Value, &value.to_string(), Some(key));
    line(format!(
        "       {:<22} {value}",
        style(format!("{key}:")).dim()
    ));
}

/// Plain indented text that is also kept in the report.
/// A titled hex dump (all-zero rows left out).
pub fn dump(title: &str, bytes: &[u8]) {
    let text = crate::firmware::hexdump(bytes);
    report::push(Kind::Dump, &text, Some(title));
    line(format!(
        "       {}",
        style(format!("{title} ({} bytes)", bytes.len())).cyan()
    ));
    for l in text.lines() {
        line(format!("       {}", style(l).dim()));
    }
}

/// Explain LeechCore's "DEVICE: FPGA: <board> PCIe genG xW [r,w,p] [vM.m,id] [mode,algo(,FWCUST)]".
fn explain_device_line(l: &str) -> Option<String> {
    let groups: Vec<&str> = l
        .split('[')
        .skip(1)
        .filter_map(|g| g.split(']').next())
        .collect();
    let [delays, version, flags] = groups.as_slice() else {
        return None;
    };
    let d: Vec<&str> = delays.split(',').collect();
    let (ver, id) = version.split_once(',')?;
    let id = u16::from_str_radix(id.trim(), 16).ok()?;
    let mut parts = vec![format!(
        "[{delays}]: LeechCore's read, write and probe delays in µs ({} / {} / {})",
        d.first()?,
        d.get(1)?,
        d.get(2)?
    )];
    parts.push(format!(
        "[{version}]: firmware {ver}, card enumerated by the target at {:02x}:{:02x}.{}",
        id >> 8,
        (id >> 3) & 0x1f,
        id & 0x7
    ));
    let flag_text: Vec<String> = flags
        .split(',')
        .map(|f| match f.trim() {
            "ASYNC" => "ASYNC = asynchronous read engine (fast)".to_string(),
            "OLDASYNC" => "OLDASYNC = older asynchronous read engine".to_string(),
            "SYNC" => "SYNC = synchronous reads (slower)".to_string(),
            "NORM" => "NORM = normal read algorithm".to_string(),
            "TINY" => "TINY = slow 128-byte read fallback".to_string(),
            "FWCUST" => {
                "FWCUST = firmware uses a custom PCIe vendor/device ID, not the stock 10ee:0666"
                    .to_string()
            }
            other => other.to_string(),
        })
        .collect();
    parts.push(format!("[{flags}]: {}", flag_text.join("; ")));
    Some(parts.join(". ") + ".")
}

/// Background for the line above it: why a value that looks bad is expected.
pub fn explain(text: &str) {
    report::push(Kind::Explain, text, None);
    line(format!(
        "       {} {}",
        style("i").cyan(),
        style(text).dim()
    ));
}

pub fn note(text: &str) {
    report::push(Kind::Note, text, None);
    line(format!("       {text}"));
}

pub fn dim<D: Display>(d: D) -> StyledObject<D> {
    style(d).dim()
}

/// Test grades, best to worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    Perfect,
    Excellent,
    Good,
    Acceptable,
    Fail,
}

impl Grade {
    pub fn badge(self) -> String {
        let s = match self {
            Grade::Perfect => style(" PERFECT ").black().on_cyan(),
            Grade::Excellent => style(" EXCELLENT ").black().on_green(),
            Grade::Good => style(" GOOD ").black().on_green(),
            Grade::Acceptable => style(" ACCEPTABLE ").black().on_yellow(),
            Grade::Fail => style(" FAIL ").white().on_red().bold(),
        };
        s.to_string()
    }

    pub fn is_pass(self) -> bool {
        self != Grade::Fail
    }
}

pub fn result(name: &str, grade: Grade) {
    report::push_result(name, grade);
    line(format!("{} {name}: {}", style("[i]").cyan(), grade.badge()));
}

pub fn fmt_duration_us(us: f64) -> String {
    if us >= 1_000_000.0 {
        format!("{:.2} s", us / 1_000_000.0)
    } else if us >= 1_000.0 {
        format!("{:.2} ms", us / 1_000.0)
    } else {
        format!("{us:.0} µs")
    }
}

pub fn fmt_bytes(b: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let f = b as f64;
    if f >= GB {
        format!("{:.2} GiB", f / GB)
    } else if f >= MB {
        format!("{:.1} MiB", f / MB)
    } else {
        format!("{b} bytes")
    }
}

#[cfg(test)]
mod tests {
    use super::explain_native;

    #[test]
    fn device_line_fields_are_explained() {
        let l =
            "DEVICE: FPGA: Enigma X1 PCIe gen1 x1 [300,25,500] [v4.13,b500] [ASYNC,NORM,FWCUST]";
        let e = explain_native(l).expect("explanation");
        assert!(e.contains("(300 / 25 / 500)"), "{e}");
        assert!(e.contains("firmware v4.13") && e.contains("b5:00.0"), "{e}");
        assert!(
            e.contains("ASYNC = ") && e.contains("NORM = ") && e.contains("FWCUST = "),
            "{e}"
        );
        assert!(
            explain_native("DEVICE: FPGA: ERROR: Unable to connect to FPGA device [0,v0.0,0000]")
                .is_none()
        );
    }

    #[test]
    fn unsupported_requests_are_explained_as_normal() {
        let l = "FPGA read outcomes [first_failed=20, ur=20, ca=0, retry=0, recovered=0, exhausted=0, protocol=0]";
        let e = explain_native(l).expect("explanation");
        assert!(e.starts_with("ur=20:"), "{e}");
        assert!(e.contains("normal"), "{e}");
    }

    #[test]
    fn exhausted_reads_are_not_called_normal() {
        let l = "FPGA read outcomes [first_failed=3, ur=0, ca=0, retry=9, recovered=6, exhausted=3, protocol=1]";
        let e = explain_native(l).expect("explanation");
        assert!(e.contains("3 read(s)") && e.contains("1 protocol"), "{e}");
        assert!(!e.contains("normal"), "{e}");
    }

    #[test]
    fn clean_outcomes_need_no_explanation() {
        let l = "FPGA read outcomes [first_failed=0, ur=0, ca=0, retry=0, recovered=0, exhausted=0, protocol=0]";
        assert!(explain_native(l).is_none());
    }

    #[test]
    fn symbol_download_failure_is_explained_once() {
        let lines = [
            "[SYMBOL]   Functionality may be limited. Extended debug information disabled.",
            "[SYMBOL]   Partial offline fallback symbols in use.",
            "[SYMBOL]   Reason: Unable to download kernel symbols to cache from Symbol Server.",
            "Initialized 64-bit Windows 10.0.26100",
        ];
        let n = lines.iter().filter_map(|l| explain_native(l)).count();
        assert_eq!(n, 1);
    }
}
