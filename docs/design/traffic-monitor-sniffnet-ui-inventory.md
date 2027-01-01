# 流量监控（Sniffnet）原版界面功能全量拆解与 Dockio v1 缺口映射

取证基线：Sniffnet 源码 `b444a62`（Merge PR #1378 `pcap-stdio`），MIT OR Apache-2.0。以下每项均以该提交的界面代码、消息枚举与判定逻辑为准；Dockio 现有设计稿为 `docs/design/traffic-monitor-v1.html`（提交 `7f6ae0d`）。

结论先行：**v1 设计稿不能直接进入实现，但原因不是“做了原版没有的东西”，而是原版基线功能漏了**。原版是功能基线，不是功能上限：v1 漏掉了进程归属、服务/协议三分、三种捕获源、BPF 过滤、PCAP 导出设置、完整通知模型和设置页等基线项；同时 v1 也做了不少合理增强，例如连接表进程列、连接趋势与风险卡、报告导出、系统通知/托盘角标/已读等。本文件先拆全原版基线，再逐项给出 Dockio v2 的保留、适配、裁剪、挂账与增强意见；**原版没有不是删除增强项的理由，关键是增强必须有真实后端落点、不能伪装成原版能力**。

---

## 1. 先回答：原版的“进程归属”到底是什么

### 1.1 进程（Program）的显示位置与生效范围

原版进程归属由 `ProgramLookup` 完成，键是 `(本地端口, 传输协议)`，通过 `listeners::get_process_by_port` 查询本机进程；旧进程归属有 60 秒有效期、失败会重试（`src/networking/types/program_lookup.rs:21-33, 88-133, 135-194, 249-257`）。

进程对象只有三类（`src/networking/types/program.rs:5-49`）：

| 形态 | 含义 | 界面显示 |
| --- | --- | --- |
| `Program::NamePath((name, path))` | 已识别进程 | 显示进程名；悬停提示完整路径；用可执行文件路径取程序图标 |
| `Program::Unknown` | 未识别/查不到 | `?` |
| `Program::NotApplicable` | ARP、ICMP、IGMP 等无端口协议 | `-` |

**原版没有 PID 字段**，也不显示进程 ID。要显示 PID 需要 Dockio 后端额外暴露，不属于原版能力。

进程归属只对实时网卡（Device）来源启用；导入的 PCAP 文件、IPFIX Collector、stdin 都不做进程查询，整列/整个筛选入口在界面上隐藏（`src/gui/sniffer.rs:1175-1200`；`src/networking/types/capture_context.rs:389-394`）。

### 1.2 原版里 Program 出现在哪里

| 位置 | 具体表现 | 出处 |
| --- | --- | --- |
| 概览页第三列排行 | Hosts / Services / **Programs** 三列并排；Programs 仅在实时网卡来源显示，最多 Top 30 | `src/gui/pages/overview_page.rs:88-113` |
| 连接详情 | 非无端口协议且处于实时网卡来源时，显示 `Program` 字段（进程名），不是每行连接表都显示 | `src/gui/pages/connection_details_page.rs:210-226` |
| Inspect 过滤器 | 附加筛选行里显示 `Program:` 组合框，可选已识别程序过滤连接 | `src/gui/pages/inspect_page.rs:333-340, 369-375` |
| 收藏与通知 | Programs 可加星收藏；收藏项有流量时可触发 `FavoriteTransmitted` 通知；数据阈值通知只展开 Hosts 与 Services，不展开 Programs | `src/gui/pages/overview_page.rs:134-185`；`src/notifications/notify_and_log.rs:82-107`；`src/gui/pages/notifications_page.rs:391-450` |

**重要偏差：原版连接表（Inspect）没有 Program 列。** 原版固定七列是源 IP、源端口、目的 IP、目的端口、协议、服务、数据（`src/report/types/report_col.rs:18-39`）。用户记得“原版能看到连接属于哪个进程”，对应的是概览 Programs 排行、连接详情 Program 字段和 Program 过滤。Dockio v2 建议在实时网卡来源下给连接表增加“程序”列（详见 §4.3），这是 Dockio 增强，必须与原版功能分开标注。

### 1.3 三个概念必须拆开

| 概念 | 来源 | 例子 | 原版界面落点 |
| --- | --- | --- | --- |
| 协议 Protocol | 报文网络层/传输层协议 | TCP、UDP、ICMP、ARP | Inspect 协议列/协议过滤；重复使用 `protocol` |
| 服务 Service | 按端口推断的应用层服务 | HTTPS、HTTP、DNS、SSH | Inspect 服务列/服务过滤；概览 Services 排行；可收藏；通知 |
| 程序 Program | 本机进程归属 | chrome.exe、Telegram、`?`、`-` | 概览 Programs 排行；连接详情；Inspect 程序过滤；可收藏；通知 |

v1 用一列“应用”同时表达协议和应用服务，必须拆成“协议”“服务”“程序”三个独立概念。

### 1.4 各捕获源能力矩阵（决定界面哪些控件显示）

来自 `src/networking/types/capture_context.rs:354-394, 479-500`：

| 能力 | Device（实时网卡） | File（PCAP 文件） | IPFIX Collector | Stdin（CLI 管道） |
| --- | --- | --- | --- | --- |
| 捕获准备入口 | 有 | 有 | 有 | 仅 CLI stdin |
| BPF 过滤 | 支持 | 支持 | 不支持，隐藏整个过滤组 | 支持（CLI） |
| 导出 PCAP | 支持（设置导出路径） | 不支持，隐藏 | 不支持，隐藏 | 不支持 |
| 进程 Program 归属 | 支持 | 不支持，隐藏 | 不支持，隐藏 | 不支持 |
| 实时速率图 | 支持 | 不支持 | 支持 | 支持 |
| 延迟测量 / Ping | 支持 | 不显示 | 不显示 | 不显示 |
| IPFIX Exporter 信息 | 不显示 | 不显示 | 支持，显示选择器/字段 | 不显示 |

---

## 2. 原版 UI 功能全量清单

