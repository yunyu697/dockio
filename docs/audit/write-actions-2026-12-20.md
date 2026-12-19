# 三处轻写操作收口：结束进程 / 计划任务启停与运行 / 电源方案切换 设计与取证记录

- 版本：Dockio 1.0.7-Alpha6
- 日期：2026-12-20
- 范围：把 Alpha4/Alpha5 只读的「后台进程与服务」「计划任务」「电源方案」三页升到轻写档（第一档：可做、可撤回说明、两步确认）；同时修掉两处真实读写缺陷。
- 口径变更：此前「需要管理员权限」被当作不做某功能的理由；本轮起该理由作废。判据只剩两条——权限拿没拿到、后果说没说清。
- 取证方式：`dist` + 无头 Edge 离屏渲染（IPC 桩模拟四个新命令），桌面不起窗；写路径另用 `#[ignore]` 单测在本机真写（一次性子进程 / 一次性计划任务 / 电源方案切走再切回）。

## 1. 三档写操作与「四句话确认」

写操作按后果分三档，档位决定交互，不决定做不做：

| 档 | 判据 | 交互 | 本轮到哪一步 |
| --- | --- | --- | --- |
| 轻写 | 只影响一个已选对象，回滚成本低或无需回滚（切回原样即可） | 行外动作条 + 两句风险句 + 两步确认 | 本轮完成：结束进程、计划任务启停/立即运行、电源方案切换 |
| 中写 | 会改动多处或需要重启宿主程序才能生效 | 动作条 + 常显「需要管理员」标记 + 两步确认 | 未做 |
| 重写 | 不可撤回、跨对象（删除、卸载、分区） | 强确认（按住到进度圈闭合，或输入对象名），时长阈值必须写进设计稿登记，不许临场自估 | 未做（删除类已定：默认进回收站，永久删除走强确认） |

每条确认必须说清四句：**会发生什么 / 影响谁 / 能不能撤回 / 需要什么权限**。本轮四条风险句逐句对应：

| 动作 | 发生什么 | 影响谁 | 能不能撤回 | 权限 |
| --- | --- | --- | --- | --- |
| 结束进程 | 该程序立即退出 | 该进程内未保存的编辑与传输 | 不能，无法撤回 | 其它用户/受保护会话下的进程需管理员，没有权限时 Windows 直接拒绝 |
| 禁用任务 | 不再按触发条件自动运行 | 依赖该任务的备份/更新等排程 | 能，本页可重新启用，排程保留 | 系统任务需管理员 |
| 启用任务 | 按它自己的触发条件自动运行 | 可能在你不在场时启动程序 | 能，可再禁用 | 系统任务需管理员 |
| 立即运行 | 立刻启动一次 | 该任务指向的程序/脚本 | 只能等它自己结束，面板不提供终止 | 系统任务需管理员 |
| 切换电源方案 | 屏幕、睡眠、性能档位按新方案 | 整机功耗与响应 | 能，随时切回原方案 | 受组策略锁定时切换不生效（回读会发现） |

## 2. 权限不足不是死键，是待提升态

- `terminable=false`（系统关键进程）与「需要管理员」是两种不同的东西：前者**永不提供**入口，因为界面说不清结束它会停掉什么（`svchost.exe` 承载多个服务各自持有端口）；后者**提供**入口，只是执行会被系统拒绝并回显原因。
- 被拒时的写法：动作条保留、按钮保留，结果行走后端原文（例如 `需要以管理员身份运行`），不把按钮变灰当成「不存在」。
- 强确认的时长、阈值这类数值一律来自设计稿登记（DPP §7.15 RL21/RL22），代码里不出现「手感值」。

## 3. 本轮修复的两处真实缺陷（都是「门禁绿、真机不通」）

这两处此前只被 IPC 桩验证过界面，从未连通过真实系统，属于「桩验证了界面，没验证后端能不能连上系统」：

| 缺陷 | 症状 | 根因 | 修法 |
| --- | --- | --- | --- |
| 电源方案列表恒为空 | 真机上 `query_power_schemes` 返回 0 条，页面永远走空态 | `PowerEnumerate` 的**取长度那一趟**返回 `ERROR_MORE_DATA(234)` 而不是 `S_OK`，代码 `err != ERROR_SUCCESS → break`，循环在第一条就退出 | 取长度趟接受 `ERROR_SUCCESS` 或 `ERROR_MORE_DATA`，并补 `ERROR_NO_MORE_ITEMS` / `size == 0` 收口，避免死循环 |
| 计划任务列表恒为空 | `CoCreateInstance` 返回 `REGDB_E_CLASSNOTREG (0x80040154)` | 硬编码的 CLSID 记错了：`{0f87369f-a4e5-4cf7-bd36-4847a0d09e82}` 本机未注册 | 改为从注册表读到的真值 `HKCR\Schedule.Service\CLSID = {0f87369f-a4e5-4cfc-bd3e-73e6154572dd}`（InprocServer32 `taskschd.dll`），注释写明取值来源 |

