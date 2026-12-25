#requires -Version 7.0
<#
  Dockio 出包链：cargo test → npm run gate → npm run build，全程后台、写哨兵。

  为什么单独成文件而不是每轮往 tmp 里写一份 run-XXX.ps1：
  那些一次性的 run 脚本会跟着「每轮清 tmp」一起被删掉，下一轮照着旧路径启动，
  PowerShell 只回一句 "not recognized as the name of a script file"，白等一轮。
  放仓库里就不会被清。

  用法（在任意目录）：
    pwsh -NoProfile -File <repo>\scripts\build-chain.ps1
    pwsh -NoProfile -File <repo>\scripts\build-chain.ps1 -SkipTest
    pwsh -NoProfile -File <repo>\scripts\build-chain.ps1 -TmpDir E:\cargo-target\dockio\tmp

  读数：$TmpDir\sentinel.txt（TEST_EXIT / GATE_EXIT / BUILD_EXIT / ALL_ELAPSED）
        $TmpDir\test.log、gate.log、build.log
#>
[CmdletBinding()]
param(
  [string]$TmpDir = 'E:\cargo-target\dockio\tmp',
  [string]$TargetDir = 'E:\cargo-target\dockio',
  [string]$SigningKey = 'D:\dockio-keys\dockio-updater.key',
  [switch]$SkipTest,
  [switch]$SkipGate
)

$ErrorActionPreference = 'Continue'
$repo = Split-Path -Parent $PSScriptRoot
$sentinel = Join-Path $TmpDir 'sentinel.txt'
Write-Output "build-chain: $PSCommandPath"
Write-Output "repo: $repo"
Write-Output "tmp : $TmpDir"

if (-not (Test-Path -LiteralPath $TmpDir)) { New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null }
if (Test-Path -LiteralPath $sentinel) { [IO.File]::Delete($sentinel) }

Set-Location $repo
Remove-Item Env:CI -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = $TargetDir
if (Test-Path -LiteralPath $SigningKey) {
  $env:TAURI_SIGNING_PRIVATE_KEY = [IO.File]::ReadAllText($SigningKey)
  $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ''
} else {
  Write-Output "warning: 签名私钥不存在（$SigningKey），出包会没有 .sig"
}

$sw = [Diagnostics.Stopwatch]::StartNew()
$lines = @()

if ($SkipTest) {
  $lines += 'TEST_EXIT=skipped'
} else {
  Push-Location (Join-Path $repo 'src-tauri')
  cargo test --offline *> (Join-Path $TmpDir 'test.log')
  $lines += "TEST_EXIT=$LASTEXITCODE"
  Pop-Location
}
[IO.File]::WriteAllLines($sentinel, $lines)

if ($SkipGate) {
  $lines += 'GATE_EXIT=skipped'
} else {
  Set-Location $repo
  npm run gate *> (Join-Path $TmpDir 'gate.log')
  $lines += "GATE_EXIT=$LASTEXITCODE"
}
[IO.File]::WriteAllLines($sentinel, $lines)

Set-Location $repo
npm run build *> (Join-Path $TmpDir 'build.log')
$lines += "BUILD_EXIT=$LASTEXITCODE"
$lines += 'ALL_ELAPSED=' + [int]$sw.Elapsed.TotalSeconds
[IO.File]::WriteAllLines($sentinel, $lines)
$lines
