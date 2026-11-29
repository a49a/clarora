# Check, install, or launch the Windows x64 development environment.
[CmdletBinding(DefaultParameterSetName = 'Check')]
param(
    [Parameter(ParameterSetName = 'Check')][switch]$CheckOnly,
    [Parameter(Mandatory = $true, ParameterSetName = 'Install')][switch]$Install,
    [Parameter(Mandatory = $true, ParameterSetName = 'Launch')][switch]$Launch,
    [Parameter(ParameterSetName = 'Launch')][string[]]$AppArgs = @(),
    [ValidateSet('Auto','CN','Official')][string]$Source
)
$ErrorActionPreference = 'Stop'
$devRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'windows-dev-assets.ps1')
. (Join-Path $PSScriptRoot 'windows-dev-tools.ps1')
$preference = Join-Path $devRoot 'target/windows-dev-source.txt'
$cache = if ($env:CLARORA_DEV_CACHE) {
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($env:CLARORA_DEV_CACHE)
} else { Join-Path $devRoot 'target/windows-dev-cache' }
$manifest = Join-Path $devRoot 'Cargo.toml'
$script:devCargoConfig = $null
$previousRustAutoInstall = $env:RUSTUP_AUTO_INSTALL
$previousRustToolchain = $env:RUSTUP_TOOLCHAIN
$interactive = $Launch -and -not $env:CI -and [Environment]::UserInteractive -and
    -not [Console]::IsInputRedirected -and -not [Console]::IsOutputRedirected
$manual = 'powershell -ExecutionPolicy Bypass -File clarora-gpui/scripts/setup-windows-dev.ps1 -Install'

function Show-DevMedia($Report) {
    foreach ($item in $Report) {
        if ($item.passed) { Write-Host "  [就绪] $($item.name)  $($item.path)" }
        else { Write-Host "  [缺项或不可用] $($item.name)  $($item.detail)" }
    }
}

function Confirm-DevInstall([string]$Message) {
    if (-not $interactive) { return $false }
    while ($true) {
        Write-Host "当前下载源：$script:devSource"
        $choice = (Read-Host "$Message [y/N/m 换源]").Trim()
        if ($choice -in @('y','yes')) { return $true }
        if ($choice -ne 'm') { return $false }
        $selected = (Read-Host '选择下载源 [Auto/CN/Official]').Trim()
        if ($selected -in @('Auto','CN','Official')) {
            $script:devSource = Get-DevSource $selected
            $null = [IO.Directory]::CreateDirectory((Split-Path -Parent $preference))
            Set-Content -LiteralPath $preference -Value $selected -Encoding ASCII
        } else { Write-Host '请选择 Auto、CN 或 Official。' }
    }
}

