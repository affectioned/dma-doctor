//! Console output helpers.
//!
//! Every line printed through this module is also appended (without ANSI
//! colour codes) to the optional report file, so users can attach a complete
//! log when asking for help with a misbehaving card.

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

pub fn blank() {
    line("");
}

pub fn header(title: &str) {
    blank();
    line(format!("{}", style(format!("== {title} ==")).cyan().bold()));
}

pub fn info(msg: impl Display) {
    line(format!("{} {msg}", style("[i]").cyan()));
}

pub fn ok(msg: impl Display) {
    line(format!("{} {msg}", style("[ OK ]").black().on_green()));
}

pub fn warn(msg: impl Display) {
    line(format!("{} {msg}", style("[WARN]").black().on_yellow()));
}

pub fn fail(msg: impl Display) {
    line(format!("{} {msg}", style("[FAIL]").white().on_red().bold()));
}

/// An actionable suggestion, indented under the preceding status line.
pub fn hint(msg: impl Display) {
    line(format!("       {} {msg}", style("->").yellow()));
}

/// A labelled value, indented.
pub fn kv(key: &str, value: impl Display) {
    line(format!(
        "       {:<22} {value}",
        style(format!("{key}:")).dim()
    ));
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
