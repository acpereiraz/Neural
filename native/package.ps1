# Builds the portable Windows package at dist/Neural-native-<version>-x64.zip.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
cargo build --release --locked --bins
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
New-Item -ItemType Directory -Force ../dist | Out-Null
$files = 'neural', 'neural-cli', 'neural-probe' | ForEach-Object { "target/release/$_.exe" }
$target = "../dist/Neural-native-$version-x64.zip"
Compress-Archive -Path ($files + '../LICENSE') -DestinationPath $target -Force
Get-Item $target | Select-Object FullName, Length
