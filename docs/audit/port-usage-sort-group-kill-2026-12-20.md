# 端口占用：表头排序 / 按进程聚合 / 结束占用进程 设计与取证记录

- 版本：Dockio 1.0.7-Alpha5
- 日期：2026-12-20
- 范围：在 Alpha4「端口占用」只读列表上补三件事——表头点击排序、按进程聚合视图、结束占用进程（写操作）。
- 取证方式：`dist` + 无头 Edge 离屏渲染（`Page.addScriptToEvaluateOnNewDocument` 注入 IPC 桩，桩内模拟 `terminate_port_owner`），被测机桌面上没有起任何窗口；写路径用后端单测在一次性子进程上实杀验证。

## 1. 为什么是这三种形态

| 需求 | 选用的形态 | 否掉的形态与理由 |
| --- | --- | --- |
| 排序 | 表头单元本身就是按钮，点一下升、点两下降、点三下回默认，尾部箭头指示状态 | 否掉「表头旁挂一个排序下拉」：多一个控件、多一次点击，且下拉里还要再写一遍列名；否掉「只做升/降两态」：需要第三下能回到「监听优先 + 端口升序」这条默认读法，否则用户只能靠刷新复位 |
| 看「谁占得多」 | 同一分段内切换第二视图「按进程」，独立表头（进程 / 端口数 / 监听 / 已连接 / 端口示例） | 否掉「在端口表里加一列进程合计」：474 行里每行重复同一个合计数，且无法回答「哪个进程占最多」；否掉「新开一张工具卡」：同一个问题（谁占着端口）不该换层 |
| 结束占用 | 点行 → 表格上方出现一条动作条（选中描述 + 风险句 + 结束进程按钮 + 取消选择），复用既有 `ConfirmButton` 两步确认 | 否掉「每行一个结束按钮」：474 行就是 474 个危险按钮，还会挤出第 6 列把文本列压窄；否掉「新造确认弹层」：项目里已有两步确认控件，同一语义只允许一种样式 |

## 2. 排序

- 状态只有一份：`{ key, dir }`，`key ∈ port / proto / addr / owner / state`。
- 三态循环：`asc → desc → 无`。第三下不是「再升序」，而是清空排序，回到后端原序（监听优先 → 端口升序）。依据：默认序是这一页既有的读法，用户点三下通常是想「看回原样」。
- 比较用 `portStateRank`（监听 0 / 已连接 1 / 其他 2）把状态转成可比值；所有 key 平局时回落本地端口号，避免同 key 行在两次点击间抖动。
- 箭头的无语义态也用得上：未排序时箭头 `opacity-30` 常显，是「这列可以点」的唯一提示，不额外画图标。
- 表头按钮带 `title`「点击排序：升序 → 降序 → 默认」，并把状态写到 `data-sort="asc|desc|"`，供探针直读，不靠截图肉眼判断。

实测（1320×860，中文）：点首列 → 首行 53、`sorted=["本地端口:asc"]`；再点 → 首行 61234、`desc`；第三点 → 首行回到 53、`sorted` 为空。

## 3. 列宽只有一个声明处

六条模块级常量（`PORT_COL_PORT / PROTO / STATE / ENDPOINT / OWNER / SAMPLE`），表头、端口行、聚合行三处都读同一常量。固定列给「该列最长合法值 + 内距」，比例列吃剩余宽度：

| 列 | 声明 | 依据 |
| --- | --- | --- |
| 本地端口 / 端口数 | `w-[72px]` | 端口最长 5 位；聚合视图的「端口数」是一位到三位数，共用同一格宽让两个视图的左缘对齐 |
| 协议 / 监听 | `w-[52px]` | `TCP`/`UDP` 三字符；聚合视图的「监听」是个位数计数，共用一格 |
| 状态 / 已连接 | `w-[84px]` | 中文「监听/已连接」与英文 `Listening`/`Connected` 都要容下（英 67.5px），共用一格 |
| 地址 | `flex:0.85` | 监听态只有 `0.0.0.0` / `::`，已连接态是「本地 → 远端:端口」，长度可变，只能按比例 |
| 所属进程 | `flex:1.15` | 进程名长度差异最大，给最大的一份；PID 压在同一行右侧 |
| 端口示例 | `flex:1.6` | 聚合视图里是「:51234  :51236  :51240」这类可变长串，前 5 个之后收口为「另有 N 个」 |

