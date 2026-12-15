# Keeps Opal Studio's build output, target\, under a limit. build-exe.bat runs this after each
# release build; run it by hand after a session of building without one:
#
#     powershell -NoProfile -ExecutionPolicy Bypass -File trim-target.ps1 [-LimitGB 40]
#
# Each version bump gives the workspace's own crates new file names, and Cargo keeps every old
# set (their debug builds, test programs and incremental caches): left alone, target\ grew past
# 200 GB. Past the limit, the workspace crates' builds of every version are cleaned, the
# third-party crates' kept, so that the next build compiles only the workspace's own; still past
# it, everything is cleaned. Build output is always regenerable.
param([double]$LimitGB = 40)

$root = $PSScriptRoot
$target = Join-Path $root "target"
if (-not (Test-Path -LiteralPath $target)) {
    exit 0
}

# The size of target\, in GB.
function Measure-Target {
    $files = Get-ChildItem -LiteralPath $target -Recurse -File -Force -ErrorAction SilentlyContinue
    $sum = ($files | Measure-Object -Property Length -Sum).Sum
    if ($null -eq $sum) { return 0 }
    return [math]::Round($sum / 1GB, 1)
}

$size = Measure-Target
if ($size -le $LimitGB) {
    Write-Host "target\ is $size GB, within its limit of $LimitGB GB."
    exit 0
}
Write-Host "target\ is $size GB, past its limit of $LimitGB GB: cleaning the workspace crates' builds of every version."
Push-Location $root
try {
    $metadata = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
    $packages = $metadata.packages | ForEach-Object { "-p"; $_.name }
    # (The target named: without it, `cargo clean -p` finds nothing of a build for one.)
    foreach ($built in "dev", "release") {
        cargo clean @packages --profile $built --target x86_64-pc-windows-msvc
    }
    $size = Measure-Target
    if ($size -gt $LimitGB) {
        Write-Host "Still $size GB: cleaning everything."
        cargo clean
    }
}
finally {
    Pop-Location
}
Write-Host ("target\ is now {0} GB." -f (Measure-Target))
