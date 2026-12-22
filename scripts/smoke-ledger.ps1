# 台账真机取证：投一条「只测算」的计划，让调度补跑一次，看 cleanup-log.json 是否落账。
$ErrorActionPreference = "Stop"
$appDir = Join-Path $env:APPDATA "com.dockio.desktop"
$logPath = Join-Path $appDir "cleanup-log.json"
$planPath = Join-Path $appDir "cleanup-plans.json"
$backupLog = "$logPath.bak-before-alpha8-smoke"
$backupPlan = "$planPath.bak-before-alpha8-smoke"

if (Test-Path $logPath) { Copy-Item $logPath $backupLog -Force }
if (Test-Path $planPath) { Copy-Item $planPath $backupPlan -Force }

# 计划时刻取「两分钟前」，让补跑窗口（180 分钟）命中
$now = Get-Date
$at = $now.AddMinutes(-2)
$hh = "{0:D2}" -f $at.Hour
$mm = "{0:D2}" -f $at.Minute
$dow = @("sun", "mon", "tue", "wed", "thu", "fri", "sat")[[int]$at.DayOfWeek]

$plan = [ordered]@{
    plans = [ordered]@{
        plans = @(
            [ordered]@{
                id        = "smoke-ledger"
                name      = "台账烟测"
                days      = @($dow)
                time      = "$hh`:$mm"
                actions   = [ordered]@{ temp_files = $true; recycle_bin = $false; thumbnail_cache = $false; wsl_compact = $false }
                enabled   = $true
                last_run  = $null
                last_key  = 0
                min_bytes = 0
                notify    = $false
                dry_run   = $true
            }
        )
        history = @()
    }
}
[IO.File]::WriteAllText($planPath, ($plan | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false))
if (Test-Path $logPath) { [IO.File]::Delete($logPath) }

$exe = if ($env:DOCKIO_TARGET_DIR) { Join-Path $env:DOCKIO_TARGET_DIR "release\dockio.exe" } else { "E:\cargo-target\dockio\release\dockio.exe" }
$p = Start-Process -FilePath $exe -ArgumentList "--autostart" -PassThru -WindowStyle Hidden
Start-Sleep -Seconds 45
Get-Process -Id $p.Id -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 2

if (-not (Test-Path $logPath)) { "台账未生成"; exit 1 }
$raw = [IO.File]::ReadAllText($logPath)
$obj = $raw | ConvertFrom-Json
$entries = $obj.log
"台账条目数: " + $entries.Count
$entries | Select-Object -First 5 | ForEach-Object {
    "  at={0} source={1} key={2} bytes={3} ok={4} dry={5} note={6}" -f $_.at, $_.source, $_.key, $_.bytes, $_.ok, $_.dry_run, $_.note
}
$planEntries = @($entries | Where-Object { $_.source -eq "plan" })
"来自计划的条目: " + $planEntries.Count
"全部为试运行: " + (@($planEntries | Where-Object { -not $_.dry_run }).Count -eq 0)
