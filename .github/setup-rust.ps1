# Sets up Rust on a GitHub machine the way docs/architecture.md, "Building",
# describes. $env:RUST names the toolchain. Not for your own computer: it
# writes over Cargo's config.toml.
$ErrorActionPreference = 'Continue'

rustup toolchain install $env:RUST --profile minimal --component 'clippy,rustfmt,llvm-tools'
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
rustup default $env:RUST
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$cargoHome = $env:CARGO_HOME
if (-not $cargoHome) { $cargoHome = Join-Path $env:USERPROFILE '.cargo' }
$bin = Join-Path (rustc --print sysroot) 'lib\rustlib\x86_64-pc-windows-gnu\bin'
$tools = Join-Path $cargoHome 'tools'
New-Item -ItemType Directory -Force $tools | Out-Null
Copy-Item (Join-Path $bin 'llvm-ar.exe') (Join-Path $tools 'llvm-dlltool.exe') -ErrorAction Stop

$linker = (Join-Path $bin 'rust-lld.exe').Replace('\', '/')
$dlltool = (Join-Path $tools 'llvm-dlltool.exe').Replace('\', '/')
$config = @"
[target.x86_64-pc-windows-gnu]
linker = "$linker"
rustflags = ["-C", "linker-flavor=ld.lld", "-C", "dlltool=$dlltool"]
"@
[IO.File]::WriteAllText((Join-Path $cargoHome 'config.toml'), $config)
