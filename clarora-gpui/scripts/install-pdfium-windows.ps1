param(
    [Parameter(Mandatory = $true)][string]$Output
)
$ErrorActionPreference = 'Stop'
$Output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
$target = Join-Path $Output 'pdfium.dll'
if (Test-Path -LiteralPath $target -PathType Leaf) { return }

$missingTools = @('curl.exe', 'tar.exe' | Where-Object {
    -not (Get-Command $_ -CommandType Application -ErrorAction SilentlyContinue)
})
if ($missingTools.Count -gt 0) {
    throw "无法准备 PDFium，找不到 $($missingTools -join '、')。请确认这些 Windows 自带工具可用、系统目录已加入 PATH，再打开终端重试。"
}

$lock = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'windows-runtime-lock.json') -Raw -Encoding UTF8 |
    ConvertFrom-Json
$pdfium = @($lock.artifacts | Where-Object { $_.name -eq 'pdfium' })
if ($pdfium.Count -ne 1) { throw 'Expected one PDFium entry in windows-runtime-lock.json.' }
$pin = $pdfium[0]

Write-Host "正在安装固定版本 PDFium ($($pin.version))"
$staging = Join-Path $Output ('.pdfium-' + [Guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($staging)
try {
    $archive = Join-Path $staging 'pdfium.tgz'
    & curl.exe --disable --fail --location --silent --show-error --max-time 60 --output $archive $pin.url
    if ($LASTEXITCODE -ne 0) { throw "PDFium download failed (curl exit $LASTEXITCODE). Check access to $($pin.url) and retry." }
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $pin.sha256) {
        throw 'PDFium archive SHA-256 does not match the pinned release.'
    }

    & tar.exe -xzf $archive -C $staging -- bin/pdfium.dll LICENSE licenses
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
