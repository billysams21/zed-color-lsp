# Build zed-color-lsp and install it into Zed as a dev extension from the
# command line. Does what `zed: install dev extension` does (build the crate
# to wasm32-wasip2, write extension.wasm, junction it into
# %LOCALAPPDATA%\Zed\extensions\installed\<id>). A running Zed picks it up
# automatically because it watches that folder.
#
# Run from a normal terminal (not a sandboxed app), from anywhere:
#   & C:\Users\Billy\Projects\zed-color-lsp\scripts\install-dev.ps1
#   ...add -SkipServer to only rebuild the extension.
param([switch]$SkipServer)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$id = 'color-lsp'

if (-not $SkipServer) {
    Write-Host '==> cargo install --path server  (zed-color-lsp.exe -> ~/.cargo/bin)'
    cargo install --path (Join-Path $root 'server')
    if ($LASTEXITCODE) { throw 'server build failed' }
}

Write-Host '==> building extension (wasm32-wasip2)'
rustup target add wasm32-wasip2 | Out-Null
Push-Location $root
try {
    $env:RUSTC_WRAPPER = ''
    cargo build --release --target wasm32-wasip2 --target-dir (Join-Path $root 'target')
    if ($LASTEXITCODE) { throw 'extension build failed' }
} finally { Pop-Location }
Copy-Item (Join-Path $root 'target\wasm32-wasip2\release\color_lsp_zed.wasm') (Join-Path $root 'extension.wasm') -Force

$installed = Join-Path $env:LOCALAPPDATA 'Zed\extensions\installed'
$link = Join-Path $installed $id
if (Test-Path $link) {
    $item = Get-Item $link -Force
    if (-not $item.LinkType) { throw "$link exists and is not a dev-extension link; uninstall it in Zed first" }
    cmd /c rmdir "$link" | Out-Null   # removes the junction only, not the target
}
cmd /c mklink /J "$link" "$root" | Out-Null
if ($LASTEXITCODE) { throw 'mklink failed' }
Write-Host "==> linked $link -> $root"
Write-Host 'Done. Zed reloads extensions automatically; open a .py file to see swatches.'
