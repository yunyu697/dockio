# Dockio · Windows System Utility Suite

> 常驻后台的 Windows 管家：监控系统健康度，按规则自动维护，提供一键清理与实用工具。
> *A quiet Windows steward in the tray: monitors health, maintains by rule, one-click cleanup and handy tools.*

## 技术栈 / Stack

| 层 | 选型 |
|---|---|
| 桌面框架 | Tauri 2 |
| 后端 | Rust 1.82+（`windows` crate 直调 Win32 / COM） |
| 前端 | React 18 + TypeScript + Vite + Tailwind CSS |
| 状态 / 路由 / 国际化 | Zustand · React Router · react-i18next（zh-CN / en-US） |
| 图表 / 图标 | Recharts · Lucide React |

## 环境要求 / Prerequisites

- Rust 1.82+（MSVC toolchain，`x86_64-pc-windows-msvc`）
- Node.js 22+ / npm
- Windows 10 21H2+ / Windows 11（WebView2 运行时，Win11 内置）

## 开发运行 / Run

```powershell
# 安装前端依赖（首次）
npm install

# 启动开发模式（Vite dev + Tauri 窗口）
npm run dev

# 仅前端调试（浏览器访问 http://localhost:1420）
npm run frontend:dev

# 类型检查 / 生产构建
npm run typecheck
npm run frontend:build

# 后端检查 / 测试（在 src-tauri 目录）
cd src-tauri
cargo check
cargo test

# 版本一致性校验 / 版本规则单测
npm run version:check
npm run version:test
# 把选定版本号写进三处清单：npm run version:set -- 1.0.0-Alpha1

# 生成本地安装包（NSIS，产物见下方「打包产物」）
npm run build
```

## 打包产物 / Bundles

`npm run build`（即 `tauri build`）产出 release 安装包，目录：

| 格式 | 路径 |
|---|---|
| NSIS | `src-tauri/target/release/bundle/nsis/*.exe` |

打包目标在 `src-tauri/tauri.conf.json` → `bundle.targets`（`nsis`）。Windows 仅出 NSIS：MSI 要求预发布版本段纯数字，`AlphaN`/`RCN` 无法打包（与 Portio 一致）。

> 注意：`bundle.active` 默认为 `false`（只输出裸 exe、不打包），本项目已显式置为 `true`；若改成 `false`，`npm run build` 将只产出 `dockio.exe`。

### 安装包留存 / Bundle Retention

- `npm run build` 流程：版本一致性校验 → `tauri build` 出包 → 自动清理旧安装包。
- **本地安装包只保留最新 2 个版本**；更早版本的 NSIS 包由 `scripts/cleanup_bundles.py` 永久删除（直接解除目录项链接，**不经过回收站**），避免占用磁盘。
- 手动清理：`npm run bundle:clean`；预演不删除：`npm run bundle:clean:dry`。
- 出包后保留的安装包位于上述 NSIS 目录，可直接取用。

## 目录结构 / Structure

```
dockio/
├─ src/                          # React 前端
│  ├─ pages/                     # Dashboard / Cleanup / Rules / Monitor / Tools / Settings
│  ├─ components/                # Layout / Sidebar / TopBar / StatCard / PageHeader / Switch
│  ├─ stores/                    # Zustand：主题、语言、提权、自启
│  ├─ i18n/locales/              # zh-CN / en-US 文案
│  ├─ bridge/                    # Tauri command 封装（前端侧）
│  └─ styles/                    # 设计令牌 tokens.css + main.css
├─ scripts/                      # version.py（推算）/ set_version.py（写入）/ check_versions.py / test_version.py
├─ docs/versioning.md            # 版本号规则（与 Portio 同一套）
├─ src-tauri/
│  ├─ src/
│  │  ├─ main.rs                 # 插件注册、命令注册、调度器启动
│  │  ├─ core/                   # config 配置模型 · metrics 历史采样 · rule_engine 规则评估 · scheduler 调度骨架
│  │  ├─ modules/
│  │  │  ├─ recycle_bin/         # F-01 回收站：SHQueryRecycleBinW / SHEmptyRecycleBinW
│  │  │  ├─ search_index/        # F-02 搜索索引：ISearchManager/ISearchCatalogManager 读取 + Reindex/Reset
│  │  │  ├─ thumbnail_cache/     # F-03 缩略图/图标缓存：扫描 thumbcache/iconcache db + 解锁文件清理
│  │  │  ├─ namespace_icons/     # 此电脑图标防护：枚举 NameSpace 注册表项，黑名单巡检移除
│  │  │  └─ system/              # 进程/服务/启动项/磁盘（占位）
│  │  ├─ platform/               # Win32 / COM 薄封装层
│  │  └─ bridge/                 # Tauri commands
│  ├─ capabilities/              # 权限清单
│  ├─ windows/                   # NSIS 自定义安装器语言文件（中英）
│  └─ icons/                    # Tauri 生成的全套图标
└─ package.json / vite.config.ts / tailwind.config.js
```

