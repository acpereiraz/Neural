# Builds the portable Windows package at dist/Neural-native-<version>-x64.zip.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
# The compiler records source paths, which would publish the Windows user name.
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$cargo=cargo", "--remap-path-prefix=$PSScriptRoot=neural" -join [char]0x1f
cargo build --release --locked --bins
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
New-Item -ItemType Directory -Force ../dist | Out-Null
$files = 'neural', 'neural-cli', 'neural-probe' | ForEach-Object { "target/release/$_.exe" }
# The fonts and three.js are inside neural.exe, so their licenses go along.
Copy-Item ../vendor/three/LICENSE target/LICENSE-three
$target = "../dist/Neural-native-$version-x64.zip"
Compress-Archive -Path ($files + '../LICENSE' + 'target/LICENSE-three' + '../vendor/fonts/LICENSE-*') -DestinationPath $target -Force
Get-Item $target | Select-Object FullName, Length