try {
    if ([Environment]::OSVersion.Platform -ne 'Win32NT' -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
        throw 'Windows 开发环境需要使用 Windows x64 的 64 位 PowerShell。'
    }
    $env:RUSTUP_AUTO_INSTALL = '0'
    $script:devSource = Get-DevSource $Source $preference
    $rustReady = Enable-DevRust
    $msvcReady = Enable-DevMsvc
    $approved = [bool]$Install
    if (-not $rustReady) { Write-Host "  [缺项] Rust $devRustToolchain 及 Cargo（用户目录）" }
    if (-not $msvcReady) { Write-Host '  [缺项] MSVC x64 或 Windows SDK（Microsoft 安装器，可能请求管理员权限）' }

    if ($PSCmdlet.ParameterSetName -eq 'Check') {
        Write-Host "当前下载源：$script:devSource"
        if (-not ($rustReady -and $msvcReady)) { Write-Host $manual; exit 1 }
        Write-Host 'Rust、Cargo、MSVC x64 与 Windows SDK 就绪。'
        $cargo = Find-DevCommand 'cargo.exe'
        $result = Invoke-DevCommand $cargo @('metadata','--manifest-path',$manifest,'--no-deps','--format-version','1','--locked','--offline')
        if ($result.code -eq 0) {
            $json = $result.output | Where-Object { $_ -is [string] -and $_.StartsWith('{') } | Select-Object -Last 1
            $metadata = $json | ConvertFrom-Json
            $target = $env:CARGO_BUILD_TARGET
            if ($target) { $metadata.target_directory = Join-Path $metadata.target_directory $target }
            $exe = Join-Path $metadata.target_directory 'debug/clarora-gpui.exe'
            if (Test-Path -LiteralPath $exe -PathType Leaf) {
                $media = @(Get-DevMediaReport $exe)
                Show-DevMedia $media
                if (@($media | Where-Object { -not $_.passed }).Count) { Write-Host $manual }
                exit 0
            }
        }
        Write-Host '首次构建后会检查 ffmpeg、ffprobe、yt-dlp、Deno 和 libmpv。'
        exit 0
    }

    if (-not ($rustReady -and $msvcReady)) {
        if (-not $approved) {
            Write-Host '编译工具补齐后，本次也会检查并补装所需的媒体组件。'
            $approved = Confirm-DevInstall '安装缺少的依赖并继续启动 Clarora？'
        }
        if (-not $approved) {
            if (-not $rustReady) {
                Write-Host "手动安装 Rust：用 rustup 安装 $devRustToolchain。https://rustup.rs/"
            }
            if (-not $msvcReady) {
                Write-Host '手动安装 MSVC：在 Visual Studio Installer 中添加 C++ 桌面开发工作负载和 Windows SDK。'
            }
            Write-Host "补装命令：$manual"
            exit 1
        }
        if (-not $msvcReady) {
            if ((Install-DevMsvc) -eq 3010) { Write-Host '请重启 Windows，再运行 npm run gpui。'; exit 3010 }
            if (-not (Wait-DevMsvc)) { throw 'MSVC 或 Windows SDK 复查未通过。请检查安装器输出。' }
        }
        if (-not $rustReady) {
            Install-DevRust $script:devSource $cache
            if (-not (Test-DevRust)) { throw 'Rust MSVC 工具链复查未通过。' }
        }
    }
    $cargo = Find-DevCommand 'cargo.exe'
    $cargoOptions = @(Get-DevCargoSourceArgs $script:devSource $cargo $manifest)
    $exe = Build-DevApp $cargo $manifest $cargoOptions
    $output = Split-Path -Parent $exe
    & (Join-Path $PSScriptRoot 'install-pdfium-windows.ps1') -Output $output -Source $script:devSource -Cache $cache

    try {
        $media = @(Get-DevMediaReport $exe)
    } catch {
        if (-not $Launch) { throw }
        Write-Warning "$($_.Exception.Message) 可以打开 Clarora，在“运行环境”查看组件。"
        $media = @()
    }
    $missing = @($media | Where-Object { -not $_.passed })
    if ($missing.Count) {
        Show-DevMedia $media
        $names = $missing.name -join '、'
        $mediaSource = '项目锁定上游'
        if ($script:devSource -eq 'CN' -and ($mirror = Get-DevMirror)) {
            $mediaSource = "$(([Uri]$mirror).Authority)，上游备用"
        }
        Write-Host "媒体组件 $names 将补装到 $output（来源：$mediaSource，无需管理员权限）。"
        if ($approved -or (Confirm-DevInstall '补装媒体组件并继续启动 Clarora？')) {
            try {
                Install-DevMedia $exe $script:devSource $cache
                $media = @(Get-DevMediaReport $exe)
                Show-DevMedia $media
                $failed = @($media | Where-Object { -not $_.passed })
                if ($failed.Count) { throw "媒体组件复查未通过：$($failed.name -join '、')。" }
            } catch {
                if (-not $Launch) { throw }
                Write-Warning "$($_.Exception.Message) 可以打开 Clarora，在“运行环境”查看缺项。"
            }
        } else {
            foreach ($item in $missing) {
                if ($item.name -eq 'libmpv') {
                    Write-Host "手动安装 libmpv：将 x64 mpv-2.dll 及其配套 DLL 放在 $output。"
                } else {
                    Write-Host "手动安装 $($item.name)：将 $($item.name).exe 放在 $(Join-Path $output 'tools')。"
                }
            }
            Write-Host "补装命令：$manual"
        }
    }

    if ($Launch) {
        Write-Host "正在启动 $exe"
        & $exe @AppArgs
        exit $LASTEXITCODE
    }
    exit 0
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
} finally {
    $env:RUSTUP_AUTO_INSTALL = $previousRustAutoInstall
    $env:RUSTUP_TOOLCHAIN = $previousRustToolchain
    if ($script:devCargoConfig) { Remove-Item -LiteralPath $script:devCargoConfig -Force -ErrorAction SilentlyContinue }
}
