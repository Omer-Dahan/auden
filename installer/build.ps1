# Builds target\installer\Auden-Setup-<version>.exe. Needs Rust, VS Build Tools and Inno Setup 6.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)

# A window program: without this Windows opens a console beside the app.
cargo rustc --release -p auden-ui --bin auden-ui -- -C link-arg=/SUBSYSTEM:WINDOWS -C link-arg=/ENTRY:mainCRTStartup
if ($LASTEXITCODE) { throw 'cargo failed' }

$version = (cargo pkgid -p auden-ui) -replace '^.*[#@]', ''
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -products * -latest -property installationPath
$crt = Get-Item "$vs\VC\Redist\MSVC\*\x64\*.CRT\vcruntime140.dll" | Select-Object -Last 1
if (-not $crt) { throw 'vcruntime140.dll was not found in the Build Tools' }
$iscc = Get-Item "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" -ErrorAction Ignore | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 was not found' }

& $iscc /Qp "/DAppVersion=$version" "/DExePath=$PWD\target\release\auden-ui.exe" "/DCrtDir=$($crt.DirectoryName)" installer\auden.iss
if ($LASTEXITCODE) { throw 'ISCC failed' }
Get-Item "target\installer\Auden-Setup-$version.exe" | Select-Object FullName, Length