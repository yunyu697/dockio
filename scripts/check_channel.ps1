# 发布后自检：通道清单里的版本必须等于当前版本，否则装了新包的客户端会报「已是最新」。
#
# 为什么需要它：`gh release create vX` 只建版本页，不碰更新通道；通道清单靠
# publish.ps1 上传。只建版本页就宣布发完，通道就停在上一个版本，客户端查更新
# 永远得到 null。2026-12-27 就是这么漏的（5.4.3~5.4.7 一直是 5.4.2 的清单）。
#
# 检查三件事：
#   1. 两个通道（stable / test）的清单里 version 与当前版本相等；
#   2. 清单里 platforms."windows-x86_64".url 指向的包能在 200 上拉到，且字节数与本地包一致；
#   3. 清单 signature 的 base64 解出来的 .sig 文本非空（发包时最容易漏的就是签名）。
#
# 用法：
#   pwsh -NoProfile -File scripts/check_channel.ps1
#   pwsh -NoProfile -File scripts/check_channel.ps1 -Exe <本地安装包路径>   # 多一条字节数比对
# 退出码：全绿 0；任一通道不达标 1。
param(
    [string]$Repo = "yunyu697/dockio",
    [string]$Exe = "",
    [string[]]$Channels = @('stable', 'test')
)

$ErrorActionPreference = "Stop"

foreach ($d in @('C:\Windows\System32', 'C:\Windows', (Join-Path $env:USERPROFILE '.cargo\bin'))) {
    if ((Test-Path -LiteralPath $d) -and ($env:PATH -notlike "*$d*")) { $env:PATH = "$d;$env:PATH" }
}

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Get-Content -Raw (Join-Path $root "src-tauri/tauri.conf.json") | ConvertFrom-Json).version
if (-not $version) { throw "check_channel: 读不到 src-tauri/tauri.conf.json 的 version" }
Write-Host "当前版本 $version"

$localBytes = -1
if ($Exe) {
    if (-not (Test-Path -LiteralPath $Exe)) { throw "本地包不存在：$Exe" }
    $localBytes = (Get-Item -LiteralPath $Exe).Length
}

$bad = @()

foreach ($ch in $Channels) {
    $base = "https://github.com/$Repo/releases/download/$ch"
    $manifestUrl = "$base/latest-$ch.json"
    Write-Host ""
    Write-Host "—— 通道 $ch"

    try {
        $m = Invoke-RestMethod -Uri $manifestUrl -TimeoutSec 30
    }
    catch {
        Write-Host "  清单拉不到：$($_.Exception.Message)"
        $bad += "$ch 清单不可读"
        continue
    }

    $mv = "$($m.version)".TrimStart("v")
    $cmp = (python scripts/version.py cmp $mv $version).Trim()
    $mark = if ($cmp -eq 'eq') { 'OK' } else { '不匹配' }
    Write-Host "  清单版本 $mv（比对：$cmp → $mark，期望 eq）"
    if ($cmp -ne 'eq') { $bad += "$ch 清单停在 $mv，应是 $version" }

    $plat = $m.platforms.'windows-x86_64'
    if (-not $plat) { Write-Host "  缺 platforms.windows-x86_64"; $bad += "$ch 清单缺平台段"; continue }

    $url = "$($plat.url)"
    Write-Host "  包地址 $url"
    # 用 GET 拉全量到 NUL 才拿得到真实字节数（-I 的 size_download 恒为 0），
    # 一个包 28 MB，国内几秒；只有字节数能对上才说明清单指向的是新包。
    $get = (curl.exe -sL -o NUL -w "%{http_code} %{size_download} %{content_type}" $url) -split ' '
    Write-Host "  GET $($get[0]) · $($get[1]) B · $($get[2])"
    if ($get[0] -ne '200') { $bad += "$ch 包地址返回 $($get[0])" }
    if ($localBytes -ge 0 -and [int64]$get[1] -ne $localBytes) { $bad += "$ch 包 $($get[1]) B 与本地 $localBytes B 不一致" }

    $sigB64 = "$($plat.signature)"
    if (-not $sigB64) { Write-Host "  signature 为空"; $bad += "$ch signature 为空" }
    else {
        try {
            $sigText = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($sigB64))
            if ($sigText.Trim().Length -lt 32) { $bad += "$ch signature 解出来不是签名文本" }
            else { Write-Host "  signature 解码后 $($sigText.Trim().Length) 字符" }
        }
        catch { $bad += "$ch signature 不是合法 base64" }
    }
}

Write-Host ""
if ($bad.Count -gt 0) {
    Write-Host "结论：不达标（$($bad.Count) 项）"
    $bad | ForEach-Object { Write-Host "  - $_" }
    exit 1
}
Write-Host "结论：通道清单与本地版本一致，安装包可下载，签名非空"
exit 0