处置口径：**保留**＝原版功能与交互直接保留，只换 Dockio 视觉；**适配**＝保留能力但接入 Dockio 全局能力或改成 Dockio 控件形态；**裁剪**＝与 Dockio 冲突或属于 Sniffnet 品牌形态、不纳入；**挂账**＝原版有但首期不做，必须在待办中留号，不得悄悄消失；**增强**＝原版没有、Dockio 在基线之上额外做的能力，必须在设计稿与实现说明中单独标注，并给出真实数据来源与交互落点。

### 2.1 准备页与捕获源

| ID | 功能 | 原版行为与细节 | 出处 | v2 处置 |
| --- | --- | --- | --- | --- |
| P1 | 捕获源三选一 | 选择 `Network adapter` / `Capture file` / `IPFIX collector`，下方内容随来源切换 | `initial_page.rs:109-169`；`capture_context.rs:479-500` | 保留 |
| P2 | 网卡卡片列表 | 每个网卡是可选卡片，显示名称/描述、地址行、链路类型相关信息；有实时迷你流量预览图；当前选中项高亮描边；列表可滚动；预览未就绪时显示沙漏加载态 | `initial_page.rs:173-230` | 保留（样式按 Dockio） |
| P3 | 来源相关控件显隐 | 只有 Device 显示导出 PCAP；IPFIX 隐藏 BPF 过滤组；File 支持 BPF 但不支持导出 | `initial_page.rs:54-60, 398-400`；`capture_context.rs:487-500` | 保留 |
| P4 | PCAP 文件来源 | 文件选择器选择抓包文件，显示文件名/路径，可清除；只读离线解析 | `initial_page.rs:151-169, 279-318` | 保留 |
| P5 | IPFIX Collector 来源 | 输入监听地址与端口，默认带初值；启动 UDP 监听收集 IPFIX 流记录 | `initial_page.rs:162-169, 319-353`；`capture_context.rs:130-155` | 挂账（二期） |
| P6 | BPF 过滤器 | 复选 `Filter traffic`，勾选后出现 `BPF:` 输入框；支持手写 BPF 表达式；空串/未勾选视为不过滤；过滤不通过时报 fatal error | `gui/types/filters.rs:6-33`；`initial_page.rs:355-390`；`capture_context.rs:65-70` | 保留 |
| P7 | 导出抓到 PCAP | 复选 `Export capture`，展开 `File name` 输入框与 `Directory` 目录选择器；只在 Device 来源显示；抓包开始后持续写入 | `initial_page.rs:393-450`；`gui/types/export_pcap.rs` | 保留 |
| P8 | 开始按钮与来源一致性 | `Start` 按钮在捕获源未选/不一致（如 File 未选文件、IPFIX 地址端口无效、Device 未选网卡）时禁用；Enter 可触发开始 | `initial_page.rs:63-105`；`sniffer.rs:1424-1434` | 保留 |
| P9 | 缺 Npcap 引导 | 原版没有专门的 Npcap 缺驱动页，驱动不可用时设备列表/捕获初始化失败，最终落在等待页 fatal error；Dockio v1 的“缺 Npcap + 下载/重试”是可保留的 Dockio 适配，不算原版功能 | `waiting_page.rs:41-45`；v1 `docs/design/traffic-monitor-v1.html` | 保留（Dockio 适配，注明来源） |

### 2.2 运行页框架与全局交互

| ID | 功能 | 原版行为与细节 | 出处 | v2 处置 |
| --- | --- | --- | --- | --- |
| R1 | 运行页顶栏 | 左返回/重置按钮（停止分析回准备页）；中间品牌 logo；右侧设置按钮；运行中额外显示冻结/继续和缩略图按钮；未运行用占位保持布局 | `header.rs:24-94, 96-231` | 适配（保留重置/暂停/设置；去掉品牌 logo 与缩略图按钮） |
| R2 | 运行页顶部三 Tab | `Overview` / `Inspect` / `Notifications`；当前 Tab 加宽并带图标+文字，非当前仅图标；Notifications 带未读数量徽标；Tab 由键盘 Tab/Shift+Tab 循环切换 | `tab.rs:32-108`；`sniffer.rs:1380-1422` | 保留 |
| R3 | 暂停 / 继续捕获 | 运行中点击暂停图标（或 Ctrl+Space）冻结当前视图与统计刷新，再点继续；按钮图标随状态切换 | `header.rs:190-231`；`sniffer.rs:1005-1010` | 保留 |
| R4 | 返回确认弹窗 | 运行时点返回/按 Ctrl+Backspace 先出确认弹窗；Enter 确认重置，Esc 取消 | `header.rs:96-118`；`sniffer.rs:1424-1443` | 保留 |
| R5 | 缩略图迷你窗 | 进入约小窗模式、拖拽移动、保留冻结/关闭/未读通知徽标，窗口位置持久化 | `header.rs:146-188, 233-263`；`sniffer.rs:817-862`；`thumbnail_page.rs` | 挂账（二期） |
| R6 | 设置弹窗 | 800×400 居中模态；内含 General / Notifications / Appearance 三 Tab；可从右上角设置按钮打开上次所在页，Ctrl+, 也可打开；Esc 或关闭按钮关闭 | `settings_notifications_page.rs:36-103`；`settings_style_page.rs:29-74`；`sniffer.rs:204-254` | 适配（保留弹窗；三个 Tab 按 §2.6–2.7 取舍） |
| R7 | 连接详情弹窗 | 1000×500 模态，由 Inspect 点击任意连接行打开；Esc/关闭按钮返回 | `connection_details_page.rs:49-154` | 保留 |
| R8 | 清空通知确认 | 通知页 Clear All 先确认；Enter 确认，Esc 取消 | `notifications_page.rs`；`sniffer.rs:1424-1443` | 保留 |
| R9 | 多语言/缩放/主题入口 | General 里选语言、缩放滑块 30%–300%、expanded view；Appearance 里选渐变与内置/自定义主题 | `settings_general_page.rs:130-246`；`settings_style_page.rs` | 裁剪（并入 Dockio 全局设置，不在流量监控重复做） |
| R10 | 全局快捷键 | Tab/Shift+Tab 切页；Enter 开始或确认弹窗；Esc 关弹窗/设置；Ctrl+Q 退出确认；Ctrl+T 缩略图；Ctrl+Space 暂停；Ctrl+, 打开设置；Ctrl+Backspace 重置；Inspect 中 Ctrl+←/→ 翻页；Ctrl+± 缩放 | `sniffer.rs:204-254, 689-698, 1380-1443` | Tab/Enter/Esc/Ctrl+Space/Ctrl+Backspace/Ctrl+←→ 保留；Ctrl+T 挂账；Ctrl+Q/Ctrl+± 适配 Dockio 全局快捷键 |

