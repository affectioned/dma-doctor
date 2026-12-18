//! Unpacks native libraries embedded at build time (see build.rs).

use anyhow::{Context, Result};
use std::path::PathBuf;

mod files {
    include!(concat!(env!("OUT_DIR"), "/bundle_files.rs"));
}

/// Per-user cache folder for this build's libraries.
fn cache_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")));
    base.map(|b| {
        b.join("lone-dma-test")
            .join(format!("memprocfs-{}", files::HASH))
    })
}

/// If this is a bundled build, make sure the libraries are on disk and return
/// their folder. Returns `Ok(None)` for slim builds.
pub fn extract() -> Result<Option<PathBuf>> {
    if files::FILES.is_empty() {
        return Ok(None);
    }
    let dir =
        cache_dir().context("cannot determine a cache folder (LOCALAPPDATA / HOME not set)")?;
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    for (name, bytes) in files::FILES {
        let path = dir.join(name);
        if std::fs::metadata(&path)
            .map(|m| m.len() == bytes.len() as u64)
            .unwrap_or(false)
        {
            continue;
        }
        // Write to a temp name and rename, so a concurrent run never sees a partial file.
        let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        }
        if std::fs::rename(&tmp, &path).is_err() {
            // Another instance won the race (or the DLL is in use) — fine if the size matches.
            let _ = std::fs::remove_file(&tmp);
        }
    }
    Ok(Some(dir))
}