结论写进规范：只读页也必须有一条「真机读到数据」的取证，桩数据只能证明界面能画，不能证明系统被连上。

## 4. 共享守卫与写路径

### 4.1 一个守卫模块

`core/kill.rs` 是端口页与进程页共用的结束逻辑：`PROTECTED` 名单、`process_names()`（Toolhelp 快照）、`is_terminable()`、`guard(pid, expected)`、`terminate()`、`wait_until_gone(pid, budget, step)`。

`guard` 拒五类：PID 0、自身 PID、名字为空（已退出）、名字与实时快照不符（PID 已被复用）、命中保护名单。名单与判断只存后端一份，前端只读 `terminable` 字段。

### 4.2 三条写路径都必须回读

| 命令 | 写之前 | 写 | 写之后 |
| --- | --- | --- | --- |
| `terminate_process(pid, process)` | 快照比对 PID+名字 | `OpenProcess(PROCESS_TERMINATE\|PROCESS_QUERY_LIMITED_INFORMATION)` → `TerminateProcess` | `wait_until_gone(3000, 50)`，只报 `gone` 与真实等待毫秒 |
| `set_scheduled_task_enabled(path, enabled)` | 重扫整树找到该任务、读 `Enabled` | `IRegisteredTask::SetEnabled`（注意：windows 0.61.3 里没有 `put_Enabled`，写错会 E0599） | 重扫回读 `enabled_after` / `state_after`，`applied = 回读 == 请求` |
| `run_scheduled_task(path)` | 禁用态先拒「需先启用」 | `IRegisteredTask::Run` | 重扫回读 `state_after`（实测 `Running`） |
| `activate_power_scheme(guid)` | `PowerGetActiveScheme` 记 `active_before`，已是活动方案直接拒 | `PowerSetActiveScheme(None, Some(&guid))`，错误码 5 → 需管理员 | 再读一次活动方案，`applied = after == wanted` |

`applied=false` 不等于失败：切换被组策略锁定、任务被系统保护时，界面如实说「已发出请求，但回读仍是原样」，不让「成功」冒充结果。

### 4.3 真机实写证据（`#[ignore]`，跑完自还原）

```
# 电源：切到「卓越性能」再切回
activated 卓越性能 before=381B4222-F694-41F0-9685-FF5BB260DF2E after=E9A42B02-D5DF-448D-AA00-03F14749EB61 applied=true
test result: ok. 1 passed

# 计划任务：建一次性任务 → 禁用 → 拒运行 → 启用 → 运行 → 删除
disabled: TaskStateOutcome { path: "\\Dockio Probe Task", enabled_before: true, enabled_after: false, state_after: "Disabled", applied: true }
ran: TaskRunOutcome { path: "\\Dockio Probe Task", state_after: "Running" }
test result: ok. 1 passed

# 进程：一次性 powershell 子进程
ended pid=10208 process=powershell.exe gone=true waited=50ms
test result: ok. 1 passed
```

全量单测：`cargo test --bin dockio` → **33 passed / 0 failed / 3 ignored**。

## 5. 界面：为什么是「行外动作条」

| 选择 | 依据 | 否掉的形态与理由 |
| --- | --- | --- |
| 行本身是按钮，选中后加常驻底色 + `data-picked` | 三页都是列表，选中是写操作的前置状态；与 Alpha5 端口页同一套读法 | 否掉「每行一个动作按钮」：进程页几十行、任务页几百行就是几百个危险按钮，还把文本列挤窄 |
| 动作条固定在列表上方（计数行之下、表格之上） | 选中和动作同屏可见，不需要滚动到行尾；行被滚动出视野时动作条仍在 | 否掉「行内展开」：表格行高会跳、且窄窗口里行内放不下两个按钮 |
| 复用 `ConfirmButton` 两步确认 | 同一语义只允许一种样式（Alpha5 已定） | 否掉新造弹窗：会遮住被操作对象本身 |
| 只有破坏性动作用 `btn-danger`，`立即运行` 用 `btn-secondary` | 颜色是危险度信号，不是「能点」的信号 | — |
| 结果行 `data-proc-msg` / `data-task-msg` / `data-power-msg` 挂在动作条上方，改选时清空 | 防止上一条结果冒充当前选择的结果（RL21） | 否掉 toast：会飘走，回读结果需要停在原地看 |

### 5.1 选中态必须跟着回读走

电源页切完之后，列表重新拉取，动作条里的选中对象**重新指向新列表中的同一 GUID**，而不是保留切换前的旧快照。否则动作条会继续提供「设为活动方案」——那个方案此刻已经是活动方案。实测切完后动作条自动变成「已选择 高性能 / 这已经是当前活动方案，无需切换。」

