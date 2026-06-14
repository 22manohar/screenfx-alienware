$ErrorActionPreference = "Stop"
$root = $PSScriptRoot
Set-Location $root
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path -LiteralPath $vswhere)) {
    throw "Visual Studio 2022 Build Tools were not found."
}
$install = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $install) {
    throw "Install Visual Studio 2022 Desktop development with C++."
}
$devShell = Join-Path $install "Common7\Tools\Launch-VsDevShell.ps1"
& $devShell -Arch amd64 -HostArch amd64 -SkipAutomaticLocation

cargo build --release
if ($LASTEXITCODE -ne 0) { throw "Rust build failed." }

cl /nologo /EHsc /O2 /MT /DNOACPILIGHTS /Ivendor\alienfx-sdk native\darfon_bridge.cpp vendor\alienfx-sdk\AlienFX_SDK.cpp /Fe:native\DarfonBridge.exe /link hid.lib setupapi.lib advapi32.lib
if ($LASTEXITCODE -ne 0) { throw "Direct bridge build failed." }

cl /nologo /EHsc /O2 /MT native\audio_meter.cpp /Fe:native\AudioMeter.exe /link ole32.lib uuid.lib
if ($LASTEXITCODE -ne 0) { throw "Audio meter build failed." }

$output = Join-Path $root "outputs"
if (Test-Path -LiteralPath $output) {
    if ((Split-Path -Parent $output) -ne $root) { throw "Unsafe output path." }
    Remove-Item -LiteralPath $output -Recurse -Force
}
New-Item -ItemType Directory -Force -Path "$output\direct", "$output\audio" | Out-Null
Copy-Item "target\release\screenfx.exe" "$output\screenfx.exe" -Force
Copy-Item "native\DarfonBridge.exe" "$output\direct\DarfonBridge.exe" -Force
Copy-Item "native\AudioMeter.exe" "$output\audio\AudioMeter.exe" -Force
Copy-Item "Start ScreenFX.cmd", "Start ScreenFX Audio.cmd", "Start ScreenFX Cinema X.cmd", "Start ScreenFX Cinema X2.cmd", "Start ScreenFX Cinema X3.cmd", "Start ScreenFX Cinema X4.cmd", "Start ScreenFX Cinema X5.cmd", "Start ScreenFX Cinema X6.cmd", "Start ScreenFX Cinema X7.cmd", "Stop ScreenFX.cmd", "README.md", "LICENSE", "THIRD_PARTY_NOTICES.md" -Destination $output -Force
Write-Host "Built $output"