### 2.3 概览页（Overview）

| ID | 功能 | 原版行为与细节 | 出处 | v2 处置 |
| --- | --- | --- | --- | --- |
| O1 | 捕获源信息卡 | 显示当前设备/文件/IPFIX 的名称与地址信息；仅 IPFIX 显示 Exporters 下拉；显示当前生效的 BPF 过滤条件；Device 开启导出时显示 PCAP 输出完整路径 | `overview_page.rs:267-306`；`col_device` | 保留 |
| O2 | 数据表示切换 | 三单位 `bits / bytes / packets` × 两态 `totals / current rates`；切换是全局的，同时影响概览、排行、Inspect 数据列、详情 transmitted data、通知阈值单位 | `overview_page.rs:438-518`；`data_representation.rs:13-108` | 保留（放在概览信息区，不放准备页） |
| O3 | 入站/出站/丢弃环图 | 环图展示入站、出站，存在 dropped 数据时展示 dropped；配图例与当前单位数值 | `overview_page.rs:530-560`；`chart/types/donut_chart.rs` | 保留 |
| O4 | 实时流量速率图 | 双曲线展示入站/出站随时间变化（按当前数据表示）；离线 PCAP 无实时图；等待页首包前不显示 | `overview_page.rs:308-437`；`capture_context.rs:375-380` | 保留（PCAP 来源不显示实时图） |
| O5 | 三列 Top 30 排行 | Hosts / Services / Programs 三列并排；每列最多 30 条；每条显示图标（国旗/服务图标/程序图标）、名称、当前数值、相对最大值的迷你条；无数据时有空态文案 | `overview_page.rs:88-265` | 保留 |
| O6 | 三列排行的收藏与排序 | 每列列表头有“仅收藏”开关与三态排序按钮（默认 → 降序 → 升序 → 默认循环）；每条可点星标加入/移除收藏；收藏跨会话持久化 | `overview_page.rs:118-225`；`gui/types/favorite.rs`；`report/types/sort_type.rs:8-43` | 保留 |
| O7 | 排行条目跳 Inspect | 点击 Host 条目跳 Inspect 并套用 `domain + ASN + country` 条件；点击 Service/Program 套用 `=名称` 过滤；跳转后页面切到 Inspect | `report/types/search_parameters.rs:76-101`；`overview_page.rs` 条目事件 | 保留 |
| O8 | Programs 列显隐 | 仅 `program_lookup` 存在（实时网卡 Device）时渲染 Programs 列，否则整列不占位 | `overview_page.rs:109-113` | 保留 |
| O9 | 通知未读徽标 | Notifications Tab 上显示未读数量；缩略窗顶栏也有未读徽标 | `tab.rs:88-94`；`header.rs:249-258` | 保留（缩略窗部分随 R5 挂账） |

### 2.4 连接列表页（Inspect）

| ID | 功能 | 原版行为与细节 | 出处 | v2 处置 |
| --- | --- | --- | --- | --- |
| I1 | 七列连接表 | 固定列：源 IP、源端口、目的 IP、目的端口、协议、服务、数据；没有国家列、最近活跃列、程序列；按连接方向给整行文字着色（入站/出站），零流量行降低透明度；IP/服务超长截断 | `report/types/report_col.rs:18-124`；`inspect_page.rs:156-282` | 保留七列；是否加“程序”列见 §4.3 |
| I2 | 每列行内过滤 | 表头下方有逐列筛选输入行：源 IP、源端口、目的 IP、目的端口、协议、服务；数据列不可过滤；过滤即时作用于当前结果集 | `inspect_page.rs:156-245, 284-330`；`report_col.rs:114-124` | 保留 |
| I3 | 附加过滤组合框 | 国家（Country）、域名（Domain）、ASN、程序（Program，仅实时网卡来源）、IPFIX Exporter（仅 IPFIX 来源） | `inspect_page.rs:286-430`；`search_parameters.rs:10-37` | 保留（IPFIX Exporter 随 P5 挂账） |
| I4 | 收藏/黑名单过滤 | 两个独立开关：`only favorites`、`only blacklisted`；开启后与所有其他过滤条件叠加（AND） | `inspect_page.rs:388-430`；`search_parameters.rs:58-66` | 保留 |
| I5 | 数据列三态排序 | 只有 Data 列可点击切换排序：默认 → 降序 → 升序 → 默认；按当前数据表示（单位 + totals/rates）参与比较 | `inspect_page.rs:188-254`；`report/types/sort_type.rs` | 保留 |
| I6 | 过滤清除 | 任一过滤生效时出现带漏斗图标的清除徽标，一次清空全部搜索条件；没有过滤时不显示 | `inspect_page.rs:292-310, 640-654` | 保留 |
| I7 | 分页与结果统计 | 每页 30 条；底部显示 `Showing X–Y of N results`；左右箭头翻页；Inspect 激活时 Ctrl+←/→ 也可翻页 | `inspect_page.rs:107-137, 573-638`；`sniffer.rs:689-698` | 保留 |
| I8 | 底部聚合条 | 结果列表下方、翻页栏上方有一行聚合：左侧聚合迷你条 + 右侧合计 Data（按当前数据表示） | `inspect_page.rs:128-130, 591-607` | 保留 |
| I9 | 无结果空态 | 过滤后无结果时显示漏斗叉号图标 + “No search results” 类空态文案 | `inspect_page.rs:138-150` | 保留 |
| I10 | 点击行开详情 | 点击任意结果行打开连接详情弹窗 | `inspect_page.rs:110-116` | 保留 |
| I11 | 原版无导出按钮（Dockio 增强候选） | 原版 Inspect 页没有“导出报告/导出连接报告”按钮；PCAP 导出只在准备页针对实时网卡配置；Dockio v1 的导出按钮若要保留，必须作为增强实现真实导出（报告文件生成、保存位置、成功回执），不能做成无后端占位 | `inspect_page.rs`；`initial_page.rs:393-450`；v1 `s-inspect` | 增强（推荐保留并补实） |

