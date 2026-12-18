//! DMA Doctor — PCILeech FPGA card diagnostics and benchmarks.
//!
//! For educational and research purposes only. See README.md.

mod bench;
mod bundle;
mod diagnose;
mod firmware;
mod leechcore;
mod native;
mod report;
mod ui;
mod usb;

use clap::{Parser, Subcommand};
use console::style;
use std::io::IsTerminal;
use std::path::PathBuf;
use ui::Grade;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO_URL: &str = env!("CARGO_PKG_REPOSITORY");

#[derive(Parser, Debug)]
#[command(
    name = "dma-doctor",
    version,
    about = "PCILeech FPGA DMA card tester and troubleshooter"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,

    /// LeechCore device connection string (e.g. "fpga", "fpga://algo=0").
    #[arg(short, long, default_value = "fpga", global = true)]
    device: String,

    /// Verbosity of LeechCore/MemProcFS output (-v, -vv, -vvv).
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    verbose: u8,

    /// Folder containing vmm / leechcore (default: next to the executable).
    #[arg(long, global = true, value_name = "DIR")]
    lib_dir: Option<PathBuf>,

    /// Mirror all console output to a plain-text log file.
    #[arg(long, global = true, value_name = "FILE")]
    log: Option<PathBuf>,

    /// Latency test duration in seconds.
    #[arg(long, default_value_t = 10, global = true)]
    latency_secs: u64,

    /// Throughput test duration in seconds.
    #[arg(long, default_value_t = 10, global = true)]
    throughput_secs: u64,

    /// Stress test duration in seconds (press Q to stop early in a terminal).
    #[arg(long, default_value_t = 60, global = true)]
    stress_secs: u64,

    /// Allow MemProcFS to download debug symbols from the Microsoft Symbol Server
    /// (Windows shows Microsoft's symbol license dialog on first use). Off by default;
    /// the bundled offline symbol database covers most Windows builds.
    #[arg(long, global = true)]
    symbol_server: bool,

    /// Save a shareable report of the run (e.g. to paste into an issue or an LLM).
    /// `.json` gives JSON, anything else Markdown.
    #[arg(long, global = true, value_name = "FILE")]
    report: Option<PathBuf>,

    /// Disable coloured output.
    #[arg(long, global = true)]
    no_color: bool,
}

#[derive(Subcommand, Debug, Clone, Copy, PartialEq, Eq)]
enum Cmd {
    /// Hardware diagnosis only (USB, FPGA, PCIe link, raw DMA). No target OS analysis.
    Diagnose,
    /// Diagnosis, then latency and throughput tests.
    Test,
    /// Everything: diagnosis with firmware details, latency, throughput and stress test.
    All,
    /// 4 KiB random read latency test.
    Latency,
    /// 16 MiB read throughput test.
    Throughput,
    /// 8-thread 16 MiB read stress test.
    Stress,
    /// List FTDI FT60x USB devices and their status.
    Usb,
    /// Hardware diagnosis plus firmware details: the card's PCIe config space,
    /// capabilities, PHY link state and FPGA registers (read-only).
    Firmware,
    /// Interactive menu (default when run from a terminal without a command).
    Menu,
}

fn main() {
    let cli = Cli::parse();
    if cli.no_color {
        console::set_colors_enabled(false);
    }
    if let Some(p) = &cli.log
        && let Err(e) = ui::set_log_file(p)
    {
        eprintln!("cannot create log file {}: {e}", p.display());
        std::process::exit(2);
    }
    banner();

    let no_command = cli.command.is_none();
    let cmd = cli.command.unwrap_or(if std::io::stdin().is_terminal() {
        Cmd::Menu
    } else {
        Cmd::All
    });
    let code = match cmd {
        Cmd::Menu => menu(cli),
        other => {
            let code = run_check(&cli, other, false);
            if let Some(p) = &cli.report {
                export_report_to(p, report::Format::from_path(p));
            }
            code
        }
    };
    if cmd == Cmd::Menu || (std::io::stdin().is_terminal() && no_command) {
        pause();
    }
    std::process::exit(code);
}

fn banner() {
    ui::line(format!(
        "{}",
        style(format!("DMA Doctor v{VERSION}")).cyan().bold()
    ));
    ui::line(format!("{}", ui::dim(REPO_URL)));
    ui::blank();
    ui::line(format!(
        "{}",
        style(
            "DISCLAIMER: For educational and research purposes only. Only use on hardware you own"
        )
        .yellow()
    ));
    ui::line(format!(
        "{}",
        style("or are explicitly authorised to test. Provided \"AS IS\" without warranty (MIT License).").yellow()
    ));
}

fn pause() {
    if !std::io::stdin().is_terminal() {
        return;
    }
    ui::blank();
    ui::line(format!("{}", ui::dim("Press Enter to exit…")));
    let _ = std::io::stdin().read_line(&mut String::new());
}

