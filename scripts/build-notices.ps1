# Writes THIRD-PARTY-NOTICES.txt: the licence of every library, font and
# runtime built into Ochre's programs. The installer puts it
# beside Ochre. Run it after changing Cargo.toml or Cargo.lock:
#
#   .\scripts\build-notices.ps1          write the file
#   .\scripts\build-notices.ps1 -Check   fail if the file is out of date
#
# The libraries come from cargo tree and the texts from their downloaded
# sources. Those that ship no licence file have theirs in scripts\notices.
# Where a library offers MIT, its MIT text is used, so the Apache text is
# printed only for libraries that need it.

param([switch]$Check)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$extra = Join-Path $PSScriptRoot 'notices'
$file = Join-Path $root 'THIRD-PARTY-NOTICES.txt'
$utf8 = New-Object System.Text.UTF8Encoding($false)

$cargoHome = $env:CARGO_HOME
if (-not $cargoHome) { $cargoHome = Join-Path $env:USERPROFILE '.cargo' }
$sources = @(Get-ChildItem (Join-Path $cargoHome 'registry\src') -Directory)

function Read-Text($path) {
    $text = [IO.File]::ReadAllText($path, $utf8) -replace "`r`n?", "`n"
    (($text -split "`n") | ForEach-Object { $_.TrimEnd() }) -join "`n" |
        ForEach-Object { $_.Trim("`n") }
}

# Libraries whose published source has no licence file.
$given = @{
    'accesskit' = 'accesskit.txt'; 'profiling' = 'profiling.txt'
    'ecolor' = 'egui.txt'; 'eframe' = 'egui.txt'; 'egui' = 'egui.txt'
    'egui-winit' = 'egui.txt'; 'egui_glow' = 'egui.txt'; 'emath' = 'egui.txt'
    'epaint' = 'egui.txt'; 'epaint_default_fonts' = 'egui.txt'
}
# The same text as a library that has one.
$sameAs = @{ 'clipboard-win' = 'error-code' }

Push-Location $root
try {
    $lines = cargo tree --locked -p ochre -p ochre-setup --target x86_64-pc-windows-gnu `
        -e 'normal,no-proc-macro' --prefix none --format '{p}|{l}|{r}'
    if ($LASTEXITCODE -ne 0) { throw 'cargo tree failed' }
} finally {
    Pop-Location
}

$libraries = @{}
foreach ($line in $lines) {
    if ($line -match '^(\S+) v(\S+)( \([^)]*\))?\|([^|]*)\|(\S*)' -and $Matches[1] -notlike 'ochre*') {
        $libraries["$($Matches[1]) $($Matches[2])"] = @{
            Name = $Matches[1]; Version = $Matches[2]; Licence = $Matches[4]; Home = $Matches[5]
        }
    }
}
function Find-Source($library) {
    foreach ($source in $sources) {
        $folder = Join-Path $source.FullName "$($library.Name)-$($library.Version)"
        if (Test-Path $folder) { return $folder }
    }
    throw "The source of $($library.Name) $($library.Version) is not downloaded; run cargo fetch"
}

$names = [string[]]$libraries.Keys
[Array]::Sort($names, [StringComparer]::Ordinal)

# Each different text once, with the libraries it covers.
$texts = [ordered]@{}
function Add-Text($text, $who) {
    if (-not $texts.Contains($text)) { $texts[$text] = New-Object System.Collections.ArrayList }
    if (-not $texts[$text].Contains($who)) { [void]$texts[$text].Add($who) }
}

$list = New-Object System.Collections.ArrayList
foreach ($name in $names) {
    $library = $libraries[$name]
    [void]$list.Add(("  {0}`n      {1}`n      {2}" -f $name, $library.Licence, $library.Home))
    if ($given.ContainsKey($library.Name)) {
        Add-Text (Read-Text (Join-Path $extra $given[$library.Name])) $name
    } else {
        $from = $library
        if ($sameAs.ContainsKey($library.Name)) {
            $from = @($libraries.Values | Where-Object { $_.Name -eq $sameAs[$library.Name] })[0]
        }
        $files = @(Get-ChildItem (Find-Source $from) -File |
            Where-Object { $_.Name -match '^(licen[cs]e|unlicense|copying|copyright|notice)' } |
            Sort-Object Name)
        if ($files | Where-Object { $_.Name -match 'mit' -and $_.Name -notmatch 'libm' }) {
            $files = @($files | Where-Object { $_.Name -notmatch 'apache|zlib|0bsd|unlicense|bsd|copying' })
        } elseif ($files | Where-Object { $_.Name -match 'apache' }) {
            $files = @($files | Where-Object { $_.Name -notmatch 'gpl' })
        }
        if ($files.Count -eq 0) { throw "No licence text for $name; add one to scripts\notices" }
        foreach ($f in $files) { Add-Text (Read-Text $f.FullName) $name }
    }
    if ($library.Name -eq 'epaint_default_fonts') {
        $fonts = Join-Path (Find-Source $library) 'fonts'
        foreach ($f in Get-ChildItem $fonts -Filter *.txt | Sort-Object Name) {
            Add-Text (Read-Text $f.FullName) "fonts in $name ($($f.BaseName))"
        }
    }
}
Add-Text (Read-Text (Join-Path $extra 'rust.txt')) 'Rust standard library'
Add-Text (Read-Text (Join-Path $extra 'mingw-w64.txt')) 'MinGW-w64 and GCC runtimes'

$rule = '=' * 76
$out = New-Object System.Text.StringBuilder
[void]$out.Append(@"
Third-party notices for Ochre

Ochre itself is licensed under MIT or Apache-2.0, at your option. Its
programs also contain the libraries, fonts and runtimes below, each under
its own licence. The list comes first, then the text of each licence with
the names it covers.

Written by scripts/build-notices.ps1; do not edit by hand.

$rule
Libraries
$rule


"@.Replace("`r`n", "`n"))
[void]$out.Append(($list -join "`n") + "`n")
foreach ($text in $texts.Keys) {
    [void]$out.Append("`n$rule`n" + ($texts[$text] -join "`n") + "`n$rule`n`n$text`n")
}
$result = $out.ToString()

if ($Check) {
    $now = ''
    if (Test-Path $file) { $now = [IO.File]::ReadAllText($file, $utf8).Replace("`r`n", "`n") }
    if ($now -cne $result) {
        Write-Output 'THIRD-PARTY-NOTICES.txt is out of date: run .\scripts\build-notices.ps1'
        exit 1
    }
    Write-Output "THIRD-PARTY-NOTICES.txt matches the $($names.Count) libraries"
} else {
    [IO.File]::WriteAllText($file, $result, $utf8)
    Write-Output "Wrote $file ($($names.Count) libraries, $($texts.Count) texts)"
}
