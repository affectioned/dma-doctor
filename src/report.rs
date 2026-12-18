//! Structured, shareable reports of a run (Markdown or JSON).
//!
//! Every status line printed through `ui` is also recorded here as a typed
//! entry. A report can then be exported for a forum post, an issue, or to paste
//! into an LLM and ask "what is wrong with my card?".
//!
//! Privacy: the user's home folder is replaced by `~`; no host or user names
//! are collected. Output printed by the native LeechCore/MemProcFS libraries
//! is captured around the calls into them (see `ui::capture_native`).

use crate::ui::Grade;
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Info,
    Ok,
    Warn,
    Fail,
    Hint,
    Value,
    Note,
    Result,
    /// Text printed by the native LeechCore / MemProcFS libraries.
    Native,
    /// Why the line above is expected / harmless.
    Explain,
    /// A titled hex dump (key = title).
    Dump,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    #[serde(rename = "type")]
    pub kind: Kind,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grade: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Section {
    pub title: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TestResult {
    pub name: String,
    pub grade: &'static str,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Settings {
    pub device: String,
    pub verbosity: u8,
    pub symbol_server: bool,
    pub latency_secs: u64,
    pub throughput_secs: u64,
    pub stress_secs: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub tool: &'static str,
    pub version: &'static str,
    pub repository: &'static str,
    pub generated_utc: String,
    pub os: &'static str,
    pub arch: &'static str,
    pub check: String,
    pub settings: Settings,
    pub overall: Option<&'static str>,
    pub results: Vec<TestResult>,
    pub sections: Vec<Section>,
    pub notes: Vec<&'static str>,
}

static CURRENT: Mutex<Option<Report>> = Mutex::new(None);

fn grade_name(g: Grade) -> &'static str {
    match g {
        Grade::Perfect => "PERFECT",
        Grade::Excellent => "EXCELLENT",
        Grade::Good => "GOOD",
        Grade::Acceptable => "ACCEPTABLE",
        Grade::Fail => "FAIL",
    }
}

/// Start a new report; the previous one is discarded.
pub fn begin(check: &str, settings: Settings) {
    *CURRENT.lock().unwrap() = Some(Report {
        tool: "DMA Doctor",
        version: env!("CARGO_PKG_VERSION"),
        repository: env!("CARGO_PKG_REPOSITORY"),
        generated_utc: utc_now(),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        check: check.to_string(),
        settings,
        overall: None,
        results: Vec::new(),
        sections: vec![Section {
            title: "General".into(),
            entries: Vec::new(),
        }],
        notes: vec![
            "Lines marked 'native' are printed by LeechCore/MemProcFS themselves; re-run with -v/-vv for more of them.",
            "Grades are heuristics for FT601 (USB 3) based PCILeech FPGA boards.",
        ],
    });
}

pub fn section(title: &str) {
    if let Some(r) = CURRENT.lock().unwrap().as_mut() {
        r.sections.push(Section {
            title: title.to_string(),
            entries: Vec::new(),
        });
    }
}

pub fn push(kind: Kind, text: &str, key: Option<&str>) {
    if let Some(r) = CURRENT.lock().unwrap().as_mut() {
        let entry = Entry {
            kind,
            text: redact(&console::strip_ansi_codes(text)),
            key: key.map(str::to_string),
            grade: None,
        };
        r.sections.last_mut().unwrap().entries.push(entry);
    }
}

pub fn push_result(name: &str, grade: Grade) {
    if let Some(r) = CURRENT.lock().unwrap().as_mut() {
        let g = grade_name(grade);
        let in_summary = r.sections.last().is_some_and(|s| s.title == "Summary");
        if name == "Overall result" {
            r.overall = Some(g);
        } else if in_summary {
            r.results.push(TestResult {
                name: name.to_string(),
                grade: g,
                passed: grade.is_pass(),
            });
        }
        r.sections.last_mut().unwrap().entries.push(Entry {
            kind: Kind::Result,
            text: name.to_string(),
            key: None,
            grade: Some(g),
        });
    }
}