fn usb_report() {
    ui::header("FTDI FT60x USB devices");
    match usb::scan() {
        Err(e) => ui::warn(e),
        Ok(l) if l.is_empty() => ui::warn("None found."),
        Ok(l) => {
            for d in l {
                ui::ok(format!("{} — {}", usb::chip_name(d.pid), d.description));
                if let Some(v) = d.driver {
                    ui::kv("driver", v);
                }
                if let Some(v) = d.speed_mbps {
                    ui::kv("speed", format!("{v} Mbit/s"));
                }
                if let Some(v) = d.accessible {
                    ui::kv("accessible", v);
                }
                if let Some(v) = d.problem {
                    ui::warn(v);
                }
            }
        }
    }
}

fn check_name(cmd: Cmd) -> &'static str {
    match cmd {
        Cmd::Diagnose => "Hardware diagnosis",
        Cmd::Test => "Diagnosis + latency + throughput",
        Cmd::All => "Full check",
        Cmd::Latency => "Latency test",
        Cmd::Throughput => "Throughput test",
        Cmd::Stress => "Stress test",
        Cmd::Usb => "USB device list",
        Cmd::Firmware => "Firmware details",
        Cmd::Menu => "Menu",
    }
}

/// Run one check with a fresh report recording.
fn run_check(cli: &Cli, cmd: Cmd, interactive: bool) -> i32 {
    report::begin(
        check_name(cmd),
        report::Settings {
            device: cli.device.clone(),
            verbosity: cli.verbose,
            symbol_server: cli.symbol_server,
            latency_secs: cli.latency_secs,
            throughput_secs: cli.throughput_secs,
            stress_secs: cli.stress_secs,
        },
    );
    if cmd == Cmd::Usb {
        usb_report();
        return 0;
    }
    run_batch(cli, cmd, interactive)
}

fn export_report_to(path: &std::path::Path, format: report::Format) -> bool {
    let Some(r) = report::current() else {
        ui::warn("Nothing to export yet — run a check first.");
        return false;
    };
    match report::write(&r, path, format) {
        Ok(()) => {
            let shown = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
            let shown = shown
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_string();
            ui::line(format!(
                "{} Report saved: {shown}",
                style("[ OK ]").black().on_green()
            ));
            true
        }
        Err(e) => {
            ui::fail(format!("Could not write report {}: {e}", path.display()));
            false
        }
    }
}

/// Menu export: Markdown (for reading / pasting into an LLM) and JSON side by side.
fn export_last_report() {
    if report::current().is_none() {
        ui::warn("Nothing to export yet — run a check first.");
        return;
    }
    let base = format!("dma-doctor-report-{}", report::stamp());
    let md = PathBuf::from(format!("{base}.md"));
    if export_report_to(&md, report::Format::Markdown) {
        export_report_to(&PathBuf::from(format!("{base}.json")), report::Format::Json);
        ui::hint("Paste the .md file into an LLM or a GitHub issue to get help with your card.");
    }
}

fn find_libs(cli: &Cli) -> Option<native::NativeLibs> {
    if cli.lib_dir.is_none() {
        // Single-file release builds carry the libraries inside the exe.
        match bundle::extract() {
            Ok(Some(dir)) => {
                return native::locate(Some(&dir)).ok();
            }
            Ok(None) => {}
            Err(e) => {
                ui::fail(format!(
                    "Could not unpack the bundled MemProcFS libraries: {e:#}"
                ));
                ui::hint(
                    "Check free disk space / permissions, or use --lib-dir with a MemProcFS folder.",
                );
            }
        }
    }
    match native::locate(cli.lib_dir.as_deref()) {
        Ok(l) => Some(l),
        Err(searched) => {
            native::explain_missing(&searched);
            None
        }
    }
}

/// Run a sequence of steps; returns the process exit code
/// (0 = all passed, 1 = a test failed, 2 = could not run).
fn run_batch(cli: &Cli, cmd: Cmd, interactive: bool) -> i32 {
    let Some(libs) = find_libs(cli) else { return 2 };
    let mut grades: Vec<(&str, Grade)> = Vec::new();

    let wants_diag = matches!(cmd, Cmd::Diagnose | Cmd::Test | Cmd::All | Cmd::Firmware);
    if wants_diag {
        // The full check and the firmware command include the firmware dump.
        let full_firmware = matches!(cmd, Cmd::Firmware | Cmd::All);
        let d = diagnose::run(&libs, &cli.device, cli.verbose, full_firmware);
        diagnose::summarize(&d);
        grades.push(("Hardware diagnosis", d.verdict.grade()));
        if !d.verdict.can_continue() || matches!(cmd, Cmd::Diagnose | Cmd::Firmware) {
            return finish(&grades);
        }
    }

    let Some(session) = bench::open_session(&libs, &cli.device, cli.verbose, cli.symbol_server)
    else {
        if !wants_diag {
            ui::hint("Run the 'diagnose' command to check the card at the hardware level.");
        }
        grades.push(("MemProcFS initialization", Grade::Fail));
        return finish(&grades);
    };
    if matches!(cmd, Cmd::Test | Cmd::All | Cmd::Latency) {
        grades.push((
            "Latency test",
            bench::latency_test(&session, cli.latency_secs),
        ));
    }
    if matches!(cmd, Cmd::Test | Cmd::All | Cmd::Throughput) {
        grades.push((
            "Throughput test",
            bench::throughput_test(&session, cli.throughput_secs),
        ));
    }
    if matches!(cmd, Cmd::All | Cmd::Stress) {
        grades.push((
            "Stress test",
            bench::stress_test(&session, cli.stress_secs, interactive),
        ));
    }
    ui::capture_native(|| drop(session));
    finish(&grades)
}

