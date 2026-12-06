#requires -Version 7.0
<#
.SYNOPSIS
  Builds Salati-Setup-X.Y.Z.exe, the per-user Inno Setup installer.
.DESCRIPTION
  Builds the release executable (or takes -Executable), stages it with the
  third-party notices, and compiles Salati.iss with Inno Setup 6
  (https://jrsoftware.org/isinfo.php). Prints the installer path, version,
  size and SHA-256 as JSON.
.EXAMPLE
  ./packaging/windows/installer/build-installer.ps1 -OutputDirectory out
#>
[CmdletBinding()]
param(
    [string]$Executable,
    [string]$OutputDirectory,
    [string]$InnoCompiler
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../..'))
$cargo = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
if ($cargo -notmatch '(?m)^\[package\][^\[]*?^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"') { throw 'Cargo.toml version not found' }
$version = $Matches[1]

if (-not $InnoCompiler) {
    $InnoCompiler = @(
        (Get-Command ISCC.exe -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source),
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')
    ) | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
}
if (-not $InnoCompiler) { throw 'Inno Setup 6 (ISCC.exe) is required: https://jrsoftware.org/isinfo.php' }

if (-not $Executable) {
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
    Push-Location $root
    try {
        & cargo build --release --locked --target x86_64-pc-windows-msvc --bin salati
        if ($LASTEXITCODE) { throw 'Release build failed' }
    } finally { Pop-Location }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $Executable = Join-Path $target 'x86_64-pc-windows-msvc/release/salati.exe'
}
$Executable = (Resolve-Path -LiteralPath $Executable).Path

if (-not $OutputDirectory) { $OutputDirectory = Join-Path $root 'out' }
New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null
$OutputDirectory = (Resolve-Path -LiteralPath $OutputDirectory).Path
$stage = Join-Path $OutputDirectory 'stage'
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Path $stage | Out-Null
Copy-Item -LiteralPath $Executable -Destination (Join-Path $stage 'salati.exe')
Copy-Item -LiteralPath (Join-Path $root 'third-party') -Destination (Join-Path $stage 'third-party') -Recurse

$script = Join-Path $PSScriptRoot 'Salati.iss'
& $InnoCompiler /Qp "/DAppVersion=$version" "/DStageDir=$stage" "/DOutputDir=$OutputDirectory" $script | Out-Host
if ($LASTEXITCODE) { throw "Inno Setup failed ($LASTEXITCODE)" }
Remove-Item -LiteralPath $stage -Recurse -Force

$setup = Join-Path $OutputDirectory "Salati-Setup-$version.exe"
$item = Get-Item -LiteralPath $setup
$hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
[pscustomobject]@{ installer = $setup; version = $version; size = $item.Length; sha256 = $hash } | ConvertTo-Json
