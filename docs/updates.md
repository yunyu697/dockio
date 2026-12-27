# 更新与通道 / Updates

> 口径：版本号决定包进哪条通道（`docs/versioning.md` §8），客户端只订其中一条。
> 发布脚本 `scripts/publish.ps1`，客户端实现 `src-tauri/src/core/updater.rs`。

## 1. 现状 / Status

- **2.0.0 起正式通道有包**：`stable` 通道第一份清单是 `2.0.0`，装了这一版的用户
  在设置页选「正式版」就能收后续正式发布。
- 更早的历史（`1.0.7` 及以前的安装包）没有更新器，那些版本的用户必须手动装一次
  才进得了自动更新；进过任一预发布（`1.0.8-Alpha8` 起）之后的版本都能互相更新。
- 客户端只在设置页手动检查，不做后台轮询与静默下载。
- 只出 Windows x64 / NSIS；Tauri 的 Windows 更新只走 NSIS 安装器。

## 2. 四条发布通道 / Release Channels

发布侧按版本所处阶段归档，共四条：

| 发布通道 | 接收的版本 | Release tag | 清单资产 |
|---|---|---|---|
| alpha | `X.Y.Z-AlphaN` | `alpha` | `latest-alpha.json` |
| beta | `X.Y.Z-BetaN` | `beta` | `latest-beta.json` |
| rc | `X.Y.Z-RCN` | `rc` | `latest-rc.json` |
| stable | `X.Y.Z` | `stable` | `latest-stable.json` |

客户端只有**两个开关**，不暴露四条通道：

| 界面 | 订阅 | 读的清单 |
|---|---|---|
| 测试版 | 最近一次发布（不分阶段） | `test/latest-test.json` |
| 正式版 | 只收正式发布 | `stable/latest-stable.json` |

- 每次发布（预发布或正式版）都会把**同一份清单**镜像到 `test` 这个 tag，`test` 只托管清单，不重复托管安装包。
- 所以"测试版"等于**最近一次发布**，用户不必知道它当时是 Alpha、RC 还是正式版。
- **镜像前先比版本号**（`python scripts/version.py cmp`，与更新器的排序口径同一处）：只有比 `test` 现存清单**更新**的版本才覆盖。补发、重发历史版本一律不动，否则会把测试版用户推回旧包，而更新器只升不降，他们就再也回不来。
- 正式版发布后，测试版也跟着走到同一个版本；切到正式版不会退回更低的号。
- 四条通道仍各自留档：回滚点、按阶段定位问题都靠它们，只是界面不展开。
- 每条通道一个固定 tag 的 GitHub Release，资产滚动覆盖（旧安装包会被 `publish.ps1` 删掉）。
- 版本到发布通道的映射：`python scripts/version.py channel <版本>`。

## 3. 客户端行为 / Client Behaviour

1. 设置页选「测试版 / 正式版」；没选过时默认跟随当前构建（预发布构建默认测试版）。
2. 「检查更新」读 `https://github.com/yunyu697/dockio/releases/download/<test|stable>/latest-<test|stable>.json`。
3. **只升不降**：清单版本 ≤ 当前版本一律报"已是最新"，切到正式版不会回滚到更低的号。
4. 下载完成先校验 minisign 签名，通过才交给安装器；签名对不上直接失败，不会执行包体。
5. 安装器接管后应用重启；下载与安装阶段有进度事件（`update://progress`）。

`DOCKIO_UPDATE_BASE` 环境变量可以改写清单根地址，但插件只接受 **https** 端点——`http://` 会直接被拒（`The configured updater endpoint must use a secure protocol`），所以本地 http 目录没法做验收。

## 4. 发布 / Publish

```powershell
# 1) 定版本（写进三处清单与 Cargo.lock）
python scripts/set_version.py 1.0.8-Alpha8

# 2) 构建：必须带签名私钥，否则不会产出 .sig，也发不出去
$env:CARGO_TARGET_DIR="D:\cargo-target\dockio"
$env:TAURI_SIGNING_PRIVATE_KEY = "D:\dockio-keys\dockio-updater.key"
$env:CI = $null
npm run build

# 3) 发布到版本对应的通道（可先 -DryRun 看清单）
#    必须 pwsh：脚本是 UTF-8 无 BOM，windows powershell 5.1 会按 ANSI 读成乱码并语法崩
pwsh -NoProfile -File scripts/publish.ps1

# 4) 发布后自检：通道清单版本必须等于当前版本，包能拉到且字节数一致，签名非空
#    这一步红了就说明「只建了版本页、没推通道」——装了新包的客户端会报「已是最新」
pwsh -NoProfile -File scripts/check_channel.ps1 -Exe <本地安装包>
```