/// Snapshot of the current (last) report, if any run happened.
pub fn current() -> Option<Report> {
    let mut r = CURRENT.lock().unwrap().clone()?;
    r.sections.retain(|s| !s.entries.is_empty());
    Some(r)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Json,
}

impl Format {
    pub fn from_path(p: &Path) -> Self {
        match p
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("json") => Format::Json,
            _ => Format::Markdown,
        }
    }
}

pub fn write(report: &Report, path: &Path, format: Format) -> std::io::Result<()> {
    let text = match format {
        Format::Json => serde_json::to_string_pretty(report).map_err(std::io::Error::other)?,
        Format::Markdown => to_markdown(report),
    };
    std::fs::write(path, text)
}

pub fn to_markdown(r: &Report) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = writeln!(s, "# {} report: {}\n", r.tool, r.check);
    let _ = writeln!(
        s,
        "> Report generated by {} v{} ({}), a diagnostics and benchmark tool for \
         PCILeech-compatible FPGA DMA cards (MemProcFS/LeechCore). It checks, in order: \
         native libraries, the FTDI FT60x USB bridge, the FPGA, the PCIe link to the target, \
         raw DMA reads, then (via MemProcFS) the memory map, a process lookup and \
         latency/throughput/stress tests. Use it to work out what is wrong with the card \
         or setup and what to try next.\n",
        r.tool, r.version, r.repository
    );
    let _ = writeln!(s, "| | |\n|---|---|");
    let _ = writeln!(s, "| Generated (UTC) | {} |", r.generated_utc);
    let _ = writeln!(s, "| Host OS | {} / {} |", r.os, r.arch);
    let _ = writeln!(s, "| Check | {} |", r.check);
    let _ = writeln!(s, "| Device | `{}` |", r.settings.device);
    let _ = writeln!(s, "| Verbosity | {} |", r.settings.verbosity);
    let _ = writeln!(
        s,
        "| Symbol server | {} |",
        if r.settings.symbol_server {
            "on"
        } else {
            "off"
        }
    );
    if let Some(o) = r.overall {
        let _ = writeln!(s, "| **Overall result** | **{o}** |");
    }
    if !r.results.is_empty() {
        let _ = writeln!(s, "\n## Results\n\n| Check | Grade |\n|---|---|");
        for t in &r.results {
            let _ = writeln!(s, "| {} | {} |", t.name, t.grade);
        }
    }
    for sec in &r.sections {
        if sec.title == "Summary" {
            continue;
        }
        let _ = writeln!(s, "\n## {}\n", sec.title);
        for e in &sec.entries {
            let line = match e.kind {
                Kind::Info => format!("- {}", e.text),
                Kind::Ok => format!("- OK: {}", e.text),
                Kind::Warn => format!("- **WARNING:** {}", e.text),
                Kind::Fail => format!("- **FAIL:** {}", e.text),
                Kind::Hint => format!("  - hint: {}", e.text),
                Kind::Explain => format!("  - explanation: {}", e.text),
                Kind::Value => format!("  - {}: `{}`", e.key.as_deref().unwrap_or(""), e.text),
                Kind::Note => format!("- {}", e.text),
                Kind::Result => format!("- **{}: {}**", e.text, e.grade.unwrap_or("?")),
                Kind::Native => format!("- native: `{}`", e.text),
                Kind::Dump => format!(
                    "\n**{}**\n\n```text\n{}```\n",
                    e.key.as_deref().unwrap_or("dump"),
                    e.text
                ),
            };
            let _ = writeln!(s, "{line}");
        }
    }
    let _ = writeln!(s, "\n## Notes\n");
    for n in &r.notes {
        let _ = writeln!(s, "- {n}");
    }
    s
}

/// Replace the user's home directory with `~` so reports can be shared.
fn redact(s: &str) -> String {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    if home.len() > 3 && s.contains(&home) {
        s.replace(&home, "~")
    } else {
        s.to_string()
    }
}

/// `YYYY-MM-DD HH:MM:SS` in UTC, without a date/time dependency.
fn utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// File-name friendly timestamp, e.g. `20261218-173000`.
pub fn stamp() -> String {
    utc_now().replace(['-', ':'], "").replace(' ', "-")
}
