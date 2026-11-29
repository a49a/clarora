# Launch the local GPUI desktop client without requiring Node/npm.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$cargo = Get-Command cargo -CommandType Application -ErrorAction SilentlyContinue
if (-not $cargo) {
    [Console]::Error.WriteLine('无法启动 Clarora，找不到 Cargo。请从 https://rustup.rs/ 安装 Rust MSVC 工具链，再打开终端重试。')
    exit 1
}
try {
    & $cargo.Source --version *> $null
    $cargoReady = $LASTEXITCODE -eq 0
} catch {
    $cargoReady = $false
}
if (-not $cargoReady) {
    [Console]::Error.WriteLine('找到了 Cargo，但它无法运行。请执行 cargo --version 查看原因，并检查 rustup 的默认 Rust 工具链。')
    exit 1
}

& (Join-Path $PSScriptRoot 'install-pdfium-windows.ps1') -Output (Join-Path $root 'target/debug')
& $cargo.Source run --manifest-path (Join-Path $root 'Cargo.toml') --locked -- @args
exit $LASTEXITCODE
