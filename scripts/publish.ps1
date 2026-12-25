# 把一个已构建的安装包发到它版本对应的更新通道。
#
# 通道由版本号决定（python scripts/version.py channel），不手工指定：
#   1.0.8-Alpha8 -> alpha    1.0.8-Beta1 -> beta
#   1.0.8-RC1    -> rc       1.0.8      -> stable
#
# 每条通道是一个固定 tag 的 GitHub Release，资产滚动覆盖：
#   latest-<channel>.json   清单（客户端只读这一个文件）
#   Dockio_<ver>_x64-setup.exe
#   Dockio_<ver>_x64-setup.exe.sig
# 旧的安装包资产会被删掉，只留当前版本，避免 release 无限膨胀。
#
# 用法：
#   powershell -File scripts/publish.ps1              # 发当前版本
#   powershell -File scripts/publish.ps1 -DryRun      # 只打印清单，不碰远端
#   powershell -File scripts/publish.ps1 -Notes "..." # 覆盖发行说明
param(
    [string]$Version = "",
    [string]$Exe = "",
    [string]$Notes = "",
    [string]$Repo = "yunyu697/dockio",
    [switch]$DryRun
)

$ErrorActionPreference = "Stop"

# 被 Agent 拉起的 shell 的 PATH 可能只有 sandbox runtime（没有 gh / git），
# 那样发布会在第 97 行才炸，前面已经改过本地清单文件，属于半途而废。
# 发布前先把外部命令补齐，缺就直接退出。
foreach ($d in @('C:\Windows\System32','C:\Windows','C:\Program Files\GitHub CLI','C:\Program Files\Git\cmd', (Join-Path $env:USERPROFILE '.cargo\bin'))) {
    if ((Test-Path -LiteralPath $d) -and ($env:PATH -notlike "*$d*")) { $env:PATH = "$d;$env:PATH" }
}
foreach ($cmdName in 'gh','git') {
    if (-not (Get-Command $cmdName -ErrorAction SilentlyContinue)) { throw "publish: 缺外部命令 $cmdName（PATH 不完整），未做任何远端改动" }
}

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# ---- 1. 版本与通道 ----
if (-not $Version) {
    $conf = Get-Content -Raw (Join-Path $root "src-tauri/tauri.conf.json") | ConvertFrom-Json
    $Version = $conf.version
}
$Version = $Version.TrimStart("v")
$channel = (python scripts/version.py channel $Version).Trim()
if ($LASTEXITCODE -ne 0) { throw "版本号不合规：$Version" }
Write-Host "版本 $Version → 通道 $channel"

