# Compiler detection and installation for the Windows developer launcher.
$devRustVersion = '1.100.1'
$devRustTarget = 'x86_64-pc-windows-msvc'
$devRustToolchain = "$devRustVersion-$devRustTarget"

function Find-DevCommand([string]$Name) {
    $command = Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($command) { return $command.Source }
}

function Add-DevCargoPath {
    $cargoHome = $env:CARGO_HOME
    if (-not $cargoHome) { $cargoHome = Join-Path $env:USERPROFILE '.cargo' }
    $dir = Join-Path $cargoHome 'bin'
    if (Test-Path -LiteralPath (Join-Path $dir 'rustup.exe')) {
        $env:PATH = "$dir;$env:PATH"
    }
}

function Test-DevRust {
    $ErrorActionPreference = 'Continue'
    $cargo = Find-DevCommand 'cargo.exe'
    $rustc = Find-DevCommand 'rustc.exe'
    if (-not $cargo -or -not $rustc) { return $false }
    $info = (& $rustc -vV 2>$null | Out-String)
    if ($LASTEXITCODE -ne 0 -or $info -notmatch '(?m)^host: x86_64-pc-windows-msvc\r?$' -or
        $info -notmatch '(?m)^release: (\d+\.\d+\.\d+)') { return $false }
    if ([version]$Matches[1] -lt [version]$devRustVersion) { return $false }
    & $cargo --version *> $null
    return ($LASTEXITCODE -eq 0)
}

function Enable-DevRust {
    if (Test-DevRust) { return $true }
    Add-DevCargoPath
    if (Test-DevRust) { return $true }
    $rustup = Find-DevCommand 'rustup.exe'
    if (-not $rustup) { return $false }
    $installed = & $rustup toolchain list
    if ($LASTEXITCODE -ne 0) { return $false }
    $previous = $env:RUSTUP_TOOLCHAIN
    foreach ($line in $installed) {
        $name = ($line -split '\s+')[0]
        if ($name -notlike "*-$devRustTarget") { continue }
        $env:RUSTUP_TOOLCHAIN = $name
        if (Test-DevRust) { return $true }
    }
    $env:RUSTUP_TOOLCHAIN = $previous
    return $false
}

function Install-DevRust([string]$Source, [string]$Cache) {
    Add-DevCargoPath
    if (-not (Find-DevCommand 'rustup.exe')) {
        $suffix = 'archive/1.28.2/x86_64-pc-windows-msvc/rustup-init.exe'
        $pin = @{ name = 'rustup-init'; version = '1.28.2'; url = "https://static.rust-lang.org/rustup/$suffix"
            sha256 = '88d8258dcf6ae4f7a80c7d1088e1f36fa7025a1cfd1343731b4ee6f385121fc0' }
        $bootstrap = Get-DevArtifact $pin $Cache $Source "https://mirrors.ustc.edu.cn/rust-static/rustup/$suffix"
        $dir = Join-Path ([IO.Path]::GetTempPath()) "clarora-rustup-$([Guid]::NewGuid())"
        $null = [IO.Directory]::CreateDirectory($dir)
        try {
            $installer = Join-Path $dir 'rustup-init.exe'
            Copy-Item -LiteralPath $bootstrap -Destination $installer
            & $installer -y --profile minimal --default-toolchain none --no-modify-path
            if ($LASTEXITCODE -ne 0) { throw "rustup 初始化失败，退出码 $LASTEXITCODE。" }
        } finally {
            Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
        }
        Add-DevCargoPath
    }
    $rustup = Find-DevCommand 'rustup.exe'
    if (-not $rustup) { throw '找不到已安装的 rustup.exe，请确认 Cargo bin 目录可以访问。' }
    $dist = $env:RUSTUP_DIST_SERVER
    $update = $env:RUSTUP_UPDATE_ROOT
    try {
        $useMirror = $Source -eq 'CN' -and -not $dist
        if ($useMirror) { $env:RUSTUP_DIST_SERVER = 'https://mirrors.ustc.edu.cn/rust-static' }
        if ($Source -eq 'CN' -and -not $update) { $env:RUSTUP_UPDATE_ROOT = 'https://mirrors.ustc.edu.cn/rust-static/rustup' }
        $server = if ($env:RUSTUP_DIST_SERVER) { ([Uri]$env:RUSTUP_DIST_SERVER).Authority } else { 'static.rust-lang.org' }
        Write-Host "正在安装 Rust $devRustToolchain（$server）"
        $result = Invoke-DevCommand $rustup @('toolchain','install',$devRustToolchain,'--profile','minimal','--no-self-update')
        $code = $result.code
        $output = $result.output
        $output | ForEach-Object { Write-Host $_ }
        if ($code -ne 0 -and $useMirror -and ($output -join [Environment]::NewLine) -notmatch 'checksum|signature') {
            Write-Host 'Rust 大陆镜像暂不可用，尝试 static.rust-lang.org。'
            $env:RUSTUP_DIST_SERVER = $dist
            $env:RUSTUP_UPDATE_ROOT = $update
            & $rustup toolchain install $devRustToolchain --profile minimal --no-self-update
            $code = $LASTEXITCODE
        }
        if ($code -ne 0) { throw "Rust 工具链安装失败，退出码 $code。" }
    } finally {
        $env:RUSTUP_DIST_SERVER = $dist
        $env:RUSTUP_UPDATE_ROOT = $update
    }
    $env:RUSTUP_TOOLCHAIN = $devRustToolchain
}