### 2.5 连接详情弹窗

| ID | 功能 | 原版行为与细节 | 出处 | v2 处置 |
| --- | --- | --- | --- | --- |
| E1 | 弹窗结构 | 标题栏 `Connection details` + 关闭按钮；三栏主体：中间信息栏、靠右目的侧、左侧来源侧；两侧用双向箭头表示方向 | `connection_details_page.rs:130-158, 412-441` | 保留（改 Dockio 视觉；垂直/左右布局可适配） |
| E2 | 来源/目的地址区 | 两侧分别显示 Socket Address（IP:端口）或 Address（无端口）、MAC 地址（有则显示）；每侧有复制 IP 按钮，复制成功后勾号反馈 | `connection_details_page.rs:78-124, 374-410, 443-468` | 保留 |
| E3 | 地理与本地判定 | 两侧分别显示国家国旗、computer/local/bogon 等身份图标与说明 tooltip；远端侧显示主机解析信息 | `connection_details_page.rs:88-124, 344-372` | 保留（tooltip 改 Dockio） |
| E4 | 主机解析信息 | 远端地址解析出 FQDN、ASN 名称 + ASN 编号（两者都有时显示）；无解析不显示 | `connection_details_page.rs:318-341` | 保留 |
| E5 | 时间戳 | 显示连接首次与最后时间戳（上下两行，不是相对时间/持续时间） | `connection_details_page.rs:183-193` | 保留 |
| E6 | 基础连接字段 | 依次显示：IPFIX Exporter（仅 IPFIX）、VLAN ID（有则显示）、Protocol、Service；对无端口协议（如 ARP/ICMP/IGMP）不显示 Service | `connection_details_page.rs:195-226` | 保留 |
| E7 | 进程字段 | 在实时网卡来源（存在 program lookup）且非无端口协议时，显示 Program 字段（进程名） | `connection_details_page.rs:220-225` | 保留（核心项） |
| E8 | 传输数据 | 显示 `Transmitted data (incoming/outgoing)`，按当前数据表示格式化；方向取该连接的流量方向 | `connection_details_page.rs:228-239` | 保留 |
| E9 | 延迟测量 | 仅实时网卡来源且目标为单播时显示 Latency 行与 Ping 按钮；状态有空闲/测量中/已测毫秒数 | `connection_details_page.rs:171-176, 241-250, 278-305` | 保留（可列 P1 实现） |
| E10 | 报文消息类型 | 存在协议消息类型时显示 `Messages` 区，可双向滚动展示格式化消息类型列表 | `connection_details_page.rs:252-271` | 保留 |
| E11 | 详情增强候选：趋势/风险/导出 | 原版详情没有收藏按钮、连接 60 秒趋势图、平均速率/入出占比条、风险卡、导出连接报告；这些可作为 Dockio 增强保留，但必须先把 §2.5 原版字段补齐，并确保趋势数据/风险数据有真实来源；风险判定只基于真实黑名单/地理/规则，不做无依据评分 | `connection_details_page.rs` 全文；v1 `s-detail` | 增强（推荐保留趋势、收藏与导出；风险卡按真实数据能力排期） |

### 2.6 通知中心与通知设置

| ID | 功能 | 原版行为与细节 | 出处 | v2 处置 |
| --- | --- | --- | --- | --- |
| N1 | 通知类型仅三类（原版基线） | ① 数据阈值超限（bits/bytes/packets per second 达到阈值）；② 收藏项有流量（收藏的 Host / Service / Program 在最近区间有传输）；③ 黑名单 IP 有流量 | `notify_and_log.rs:51-140`；`notifications/types/logged_notification.rs` | 保留基线三类；v1 的“新应用协议/归属变化/接近阈值”可作为 Dockio 增强保留，但必须接入真实检测规则与设置项，不得只在稿面出现 |
| N2 | 数据阈值通知展开 | 数据阈值通知条目可展开，展开后显示触发当时 Hosts 与 Services 两组分布条（按数据量），不是 Program 分布 | `notifications_page.rs:134-180, 391-450` | 保留 |
| N3 | 通知日志上限 | 只保留最近 30 条；达到上限时显示提示文案；按时间倒序展示 | `notifications_page.rs:75-102` | 保留（v1 的“最近 30 分钟”改为“最近 30 条”） |
| N4 | 日志条目结构 | 每条含类型图标、时间戳、正文/阈值/数据条；数据阈值可展开；收藏/黑名单条目显示触发对象 | `notifications_page.rs:134-365` | 保留 |
| N5 | 通知空态两种 | ① 一条通知规则都没开且无日志：`No notifications set` + 设置按钮直达 Notifications 设置；② 规则已开但还没收到通知：`No notifications received` + 动态省略号 | `notifications_page.rs:64-132` | 保留 |
| N6 | 清空全部 | Clear All 按钮触发确认弹窗，确认后清空日志；最多 30 条的日志布局左右保留提示与清空入口 | `notifications_page.rs:75-102`；`sniffer.rs:1424-1433` | 保留 |
| N7 | 通知未读徽标 | Notifications Tab 显示未读通知数，缩略窗顶栏同样显示 | `tab.rs:32-108`；`header.rs:249-258` | 保留 |
| N8 | 通知总音量 | 滑块 0–100%（步长 5），左右静音/最大音量图标，显示当前百分比 | `settings_notifications_page.rs:306-344` | 保留（可适配 Dockio 设置控件） |
| N9 | 数据阈值设置 | 勾选数据阈值通知后展开：声音选择 + 数据单位（bits/bytes/packets）+ 阈值输入框（单位随选择变，输入 `数字+单位字符`，语义为每秒；延迟 2 秒生效） | `settings_notifications_page.rs:105-153, 267-304, 422-470`；`timing_events.rs:15-28` | 保留 |
| N10 | 收藏项通知设置 | 开关 + 声音选择；收藏 Host、Service、Program 任一有流量都触发 | `settings_notifications_page.rs:155-188, 346-394` | 保留 |
| N11 | 黑名单 IP 通知设置 | 开关 + 声音选择；命中黑名单 IP 有流量时触发 | `settings_notifications_page.rs:190-230` | 保留 |
| N12 | 提示音选项 | 每种通知独立选择 `Gulp / Pop / Swhoosh / None` 四种；音量 0 或 None 不播放；声音内置 | `notifications/types/sound.rs:16-55`；`settings_notifications_page.rs:346-394` | 保留（音频资源随 crate 带入，不用远端） |
| N13 | 远程通知 Webhook | 开关 + URL 输入框（占位 `https://example.com/notify`）；触发通知时 POST 通知 JSON 到该 URL | `settings_notifications_page.rs:232-265`；`notify_and_log.rs:72-73, 99, 116` | 挂账（二期；需产品确认出站请求策略） |
| N14 | 通知设置页布局 | 位于设置弹窗 Notifications Tab，通知标题居上、音量滑块吸顶、其余规则可滚动；使用 `BorderedRound` 分组 | `settings_notifications_page.rs:36-103` | 适配 Dockio 设置弹窗 |