实测表头与首行逐列 x / 宽完全重合（RL11）：`310·72 / 394·52 / 458·289.8 / 759.8·392.2 / 1164·84`；1024 档聚合视图 `310·161.4 / 483.4·72 / 567.4·52 / 631.4·84 / 727.4·224.6`，均 `clipped:false`、`tableOverflowX:0`、`pageOverflowX:0`。

## 4. 按进程聚合

- 分组键是 **PID**，不是进程名：同名多实例（chrome 的多个 PID）必须分开，否则「结束」会指向一个不存在的对象。
- 每组记录 `{ pid, process, rows, count, listen, established, ports(去重升序), terminable }`；`terminable = 组内任一行可结束`。
- 计数恒等：`Σ 组端口数 = 端口视图总条数`。实测 17 组求和 = 25 = 端口行数，两侧计数行同时可读（「共 17 个进程，占用 25 个端口」）。
- 默认排序：端口数降序 → 监听降序 → 名称，回答「谁占得最多」；点表头按 `count / listen / process` 走同一套三态循环，平局回落端口数降序。实测点「端口数」一次 → 首组计数 1（升序生效）。
- 端口示例前 5 个、超出给「另有 N 个」：一行能说完「占哪些端口」的自我介绍，又不把行撑成两行。
- 过滤沿用同一搜索词：筛选生效时计数行追加「匹配 N 个进程」，并补一句「没有匹配的进程」空态，表格边框不塌。
- 聚合行高 36px（单行文本，无徽章），端口行 41px（含状态徽章）。两个数都是内容算出来的，没有拉平成同一个数。

## 5. 结束占用进程

### 5.1 保护名单只存后端

`PortEntry.terminable` 由后端在 `query()` 末尾统一赋值：

```
pid != 0 && pid != 当前进程 && 进程名非空 && !PROTECTED.contains(名字小写)
```

`PROTECTED`（system / registry / idle / memory compression / secure system / smss / csrss / wininit / winlogon / services / lsass / svchost）只在 `port_usage/mod.rs` 里存在一份，前端不复制、不做二次判断——按钮能不能点完全由后端字段决定，避免两处漂移。

`svchost.exe` 一律不给入口，理由写在代码注释里：它承载的多个服务各自持有端口，界面无法说清结束它会停掉哪一个。

### 5.2 确认必须说清三件事

动作条的风险句固定在描述第二行：「结束后该程序立即退出，未保存的数据会丢失，无法撤回。」（英文：`The process exits immediately; unsaved work is lost and this cannot be undone.`）三句分别对应「会发生什么 / 影响谁 / 能不能撤回」。被拒时按钮不出现，同一位置改说明原因：`系统关键进程或服务宿主，不提供结束入口。` / `该行没有归属进程，无法结束。`

二次确认复用 `ConfirmButton`（`结束进程` → `确认结束` / `取消`），武装态不弹窗、不遮表格。

### 5.3 写路径的五条守卫

`terminate_owner(pid, expected_process)`：

1. 拒 PID 0 与自身 PID；
2. 用当前进程名快照比对，名字空 → 「PID 已经退出」；
3. 名字不匹配 → 「PID 已被别的进程复用，请刷新后再看」（防 PID 在两次刷新之间被复用）；
4. 命中 `PROTECTED` → 拒；
5. `OpenProcess(PROCESS_TERMINATE)`，错误码 5 → 权限不足提示、87 → 已退出；`TerminateProcess(handle, 1)` 后 `CloseHandle`。

