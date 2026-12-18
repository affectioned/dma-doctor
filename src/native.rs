//! Locating and sanity-checking the native MemProcFS / LeechCore libraries.
//!
//! The Rust `memprocfs` crate loads `vmm` and `leechcore` dynamically at
//! runtime, so the shared libraries from the MemProcFS release must be present
//! on disk. Most "my card doesn't work" reports are really "a DLL is missing",
//! so this module checks for every file the FPGA path needs and explains what
//! each one is for.

use crate::ui;
use std::path::{Path, PathBuf};

#[cfg(windows)]
mod names {
    pub const VMM: &str = "vmm.dll";
    pub const LEECHCORE: &str = "leechcore.dll";
}
#[cfg(target_os = "linux")]
mod names {
    pub const VMM: &str = "vmm.so";
    pub const LEECHCORE: &str = "leechcore.so";
}
#[cfg(target_os = "macos")]
mod names {
    pub const VMM: &str = "vmm.dylib";
    pub const LEECHCORE: &str = "leechcore.dylib";
}

/// Environment variable that overrides where native libraries are loaded from.
pub const ENV_LIB_DIR: &str = "DMA_DOCTOR_LIB_DIR";

#[derive(Debug, Clone)]
pub struct NativeLibs {
    pub dir: PathBuf,
    pub vmm: PathBuf,
    pub leechcore: PathBuf,
}

/// Directories searched, in order.
fn candidate_dirs(cli: Option<&Path>) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = cli {
        v.push(p.to_path_buf());
    }
    if let Some(p) = std::env::var_os(ENV_LIB_DIR) {
        v.push(PathBuf::from(p));
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        v.push(exe_dir.join("memprocfs"));
        v.push(exe_dir);
    }
    if let Ok(cwd) = std::env::current_dir() {
        v.push(cwd.join("memprocfs"));
        v.push(cwd);
    }
    v.dedup();
    v
}

/// Find a directory that contains both vmm and leechcore.
pub fn locate(cli: Option<&Path>) -> Result<NativeLibs, Vec<PathBuf>> {
    let dirs = candidate_dirs(cli);
    for dir in &dirs {
        let vmm = dir.join(names::VMM);
        let lc = dir.join(names::LEECHCORE);
        if vmm.is_file() && lc.is_file() {
            let dir = strip_verbatim(dir.canonicalize().unwrap_or_else(|_| dir.clone()));
            prepare_search_path(&dir);
            return Ok(NativeLibs {
                vmm: dir.join(names::VMM),
                leechcore: dir.join(names::LEECHCORE),
                dir,
            });
        }
    }
    Err(dirs)
}

/// `canonicalize` on Windows yields `\\?\C:\...`; keep paths human friendly.
fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

/// Make sure dependent libraries (FTD3XX, vcruntime, ...) are found next to
/// vmm/leechcore even when they are not in the executable's folder.
#[cfg(windows)]
fn prepare_search_path(dir: &Path) {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 string that outlives the call.
    unsafe {
        windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW(wide.as_ptr());
    }
}

#[cfg(not(windows))]
fn prepare_search_path(_dir: &Path) {
    // LeechCore resolves its sibling libraries (FT601 driver etc.) relative to
    // its own location on Linux/macOS, so nothing to do here.
}

/// Explain what to do when vmm/leechcore are not found at all.
pub fn explain_missing(searched: &[PathBuf]) {
    ui::fail(format!(
        "Could not find {} and {}.",
        names::VMM,
        names::LEECHCORE
    ));
    ui::hint(
        "These come from the MemProcFS release (https://github.com/ufrisk/MemProcFS/releases).",
    );
    #[cfg(windows)]
    ui::hint("Run scripts\\fetch-memprocfs.ps1 to download them next to the executable.");
    #[cfg(not(windows))]
    ui::hint("Run scripts/fetch-memprocfs.sh to download them next to the executable.");
    ui::hint(format!(
        "Or point to an existing MemProcFS folder with --lib-dir <DIR> or ${ENV_LIB_DIR}."
    ));
    ui::line(format!("       {}", ui::dim("Searched:")));
    for d in searched {
        ui::line(format!("         {}", ui::dim(d.display())));
    }
}

struct Companion {
    /// Any one of these file names satisfies the requirement.
    files: &'static [&'static str],
    purpose: &'static str,
    /// Missing it breaks FPGA access (vs. only degrading features).
    required_for_fpga: bool,
}

