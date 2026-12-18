#!/usr/bin/env bash
# Print the GitHub release notes for a tag: the fixed header and download table,
# with that tag's CHANGELOG.md section under "What's new".
# Usage: scripts/release-notes.sh v1.2.1 [CHANGELOG.md]
set -euo pipefail

tag="${1:?usage: release-notes.sh <tag> [changelog]}"
changelog="${2:-CHANGELOG.md}"

# Lines after "## <tag>" up to the next "## " heading, trimmed of blank edges.
section=""
if [ -f "$changelog" ]; then
  section=$(awk -v tag="$tag" '
    /^## / { if (found) exit; found = ($2 == tag) ; next }
    found { print }
  ' "$changelog" | sed -e '/./,$!d' | sed -e ':a' -e '/^\n*$/{$d;N;ba' -e '}')
fi
if [ -z "$section" ]; then
  echo "::warning::No '## $tag' section in $changelog; release notes have no What's new." >&2
fi

echo "**For educational and research purposes only.** Use only on hardware you own or are authorised to test."
echo
if [ -n "$section" ]; then
  echo "## What's new"
  echo
  printf '%s\n' "$section"
  echo
fi
cat <<'EOF'
| Download | What it is |
|---|---|
| `dma-doctor-windows-x64.zip` | **Recommended for Windows.** Unzip and run `dma-doctor.exe`. The exe sits next to the MemProcFS DLLs. |
| `dma-doctor-windows-x64-standalone.exe` | Single file. Unpacks MemProcFS to `%LOCALAPPDATA%\dma-doctor` on first start. ⚠️ Microsoft Defender currently flags this unsigned build as `Trojan:Win32/RemcosRAT.Z!MTB`, a machine-learning false positive ([details](https://github.com/affectioned/dma-doctor#antivirus-false-positives)). Use the `.zip` instead. |
| `dma-doctor-linux-x64-standalone` | Single file for Linux (`chmod +x`, needs `libusb-1.0`). |
| `dma-doctor-linux-x64.tar.gz` | Portable folder for Linux, includes the udev rule. |

Check your download against `SHA256SUMS.txt`. Every file was built by GitHub Actions from the tagged commit.

Bundles MemProcFS/LeechCore (AGPL-3.0, © Ulf Frisk, source: https://github.com/ufrisk/MemProcFS) and the FTDI D3XX library; license texts are in the archives under `third-party/`.
EOF
