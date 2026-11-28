# Times Hangar's builds: wall time, peak commit (every process of the build together, through
# tools/capped.ps1's job object) and the target folder's size, for these scenarios:
#   clean-dev     target/debug deleted, then `cargo build`
#   rust-edit     a one-line edit in src/convert.rs, `cargo build`; then the edit undone, again
#   core-edit     the same in crates/hangar-core/src/paths.rs
#   slint-edit    the same in ui/areas/workspace/summary.slint
#   check-edit    the Rust edit with `cargo check`
#   clean-release target/release deleted, then `cargo build --release`
#   release-edit  the Rust edit with `cargo build --release`
# Every result is appended to -Csv. -Profile builds another cargo profile instead of dev /
# release; extra cargo arguments (features) go in -CargoArgs. Run it from pwsh, with no other
# build running (the Foreign column counts other rustc processes seen meanwhile).
#   pwsh app/measure/build-speed.ps1 -Label baseline -Csv build.csv
#   pwsh app/measure/build-speed.ps1 -Label fast -Scenarios clean-release -Profile fast-release
param(
    [Parameter(Mandatory)][string] $Label,
    [Parameter(Mandatory)][string] $Csv,
    [string[]] $Scenarios = @('clean-dev', 'rust-edit', 'slint-edit', 'clean-release'),
    [string[]] $CargoArgs = @(),
    [string] $Profile = '',
    [string] $LogDir = ''
)
$ErrorActionPreference = 'Stop'
$app = Split-Path $PSScriptRoot -Parent
$target = Join-Path $app 'target'
if (-not $LogDir) { $LogDir = Join-Path $target 'build-speed-logs' }
New-Item -ItemType Directory -Force $LogDir | Out-Null
$Csv = [IO.Path]::GetFullPath($Csv, (Get-Location).Path)

function Size([string] $dir) {
    if (-not (Test-Path $dir)) { return 0 }
    $sum = 0L
    foreach ($f in [IO.Directory]::EnumerateFiles($dir, '*', [IO.SearchOption]::AllDirectories)) {
        try { $sum += ([IO.FileInfo]::new($f)).Length } catch { }
    }
    [math]::Round($sum / 1GB, 2)
}

# One edit per kind: replace `from` with `to` (undone by writing the file back).
$edits = @{
    rust  = @{ file = 'src/convert.rs'; from = '"just now".into()'; to = '"just now!".into()' }
    core  = @{ file = '../crates/hangar-core/src/paths.rs'; from = 'msg("No config folder: unknown path")'; to = 'msg("No config folder: unknown path!")' }
    slint = @{ file = 'ui/areas/workspace/summary.slint'; from = 'text: "Adopt";'; to = 'text: "Adopt!";' }
}

function Build([string] $scenario, [string[]] $cargo, [string] $outDir) {
    $log = Join-Path $LogDir "$Label-$scenario-$(Get-Date -Format HHmmss).log"
    Push-Location $app
    try { $r = & (Join-Path $app 'tools/capped.ps1') -LimitGB 40 -Log $log -- cargo @cargo @CargoArgs } finally { Pop-Location }
    $exe = Join-Path $outDir 'hangar.exe'
    $row = [pscustomobject]@{
        Label     = $Label
        Scenario  = $scenario
        Seconds   = $r.Seconds
        PeakGB    = $r.PeakGB
        PeakProcGB = $r.PeakProcessGB
        CpuSec    = $r.CpuSeconds
        OutGB     = Size $outDir
        TargetGB  = Size $target
        ExeMB     = if (Test-Path $exe) { [math]::Round((Get-Item $exe).Length / 1MB, 2) } else { '' }
        Exit      = $r.ExitCode
        Foreign   = $r.Foreign
        When      = Get-Date -Format 'yyyy-MM-dd HH:mm'
        Log       = $log
    }
    $row | Export-Csv -Append $Csv
    $row
    if ($r.ExitCode -ne 0) { throw "$scenario failed (exit $($r.ExitCode)): $log" }
}

function Edited([string] $kind, [scriptblock] $build) {
    $e = $edits[$kind]
    $path = Join-Path $app $e.file
    $orig = [IO.File]::ReadAllText($path)
    if (-not $orig.Contains($e.from)) { throw "$($e.file) no longer has $($e.from)" }
    $i = $orig.IndexOf($e.from)
    [IO.File]::WriteAllText($path, $orig.Substring(0, $i) + $e.to + $orig.Substring($i + $e.from.Length))
    try { & $build 'edit' } finally { [IO.File]::WriteAllText($path, $orig) }
    & $build 'undo'
}

# -Profile replaces dev (the *-dev and *-edit scenarios) or release (the *-release ones).
$dev = if ($Profile) { @('--profile', $Profile) } else { @() }
$rel = if ($Profile) { @('--profile', $Profile) } else { @('--release') }
$devDir = Join-Path $target $(if ($Profile) { $Profile } else { 'debug' })
$relDir = Join-Path $target $(if ($Profile) { $Profile } else { 'release' })
foreach ($s in $Scenarios) {
    switch ($s) {
        'clean-dev' {
            Remove-Item -Recurse -Force $devDir -ErrorAction Ignore
            Build $s (@('build') + $dev) $devDir
        }
        'rust-edit' { Edited rust { param($w) Build "$s-$w" (@('build') + $dev) $devDir } }
        'core-edit' { Edited core { param($w) Build "$s-$w" (@('build') + $dev) $devDir } }
        'slint-edit' { Edited slint { param($w) Build "$s-$w" (@('build') + $dev) $devDir } }
        'check-edit' { Edited rust { param($w) Build "$s-$w" (@('check') + $dev) $devDir } }
        'clean-release' {
            Remove-Item -Recurse -Force $relDir -ErrorAction Ignore
            Build $s (@('build') + $rel) $relDir
        }
        'release-edit' { Edited rust { param($w) Build "$s-$w" (@('build') + $rel) $relDir } }
        default { throw "unknown scenario $s" }
    }
}