function Invoke-DevCommand([string]$Exe, [string[]]$Arguments) {
    # Windows PowerShell may turn redirected native stderr into error records.
    $ErrorActionPreference = 'Continue'
    $encoding = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        $output = @(& $Exe @Arguments 2>&1)
        return @{ code = $LASTEXITCODE; output = $output }
    } finally {
        [Console]::OutputEncoding = $encoding
    }
}

function Get-DevVsInstallerDir {
    return Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio/Installer'
}

function Get-DevVsInstances {
    $vswhere = Join-Path (Get-DevVsInstallerDir) 'vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) { return }
    $products = @('BuildTools','Community','Professional','Enterprise' | ForEach-Object {
        "Microsoft.VisualStudio.Product.$_"
    })
    $encoding = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = [Text.Encoding]::UTF8
        $json = & $vswhere -products @products -version '[17.0,)' -format json -utf8
        if ($LASTEXITCODE -eq 0 -and $json) {
            return ($json -join [Environment]::NewLine) | ConvertFrom-Json |
                Where-Object { $_.productId -in $products -and $_.installationPath } |
                Sort-Object { [version]$_.installationVersion } -Descending
        }
    } finally {
        [Console]::OutputEncoding = $encoding
    }
}

function Test-DevMsvc {
    if (-not $env:VCToolsInstallDir -or -not $env:WindowsSdkDir -or -not $env:WindowsSDKVersion -or
        $env:VSCMD_ARG_TGT_ARCH -notin @('x64','amd64')) { return $false }
    $sdkVersion = $env:WindowsSDKVersion.TrimEnd('\','/')
    $sdkBin = Join-Path $env:WindowsSdkDir "bin/$sdkVersion/x64"
    $sdkFiles = @("Include/$sdkVersion/um/Windows.h", "Lib/$sdkVersion/um/x64/kernel32.lib",
        "Lib/$sdkVersion/ucrt/x64/ucrt.lib", "bin/$sdkVersion/x64/rc.exe")
    foreach ($file in $sdkFiles) {
        if (-not (Test-Path -LiteralPath (Join-Path $env:WindowsSdkDir $file) -PathType Leaf)) { return $false }
    }
    if (-not (Find-DevCommand 'cl.exe') -or -not (Find-DevCommand 'link.exe')) { return $false }
    if (-not $env:GPUI_FXC_PATH -or -not (Test-Path -LiteralPath $env:GPUI_FXC_PATH -PathType Leaf)) {
        $fxc = Join-Path $sdkBin 'fxc.exe'
        if (-not (Test-Path -LiteralPath $fxc -PathType Leaf)) { return $false }
        $env:GPUI_FXC_PATH = $fxc
    }
    return $true
}

function Enable-DevMsvc {
    if (Test-DevMsvc) { return $true }
    foreach ($instance in @(Get-DevVsInstances)) {
        $devCmd = Join-Path $instance.installationPath 'Common7/Tools/VsDevCmd.bat'
        if (-not (Test-Path -LiteralPath $devCmd -PathType Leaf)) { continue }
        $info = [Diagnostics.ProcessStartInfo]::new()
        $info.FileName = Get-DevSystemTool 'cmd.exe'
        $info.Arguments = '/d /u /s /c ""%CLARORA_VSDEVCMD%" -no_logo -arch=x64 -host_arch=x64 && echo CLARORA_VS_ENV && set"'
        $info.EnvironmentVariables['CLARORA_VSDEVCMD'] = $devCmd
        $info.UseShellExecute = $false
        $info.RedirectStandardOutput = $true
        $info.StandardOutputEncoding = [Text.Encoding]::Unicode
        $process = [Diagnostics.Process]::Start($info)
        $before = @{}
        $ready = $false
        try {
            $output = $process.StandardOutput.ReadToEnd()
            $process.WaitForExit()
            if ($process.ExitCode -ne 0 -or $output -notmatch '(?ms)^CLARORA_VS_ENV *\r?\n(.*)$') { continue }
            foreach ($line in ($Matches[1] -split '\r?\n')) {
                if ($line -match '^(?!CLARORA_VSDEVCMD=)([^=]+)=(.*)$') {
                    $name = $Matches[1]
                    $before[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
                    [Environment]::SetEnvironmentVariable($name, $Matches[2], 'Process')
                }
            }
            $ready = Test-DevMsvc
        } finally {
            $process.Dispose()
            if (-not $ready) {
                foreach ($name in $before.Keys) {
                    [Environment]::SetEnvironmentVariable($name, $before[$name], 'Process')
                }
            }
        }
        if ($ready) {
            Write-Host "已加载 Visual Studio x64 开发环境（$($instance.installationPath)）"
            return $true
        }
    }
    return $false
}

function Install-DevMsvc {
    $instance = Get-DevVsInstances | Select-Object -First 1
    $dir = Join-Path ([IO.Path]::GetTempPath()) "clarora-vs-$([Guid]::NewGuid())"
    $null = [IO.Directory]::CreateDirectory($dir)
    try {
        $sdk = 'Microsoft.VisualStudio.Component.Windows11SDK.26100'
        $msvc = 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64'
        $options = @('--passive','--norestart')
        if ($instance) {
            $installer = Join-Path (Get-DevVsInstallerDir) 'setup.exe'
            if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) {
                throw 'Visual Studio Installer 的 setup.exe 缺失，请通过微软安装器修复后重试。'
            }
            $installPath = $instance.installationPath.TrimEnd('\','/')
            $options = @('modify','--installPath',('"' + $installPath + '"')) + $options
        } else {
            $installer = Join-Path $dir 'vs_BuildTools.exe'
            if ($env:CLARORA_DEV_VS_LAYOUT) {
                $installer = Join-Path (Resolve-Path -LiteralPath $env:CLARORA_DEV_VS_LAYOUT).Path 'vs_BuildTools.exe'
                $options += @('--noWeb')
            } elseif (-not (Receive-DevDownload 'https://aka.ms/vs/17/release/vs_BuildTools.exe' $installer)) {
                throw '无法下载 Microsoft Visual Studio 2022 Build Tools。'
            }
            $options += @('--wait', '--add', 'Microsoft.VisualStudio.Workload.VCTools')
        }
        $signature = Get-AuthenticodeSignature -LiteralPath $installer
        if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '(^|,\s*)CN=Microsoft Corporation(,|$)') {
            throw 'Visual Studio 安装器的 Microsoft 签名无法验证。'
        }
        $options += @('--add', $msvc, '--add', $sdk)
        Write-Host "正在补装 Microsoft MSVC 与 Windows SDK（$installer）"
        # Microsoft supports --wait on the bootstrapper only. Wait on the
        # installed setup.exe's process tree here and recheck the tools next.
        $process = Start-Process -FilePath $installer -ArgumentList $options -Verb RunAs -PassThru -Wait
        if ($process.ExitCode -in @(1641,3010)) { return 3010 }
        if ($process.ExitCode -ne 0) { throw "Visual Studio 安装未完成，退出码 $($process.ExitCode)。" }
        return 0
    } finally {
        Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

function Wait-DevMsvc {
    $deadline = [DateTime]::UtcNow.AddSeconds(60)
    do {
        if (Enable-DevMsvc) { return $true }
        Start-Sleep -Seconds 3
    } while ([DateTime]::UtcNow -lt $deadline)
    return $false
}

function Get-DevCargoSourceArgs([string]$Source, [string]$Cargo, [string]$Manifest) {
    if ($Source -ne 'CN' -or $env:CARGO_SOURCE_CRATES_IO_REPLACE_WITH -or $env:CARGO_REGISTRIES_CRATES_IO_INDEX) { return }
    $cargoHome = $env:CARGO_HOME
    if (-not $cargoHome) { $cargoHome = Join-Path $env:USERPROFILE '.cargo' }
    $dirs = @($cargoHome)
    $cwd = Get-Item -LiteralPath (Get-Location).ProviderPath
    for ($dir = $cwd; $dir; $dir = $dir.Parent) { $dirs += (Join-Path $dir.FullName '.cargo') }
    foreach ($dir in $dirs) {
        foreach ($file in 'config','config.toml') {
            $path = Join-Path $dir $file
            if ((Test-Path -LiteralPath $path -PathType Leaf) -and
                (Select-String -LiteralPath $path -Pattern 'replace-with|\[registries\.crates-io\]' -Quiet)) { return }
        }
    }
    $fetch = @('fetch','--manifest-path',$Manifest,'--locked','--target',$devRustTarget)
    if ((Invoke-DevCommand $Cargo ($fetch + '--offline')).code -eq 0) { return }
    # PowerShell 5.1 quotes native arguments again, so use a temporary TOML file.
    $script:devCargoConfig = Join-Path ([IO.Path]::GetTempPath()) "clarora-cargo-$([Guid]::NewGuid()).toml"
    @"
[source.crates-io]
replace-with = 'clarora-sjtug'
[source.clarora-sjtug]
registry = 'sparse+https://mirrors.sjtug.sjtu.edu.cn/crates.io-index/'
"@ | Set-Content -LiteralPath $script:devCargoConfig -Encoding ASCII
    $config = @('--config',$script:devCargoConfig)
    if ((Invoke-DevCommand $Cargo ($config + $fetch + '--offline')).code -eq 0) { return $config }
    Write-Host '正在获取 Cargo 依赖（上海交大镜像）。'
    $result = Invoke-DevCommand $Cargo ($config + $fetch + @('--config','net.retry=1','--config','http.timeout=20'))
    $result.output | ForEach-Object { Write-Host $_ }
    if ($result.code -eq 0) { return $config }
    if (($result.output -join [Environment]::NewLine) -match 'checksum|signature') { throw 'Cargo 依赖完整性校验失败。' }
    Write-Host 'Cargo 大陆镜像暂不可用，尝试官方源。'
}

function Build-DevApp([string]$Cargo, [string]$Manifest, [string[]]$CargoOptions) {
    $exe = $null
    $encoding = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        & $Cargo @CargoOptions build --manifest-path $Manifest --locked --bin clarora-gpui --message-format=json-render-diagnostics |
            ForEach-Object {
                if ($_ -match '^\{') {
                    $message = ConvertFrom-Json -InputObject $_
                    if ($message.reason -eq 'compiler-artifact' -and $message.target.name -eq 'clarora-gpui' -and $message.executable) {
                        $exe = $message.executable
                    }
                }
            }
    } finally {
        [Console]::OutputEncoding = $encoding
    }
    if ($LASTEXITCODE -ne 0) { throw "Clarora 构建失败，Cargo 退出码 $LASTEXITCODE。" }
    if (-not $exe -or -not (Test-Path -LiteralPath $exe -PathType Leaf)) {
        throw 'Cargo 未返回 Clarora 的 Windows 可执行文件。'
    }
    return $exe
}