## 当前进度 / Status

- [x] 工程骨架：Tauri 2 + React + TS + Tailwind，六页面路由、深色/浅色令牌、双语脚手架
- [x] **F-01 回收站 Spike**：`query_recycle_bin` / `empty_recycle_bin` 命令已接通 Win32，仪表盘可查询大小/项数并静默清空
- [x] 规则引擎阈值评估单测（`evaluate_size_rule`）
- [x] 版本号规则落地：三处清单 + Cargo.lock 一致校验 + 进位/阶段单向/跨版本比较单测（36 条），当前 `2.0.0`
- [x] **F-02 搜索索引**：`query_search_index` / `rebuild_search_index` 命令已接通 COM，仪表盘展示 edb 体积、条目数、待索引与目录状态，支持 Reindex 全量重建（Reset 分级接口已留，提权检测随调度层落地）
- [x] **F-03 缩略图/图标缓存**：`query_thumbnail_cache` / `cleanup_thumbnail_cache` 命令已接通，扫描 `%LocalAppData%\Microsoft\Windows\Explorer` 下 `thumbcache_*.db` / `iconcache_*.db`，仪表盘展示体积与文件数；清理删除未锁定数据库，被 Explorer 占用的文件跳过并上报（重启 Explorer 释放句柄留作后续显式选项）
- [x] 调度器：300s 后台轮询回收站/索引/缩略图指标，阈值规则边沿触发；`auto_execute` 执行对应动作，`notify_only` 经 `dockio://rule-fired` 事件推送；规则从持久化配置读取
- [x] 规则持久化：`get_settings` / `save_settings` 命令经 tauri-plugin-store 落盘 `settings.json`；规则与设置共用同一份全局缓存，启用开关回写
- [x] 设置项迁移：主题 / 语言 / 提权 / 自启以后端 store 为准，启动 hydrate 同步到前端，改动即时回写；自启开关接通 autostart 插件注册/注销
- [x] 规则编辑：规则页支持行内修改阈值（数值 + MB/GB）、切换动作（自动执行/仅通知）、新增与删除规则，改动即时回写 store
- [x] 规则事件前端闭环：全局订阅 `dockio://rule-fired`，事件写入最近事件流（保留最近 20 条，Dashboard「最近维护记录」展示真实触发记录与自动执行/仅通知状态），并经通知插件弹系统 toast
- [x] **此电脑图标防护**：枚举 Explorer `MyComputer\NameSpace` 下 HKCU / HKLM / WOW6432Node 三个根的 CLSID，跳过 `DelegateFolders` 等非 CLSID 容器；标准用户文件夹按注册表 RegFolder 默认值识别为桌面 / 文档 / 下载 / 图片 / 音乐 / 视频等友好名称，其余项取 `HKCR\CLSID` 显示名，归属仅从服务器 EXE 路径推断（系统 DLL 记为系统组件，不暴露 DLL 文件名）；按应用（CLSID）提供「允许显示 / 阻止」开关，阻止项写入持久化黑名单，后台每轮巡检自动移除对应的当前用户（HKCU）项；本机系统项只读展示并标注需管理员权限；工具页内展开面板，支持刷新与逐项切换
- [x] 安装器双模式：NSIS `installMode: both`，安装时可选「仅当前用户 / 为所有用户（全系统）」，选择页用自定义语言文件备注两种模式差别；全系统安装（可执行文件位于 Program Files）在用户未显式选择权限策略时，默认以管理员身份常驻，设置页展示当前安装范围与默认权限提示
- [x] 监控中心趋势图表：调度器每轮巡检把回收站 / 搜索索引 / 缩略图缓存体积写入内存环形缓冲（最近 60 个采样点），监控页经 Recharts 折线图展示体积趋势，30s 轮询刷新；CPU 与磁盘读数同区展示
- [x] 启动稳定性修复：所有涉及 Win32 / COM / 注册表 / 文件遍历的命令改为 async 并经阻塞线程池执行，不再占用主线程卡死 WebView；搜索索引 COM 调用线程先 `CoInitializeEx(MTA)` 并配对反初始化；调度器首轮采集延迟 5s，避免启动瞬间与前端抢占句柄
- [x] **system 模块**：进程 / 服务 / 启动项 / 磁盘与 CPU 内存采集，仪表盘出磁盘余量、内存与 CPU 占用，监控中心按轮采样出趋势