### 2.7 设置弹窗（General / Appearance）

| ID | 功能 | 原版行为与细节 | 出处 | v2 处置 |
| --- | --- | --- | --- | --- |
| G1 | 设置三 Tab | General / Notifications / Appearance 三页横向 Tab 切换；弹窗固定 800×400；标题栏居中 + 关闭按钮；可从右上角设置按钮打开上次页面 | `tab.rs:15-30, 110-153`；`settings_notifications_page.rs:396-420`；`sniffer.rs` | 适配（Dockio 设置弹窗可合并 General+Notifications，Appearance 裁掉） |
| G2 | General 可编辑态 | 未开始抓包时可改语言、缩放、expanded view、Country/ASN MMDB 文件、IP 黑名单文件；抓包运行中这些参数整体只读，并在页面上显示“运行中不可编辑”徽标 | `settings_general_page.rs:69-113` | 保留此约束：MMDB/黑名单运行中只读 |
| G3 | 语言选择 | 下拉选择语言，显示国旗与“翻译未完全更新”告警图标 | `settings_general_page.rs:130-184` | 裁剪（Dockio 全局 i18n） |
| G4 | 缩放滑块 | 0.31–2.99 对数滑块，显示百分比；当前运行可用 | `settings_general_page.rs:186-217` | 裁剪（Dockio 全局缩放或不做） |
| G5 | Expanded View | 开关：把顶栏品牌 logo 换成“应用名+版本+更新状态”，并隐藏底部页脚，窗口布局更紧凑 | `settings_general_page.rs:219-246`；`header.rs:46-62`；`footer.rs:31-33` | 裁剪（品牌展示，不适用于 Dockio） |
| G6 | 自定义 Country MMDB | 选择/清除自定义 Country MMDB 文件路径，显示当前文件名与是否可用 | `settings_general_page.rs:248-321` | 保留（适配 Dockio 文案） |
| G7 | 自定义 ASN MMDB | 选择/清除自定义 ASN MMDB 文件路径，供 ASN 名称/编号解析 | `settings_general_page.rs:248-321` | 保留 |
| G8 | 自定义 IP 黑名单文件 | 选择/清除黑名单文件；显示导入条数；文件为空显示选择按钮；解析失败路径标红并显示错误态 | `settings_general_page.rs:322-371` | 保留 |
| G9 | 外观渐变量 | None / Mild / Wild 三档渐变按钮，选中项拉宽 | `settings_style_page.rs:76-139` | 裁剪（Dockio 主题） |
| G10 | 内置主题色板 | 多套内置明/暗主题，双列卡片显示主题名、日/月图标和四色色块；选中加边框 | `settings_style_page.rs:141-254` | 裁剪（Dockio 主题） |
| G11 | 自定义 TOML 主题 | 选择自定义 TOML 主题文件，显示路径/错误红字/色板预览；加载失败标红 | `settings_style_page.rs:256-300` | 裁剪（Dockio 主题） |

### 2.8 等待页与异常态

| ID | 功能 | 原版行为与细节 | 出处 | v2 处置 |
| --- | --- | --- | --- | --- |
| W1 | 实时捕获等待首包 | 等待页顶部重复显示当前设备信息卡；下方沙漏 + 等待文案 + 动态省略号；收到首包后自动进入概览 | `waiting_page.rs:24-38, 85-90, 99-128` | 保留 |
| W2 | 读取 PCAP 文件 | File 来源等待页显示文件图标 + “Reading from PCAP file” 文案 + 动态省略号 | `waiting_page.rs:75-79` | 保留 |
| W3 | 等待 IPFIX / 无效 IPFIX | IPFIX 来源显示等待连接提示 + 确认配置提示；收到不可解码数据报显示警告态 `Invalid IPFIX received` + 指导文案 | `waiting_page.rs:46-63` | 挂账（随 P5） |
| W4 | 等待 stdin 数据 | Stdin 来源等待管道输入 PCAP 头部/数据 | `waiting_page.rs:64-69` | 挂账（CLI） |
| W5 | 网卡无地址 | 选中设备没有任何地址时显示警告 + 文案 | `waiting_page.rs:80-84` | 保留 |
| W6 | 不支持的链路类型 | 链路类型不受支持时显示禁止图标 + 提示 | `waiting_page.rs:70-74` | 保留 |
| W7 | 捕获致命错误 | 捕获错误时显示错误图标 + 错误原文，覆盖等待页内容 | `waiting_page.rs:41-45` | 保留（缺 Npcap 可映射到此类） |

