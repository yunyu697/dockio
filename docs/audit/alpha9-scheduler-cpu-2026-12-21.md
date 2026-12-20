# Alpha9 审计：隐藏启动烧核 = 默认规则在后台清回收站

日期：2026-12-21
机器：MS-7B18（env `client:582478:3714586144412317`）
被测物：`D:\cargo-target\dockio\release\dockio.exe`（1.0.9-Alpha8 与 Alpha9 前后对照）

## 1. 现象

`dockio.exe --autostart`（无窗口）常驻吃 1.5–2 核：

| 时刻 | 累计 CPU | 备注 |
| --- | --- | --- |
| 30 s | 23 s | 隐藏启动后立刻开始 |
| 60 s | 50 s | 线性增长，不回落 |
| 8.7 min | 702 s | 前一轮观测 |

`C:\Program Files\Dockio\dockio.exe`（1.0.6-Alpha6）同样烧 → 不是 Alpha8 引入。

## 2. 排除过程（都有量化的否定证据）

| 假设 | 测法 | 结果 |
| --- | --- | --- |
| 采集函数本身烧 | `sched.log` 五步计时 | `system 0ms / recycle_bin 0ms / search_index 4ms / thumbnail_cache 14ms / temp_files 0ms` |
| 循环在空转重复采集 | 15 s 内新增日志行数 | 0 行（循环确实在睡） |
| 单个采集步骤留下转圈线程 | `DOCKIO_PROBE_STEP=<step>` 只跑一步 + 量 CPU | system / search_index / thumbnail_cache / temp_files / blocklist / persist 全部 0 s |
| tokio 定时器任务本身烧 | `DOCKIO_SCHEDULER_IDLE=1`（只留 `tick`） | 20 s 内 0 s |
| 复刻一整遍采集 | `DOCKIO_PROBE_STEP=async`（spawn_blocking 全流程） | 0 s |
| 慢卷回收站扫描 | 快照 `recycle-bin.json` 改动时间 | 启动前后完全未变，命中缓存、零重扫 |

以上全是否定，但「调度器一开就烧」稳定复现 → 说明烧在**采集之后、`pass-total` 之前**。

## 3. 定位

把调度器改成独立线程（去掉 async 之后日志能按语句落地），`sched.log` 停在：

```
thread-up 0ms / system 0ms / recycle_bin 0ms / search_index 7ms
thumbnail_cache 16ms / temp_files 0ms / pass-total 35ms
```

Alpha8 版本停在 `persist` 之后、`rules-done` 之前，中间只有规则循环。查 `%APPDATA%\com.dockio.desktop\settings.json`：

```
rules = [
  {id: rule-bin,   enabled: true, target: recycle_bin,     action: auto_execute, threshold: 2147483648},
  {id: rule-index, enabled: true, target: search_index,    action: notify_only,  threshold: 5368709120},
  {id: rule-thumb, enabled: true, target: thumbnail_cache, action: auto_execute, threshold: 314572800},
]
```

回收站合计 5.27 GB > 2 GB → `rule-bin` 首轮即触发 → `handle_fire` → `execute_action` → `recycle_bin::empty()`。
该动作要过 SHEmptyRecycleBin / 逐卷枚举，E: 单卷 169,022 项、`SHQueryRecycleBin('E:\')` 实测 **164 s**，整个动作把调度线程占住并吃满一个核。async 版本把这一刀扔在 `spawn_blocking` 上，所以 `pass-end` 能打出来、线程还在跑——这就是「日志正常、CPU 照烧」的原因。

## 4. 修法

1. `AppSettings::default()` 三条规则全部 `enabled: false` + `action: "notify_only"`。默认配置不该删用户数据。
2. `settings::load_settings` 按**内容指纹**识别旧默认（三条全开 且 回收站/缩略图是 auto_execute），原地降级并回写；用户自己开过的规则不是这个指纹，不会被误关。回写走独立的 `write_settings`，不掺 `elevation_chosen` 副作用。
3. 调度器从 `tauri::async_runtime::spawn` + `tokio::time::interval` 改为具名线程 `dockio-scheduler` + `thread::sleep`，并删掉三次 `spawn_blocking` 往返；`handle_fire` 随之改同步。
4. 规则页在「回收站 + 自动执行」组合下标红，写明「命中即永久清空、无二次确认」。
5. 保留 `logs\sched.log` 每轮一行 `pass-total`，下次再问「它在干什么」有据可查。

## 5. 验收（Alpha9 / Alpha10，`--autostart`）

| 项 | 结果 |
| --- | --- |
| 隐藏启动 20 s CPU | **+0 s**（修前同口径 +23 s / 30 s） |
| 隐藏启动 4.5 分钟浸泡 | 每 45 s 采样一次，六次累计 CPU 全部 **0 s**，线程数 28–31 稳定 |
| 一整遍采集 | 25–35 ms（`pass-total`） |
| 循环节奏 | `DOCKIO_POLL_SECS=15` 下 15 s 一轮稳定推进，两轮全绿 |
| 老配置迁移 | 启动后 `rule-bin` 变 `enabled=False action=notify_only` |
| 单测 | `cargo test --offline` 80 passed / 0 failed / 13 ignored |
| 前端类型 | `npx tsc --noEmit` 无输出 |
| 已消失盘符 | `prune_absent` 生效，快照里的 X:/Y:/Z: 残条被清掉 |

