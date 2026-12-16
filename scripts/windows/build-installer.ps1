param(
    [string]$Client = "target\release\discord-phoenix.exe",
    [string]$Installer = "target\release\phoenix-installer.exe",
    [string]$Out = "dist\Sens-Phoenix-Client-Setup.exe",
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
Set-Location (Resolve-Path "$PSScriptRoot\..\..")

if (-not $SkipBuild) {
    foreach ($tool in 'nasm', 'cargo') {
        if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { throw "$tool is not in PATH" }
    }
    cargo build --release --locked -p phoenix-app --bin discord-phoenix
    if ($LASTEXITCODE -ne 0) { throw 'the client did not build' }
    cargo build --release --locked -p phoenix-installer
    if ($LASTEXITCODE -ne 0) { throw 'the installer did not build' }
}

$clientPath = (Resolve-Path $Client).Path
$installerPath = (Resolve-Path $Installer).Path
$outPath = Join-Path (Get-Location) $Out
New-Item -ItemType Directory -Force (Split-Path $outPath) | Out-Null

$output = [IO.File]::Create($outPath)
try {
    $program = [IO.File]::OpenRead($installerPath)
    $program.CopyTo($output)
    $program.Dispose()
    $start = $output.Position
    $gzip = New-Object IO.Compression.GZipStream($output, [IO.Compression.CompressionLevel]::Optimal, $true)
    $source = [IO.File]::OpenRead($clientPath)
    $unpacked = $source.Length
    $source.CopyTo($gzip)
    $source.Dispose()
    $gzip.Dispose()
    $packed = $output.Position - $start
    $tail = [BitConverter]::GetBytes([uint64]$unpacked) + [BitConverter]::GetBytes([uint64]$packed) + [Text.Encoding]::ASCII.GetBytes('PHXPACK1')
    $output.Write($tail, 0, $tail.Length)
} finally {
    $output.Dispose()
}
'{0}  {1:N1} MB' -f $outPath, ((Get-Item $outPath).Length / 1MB)
