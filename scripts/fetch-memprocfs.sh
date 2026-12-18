#!/usr/bin/env bash
# Downloads the MemProcFS release this tool is built against and copies the
# native libraries it needs into a destination folder (default: ./memprocfs).
#
#   scripts/fetch-memprocfs.sh                  # -> ./memprocfs
#   scripts/fetch-memprocfs.sh target/release
set -euo pipefail

DEST="${1:-memprocfs}"
TAG="${MEMPROCFS_TAG:-v5.19}"
case "$(uname -m)" in
  x86_64|amd64) ARCH="linux_x64" ;;
  aarch64|arm64) ARCH="linux_aarch64" ;;
  *) echo "unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac

FILES=(vmm.so leechcore.so leechcore_driver.so leechcore_ft601_driver_linux.so
       libMSCompression.so libpdbcrust.so libpdbcrust2.so info.db)
LICENSES=(LICENSE.txt license_info_all.txt license_libmscompression.txt license_libpdbcrust.txt license_lz4.txt)

url=$(curl -fsSL -H "User-Agent: lone-dma-test" \
  "https://api.github.com/repos/ufrisk/MemProcFS/releases/tags/${TAG}" |
  grep -o '"browser_download_url": *"[^"]*'"${ARCH}"'[^"]*\.tar\.gz"' | head -n1 | sed 's/.*"\(https[^"]*\)"/\1/')
[ -n "$url" ] || { echo "no ${ARCH} asset in MemProcFS ${TAG}" >&2; exit 1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
echo "Downloading ${url##*/}..."
curl -fsSL -o "$tmp/mpfs.tar.gz" "$url"
mkdir -p "$tmp/x" "$DEST/third-party"
tar -xzf "$tmp/mpfs.tar.gz" -C "$tmp/x"
for f in "${FILES[@]}"; do install -m 0755 "$tmp/x/$f" "$DEST/$f"; done
for f in "${LICENSES[@]}"; do [ -f "$tmp/x/$f" ] && cp "$tmp/x/$f" "$DEST/third-party/memprocfs-$f"; done
echo "MemProcFS libraries copied to $(cd "$DEST" && pwd)"
