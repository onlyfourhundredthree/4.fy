$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$version = (Select-String '^version = "([^"]+)"' "$root/Cargo.toml").Matches[0].Groups[1].Value
$out = New-Item -ItemType Directory -Force -Path "$root/dist/windows"
$setup = Join-Path $out "Fourify-$version-windows-x86_64-Setup.exe"
Copy-Item "$root/target/release/Fourify.exe" $setup -Force
# Setup and the updater remove this trailer. Same text as TRAILER in setup/install.rs.
[IO.File]::AppendAllText($setup, "Fourify.Setup.v1", [Text.Encoding]::ASCII)
Get-Item $setup