杀完必须回读：先记 `ports_before`，杀后 `sleep 300ms`（内核异步拆 socket，立即读会误报 0 释放），再查 `ports_after`。界面只报实际差值 `freed = max(0, before - after)`，不假设「杀了一定释放」。

### 5.4 实测

后端单测：`cargo test --bin dockio port_usage` → 10 passed（含三条拒绝类）。实杀验证（`#[ignore]`，一次性子进程）：

```
killed pid=32152 process=powershell.exe ports_before=0 ports_after=0
test result: ok. 1 passed
```

离屏取证（IPC 桩）：选中 `chrome.exe` PID 6620 → 动作条 + 按钮；武装 → `确认结束 / 取消`；确认 → 提示「已结束 chrome.exe（PID 6620），释放 3 个端口」，聚合组 17 → 16、端口 25 → 22，桩记录 `{pid:6620, process:"chrome.exe", before:3}`；改选 `svchost.exe` PID 4332 → 无按钮 + 拒绝说明，且上一条结束提示被清空（避免旧结果冒充当前操作）。

## 6. 双语文案

- 中文用「结束进程」而不是「杀掉」，与 Windows 任务管理器的说法一致。
- 英文避开单复数陷阱，计数改成标签式表述：`Selected chrome.exe · PID 6620 · ports 3 (listening 0)`、`Processes 17 · ports 25`、`Ended chrome.exe (PID 6620) · released ports 3`、`25 entries · 19 listening · 5 connected · other states 1`。
- 两语言键集合必须一致（本轮各 22 个新键 + `portsHint` 改写）。

## 7. 实测总表

| 场景 | 读数 |
| --- | --- |
| 1320 默认（zh） | 表宽 972、行高 41、表头 33、overflowX 0；表头与行逐列重合 |
| 排序三态（zh/en） | 升序首行 53 / 降序首行 61234 / 第三下复位 |
| 聚合（zh） | 17 组 = 25 行、组行 36px、列 285.2/72/52/84/396.8、无裁切 |
| 聚合排序（en） | 点「端口数」升序 → 首组计数 1 |
| 选中 / 武装 / 结束（zh+en） | 动作条 + 风险句 + 按钮；结束提示 + 组数递减 |
| 被拒（zh+en） | svchost 无按钮 + 原因说明 |
| 1024×640 聚合（zh/en） | 表宽 676、列 161.4/72/52/84/224.6、overflowX 0 |

证据图：`%TEMP%\dockio-a5\a5-{zh,en}-*.png`（默认 / 排序升 / 排序降 / 聚合 / 聚合排序 / 选中 / 武装 / 结束 / 被拒 / 1024 聚合）。

## 8. 边界与未做

- 不提供批量结束、不做进程树结束（结束父进程不会连带子进程）。
- 不记忆排序选择（跨会话回默认序）；聚合视图同样不记忆。
- 结束动作不可撤销，本轮不提供撤销入口，只提供「结束后回读实际释放数」。
- 结束失败只回显后端原因，不自动重试（避免重复杀）。
- 本机已安装仍是 `1.0.6-Alpha6`，Alpha4/Alpha5 均未覆盖安装。

## 9. 代码位置

- 后端：`src-tauri/src/modules/port_usage/mod.rs`（`PROTECTED`、`TerminateOutcome`、`terminate_owner`、`PortEntry.terminable`、10 个单测）；桥接 `terminate_port_owner` 在 `src-tauri/src/bridge/mod.rs`，注册在 `src-tauri/src/main.rs`。
- 前端：`src/bridge/tauri.ts`（`terminable`、`TerminateOutcome`、`terminatePortOwner`）；`src/pages/Tools.tsx`（`PORT_COL_*`、`SortHeader`、排序 / 视图 / 选中 / 结束）；`src/i18n/locales/{zh-CN,en-US}.ts` 的 `ports*` 文案。