### 5.2 实测总表

| 场景 | 读数（1320×860） |
| --- | --- |
| 进程页默认（zh/en） | 8 行，无动作条，`pageOverflowX 0` |
| 选中 chrome.exe PID 6620（zh/en） | 动作条 = 描述 + 风险句 + `结束进程` + `取消选择`，`barButtons ["结束进程","取消选择"]` |
| 两步确认（zh/en） | 武装态 = `确认结束` + `取消` |
| 结束成功（zh/en） | 行数 8 → 7，`msg` = 「已结束 chrome.exe（PID 6620）」/ `Ended chrome.exe (PID 6620)` |
| 选中 svchost.exe PID 1372（zh/en） | `barButtons ["取消选择"]` + 「系统关键进程或服务宿主，不提供结束入口。」 |
| 计划任务（zh/en） | 5 行；表头与行逐列 x 完全重合 `309 / 725 / 1037 / 1159`，`same:true` |
| 选中已启用任务（zh/en） | 动作条 = `禁用任务` + `立即运行` + `取消选择`；风险句是「禁用后……」 |
| 禁用 → 启用 → 立即运行（zh/en） | 状态列 `就绪 → 已禁用 → 就绪 → 运行中`；`msg` 依次「已禁用…」「已启用…」「已触发…，回读状态：运行中」 |
| 电源页默认（zh/en） | 4 行，活动行标「活动」；表头与行 x 重合 `309 / 817 / 1149` |
| 选中非活动方案（zh/en） | 动作条 = 「切换后立即生效…随时可切回原方案」 + `设为活动方案` |
| 切换成功（zh/en） | 活动行移到所选项；`msg` = 「已切换到 高性能」；动作条自纠为「这已经是当前活动方案，无需切换。」 |
| 1024×640（zh/en） | 列宽 `309·200 / 521·320 / 853·110`，表头与行仍重合，`pageOverflowX 0`，动作条改为两行且按钮不换行挤压 |

证据图：`%TEMP%\dockio-a6\a6-{zh,en}-{proc,task,power}-*.png`（默认 / 选中 / 武装 / 结果 / 被拒 / 1024 窄窗）。

## 6. 双语文案

- 中文沿用 Windows 自己的说法（结束进程 / 启用 / 禁用 / 立即运行 / 活动方案）。
- 英文避开单复数：`Ended chrome.exe (PID 6620)`、`Selected svchost.exe · PID 1372`，不用 `1 processes`。
- 两语言键集合一致：本轮新增 44 个键（`proc*` 12 / `power*` 11 / `task*` 21），并改写三页副标题——原文写「只读列出…不启动、不禁用」，与现在的行为矛盾，必须同步。
- 第四句「需要什么权限」补进四条风险句（`procKillWarn`、`powerActivateWarn`、`taskEnableWarn`、`taskDisableWarn`）：原先只有前三句，「需要管理员」只写在文档表格里，界面上用户看不到。补后句子变长，必须重拍证据并核两档宽度下动作条仍两行内、`pageOverflowX = 0`、表头与行列表格线不位移（1320/1024 实测均 same:true）。权限句按真实情形写，不统一写「需要管理员」：结束本会话进程不需要，其它会话/系统级才需要；切换当前用户电源方案不需要，被组策略锁定会失败并回显原方案；改系统自带计划任务需要，普通账户被拒。

## 7. 边界与未做

- 进程页：不提供批量结束、不结束进程树；「服务」分段仍是只读（服务启停属中写，需要另定交互）。
- 计划任务：不提供删除、不新建任务、不改触发器（删除属重写档）。
- 电源方案：不新建、不删除、不改方案内部设置（如超时时间），只切活动方案。
- 三页都不记忆选择；刷新后回到未选中态。
- 本机安装仍是 `1.0.6-Alpha6`；Alpha4/5/6 均未覆盖安装。

## 8. 代码位置

- 后端：`src-tauri/src/core/kill.rs`（新建，守卫 + 4 单测）、`core/mod.rs`、`modules/port_usage/mod.rs`（改调共享守卫）、`modules/processes/mod.rs`（`terminable`、`terminate_process`）、`modules/power_schemes/mod.rs`（`activate`、`parse_guid`、`active_guid` + 枚举修复）、`modules/scheduled_tasks/mod.rs`（`connect`、`lookup`、`set_enabled`、`run_now` + CLSID 修复）。
- 桥接：`src-tauri/src/bridge/mod.rs` 四个命令；注册在 `src-tauri/src/main.rs`。
- 前端：`src/bridge/tauri.ts`（四个类型 + 四个 invoke）、`src/pages/Tools.tsx`（三视图选中行 / 动作条 / 结果行 / `data-*` 钩子）、`src/i18n/locales/{zh-CN,en-US}.ts`。
