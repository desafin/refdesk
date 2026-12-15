# Prepares the Windows test VM (docs/ARCHITECTURE.md §9) for building and checking refdesk.
# Run once, elevated, inside the VM:
#   powershell -NoProfile -ExecutionPolicy Bypass -File provision.ps1 -PublicKey "<ssh public key>"
# Safe to run again: every step checks whether it is already done.
param(
    [Parameter(Mandatory = $true)][string]$PublicKey,
    [switch]$SkipTools
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Step($text) { Write-Host "== $text" }

Step 'OpenSSH server'
$cap = Get-WindowsCapability -Online -Name 'OpenSSH.Server*'
if ($cap.State -ne 'Installed') {
    Add-WindowsCapability -Online -Name $cap.Name | Out-Null
}
Set-Service sshd -StartupType Automatic
Start-Service sshd
# The rule the capability adds allows only the Private profile; a NAT network is Public.
Set-NetFirewallRule -Name OpenSSH-Server-In-TCP -Profile Any
# PowerShell instead of cmd.exe for commands sent over SSH.
New-Item -Path 'HKLM:\SOFTWARE\OpenSSH' -Force | Out-Null
New-ItemProperty -Path 'HKLM:\SOFTWARE\OpenSSH' -Name DefaultShell -PropertyType String -Force `
    -Value "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" | Out-Null
# Members of Administrators read their keys from this file, which only Administrators and SYSTEM
# may read (SIDs, so that a Korean Windows with localized group names works too).
$keys = "$env:ProgramData\ssh\administrators_authorized_keys"
if (-not (Test-Path $keys) -or -not (Select-String -Path $keys -SimpleMatch $PublicKey -Quiet)) {
    Add-Content -Path $keys -Value $PublicKey -Encoding ascii
}
icacls.exe $keys /inheritance:r /grant '*S-1-5-32-544:F' /grant '*S-1-5-18:F' | Out-Null

Step 'Long paths, power, Defender exclusions'
Set-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem' -Name LongPathsEnabled -Value 1
powercfg /change standby-timeout-ac 0
powercfg /change monitor-timeout-ac 0
powercfg /change hibernate-timeout-ac 0
# Builds write many small files; scanning them makes builds several times slower.
New-Item -ItemType Directory -Force -Path 'C:\src', 'C:\t' | Out-Null
Add-MpPreference -ExclusionPath 'C:\src', 'C:\t', "$env:USERPROFILE\.cargo", "$env:USERPROFILE\.rustup"

if ($SkipTools) { Step 'done (tools skipped)'; exit 0 }

Step 'Build tools (winget)'
$packages = @(
    @{ Id = 'Git.Git' },
    @{ Id = 'Kitware.CMake' },
    @{ Id = 'LLVM.LLVM' },
    @{ Id = 'KhronosGroup.VulkanSDK' },
    @{ Id = 'JRSoftware.InnoSetup' },
    @{ Id = 'Microsoft.VisualStudio.2022.BuildTools';
       Override = '--quiet --wait --norestart --nocache --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended' }
)
foreach ($p in $packages) {
    $listed = winget list --id $p.Id --exact --accept-source-agreements 2>$null | Out-String
    if ($listed -match [regex]::Escape($p.Id)) { Write-Host "already installed: $($p.Id)"; continue }
    $wargs = @('install', '--id', $p.Id, '--exact', '--silent', '--scope', 'machine',
              '--accept-package-agreements', '--accept-source-agreements')
    if ($p.Override) { $wargs += @('--override', $p.Override) }
    Write-Host "installing $($p.Id)"
    & winget @wargs
    if ($LASTEXITCODE -ne 0) { Write-Warning "winget $($p.Id) exited with $LASTEXITCODE" }
}

Step 'Rust (for this user; winget has no machine-wide rustup installer)'
if (-not (Test-Path "$env:USERPROFILE\.cargo\bin\cargo.exe")) {
    $init = "$env:TEMP\rustup-init.exe"
    Invoke-WebRequest -UseBasicParsing -Uri 'https://win.rustup.rs/x86_64' -OutFile $init
    & $init -y --no-modify-path --profile minimal --default-toolchain 1.95 -c rustfmt -c clippy
}

Step 'Environment for the build'
$llvm = 'C:\Program Files\LLVM\bin'
if (Test-Path $llvm) { [Environment]::SetEnvironmentVariable('LIBCLANG_PATH', $llvm, 'Machine') }
[Environment]::SetEnvironmentVariable('CARGO_TARGET_DIR', 'C:\t', 'Machine')

Step 'done'
