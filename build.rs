//! Optional single-file bundling of the MemProcFS native libraries.
//!
//! When `DMA_DOCTOR_BUNDLE_DIR` points at an extracted MemProcFS release, the
//! files listed below are embedded into the executable and unpacked to a
//! per-user cache folder on first run (see src/bundle.rs). Without the
//! variable the build is "slim" and loads the libraries from disk.

use std::env;
use std::fmt::Write as _;
use std::path::PathBuf;

const WINDOWS_FILES: &[&str] = &[
    "vmm.dll",
    "leechcore.dll",
    "leechcore_driver.dll",
    "FTD3XX.dll",
    "FTD3XXWU.dll",
    "tinylz4.dll",
    "dbghelp.dll",
    "symsrv.dll",
    "vcruntime140.dll",
    "info.db",
];

const UNIX_FILES: &[&str] = &[
    "vmm.so",
    "leechcore.so",
    "leechcore_driver.so",
    "leechcore_ft601_driver_linux.so",
    "libMSCompression.so",
    "libpdbcrust.so",
    "libpdbcrust2.so",
    "info.db",
];

fn main() {
    println!("cargo:rerun-if-env-changed=DMA_DOCTOR_BUNDLE_DIR");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("bundle_files.rs");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let mut code = String::new();

    match env::var_os("DMA_DOCTOR_BUNDLE_DIR") {
        None => {
            code.push_str(
                "pub const HASH: &str = \"\";\npub static FILES: &[(&str, &[u8])] = &[];\n",
            );
        }
        Some(dir) => {
            let dir = PathBuf::from(dir);
            let list = if target_os == "windows" {
                WINDOWS_FILES
            } else {
                UNIX_FILES
            };
            // FNV-1a over all embedded bytes -> cache folder name.
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            let mut entries = String::new();
            for name in list {
                let p = dir.join(name);
                println!("cargo:rerun-if-changed={}", p.display());
                let bytes = std::fs::read(&p).unwrap_or_else(|e| {
                    panic!(
                        "DMA_DOCTOR_BUNDLE_DIR is set but {} cannot be read: {e}",
                        p.display()
                    )
                });
                for b in name.bytes().chain(bytes.iter().copied()) {
                    hash ^= b as u64;
                    hash = hash.wrapping_mul(0x100_0000_01b3);
                }
                let abs = p.canonicalize().unwrap();
                writeln!(
                    entries,
                    "    ({name:?}, include_bytes!({:?})),",
                    abs.to_string_lossy()
                )
                .unwrap();
            }
            write!(code, "pub const HASH: &str = \"{hash:016x}\";\npub static FILES: &[(&str, &[u8])] = &[\n{entries}];\n")
                .unwrap();
        }
    }
    std::fs::write(out, code).unwrap();
}