第 4 步不能省：`gh release create vX` 只建版本页（带 notes、无资产），客户端读的是通道 Release 里的 `latest-<channel>.json`，两者互不相干。只建版本页、不跑 `publish.ps1`，通道就停在上一个版本，客户端查更新一律返回 null。

`publish.ps1` 会：读版本 → 推通道 → 找 `Dockio_<ver>_x64-setup.exe` 与 `.sig` → 生成 `latest-<通道>.json` → 建通道 Release（首见）→ 删旧安装包资产 → 覆盖上传。

发行说明优先取 `docs/release-notes/<版本>.md`。

## 5. 密钥 / Signing Key

- 私钥：`D:\dockio-keys\dockio-updater.key`（无密码，**不进仓库、不进备份包**）。
- 公钥：已固化在 `src-tauri/tauri.conf.json` → `plugins.updater.pubkey`。
- **丢了私钥就无法再给已发布的版本推更新**：老客户端只认旧公钥，唯一出路是换公钥发新包并让用户手动装一次。
- 私钥泄露同样严重：能签名的人就能让所有客户端装下他的包。请只在离线介质上备份副本。

## 6. 本机端到端验收 / Local End-to-end Test

- **网络层**：`curl -sL` 拉 `test/latest-test.json`，确认 200、`version` 与 `platforms.windows-x86_64.url` 正确，再 HEAD 一下包地址。
- **界面层**：`%TEMP%\dockio_update_probe.py` 用 Edge headless 加载 `dist`，桩掉 `app_build_info` / `update_check`，拍「已是最新」与「发现新版本」两张卡片截图。全程不启动桌面窗口，不占前台。
- **签名层**：不启动应用也能验。信任根取 `tauri.conf.json` 的 `plugins.updater.pubkey`（它是 `minisign.pub` 文本的 base64），被验数据取清单 `signature` 字段指向的包体。
  - 编码是**双层 base64**：`.sig` 文件 = 签名文本的 base64（单行），清单 `signature` = `.sig` 文件内容的 base64。手工验证要先解一层得到 `.sig` 文本，再交给 minisign 解析器，否则报 `InvalidEncoding`。
  - 必带负例：篡改包体 1 字节必须 `InvalidSignature`，否则等于没验。
- **升级链路**（要真升一次）：只能靠人装上一版后在设置页点，或临时把清单版本号抬高做一次真假包验证——本地 http 端点会被插件拒绝，所以必须在 https 通道上做。这一步会起安装器并覆盖安装，**不要拿自动化去点**。
- **等待态 / 超时（5.5.0 起）**：造「连得上但不回话」用本地 TCP 黑洞——起一个只 `Accept` 不读写的监听（如 `127.0.0.1:18099`），把 `DOCKIO_UPDATE_BASE` 写成 **https** 地址指过去（协议校验只看 scheme），TLS 握手发出去等不到响应，就会在 20 s 收口。实测 20,059 ms 落到「20 秒内没读到通道清单」，界面同时留下「重试」。手工造「连不上」则把地址指到不存在的端口，立刻回「连不上更新通道」。

## 7. 已知代价 / Known Costs

- GitHub Release 在国内访问不稳，失败时设置页只报错不重试；换源需同时改 `DEFAULT_BASE` 与清单里的 `url`。
- 没有增量更新，每次都是整包（Alpha9 实测 2.56 MB；Alpha7 的 1.86 MB 进不到更新器，updater 带入 reqwest/rustls 后涨了约 700 KB）。
- 通道切换不回滚；要降版本只能手装。
- 预发布计数上限 9（`docs/versioning.md` §2）：`Alpha10` 在 semver 里会排到 `Alpha9` 前面，更新器就再也判不出新版本。
