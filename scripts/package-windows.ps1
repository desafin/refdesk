# Builds the release executable for Windows and the downloadable bundles in dist\:
#
#   refdesk-<version>-x86_64-windows-setup.exe   Inno Setup installer (packaging\windows\refdesk.iss):
#                                                per user, no administrator rights
#   refdesk-<version>-x86_64-windows.zip         the same files in one folder refdesk-<version>\
#   SHA256SUMS                                   the same format as on Linux (sha256sum)
#
# Both contain refdesk.exe, the Microsoft Visual C++ runtime DLLs it imports (copied from Visual
# Studio's redistributable folder), install-model.ps1, LICENSE.txt, THIRD-PARTY-NOTICES.md (the
# Windows one) and README.txt.
#
#   powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1 [-Features LIST] [-NoBuild]
#
# The version comes from Cargo.toml. -Features is passed to cargo (default: embedded-vulkan).
# -NoBuild packages the executable that is already built. Needs Visual Studio 2022 or later with the
# C++ tools, LLVM (LIBCLANG_PATH), CMake and Ninja, the Vulkan SDK (VULKAN_SDK) for the Vulkan
# feature, Inno Setup 6 and git; stops and says what is missing. File times are set to
# SOURCE_DATE_EPOCH (default: the time of the last commit) and zip entries are sorted, so the
# same executable gives the same zip file. Used as is by the release workflow.
# Keep this file ASCII: Windows PowerShell 5.1 reads a script without a BOM in the ANSI code page.

param(
    [string]$Features = 'embedded-vulkan',
    [switch]$NoBuild
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Say([string]$message) { Write-Output "package-windows.ps1: $message" }
function Fail([string]$message) {
    [Console]::Error.WriteLine("package-windows.ps1: $message")
    exit 1
}

$root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $root

# --- Tools and build environment --------------------------------------------------------------
$missing = New-Object System.Collections.Generic.List[string]

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $missing.Add('cargo (Rust, https://rustup.rs)')
}

$vs = $null
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (Test-Path -LiteralPath $vswhere) {
    $vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
}
$dumpbin = $null
$crtDir = $null
if (-not $vs) {
    $missing.Add('Visual Studio (or its Build Tools) with the C++ tools ("Desktop development with C++")')
} else {
    $dumpbin = Get-ChildItem -Path "$vs\VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe" -ErrorAction SilentlyContinue |
        Sort-Object { [version]$_.Directory.Parent.Parent.Parent.Name } | Select-Object -Last 1
    if (-not $dumpbin) { $missing.Add("dumpbin.exe under $vs\VC\Tools\MSVC") }
    # VC\Redist\MSVC\<version>\x64\Microsoft.VC14x.CRT; the newest runtime runs code of older toolsets.
    $crtDir = Get-ChildItem -Path "$vs\VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT" -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Parent.Parent.Name -match '^\d+(\.\d+)+$' } |
        Sort-Object { [version]$_.Parent.Parent.Name } | Select-Object -Last 1
    if (-not $crtDir) {
        $missing.Add("the Visual C++ runtime redistributable folder ($vs\VC\Redist\MSVC\<version>\x64\Microsoft.VC14x.CRT)")
    }
}

if (-not $env:LIBCLANG_PATH) {
    $llvm = Join-Path $env:ProgramFiles 'LLVM\bin'
    if (Test-Path -LiteralPath (Join-Path $llvm 'libclang.dll')) {
        $env:LIBCLANG_PATH = $llvm
    } else {
        $missing.Add('LIBCLANG_PATH (the folder of LLVM''s libclang.dll, for bindgen)')
    }
} elseif (-not (Test-Path -LiteralPath (Join-Path $env:LIBCLANG_PATH 'libclang.dll'))) {
    $missing.Add("libclang.dll in LIBCLANG_PATH ($env:LIBCLANG_PATH)")
}

# mupdf-sys picks the v142 toolset for any Visual Studio but 2022.
if (-not $env:MUPDF_MSVC_PLATFORM_TOOLSET) { $env:MUPDF_MSVC_PLATFORM_TOOLSET = 'v143' }