fn finish(grades: &[(&str, Grade)]) -> i32 {
    ui::header("Summary");
    for (n, g) in grades {
        ui::result(n, *g);
    }
    let worst = grades.iter().map(|g| g.1).max().unwrap_or(Grade::Fail);
    ui::blank();
    ui::result("Overall result", worst);
    if worst.is_pass() { 0 } else { 1 }
}

fn menu(mut cli: Cli) -> i32 {
    use dialoguer::{Input, Select, theme::ColorfulTheme};
    let theme = ColorfulTheme::default();
    let mut last = 0;
    loop {
        ui::blank();
        ui::line(format!(
            "{} device: {}   verbosity: {}   symbol server: {}",
            ui::dim("settings ·"),
            style(&cli.device).green(),
            style(["normal", "-v", "-vv", "-vvv"][cli.verbose.min(3) as usize]).green(),
            style(if cli.symbol_server { "on" } else { "off" }).green()
        ));
        let stress_label = format!("Stress test ({} s, Q stops early)", cli.stress_secs);
        let items = [
            "Full check: diagnose + firmware details + latency + throughput + stress (recommended)",
            "Diagnose card (USB / FPGA / PCIe / DMA) — works without a Windows target",
            "Latency test",
            "Throughput test",
            stress_label.as_str(),
            "Show FT60x USB devices",
            "Firmware details (PCIe config space, PHY, FPGA registers) — for firmware developers",
            "Export last report (Markdown + JSON, e.g. to paste into an LLM)",
            "Change device connection string",
            "Change logging level",
            "Toggle Microsoft symbol server (only needed for very new Windows builds)",
            "Exit",
        ];
        let Ok(choice) = Select::with_theme(&theme)
            .with_prompt("Make a selection")
            .items(items)
            .default(last)
            .interact()
        else {
            return 0;
        };
        last = choice;
        match choice {
            0 => {
                run_check(&cli, Cmd::All, true);
            }
            1 => {
                run_check(&cli, Cmd::Diagnose, true);
            }
            2 => {
                run_check(&cli, Cmd::Latency, true);
            }
            3 => {
                run_check(&cli, Cmd::Throughput, true);
            }
            4 => {
                run_check(&cli, Cmd::Stress, true);
            }
            5 => {
                run_check(&cli, Cmd::Usb, true);
            }
            6 => {
                run_check(&cli, Cmd::Firmware, true);
            }
            7 => export_last_report(),
            8 => {
                let opts = [
                    "fpga (default)",
                    "fpga://algo=0 (normal async)",
                    "fpga://algo=1 (tiny TLPs — slow, for problematic firmware)",
                    "fpga://algo=2 (synchronous)",
                    "custom…",
                ];
                if let Ok(i) = Select::with_theme(&theme)
                    .with_prompt("Device connection string")
                    .items(opts)
                    .default(0)
                    .interact()
                {
                    cli.device = match i {
                        0 => "fpga".into(),
                        1 => "fpga://algo=0".into(),
                        2 => "fpga://algo=1".into(),
                        3 => "fpga://algo=2".into(),
                        _ => Input::<String>::with_theme(&theme)
                            .with_prompt("Enter custom connection string")
                            .with_initial_text(cli.device.clone())
                            .interact_text()
                            .unwrap_or(cli.device.clone()),
                    };
                    ui::ok(format!("Device connection string set to {}", cli.device));
                }
            }
            9 => {
                let opts = [
                    "normal",
                    "-v (verbose)",
                    "-vv (extra verbose)",
                    "-vvv (TLP trace — very noisy)",
                ];
                if let Ok(i) = Select::with_theme(&theme)
                    .with_prompt("Logging level")
                    .items(opts)
                    .default(cli.verbose.min(3) as usize)
                    .interact()
                {
                    cli.verbose = i as u8;
                    ui::ok(format!("Logging level set to {}", opts[i]));
                }
            }
            10 => {
                cli.symbol_server = !cli.symbol_server;
                if cli.symbol_server {
                    ui::ok("Symbol server enabled.");
                    ui::hint(
                        "Windows may ask you to accept Microsoft's symbol license on first use.",
                    );
                } else {
                    ui::ok("Symbol server disabled (offline symbols only).");
                }
            }
            _ => return 0,
        }
    }
}