## 版本号规则 / Versioning

与 Portio 同一套，细则见 [`docs/versioning.md`](docs/versioning.md)：

- 格式：`MAJOR.MINOR.PATCH`；Alpha `…-AlphaN`；RC `…-RCN`（配置不带 `v`，展示加 `v`）。
- `MINOR`/`PATCH` 取值 0–10，**不得出现 11**，满 10 向高位进位；预发布计数 **1–9**（不是 1–10），满 9 进位到下一 `PATCH` 重新从 1 起：`1.3.9-Alpha9` → `1.3.10-Alpha1`。上限是 9 是因为 semver 的字母段按 ASCII 逐字比较，`Alpha10` 会排在 `Alpha9` 前面，更新器就再也判不出新版本——与 [`docs/versioning.md`](docs/versioning.md) §2 一致，`scripts/check_versions.py` 按 1–9 拦。
- 阶段单向：`Alpha → RC → Final`，`RC` 不可退回 `Alpha`。
- `package.json`、`Cargo.toml`、`tauri.conf.json` 三处清单与 `Cargo.lock` 本包版本必须一致（共 4 处），`npm run version:check` 强制校验。

```powershell
python scripts/version.py next 1.0.5-Alpha3 stage RC   # 推算下一版（纯计算，不写文件）
python scripts/set_version.py 1.0.5-RC1                # 写入三处清单
python scripts/check_versions.py                       # 一致性校验
python scripts/test_version.py                         # 规则单测
```

## 提权策略 / Elevation

默认按需 UAC 单次授权；设置页提供「以管理员身份常驻」可选开关。重建索引、停服务等写操作需要提升权限。

安装范围决定初始权限策略：`perMachine`（为所有用户安装，装入 Program Files）在用户未显式选择时默认「以管理员身份常驻」；`currentUser`（仅当前用户，装入 `%LOCALAPPDATA%`）默认按需 UAC。用户在设置页手动切换后，以显式选择为准，不再随安装范围自动校正。安装器两种模式的差别在 NSIS 选择页备注（见 `src-tauri/windows/installer-*.nsh`）。

## 命名备注 / Naming

工作名 **Dockio**（备选 Sysio / Rigio）；发布前需完成商标、域名与商店重名复核。

## 许可 / License

源码以 **MIT** 协议发布，见 [LICENSE](LICENSE)。可自由使用、修改、再分发，包括商用与闭源衍生，保留版权与许可声明即可。

**名称与标识不在授权范围内**：`Dockio` 名称、应用图标与截图仅用于标识本项目原始版本；基于本代码的衍生分发请改用其他名称与图标，避免与本项目混淆。

第三方依赖各自遵循其原许可（Tauri：MIT/Apache-2.0，React/Tailwind/i18next：MIT，Lucide：ISC）。

## 发布方式 / Releases

每一版走同一条链：
pm run gate → scripts/build-chain.ps1 出 NSIS 包 → scripts/publish.ps1 推到更新通道（`stable` / `test` 两个固定 tag 的 Release，客户端只读 `latest-<channel>.json`，旧包资产滚动删除）→ `scripts/check_channel.ps1` 核一遍清单与资产 → 打版本 tag 并建同版本 Release，附安装包与签名。版本号规则见上。

