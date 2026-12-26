# 构建传感器 sidecar（不裁剪，自包含单文件）。
#
# 为什么不裁剪：LibreHardwareMonitorLib 靠反射与动态加载工作，裁剪会让「读不到」与
# 「类型被裁掉」混为一谈，而我们要求读不到时必须说得出原因。体积代价已知并接受
# （不裁剪 73.4 MiB，裁剪版 15.7 MiB 崩溃且会静默缺项）。
#
# 产物不进 git（73 MiB 二进制）。出包时由 build-chain 把它放进 Tauri resources。
#
# 用法：
#   pwsh -File scripts\build-sidecar.ps1
#   pwsh -File scripts\build-sidecar.ps1 -OutDir 'E:\cargo-target\dockio\out\sidecar'

param(
    [string]$OutDir = 'E:\cargo-target\dockio\out\sidecar'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$proj = Join-Path $root 'sidecar\sensors'
$env:PATH = "C:\Program Files\dotnet;$env:PATH"

if (-not (Get-Command dotnet -ErrorAction SilentlyContinue)) {
    throw '找不到 dotnet，无法构建 sidecar'
}

if (Test-Path -LiteralPath $OutDir) {
    [IO.Directory]::Delete([IO.Path]::GetFullPath($OutDir), $true)
}
[void][IO.Directory]::CreateDirectory($OutDir)

Push-Location $proj
try {
    & dotnet publish -c Release -r win-x64 --self-contained true `
        -p:PublishSingleFile=true -p:DebugType=none -p:DebugSymbols=false `
        -o $OutDir -v q --nologo
    if ($LASTEXITCODE -ne 0) { throw "dotnet publish 失败：exit=$LASTEXITCODE" }
}
finally {
    Pop-Location
}

$exe = Join-Path $OutDir 'Dockio.Sensors.exe'
if (-not (Test-Path -LiteralPath $exe)) { throw "没有产物：$exe" }

$item = Get-Item -LiteralPath $exe
$sha = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
"SIDECAR=$exe"
"SIDECAR_BYTES=$($item.Length)"
"SIDECAR_SHA256=$sha"
"（不裁剪自包含单文件；体积代价已确认接受）"
