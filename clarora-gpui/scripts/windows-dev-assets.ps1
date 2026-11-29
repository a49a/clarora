# Helpers shared by the Windows developer setup and the PDFium installer.
function Get-DevSource([string]$Requested, [string]$PreferenceFile) {
    if (-not $Requested) { $Requested = $env:CLARORA_DEV_SOURCE }
    if (-not $Requested -and $PreferenceFile -and (Test-Path -LiteralPath $PreferenceFile -PathType Leaf)) {
        $Requested = [IO.File]::ReadAllText($PreferenceFile).Trim()
    }
    switch ($Requested) {
        'CN' { return 'CN' }
        'Official' { return 'Official' }
        { -not $_ -or $_ -eq 'Auto' } {
            if ((Get-WinHomeLocation -ErrorAction SilentlyContinue).GeoId -eq 45) { return 'CN' }
            return 'Official'
        }
        default { throw '下载源必须为 Auto、CN 或 Official。' }
    }
}

function Get-DevSystemTool([string]$Name) {
    $systemTool = Join-Path ([Environment]::SystemDirectory) $Name
    if (Test-Path -LiteralPath $systemTool -PathType Leaf) { return $systemTool }
    $command = Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $command) { throw "未找到 Windows 系统工具 $Name，请检查系统组件及 PATH。" }
    return $command.Source
}

function Get-DevMirror {
    if (-not $env:CLARORA_DEV_MIRROR) { return }
    $uri = [Uri]$env:CLARORA_DEV_MIRROR
    if (-not $uri.IsAbsoluteUri -or $uri.Scheme -ne 'https' -or $uri.UserInfo -or $uri.Query -or $uri.Fragment) {
        throw 'CLARORA_DEV_MIRROR 必须是没有凭证、查询参数或片段的 HTTPS 目录地址。'
    }
    return $uri.AbsoluteUri.TrimEnd('/')
}

function Receive-DevDownload([string]$Url, [string]$Destination) {
    $curl = Get-DevSystemTool 'curl.exe'
    & $curl --disable --proto '=https' --proto-redir '=https' --fail --location --silent --show-error --connect-timeout 12 --max-time 240 --output $Destination $Url
    return ($LASTEXITCODE -eq 0)
}

function Get-DevArtifact($Pin, [string]$Cache, [string]$Source, [string]$MirrorUrl) {
    $null = [IO.Directory]::CreateDirectory($Cache)
    $file = Join-Path $Cache "$($Pin.name)-$($Pin.sha256)"
    if (Test-Path -LiteralPath $file -PathType Leaf) {
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $Pin.sha256) {
            Remove-Item -LiteralPath $file -Force
            throw "$($Pin.name) 缓存的 SHA-256 校验失败。请重新运行以下载锁定版本。"
        }
        Write-Host "使用已校验的缓存 $($Pin.name)"
        return $file
    }

    $urls = @()
    if ($Source -eq 'CN') {
        if ($MirrorUrl) { $urls += $MirrorUrl }
        elseif ($mirror = Get-DevMirror) {
            $name = ([Uri]$Pin.url).Segments[-1]
            $urls += "$mirror/$($Pin.name)/$name"
        }
    }
    $urls += $Pin.url
    $part = "$file.$([Guid]::NewGuid().ToString('N')).part"
    try {
        foreach ($url in $urls) {
            Write-Host "正在下载 $($Pin.name) $($Pin.version)（$(([Uri]$url).Authority)）"
            if (-not (Receive-DevDownload $url $part)) { continue }
            if ((Get-FileHash -LiteralPath $part -Algorithm SHA256).Hash -ne $Pin.sha256) {
                throw "$($Pin.name) 下载文件的 SHA-256 校验失败（$(([Uri]$url).Authority)）。"
            }
            try { [IO.File]::Move($part, $file) }
            catch [IO.IOException] {
                if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw }
                if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $Pin.sha256) { throw }
            }
            return $file
        }
        throw "无法下载 $($Pin.name) 的锁定版本。请检查日志中的下载源或使用 CLARORA_DEV_CACHE 提供同版本缓存。"
    } finally {
        Remove-Item -LiteralPath $part -Force -ErrorAction SilentlyContinue
    }
}

function Get-DevRuntimePins {
    $pins = @{}
    (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'windows-runtime-lock.json') -Raw -Encoding UTF8 | ConvertFrom-Json).artifacts |
        ForEach-Object { $pins[$_.name] = $_ }
    return $pins
}

