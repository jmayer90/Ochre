# Builds Ochre's setup program, target\setup\release\Ochre-setup-<version>.exe
# It is a release build of Ochre, packed into one file that installs it.
# Run from anywhere:
#
#   .\scripts\build-setup.ps1
#
# It builds in target\setup, apart from the usual target\release, so an
# Ochre window or agent running from target\release does not stop it.
#
# Cargo reports progress on standard error, which Windows PowerShell 5.1
# would take for a failure under 'Stop'; cargo's exit code is checked
# instead, and the cmdlets below stop on their own errors.
#
# Rust writes the paths of the source files it compiled into a program.
# They are shortened here, so a setup file to publish does not name the
# folders of the computer it was built on. Beside the setup goes
# its SHA-256 checksum, for people to check their download with.

$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $root 'target\setup'
$cargoHome = $env:CARGO_HOME
if (-not $cargoHome) { $cargoHome = Join-Path $env:USERPROFILE '.cargo' }
$triple = (rustc -vV | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
$sysroot = rustc --print sysroot
$flags = "target.$triple.rustflags=[" +
    "'--remap-path-prefix=$cargoHome=cargo', '--remap-path-prefix=$sysroot=rust', " +
    "'--remap-path-prefix=$root=ochre']"

Push-Location $root
try {
    cargo build --release -p ochre --target-dir $out --config $flags
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    # The setup's build script packs the programs from this folder.
    $env:OCHRE_SETUP_FROM = Join-Path $out 'release'
    try {
        cargo build --release -p ochre-setup --target-dir $out --config $flags
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Remove-Item Env:\OCHRE_SETUP_FROM -ErrorAction SilentlyContinue
    }

    # The setup carries the programs compressed, so look in each one.
    foreach ($name in 'ochre-app.exe', 'ochre.exe', 'ochre-setup.exe') {
        $text = [Text.Encoding]::GetEncoding(28591).GetString(
            [IO.File]::ReadAllBytes((Join-Path $out "release\$name")))
        foreach ($folder in $env:USERPROFILE, $root) {
            foreach ($spelling in $folder, $folder.Replace('\', '/')) {
                if ($text.IndexOf($spelling, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    Write-Output "$name still holds the path $spelling"
                    exit 1
                }
            }
        }
    }

    $match = Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"' |
        Select-Object -First 1
    $version = $match.Matches[0].Groups[1].Value
    $setup = Join-Path $out "release\Ochre-setup-$version.exe"
    Copy-Item (Join-Path $out 'release\ochre-setup.exe') $setup -Force -ErrorAction Stop
    $hash = (Get-FileHash $setup -Algorithm SHA256 -ErrorAction Stop).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$setup.sha256", "$hash  $(Split-Path -Leaf $setup)`n")
    $size = (Get-Item $setup).Length / 1MB
    Write-Output ("Made {0} ({1:N1} MB)" -f $setup, $size)
    Write-Output "SHA-256 $hash"
} finally {
    Pop-Location
}
