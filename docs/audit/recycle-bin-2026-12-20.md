# 仪表盘回收站统计 · 设置页口径取证

日期：2026-12-20 · 版本 1.0.9-Alpha7 · 机器 MS-7B18 · 实测在隔离桌面完成（未占用前台）

## 1. 真机暴露的缺陷

在真机跑 1.0.9-Alpha6 便携副本时，仪表盘「回收站监控」卡片**永远停在「加载中…」**、`立即清空` 一直禁用，首次进页还会弹一条红条「读取超时，请点「重试」重新采样」。

原因不在前端。前端 `Dashboard.refresh()` 对每张卡片的探针给了 8 秒预算，超时就只设全局 `error`——卡片拿不到值，于是永远转圈。

## 2. 为什么这么慢（PowerShell P/Invoke 实测）

`SHQueryRecycleBinW(null)` 会把所有卷串起来算完再返回：

| 调用 | 耗时 | 大小 | 条目 |
|---|---|---|---|
| `SHQueryRecycleBinW(null)` 全盘 | **67,364 ms** | 1,909,530,882 B | 93,851 |
| `SHQueryRecycleBinW("C:\\")` | 5,609 ms → 复测 3,622 ms | 237,286,471 B → 307,836,850 B | 6,064 → 7,037 |
| `SHQueryRecycleBinW("D:\\")` | 1,350 ms → 复测 317 ms | 761,284,766 B → 244,846,015 B | 1,545 → 740 |
| `SHQueryRecycleBinW("E:\\")` | 8,125 ms | 501,054,065 B | 18,131 |
| `SHQueryRecycleBinW("G:\\")` | 6 ms | 0 B | 0 |

全盘聚合约 67 秒，任何合理的前端超时都等不到；而单卷最慢 8.1 秒（E 盘，一万八千条），且各卷互不相干。

第一版把预算定在 8 秒，真机立刻打脸：E 盘 8.1 秒刚好被卡掉，卡片会报「E: 未在时限内答完」，合计少了 501 MB。改成 15 秒后四卷全答完，冷启动总耗时 8.2 秒（并行取最大值，不是求和）。

P/Invoke 结构体必须用 `[StructLayout(LayoutKind.Sequential)]`（不要 `Pack=4`），否则 `cbSize=20` 会返回 `E_INVALIDARG 0x80070057`。

## 3. 修法

- **按卷并行**：`fixed_drives()` 用 `GetLogicalDrives` + `GetDriveTypeW`（只要 `DRIVE_FIXED`，U 盘/光驱/网络盘排除），每卷一条专属线程（不走线程池：超时那条会一直占着 worker），`mpsc` 收结果，单卷预算 `DRIVE_BUDGET = 8s`。
- **超时不作废整卡**：没答完或答错的卷进 `skipped`，合计只算答完的卷，界面写「哪些盘没算完、合计可能偏小」。
- **缓存**：`CACHE_TTL = 300s`，`query_cached()` 复用时返回同一个 `measured_at`；清空后 `invalidate()`，下次重算。
- **契约变更**：`RecycleBinInfo` 扩为 `{size_bytes, item_count, drives[{root,size_bytes,item_count}], skipped[], measured_at}`；`query_recycle_bin(force?)` 支持跳过缓存。
- **卡片三态**：统计中 / 有值（含「统计于 HH:MM」与每盘明细）/ 失败（系统原因原文 + 「重新统计」）。回收站单独走 15 秒预算的探针，失败只落在本卡，不再污染全局错误条。

## 4. 设置页口径（顺带修掉的两处不实）