function Get-DevMediaReport([string]$Exe) {
    $report = Join-Path ([IO.Path]::GetTempPath()) "clarora-runtime-$([Guid]::NewGuid()).json"
    try {
        # The complete diagnostic may return nonzero for unrelated runtimes such as ASR.
        $process = Start-Process -FilePath $Exe -ArgumentList @('--runtime-check', ('"' + $report + '"')) -PassThru
        try {
            if (-not $process.WaitForExit(90000)) {
                $process.Kill()
                $process.WaitForExit()
                throw 'Clarora 媒体运行检测超时。'
            }
            if (-not (Test-Path -LiteralPath $report -PathType Leaf)) {
                throw "无法读取 Clarora 的媒体检查报告，应用退出码 $($process.ExitCode)。"
            }
        } finally { $process.Dispose() }
        $data = Get-Content -LiteralPath $report -Raw -Encoding UTF8 | ConvertFrom-Json
        $names = @('ffmpeg', 'ffprobe', 'yt-dlp', 'deno', 'libmpv')
        $components = @($data.components | Where-Object name -In $names)
        if ($components.Count -ne $names.Count) { throw 'Clarora 的媒体检查报告不完整。' }
        $downloader = $components | Where-Object name -eq 'yt-dlp'
        if ($downloader.passed) {
            $required = (Get-DevRuntimePins)['yt-dlp'].version
            $release = [regex]::Match($downloader.detail, '^(\d{4}\.\d{1,2}\.\d{1,2})(?:[.\s+-]|$)')
            if (-not $release.Success -or [version]$release.Groups[1].Value -lt [version]$required) {
                $downloader.passed = $false
                $downloader.detail = "检测到 yt-dlp $($downloader.detail)，需要 $required 或更新版本。"
            }
        }
        return $components
    } finally {
        Remove-Item -LiteralPath $report -Force -ErrorAction SilentlyContinue
    }
}

function Expand-DevArtifact($Pin, [string]$Cache, [string]$Source, [string]$Destination) {
    $archive = Get-DevArtifact $Pin $Cache $Source
    $null = [IO.Directory]::CreateDirectory($Destination)
    $tar = Get-DevSystemTool 'tar.exe'
    & $tar -xf $archive -C $Destination
    if ($LASTEXITCODE -ne 0) { throw "无法解压 $($Pin.name) 归档（tar 退出码 $LASTEXITCODE）。" }
    return $Destination
}

function Publish-DevFile([string]$File, [string]$Destination, [switch]$KeepExisting) {
    if ($KeepExisting -and (Test-Path -LiteralPath $Destination -PathType Leaf)) { return }
    $parent = Split-Path -Parent $Destination
    $null = [IO.Directory]::CreateDirectory($parent)
    if (Test-Path -LiteralPath $Destination -PathType Leaf) {
        [IO.File]::Replace($File, $Destination, [NullString]::Value)
    } else {
        [IO.File]::Move($File, $Destination)
    }
}

