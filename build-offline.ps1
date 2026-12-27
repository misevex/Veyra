param([switch]$Run,[switch]$Check,[switch]$Setup)
$ErrorActionPreference='Stop'
Set-Location -LiteralPath $PSScriptRoot
$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
if (!$version) { throw "Version missing in Cargo.toml" }
$tc=Join-Path $env:USERPROFILE '.rustup\toolchains\stable-x86_64-pc-windows-msvc'
$dir=Join-Path $PSScriptRoot '.offline-msvc'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Copy-Item -LiteralPath (Join-Path $tc 'lib\rustlib\x86_64-pc-windows-msvc\bin\rust-lld.exe') -Destination "$dir\lld-link.exe" -Force
Copy-Item -LiteralPath 'tools\offline-link\imports.js','tools\offline-link\startup.rs','tools\offline-link\tls.rs' -Destination $dir -Force
$env:PATH="$tc\bin;$tc\lib\rustlib\x86_64-pc-windows-msvc\lib;$env:PATH"
& node "$dir\imports.js" kernel32 ntdll userenv ws2_32 dbghelp msvcrt ucrtbase vcruntime140 vcruntime140_1 user32 gdi32 advapi32 ole32 oleaut32 shell32 shlwapi comdlg32 comctl32 dwmapi mfplat mfreadwrite winmm wininet opengl32 crypt32 bcrypt secur32 setupapi version imm32 uxtheme psapi kernelbase propsys windowscodecs dxgi d3d11 dwrite msimg32 winspool
if($LASTEXITCODE -ne 0){throw 'Import-library generation failed'}
Copy-Item "$dir\kernelbase.lib" "$dir\synchronization.lib" -Force
& "$tc\bin\rustc.exe" "$dir\startup.rs" --edition 2021 --crate-type lib --emit obj -C panic=abort -C opt-level=2 -o "$dir\startup.obj"
if($LASTEXITCODE -ne 0){throw 'Startup shim failed'}
& "$tc\bin\rustc.exe" "$dir\tls.rs" --edition 2021 --crate-type lib --emit obj -C panic=abort -C opt-level=2 -o "$dir\tls.obj"
if($LASTEXITCODE -ne 0){throw 'TLS shim failed'}
& "$dir\lld-link.exe" /lib "/out:$dir\startup.lib" "$dir\startup.obj"
if($LASTEXITCODE -ne 0){throw 'Startup library failed'}
$env:RUSTC="$tc\bin\rustc.exe"
$env:CARGO_HOME=Join-Path $PSScriptRoot '.cargo-local'
$flags=@('-C','prefer-dynamic','-C',"linker=$dir\lld-link.exe",'-C','linker-flavor=msvc','-L',"native=$dir",'-C',"link-arg=$dir\startup.lib",'-C',"link-arg=$dir\tls.obj",'-C','link-arg=/INCLUDE:_tls_used','-C',"link-arg=$dir\ucrtbase.lib",'-C',"link-arg=$dir\vcruntime140.lib",'-C',"link-arg=$dir\vcruntime140_1.lib",'-C','link-arg=/DYNAMICBASE')
$env:CARGO_ENCODED_RUSTFLAGS=$flags -join [char]31
$env:CARGO_TARGET_DIR=Join-Path $PSScriptRoot 'target-offline'
$env:STILLWAVE_OFFLINE_LINK='1'
if($Check){& "$tc\bin\cargo.exe" check --offline;exit $LASTEXITCODE}
$env:CARGO_PROFILE_RELEASE_LTO='false'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS='8'
& "$tc\bin\cargo.exe" build --release --offline --bin veyra
if($LASTEXITCODE -ne 0){throw 'Offline Stillwave build failed'}
$out=Join-Path $PSScriptRoot "Veyra-v$version.exe"
Copy-Item -LiteralPath (Join-Path $env:CARGO_TARGET_DIR 'release\veyra.exe') -Destination $out -Force
$runtime=Get-ChildItem (Join-Path $tc 'bin') -Filter 'std-*.dll' -File | Select-Object -First 1
if(-not $runtime){$runtime=Get-ChildItem (Join-Path $tc 'lib\rustlib\x86_64-pc-windows-msvc\lib') -Filter 'std-*.dll' -File | Select-Object -First 1}
if(-not $runtime){throw 'Rust standard runtime DLL not found'}
$runtimeDestination=Join-Path $PSScriptRoot $runtime.Name
if(!(Test-Path -LiteralPath $runtimeDestination) -or ((Get-FileHash -LiteralPath $runtimeDestination).Hash -ne (Get-FileHash -LiteralPath $runtime.FullName).Hash)){
    Copy-Item -LiteralPath $runtime.FullName -Destination $runtimeDestination -Force
}
Write-Host "Built $out (experimental offline linker)"
if($Setup){
    $env:VEYRA_PAYLOAD=Join-Path $env:CARGO_TARGET_DIR 'release\veyra.exe'
    $env:VEYRA_RUNTIME_PAYLOAD=$runtime.FullName
    $env:VEYRA_RUNTIME_NAME=$runtime.Name
    # The development linker dynamically links Rust std. The setup itself must
    # be statically linked for a single-file distribution; use the official
    # MSVC path for public releases. This local setup needs the adjacent DLL.
    & "$tc\bin\cargo.exe" build --release --offline --features installer --bin veyra-setup
    if($LASTEXITCODE -ne 0){throw 'Veyra Setup build failed'}
    Copy-Item -LiteralPath (Join-Path $env:CARGO_TARGET_DIR 'release\veyra-setup.exe') -Destination "Veyra-Setup-$version.exe" -Force
    Write-Host "Built Veyra-Setup-$version.exe (local development setup; adjacent std DLL required)"
}
if($Run){Start-Process -FilePath $out -WorkingDirectory $PSScriptRoot}





