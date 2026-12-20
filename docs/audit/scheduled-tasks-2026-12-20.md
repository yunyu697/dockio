# 计划任务页纳入写操作外壳（Alpha4）离屏读数

日期：2026-12-20 · 版本 1.0.8-Alpha4 · 机器 MS-7B18 · 1320×860 / 1024×640

## 1. 本轮做了什么

计划任务页此前是「行里挂启用/禁用/运行三个按钮 + handler 直接 `setError(String(e))`」，所有者一律显示为「当前用户」（凭空猜），且真机只读到 100 条。本轮把页面并入统一写操作外壳，并把条数与所有者的口径修成真相。

- 后端 `set_enabled` / `run_now` 改为返回 `Result<_, TaskWriteFailure { code, detail }>`，`code` 五值：`denied | not_found | invalid_path | disabled | failed`（`0x80070005` / `0x80041305`→denied，`0x80070002/3`、`0x8004130F`、`0x80041309`→not_found，其余 failed）。写入前先 `open()` 取任务，写后 `task_state()` 回读，`disabled` 状态下 `run_now` 直接回 `disabled` 而不是把 Rc 串抛给界面。
- 新增 `owner` / `needs_admin`：`IRegisteredTask::GetSecurityDescriptor(TASK_ENUM_HIDDEN)` 取 SDDL 的 `O:` 字段，别名表（SY/BA/BU/AU/CO/LS/NS/TI/DA/LA）翻译，字面 SID 交 `user_profiles::lookup_account` 解析成账户名；SYSTEM / Administrators / TrustedInstaller / Local Service / Network Service 及 `NT SERVICE\`、`NT AUTHORITY\` 前缀判为 `needs_admin`。
- **真机暴露的旧缺陷（本轮修掉）**：`IRegisteredTaskCollection` / `ITaskFolderCollection` 是 1 基集合，原 `for i in 0..count` 让每个文件夹的第一条 `Item(0)` 失败后被 `continue` 吞掉。修前 `tasks: 100`（`\Microsoft` 读到 88），修后 `tasks: 220`、`machine-owned: 204`（`\Microsoft` 190），与 PowerShell `Get-ScheduledTask` 的 220 条完全对齐。同一处把 `GetTasks(0)` / `GetFolders(0)` 改为 `TASK_ENUM_HIDDEN = 1`，隐藏任务一并列出（根 20→21 条）。
- 前端计划任务页改成 `write-shell` 结构：行只做选中（`data-task-row`），行内零按钮；视图头挂 `data-task-count`「共 N 项」；动作条 `data-task-picked` 给出禁用 / 启用 / 运行三句后果 + 两步确认 + 取消选择；非管理员行追加 `data-task-admin` 所有者警告；第 4 列由「启用」改为「归属」，显示 owner，需提权时并一个锁图标。
- 写后**重指选中行**（不再清空选择），用 `taskWriteFailed` / `taskNotSettled` 区分「没生效」与「没落定」。
- 双语 i18n 各补 `taskCount`、三条后果、所有者警告、两条回执与五条失败码，删掉旧 `taskEnableWarn / taskDisableWarn / taskFailed / taskNotApplied / taskColEnabled`。

## 2. 离屏读数（headless Edge + dist + IPC 桩，独立 user-data-dir）

夹具由本机 Schedule.Service COM 递归导出 220 条（`%TEMP%\dockio-tasks\rows.json`），含真实 SDDL owner。全部状态 `pageOverflowX = 0`，`main` 滚动量 0（804/804、584/584），沟槽恒 10，`rowButtons = 0`。

| 状态 | main ch/sh | 行区 client/scroll | 动作条 | 按钮 | 回执 |
|---|---|---|---|---|---|
| 列表默认 | 804/804 | 557/12947 | — | — | 共 220 项 |
| 选中 DiskSpaceMonitor（本人） | 804/804 | 483/12947 | 972×66 | 禁用任务 / 立即运行 / 取消选择 | 三句后果 |
| 武装（点过禁用） | 804/804 | 483/12947 | 972×66 | 确认禁用 / 取消 / 立即运行 / 取消选择 | — |
| 确认后 | 804/804 | 459/12947 | 972×66 | **启用任务** / 取消选择 | 「已禁用 DiskSpaceMonitor」，选中仍在该行 |
| 选中 AMDInstallLauncher（Administrators） | 804/804 | 467/12947 | 972×82 | 禁用任务 / 立即运行 / 取消选择 | 额外一行所有者警告 |
| 桩返回 denied | 804/804 | 443/12947 | 972×82 | 同上 | 「操作未生效：需要管理员权限，当前会话改不了这个任务（Access is denied.）」，列表不翻转 |
| 立即运行 | 804/804 | 459/12947 | 972×66 | 禁用任务 / 立即运行 / 取消选择 | 「已触发 ExplorerHealthMonitor，回读状态：运行中」 |
| 1024 选中 | 584/584 | 223/12947 | 676×82 | 禁用任务 / 立即运行 / 取消选择 | 动作条换行，无页面滚动 |

英文同构：`220 entries`、`Disable task / Confirm disable / Cancel / Run now / Confirm run / Clear selection`、`Disabled DiskSpaceMonitor`、`Nothing changed: needs administrator rights; this session cannot change the task（Access is denied.）`、`Started ExplorerHealthMonitor · state read back: Running`；英文动作条同宽下高 98，行区收到 451 / 213，仍无页面滚动。

## 3. 真机覆盖情况

本机 `MS-7B18\Tyler Zhang` 非管理员。

- **已真机验证**：220 条枚举与 PowerShell 一致；所有者 / `needs_admin` 是活数据（`\CreateExplorerShellUnelevatedTask | owner=Administrators`、`\DiskSpaceMonitor | owner=Tyler Zhang | needs_admin=false`）；一次性任务写入路径全绿（`disabled: applied=true, state_after=Disabled`、`ran: state_after=Running`，测试自建自删）。
- **未真机验证**：机器归属任务（SYSTEM / Administrators）的写入成功路径，需要管理员会话。该成功态证据来自离屏桩回放，与端口页、服务页、防火墙页、启动项页口径一致。
- 探针桩不校验真实 ACL，所以「界面全绿」只证明交互与文案，不证明提权成功。
- 只读口径：220 是**当前账户能枚举到的**条数；别的账户看到的可能更少，界面不声称「系统共 220 条」。

## 4. 遗留

- 覆盖安装未做：本机仍是 Alpha2，Alpha4 安装包只出包留档。
- 220 行一次渲染（list scrollHeight 12947），长列表滚动性能未测，未上虚拟滚动。
- `source-icon-legacy.png` 仍在工作区未跟踪，去留未定。
