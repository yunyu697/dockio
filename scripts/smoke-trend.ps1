# 趋势块的真机取证：投一份六周的假台账 → 用被 ignore 的探针跑真实计算 → 清掉现场。
#
# 只在命令行跑，不启动窗口、不抢前台。它会临时占用
# %APPDATA%\com.dockio.desktop\cleanup-log.json，跑完按原样还原（原本没有就删掉）。
#
# 用法：pwsh -NoProfile -File scripts\smoke-trend.ps1

$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot
$dataDir = Join-Path $env:APPDATA "com.dockio.desktop"
$ledger = Join-Path $dataDir "cleanup-log.json"
$backup = Join-Path $env:TEMP "dockio-cleanup-log.before-trend-smoke.json"

if (-not (Test-Path $dataDir)) { New-Item -ItemType Directory -Path $dataDir | Out-Null }

$had = Test-Path $ledger
if ($had) { Copy-Item -LiteralPath $ledger -Destination $backup -Force }

$now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$mib = 1024 * 1024

function Plan-Entry([int64]$at, [string]$key, [int64]$bytes, [bool]$ok = $true, [bool]$skipped = $false, [bool]$dry = $false, [string]$note = "") {
    [ordered]@{
        at = $at; source = "plan"; plan_id = "p1"; plan_name = "夜间清理"; key = $key
        bytes = $bytes; ok = $ok; skipped = $skipped; dry_run = $dry; note = $note
    }
}

function Manual-Entry([int64]$at, [string]$key, [int64]$bytes) {
    [ordered]@{
        at = $at; source = "manual"; plan_id = ""; plan_name = ""; key = $key
        bytes = $bytes; ok = $true; skipped = $false; dry_run = $false; note = ""
    }
}

$entries = @()
# 六周，每周一次计划执行；临时文件越来越"没东西"，回收站一直很稳。
$weekly = @(
    @{ back = 35; temp = 3200 * $mib; bin = 900 * $mib; thumb = 120 * $mib },
    @{ back = 28; temp = 1800 * $mib; bin = 700 * $mib; thumb = 60 * $mib },
    @{ back = 21; temp = 90 * $mib;  bin = 650 * $mib; thumb = 0 },
    @{ back = 14; temp = 40 * $mib;  bin = 800 * $mib; thumb = 0 },
    @{ back = 7;  temp = 0;          bin = 750 * $mib; thumb = 0 },
    @{ back = 1;  temp = 0;          bin = 820 * $mib; thumb = 0 }
)
foreach ($w in $weekly) {
    $at = $now - $w.back * 86400
    $entries += Plan-Entry $at "temp_files" $w.temp
    $entries += Plan-Entry $at "recycle_bin" $w.bin
    $entries += Plan-Entry $at "thumbnail_cache" $w.thumb
    # 缩略图清了两周之后就被门槛跳过（模拟"一直清不动"）
    if ($w.back -le 14) {
        $entries += Plan-Entry ($at + 1) "thumbnail_cache" 0 $true $true $false "可回收约 0，低于门槛 1.0 GB，本轮未执行"
    }
}
# 中间一次试运行 + 一次整轮失败，都不该进趋势的成效口径。
$entries += Plan-Entry ($now - 10 * 86400) "temp_files" (5000 * $mib) $true $false $true "试运行，未删"
$entries += Plan-Entry ($now - 5 * 86400) "temp_files" 0 $false $false $false "拒绝访问"
# 两条手动清理。
$entries += Manual-Entry ($now - 3 * 86400) "recycle_bin" (1500 * $mib)
$entries += Manual-Entry ($now - 2 * 86400) "temp_files" (0)

$fixture = [ordered]@{ log = $entries }
$json = $fixture | ConvertTo-Json -Depth 6
[IO.File]::WriteAllText($ledger, $json, [Text.UTF8Encoding]::new($false))
Write-Output "投喂：$($entries.Count) 条（六周计划 + 试运行 + 失败 + 两条手动）"

# 计划也投一条，好让「按台账调整」的探针有对象。dry_run 固定 true：
# 万一期间有人启动应用，这条计划也只会测算、不会删东西。
$planFile = Join-Path $dataDir "cleanup-plans.json"
$planBackup = Join-Path $env:TEMP "dockio-cleanup-plans.before-trend-smoke.json"
$hadPlan = Test-Path $planFile
if ($hadPlan) { Copy-Item -LiteralPath $planFile -Destination $planBackup -Force }
$planFixture = [ordered]@{
    plans = [ordered]@{
        plans = @(
            [ordered]@{
                id = "p1"; name = "夜间清理"; days = @(); time = "03:30"
                actions = [ordered]@{ temp_files = $true; recycle_bin = $true; thumbnail_cache = $true; wsl_compact = $false }
                enabled = $true; last_run = $null; last_key = 0; min_bytes = 0; notify = $false; dry_run = $true
            }
        )
        history = @()
    }
}
[IO.File]::WriteAllText($planFile, ($planFixture | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false))

Push-Location (Join-Path $repo "src-tauri")
$env:CARGO_TARGET_DIR = if ($env:DOCKIO_TARGET_DIR) { $env:DOCKIO_TARGET_DIR } else { "E:\cargo-target\dockio" }
try {
    & cargo test --offline probe_real_trend -- --ignored --nocapture 2>&1 |
        Where-Object { $_ -match '^(周|动作|门槛|条目)' }
    Write-Output "--- 按台账调整 ---"
    & cargo test --offline probe_real_advice -- --ignored --nocapture 2>&1 |
        Where-Object { $_ -match '^(计划|  )' }
} finally {
    Pop-Location
}

# 还原现场：原本有就还原，原本没有就删掉——用不可逆删除，不走回收站。
if ($had) {
    Copy-Item -LiteralPath $backup -Destination $ledger -Force
    [IO.File]::Delete($backup)
    Write-Output "已还原原台账"
} else {
    if (Test-Path $ledger) { [IO.File]::Delete($ledger) }
    Write-Output "原本没有台账，已清掉投喂的现场"
}
if ($hadPlan) {
    Copy-Item -LiteralPath $planBackup -Destination $planFile -Force
    [IO.File]::Delete($planBackup)
    Write-Output "已还原原计划文件"
} else {
    if (Test-Path $planFile) { [IO.File]::Delete($planFile) }
    Write-Output "原本没有计划文件，已清掉投喂的现场"
}