function Install-DevMedia([string]$Exe, [string]$Source, [string]$Cache) {
    $output = Split-Path -Parent $Exe
    if (Test-Path -LiteralPath (Join-Path $output 'runtime-manifest.json')) { throw '请选择开发输出目录补装媒体组件。' }
    $lockPath = Join-Path $output '.clarora-dev-media.lock'
    try { $lock = [IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', 'None') }
    catch [IO.IOException] { throw '另一份 Clarora 正在准备媒体组件，请等待其完成后重试。' }
    $stage = Join-Path $output ".media-$([Guid]::NewGuid().ToString('N'))"
    try {
        $assets = Get-DevRuntimePins
        $missing = @(Get-DevMediaReport $Exe | Where-Object { -not $_.passed } | Select-Object -ExpandProperty name)
        if (-not $missing.Count) { return }

        $tools = Join-Path $output 'tools'
        $licenses = Join-Path $output 'media-licenses'
        if ('ffmpeg' -in $missing -or 'ffprobe' -in $missing) {
            $dir = Expand-DevArtifact $assets.ffmpeg $Cache $Source (Join-Path $stage 'ffmpeg')
            foreach ($name in @('ffmpeg','ffprobe') | Where-Object { $_ -in $missing }) {
                $exeName = "$name.exe"
                $binary = Get-ChildItem -LiteralPath $dir -Recurse -File -Filter $exeName | Select-Object -First 1
                if (-not $binary) { throw "FFmpeg 归档中缺少 $exeName。" }
                $local = Join-Path $output $exeName
                $destination = if (Test-Path -LiteralPath $local -PathType Leaf) { $local } else { Join-Path $tools $exeName }
                Publish-DevFile $binary.FullName $destination
            }
            Get-ChildItem -LiteralPath $dir -Recurse -File -Filter 'LICENSE*' | ForEach-Object {
                Publish-DevFile $_.FullName (Join-Path $licenses "ffmpeg/$($_.Name)") -KeepExisting
            }
        }
        if ('yt-dlp' -in $missing) {
            $null = [IO.Directory]::CreateDirectory($stage)
            $ytPins = $assets['yt-dlp-license'], $assets['yt-dlp-notices'], $assets['yt-dlp']
            foreach ($pin in $ytPins) {
                $from = Get-DevArtifact $pin $Cache $Source
                Copy-Item -LiteralPath $from -Destination (Join-Path $stage $pin.filename)
            }
            foreach ($pin in $ytPins) {
                $destination = Join-Path $licenses "yt-dlp/$($pin.filename)"
                if ($pin.name -eq 'yt-dlp') {
                    $local = Join-Path $output 'yt-dlp.exe'
                    $destination = if (Test-Path -LiteralPath $local -PathType Leaf) { $local } else { Join-Path $tools 'yt-dlp.exe' }
                }
                Publish-DevFile (Join-Path $stage $pin.filename) $destination
            }
        }
        if ('deno' -in $missing) {
            $dir = Expand-DevArtifact $assets.deno $Cache $Source (Join-Path $stage 'deno')
            $binary = Get-ChildItem -LiteralPath $dir -Recurse -File -Filter 'deno.exe' | Select-Object -First 1
            if (-not $binary) { throw 'Deno 归档中缺少 deno.exe。' }
            $pin = $assets['deno-license']
            $license = Join-Path $dir $pin.filename
            Copy-Item -LiteralPath (Get-DevArtifact $pin $Cache $Source) -Destination $license
            Publish-DevFile $license (Join-Path $licenses "deno/$($pin.filename)") -KeepExisting
            $local = Join-Path $output 'deno.exe'
            $destination = if (Test-Path -LiteralPath $local -PathType Leaf) { $local } else { Join-Path $tools 'deno.exe' }
            Publish-DevFile $binary.FullName $destination
        }
        if ('libmpv' -in $missing) {
            $mpv = Expand-DevArtifact $assets.mpv $Cache $Source (Join-Path $stage 'mpv')
            $sourceDir = Expand-DevArtifact $assets['mpv-source'] $Cache $Source (Join-Path $stage 'mpv-source')
            $vulkan = Expand-DevArtifact $assets['vulkan-loader'] $Cache $Source (Join-Path $stage 'vulkan')
            $dlls = @(Get-ChildItem -LiteralPath $mpv -Recurse -File -Filter '*.dll')
            $lib = @($dlls | Where-Object Name -In @('mpv-2.dll', 'libmpv-2.dll'))
            if ($lib.Count -ne 1) { throw 'mpv 归档缺少唯一的 libmpv DLL。' }
            $vkLib = Get-ChildItem -LiteralPath $vulkan -Recurse -File -Filter 'vulkan-1.dll' |
                Where-Object { $_.Directory.Name -eq 'x64' } | Select-Object -First 1
            if (-not $vkLib) { throw 'Vulkan 归档缺少 x64 运行库。' }
            $pin = $assets['vulkan-loader-license']
            $license = Join-Path $stage 'vulkan-LICENSE.txt'
            Copy-Item -LiteralPath (Get-DevArtifact $pin $Cache $Source) -Destination $license
            Publish-DevFile $license (Join-Path $licenses 'vulkan/LICENSE.txt') -KeepExisting
            Get-ChildItem -LiteralPath $vulkan -Recurse -File -Filter 'VulkanRT-License.txt' | ForEach-Object {
                Publish-DevFile $_.FullName (Join-Path $licenses "vulkan/$($_.Name)") -KeepExisting
            }
            foreach ($entry in @{ 'mpv-runtime' = $mpv; 'mpv-source' = $sourceDir }.GetEnumerator()) {
                Get-ChildItem -LiteralPath $entry.Value -Recurse -File |
                    Where-Object { $_.Name -match '^(COPYING|LICENSE)([.-].*)?$' } | ForEach-Object {
                        Publish-DevFile $_.FullName (Join-Path $licenses "$($entry.Key)/$($_.Name)") -KeepExisting
                    }
            }
            Publish-DevFile $vkLib.FullName (Join-Path $output $vkLib.Name)
            foreach ($dll in $dlls | Where-Object FullName -ne $lib[0].FullName) {
                Publish-DevFile $dll.FullName (Join-Path $output $dll.Name)
            }
            Publish-DevFile $lib[0].FullName (Join-Path $output 'mpv-2.dll')
        }
    } finally {
        Remove-Item -LiteralPath $stage -Force -Recurse -ErrorAction SilentlyContinue
        $lock.Dispose()
    }
}
