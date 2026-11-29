param(
    [Parameter(Mandatory = $true)][string]$Output,
    [ValidateSet('Auto','CN','Official')][string]$Source = 'Official',
    [string]$Cache
)
$ErrorActionPreference = 'Stop'
$Output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
$target = Join-Path $Output 'pdfium.dll'
if (Test-Path -LiteralPath $target -PathType Leaf) { return }

. (Join-Path $PSScriptRoot 'windows-dev-assets.ps1')
$tar = Get-DevSystemTool 'tar.exe'
$Source = Get-DevSource $Source
if (-not $Cache -and $env:CLARORA_DEV_CACHE) {
    $Cache = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($env:CLARORA_DEV_CACHE)
}
if (-not $Cache) { $Cache = Join-Path $PSScriptRoot '../target/windows-dev-cache' }

$lock = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'windows-runtime-lock.json') -Raw -Encoding UTF8 |
    ConvertFrom-Json
$pdfium = @($lock.artifacts | Where-Object { $_.name -eq 'pdfium' })
if ($pdfium.Count -ne 1) { throw 'Expected one PDFium entry in windows-runtime-lock.json.' }
$pin = $pdfium[0]

Write-Host "正在安装固定版本 PDFium ($($pin.version))"
$staging = Join-Path $Output ('.pdfium-' + [Guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($staging)
try {
    $archive = Get-DevArtifact $pin $Cache $Source
    & $tar -xzf $archive -C $staging -- bin/pdfium.dll LICENSE licenses
    if ($LASTEXITCODE -ne 0) { throw "PDFium extraction failed (tar exit $LASTEXITCODE)." }

    $dll = Join-Path $staging 'bin/pdfium.dll'
    if ((Get-Item -LiteralPath $dll).Length -eq 0) { throw 'The PDFium runtime is empty.' }

    $licenses = Join-Path $Output 'pdfium-licenses'
    $stagedLicenses = Join-Path $staging 'pdfium-licenses'
    $null = [IO.Directory]::CreateDirectory($stagedLicenses)
    Move-Item -LiteralPath (Join-Path $staging 'LICENSE'), (Join-Path $staging 'licenses') -Destination $stagedLicenses

    # Publish the verified DLL last. A second launcher can finish the same install first.
    try {
        [IO.Directory]::Move($stagedLicenses, $licenses)
    } catch [IO.IOException] {
        if (-not (Test-Path -LiteralPath $licenses -PathType Container)) { throw }
    }
    try {
        [IO.File]::Move($dll, $target)
    } catch [IO.IOException] {
        if (-not (Test-Path -LiteralPath $target -PathType Leaf)) { throw }
    }
} finally {
    Remove-Item -LiteralPath $staging -Force -Recurse -ErrorAction SilentlyContinue
}
