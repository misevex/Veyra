param([switch]$Offline,[switch]$Run,[switch]$OfflineLink,[switch]$Setup)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
if (!$version) { throw "Version missing in Cargo.toml" }
if ($OfflineLink) {
    & (Join-Path $PSScriptRoot "build-offline.ps1") -Run:$Run -Setup:$Setup
    return
}
$tc = Join-Path $env:USERPROFILE '.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin'
$direct = Join-Path $tc 'cargo.exe'
if (Test-Path -LiteralPath $direct) {
    $cargoPath = $direct
    $env:PATH = "$tc;$env:PATH"
    $env:RUSTC = Join-Path $tc 'rustc.exe'
} else {
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cargo) { $cargoPath = $cargo.Source } else { $cargoPath = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
}
if (-not (Test-Path -LiteralPath $cargoPath)) { throw 'Install Rust and the Windows MSVC build tools first.' }
$env:CARGO_HOME = Join-Path $PSScriptRoot '.cargo-local'
$arguments = @('build','--release','--bin','veyra')
if ($Offline) { $arguments += '--offline' }
& $cargoPath @arguments
if ($LASTEXITCODE -ne 0) { throw 'Veyra Rust build failed. Read the Cargo output above.' }
$binary = Join-Path $PSScriptRoot 'target\release\veyra.exe'
if (-not (Test-Path -LiteralPath $binary)) { throw 'Rust build did not produce the expected executable.' }
$output = Join-Path $PSScriptRoot "Veyra-v$version.exe"
Copy-Item -LiteralPath $binary -Destination $output -Force
Write-Host "Built $output"
if ($Setup) {
    $env:VEYRA_PAYLOAD = $binary
    $empty = Join-Path $PSScriptRoot 'target\empty-runtime.bin'
    [System.IO.File]::WriteAllBytes($empty,[byte[]]@())
    $env:VEYRA_RUNTIME_PAYLOAD = $empty
    $env:VEYRA_RUNTIME_NAME = 'unused.dll'
    $setupArgs = @('build','--release','--features','installer','--bin','veyra-setup')
    if ($Offline) {$setupArgs += '--offline'}
    & $cargoPath @setupArgs
    if ($LASTEXITCODE -ne 0) {throw 'Veyra Setup build failed'}
    Copy-Item -LiteralPath 'target\release\veyra-setup.exe' -Destination "Veyra-Setup-$version.exe" -Force
    Write-Host "Built Veyra-Setup-$version.exe"
}
if ($Run) { Start-Process -FilePath $output -WorkingDirectory $PSScriptRoot }




