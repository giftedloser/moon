# Measures Moon on this machine: cold start to first window, idle CPU, and a
# 32 MB Markdown file (open time, idle CPU, and the code view's per-frame
# cost while typing, from MOON_TRACE).
#   scripts\demo\moon-measure.ps1 <work-dir> [-Exe <path>]
param(
    [Parameter(Mandatory = $true)][string]$WorkDir,
    [string]$Exe = ""
)
$ErrorActionPreference = "Stop"
$repo = (Resolve-Path "$PSScriptRoot\..\..\..").Path
if (-not $Exe) { $Exe = Join-Path $repo "target\release\moon-app.exe" }
New-Item -ItemType Directory -Force $WorkDir | Out-Null
$work = (Resolve-Path $WorkDir).Path

function Fresh([string]$name, [string]$view) {
    $c = Join-Path $work "cfg-$name-$(Get-Random)"
    New-Item -ItemType Directory $c | Out-Null
    Set-Content "$c\settings.toml" "default_view = `"$view`"`nrestore_session = false`ntour_seen = true`n"
    $c
}

function TimeToWindow([string[]]$argv, [string]$cfg, [hashtable]$extra = @{}) {
    $env:MOON_CONFIG_DIR = $cfg
    foreach ($k in $extra.Keys) { Set-Item "Env:$k" $extra[$k] }
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $p = Start-Process -FilePath $Exe -ArgumentList $argv -PassThru -RedirectStandardError (Join-Path $work "stderr-$(Get-Random).txt")
    while ($sw.ElapsedMilliseconds -lt 20000) {
        $p.Refresh()
        if ($p.MainWindowHandle -ne 0) { break }
        Start-Sleep -Milliseconds 5
    }
    $ms = $sw.ElapsedMilliseconds
    foreach ($k in $extra.Keys) { Remove-Item "Env:$k" -ErrorAction SilentlyContinue }
    return @{ Proc = $p; Ms = $ms }
}

function IdleCpu($p, [int]$seconds) {
    $p.Refresh(); $a = $p.TotalProcessorTime
    Start-Sleep -Seconds $seconds
    $p.Refresh(); $b = $p.TotalProcessorTime
    return [math]::Round(($b - $a).TotalMilliseconds / ($seconds * 1000) * 100, 2)
}

$small = Join-Path $work "small.md"
Set-Content $small "# Hello`n`nA small document." -Encoding utf8

# Cold start: five runs, first window.
$starts = @()
for ($i = 0; $i -lt 5; $i++) {
    $r = TimeToWindow @($small) (Fresh "start$i" "code")
    $starts += $r.Ms
    Start-Sleep -Milliseconds 1500
    Stop-Process -Id $r.Proc.Id -Force -Confirm:$false
    Start-Sleep -Milliseconds 500
}
"cold start to window (ms): $($starts -join ', ')  median $(($starts | Sort-Object)[2])"

# Idle CPU with a document open, after it settles.
$r = TimeToWindow @($small) (Fresh "idle" "code")
Start-Sleep -Seconds 4
"idle CPU, small document, code view (% of one core over 20 s): $(IdleCpu $r.Proc 20)"
Stop-Process -Id $r.Proc.Id -Force -Confirm:$false
$r = TimeToWindow @($small) (Fresh "idle-r" "render")
Start-Sleep -Seconds 4
"idle CPU, small document, render view: $(IdleCpu $r.Proc 20)"
Stop-Process -Id $r.Proc.Id -Force -Confirm:$false

# A 32 MB Markdown file (just under the limit).
$big = Join-Path $work "big.md"
if (-not (Test-Path $big)) {
    $chunk = (1..40 | ForEach-Object { "## Section $_`n`nThe quick brown fox jumps over the lazy dog, again and again, with **bold**, *italic* and ``code`` along the way.`n`n- item one`n- item two`n" }) -join "`n"
    $sb = [System.Text.StringBuilder]::new()
    while ($sb.Length -lt 33000000) { [void]$sb.Append($chunk) }
    [IO.File]::WriteAllText($big, $sb.ToString().Substring(0, 33000000))
}
"big file: $([math]::Round((Get-Item $big).Length / 1MB, 1)) MB"
$cfg = Fresh "big" "code"
$typing = (1..40 | ForEach-Object { "type:x" }) -join ";"
$r = TimeToWindow @($big) $cfg @{ MOON_TRACE = "1"; MOON_DEMO = "wait:6000;$typing" }
"32 MB: window after $($r.Ms) ms"
Start-Sleep -Seconds 30
"32 MB idle CPU after typing (% over 15 s): $(IdleCpu $r.Proc 15)"
$mem = [math]::Round($r.Proc.WorkingSet64 / 1MB)
"32 MB working set: $mem MB"
Stop-Process -Id $r.Proc.Id -Force -Confirm:$false
Start-Sleep -Milliseconds 500
$err = Get-ChildItem $work -Filter "stderr-*.txt" | Sort-Object LastWriteTime | Select-Object -Last 1
$frames = Select-String -Path $err.FullName -Pattern '^moon-frame ([0-9.]+)' | ForEach-Object { [double]$_.Matches[0].Groups[1].Value }
if ($frames.Count -gt 0) {
    $sorted = $frames | Sort-Object
    $p50 = $sorted[[int]($sorted.Count * 0.5)]
    $p95 = $sorted[[int][math]::Min($sorted.Count - 1, $sorted.Count * 0.95)]
    "32 MB code view frames: $($frames.Count) frames, median $([math]::Round($p50,2)) ms, p95 $([math]::Round($p95,2)) ms, max $([math]::Round(($sorted | Select-Object -Last 1),2)) ms"
} else {
    "32 MB code view frames: none recorded"
}
