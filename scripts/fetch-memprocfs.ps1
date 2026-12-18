# Downloads the MemProcFS release this tool is built against and copies the
# native libraries it needs into a destination folder (default: .\memprocfs).
#
#   .\scripts\fetch-memprocfs.ps1                     # -> .\memprocfs
#   .\scripts\fetch-memprocfs.ps1 -Dest target\release
param(
    [string]$Dest = "memprocfs",
    [string]$Tag = "v5.19",
    [string]$AssetPattern = "MemProcFS_files_and_binaries_v5.19.*-win_x64-*.zip"
)
$ErrorActionPreference = "Stop"

$files = @(
    "vmm.dll", "leechcore.dll", "leechcore_driver.dll", "FTD3XX.dll", "FTD3XXWU.dll",
    "tinylz4.dll", "dbghelp.dll", "symsrv.dll", "vcruntime140.dll", "info.db"
)
$licenses = @("LICENSE.txt", "license_info_all.txt", "license_dbghelp.txt", "license_lz4.txt", "redist_vcruntime.txt", "redist_dbghelp.txt")

$release = Invoke-RestMethod -Headers @{ "User-Agent" = "lone-dma-test" } `
    -Uri "https://api.github.com/repos/ufrisk/MemProcFS/releases/tags/$Tag"
$asset = $release.assets | Where-Object { $_.name -like $AssetPattern } | Select-Object -First 1
if (-not $asset) { throw "No asset matching '$AssetPattern' in MemProcFS $Tag" }

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("memprocfs-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force $tmp | Out-Null
try {
    $zip = Join-Path $tmp $asset.name
    Write-Host "Downloading $($asset.name)..."
    Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zip -UseBasicParsing
    Expand-Archive -Path $zip -DestinationPath (Join-Path $tmp "x") -Force
    New-Item -ItemType Directory -Force $Dest | Out-Null
    $tp = Join-Path $Dest "third-party"
    New-Item -ItemType Directory -Force $tp | Out-Null
    foreach ($f in $files) { Copy-Item (Join-Path $tmp "x\$f") $Dest -Force }
    foreach ($f in $licenses) {
        $src = Join-Path $tmp "x\$f"
        if (Test-Path $src) { Copy-Item $src (Join-Path $tp "memprocfs-$f") -Force }
    }
    Write-Host "MemProcFS libraries copied to $((Resolve-Path $Dest).Path)"
} finally {
    Remove-Item -Recurse -Force $tmp
}