# ---- 2. 找安装包与签名 ----
if (-not $Exe) {
    $target = $env:CARGO_TARGET_DIR
    if (-not $target) { $target = Join-Path $root "src-tauri/target" }
    $candidates = Get-ChildItem -Path $target -Recurse -Filter "Dockio_${Version}_x64-setup.exe" -ErrorAction SilentlyContinue
    if (-not $candidates) { throw "没找到 Dockio_${Version}_x64-setup.exe（先在根目录跑 npm run build）" }
    $Exe = ($candidates | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
}
if (-not (Test-Path -LiteralPath $Exe)) { throw "安装包不存在：$Exe" }

$sigPath = "$Exe.sig"
if (-not (Test-Path -LiteralPath $sigPath)) {
    throw "缺签名文件 $sigPath。构建时要带 TAURI_SIGNING_PRIVATE_KEY，且 tauri.conf.json 里 createUpdaterArtifacts 必须为 true。"
}

$exeName = Split-Path -Leaf $Exe
$sig = (Get-Content -Raw $sigPath).Trim()
$assetUrl = "https://github.com/$Repo/releases/download/$channel/$exeName"

# ---- 3. 发行说明 ----
if (-not $Notes) {
    $notesFile = Join-Path $root "docs/release-notes/$Version.md"
    if (Test-Path -LiteralPath $notesFile) {
        $Notes = (Get-Content -Raw $notesFile).Trim()
    } else {
        $Notes = "Dockio v$Version"
    }
}

# ---- 4. 清单 ----
$manifest = [ordered]@{
    version   = $Version
    notes     = $Notes
    pub_date  = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
    platforms = [ordered]@{
        "windows-x86_64" = [ordered]@{
            signature = $sig
            url       = $assetUrl
        }
    }
}
$manifestName = "latest-$channel.json"
$outDir = Join-Path $env:TEMP "dockio-channel-$channel"
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$manifestPath = Join-Path $outDir $manifestName
$manifest | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $manifestPath -Encoding utf8

Write-Host "清单：$manifestPath"
Get-Content -Raw $manifestPath

if ($DryRun) {
    Write-Host "`n-DryRun：未推送任何资产。"
    return
}

# ---- 5. 通道 Release 与资产 ----
$prev = $ErrorActionPreference
$ErrorActionPreference = "Continue"
gh release view $channel --repo $Repo *> $null
$exists = ($LASTEXITCODE -eq 0)
$ErrorActionPreference = $prev

if (-not $exists) {
    $flags = @("--repo", $Repo, "--title", "Dockio 更新通道 / $channel", "--notes", "滚动更新的 $channel 通道，客户端只读 latest-$channel.json。")
    if ($channel -ne "stable") { $flags += "--prerelease" }
    gh release create $channel @flags
    if ($LASTEXITCODE -ne 0) { throw "创建通道 release 失败：$channel" }
}

# 清掉旧安装包，只留当前版本；清单直接覆盖。
$assets = gh release view $channel --repo $Repo --json assets --jq '.assets[].name'
foreach ($name in $assets) {
    $keep = ($name -eq $exeName) -or ($name -eq "$exeName.sig") -or ($name -eq $manifestName)
    if (-not $keep) {
        Write-Host "删除旧资产：$name"
        gh release delete-asset $channel $name --repo $Repo --yes | Out-Null
    }
}

gh release upload $channel $Exe "$sigPath" $manifestPath --repo $Repo --clobber
if ($LASTEXITCODE -ne 0) { throw "上传资产失败" }

Write-Host "`n已发布：$channel 通道 v$Version"
Write-Host "清单地址：https://github.com/$Repo/releases/download/$channel/$manifestName"

# ---- 6. 把最新发布镜像到 test ----
# 客户端只有"测试版 / 正式版"两个开关：测试版读 test，正式版读 stable。
# 测试版的定义是"最近一次发布"，不是"最近一次预发布"——正式版发出去之后，
# 测试版必须跟着走到同一个版本，否则测试版用户永远停在上一个预发布上，
# 明明有更新的正式版却提示"已是最新"。
#
# 但也不能无条件覆盖：补发、重发历史版本时旧号会把测试版用户推回去。
# 所以只在新版本严格大于 test 现存清单时才写。比大小用 version.py cmp，
# 与更新器的排序口径同一份（含 Alpha < Beta < RC < Final、计数比较）。
$current = ""
try {
    $probe = Invoke-RestMethod -Uri "https://github.com/$Repo/releases/download/test/latest-test.json?cb=$([guid]::NewGuid())" -MaximumRedirection 5 -TimeoutSec 60
    $current = "$($probe.version)".Trim()
} catch {
    $current = ""
}

$mirror = $true
if ($current) {
    $rel = (python scripts/version.py cmp $Version $current).Trim()
    if ($LASTEXITCODE -ne 0) { throw "版本比较失败：$Version vs $current" }
    if ($rel -ne "gt") {
        $mirror = $false
        Write-Host "test 现存 $current 不比 $Version 旧（$rel），不覆盖：补发历史版本不应把测试版推回去"
    }
}

if ($mirror) {
    $testManifest = Join-Path $outDir "latest-test.json"
    Copy-Item -LiteralPath $manifestPath -Destination $testManifest -Force

    $prev = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    gh release view test --repo $Repo *> $null
    $testExists = ($LASTEXITCODE -eq 0)
    $ErrorActionPreference = $prev

    if (-not $testExists) {
        gh release create test --repo $Repo --prerelease `
            --title "Dockio 更新通道 / 测试版" `
            --notes "测试版清单镜像：每次发布都覆盖它，客户端只读 latest-test.json。"
        if ($LASTEXITCODE -ne 0) { throw "创建 test 通道失败" }
    }

    # test 只留一份清单，不重复托管安装包。
    $testAssets = gh release view test --repo $Repo --json assets --jq '.assets[].name'
    foreach ($name in $testAssets) {
        if ($name -ne "latest-test.json") {
            Write-Host "清理 test 多余资产：$name"
            gh release delete-asset test $name --repo $Repo --yes | Out-Null
        }
    }
    gh release upload test $testManifest --repo $Repo --clobber
    if ($LASTEXITCODE -ne 0) { throw "镜像到 test 通道失败" }
    Write-Host "已镜像到 test 通道（测试版客户端读这份，现为 $Version）"
    Write-Host "测试版清单地址：https://github.com/$Repo/releases/download/test/latest-test.json"
}
