# Takes screenshots of the real Moon on Windows, in a tidy demo folder of
# made-up documents:
#   scripts\demo\moon-screenshots.ps1 <work-dir> [-Exe <path>]
# Writes apps\moon\assets\screenshots\*.png. Needs a build (cargo build --release -p moon).
#
# Moon's own window is captured, not the screen (see capture.ps1).
param(
    [Parameter(Mandatory = $true)][string]$WorkDir,
    [string]$Exe = ""
)
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\..\..\..\scripts\capture.ps1"
$repo = (Resolve-Path "$PSScriptRoot\..\..\..").Path
if (-not $Exe) { $Exe = Join-Path $repo "target\release\moon-app.exe" }
if (-not (Test-Path $Exe)) { throw "no build at $Exe" }
$outDir = Join-Path $repo "apps\moon\assets\screenshots"
New-Item -ItemType Directory -Force $WorkDir, $outDir | Out-Null
$work = (Resolve-Path $WorkDir).Path
$docs = Join-Path $work "documents"
New-Item -ItemType Directory -Force "$docs\site\css", "$docs\site\img" | Out-Null

Set-Content "$docs\launch-plan.md" -Encoding utf8 @'
---
title: Launch plan
owner: Platform team
---

# Launch plan

The new **edge fan-out** ships in three waves. Each wave waits for the one before it to hold its error budget for a full day.

## Waves

- [x] Canary: 2% of traffic, one region
- [x] Wave one: every region, 20%
- [ ] Wave two: everyone
- [ ] Retire the old relay

> Roll back first, ask questions after. Nobody is ever blamed for a rollback.

## Health checks

```js
const healthy = (node) =>
  node.p95 < 120 && node.errors / node.requests < 0.001;
```

| Region | p95 | Errors |
|---|--:|--:|
| us-east | 41 ms | 0.02% |
| eu-west | 44 ms | 0.01% |
| ap-south | 58 ms | 0.04% |

## Open questions

1. Do we keep the old relay warm for a week?
2. Who owns the dashboards after launch?
'@

Set-Content "$docs\field-notes.txt" -Encoding utf8 @'
Field notes, Tuesday

The cold front came through before dawn. By nine the sky had gone that hard
blue you only get after rain, and every ridge line stood out like it had been
cut with a knife.

Counted forty-one geese on the reservoir. Two herons. One very offended
kingfisher.

To do:
- send the survey photos to Ana
- reorder the lens caps
- call about the tyre
'@

Set-Content "$docs\site\css\style.css" -Encoding utf8 "body{font-family:Georgia,serif;margin:0;background:#f6f1e7;color:#2a2118}main{max-width:640px;margin:56px auto;padding:0 28px}h1{font-size:46px;margin:6px 0 10px;letter-spacing:-.5px}.pill{display:inline-block;padding:4px 11px;border-radius:99px;background:#d9652a;color:#fff;font:600 12px system-ui}p{font-size:18px;line-height:1.6}img{width:100%;border-radius:14px;margin-top:18px}#clock{margin-top:22px;padding:14px 16px;border-radius:12px;background:#fff;box-shadow:0 2px 12px #0001;font:14px ui-monospace,Consolas,monospace}"
Add-Type -AssemblyName System.Drawing
$bmp = New-Object System.Drawing.Bitmap 640, 220
$g = [System.Drawing.Graphics]::FromImage($bmp)
$br = New-Object System.Drawing.Drawing2D.LinearGradientBrush((New-Object System.Drawing.Point 0, 0), (New-Object System.Drawing.Point 640, 220), [System.Drawing.Color]::FromArgb(217, 101, 42), [System.Drawing.Color]::FromArgb(47, 111, 158))
$g.FillRectangle($br, 0, 0, 640, 220); $g.Dispose()
$bmp.Save("$docs\site\img\banner.png", [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
Set-Content "$docs\site\index.html" -Encoding utf8 @'
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Harbour lights</title>
  <link rel="stylesheet" href="css/style.css">
</head>
<body>
  <main>
    <span class="pill">Spring programme</span>
    <h1>Harbour lights</h1>
    <p>Six evenings of music on the old ferry pier. Bring a coat; the wind comes off the water after sunset.</p>
    <img src="img/banner.png" alt="">
    <div id="clock">Doors open in …</div>
  </main>
  <script>
    const t = new Date(); t.setHours(19, 30, 0, 0);
    const m = Math.max(0, Math.round((t - new Date()) / 60000));
    document.getElementById('clock').textContent = 'Doors open at 19:30 · ' + (m > 0 ? m + ' minutes from now' : 'now');
  </script>
</body>
</html>
'@

function Shot([string]$Name, [string]$Theme, [string]$View, [string]$Demo, [string[]]$Files, [int]$Wait = 7, [bool]$Sidebar = $false, [bool]$Outline = $false) {
    $config = Join-Path $work "config-$Name"
    New-Item -ItemType Directory -Force $config | Out-Null
    Set-Content "$config\settings.toml" @"
theme = "$Theme"
default_view = "$View"
sidebar_open = $(if ($Sidebar) { 'true' } else { 'false' })
outline_open = $(if ($Outline) { 'true' } else { 'false' })
restore_session = false
tour_seen = true
spell_check = false
"@
    $env:MOON_CONFIG_DIR = $config
    $env:MOON_WINDOW_SIZE = "1440x900"
    $env:MOON_DEMO = $Demo
    $proc = Start-Process -FilePath $Exe -ArgumentList $Files -PassThru
    try {
        Start-Sleep -Seconds $Wait
        Save-AppWindow $proc (Join-Path $outDir "$Name.png")
    } finally {
        Stop-Process -Id $proc.Id -Force -Confirm:$false -ErrorAction SilentlyContinue
        Remove-Item Env:MOON_CONFIG_DIR, Env:MOON_WINDOW_SIZE, Env:MOON_DEMO -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 600
    }
}

$md = "$docs\launch-plan.md"
Shot "markdown-split" "Moon" "split" "" @($md) 7 $false $false
Shot "markdown-render" "Moon" "render" "" @($md, $docs) 8 $true $true
Shot "markdown-code-light" "Moon Light" "code" "" @($md) 7
Shot "html-split" "Moon" "split" "" @("$docs\site\index.html") 8
Shot "text-reading" "Moon Light" "render" "render" @("$docs\field-notes.txt") 8