### 2.9 迷你窗、启动页与外围

| ID | 功能 | 原版行为与细节 | 出处 | v2 处置 |
| --- | --- | --- | --- | --- |
| T1 | 缩略图迷你窗 | 小窗口顶栏：标题 + 暂停/继续 + 关闭缩略图 + 未读徽标；主体上半：环图 + 实时流量图；下半：最多 4 个 Hosts（国旗+截断名）+ 最多 4 个 Services（图标+截断名）；首包前只显示动态省略号；支持鼠标拖动窗口并把位置写回配置 | `thumbnail_page.rs:20-80, 82-175`；`header.rs:233-263`；`sniffer.rs:256-264, 817-862` | 挂账（二期） |
| T2 | 启动欢迎动画 | 启动时 logo 图标 + “Sniffnet” 逐字出现动画后进入主界面 | `welcome_page.rs:9-58` | 裁剪（不需要） |
| T3 | 更新状态与页脚外链 | 顶栏/页脚显示版本与“检查更新”图标，点开更新状态模态；页脚有 Roadmap/Wiki/GitHub/News/Sponsor/作者外链；更新设置含检查更新、通知新版本等开关 | `footer.rs:23-91, 93-255`；`header.rs:46-62` | 裁剪（Dockio 有自己的更新与页脚） |
| T4 | 应用自更新提示 | 后台检查新版本并在页脚/顶栏用不同图标提示有新版本 | `footer.rs:191-255` | 裁剪（合并到 Dockio 全局更新） |

---

## 3. v1 设计稿缺口与纠偏表

类型：**缺**＝原版有、v1 没有，必须补；**错**＝v1 语义或交互与原版基线冲突/容易造成误解，需要修正；**多**＝原版没有，但可作为 Dockio 增强评估——不因“原版没有”而删除，保留则要补真实实现与单独标注。

| # | v1 位置 | 现状 | 问题类型 | v2 修正 |
| --- | --- | --- | --- | --- |
| 1 | setup 抓包过滤器 | IP 版本分段、传输层分段、应用层协议下拉、统计口径分段 | 错 | 原版基线只有 BPF 过滤组（复选+表达式输入框）；统计口径不在准备页，在概览信息区；v1 的分段选择若要保留，只能作为“生成 BPF 表达式的快捷模板”，最终必须回显并落到 BPF 过滤器 |
| 2 | setup 捕获源 | 只有“选择网卡”+“打开 PCAP 文件”按钮，没有来源状态机 | 缺/错 | 增加 Device / File / IPFIX 三选一来源分段；IPFIX 挂账但 UI 保留入口或明确二期隐藏策略；按来源显隐过滤器/导出/程序 |
| 3 | setup 网卡卡片 | 静态名称/描述/地址卡片，无实时预览 | 缺 | 每张网卡卡保留地址行并加迷你流量预览图（选中态保留） |
| 4 | setup 导出 PCAP | 没有导出设置；Inspect 页头却放了“导出 PCAP”按钮 | 缺/错 | 准备页按原版补 Device 来源下的复选 + 文件名 + 目录；Inspect 的导出按钮若要保留，改为 Dockio 增强的“导出本次会话 PCAP”（需真实写盘/保存路径策略，不能假按钮） |
| 5 | overview 数据表示 | 只有“流量速率”图的字节/数据包切换 | 错 | 全局 `bits/bytes/packets × totals/current rates`，影响全页、排行、Inspect、详情、通知单位 |
| 6 | overview 排行 | 只有“网络主机”和“应用协议”两列；应用协议是自造分组 | 缺/错 | 三列 `主机 / 服务 / 程序` Top 30；各列支持仅收藏、三态排序、星标收藏、点击跳 Inspect；程序列仅实时网卡出现 |
| 7 | overview 统计卡 | 四张统计卡（实时速率/会话流量/数据包/活跃连接），含“活跃连接 24/累计 128/收藏 3”等原版没有的汇总 | 多（增强） | 可作为 Dockio 增强保留：设备信息卡/数据表示/环图/速率图等基线照补；摘要卡每个数必须有后端真实读数与口径 tooltip，不得写死示例数 |
| 8 | inspect 过滤条 | 一个搜索框 + 只看收藏 + 国家/域名/ASN 下拉 + 排序下拉“最近活跃” | 错/缺 | 补齐原版逐列过滤器（源 IP/源端口/目的 IP/目的端口/协议/服务）+ 收藏/黑名单开关 + Country/Domain/ASN/Program/Exporter 组合框 + 清除全部；原版无“最近活跃”排序，v1 的排序下拉可作为 Dockio 增强保留，但必须有真实活跃时间且默认支持原版 Data 三态排序 |
| 9 | inspect 表格 | 本地地址/远程地址/协议/应用/数据包/流量/国家/最近活跃 | 错/缺 | 原版七列：源 IP/源端口/目的 IP/目的端口/协议/服务/数据；行按入站/出站着色；单位选 packets 时 Data 列即数据包；v1 的国家/最近活跃列可作为 Dockio 增强保留，但需真实归属与活跃时间数据，且不能挤掉原版七列 |
| 10 | inspect 表格进程 | 完全缺失 | 缺 | 原版在概览/详情/Program 过滤里体现；建议 Dockio 表加“程序”列（仅实时网卡），作为显式增强项 |
| 11 | inspect 页脚 | 有静态分页“1–10 共 128 条”；无聚合条、无清空过滤、无每页 30 条规则 | 缺/错 | 每页 30 条；显示 `X–Y of N`；左右翻页 + Ctrl+←/→；底部聚合条 + 合计 Data；空结果态 |
| 12 | inspect 导出 | 页头有“导出报告”“导出连接报告” | 多（增强） | 不因原版没有而删除；推荐保留为 Dockio 增强并补实导出实现（CSV/JSON/HTML 报告至少一种，含筛选条件与时间范围、保存位置、成功回执）；未实现前不得只放按钮 |
| 13 | detail 字段 | 缺 Program、MAC、socket 地址与地址分开、复制 IP、首末时间戳、VLAN、IPFIX Exporter、Messages、延迟/Ping；用“最近活跃/持续时间/平均速率/风险卡”替代 | 缺/多 | 先补齐 §2.5 原版字段（Program 必须出现于实时网卡）；v1 的连接 60 秒趋势、平均速率条、风险卡、导出连接报告、收藏切换、原始连接参数可作为 Dockio 增强保留，但要有真实数据来源与合理排期，风险卡不得凭空打分 |
| 14 | detail 服务/程序概念 | 只有“应用服务”一栏，无“程序” | 错/缺 | Protocol / Service / Program 三项独立展示，Program 仅实时网卡且非无端口协议显示 |
| 15 | notify 事件类型 | 包含“观察到新的应用协议”“域名归属出现新国家/地区”“出站速率接近阈值”等 | 多（增强） | 原版基线三类必须补全；上述三类可作为 Dockio 增强保留，需接入真实检测规则、阈值设置与设置页，不得只在稿面出现；基线数据阈值通知的 Hosts/Services 展开要保留，可在增强里增加 Programs 展开 |
| 16 | notify 时间口径 | “最近 30 分钟” | 错 | 原版是最近 30 条日志硬上限，满 30 条提示；如 Dockio 还想按 30 分钟时间窗，可作为附加筛选/显示，但保留条数上限与真实时间戳，不能只写“最近 30 分钟”而不按时间过滤 |
| 17 | notify 事件结构 | 无通知设置页概念、无“无规则/无收到”两种空态；有“全部标为已读” | 缺/多 | 增加原版两种空态与 Clear All + 确认；“全部标为已读”保留为 Dockio 增强（需真实已读状态，原版未读徽标可复用） |
| 18 | notify 规则/渠道 | 规则开关 + 系统通知/托盘角标/提示音/通知中心保留四渠道 | 多（增强）/缺 | 系统通知/托盘角标/通知中心保留是 Dockio 桌面端的合理增强，保留并确保真实接入（原生系统通知、托盘角标、持久化设置）；同时补齐原版 Notifications 设置页基线：总音量、数据阈值单位+阈值+声音、收藏/黑名单通知+声音、远程 Webhook URL、Gulp/Pop/Swish/None；不存在的渠道不要画成可点开关 |
| 19 | 通知数据详情 | 无阈值展开 Hosts/Services 分布 | 缺 | 数据阈值通知条目可展开，显示当时 Hosts/Services 两组分布条 |
| 20 | 设置弹窗 | 完全没有 General / Notifications / Appearance 三页，也没有 MMDB/黑名单/阈值/音量设置 | 缺 | v2 至少补 General（MMDB/黑名单，运行中只读）与 Notifications 全页；Appearance/语言/缩放并 Dockio 全局设置 |
| 21 | 等待/异常态 | 只有缺 Npcap 一屏 | 缺 | 补实时等待、读取 PCAP、IPFIX 等待/无效 IPFIX、无地址、不支持链路类型、fatal error；通知两种空态、Inspect 无结果空态 |
| 22 | 运行顶栏 | “停止监控”+“全部协议”下拉+设置图标；无暂停、无返回确认，Tab 样式与未读徽标不完整 | 错/缺 | 补齐返回/重置确认、暂停/继续、设置、Tab 未读徽标；“全部协议”下拉可作为 Dockio 增强保留，但需真实全局协议过滤并标注非原版 |
| 23 | 进程能力说明 | 未说明进程来源、仅实时网卡生效、`?`/`-` 语义、无 PID、程序名/路径/图标展示 | 缺 | 在 v2 设计稿维护区加口径说明；界面给 Unknown/NotApplicable 明确显示 |
| 24 | 缩略窗/快捷键 | 无缩略窗、无快捷键说明 | 缺 | 缩略窗挂账二期；保留 Tab/Enter/Esc/Ctrl+Space/Ctrl+Backspace/Ctrl+←→ 交互说明 |

