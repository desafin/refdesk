# Downloads the optional local translation model after the user accepts its terms (Windows; the
# same as install-model.sh on Linux).
#
# Windows does not run downloaded scripts by default (execution policy). Run it with:
#
#   powershell -ExecutionPolicy Bypass -File install-model.ps1
#
# The model goes to %LOCALAPPDATA%\refdesk\models, where refdesk's embedded engine looks for it.
# An interrupted download resumes on the next run (curl.exe, part of Windows 10 1803 and later).
# Keep this file ASCII: Windows PowerShell 5.1 reads a script without a BOM in the ANSI code page.

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$filename = 'translategemma-4b-it.Q4_K_M.gguf'
$revision = 'd37868f759d2f817a43d28dd80cf9f982ffa62fd'
$sha256 = '81200d03e843d2ec1ece6eeafe7d13cb6e5211e1fcd336ade55790b683a08330'
$url = "https://huggingface.co/mradermacher/translategemma-4b-it-GGUF/resolve/$revision/$($filename)?download=true"
$localAppData = $env:LOCALAPPDATA
if (-not $localAppData) {
    $localAppData = [Environment]::GetFolderPath('LocalApplicationData')
}
$modelDir = Join-Path $localAppData 'refdesk\models'
$modelPath = Join-Path $modelDir $filename
# A fixed name, so that the next run resumes it. Not a .gguf file: refdesk does not list it.
$partName = ".$filename.part"
$partPath = Join-Path $modelDir $partName

function Fail([string]$message) {
    [Console]::Error.WriteLine("install-model.ps1: $message")
    exit 1
}

function Test-Sha256([string]$path) {
    (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash -eq $sha256.ToUpperInvariant()
}

if ($args.Count -gt 0 -and $args[0] -in @('--help', '-h', '-Help', '/?')) {
    Write-Output "Downloads $filename (about 2.5 GB) to $modelDir after Gemma Terms acceptance."
    Write-Output 'Usage: powershell -ExecutionPolicy Bypass -File install-model.ps1'
    exit 0
}
if ($args.Count -ne 0) {
    [Console]::Error.WriteLine("install-model.ps1: unknown argument: $($args[0])")
    exit 2
}

if (Test-Path -LiteralPath $modelPath -PathType Leaf) {
    if (Test-Sha256 $modelPath) {
        Write-Output "The local translation model is already installed: $modelPath"
        exit 0
    }
    Fail "an unverified file already exists at $modelPath; move it before retrying"
}

Write-Output @"
This downloads a third-party quantization of Google's TranslateGemma model:
  Model: $filename (about 2.5 GB)
  Source: https://huggingface.co/mradermacher/translategemma-4b-it-GGUF
  Terms:  https://ai.google.dev/gemma/terms

The model is not included with refdesk. Review the Gemma Terms before accepting.
"@
$answer = Read-Host 'Type AGREE to accept the Gemma Terms and download the model'
if ($answer -cne 'AGREE') {
    Write-Output 'Download cancelled.'
    exit 0
}

New-Item -ItemType Directory -Force -Path $modelDir | Out-Null
$curl = Join-Path $env:SystemRoot 'System32\curl.exe'
$downloaded = $false
$curlExit = 0
if (Test-Path -LiteralPath $curl -PathType Leaf) {
    if (Test-Path -LiteralPath $partPath) {
        Write-Output "Resuming the download in $modelDir..."
    } else {
        Write-Output "Downloading to $modelDir (this may take a while)..."
    }
    # Run in the folder with a plain ASCII file name: the user's folder may have any characters.
    Push-Location -LiteralPath $modelDir
    try {
        & $curl --fail --location --retry 3 --continue-at - --progress-bar --output $partName $url
        $curlExit = $LASTEXITCODE
        $downloaded = $curlExit -eq 0
    } finally {
        Pop-Location
    }
} else {
    # Without curl.exe (before Windows 10 1803): no resuming, start over each time.
    Write-Output "Downloading to $modelDir (this may take a while)..."
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $partPath
        $downloaded = $true
    } catch {
        Remove-Item -LiteralPath $partPath -Force -ErrorAction SilentlyContinue
        Fail "the download failed: $($_.Exception.Message)"
    }
}

if (-not (Test-Path -LiteralPath $partPath -PathType Leaf)) {
    Fail 'the download failed'
}
# A part that is already whole makes the server refuse the resume (curl fails); the hash decides.
if (-not (Test-Sha256 $partPath)) {
    if ($downloaded) {
        Remove-Item -LiteralPath $partPath -Force
        Fail 'SHA-256 verification failed; the downloaded file was removed'
    }
    # 33: the server cannot resume from there; 36: the part is longer than the file.
    if ($curlExit -in @(33, 36)) {
        Remove-Item -LiteralPath $partPath -Force
        Fail 'the partial download could not be resumed and was removed; run this script again'
    }
    Fail "the download stopped; run this script again to resume it ($partPath)"
}
if (Test-Path -LiteralPath $modelPath) {
    Fail "$modelPath appeared during download; keeping the existing file"
}
Move-Item -LiteralPath $partPath -Destination $modelPath
Write-Output "Installed and verified: $modelPath"
