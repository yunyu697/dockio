# Dockio 多宽度布局取证：同一份 dist 在 5 档窗口宽度 × 7 种页面状态下各渲染一次，
# 用 mock 顶掉 Tauri 后端（只喂系统清理页要读的命令），再用 --dump-dom 把几何读回来。
#
# 判据（任一命中即 FAIL）：
#   CLIPPED  —— 固定高度装不下自己的内容（中文被压成竖排、第二行被切）
#   HARDCLIP —— 文本横向溢出且既没 ellipsis 也没 line-clamp（长路径/长规则名被硬切）
#   OUTCARD  —— 元素右缘越出自己的卡
#   OFFVIEW  —— 元素右缘越出视口
#   scrollW  —— 文档横向滚动宽度大于视口
#
# 例：
#   pwsh -NoProfile -File scripts\width-audit.ps1
#   pwsh -NoProfile -File scripts\width-audit.ps1 -Dist E:\cargo-target\dockio\tmp\vbuild -Report docs\width-audit-latest.md
[CmdletBinding()]
param(
  [string]$Dist = "",
  [string]$OutDir = "",
  [int]$Port = 8791,
  [string]$Widths = "1920x1080,1440x900,1280x860,1120x800,1024x700",
  [string]$Report = "",
  # 只跑指定的页面键（逗号分隔）；分批取证时用，避免一次跑满全量超时。
  [string]$Only = "",
  # 把本批结果落成 JSON（rows + fail），供分批跑完后合并成一份报告。
  [string]$RowsOut = "",
  [switch]$KeepArtifacts
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$repo = Split-Path -Parent $here
Write-Output ("width-audit: " + $MyInvocation.MyCommand.Path)

if ([string]::IsNullOrWhiteSpace($Dist)) { $Dist = Join-Path $repo "dist" }
if (-not (Test-Path -LiteralPath (Join-Path $Dist "index.html"))) {
  throw "找不到 dist：$Dist（先 npm run build，或用 -Dist 指到别的产物目录）"
}
if ([string]::IsNullOrWhiteSpace($OutDir)) { $OutDir = Join-Path $env:TEMP "dockio-width-audit" }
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
if (-not $chrome) { throw "找不到 Chrome，无法做真渲染取证" }

# 1. 干净的 dist 副本 + mock 注入（每次都重建，避免上一轮的注入叠加）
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

# 2. 静态服务（隐藏窗口；路径自带引号，Start-Process 会把空格拆词）
$srvArgs = '-m http.server ' + $Port + ' --bind 127.0.0.1 --directory "' + $app + '"'
$srv = Start-Process -FilePath "python" -ArgumentList $srvArgs -WindowStyle Hidden -PassThru `
  -RedirectStandardOutput (Join-Path $OutDir "server.out.txt") -RedirectStandardError (Join-Path $OutDir "server.err.txt")
Start-Sleep -Seconds 2

# 长文案变体只跑三档：超长串把每组渲染时间拉长，全档跑一遍纯属浪费
$longWidths = @("1920x1080", "1280x860", "1024x700")
$pages = @(
  @{ Key = "cleanup"; Path = "?arm=1&geom=1#/cleanup"; Widths = $null },
  @{ Key = "dashboard"; Path = "?geom=1#/"; Widths = $null },
  # CPU 两态取证（CG2 / AN3）：mock 通道 ?cpu=idle 给 0.4%，?cpu=fail 给 -1 哨兵。
  @{ Key = "dashboard-cpu-idle"; Path = "?cpu=idle&geom=1#/"; Widths = @("1440x900") },
  @{ Key = "dashboard-cpu-fail"; Path = "?cpu=fail&geom=1#/"; Widths = @("1440x900") },
  # 仪表盘常用工具条的长文案变体：只把超长名称注入工具条内部，专查六个胶囊与段标签的横向承载。
  @{ Key = "dashboard-quick-long"; Path = "?quickLong=1&geom=1#/"; Widths = $longWidths },
  @{ Key = "tools"; Path = "?geom=1#/tools"; Widths = $null },
  @{ Key = "settings"; Path = "?geom=1#/settings"; Widths = $null },
  @{ Key = "cleanup-long"; Path = "?long=1&geom=1#/cleanup"; Widths = $longWidths },
  @{ Key = "tools-long"; Path = "?long=1&geom=1#/tools"; Widths = $longWidths },
  @{ Key = "settings-long"; Path = "?long=1&geom=1#/settings"; Widths = $longWidths },
  # 规则页与两个「长字段承载页」：工具详情没有 URL 深链，靠 mock 点 data-tool 卡进入。
  @{ Key = "rules"; Path = "?geom=1#/rules"; Widths = $null },
  @{ Key = "rules-long"; Path = "?long=1&geom=1#/rules"; Widths = $longWidths },
  @{ Key = "largefiles-long"; Path = "?long=1&geom=1&view=largeFiles#/tools"; Widths = $longWidths },
  @{ Key = "network-long"; Path = "?long=1&geom=1&view=network#/tools"; Widths = $longWidths },
@{ Key = "network-ports"; Path = "?view=network&tab=ports&geom=1#/tools"; Widths = $null },
@{ Key = "network-ports-long"; Path = "?long=1&view=network&tab=ports&geom=1#/tools"; Widths = $longWidths },
  # 计划名是用户自己起的最长一段文字，只在「清理计划」详情里出现。
  @{ Key = "cleanupplan-long"; Path = "?long=1&geom=1&view=cleanupPlan#/tools"; Widths = $longWidths },
  # 运行态：进度条、剩余时间、当前项路径都在这一块，空闲态量不到。
  @{ Key = "cleanup-run"; Path = "?cleanup=1&geom=1#/cleanup"; Widths = $longWidths }
)
$rows = New-Object System.Collections.Generic.List[object]
$fail = New-Object System.Collections.Generic.List[string]
$onlyKeys = @()
if ($Only) { $onlyKeys = @($Only.Split(",") | ForEach-Object { $_.Trim() } | Where-Object { $_ }) }
$shot = 0
try {
  foreach ($size in $Widths.Split(",")) {
    $size = $size.Trim()
    if (-not $size) { continue }
    # Chrome 只认 `--window-size=W,H`：写成 1440x900 会被整个忽略，退回默认窗口
    # （实测 clientWidth 恒为 754，四档量到的其实是同一个窗口）。
    $winSize = $size -replace "x", ","
    foreach ($page in $pages) {
      if ($page.Widths -and ($page.Widths -notcontains $size)) { continue }
      if ($onlyKeys -and ($onlyKeys -notcontains $page.Key)) { continue }
      $shot += 1
      $finalBad = @()
      $finalGeom = "NO_GEOM"
      $finalSidebar = ""
      for ($attempt = 1; $attempt -le 2; $attempt++) {
        # 每次一个独立 profile：同一 profile 的第二次启动会把参数交给已运行实例，
        # --window-size 就被忽略，所有宽度都按默认窗口量（实测全变 754 宽）。
        $profile = Join-Path $OutDir ("chrome-profile-" + $shot + "-" + $attempt)
        if (Test-Path -LiteralPath $profile) { [IO.Directory]::Delete($profile, $true) }
        $dom = Join-Path $OutDir ("dom_" + $page.Key + "_" + $size + ".html")
        $url = "http://127.0.0.1:$Port/index.html" + $page.Path
        Start-Process $chrome -ArgumentList @(
          "--headless=new", "--no-sandbox", "--disable-gpu", "--user-data-dir=$profile",
          "--force-device-scale-factor=1", "--hide-scrollbars",
          "--virtual-time-budget=9000", "--window-size=$winSize", "--dump-dom", $url
        ) -WindowStyle Hidden -Wait -RedirectStandardOutput $dom -RedirectStandardError (Join-Path $OutDir "chrome.err.txt")
        # dump 失败时 dom 文件会是空/不存在：Get-Content 返回 $null，后面的
        # [regex]::Match 会抛 "Value cannot be null" 把整轮审计打断（并丢掉已经量完的行）。
        # 当一次 NO_GEOM 报出来，比整轮崩掉有用。
        $html = if (Test-Path -LiteralPath $dom) { Get-Content -LiteralPath $dom -Raw } else { $null }
        $finalBad = @()
        $finalGeom = "NO_GEOM"
        $finalSidebar = ""
        if (-not $html) {
          $finalBad = @("NO_GEOM（chrome --dump-dom 没产出，检查并发或 dist）")
        } else {
          $m = [regex]::Match($html, 'data-geom="([^"]*)"')
          if (-not $m.Success) {
            $finalBad = @("NO_GEOM（页面没渲染出几何，检查 mock 或 dist）")
          } else {
            $geom = $m.Groups[1].Value -replace "&quot;", '"' -replace "&lt;", '<' -replace "&amp;", '&'
            $finalGeom = $geom
            $bits = @{}
            foreach ($pair in $geom.Split("|")) {
              $kv = $pair.Split("=", 2)
              if ($kv.Count -eq 2) { $bits[$kv[0]] = $kv[1] }
            }
            $finalSidebar = $bits["SIDEBAR"]
            $bad = @()
            foreach ($key in @("CLIPPED", "HARDCLIP", "OUTCARD", "OFFVIEW")) {
              if ($bits.ContainsKey($key) -and $bits[$key] -ne "none") { $bad += "$key=$($bits[$key])" }
            }
            # 自证位：视图没点开 / 长字段没进 DOM 时，布局再「干净」也是没测到，必须算 FAIL。
            if ($bits.ContainsKey("VIEW") -and $bits["VIEW"] -match "/miss$") {
              $bad += "VIEW=$($bits['VIEW'])（工具详情没点开，这一组等于没测）"
            }
            if ($bits.ContainsKey("LONG") -and $bits["LONG"] -eq "miss") {
              $bad += "LONG=miss（长字段没进 DOM，注入没生效）"
            }
            if ($bits.ContainsKey("TAB") -and $bits["TAB"] -match "/miss$") {
              $bad += "TAB=$($bits['TAB'])（页内页签没点开，量到的是别的页签）"
            }
            if ($bits.ContainsKey("W") -and $bits.ContainsKey("scrollW") -and [int]$bits["scrollW"] -gt [int]$bits["W"]) {
              $bad += "scrollW=$($bits['scrollW'])>W=$($bits['W'])"
            }
            # 账卡下沿超过可视高＝最小窗口里得滚动才看全五项：账卡要么瘦下来、要么换个列。
            # 只在「审计 chrome 真给了请求的可视高」时判定：--dump-dom 那条路拿到的窗口
            # 比请求小一圈（1024×700 实测 clientHeight 只有 544、宽 998），拿它算切边
            # 会把每一档都判红，量到的是 chrome 的窗口边框不是界面。视口对不上就只记读数。
            if ($bits.ContainsKey("LEDGERFIT")) {
              $lf = $bits["LEDGERFIT"].Split("/")
              $wantH = [int](($size -split "x")[1])
              if ($lf.Count -eq 2) {
                if ([int]$lf[1] -eq $wantH) {
                  if ([int]$lf[0] -gt [int]$lf[1]) {
                    $bad += "LEDGERFIT=$($bits['LEDGERFIT'])（账卡下沿超出可视高 $([int]$lf[0] - [int]$lf[1]) px）"
                  }
                } else {
                  # 读数留在几何列（LEDGERFIT=…），不计 FAIL。
                }
              }
            }
            $finalBad = $bad
          }
        }
        # 「这一次没测到」（空 dump / 自证位 miss）重试一次再判 FAIL：
        # 实测 1024 档偶发 LONG=miss，单独重跑即 PASS——不放宽判据，只排除偶发抖动。
        # 布局类判据（CLIPPED 等）是确定性结果，不重试：既省钱也不掩盖真缺陷。
        $retryable = ($finalBad.Count -gt 0) -and (($finalBad -join "; ") -match "NO_GEOM|miss")
        if ($retryable -and $attempt -lt 2) { continue }
        break
      }
      $verdict = if ($finalBad.Count -eq 0) { "PASS" } else { "FAIL" }
      $rows.Add([pscustomobject]@{
          Size    = $size
          Page    = $page.Key
          Sidebar = $finalSidebar
          Geom    = $finalGeom
          Verdict = $verdict
        })
      if ($verdict -eq "FAIL") { $fail.Add("$size/$($page.Key): " + ($finalBad -join "; ")) }
    }
  }
}
finally {
  if ($srv -and -not $srv.HasExited) { Stop-Process -Id $srv.Id -Force -ErrorAction SilentlyContinue }
}

$lines = New-Object System.Collections.Generic.List[string]
$lines.Add("# Dockio 多宽度布局取证")
$lines.Add("")
$lines.Add("产物：$Dist")
$lines.Add("")
$lines.Add("| 窗口 | 页面 | 侧栏 | 结论 | 几何 |")
$lines.Add("| --- | --- | --- | --- | --- |")
foreach ($row in $rows) {
  $lines.Add("| $($row.Size) | $($row.Page) | $($row.Sidebar) | $($row.Verdict) | $($row.Geom) |")
}
$lines.Add("")
if ($fail.Count -eq 0) {
  $lines.Add("结论：$($rows.Count) 组全部 PASS。")
} else {
  $lines.Add("结论：$($fail.Count) 组 FAIL。")
  foreach ($f in $fail) { $lines.Add("- $f") }
}
$text = $lines -join "`n"
Write-Output $text
if ($RowsOut) {
  $rowsPath = if ([IO.Path]::IsPathRooted($RowsOut)) { $RowsOut } else { Join-Path $repo $RowsOut }
  $rowsDir = Split-Path -Parent $rowsPath
  if ($rowsDir -and -not (Test-Path -LiteralPath $rowsDir)) { New-Item -ItemType Directory -Path $rowsDir -Force | Out-Null }
  # 用 -InputObject 而不是管道：管道会把 List 逐元素摊开，序列化出来的结构不是「一批结果」。
  $payloadObj = [ordered]@{ dist = $Dist; rows = $rows.ToArray(); fail = $fail.ToArray() }
  $payload = ConvertTo-Json -InputObject $payloadObj -Depth 6
  [IO.File]::WriteAllText($rowsPath, $payload, (New-Object Text.UTF8Encoding($false)))
  Write-Output ("rows: " + $rowsPath)
}
if ($Report) {
  $reportPath = if ([IO.Path]::IsPathRooted($Report)) { $Report } else { Join-Path $repo $Report }
  $reportDir = Split-Path -Parent $reportPath
  if ($reportDir -and -not (Test-Path -LiteralPath $reportDir)) { New-Item -ItemType Directory -Path $reportDir -Force | Out-Null }
  [IO.File]::WriteAllText($reportPath, $text + "`n", (New-Object Text.UTF8Encoding($false)))
  Write-Output ("report: " + $reportPath)
}

if (-not $KeepArtifacts) {
  if (Test-Path -LiteralPath $app) { [IO.Directory]::Delete($app, $true) }
  Get-ChildItem -LiteralPath $OutDir -Directory -Filter "chrome-profile*" -ErrorAction SilentlyContinue |
    ForEach-Object { [IO.Directory]::Delete($_.FullName, $true) }
  Get-ChildItem -LiteralPath $OutDir -Filter "dom_*.html" -ErrorAction SilentlyContinue | ForEach-Object { [IO.File]::Delete($_.FullName) }
}

if ($fail.Count -gt 0) {
  Write-Output ("WIDTH_AUDIT=FAIL (" + $fail.Count + " 组)")
  exit 1
}
Write-Output ("WIDTH_AUDIT=PASS (" + $rows.Count + " 组)")
exit 0