- `installed_machine_wide()` 只判 `c:\program files\` 前缀，便携副本在 `D:\` 下就被说成「仅为当前用户安装」。现改为 `install_kind()` 三档：`machine` / `user`（`%LOCALAPPDATA%\Programs`）/ `portable`，命令 `get_install_scope` 一并返回 `kind`。
- 「以管理员身份常驻」单选读的是持久化偏好，不是事实：进程没提权时界面照样显示已选。新增命令 `is_elevated()`（复用 `netdiag::repair::is_elevated` 的 `TokenElevation` 判定），设置页新增「当前进程：已提权 / 未提权」，偏好与事实不一致时提示需重启生效。

## 5. 崩溃留痕

`[profile.release] panic = "abort"`：任何 panic 直接 `0xC0000409` 杀进程。本机 2026-12-20 23:57:47 崩过一次（`Application Error: dockio.exe 1.0.9.0`，WER `AppCrash_dockio.exe_...`），业务日志里没有任何记录。现在 `main()` 先装 panic 钩子，abort 前把位置与原因追加到 `%LOCALAPPDATA%\com.dockio.desktop\logs\panic.log`。

## 6. 校验

```
cargo test --offline → 72 passed; 0 failed; 11 ignored
npx tsc --noEmit → 无输出（0 错误）
```
新增单测 5 条：`wide_ends_with_nul`、`skipped_is_sorted_detail`、`aggregate_ignores_skipped`、`cache_roundtrip_keeps_measured_at`、`install_kind_separates_machine_user_and_portable`。

## 7. 真机复验（1.0.9-Alpha7 便携副本，隔离桌面）

启动 `D:\cargo-target\dockio\release\dockio.exe` 后首屏：

- **回收站卡片直接就位**：`637 MB` / `回收站中 3090 项` / `统计于 00:42`，下面四行明细 `C:\ 82.1 MB · 1611 项`、`D:\ 555 MB · 1479 项`、`E:\ 0 B · 0 项`、`G:\ 0 B · 0 项`；`立即清空` 可用。**没有「加载中…」，没有「读取超时」红条**。
- **缓存命中**：进设置页再回仪表盘，数值与「统计于 00:42」完全一致，没有重扫。
- **设置页口径**：安装范围显示「便携运行（未安装）」+「从当前目录直接运行，不写入安装目录与卸载项。」；权限策略下方「当前进程 · 未提权」+「偏好为常驻提权，但当前进程未提权；重启后生效。」——便携副本不再被说成「当前用户安装」，偏好也不再冒充事实。

同屏还暴露第三个缺陷：**临时文件卡片一直停在「加载中…」**。原因是快照只存在进程内存里，新进程 `cached()` 必为空，而一次全量走盘按分钟算。已修：快照落盘到 `%APPDATA%\com.dockio.desktop\temp-files.json`（带 `measured_at`），新进程先显示上次结果并标注「扫描于 HH:MM」，后台扫描完成后再替换。

## 8. Alpha8 补正：只加预算这条路在真机上走不通

Alpha7 把单卷预算从 8 s 提到 15 s，心想 E: 的 8.1 s 能进来。两天后同一台机器复测（2026-12-21 01:20）：

| 卷 | Alpha6 实测 | Alpha8 前实测 | 条目数变化 |
| --- | --- | --- | --- |
| C: | 5,609 ms | 4,094 ms | 7,037 → 3,573 |
| D: | 1,350 ms | 1,953 ms | 740 → 2,219 |
| E: | 8,125 ms | **197,853 ms** | 18,131 → **169,022** |
| G: | 6 ms | 15 ms | 0 → 0 |

`SHQueryRecycleBinW('E:\')` 单卷 198 s，任何界面预算都等不到；而线程跑完只写内存缓存，进程一退又是「仍在统计」。用目录枚举（`$I`/`$R` 配对）只要 43 s，但口径与资源管理器对不上（C: 配对数 3,969 vs 资源管理器 3,573，大小 155.6 MB vs 125.0 MB），**读数必须跟系统一致，所以仍用 shell API**，改的是「结果怎么活下去」。

修法：

- 每卷一条 `measured_at`，随读数一起落到 `%APPDATA%\com.dockio.desktop\recycle-bin.json`（先写 `.tmp` 再改名，断电不留半截 JSON）。
- 查询顺序：内存 5 min → 盘上快照 6 h → 才真去问系统。命中的卷本轮不问系统，慢盘不再每次启动从零扫。
- 慢盘后台线程跑完 → 更新内存 + 覆盖盘上快照；「重新统计」只跳缓存，不再 `invalidate()`（原来那一下会把慢盘旧值一起清掉，界面直接退回「仍在统计」）。
- 启动预热：`setup` 里发一条线程跑一次查询，用户点开仪表盘时数字已经在了。
- 卡片：某一行是旧读数时行尾标「（01:39 的读数）」；合计的「统计于」取最旧那一行；有旧读数时每 20 s 静默补问一次（最多 3 分钟）。

## 9. Alpha8 真机验证（不占前台）

gcu 的桌面绑定当时不可用（`BrowserUse sending window binding timed out`），改用「无窗口」跑通端到端：`dockio.exe --autostart` 启动后窗口直接隐藏，预热线程照跑。

1. 清掉快照文件 → 启动 → 20 s 后快照里已有 C:/D:/G:（`measured_at` 各不相同）。
2. 3 分 03 秒后 E: 自己进来了：**439,390,575 B / 169,022 项**，与 PowerShell P/Invoke 直接量的 `439390575 / 169022` 完全一致。
3. 重启（快照不动）：60 s 内快照 `LastWriteTime` 完全没变 → 命中盘上快照，没有触发 198 s 重扫。

## 10. 另发现的既有缺陷（Alpha8 未修，单列）

`--autostart` 隐藏启动后，`dockio.exe` 进程持续吃 **约 1.5–2 核**（实测 15 s 窗口内 CPU 时间 +20 s 量级），`msedgewebview2` 只有 0.3 s，磁盘读 150–250 KB/s，两个线程分别处于 Running / Ready。旧版 `1.0.6-Alpha6`（`C:\Program Files\Dockio`）同样如此（15 s 内 +44 s CPU），**不是本轮改动引入**。最可能是 `scheduler::collect_metrics` 的首轮重活（搜索索引 / 缩略图缓存 / 临时文件）或其中某处的无限循环，需单独定位。