#[cfg(windows)]
const COMPANIONS: &[Companion] = &[
    Companion {
        files: &["FTD3XX.dll", "FTD3XXWU.dll", "leechcore_driver.dll"],
        purpose: "FT601 USB driver library (talks to the card over USB 3)",
        required_for_fpga: true,
    },
    Companion {
        files: &["vcruntime140.dll"],
        purpose: "Microsoft VC++ runtime",
        required_for_fpga: false,
    },
    Companion {
        files: &["tinylz4.dll"],
        purpose: "LZ4 compression (remote/agent mode)",
        required_for_fpga: false,
    },
    Companion {
        files: &["dbghelp.dll"],
        purpose: "PDB symbol parsing (Windows target analysis)",
        required_for_fpga: false,
    },
    Companion {
        files: &["symsrv.dll"],
        purpose: "Microsoft symbol server download",
        required_for_fpga: false,
    },
    Companion {
        files: &["info.db"],
        purpose: "offline symbol database (Windows target analysis)",
        required_for_fpga: false,
    },
];

#[cfg(not(windows))]
const COMPANIONS: &[Companion] = &[
    Companion {
        files: &[
            "leechcore_ft601_driver_linux.so",
            "leechcore_ft601_driver_macos.dylib",
        ],
        purpose: "FT601 USB driver (libusb based) — talks to the card over USB 3",
        required_for_fpga: true,
    },
    Companion {
        files: &["info.db"],
        purpose: "offline symbol database (Windows target analysis)",
        required_for_fpga: false,
    },
    Companion {
        files: &["libpdbcrust.so", "libpdbcrust2.so"],
        purpose: "PDB symbol parsing (Windows target analysis)",
        required_for_fpga: false,
    },
];

/// Check the companion files. Returns `false` if something required for FPGA
/// access is missing.
pub fn check_companions(libs: &NativeLibs) -> bool {
    let mut all_required_ok = true;
    for c in COMPANIONS {
        let found = c.files.iter().find(|f| libs.dir.join(f).is_file());
        match found {
            Some(f) => ui::kv(f, ui::dim(c.purpose)),
            None if c.required_for_fpga => {
                all_required_ok = false;
                ui::fail(format!("Missing {} — {}", c.files.join(" / "), c.purpose));
                ui::hint("Re-extract the full MemProcFS release into the library folder.");
            }
            None => {
                // vcruntime is normally installed system wide; only mention it softly.
                ui::warn(format!(
                    "Not found: {} — {}",
                    c.files.join(" / "),
                    c.purpose
                ));
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        // SAFETY: loading the system libusb has no initialisation side effects.
        match unsafe { libloading::Library::new("libusb-1.0.so.0") } {
            Ok(_) => ui::kv("libusb-1.0.so.0", ui::dim("system USB library")),
            Err(_) => {
                all_required_ok = false;
                ui::fail("libusb-1.0 is not installed — the FT601 driver needs it.");
                ui::hint(
                    "Debian/Ubuntu: sudo apt install libusb-1.0-0   Fedora: sudo dnf install libusbx",
                );
                ui::hint("Arch: sudo pacman -S libusb");
            }
        }
    }
    all_required_ok
}

/// Turn a dynamic-loader error into something a human can act on.
pub fn explain_load_error(path: &Path, err: &dyn std::fmt::Display) {
    let msg = err.to_string();
    ui::fail(format!("Failed to load {}", path.display()));
    ui::kv("loader error", &msg);
    #[cfg(windows)]
    {
        if msg.contains("(os error 126)") {
            ui::hint("Error 126 = a DLL that this library depends on is missing.");
            ui::hint(
                "Install the Microsoft VC++ 2015-2022 x64 redistributable (vc_redist.x64.exe)",
            );
            ui::hint("and keep every DLL from the MemProcFS release in the same folder.");
        } else if msg.contains("(os error 193)") {
            ui::hint(
                "Error 193 = wrong architecture. Use the win_x64 MemProcFS release with a 64-bit build.",
            );
        } else if msg.contains("(os error 5)") {
            ui::hint("Access denied. Check antivirus quarantine / file permissions.");
        }
    }
    #[cfg(not(windows))]
    {
        if msg.contains("wrong ELF class") || msg.contains("cannot open shared object") {
            ui::hint(
                "Make sure you use the MemProcFS build for this CPU (linux_x64 vs linux_aarch64).",
            );
        }
        if msg.contains("GLIBC") {
            ui::hint(
                "Your glibc is older than the one MemProcFS was built against. Use a newer distro.",
            );
        }
    }
}