---

## 4. Dockio v2 设计定稿建议

### 4.1 信息架构

```text
准备页
  └─ 来源：网卡（默认）｜PCAP 文件｜IPFIX Collector（挂账）
       网卡：网卡卡片列表（含预览） + BPF 过滤组 + 导出 PCAP（仅网卡）
       PCAP 文件：文件选择 + BPF 过滤组
       IPFIX：地址/端口（挂账）
  └─ 开始监控 / 开始分析

运行页（顶部三 Tab：概览｜连接｜通知[未读徽标]；顶栏：返回重置、暂停/继续、设置）
  ├─ 概览：捕获信息卡 + 数据表示切换 + 入站/出站/丢弃环图 + 实时速率图（PCAP 不显示）
  │        + 主机 / 服务 / 程序 三列 Top 30（收藏、仅收藏、三态排序、点击跳 Inspect）
  ├─ 连接（Inspect）：逐列过滤 + 高级过滤（收藏/黑名单/国家/域名/ASN/程序/IPFIX Exporter）
  │        + 七列连接表（Dockio 增强：增加“程序”列，仅实时网卡）
  │        + [增强] 全局协议快捷过滤、导出连接/筛选报告
  │        + 数据列三态排序 + 每页 30 条 + 底部聚合条 + 空结果态
  │        └─ 点击行 → 连接详情弹窗（原版基线：源/目的、复制 IP、MAC、FQDN/ASN、首末时间、
  │             VLAN、Protocol/Service/Program、Transmitted data、延迟 Ping、Messages；
  │             [增强] 60 秒趋势、平均/峰值速率、收藏切换、导出连接报告、原始连接参数、风险卡）
  └─ 通知：原版基线（最近 30 条日志、数据阈值可展开 Hosts/Services 分布、Clear All 确认、
           两种空态；数据/收藏/黑名单三类事件）
           + [增强] 入/出站独立阈值、接近阈值、新协议、新归属、程序变化等事件；
             系统通知、托盘角标、通知中心保留、逐条/全部已读

设置弹窗
  ├─ 常规：Country MMDB / ASN MMDB / IP 黑名单文件（运行中只读）
  └─ 通知：原版基线（总音量、数据阈值声音+单位+阈值/秒、收藏项通知+声音、
           黑名单通知+声音、远程 Webhook 二期）
           + [增强] 系统通知/托盘角标/通知中心保留、扩展事件规则
  （语言/主题/缩放走 Dockio 全局设置，不在流量监控重复实现）
```