## 5.1 诊断遗留（据实记录）

定位过程中有两次「关掉调度器仍烧 19–38 s / 20–40 s」的读数，与最终 4.5 分钟 0 s 的结论冲突，未能复现也无法解释（同一二进制、同一份已迁移设置）。当时的进程级按线程采样在 6 s 与 10 s 窗口内所有线程增量均为 0.00 s，即那两次读数本身就取不到对应的线程占用。后续如果再次出现，先看 `sched.log` 的 `tid:` 三行，再用按线程的 `GetThreadTimes` 采样定位，不要先怀疑采集函数。

## 6. 未做 / 待定

- 已装机器上被旧规则清空过的回收站无法恢复，本轮不做追补。
- `DOCKIO_POLL_SECS` / `DOCKIO_DISABLE_SCHEDULER` 两个环境变量保留为诊断入口，发布版可用。

## 6. 更正（2026-12-21 03:2x，Alpha2 前复测）

本轮前面的「隐藏启动 4.5 分钟累计 0 s」结论**不成立**。用 release 产物重测，
同一条件稳定复现「满一个核」，且不是调度器：

| 观测 | 读数 |
| --- | --- |
| 可见窗口启动，8 s 窗口 | 7.98 s CPU |
| `--autostart` 隐藏启动，8 s 窗口 | 7.98 s CPU |
| `DOCKIO_DISABLE_SCHEDULER=1` 隐藏启动，12 s 窗口 | 11.97 s |
| 按线程量（内核+用户），最热单线程 | 独占整个进程增量 |
| 该线程采样指令指针（24 次） | `ZwCreateFile` 14 / `ZwClose` 6 / `ZwQueryDirectoryFile` 1 |
| 烧的时长 | 约 186 s 后自行归零 |
| 同刻 `temp-files.json` 写入时刻 | 与归零时刻一致（17.2 万文件 / 36 GB） |

根因：`Dashboard` 挂载时无条件调用 `scan_temp_files` 走一遍 `%TEMP%`，与调度器无关，
所以关掉调度器照样烧。修法见 1.0.10-Alpha2 发布说明：后端 30 分钟 TTL + 并发合并，
界面按窗口可见性门控，只有「重新统计」强制真扫。

### 6.1 量 CPU 的两个坑（本轮踩到）

- `GetThreadTimes` 的第 4 个出参是**用户态**时间，只读它会得出「逐线程合计 0.5 s / 进程增量 6 s」的假象；这台机器 95% 的 CPU 在内核态，必须 `kernel + user` 一起算。
- 反复启动测试会留下没被清掉的旧实例（本轮留下一个已烧 145 s 的进程），
  逐线程/逐进程读数会互相污染；每次量之前先确认同名的进程数为 0。
## 7. 追加更正：DOM 可见性判据不可信，门控必须交给原生窗口

§6 的修法里写了「界面按窗口可见性门控」。收尾复测把这个说法也推翻了。

第一版门控用 `document.visibilityState !== "hidden" && document.hasFocus()`，
在有快照的条件下量到隐藏启动 8 s 窗口 0.16 s，当时记为「门控生效」。为了排除
30 分钟 TTL 的掩护，把 `temp-files.json` 挪走再测一次（等于从没扫过）：

| 条件（都是 release 产物、`--autostart`、无窗口） | 12 s 窗口 CPU | 快照是否被重建 |
| --- | --- | --- |
| 快照存在且新鲜 | 0.16 s | 否 |
| **快照被挪走（TTL 无从掩护）** | **11.45 s** | 否 |

快照没被重建、CPU 却烧了 11.45 s——说明走盘确实起来了，只是 12 s 内没扫完
（全量要 186 s）。也就是说：隐藏启动时 WebView2 仍报
`visibilityState === "visible"`、`hasFocus() === true`，前端那两道判据一道都没挡住。
第一次的 0.16 s 是后端 TTL 挡的，功劳记错了人。

修法（Alpha2 重打包）：`scan_temp_files` 收 `AppHandle`，非强制时用
`get_webview_window("main")` 的 `is_visible()` / `is_minimized()` 裁决，不在眼前
直接回快照；新增 `window_on_screen` 命令供界面每 15 s 对表；真扫线程降
`THREAD_PRIORITY_BELOW_NORMAL`，避免和前台抢时间片。前端 hook 改以原生读数为准，
初值取 `false`（启动那刻还没问过）。

教训：**任何「用户是不是在看」的判断，DOM 只能当提示，不能当依据。** WebView2
在窗口被隐藏时不更新可见性状态，脚本里量到的一切都还是「可见」。