if ($Features -match 'embedded') {
    if (-not (Get-Command cmake -ErrorAction SilentlyContinue)) {
        $bundled = "$vs\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin"
        if ($vs -and (Test-Path -LiteralPath (Join-Path $bundled 'cmake.exe'))) {
            $env:Path = "$bundled;$env:Path"
        } else {
            $missing.Add('cmake (CMake, for llama.cpp)')
        }
    }
    # With the Visual Studio generator llama.cpp's Vulkan shader sub-build fails under MSBuild
    # (WP-104); Ninja builds it.
    if (-not $env:CMAKE_GENERATOR) { $env:CMAKE_GENERATOR = 'Ninja' }
    if ($env:CMAKE_GENERATOR -ne 'Ninja') {
        $missing.Add("CMAKE_GENERATOR=Ninja (it is '$env:CMAKE_GENERATOR')")
    } elseif (-not (Get-Command ninja -ErrorAction SilentlyContinue)) {
        $bundled = "$vs\Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja"
        if ($vs -and (Test-Path -LiteralPath (Join-Path $bundled 'ninja.exe'))) {
            $env:Path = "$bundled;$env:Path"
        } else {
            $missing.Add('ninja (Ninja, for CMake)')
        }
    }
}
if ($Features -match 'vulkan') {
    if (-not $env:VULKAN_SDK -or -not (Test-Path -LiteralPath (Join-Path $env:VULKAN_SDK 'Include\vulkan\vulkan.h'))) {
        $missing.Add('VULKAN_SDK (the folder of the LunarG Vulkan SDK, for the Vulkan feature)')
    }
}