### 4.2 范围建议

**首期 P0 基线（原版有，v2 设计稿必须画全、实现按此验收）**

- 准备页：网卡来源与 PCAP 文件来源；网卡实时预览；BPF 过滤；Device 导出 PCAP（文件名+目录）；来源相关显隐；缺 Npcap 态；开始禁用规则。
- 运行页：返回确认、暂停/继续、三 Tab、通知未读徽标。
- 概览：捕获信息卡、`bits/bytes/packets × totals/current rates` 全局切换、环图（含 dropped）、实时速率图、三列 Top 30 排行（收藏/仅收藏/三态排序/点击跳 Inspect/程序列显隐）。
- 连接：逐列过滤、附加过滤、收藏/黑名单过滤、七列基础 + Dockio 程序列（仅实时网卡）、Data 三态排序、每页 30 条、聚合条、空态。
- 详情：源/目的信息、复制 IP、MAC、FQDN/ASN、首末时间戳、VLAN ID、IPFIX Exporter（挂账来源不显示）、Protocol/Service/Program、Transmitted data、Messages、延迟 Ping（实时网卡单播显示）。
- 通知：三类事件、最近 30 条、数据阈值展开、两种空态、Clear All 确认。
- 设置：常规（MMDB ×2 + IP 黑名单，运行中只读）、通知设置全页（音量、阈值、声音、收藏/黑名单、Webhook 入口先画挂账态）。
- 等待/异常：实时等待、读取 PCAP、无地址、不支持链路、fatal error、无结果空态、通知两种空态。

**Dockio 增强建议（原版没有、在基线上做得更好；v2 设计稿应画全并统一标 `[增强]`）**

- 概览摘要卡：实时速率、本会话累计流量、数据包、活跃连接、收藏数；每个数必须有后端真实读数与统一口径 tooltip，示例数字只用于占位。
- 连接表“程序”列：仅实时网卡来源显示，显示进程名/图标、`?` 未知、`-` 不适用；PCAP/IPFIX 来源隐藏。
- 连接详情增强：60 秒流量趋势、平均/峰值速率、收藏切换、导出连接报告、查看原始连接参数；风险卡若保留必须基于真实黑名单/地理/规则判定，否则降为 P1；连接趋势需要按连接保留短时序列并在后端设内存上限。
- Inspect 报告导出：按当前过滤条件、数据表示和排序导出 CSV/JSON/HTML 至少一种，保存位置选择 + 成功回执；原版无此按钮，设计稿明确标注 `[增强]`。
- 通知增强：入站/出站阈值分开、接近阈值预警、新应用协议、域名出现新国家/地区、程序归属变化等事件；系统通知、托盘角标、通知中心保留开关；逐条/全部标为已读。每类事件都要有真实检测引擎、状态持久化与设置项；原版基线三类、音量、声音和 Webhook 仍按基线补齐。
- 全局“全部协议”快捷过滤：作用于当前 Inspect 并回显生效条件；不改变 Overview 三列排行原版逻辑。
- 以上轻增强（程序列、摘要卡、报告导出、详情趋势/收藏/导出、系统通知/托盘角标/已读）建议进首期；依赖较重的（风险卡、连接短时序列、新国家/程序变化检测）可列 P1，但 v2 设计稿保留完整入口与状态说明。

**二期挂账（原版有、v2 保留入口说明或设计备注，但首期不实现）**

- IPFIX Collector 来源及 Exporter 相关 UI（P5/W3/I3 的 Exporter 组合/详情字段/E6 行）。
- 缩略图迷你窗及其拖动/Ctrl+T（R5/T1）。
- stdin 管道（CLI，W4）。
- 若实现成本高，延迟 Ping 可在 P0 放行前降级为 P1，但设计中保留位置。

**裁剪（只裁与 Dockio 冲突或属于 Sniffnet 品牌形态的部分，不裁增强能力）**

- Sniffnet 启动欢迎动画（T2）、品牌页脚与更新提示（T3/T4）、expanded view（G5）。
- 语言、缩放、渐变、内置主题、自定义 TOML 主题（R9/G3/G4/G9–G11）：统一走 Dockio 全局设置/主题令牌。
- v1 中凡属功能增强的部分均不裁剪，统一转入上面的 Dockio 增强清单，补齐实现落点。

### 4.3 Dockio 增强的默认决策

1. **原版没有 ≠ 删掉**：默认保留 v1 的合理增强，并在 v2 稿上统一标 `[增强]`，逐项写清数据来源、后端依赖与无数据时的降级态；不允许只留按钮或假开关。
2. **连接表加“程序”列**：默认加。原版连接表没有，只在概览排行、连接详情和 Program 过滤里出现；Dockio 在实时网卡来源下给连接表加“程序”列（显示进程名/图标，`?`/`-` 按原版），PCAP/IPFIX 来源隐藏该列；仍不显示 PID。
3. **首期范围**：默认做“网卡 + PCAP + 原版基线 + 轻增强”；IPFIX/缩略窗挂账二期。系统通知、托盘角标、通知中心保留与远程通知 Webhook 已在 5.8.0 接入，`docs/design/traffic-monitor-v2.html` 只保留当时的占位稿形态。

### 4.4 验收口径（v2 设计稿 vs 本清单）

- 原版清单里每条“保留/适配”项在 v2 至少有一个界面落点；标“挂账/裁剪”的条目在本文件与待办中都能查到原因。
- Dockio 增强项在稿面统一标 `[增强]`，逐项写明真实数据来源与实现依赖；不允许只有文案/开关/写死数字而没有后端落点。
- 三个概念在稿面上必须出现明确列名/字段名：**协议 / 服务 / 程序**，不再用“应用”一列混用。
- 进程能力必须在稿面与交付说明写明：仅实时网卡、显示进程名+路径+图标、无 PID、`?` 未知、`-` 不适用协议。
