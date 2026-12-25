# 界面渲染截图：同一份 dist 在给定窗口尺寸下拍 PNG。
#
# 为什么单独成文件：宽度审计只 dump DOM 读几何，判不出「挤不挤」「层级乱不乱」；
# 机侧截图（machine-shot.ps1）要真窗口、要占前台。两者之间缺一层——
# 用同一份 mock 数据、真 Chrome 渲染，批量出图，不碰前台。
#
# 用法（在任意目录）：
#   pwsh -NoProfile -File <repo>\scripts\ui-shot.ps1
#   pwsh -NoProfile -File <repo>\scripts\ui-shot.ps1 -Size "1280x860" -Shots "tools=?geom=1#/tools","net=?long=1&geom=1&view=network#/tools"
#   pwsh -NoProfile -File <repo>\scripts\ui-shot.ps1 -Dist <dir> -OutDir <dir> -Keep
#
# 产出：$OutDir\<name>.png（每个 shot 一张），尺寸 = -Size。
[CmdletBinding()]
param(
  [string]$Dist = "",
  [string]$OutDir = "",
  [int]$Port = 8793,
  [string]$Size = "1280x860",
  # name=path 形式；路径里的 & 必须整体加引号传进来，例如 "net=?view=network#/tools"
  [string[]]$Shots = @(
    "tools=?geom=1#/tools",
    "network=?long=1&geom=1&view=network#/tools",
    "settings=?geom=1#/settings"
  ),
  [switch]$Keep
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$repo = Split-Path -Parent $here
Write-Output ("ui-shot: " + $MyInvocation.MyCommand.Path)

if ([string]::IsNullOrWhiteSpace($Dist)) { $Dist = Join-Path $repo "dist" }
if (-not (Test-Path -LiteralPath (Join-Path $Dist "index.html"))) {
  throw "找不到 dist：$Dist（先 npm run build）"
}
if ([string]::IsNullOrWhiteSpace($OutDir)) { $OutDir = Join-Path $env:TEMP "dockio-ui-shot" }
$app = Join-Path $OutDir "app"
$mock = Join-Path $here "width-audit\mock.js"
if (-not (Test-Path -LiteralPath $mock)) { throw "缺 mock：$mock" }

# robocopy 住在 System32。后台 Start-Process 或精简 PATH 的宿主里它不在 PATH 上，
# 报的是「'robocopy' is not recognized」，看起来像脚本坏了。自己补，不指望调用方。
if (-not (($env:PATH -split ';') -match '\\Windows\\System32\\?$')) {
  $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot;" + $env:PATH
}

$chromeCandidates = @(
  "C:\Program Files\Google\Chrome\Application\chrome.exe",
  "C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
  "$env:LOCALAPPDATA\Google\Chrome\Application\chrome.exe"
)
$chrome = $chromeCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (-not $chrome) { throw "找不到 Chrome" }

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
if (Test-Path -LiteralPath $app) { [IO.Directory]::Delete($app, $true) }
New-Item -ItemType Directory -Path $app -Force | Out-Null
$null = & robocopy $Dist $app /E /NFL /NDL /NJH /NJS /NP
Copy-Item -LiteralPath $mock -Destination (Join-Path $app "mock.js") -Force
$indexPath = Join-Path $app "index.html"
$index = Get-Content -LiteralPath $indexPath -Raw
if ($index -notmatch "mock\.js") {
  $index = $index -replace '<script type="module"', '<script src="./mock.js"></script><script type="module"'
  [IO.File]::WriteAllText($indexPath, $index, (New-Object Text.UTF8Encoding($false)))
}

$srvArgs = '-m http.server ' + $Port + ' --bind 127.0.0.1 --directory "' + $app + '"'
$srv = Start-Process -FilePath "python" -ArgumentList $srvArgs -WindowStyle Hidden -PassThru `
  -RedirectStandardOutput (Join-Path $OutDir "server.out.txt") -RedirectStandardError (Join-Path $OutDir "server.err.txt")
Start-Sleep -Seconds 2

$winSize = $Size -replace "x", ","
$n = 0
try {
  foreach ($spec in $Shots) {
    $eq = $spec.IndexOf("=")
    if ($eq -lt 1) { throw "shot 写法是 name=path：$spec" }
    $name = $spec.Substring(0, $eq).Trim('"', "'")
    $path = $spec.Substring($eq + 1).Trim('"', "'")
    $n += 1
    $png = Join-Path $OutDir ($name + ".png")
    [IO.File]::Delete($png)
    # 每次独立 profile：同一 profile 的第二次启动会把参数交给已运行实例，
    # --window-size 被忽略，所有图都按默认窗口拍。
    $profile = Join-Path $OutDir ("chrome-shot-" + $n)
    if (Test-Path -LiteralPath $profile) { [IO.Directory]::Delete($profile, $true) }
    $url = "http://127.0.0.1:$Port/index.html" + $path
    Start-Process $chrome -ArgumentList @(
      "--headless=new", "--no-sandbox", "--disable-gpu", "--user-data-dir=$profile",
      "--force-device-scale-factor=1", "--hide-scrollbars",
      "--virtual-time-budget=9000", "--window-size=$winSize",
      "--screenshot=$png", $url
    ) -WindowStyle Hidden -Wait -RedirectStandardOutput (Join-Path $OutDir "chrome.out.txt") -RedirectStandardError (Join-Path $OutDir "chrome.err.txt")
    if (Test-Path -LiteralPath $png) {
      Write-Output ("shot {0}: {1} B  {2}" -f $name, (Get-Item -LiteralPath $png).Length, $url)
    } else {
      Write-Output ("shot {0}: 没出图  {1}" -f $name, $url)
    }
  }
}
finally {
  if ($srv -and -not $srv.HasExited) { Stop-Process -Id $srv.Id -Force -ErrorAction SilentlyContinue }
}

if (-not $Keep) {
  if (Test-Path -LiteralPath $app) { [IO.Directory]::Delete($app, $true) }
  Get-ChildItem -LiteralPath $OutDir -Directory -Filter "chrome-shot*" -ErrorAction SilentlyContinue |
    ForEach-Object { [IO.Directory]::Delete($_.FullName, $true) }
}
exit 0
