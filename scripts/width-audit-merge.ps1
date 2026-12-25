# 把分批评出来的 rows-*.json 合并成一份取证报告。
#
# 为什么要分批：一组 5–12 秒，一次跑满四十多组会超时被掐断，
# 掐断那次的结果看起来「跑完了」其实只跑了一半（实测只到 28 组）。
#
# 例：
#   pwsh -NoProfile -File scripts\width-audit-merge.ps1 -Rows out\rows-1.json,out\rows-2a.json -Report docs\width-audit-latest.md
[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)][string]$Rows,
  [string]$Report = "docs\width-audit-latest.md",
  [string]$Dist = ""
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$repo = Split-Path -Parent $here

# 用数组累加而不是泛型 List：这一步只处理几十条，稳比快重要。
$allRows = @()
$allFails = @()
$files = $Rows.Split(",") | ForEach-Object { $_.Trim() } | Where-Object { $_ }
foreach ($one in $files) {
  $full = if ([IO.Path]::IsPathRooted($one)) { $one } else { Join-Path $repo $one }
  if (-not (Test-Path -LiteralPath $full)) { throw "缺结果文件：$full" }
  $obj = Get-Content -LiteralPath $full -Raw | ConvertFrom-Json
  if (-not $Dist -and $obj.dist) { $Dist = $obj.dist }
  $allRows += @($obj.rows | Where-Object { $_ })
  $allFails += @($obj.fail | Where-Object { $_ })
}

if ($allRows.Count -eq 0) { throw "合并结果为空：$Rows" }

# 同组重复（同一页同一档跑了两遍）只留一份，并且 FAIL 优先——
# 报告里出现「同组一条 PASS 一条 FAIL」比只有 FAIL 更难判读。
$keyed = @{}
$order = @()
foreach ($r in $allRows) {
  $k = "$($r.Size)|$($r.Page)"
  if ($keyed.ContainsKey($k)) {
    if ($keyed[$k].Verdict -eq "PASS" -and $r.Verdict -eq "FAIL") { $keyed[$k] = $r }
    continue
  }
  $keyed[$k] = $r
  $order += $k
}

$out = @()
$out += "# Dockio 多宽度布局取证"
$out += ""
if ($Dist) { $out += ("产物：" + $Dist); $out += "" }
$out += "| 窗口 | 页面 | 侧栏 | 结论 | 几何 |"
$out += "| --- | --- | --- | --- | --- |"
foreach ($k in $order) {
  $row = $keyed[$k]
  $out += "| $($row.Size) | $($row.Page) | $($row.Sidebar) | $($row.Verdict) | $($row.Geom) |"
}
$out += ""
if ($allFails.Count -eq 0) {
  $out += "结论：$($order.Count) 组全部 PASS。"
} else {
  $out += "结论：$($allFails.Count) 组 FAIL。"
  foreach ($f in $allFails) { $out += "- $f" }
}
$text = $out -join "`n"
Write-Output $text

$reportPath = if ([IO.Path]::IsPathRooted($Report)) { $Report } else { Join-Path $repo $Report }
$dir = Split-Path -Parent $reportPath
if ($dir -and -not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
[IO.File]::WriteAllText($reportPath, $text + "`n", (New-Object Text.UTF8Encoding($false)))
Write-Output ("report: " + $reportPath)

if ($allFails.Count -gt 0) { exit 1 }
exit 0