$iscc = $null
foreach ($candidate in @(
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'))) {
    if (Test-Path -LiteralPath $candidate) { $iscc = $candidate; break }
}
if (-not $iscc) {
    $command = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($command) { $iscc = $command.Source }
}
if (-not $iscc) { $missing.Add('Inno Setup 6 (ISCC.exe)') }

$git = Get-Command git -ErrorAction SilentlyContinue
if (-not $env:SOURCE_DATE_EPOCH -and -not $git) { $missing.Add('git (or SOURCE_DATE_EPOCH)') }

if ($missing.Count -gt 0) {
    Fail ("missing:`n  " + ($missing -join "`n  "))
}

# --- Version and file times -------------------------------------------------------------------
$pkgid = & cargo pkgid -p refdesk
if ($LASTEXITCODE -or -not ($pkgid -match '[@#](\d+\.\d+\.\d+[^@#]*)$')) {
    Fail "cannot read the version from '$pkgid'"
}
$version = $Matches[1]

if ($env:SOURCE_DATE_EPOCH) {
    $epoch = [int64]$env:SOURCE_DATE_EPOCH
} else {
    $epoch = [int64](& git -C $root log -1 --format=%ct)
    if ($LASTEXITCODE) { Fail 'git log failed; set SOURCE_DATE_EPOCH' }
}
# Zip files keep times from 1980 on.
$epoch = [Math]::Max($epoch, 315532800)
$time = [DateTimeOffset]::FromUnixTimeSeconds($epoch)
Say "refdesk $version, features: $Features, SOURCE_DATE_EPOCH=$epoch"
Say "Visual C++ runtime from $($crtDir.FullName)"
Say "Inno Setup: $iscc"

# --- Build ------------------------------------------------------------------------------------
if (-not $NoBuild) {
    $cargoArgs = @('build', '--release', '--locked', '-p', 'refdesk')
    if ($Features) { $cargoArgs += @('--features', $Features) }
    & cargo @cargoArgs
    if ($LASTEXITCODE) { Fail "cargo build failed ($LASTEXITCODE)" }
}
$targetDir = $env:CARGO_TARGET_DIR
if (-not $targetDir) { $targetDir = Join-Path $root 'target' }
$exe = Join-Path $targetDir 'release\refdesk.exe'
if (-not (Test-Path -LiteralPath $exe)) { Fail "$exe is missing" }

# --- What the executable imports --------------------------------------------------------------
# Returns the DLLs of `dumpbin /dependents`: Direct and Delayed (delay-loaded).
function Get-Imports([string]$file) {
    $direct = New-Object System.Collections.Generic.List[string]
    $delayed = New-Object System.Collections.Generic.List[string]
    $list = $null
    foreach ($line in (& $dumpbin.FullName /nologo /dependents $file)) {
        if ($line -match 'following delay load dependencies') { $list = $delayed; continue }
        if ($line -match 'following dependencies') { $list = $direct; continue }
        if ($line -match '^\s*Summary') { $list = $null; continue }
        $name = $line.Trim()
        if ($null -ne $list -and $name -match '\.dll$') { $list.Add($name) }
    }
    if ($LASTEXITCODE) { Fail "dumpbin failed on $file" }
    New-Object PSObject -Property @{ Direct = $direct.ToArray(); Delayed = $delayed.ToArray() }
}

$imports = Get-Imports $exe
$vulkanDirect = @($imports.Direct | Where-Object { $_ -ieq 'vulkan-1.dll' }).Count -gt 0
$vulkanDelayed = @($imports.Delayed | Where-Object { $_ -ieq 'vulkan-1.dll' }).Count -gt 0
if ($vulkanDirect) {
    Fail 'refdesk.exe imports vulkan-1.dll directly: it would not start without a Vulkan driver (crates/app/build.rs)'
}
if ($Features -match 'vulkan' -and -not $vulkanDelayed) {
    Fail 'refdesk.exe built with Vulkan does not delay-load vulkan-1.dll'
}

# The DLLs of the Visual C++ runtime that refdesk.exe needs, and what they need in turn. Everything
# else must be part of Windows (System32, or the api-ms-win-* sets of the Universal CRT).
$crtFiles = @{}
foreach ($file in Get-ChildItem -LiteralPath $crtDir.FullName -Filter *.dll) { $crtFiles[$file.Name.ToLowerInvariant()] = $file }
$bundled = @{}
$system = New-Object System.Collections.Generic.List[string]
$queue = New-Object System.Collections.Generic.Queue[string]
foreach ($dll in $imports.Direct + $imports.Delayed) { $queue.Enqueue($dll) }
$seen = @{}
while ($queue.Count -gt 0) {
    $dll = $queue.Dequeue()
    $key = $dll.ToLowerInvariant()
    if ($seen.ContainsKey($key)) { continue }
    $seen[$key] = $true
    if ($crtFiles.ContainsKey($key)) {
        $bundled[$key] = $crtFiles[$key]
        $more = Get-Imports $crtFiles[$key].FullName
        foreach ($next in $more.Direct + $more.Delayed) { $queue.Enqueue($next) }
    } elseif ($key -eq 'vulkan-1.dll') {
        # Delay-loaded; comes with the graphics driver (core::platform::prepare_gpu_library).
    } elseif ($key -match '^(api|ext)-ms-win-' -or (Test-Path -LiteralPath (Join-Path $env:SystemRoot "System32\$dll"))) {
        $system.Add($dll)
    } else {
        Fail "refdesk.exe needs $dll, which is neither part of Windows nor of the Visual C++ runtime"
    }
}
$runtime = @($bundled.Keys | Sort-Object { $_ } -CaseSensitive)
Say ('imports (direct): ' + ($imports.Direct -join ' '))
Say ('imports (delayed): ' + ($imports.Delayed -join ' '))
Say ('Visual C++ runtime bundled: ' + (($runtime | ForEach-Object { $bundled[$_].Name }) -join ' '))

# --- Stage ------------------------------------------------------------------------------------
$dist = Join-Path $root 'dist'
$work = Join-Path ([IO.Path]::GetTempPath()) ('refdesk-package-' + [guid]::NewGuid().ToString('N'))
$name = "refdesk-$version"
$stage = Join-Path $work $name
$utf8 = New-Object System.Text.UTF8Encoding $false

# Copies a text file with CRLF line ends (for Notepad), whatever git checked out; replaces @VERSION@.
function Copy-Text([string]$from, [string]$to) {
    $text = [IO.File]::ReadAllText((Join-Path $root $from), $utf8)
    $text = $text.Replace("`r`n", "`n").Replace('@VERSION@', $version).Replace("`n", "`r`n")
    [IO.File]::WriteAllText((Join-Path $stage $to), $text, $utf8)
}

try {
    if (Test-Path -LiteralPath $dist) { Remove-Item -LiteralPath $dist -Recurse -Force }
    New-Item -ItemType Directory -Path $dist, $stage | Out-Null

    Copy-Item -LiteralPath $exe -Destination (Join-Path $stage 'refdesk.exe')
    foreach ($key in $runtime) { Copy-Item -LiteralPath $bundled[$key].FullName -Destination $stage }
    Copy-Text 'scripts\install-model.ps1' 'install-model.ps1'
    Copy-Text 'LICENSE' 'LICENSE.txt'
    Copy-Text 'THIRD-PARTY-NOTICES-windows.md' 'THIRD-PARTY-NOTICES.md'
    Copy-Text 'packaging\windows\README.txt' 'README.txt'
    foreach ($item in @(Get-ChildItem -LiteralPath $stage -Recurse) + @(Get-Item -LiteralPath $stage)) {
        $item.LastWriteTimeUtc = $time.UtcDateTime
    }

    # The staged executable runs with the bundled runtime next to it.
    $reported = (& (Join-Path $stage 'refdesk.exe') --version | Out-String).Trim()
    if ($reported -ne "refdesk $version") { Fail "refdesk.exe --version says '$reported'" }

    # --- zip ----------------------------------------------------------------------------------
    # Entries sorted by name, each with the fixed time (written as UTC) and no extra fields.
    Add-Type -AssemblyName System.IO.Compression
    $zipPath = Join-Path $dist "refdesk-$version-x86_64-windows.zip"
    [string[]]$files = @(Get-ChildItem -LiteralPath $stage -Recurse -File | ForEach-Object {
            $_.FullName.Substring($stage.Length + 1).Replace('\', '/') })
    [Array]::Sort($files, [StringComparer]::Ordinal)
    $stream = [IO.File]::Open($zipPath, [IO.FileMode]::CreateNew)
    $zip = New-Object System.IO.Compression.ZipArchive($stream, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
        $entry = $zip.CreateEntry("$name/")
        $entry.LastWriteTime = $time
        foreach ($file in $files) {
            $entry = $zip.CreateEntry("$name/$file", [System.IO.Compression.CompressionLevel]::Optimal)
            $entry.LastWriteTime = $time
            $out = $entry.Open()
            try {
                $bytes = [IO.File]::ReadAllBytes((Join-Path $stage $file.Replace('/', '\')))
                $out.Write($bytes, 0, $bytes.Length)
            } finally {
                $out.Dispose()
            }
        }
    } finally {
        $zip.Dispose()
        $stream.Dispose()
    }

    # --- Installer ----------------------------------------------------------------------------
    & $iscc /Q "/DAppVersion=$version" "/DStageDir=$stage" "/DOutputDir=$dist" (Join-Path $root 'packaging\windows\refdesk.iss')
    if ($LASTEXITCODE) { Fail "Inno Setup failed ($LASTEXITCODE)" }
    $setup = Join-Path $dist "refdesk-$version-x86_64-windows-setup.exe"
    if (-not (Test-Path -LiteralPath $setup)) { Fail "Inno Setup did not write $setup" }
} finally {
    if (Test-Path -LiteralPath $work) { Remove-Item -LiteralPath $work -Recurse -Force }
}

# --- Checksums --------------------------------------------------------------------------------
[string[]]$names = @((Split-Path -Leaf $setup), (Split-Path -Leaf $zipPath))
[Array]::Sort($names, [StringComparer]::Ordinal)
$sums = ''
foreach ($file in $names) {
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $dist $file)).Hash.ToLowerInvariant()
    $sums += "$hash  $file`n"
}
[IO.File]::WriteAllText((Join-Path $dist 'SHA256SUMS'), $sums, (New-Object System.Text.ASCIIEncoding))

Say "executable $((Get-Item -LiteralPath $exe).Length) bytes"
Get-ChildItem -LiteralPath $dist | ForEach-Object { Say ("{0,12} {1}" -f $_.Length, $_.Name) }
Write-Output $sums.TrimEnd()
