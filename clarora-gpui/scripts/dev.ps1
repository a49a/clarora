# Launch the local GPUI desktop client without requiring Node/npm.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
& (Join-Path $PSScriptRoot 'install-pdfium-windows.ps1') -Output (Join-Path $root 'target/debug')
& cargo run --manifest-path (Join-Path $root 'Cargo.toml') --locked -- @args
exit $LASTEXITCODE
