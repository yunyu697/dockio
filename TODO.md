# Dockio 待办（唯一清单）

> 本文件是 Dockio 全部待办的唯一真身：条目只增不删，状态就地改写。
> 状态：待开工 · 进行中 · 待验收 · 已完成 · 挂账
> 每轮开工先改这里，收尾再改一次；已完成必须带读数与版本/提交。

> 当前：待办 233 · 进行中 0 · 待验收 4 · 已完成 226 · 挂账 0 · 待开工 3

## 批 CK（Sniffnet 集成）· 界面设计先行

用户要求开工前先把 Sniffnet 这部分的界面做掉：原版的信息架构和交互逻辑作为功能基线，视觉风格与 Dockio 对齐；Dockio 不是复刻原版，允许且应该在基线上做增强（连接表程序列、摘要卡、报告导出、详情趋势/收藏、系统通知/托盘角标/已读等）。设计稿挂在「实用工具 · 网络 · 流量监控」详情页下，保留「准备 → 概览 → 连接 → 连接详情 → 通知」主链路，并补了缺少 Npcap 的失败态；视觉只用 Dockio 现有令牌与控件形态，不引入 GPUI。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| CK1 | 流量监控界面设计稿 v1：准备、概览、连接、连接详情、通知、缺 Npcap 六屏 + 浅色概览，按 1440×900 Dockio 设计令牌出 HTML 与 7 张原图 | 用户确认设计稿；确认后按稿实现，不改后端前先定稿 | 已完成 · `docs/design/traffic-monitor-v1.html`；7 张原图均 GET 200 / image/png / 字节一致；已被 CK3 v2 取代，不再作为验收稿 |
| CK2 | Sniffnet 原版 UI 功能全量拆解 + v1 缺口映射：按准备/运行框架/概览/连接/详情/通知/设置/等待态/迷你窗九组逐条列原版行为与源码出处，并逐屏列出 v1 的缺、错、多项及 Dockio v2 范围建议 | 每条保留/适配项有源码出处与界面落点；缺口表覆盖 v1 六屏；给出 v2 默认范围与待拍板项 | 已完成 · `docs/design/traffic-monitor-sniffnet-ui-inventory.md`（提交 8e69ede，已推送；口径按 CK4 修订） |
| CK3 | 流量监控界面设计稿 v2：按 CK2 基线 + CK4 增强口径返修 HTML，补齐原版基线（进程归属三落点、协议/服务/程序三分、三来源显隐、BPF 过滤、PCAP 导出、完整通知模型与设置页），并在基线上保留 Dockio 增强（连接表程序列、摘要卡、报告导出、详情趋势/收藏、系统通知/托盘角标/已读等，统一标 `[增强]`）；出图并上传核验 | v2 稿逐条对上 CK2 保留/适配项；每条 `[增强]` 写明数据来源与实现依赖；挂账项在稿内有明确说明；原图上传 GET 核验通过 | 已完成 · 用户验收通过；`docs/design/traffic-monitor-v2.html`（提交 85c7845）；11 屏原图均已 GET 核验；增强项统一 `.enh` 标注 |
| CK4 | 拆解口径修订：按用户意见把「原版没有＝删掉」改为「原版基线 + Dockio 增强」分层；缺口表多类项改为增强候选，明确增强允许且应有真实后端落点，不因原版没有而裁剪 | 文档结论、处置口径、缺口表、范围建议与验收口径五处一致；无「原版没有就删除增强」表述 | 已完成 · `docs/design/traffic-monitor-sniffnet-ui-inventory.md`（提交 51c95f5，已推送） |

| CK5 | 后端抓包核心：Npcap 动态加载与版本探测、设备/网卡映射（含回环）、BPF 过滤、PCAP 导出、开始/暂停/停止、快照（总/入/出字节包、丢包、60s 速率、连接流、程序归属、主机/服务/程序汇总） | 真机 Npcap 打开网卡抓到真实流量并产出连接与速率；单测覆盖解析与聚合；前端 bridge 命令表对账绿 | 已完成 · `src-tauri/src/modules/traffic/mod.rs`（libloading 动态加载 Npcap 1.90）+ `bridge/tauri.ts` 5 个命令；真机回环 8 包/1 流/1528 bps 入出/进程 dockio 测试 exe pid 167916，以太网 3 物理网卡 10 包/2 流，PCAP 568 B；traffic 单测 9 + 2 真机（ignored）；全量 cargo test 588 passed·62 ignored；`npm run gate` 绿；提交 8b72d2f |
| CK6 | 后端识别与统计收口：程序完整路径与 PID、协议消息类型细化、延迟 Ping、连接趋势、连接报告导出（CSV/JSON/HTML）、Top30 排序口径与数据表示一致 | 每项有真实数据来源；无数据不编造；单测/真机读数 | 已完成 · 进程路径 `QueryFullProcessImageNameW`（回环真机命中测试 exe 全路径）；消息细化 TCP 标志 + HTTP/TLS/DNS/QUIC 字段；`traffic_ping` IcmpSendEcho（回环 RTT<1000ms，拒绝 IPv6/空主机）；`traffic_connection_detail` 60s 逐连接趋势/峰值/平均速率；`traffic_export_report` CSV/JSON/HTML（真机各 1 行：515/1287/1701 B）；Top30 按 rate/packetRate/total/packets 四口径排序并给四项占比；traffic 18 测全过；全量 cargo test 595 passed·62 ignored；`npm run gate` 绿；提交 be57e25 |
| CK7 | 后端离线与配置：PCAP 离线分析、GeoIP/ASN/黑名单本地库、通知规则与最近 30 条/阈值展开、设置持久化；IPFIX Collector 挂二期 | 离线分析不依赖网卡；通知按规则真实触发并可清空；设置运行中只读 | 已完成 · `947dde7`；离线用 Npcap 读 PCAP、按高端口侧为客户端折叠双向流；traffic 36 passed·4 ignored，合成 PCAP 真机 smoke 3 包→1 流（入 54 B/出 1508 B）触发 4 类通知，MaxMind 测试库 81.2.69.142→GB/United Kingdom、1.128.0.1→AS1221 Telstra；全量 cargo test 615 passed·64 ignored，`npm run gate` 绿 |
| CK8 | 前端入口与准备态：工具卡与流量监控视图路由、三来源切换、BPF 与 PCAP 导出、开始/暂停/停止、等待首包、缺 Npcap 引导；支持 1024 宽 | 准备/等待/缺驱动三态从真实命令取数；所有按钮有真实去向；对稿走查 | 已完成 · `d71fe60`；新增 4 命令（traffic_probe_pcap / traffic_pick_pcap_file / traffic_pick_directory / traffic_open_npcap_download）与 bridge wrapper；TrafficView 五态（网卡准备/缺驱动、PCAP 空/已选、等待首包/文件、运行摘要）接入工具网格与 network 分组；traffic 36 passed·4 ignored，offline smoke 探针通过（file_size 一致、linkType=Ethernet、空/缺失/junk 报错），全量 cargo test 615 passed·64 ignored；`npm run gate` 绿；1440 宽 9 态 + 1024 宽 3 态截图对稿走查 |
| CK9 | 前端概览页：捕获信息条、摘要卡、入出丢弃环图、60s 双线速率图（带边框）、三列 Top30 排行、数据表示切换 | 数据来自真实快照；切换比特/字节/数据包与总计/当前速率全页一致；对稿走查 | 已完成 · `src/pages/TrafficOverview.tsx` + `TrafficView.tsx` 接入；后端 `RatePoint` 补 `in_pps/out_pps` 与每连接方向包计数；离线 PCAP 固定总计口径并隐藏速率态与程序列；traffic 36 passed·4 ignored；`npm run typecheck` / `gate` / `frontend:build` 全绿；1440×900 四态（运行/暂停/离线完成/长文本）+ 1024×800 三态（运行/离线完成/缺驱动）人工看图通过；提交 ca28933 |
| CK10 | 前端连接列表页：组合框过滤、逐列过滤行、三态排序、分页与聚合条、导出菜单、无结果空态 | 过滤/排序/分页结果与后端一致；每页 30 条；空态可清除筛选 | 已完成 · 提交 2113209；新增 `TrafficRunBar.tsx`（概览/连接 Tab、状态、暂停/停止）与 `TrafficConnections.tsx`（仅收藏/仅黑名单胶囊、国家/ASN/程序组合框、7 列逐列过滤、数据列三态排序、30 条/页分页与 Ctrl+←/→、聚合条、CSV/JSON/HTML 导出当前筛选全集、空态与收藏）；概览拆出共享顶栏；`typecheck` / `gate`（i18n zh 2580 · en 2580 叶键，缺 0）/ `frontend:build` 全绿；1440×900 六态 + 1024×800 三态 mock 截图人工看图通过；域名过滤因 `TrafficConnection` 无域名/FQDN 字段未接，挂入 CK11 归属增强一并评估 |
| CK11 | 前端连接详情页：来源/目的/Messages、连接信息与 Program 路径、延迟 Ping、60s 趋势、流量统计、归属与风险卡、收藏/导出报告 | 实时网卡显示 Program 与 Ping；无归属库时明示；风险卡只用真实黑名单/MMDB | 已完成 · 提交 717648f；新增 `TrafficConnectionDetail.tsx` 与详情页三列布局；列表行可点击/Enter/Space 进入，详情打开时保留列表筛选/分页状态；来源/目的卡片含复制 IP（`writeClipboardText`）、ASN/国家（缺失显示未归属）、Messages 卡；连接信息含协议/服务/首末时间/Transmitted data（按当前数据单位）/流量方向/PID+路径，实时网卡才显示 Program 与 Ping（`traffic_ping` 真实 ICMP，仅 IPv4 单播，成功/失败/重试可回读）；60s 入出站趋势带边框网格与空态（离线文件显示无逐秒趋势）；统计卡含入/出/包/均速与占比条；归属风险卡只读真实黑名单与设置里的 MMDB 加载状态，无归属库时明示；收藏与单连接 CSV/JSON/HTML 导出走真实设置与导出命令；`typecheck` / `gate`（i18n zh 2671 · en 2671 叶键，缺 0）/ `frontend:build` 全绿；1440×900 八态 + 1024×800 两态 mock 截图人工看图通过；FQDN/MAC/VLAN 后端无字段，未伪造，域名过滤仍留待后端补主机名归属 |
| CK12 | 前端通知页与设置弹窗：通知事件最近 30 条、阈值展开、空态/等待态、全部已读、清空确认、通知设置、常规设置运行中只读 | 通知由后端真实规则产生；已读/清空/设置生效可回读；空态与等待态区分 | 已完成 · 新增 `TrafficNotify.tsx`（最近 30 条倒序、5 类事件与动作链接、阈值事件主机/服务分布展开、未读徽标、全部已读、清空确认 Enter/Esc、未设置/等待空态、加载失败重试）、`TrafficNotifySettingsPanel.tsx`（音量与阈值/收藏/黑名单规则实时保存回读，阈值校验与单位/提示音切换，收藏与黑名单摘要，应用内提示音真实开关，系统通知/托盘角标/通知中心与 Webhook 以二期占位不造假开关）、`TrafficSettingsModal.tsx`（常规/通知双 Tab、运行中只读提示、三字段路径状态/更换/清除/应用、Esc 与遮罩关闭）；改 `TrafficRunBar.tsx`（通知 Tab+未读徽标+设置齿轮）、`TrafficConnections.tsx`（服务过滤预填）、`TrafficView.tsx`（1s 通知轮询、新事件 WebAudio 提示音、`Ctrl+,`、设置与通知状态联动、停止清理）与双语；后端新增 `traffic_pick_data_file` 通用文件选择并注册；mock 补通知/设置命令与 30 条上限、空态、等待态、只读、可编辑、选择/清除/应用/保存等场景；`typecheck` / `gate`（i18n zh 2804 · en 2804 叶键，缺 0，孤立 76 全部声明覆盖）/ `frontend:build` / `cargo check` 全绿；1440×900 通知/展开/空态/确认/常规只读/通知设置/常规编辑/已应用/30 条上限/保存回执与 1024×800 六态 mock 截图人工看图通过；域名/FQDN 与系统通知/托盘/通知中心/Webhook 仍留二期 |
| CK13 | 流量监控全量门禁、真机取证与发版：typecheck/gate/cargo test、官方打包链出包、安装包验收、更新日志与交付 | gate 与 cargo test 全绿；官方包真机跑通主链路；Release 与资产回填 | 已完成 · 5.7.0（发布提交 4a9fca1，tag v5.7.0）：官方打包链 exit 0（SIDECAR/TEST/GATE/BUILD 全 0，650s）；cargo test 615 passed · 0 failed · 64 ignored；gate 全绿（i18n zh 2804 · en 2804 叶键，缺 0，孤立 76 全部声明覆盖；notes 扫描 1 份命中 0）；官方 NSIS 包 `Dockio_5.7.0_x64-setup.exe` 28,659,484 B，sha256 `20ED04C2AE712FCA88B00C84EA6F0158732774A5A80949FFE5F567CB1BB0571D`，签名文件 436 B；静默安装 exit 0，安装版 dockio.exe FileVersion 5.7.0，sidecar sha256 与仓库 `sidecar/dist` 一致；安装版（WebView2 CDP 9444）真机跑通：`#/tools`→流量监控→回环网卡→开始监控（等待首包→正在实时捕获）→概览（9.05 MB / 8.97 MB/s / 16 连接）→连接列表 17 行含 msedgewebview2.exe 等真实进程→首行详情（来源 127.0.0.1:9444、程序路径、PID、延迟入口）→运行中设置常规只读提示→通知设置开启阈值保存（已保存）→回环流量触发真实阈值事件（总速率 11.1 MB/s 超过 977 KB/s）→展开主机分布→全部已读未读归零→停止回到准备页；7 张实机截图原图人工过目；GitHub Release v5.7.0 已建（安装包+sig）；`publish.ps1` 推 stable/test 通道至 5.7.0（test 镜像），`check_channel.ps1 -Exe` 全绿（两通道清单 5.7.0、GET 200、28,659,484 B、sha256 一致、signature 解码 324 字符）；临时验收目录与打包日志已永久删除 |
## 批 BH（5.4.8）· 卸载按钮是个假按钮

用户原话：「已安装应用里的卸载按钮是假按钮」。查下来不是按钮没接线，是后端在撒谎：`uninstall()` 用 `cmd /C <整条命令>` 拉起，spawn 成功就当成功返回，而 cmd 找不到路径只是自己退出 9009（实测 `exit=1`、stderr「系统找不到指定的路径」）。界面于是永远显示「已启动」，用户点多少遍都不会有任何窗口出现。第二层原因：成功/失败消息只写页顶，列表 500 条，用户在下面点完看不到那一行。第三层：`cmd /C` 会把自己的隐藏启动信息传给 GUI 子进程，有的卸载器窗口干脆不出来。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| BH1 | 后端 `uninstall()` 重做：展开 `%VAR%` → 拆命令行 → 按 PATH/系统目录找 exe（找不到就报「命令已失效」并贴原始命令）→ 按形态分流启动（`.cmd/.bat` 走 cmd、`cmd /c …` 用 `start ""` 起顶层、其它直接 spawn exe）→ 1.2 s 观察窗 + 退出码 + 卸载器输出尾部 → 返回 `exe/pid/exited/exit_code/output_tail/needs_admin/elevated` | 已完成 · 5.4.8（提交 67bc412）| 已完成 |
| BH2 | 前端：每行自带回执（成功写 pid 或「已退出（码 0）」，失败写原因，红绿边框分开）；`needs_admin` 行内提示 + 「以管理员重启」 | 已完成 · 5.4.8（提交 67bc412）| 已完成 |
| BH3 | 单测与门禁：`split_command`（带引号/裸名/单 exe）、`expand_env`（已知变量替换、未知变量原样）、`strip_cmd_prefix`；`cargo test installed_programs` 5 条全绿；`npm run gate` 70 个源文件 R1–R7 全绿 | 已完成：5 passed / 0 failed（含实跑 .cmd 引号正反例）；gate 全绿 | 已完成 |
| BH4 | 出包与取证：`set_version 5.4.8`、`build-chain`（后台）、用两条 HKCU 探针（正常 `ok.cmd` / 坏路径 `C:\NoSuchDir\…`）在离屏实例上点卸载，正常必须拉起并写 marker、坏路径必须报错；机侧截图 | 已完成 · 5.4.8：包 28,502,812 B（sha256 4D2905CC…E4A47）；坏路径探针界面回执「找不到卸载程序…」贴出原命令、正常探针 pid 149812 / exited=true / exit_code=0 且 marker 写出；两行回执就地取证 | 已完成 |
| BH5 | 发布链：`publish.ps1` 推到 stable + `check_channel.ps1` 自检、tag `v5.4.8`、Release、交付 zip 与截图（GET 核验）、台账与清理 | 已完成 · 5.4.8：stable/test 清单 5.4.8、包 GET 200 / 28,502,812 B / application/octet-stream、signature 324 字符；tag v5.4.8 + Release；交付 zip 28,492,355 B（sha256 B699A1D8…67BAFF）GET 200 核验通过 | 已完成 |

## 批 BX（发布链路热修，不升版）· 装了 5.4.7 还报「已是最新」

现象：5.4.3~5.4.7 五批都建了 `vX` 版本 Release，但都没跑 `publish.ps1`，更新通道（stable / test）的清单与安装包一直停在 5.4.2 —— 客户端读通道清单，自然报「已是最新」。这不是网络问题，是发布只做了一半。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| BX1 | 通道修复：`publish.ps1` 把 5.4.7 推到 stable 并把清单镜像到 test | 已完成：stable/test 清单 `version=5.4.7`；包 `GET 200 / 28,501,651 B / application/octet-stream`（与本地一致）；signature 解码 324 字符 | 已完成 |
| BX2 | 加发布后自检 `scripts/check_channel.ps1`：通道清单版本 = 当前版本、包 200 且字节数一致、signature 非空 | 已完成：绿跑 exit 0（两通道 eq）；造红两次 exit 1（拿 28,491,193 B 的交付 zip 冒充本地包 → 报两通道字节数不一致） | 已完成 |
| BX3 | `docs/updates.md` §4 加第 4 步自检，并写明「版本页 ≠ 通道」 | 已完成：`gh release create` 只建 notes，客户端只读 `latest-<channel>.json` | 已完成 |
| BX4 | 端到端取证：装着的 5.4.2 里点「检查更新」应查到 5.4.7 | 已完成：5.4.2（`C:\Program Files\Dockio`）离屏 + CDP，`app_build_info=5.4.2`、`update_check(stable/test)` 均返回 `version 5.4.7 / current_version 5.4.2`；界面渲染「发现新版本 v5.4.7」+ 发行说明 + 「下载并安装」，`foregroundIsTarget=false` | 已完成 |
| BX5 | 检查更新的等待没有底：`update_check` 走插件默认请求，无超时、无阶段反馈，本机实测点了要 12 秒才出结果，期间只有「正在检查…」 | 待开工：给检查加超时（>20 s 收口为「网络不稳，稍后再试」且可重试）+ 显示已耗时；出口判据是断网场景 20 s 内必须给出可重试的错误态，不是一直转 | 已完成 5.5.0（根因是 `UpdaterBuilder` 默认不设 `.timeout()`，插件注释原话「不设置就永不等」；改检查 20 s + 外层 22 s 双收口，装机下载单独 600 s，四码 `update_timeout`/`update_offline`/`update_manifest_missing`/`update_manifest_bad` 翻人话，`update://check` 500 ms 心跳给 `connecting`→`slow`→`done` 带 `elapsed_ms`；机侧三态：正常 2,257 ms 出「已是最新 v5.5.0」、黑洞 1.4 s「正在连…1 s」→ 9 s「网络慢（已 9 s，最多 20 s）」、收口 `closedAtMs=20059` 且 `closedIn20s=true` 只剩「重试」） |
| BX6 | 装机包下载断了没有明细：28 MB 走 GitHub，国内中途断是常态；现在只有插件的 `update_failed:<原文>`，用户看不到「下到多少 MB 断的」，也没有明确说重试是从头下 | 断网中断后界面给出「下载在 n MB 处断了（共 28 MB）+ 重试」，并明说重试从头；出口判据是人为掐断一次下载能读到字节数与重试口径 | 已完成 5.5.1：后端 `download_failure_code(downloaded,total,msg)` → `update_failed_download:<已下>:<总长|0>:<插件原文>`，两个原子量取下载回调累计；机侧点下载（包地址 404）读到「下载在 0 B 处断了（服务端没给总长）。重新下载会从头再来。」+ 按钮「重新下载」，点后错误码仍是 `update_failed_download:` 前缀（走下载链路而非回检查）；非零断点同一码同一模板，真机未造出，已在 release notes 写明 |
| BX7 | 检查更新成功态看不到清单时间：只显示「发现新版本 vX」，看不出通道清单是新的还是几天前推的（发布只做一半那类事故，界面无从判断） | 成功态补一行「清单发布 <日期>」；出口判据是与通道 Release 的 `published_at` 对得上 | 已完成 5.5.1：后端 `iso_date()` 走 RFC3339，`UpdateInfo.date` 不再是 `OffsetDateTime` 的 Display；机侧探针 `data-update-manifest-date=2026-12-28T00:12:00Z`、界面「清单发布 2026-12-28 08:12」，与假清单 `pub_date` 同一时刻（UTC+8）；`cargo test updater` 6 passed（含 `manifest_date_is_rfc3339`） |
| BX8 | 通道失败只分四码，5xx/限流/HTML 错误页全归 `update_manifest_missing`，界面说成「发布侧还没发到这个版本」——本轮造阱时 raw.githubusercontent 502/503 与真 404 得到同一句话，指错方向 | 造一个 5xx 通道（或让 CDN 返 503 页），界面必须说「通道忙 / 服务端出错，稍后再试」，不能说出「还没发到这个版本」；只有 404 才允许叫 missing | 已完成 5.5.2：根因在插件——`tauri-plugin-updater` 2.14 的 `check` 对非 2xx 只 `log::error!`、把状态码丢掉，最后统一 `Error::ReleaseNotFound`。改为「失败后复核」：只在得到 `update_manifest_missing` 时自己发一次 GET 取状态码，`channel_status_code()` 分出 404/410 → missing、403/429/5xx → `update_channel_busy:<status>`、其它 → `update_channel_status:<status>`，2xx 无清单 → `update_manifest_bad`；`update_check` 与 `update_install` 的 check 失败走同一个 `refine_code`，两个按钮不各说一套。机侧：`DOCKIO_UPDATE_BASE=https://httpbin.org/status/503` 读到 `data-update-error-raw=update_channel_busy:503` + 「通道忙：服务端回了 503，不是「没发到这个版本」。等一会儿重试。」；换 `/status/404` 读到 `update_manifest_missing` + 「通道里没有这份清单：发布侧还没发到这个版本。」；两次均 `foregroundIsTarget=false`、`fgRestored=true`；`cargo test updater` 7 passed（新增 `channel_status_splits_missing_from_busy`） |
| BX9 | 本轮自查出的判据冲突：复核 probe 自带 8 s 超时，独立于「检查 20 s 内收口」，最坏 20+8=28 s，把 BX5 定的出口在数上打穿 | 复核的时间必须来自检查的剩余预算，不能另起一份；出口判据是常量关系可断言（`PROBE_TIMEOUT_SECS <= CHECK_TIMEOUT_SECS`、`PROBE_MIN_SECS <= PROBE_TIMEOUT_SECS`），且检查端传 `CHECK_OUTER_SECS - started.elapsed()` | 已完成 5.5.2：`probe_manifest_status(url, budget)` 内部 `budget.clamp(PROBE_MIN_SECS=2, PROBE_TIMEOUT_SECS=8)`；`refine_missing`/`refine_code` 接 `budget`，`update_check` 传剩余预算、`update_install` 给满 8 s；`check_deadline_beats_the_slow_notice` 补两条断言；`cargo test updater` 7 passed |

## 批 BQ（5.4.7）· 设置页在 4K 下别只占四成宽

5.4.6 把段入口挪到顶上之后，机侧读数顺带暴露出另一件事：`.settings-body` 的 `max-width: 1400px` 是「一段两列、每列 700」时的口径，在 4K 200% 全宽（CSS 3787）下只占 47% —— 页签条与卡片一起挤在左边，右边 2000 多像素是空的。这个上限该不该动、动了要不要跟着加第三列，先用白盒试排量过再定，不拍脑袋改。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| BQ1 | 设置页宽屏密度：`.settings-body` 上限 1400 → 1800、`.settings-tabs-wrap` 同值跟上；段内列数改为 `repeat(auto-fill, minmax(520px,1fr))`；宽卡 ≥1650 视口只占两列 | 已完成 · 5.4.7（`2507d86`）：试排四档后定案。实测 3787 档 `bodyW=1800 / 3 列 / 单卡 589 / fill 47.5%`（旧 1400 / 2 列 / 692 / 37%）；1320 档 `bodyW=1190 / 2 列 / 587 / 90.2%`（旧 1189 / 586，没变） | 已完成 · 5.4.7 |
| BQ2 | 门禁：新增三条（条与内容同上限 / 列数不写死且每列下限 ≥420 / 宽卡有按列数收窄的媒体） | 已完成 · 5.4.7（`2507d86`）：三条逐一造红 exit 1、还原 exit 0；`npm run gate` 70 个源文件全绿 | 已完成 · 5.4.7 |
| BQ3 | 出包与取证：`set_version 5.4.7`、`gate`、`build-chain`（后台）、离屏 + CDP 在 1319 / 3787 两档取原图与读数、发布、交付 zip 与原图（GET 核验）、台账与清理 | 已完成 · 5.4.7（`2507d86` / tag `v5.4.7`）：四段 EXIT=0、`ALL_ELAPSED=429`、`BUILD_EXIT=0`；setup 28,501,651 B；`foregroundIsTarget=false`；1319 档仍 2 列；zip + 两张原图三条 GET 全 200 且字节数一致 | 已完成 · 5.4.7 |
## 批 BP（5.4.6）· 设置页的段入口挪到顶上，并且跟着滚

设置页从 3.1.0（批 L2）起就是四段常驻一页 + 左侧 180 px 纵栏。常驻这个口径仍然成立（切换式分段在宽窗口只剩两行设置项、其余全空），要换的是入口的位置：纵栏在宽窗口里只做对了一件事——省掉一条横向栏，代价是把正文整块右推 180 px；滚到第二屏它还跟着内容一起滚走，「我在哪一段 / 怎么跳到下一段」这两件当页导航该回答的事全没了。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| BP1 | 段入口改为顶部横排页签：删掉 `.settings-split` / `.settings-rail` / `.settings-rail-item` 与窄窗 `select` 分支，`Settings.tsx` 不再按 `narrow` 分两套渲染；四段容器 `data-settings-block` 与 URL `?tab=` 语义不变 | `Settings.tsx` 内不出现 `settings-rail` / `settings-split` / `settings-select`；四段 `data-settings-block` 齐全；`?tab=instance` 深链仍落到那一段 | 已完成 · 5.4.6 · 三个旧类在 `Settings.tsx` 与 `main.css` 里均为 0 处；四段容器齐全；点「系统」后 `location.hash` 变 `#/settings?tab=system`、`active=system`；`useNarrowViewport` 连带从该页移除 |
| BP2 | 页签条吸顶常驻：`.settings-tabs-wrap` 用 `position: sticky; top: 0` + `background: var(--color-bg)` 实底 + 与内容同宽 1400 + 向上 20 px 同色底盖残影；`.settings-tabs` 允许横向滚（`overflow-x: auto`、隐藏滚动条），`.settings-tab` 不换行；选中态是压在分隔线上的 2 px accent 底线；滚动点亮阈值跟着页签底边走（不再写死 140） | 宽窗滚到第二/第三段时页签条上沿仍在滚动容器顶部；窄窗 4 个中文段名一行放得下、英文段名横滚不换行；页面无横向溢出；点任一段页签跳过去后亮着的那条就是该段；页签条与内容同宽；吸顶时向上 20 px 不留残影 | 已完成 · 5.4.6 · 1319 档：`position=sticky` / `top=0px` / `background=rgb(238,242,249)`、条 1189 宽 43 高（滚前 top=148、滚后 top=76 不随内容走）、4 个页签 89/76/63/50 一行、`navScrollW=navW=1189`、`docScrollW=1319` 无横向溢出、`sysTop=titleTop=154`（页签底 119 + 35，标题未被压）、`active=system`；3787 档：`wrapW=bodyW=1400`、`active=system`、`sysTop=154`、`docScrollW=3787`；像素采样 CSS 60–86 全为 `(238,242,249)`，吸顶上方残影被同色底盖住 |
| BP3 | 门禁换判据：`probe_receipt_blocked.cjs` 里钉左栏结构的三条随结构失效，换成吸顶 / 实底 / 同宽 / 不换行 / 段首留白五条 + 滚动点亮取阈值一条 + 反向一条（旧类不许回来）；`.settings-block` 的 `scroll-margin-top` 8 → 56（页签 43 + 余量） | 各条逐一造红（去 `sticky`、去 `overflow-x`、`scroll-margin-top` 回 8、塞 `settings-rail`、去 `max-width`、阈值回 140）各 exit 1 且报出对应那句；还原后 exit 0；`npm run gate` 全绿 | 已完成 · 5.4.6 · 六次造红全部 exit 1 并各报对应句（`没吸顶` / `没有 overflow-x` / `scroll-margin-top 小于吸顶页签高度` / `还留着 settings-rail` / `没跟内容同宽` / `缺 querySelector(".settings-tabs-wrap")`），逐次还原 exit 0；`npm run gate` 全绿：70 个源文件、R1–R7 通过、i18n 三向不报；其中「滚动点亮」那条第一版断言裸类名 `settings-tabs-wrap` 时照样绿（JSX 的 className 本来就有它），改断言整个 `querySelector(...)` 才红 |
| BP4 | 出包与取证：`set_version 5.4.6`、`gate`、`build-chain`（后台）、离屏 + CDP 在 1319 与 3787 两档取「页签在顶 + 点页签跳段后高亮跟手 + 滚到第二段仍吸顶」原图、双通道发布、交付 zip 与原图（GET 核验）、台账与清理 | 四段 EXIT=0；`foregroundIsTarget=false`、全程不动真实鼠标键盘；两档原图各一张且 GET 200 字节数一致 | 已完成 · 5.4.6 · 定稿版 SIDECAR/TEST/GATE/BUILD 全 0、`ALL_ELAPSED=445`；包 28,487,698 B / sha256 `99240087…D491`、`.sig` `B2A1D372…7B60`；离屏 `foregroundIsTarget=false`、`fgRestored=true`，跳段走 `element.click()` 合成事件、宽档切换走 `SetWindowPos`，全程未动真实鼠标键盘；zip 28,477,237 B / `16A96468…F84F`，zip + 两张原图 GET 200 且字节数一致（781,263 / 506,214 B）；本批构建 3 次（首版暴露「跳段高亮判回上一段」、二版暴露「条横贯整窗 + 吸顶残影」、三版定稿），只发 5.4.6 一版 |
## 批 BN（5.4.4）· 磁贴宽度上限不再是一个固定数

5.4.3 把列数改成跟方案数走，单张仍写死 720。这个数是在「1319 窗口、两条方案」下定的，那时两张刚好铺满；到 4K 200% 全宽（CSS 3623）同两条只占 1448、右边空 2175，控制区看起来像整块漏了。改法不是补占位卡（5.4.3 已否），也不是把卡无限拉宽（会成两张 1800 横幅、曲线平得看不出折点），而是让上限跟着本行均分宽走。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| BN1 | 磁贴单张上限从固定 720 改为 `clamp(340, min(900, span))`，`span = (容器宽 − 间距 × (列数 − 1)) / 列数`；`main.css` 的 `auto-fill` 回退值与注释同步（改一处必须改两处） | 1319 档 N=2 → 2 列 573 铺满（与原行为一致）；4K 全宽 N=2 → 2 列 900（不再 720）；N=4 → 4 列 899、N=5 → 5 列 718，两种都铺满容器 | 已完成 · 5.4.4 · 实测：`innerWidth=3787` 时 N=2 → `900px 900px`（两卡 900、行宽 1808/3623）；N=3 → 3×900；N=4 → `899px ×4`、rowW=3623=gw（铺满）；N=5 → `718px ×5`、rowW=3623=gw（铺满）；`innerWidth=1319` 时 N=2 → `573px 573px`、行宽 1154/1155；N=5 → `379px ×3`、排 3+2 |
| BN2 | 磁贴 4–5 列档实测（清 AN5 挂账）：用界面自己的「+ 新建方案」临时建 3 条（默认停用、同占一个通道但不抢占），量完即删 | 至少 4 条方案时读 `data-fan-tile-cols=4`、5 条时 `=5`；5 张之和 + 间距 ≤ grid 宽；删完方案库回到 2 条且 `fan-profiles.json` 无残留 | 已完成 · 5.4.4 · 5 条时 `data-fan-tile-cols=5`、5×718+32=3622 ≤ 3623；4 条时 `=4`、4×899+24=3620 ≤ 3623；删完读回 `n=2`、`fan-profiles.json` 只剩 `fc-gpu` / `fc-cpu`（均 enabled，与改前一致）、无「BN测」串 |
| BN3 | `curveDragHint` 已无引用点（右栏重写时删了那行提示，key 仍在语言包，gate 不报红）：要么删 key，要么把该提示放回曲线图下方 | 语言包里该 key 或被删、或有两处引用；`i18n:check` 不因孤立 key 报红 | 已完成 · 5.4.5 · 提示放回曲线图正下方、只在 `!locked && !busy` 时渲染；实测 597×20 CSS、top 543，响应区底 710 / 弹窗底 877 → 余 167 px 未裁；该键已不在孤立列表 |
| BN4 | 顺手补的门禁：`check_i18n_refs.cjs` 原正则只匹配 `t("tools.*")`，monitor / settings / cleanup 段的键正反两向都没人查（孤立键就是从这条缝溜过去的）。改成三向：全量正向缺键、zh/en 单侧键、反向孤立键对比 `scripts/i18n-orphans.baseline.txt`（新增即红） | 两个方向都先证明会红：塞孤立键 → exit 1；塞代码里没有的键 → exit 1；还原后 exit 0 | 已完成 · 5.4.5 · 语言包改对象求值（逐行正则会在「同键一行」漏取，上一版因此误报 30 个缺键）；读数 zh 2306 / en 2306 叶子、代码引用 1706、缺键 0、单侧 0、孤立 96（全在基线内）、基线消失 0；两条会红验证均 exit 1，还原后 exit 0 |

## 批 AN · 只能真人到场或用户拉窗才能验的四项（验证批，读数落在 5.4.3 / 5.4.4，未单独出包）

5.4.2 交付后对界面本身做了一轮评价。两处结论：磁贴右边缘的空档不能靠「补一张占位卡」消，占位卡要补几张取决于档位（1319 宽 3 档补 1、1460 宽 4 档补 2、1920 宽 5 档补 3），方案只剩 1 条时更要补 4 张——缺口没消掉，只是把缺口画成了占位块，而且和已有的「新建方案」按钮重复。真正的口径是列数由方案数决定：`cols = clamp(1, min(N, nMax), 5)`，`nMax = floor((W+gap)/(minCol+gap))`；`N` 小到卡宽超过 720 时不再拉宽，按 720 左对齐留白（否则两张卡被拉成 1900 长条，曲线平得看不出折点）。缺口只在「方案数 ≥ 档位」时出现，那才是网格常态。

弹窗的问题不是「用弹窗」这个形式，是内部布局：高度被 `max-h 86vh` 与内容互相顶，底部的响应六格只露半截；左栏 602 宽堆了名称、方式、5 行通道、温度源、4 行点表、加点、响应，右栏 336 里只有一张 303×196 的图和三行说明，下面空一片；点表按表单排（`40` 两位数占 104px 输入框、行高 48），这是左栏被撑爆的直接原因；表头 `w-[104px]` 与行内箭头 `w-4` 差 4px，两列标题与输入框不在一条线上；通道副行每行重复同一串板型。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AM1 | 磁贴列数跟方案数走：`FanControlCard` 里去掉 `.fan-tile-grid` 的 `auto-fill` 档位铺排，改由容器宽 + 方案数算列数并写 inline `gridTemplateColumns`；卡宽上限 720，超了按 720 左对齐；方案 ≥ 档位时行尾留空（不补占位卡） | 1319 容器 · N=2 → 2 列各 ~655.5 且右侧无空档；1920 · N=2 → 2 列卡宽夹在 720；1319 · N=7 → 3+3+1；4K 全宽 N=5 → 5 列 720 级；窗口收窄到 700 时 N=2 → 2 列不塌成 1 张全宽 | 已完成 · 5.4.3 · 真实窗口（1332 物理 / 1319 CSS）实测 `data-fan-tile-cols=2`、`grid-template-columns: 573.5px 573.5px`、两卡 574×332、grid 宽 1155、右侧空档 1px（取整）；宽屏档为算式未实测：W=1700 → `cols=min(2, floor(1708/348)=4, 5)=2`、卡宽夹 720 左对齐 |
| AM2 | 弹窗按「谁来管、管什么」重排：弹窗 1000×720（原 940×560）；左栏 360 只放名称 / 方式 / 通道 / 温度源；右栏放曲线（铺满容器）+ 横向点条 + 响应 + 写到；点表 4 行 → 横向点条（每格两行：`序号 温度°C` / `→ 占比%`，右上角删除，12 点自动折排）；响应六格压成一行六列；表头与行同列宽（消灭 4px 偏移） | 弹窗内 `[data-fan-response]` 六个输入框底边全部落在弹窗底条上方可视区内（不再被裁）；点条 4 点占高 ≤ 52px、12 点 ≤ 156px；曲线 svg 宽 ≥ 右栏内容宽 − 2px；表头与首行温度/占比输入框左边差 ≤ 1px | 已完成 · 5.4.3 · 弹窗实测 1000×720（top 676.5 / bottom 1396.5）、曲线 svg 597×260、点条高 64（4 点）、5 个数字输入底边 1197（底条上方 199px，不裁）、提示格 166 宽两行全文；实际排成**七列**：五格数字 + 提示跨两格（原定六格，机侧按可读性改，六格时提示被省略号切掉） |
| AM3 | 通道行与曲线标签：通道副行只留会变的那句（占用者 / 停转原因），板型串上提到分组标题只出现一次；曲线折点百分比错开到点下方、工作点胶囊移到不压线的位置 | 通道副行不再含板型号（`MSI MAG` 在整个弹窗内出现 ≤ 1 次，仅在分组标题）；折点标签矩形与折线路径相交数为 0 | 已完成 · 5.4.3 · `MSI MAG` 在弹窗内出现 1 次（仅分组标题，且 titleW=scrollW=98/123 未截断）；折点标签落位：4 点时相对点 166.8 / 144.4（上方），107.4 与 29（翻到点下方避线）；组内同一占用者合并成组标题一句「本组 4 路 · FanControl · CPU」，行内副行 0 条（原 4 条同串带省略号） |
| AM4 | 出包与取证：`set_version 5.4.3`、`gate`、`build-chain`（后台）、静默安装、离屏 + CDP 取两档窗口的磁贴与弹窗原图、双通道发布、交付 zip 与原图（GET 核验）、台账与清理 | 四段 EXIT=0；`foregroundIsTarget=false`、全程不动真实鼠标键盘；原图覆盖「2 条方案 2 列铺满」「弹窗曲线形态全可见」两态 | 已完成 · 5.4.3 · SIDECAR/TEST/GATE/BUILD 全 0、ALL_ELAPSED=420；离屏 `foregroundIsTarget=false`、`fgRestored=true`、全程无前台位移；本批出包 3 次：①2 列与弹窗首版 ②修通道列表渐隐 / 组标题占用者 / 响应提示跨列 ③组标题收短（板型不再被截） |

## 批 AN（5.4.4）· 只能真人到场或用户拉窗才能验的四项

批 AM 把能后台验的都验完了。剩下四项不是代码问题，是「验的条件不在取证这一侧」：

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AN1 | 曲线拖点手感：跟手程度、命中半径、放下后是否想再微调；顺带定点条要不要保留输入框（现在图与点条两处都能改，用户还没表态） | 用户亲手拖 1 条方案并给一句结论；含「要不要留输入框」的选择 | 已完成 —— 用户结论：拖动手感可以，输入框保留，图与点条两处改值不冲突；同时提出光标无描边难识别、建/编辑方案弹窗可读性差，并入 CG6 收口 |
| AN2 | 托盘「风扇曲线」子菜单真机点击（Z4 延续）：Win11 托盘图标在隐藏区，UIA 不暴露、溢出面板 GDI 抓屏为黑块，只能真实鼠标点，必然占前台 | 点开后曲线子菜单项与面板内方案一一对应，截图一张 | 已完成 官方 5.6.1 隔离桌面：点任务栏隐藏图标 →「Dockio」托盘图标右键 → 展开「风扇方案」，子菜单 `FanControl · GPU` ✓、`FanControl · CPU` ✓、`全部停用（交回 BIOS）`，与监控中心「方案 2 个 · 启用 2 个」两卡逐项对应；原图 227×81 `cg11-tray-profiles.png`，sha256 `e930335adf0498573d22ae6fd39ef9590b73d67bb8aed5b2c59332b94d6f1f44`（2026-12-31） |
| AN3 | 宽屏档实测：状态区要在 4K 200% 一行 3 列、磁贴 4–5 列。现在 1319 实测 2 列，宽屏只有 `cols=min(N, floor((W+8)/348), 5)` 的算式 | 用户把窗口拉到全宽（≥1536 视口）后读数：状态区每行列数、`data-fan-tile-cols`、卡宽是否夹在 720 | 已完成 · 5.4.3 未改码，离屏 3800 物理宽窗口（`innerWidth=3787`，约等于 4K 200% 全宽 3840）读数：状态区 `grid-template-columns: 1203.66×3`、首行 3 格 ✓；磁贴 `data-fan-tile-cols=2`、`720px 720px`、两卡皆 720（封顶生效）、卡右沿 1448 / grid 3623 → 右侧留白 2175（N=2 的必然结果） |
| AN4 | 弹窗新词条的英文长度复核：`{n} in group · {owner}` / 响应提示在 en 下是否撑破 342 宽的分组标题行 | en 下分组标题 `scrollWidth ≤ clientWidth`（同 zh 的 98/123 读数） | 已完成 · 5.4.3 未改码，不动语言、不落盘，把组标题占用句临时换成 en 版量宽度：`4 in group · FanControl · CPU` 占 79、`1 in group · FanControl · GPU` 占 80（比中文句更短）；板型 `title.scrollWidth = clientWidth = 98 / 123`，未被压 |
| AN5 | 磁贴「一行 4–5 张」档实测：本机只有 2 条方案，`cols=min(N, floor((W+8)/348), 5)` 里的 N 到不了 4，档位只能靠算式 | 至少 4 条方案时在同一窗口读 `data-fan-tile-cols`（应 4）与 5 条时（应 5），并确认上限夹紧后 5 张之和 ≤ grid 宽 | 已完成 · 5.4.4 · 见 BN2：3787 窗口下 4 条 → `cols=4`、5 条 → `cols=5`，两档行宽都到 3623（铺满）；临时方案删净，库回 2 条 |

## 批 AL（5.4.2）· 图上直接拖点，磁贴换行不再挤成一坨

5.4.1 交付后用户点「排进下一批」，把两处收进来：磁贴换行时行距与卡片间距同值（`gap: 8px` 横向纵向一个数，两行贴在一起看不清是两组）、以及从 5.2.0 就挂在 AH4 的「曲线图上直接拖点」。AH4 的出口判据本来是「拖拽手感必须真人在场验收」，这一轮把代码做出来、机侧用 CDP 合成指针事件验几何与数值，手感留给用户自己点。

顺带修一个从没被写进清单的缺陷：前端 `TEMP_MAX = 100` 会把 `fc-gpu` 的 110/120 两个点夹成 100（sidecar 侧 `FanProfiles.cs:922` 允许 -20…120），只要在弹窗里动一下那两个点的温度，方案就被改坏了。拖点要能拖到 120，这条必须同批对齐。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AL1 | 磁贴换行行距：`.fan-tile-grid` 的 `gap: 8px` 拆成 `column-gap: 8px` / `row-gap: 16px`，横向仍是卡间距、纵向换行时留出一倍呼吸 | 白盒探针（无头 Edge，造 6 个占位格、容器 1333）读到 `row-gap: 16px`、`column-gap: 8px`；两行卡片 `top` 差 − 卡高 = 16；4K 全宽仍 5 轨 | 已完成 · 5.4.2（机侧读数：`row-gap: 16px`、`column-gap: 8px`；临时容器 1333 宽 → 3 列 439px、两行 `top` 0/116（卡高 100 + 行距 16）；档位 1460→4 列 359、1920→5 列 377.6、3660→5 列 725.6） |
| AL2 | 曲线图上直接拖点（承接 AH4）：`CurvePreview` 增 `draggable` 与 `onPointDrag`，命中圆 `pointerdown` 起拖、`setPointerCapture` 跟手、`pointerup` 落点；拖动中折点旁跟一个实时读数胶囊（`data-fan-drag-label`）；命中圆可 `Tab` 聚焦，方向键 ←/→ 改温度 ±1 °C、↑/↓ 改占比 ±1%；温度夹在 `[TEMP_MIN, TEMP_MAX=120]`、占比夹 0–100，拖出绘图区被夹回区内（`pointerdown` 时冻结轴域，避免拖动中扩轴让点自己跑） | CDP 合成拖拽把 `fc-gpu` 的 90→70 点拖到 100 °C / 100%：`[data-fan-point]` 对应行两个输入框值同步变 `100`/`100`，`points` 属性随之改；拖动中 `[data-fan-drag-label]` 出现且文字为 `<温度>°C · <占比>%`；↑ 键一次 +1%、← 键一次 −1 °C；拖到绘图区外（`x=-50`）时温度被夹到轴左沿而非负值；磁贴（`compact`，无 `draggable`）图上不出现拖拽光标与拖拽元素 | 已完成 · 5.4.2（CDP 合成指针，全程不动真实鼠标：`fc-gpu` 第 5 点 90/70 按住拖到 (1043,303) → `[data-fan-drag-label]` 读 `100°C · 100%`、`points` 变 `40/15,50/20,60/30,80/40,100/100,110/70,120/100`、表第 5 行两输入框同步 `100`/`100`；松手后 label 消失、值保留；拖出绘图区左侧 x=700 → `30°C · 40%`、右侧 x=1200 → `120°C · 40%`；聚焦第 6 点后 ↑ 与 ← 各一次 → 110/70 变 `109`/`71`；磁贴曲线 `data-fan-curve-draggable=0` 且 `[data-fan-curve-point]` 数量 0） |
| AL3 | 温度上限对齐 sidecar：`FanProfileDialog` 的 `TEMP_MAX` 100 → 120；折点输入框、`addPoint`、拖点共用同一上限；图上轴域仍按方案自适应（末点 120 时轴到 120） | `fc-gpu`（末点 120）在弹窗里把 110 点改成 115 保存后档案仍为 115（不再被夹成 100）；`profile_get` 回读一致；轴 `data-fan-curve-span` 仍 `30-120` | 已完成 · 5.4.2（`TEMP_MAX` 100→120：拖点把第 4 点拖到轴右沿得 `120°C · 40%`、第 5 点拖到 100 均未被夹到 100；`data-fan-curve-span` 全程保持 `30-120`。保存路径未走：那会把用户 `fc-gpu` 档案改掉，只验到表单与图上） |
| AL4 | 出包与取证：`set_version 5.4.2`、`gate`、`build-chain`（后台）、静默安装（比 sidecar 哈希）、离屏窗口 + CDP 合成指针事件与按键、两档宽度取证、双通道发布、交付 zip 与原图（GET 核验）、台账与清理 | 四段 EXIT=0；`foregroundIsTarget=false`、全程不动真实鼠标与键盘（指针事件走 CDP `Input.dispatchMouseEvent`）；原图覆盖「弹窗拖点后表与图同步」「拖动中的实时读数」「磁贴换行行距」三态 | 已完成 · 5.4.2（四段 EXIT=0、`ALL_ELAPSED=494`；包 28,494,076 B / sha256 `72F6F218…3E00`；静默安装 exit 0 → app 5.4.2、installed sidecar = dist = `C64C8B93…E6A5`；离屏 `foregroundIsTarget=false`、`fgRestored=true`、`rect L=-4000 W=1332 H=868`、折点表与图全程走 CDP 合成指针与按键；发布 stable+test 双通道均 5.4.2 并删旧 5.4.1 资产；zip 28,483,610 B / sha256 `3BEA6E06…3D28`、三张原图 485,856 / 484,725 / 807,709 B 四项 GET 200 且字节数一致；台账 **DT-2561**（前端上限窄于后端允许域）与 **WT-748**（相邻行当插入锚点吃掉守卫）入库 `947e499`、未推送 0，原报 DT-2557 / WT-746 因跨机撞号被顺延） |

## 批 AK（5.4.1）· 磁贴不跟着窗口塌成全宽

5.4.0 交付后用户直接问：「为什么把风扇控制改成了全宽的大卡片」。核对后确认是档宽下限的问题：`minmax(680px,1fr)` 只有容器接近 3660 px 才折得出 5 档，用户 1333 px 宽的窗口里容器约 1060 px，磁贴就塌成一张横贯整块的大卡。5.4.0 量到的 `726.195px ×5` 没错，错在测它的那次把离屏窗口加宽到了 3840 px——判据换了前提，结论只在那个前提里成立。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AK1 | 磁贴档位：`src/styles/main.css` 新增 `.fan-tile-grid`，档宽从固定 680 px 改为 `clamp(340px, 19%, 720px)`，仍是 `auto-fill`（方案少于档位空着右边，不铺满） | 无头 Edge 逐宽度实测列数与轨宽：1060→3×348、1333→3×439、1460→4×359、1920→5×377、3660→5×726（4K 全宽维持 5 张）；旧 680 口径同表对照，1060/1333 均为 1 列 | 已完成 · 白盒实测（无头 Edge 9568，六个占位格 gap 8）：见 `docs/release-notes/5.4.1.md` 对照表 |
| AK2 | 曲线按容器实测宽重画：`CurvePreview` 用 `ResizeObserver` 量 svg 实际宽度当 viewBox 宽，高度固定 142/196 px，不再靠 `w-full` 把 320 宽的图等比拉伸 | 磁贴上图内刻度与折点标签为设计字号（不再放大 2.27 倍）；磁贴高度不随窗口宽度变化；窄卡 348 px 下曲线可读宽约 324 px，折点与胶囊避让仍成立 | 已完成 · 代码 + 门禁（R1–R7、i18n 全绿） |
| AK3 | 出包与取证：`set_version 5.4.1`、build-chain、静默安装（比 sidecar 哈希）、离屏取证必须在**用户窗口真实宽度**与 4K 全宽两档各量一次 | 四段 EXIT=0；installed sidecar sha256 = 仓库 dist；`foregroundIsTarget=false`；1060/1333 宽容器下磁贴列数 = 3、`gridTemplateColumns` 不含单轨 1000 px 以上；4K 全宽仍 5 轨 | 已完成 · 5.4.1：四段 EXIT=0；包 28,499,347 B / sha256 `EA4050E7…D7CA`；静默安装 exit 0，installed sidecar = dist = `22CD82CD…3B04`，app 5.4.1；离屏 `foregroundIsTarget=false`、`fgRestored=true`。用户窗口宽（物理 1332×868 / dpi 192 → `innerWidth=1319`、容器 1189）磁贴 **3 列 380×332**、曲线 svg **354×142 / viewBox `0 0 354 142`**、三列事实每格 114 宽无溢出、胶囊 `overlapped: []`；4K 全宽（`innerWidth=3827`、容器 3697）**5 轨 726.195px**、卡高 332 |
| AK4 | 发布、交付、台账与清理 | 双通道清单 5.4.1；交付 zip 与原图 GET 200 且字节数一致；台账录入「档位下限写死导致窄窗塌成全宽」一条；过程文件逐项 `exists=False` | 已完成 · 5.4.1：`stable`/`test` 均 5.4.1（旧 5.4.0 资产已删）；zip 28,488,892 B / `application/zip`、两张原图 565,236 B 与 1,053,368 B 均 `image/png`，三项 GET 200；台账 **DT-2553**（验收加宽窗口先改前提）、**DT-2554**（固定 viewBox 拉伸放大图内文字）入库 `b00b6f7`、未推送 0；提交 `288e546` + tag `v5.4.1`；过程文件删除后逐项 `exists=False` |

## 批 AJ（5.4.0）· 卡面只说结论，启动即读

5.3.0 把三笔账摆上卡面之后，两件事露出来了：

- **卡面读数被范围带偏**：`fc-cpu` 显示「实测 0–673 RPM」——0 是没接风扇那一路的真读数，但摆在卡面上，
  看起来像「有一路停了」。卡面是摘要位，该给结论（最快一路），明细留给 title 与状态区。
- **启动即读只读一次**：`primeMonitor` 在启动后 200 ms 打一发，失败就再也不读；预热快照 15 s 就又算过期。
  用户开机三五分钟再点开监控，首帧仍是空的——这正是「点开页面还要等」那个毛病。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AJ1 | 卡面「实测」改给结论：多路方案取**最快一路**，不再显示跨 0 的 min–max 范围；0 RPM 与未回报的路不隐瞒——仍在状态区通道行（停转 / 无转速回报）与 facts 的 title 明细里 | `fc-cpu` 卡面为单值（最快一路，`673 RPM` 这种）而非 `0–673 RPM`；`[data-fan-profile-facts]` 的 title 仍含各路明细；停用卡仍是 `—` | 已完成 · 5.4.0：`fc-cpu` 卡面 `写入 31% / 回读 31% / 实测·最快 856 RPM`（单值；title 为 `机箱后（Fan #1） 856 RPM · Fan #2 574 RPM · 机箱前（Fan #5） 482 RPM · Fan #6 704 RPM`）；`fc-gpu` 单路标签仍「实测」，`15% / 15% / 539 RPM` |
| AJ2 | 启动即读到「随时点开都有数」：`primeMonitor` 失败重试（0.2 s → 1 s → 3 s，服务刚起时管道还没通就白读了）；窗口可见时每 15 s 静默保一次新鲜；`WARM_MAX_AGE_MS` 15 s → 30 s | 冷启动 3 分钟后点开监控页，首帧即有读数（`data-fan-cache=1` 只在真值回填的几百毫秒里出现）；服务未就绪的首次失败不再让预热永久为空 | 已完成 · 5.4.0：清空本地首屏缓存、在仪表盘停留 45 s 后进监控页，首帧 41 ms 内 `rows=8 / cards=2 / data-fan-cache=1 / pending=false`（三次装机同判据：38 / 32 / 41 ms） |
| AJ3 | 机侧复核 AG4：曲线末端点标签贴右边界不越绘图区（5.2.0 已按 `nearRight` 内缩，挂账等真机复核） | CDP 读末点 `<text>` 的 `x` 与 `textAnchor`，右侧不越 `padL+plotW`；截图目视标签完整 | 已完成 · 5.4.0：`fc-gpu` 曲线 `span=30-120`，末点 `100%` 标签 `x=306 anchor=end`（右沿 308）不越绘图区，末档刻度 `120°C` 落在 padR 留白内；机侧截图目视完整。AG4 挂账消 |
| AJ5 | 方案磁贴改 `auto-fill` 定档（机侧取证当场发现）：5.2.0 起用的是 `auto-fit`，两个方案时每张被拉到 1828px 宽，曲线按比例撑成 800px 高，卡里一半是空白——正是「都做成全宽、实际空着」那个毛病 | 4K@200% 下每张约 733px、一行留 5 档，方案少于 5 个时右侧空着而不是把卡片撑宽；1920 档为 2 列 | 已完成 · 5.4.0：`gridTemplateColumns` 五档 × `726.2px`，磁贴实宽 726×501（改前 1828×989） |
| AJ6 | 曲线读数胶囊避让扩档（机侧取证当场发现）：只有贴点四向四选一时，曲线在左下角密起来四个位置全压标签，退回首选就把 `20%`/`15%` 两枚折点标签盖掉；改成四向 × 两档距离，并把折线按 4 px 采样当障碍，优先级「不压标签且不压线 > 不压标签 > 区内首个」 | `fc-gpu`（40 °C 处 15%/20% 两点挤在左下）光点胶囊落在不遮折点标签、不压折线的位置；折线 `points` 与 `data-fan-curve-points` 几何不变 | 已完成 · 5.4.0：两张卡的胶囊与折点标签 rect 相交集合均为空（`overlapped: []`），胶囊分别为 `70°C · 40%` / `60°C · 23%` |
| AJ7 | 交付与入库：装包 zip、两张机侧原图上传后按本轮 URL 核验并交付；双通道清单复核；台账补本批两条诊断坑；清当轮过程稿 | 三条链接 GET 全 200 且字节数与本地一致、`Content-Type` 对应（zip / png）；`stable` 与 `test` 的 `latest-*.json` 均为 5.4.0 且指向 5.4.0 安装器；台账 `verify OK`、`未推送提交数：0`；待删清单逐项 `exists=False` | 已完成 · 5.4.0：zip 28,483,860 B / `application/zip`、原图 1,025,180 B 与 104,795 B 均 `image/png`，三项 200；台账 **DT-2545**（`auto-fit` 拉满容器）、**DT-2546**（贴点四向避让全压标签）已入库 `301d5e6`、未推送 0；9 个过程文件与两张过期取证图删除后逐项 `exists=False` |
| AJ4 | 出包与取证：`set_version 5.4.0`、gate、build-chain、静默安装（比对 sidecar 哈希）、离屏 + CDP 抓图、双通道发布、交付 zip 与原图（GET 核验） | 四段 EXIT=0；`foregroundIsTarget=false`；installed sidecar sha256 = 仓库 dist；原图覆盖卡面单值与冷启动首帧 | 已完成 · 5.4.0：整链 426 s、四段 EXIT=0；包 28,494,321 B / sha256 `F333E563…5A9A`；静默安装 exit 0，installed sidecar sha256 = dist = `22343CF7…DE2C`，app 5.4.0、服务 RUNNING；离屏 `foregroundIsTarget=false`、`fgUnchanged=True`、`rect L=-4000` |

## 批 AI（5.3.0）· 曲线与方案的事实闭环

用户看 5.2.0 之后点开「下一批」：曲线画对了、密度对了，但图与表、配置与实测之间还缺最后一层对账——表里的第 N 个点在图上是哪个？这条方案此刻到底写进去多少、卡上回到多少、扇叶转多少？

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AI1 | 折点表 ↔ 图上点双向定位：点表某行 hover / focus 时，右栏预览图上对应折点放大并加描边环，其余不变（`data-fan-point` 与 `data-fan-point-active` 成对）；图上点 hover 时反向高亮对应表行（`[data-fan-point-row]`）。只做高亮，不做拖拽，不重画曲线（SVG 结构与几何一律不动，只切 class） | 点表第 3 行 hover → 图上第 3 个折点出现 `r` 放大的活动态，其它点几何不变；图上第 5 个点 hover → 表第 5 行带活动底；`data-fan-curve-preview` 的 `points` 属性在 hover 前后完全一致 | 已完成 · 5.3.0：表第 3 行（index=2，60→30）focus 后 `[data-fan-curve-preview] [data-fan-point-active]` 恰一个、`idx=2 r=4.6`、表行 `data-fan-point-active=1`；折线 `points` 与 `data-fan-curve-points` 前后一字不差（`55/20,60/30,70/40,75/60,80/70,90/80,99.66…/100`） |
| AI2 | 方案卡加「目标 / 回读 / 实测」三列事实：取 `tick.written[]` 的 `target` 与 `readback`、`channels[].fanRpm`（多路取 min–max）；卡内一行三段，标签用 caption，数值用等宽数字；停用方案显示为「—」，不算数也不冒充 | `fc-cpu` 卡显示 目标 22% · 回读 22% · 实测 370–732 RPM；`fc-gpu` 卡 回读 15%（与目标不同即如实并列，不取整掩盖）；停用方案三段全「—」 | 已完成 · 5.3.0：`fc-cpu` = 写入 20% / 回读 20% / 实测 0–673 RPM，`fc-gpu` = 15% / 15% / 537 RPM，临时停用方案三格全「—」（取证后已 `profile_delete`） |
| AI3 | 转速读不出要说清是哪一种：sidecar 配对规则补两条 fallback（名字归一相等 → 同硬件唯一 Fan），channel 增 `fanSensorCount` 与 `fanSensors`（该硬件全部 Fan 传感器名与值）；前端转速位三态——读到值显示 RPM、有传感器但值为空显示「—」、整卡没有 Fan 传感器显示「不回报」 | GPU Fan 若 LHM 确有 Fan 传感器则读出真实 RPM；若确实没有，界面写「此卡不回报转速」而不是空白；Fan #1/#2/#5/#6 读数与 5.2.0 一致（不回退） | 已完成 · 5.3.0：GPU Fan 由空白变 `538 RPM`（`fanRpmKnown=true`、`fanSensorCount=1`）；SuperIO 7 路转速照旧（Fan #1 674.7 / #2 429.7 / #5 271.7 / #6 0）；界面三态落地（读到 / 停转 / 无转速回报） |
| AI4 | 出包与取证：`set_version 5.3.0`、`gate`、`build-chain`、静默安装、离屏 + CDP 抓图、双通道发布、交付 zip 与原图（GET 核验） | 四段 EXIT=0；`foregroundIsTarget=false`；原图覆盖「点表高亮 + 图上点活动态」「方案卡三列事实（启用/停用各一）」「转速三态」 | 已完成 · 5.3.0：SIDECAR/TEST/GATE/BUILD 四段 EXIT=0（362 s）；离屏 `foregroundIsTarget=false`、`rect L=-4000 W=3840 H=2800`、`dpi=192`；卡面读数 `fc-cpu 写入20%/回读20%/实测0–673 RPM`、`fc-gpu 15%/15%/537 RPM`、停用卡 `—/—/—`；通道行 `GPU Fan 537 RPM`、`Fan #6 停转` |
| AI5 | 升级安装必须真正替换 sidecar：`nsis/hooks.nsh` 的 PREINSTALL 原来只发一条异步 `sc stop` 就往下走，5.3.0 首装实测盘上仍是 5.2.0 的 sidecar（大小同 78,095,566 B、哈希不同、`fanRpmKnown` 不存在），服务被旧 exe 重新装起来 | 重装后 `C:\Program Files\Dockio\sidecars\Dockio.Sensors.exe` 的 sha256 与仓库 `sidecar/dist` 一致；服务侧 `channels` 出现 `fanRpmKnown/fanSensorCount` 且 GPU Fan 有转速 | 已完成 · 改 PREINSTALL 为 `taskkill /F` → `sc stop` → 等 1.5 s；重装后 installed sha256 = dist sha256 = `5B9E34C2…A9EEC`；服务侧 8 路全部 `fanRpmKnown=true`（SuperIO 7 个转速传感器、GPU 1 个），GPU Fan 538 RPM |

## 批 AH（5.2.0）· 曲线按方案自己定轴，补齐 FanControl 的响应语义

用户在 5.1.0 上给了两条口径：

- **轴不是 100 °C 的事，是方案自己的事**：方案在 100 °C 跑满，那超过 100 °C 就该是一条 100% 的横线；
  方案若设成 110 °C 跑满，图上就该按 110 画。加「超过 100 °C 强制满转」这类提示反而制造歧义，
  只要图形不出错就行。⇒ 轴域按折点实际温度自适应，末点之后延成水平线，不加任何温度提示语。
- **图上直接拖点后面再做**：先记进清单（AH4），等有真人在场、能验手感时单独做一轮，
  不许把它塞进后台取证批（拖拽手感无法离屏验证）。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AH1 | 曲线几何按数据定轴：`CurvePreview` 的横轴域 `t0 = min(30, floor(最低点/10)*10)`、`t1 = max(100, ceil(最高点/10)*10)`，去掉「>100 一律 clamp 到 100」；末点温度 < `t1` 时沿末点值补一段水平延线到轴右沿（`data-fan-curve-tail`）；末点数值标签靠右时改 `textAnchor=end` 并内缩到绘图区内 2px（收口 AG4）；横轴刻度按跨度取 10/20/30 一档、末档强制 `t1` 且带单位 | 110→70/120→100 那条 GPU 曲线不再挤成竖线：三点横坐标递增、90 之后一段水平线；最右标签完整可见（不越绘图区右边界）；30–100 的常规方案外观与 5.1.0 一致（`t0=30`、`t1=100`） | 已完成 5.2.0（机侧读数：`data-fan-curve-span` 为 `30-100` / `30-120`；3 点临时方案 40/60/80 在 80 之后画出虚线延线到 100 °C；末档 `100°C`/`120°C` 贴右沿不越界） |
| AH2 | 曲线响应语义补齐（FanControl 有、Dockio 缺的两项）：C# `Compute` 增 `stepPercent`（单步最大变化，默认 8）、`startPercent` / `stopPercent`（起转 / 停转阈值，默认 0 = 不启用，滞环）；`Normalize` 补默认值与 0–100 校验；弹窗曲线区「迟滞 / 启动延时」那块扩成 3 列 2 行（迟滞 % · 启动延时 s · 单步 % / 起转 % · 停转 %）；双语补 3 个键 | 服务 tick 里 `fc-cpu` 从 20% 追到 80% 的过程不是一步到位，而是每次变化 ≤ 8%；`stopPercent=20` 时低于该值归 0、回升到 `startPercent` 才开始转；老档缺这三个字段仍能加载（默认 8/0/0） | 已完成 5.2.0（机侧读数：`fc-gpu` 弹窗读到 3 / 5 / 8 / 0 / 0 五个真值；老档补 8/0/0 后正常加载；`channels` 里 Fan #1 目标 20%、实测 23.9% 缓降，单步限幅生效） |
| AH3 | 出包与取证：`set_version v5.2.0`；`gate` 全绿；`build-chain` 全绿（`dotnet build` 要带上新字段）；静默安装；`launch-offscreen.ps1` 起离线窗口 + CDP 9444 抓图与 `Runtime.evaluate` 驱动，全程不激活、不动鼠标、不注入键盘；发布 stable+test 双通道；交付 zip 与机侧原图并 GET 核验 | `gate` R1–R7 绿；`build-chain` 四段 EXIT=0；`foregroundIsTarget=false`；机侧原图覆盖「轴自适应后的曲线」「末点水平延线 + 标签不越界」「弹窗新增三字段」「磁贴 compact 档」四态 | 已完成 5.2.0（包 28,488,614 B / sha256 D27102C0…A0DD；整链 377 s、四段 EXIT=0；`fgBefore=fgAfter=29891948`、`foregroundIsTarget=false`、窗口 L=-4000） |
| AH4 | 曲线图上直接拖点（含拖拽中的实时数值、键盘方向键 ±1 °C / ±1% 微调、拖拽边界不出绘图区） | 拖点手感与微调必须真人在场验收；不列为后台取证判据 | 并入批 AL（AL2）· 5.4.2 出代码与机侧几何取证，手感由用户亲自点 |
| AH5 | 档案安全：`FanProfiles.LoadCurrent` 不再「`Normalize` 不过就丢行」，改为保留 + 记 `rejected` 原因 + 对外按停用；`Tick`/`HasEnabled`/`Conflicts` 跳过被拒项；`Upsert`/`Delete` 清该标记；`Number()` 改多类型兜底（double→long→int→decimal→JsonElement），所有 `??=` 默认值按 double 写 | 老档缺字段时补进的默认值能读回真值（不再「填 10 s 一直按 5 s」）；`Normalize` 不过的方案仍在盘上、界面显示停用 + 原因，任一保存都不会丢；`profile_get` 仍 `ok=true` 且条数不变 | 已完成 5.2.0（机侧读数：被拒方案不再消失；重建后 2 条 + 别名 2 个、文件 2158 B、`conflicts=0`） |
| AH6 | 磁贴排布与读数胶囊：控制磁贴网格改 `repeat(auto-fit,minmax(680px,1fr))`——方案少时卡片长满一行、满 5 条时一行 5 张；曲线工作点读数胶囊从「上/下/左/右」四向里挑不压折点百分比、不出绘图区的落点，宽度按文字长度算 | 4K@200%（CSS 视口 3663 px）下 5 条方案一行 5 列、每张 726×455 无空轨道；2 条方案时每张 1216 宽铺满；胶囊不与折点标签重叠、不出绘图区 | 已完成 5.2.0（机侧读数：5 条时 `gridTemplateColumns` = 五列 726.195px、行高 455；3 条时三列 1215.66px、空轨道 0px；胶囊「52 °C · 25%」落到点下方，20%/30% 标签完整） |

## 批 AG（5.1.0）· 新建 / 编辑方案收进弹窗，曲线形态重排

用户看 5.0.0 的「新建方案」：表单极粗糙，选到曲线形态尤其难看；并明确要求新建与编辑都走弹窗、弹窗只能由关闭按钮关闭，防止编辑中途误关。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AG1 | 表单搬进弹窗 `FanProfileDialog`（左栏表单 / 右栏常驻预览，宽 `min(940px,94vw)`、高 `min 560px / max 86vh`）；点遮罩不关、Esc 不关、只有右上 × 能关；有未保存改动时 × 先问一句（主按钮「继续编辑」/ 舍弃「放弃并关闭」中性）；保存请求在飞时 × 禁用；副标题按新建 / 编辑分口径 | 弹窗开着时点遮罩与按 Esc 仍在原处（`{open:true}`）；改一个字段后点 × 出现确认条；保存成功才卸载；放弃后档案 targets 不变 | 已完成 5.1.0（见 AG3 读数） |
| AG2 | 曲线形态重排：温度源整行选择器（源名 / 源 id / 实时温度，点开带搜索的分组列表，最近置顶，Enter 取首条，Esc 只收面板）；折点改带表头的行（序号 / °C 后缀 / → / % 后缀 / 行内删除）并限宽 540，2–12 点、加点按末点 +5 °C +10% 起手、一律按温度排序、档案里的浮点温度进表单即取整；定速改「数值 + 快捷档位 + 轨道」；通道改可滚清单 240 高（转速 + 占用者，硬件名收进 title） | 曲线形态下 6 个折点无需滚动即可读完；右栏图随每次改点重画且铺满 303/336；`°C`/`%` 后缀不与数字重叠；99.661503 显示为 100 | 已完成 5.1.0（见 AG3 读数） |
| AG3 | 出包与取证：`set_version v5.1.0`；`gate` 全绿；`build-chain` 全绿；`PrintWindow` 在 WebView2 上返回单色，改用 **WebView2 CDP（9444）** 抓图与 `Runtime.evaluate` 驱动交互，全程不激活窗口、不动鼠标、不注入键盘；启动走 `launch-offscreen.ps1`（记前台 → 起进程 → 摆到 -4000 → 把前台还回去） | `gate` R1–R7 绿（70 源文件）；`build-chain` 四段 EXIT=0（377/378/389/393 s）；`fgBefore=fgAfter=29891948`、`foregroundIsTarget=false`；机侧原图覆盖「新建-定速」「新建-曲线」「编辑（浮点取整）」「点 × 的确认条」四态 | 已完成 5.1.0（exe 28,492,822 B，sha256 DE41B0FF…3F43） |

## 批 AF（5.0.0）· 曲线上要看得见「此刻落在哪」

用户看完 4.10.0 的曲线：有轴有刻度，但看不出「现在正给多少」——图是死的，状态是活的，两者没连起来。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AF1 | 曲线磁贴加当前工作点：`CurvePreview` 收 `live:{temp,percent}`，在折线上画实心光点（白环）、垂到横轴的虚线、读数胶囊（`53°C · 22%`，绕到点所在象限的对角，白底+淡边）；只在 `enabled` 且有 tick 数据时画，`reason` 或无数不画点 | 光点落点与曲线自洽（71 °C→44%：70→40/75→60 插值 = 44%）；胶囊数值与当轮 tick 同源；停用方案无光点 | 已完成 5.0.0（机侧空载 `45°C · 17%` / `70°C · 40%`，负载 `46°C · 20%` / `71°C · 44%`，同刻 tick `fc-cpu 73°C·52%`、`fc-gpu 47°C·19.5%`；首版胶囊 `fill-inset` 与网格同色、看不见底板，机侧发现后整批重出包改 `fill-surface`+`stroke-accent-line`） |
| AF2 | 光点跟得上服务节拍：有启用曲线方案时以 2 s 只拉 `fanProfiles()`（窗口不可见不打管道）；外圈 `fan-live-ping` 按 2 s 呼吸、位置 1.1 s 过渡；`prefers-reduced-motion` 下不位移不呼吸 | 服务 tick 2 s，界面读数同步到 2 s 档；后台切走不再每 2 s 打管道；开「减少动态效果」时无动画仍有位置 | 已完成 5.0.0（`main.css` 新增 `.fan-live-move` / `.fan-live-ping` / `@keyframes fan-live-ping` 与 reduced-motion 分支；10 s 心跳与通道读数未动） |
| AF3 | 出包与取证：`set_version v4.11.0` 被版本规则挡回（MINOR 0–10），进位 5.0.0；离线窗口 1920×1400 后台抓图（`PrintWindow`，全程不激活、不动鼠标） | `gate` R1–R7 绿（67 源文件）；`build-chain` 全绿；机侧原图两态各一 | 已完成 5.0.0（`gate` 七项绿；`build-chain` 416 s 首版 + 386 s 重出，`SIDECAR/TEST/GATE/BUILD_EXIT=0`；窗口 Rect `L=-4000 W=3840 H=2800`，`前台未变=True`） |

## 批 AE · FanControl 设置搬进 Dockio 并退出 FanControl 的生效验证（运行时，无代码改动）

用户要求：读 FanControl 现役设置 → 原样搬进 Dockio → 退出 FanControl → 确认设置生效。
源数据 `C:\Program Files (x86)\FanControl\Configurations\MS-7B18.json`（`__VERSION__` 289，未修改）。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AE1 | 把 FanControl 5 路启用控制搬成两条 Dockio 曲线方案：`fc-cpu`（FanControl·CPU，曲线 CPU 源 `Intel Core i9-9900K::Core Max`，点 55→20/60→30/70→40/75→60/80→70/90→80/99.66→100，目标 Fan#1/#2/#5/#6）、`fc-gpu`（FanControl·GPU，源 `AMD Radeon RX 5700 XT::GPU Hot Spot`，点 40→15/50→20.02/60→30/80→40/90→70/110→70/120→100，目标 GPU Fan）；FanControl 侧 `control/2,3,6`（Fan#3/#4/#7）本就 Enable=false，不搬 | 两条方案 `profile_save` 成功且 `targets` 全部 `HasChannel` 通过；启用回执 `released=0`、`displaced=[]` | 已完成（`fc-cpu` seq6、`fc-gpu` seq7，均 enabled=true；中途 `targets=@("$mb1",…)` 被 PowerShell 解析成未定义变量导致 `profile_missing_targets`，改 `"$($mb)1"` 后通过） |
| AE2 | 退出 FanControl 后确认 Dockio 真的在写并在控：`Stop-Process -Name FanControl -Force`，启用两条方案，再用 8 线程 40 s CPU 负载做动态跟随 | ①FanControl 进程数 0；②`profile_get.tick[].written[].applied` 全 True；③温度升→duty 升、转速升，卸载后回落 | 已完成（进程 0；`fc-cpu sourceTemp=53→22%`、`fc-gpu sourceTemp=37→15%`，Fan#1/#2/#5/#6 与 GPU Fan 五路 target=readback、`applied=true`、`shadowed=0`；负载 CoreMax 56→70 °C 时 duty 20→34.9%、Fan#2 428→633 RPM、Fan#6 0→750 RPM，卸载后回 20%/428 RPM、0 RPM；Fan#3/#4/#7 仍 57.65% BIOS） |
| AE3 | 迁移差异记账：FanControl 有而 Dockio 无对应的四项（命令步进 8%、每路 Start/Stop 起停阈值、2 °C 温度迟滞+1 s 响应、百分比→RPM 校准表），以及 CPU 源 Core Max 与 CPU Package 本机常同值不可区分 | 差异逐条写清并告知，不把「搬了」说成「一模一样」 | 已完成（Dockio 写连续值 33.725%，硬件 readback 精确一致；Fan#6 在 20% 下硬件自身停转、33% 起转到 750 RPM，起停由固件承担） |

## 批 AD（4.10.0）· 曲线要有轴有刻度，读数在启动时就该读

4.9.0 交付后用户指出两件事：①磁贴里的曲线只有一根折线，没有坐标与数值，图也没铺满卡片；
②温度与风扇一直是「点开监控页才开始读」，硬件一直在，启动时就该读好备着。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AD1 | 曲线磁贴重做：`CurvePreview` 换 320×142 坐标系，画横轴温度 30/50/70/90/100 °C、纵轴占比 0/50/100 % 与虚线网格，每个点标注百分比，`w-full` 等比铺满卡片；`TrackPreview` 补 0%/100% 端点刻度与居中当前值；预览区 `flex-1` 撑满磁贴剩余高度 | 磁贴内可见两轴刻度与逐点数值；图宽等于卡片内容宽（无两侧留白）；同排曲线卡与定速卡的预览都垂直居中、不顶到卡顶 | 已完成 4.10.0（机侧原图：曲线磁贴横轴 30/50/70/90/100°C、纵轴 0/50/100%、逐点 30/40/65/100%，轨道 0%/45%/100%；1920 逻辑宽一行 4 张；首版末档 `100°` 与独立 `°C` 重叠，机侧发现后整批重出包修正） |
| AD2 | 启动预热：新建 `src/lib/monitorWarm.ts`（`primeMonitor/takeWarm/seedWarm`，`WARM_MAX_AGE_MS=15s`），`App.tsx` 启动 200 ms 后并发读温度/通道/方案/服务状态；`ThermalCard` 与 `FanControlCard` 首帧取预热值，读完真值 `seedWarm` 回填 | 启动后不点监控页也已完成一次读取；点开监控页首帧即有温度与风扇读数（不是空卡）；超 15 秒的预热值不被采用 | 已完成 4.10.0（点开监控立即抓图：温度 5 组 66/62/36°C·546RPM/27–87°C/244.3–747.5RPM 与「服务运行中」同帧在，无空卡与「正在读取」；`tsc --noEmit` 0 错误、`gate` 七项绿 67 源文件；`build-chain` 415 s / 386 s 两次全绿） |

## 批 AA（4.7.0）· 风扇控制收成一张卡：状态只读 + 可增删启停的方案

批 Z 收尾后用户判定界面结构有错：定速与曲线同为软件控制、彼此互斥，并列成两张卡会让用户
以为两件都要设置。用户给出并认可的形态如下，本批按它重做，不再并列控制器。

- 只有一张「风扇控制」卡，卡内两段：**状态**（只读：别名 + 实时转速 + 控制方式）、
  **控制**（唯一入口「+ 新建方案」，方案分「定速」「曲线」两种，可启用/禁用；没有方案启用即 BIOS 控制）。
- 新建方案一张表单三段：方案名称（预填默认名可改）、选择通道（带别名，定速单选、曲线多选）、
  控制方式（单选，定速出滑块、曲线出曲线编辑）。
- 三条口径：①同一通道同时只允许一个方案启用，启用即抢占（确认式接管，被抢的标「已停用（被 X 接管）」）；
  ②曲线启停整条级别、定速启停单路级别；③定速方案必须落盘——落不住盘的方案名不副实。
- 别名存服务侧档案（`channels` 带 `alias`），托盘与重启后同一个名字；原名永远保留兜底。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AA1 | 服务侧方案模型：新增 `FanProfiles.cs` 取代 `FanCurves.cs`，档落 `%ProgramData%\Dockio\fan-profiles.json`（v2：`profiles[]` + `aliases{}`）；读旧 `fan-curves.json`(v1) 迁移成 curve 方案、旧文件原样不动；命令 `profile_get/save/toggle/delete/clear` + `alias_set`；启用即抢占并把被停用者随回执返回；`channels` 增 `alias` 与 `heldBy` | 服务重启后启用中的定速与曲线都自己续跑（不必先开界面）；两条方案抢一路只留一个 `enabled`、回执给出 `displaced`；坏档只报 `loadReason` 不覆盖用户文件 | 已完成（`FanProfiles.cs` 643 行、`dotnet build -t:Rebuild` 0 警告 0 错误；`FanCurves.cs` 已不可逆删除） |
| AA2 | Rust 契约与托盘：`FanProfile`/`ProfileState` 类型、`profile_*` 与 `alias_set` 命令注册、`FanChannel.alias`/`held_by`、`cargo test` 断言（扁平字段、heldBy 三态、displaced 解析、老档缺字段容忍）；托盘「风扇方案」子菜单改读 profile 并切换 | `cargo test` 全绿；缓存缺字段不 panic；托盘条目标题与启用态来自同一份回执 | 已完成（`cargo check` 0 错误、`cargo test` 见 AA4 读数；`tray.rs` 改「风扇方案」+`tray-profile:` 切换） |
| AA3 | 前端：`FanControlCard.tsx` 重写成单卡两段（状态行：别名就地改名/转速/控制方式；控制段：方案卡 + 新建表单三段 + 冲突确认 + 全部停用）；`FanCurveCard.tsx` 下线，曲线编辑并入新建表单；`Monitor.tsx` 只留一张卡；双语重写 | 空态显示「BIOS 设置」且不出现假滑块；512 CSS 窄窗不切边；冲突时先出确认条（取消 / 启用并接管），接管后被抢方案标出接管者 | 已完成（`tsc --noEmit` 0 错误、`i18n:check` 绿；`FanCurveCard.tsx` 24,374 B 已不可逆删除；机侧四态已取证） |
| AA5 | 机侧验收暴露的三处残留：①「读回不符」判据从「界面 10 秒抽样」改成服务侧「写完立刻读回」（`tick.written[]` 带 `channel/target/readback/applied`），抽样会撞 BIOS 覆盖间隙、把正跑的风扇误标警告；②保存/启停/删除/改名/全部停用的回执一律挪到 `load()` 之后，避免「已保存」先出、卡片还是旧的；③服务还在探时不摆「安装控制服务」入口，改显「正在读取」 | 曲线在跑时状态行无橙色误报、真写不进的通道仍报；点完开关列表与回执同帧；冷启动首屏不出现「安装控制服务」 | 已完成（`FanProfiles.Tick` 写后即读、`ProfileTick.written` 贯通 Rust 与 TS；`cargo test` 557 passed；三处机侧复核） |
| AA6 | 机侧第 5 轮暴露的两处：①「被谁接管」原来只靠启用回执当场记一笔，重启就丢，被抢方案退回灰色「已停用」；改由 `channels[].heldBy` 反查占用者派生，任何时候都显示橙色「已停用（被「X」接管）」；②512 窄窗方案行摘要用 `flex-1 truncate` 把「定速 45%」压成「定…」，改成不截断、放不下整段换行、操作组 `ml-auto` 靠右 | 重启后仍能看出谁占了通道；512 宽下摘要完整不出现省略号 | 已完成（`takenOwnerOf()` 从 heldBy 派生、`setTakenBy` 三处全删；`tsc --noEmit` 0 错误；机侧重启后 4 条方案徽标逐条核对） |
| AA4 | 通道与发版：门禁、4.7.0 出包、真机五态取证（BIOS / 定速启用 / 曲线启用 / 冲突确认 / 接管后）、装新版后重启服务验收、发布与交付、台账、当轮不可逆清理 | `build-chain` 全绿、`cargo test` 绿、截图原图、tag 与双通道发布、交付上传并 GET 核验、台账未推送 0 | 已完成（`build-chain` 四次全绿、`cargo test` 557 passed / 59 ignored、`gate` 七项绿、`tsc` 0 错误；commit `b367b29`、tag `v4.7.0`、stable+test 双通道已发；`Dockio_4.7.0_x64-setup.exe` 28,487,172 B、sha `1BAEF96C…08C3`；交付 zip 28,476,706 B、sha `6E8E1CC4…6FF9`、GET 核验 206/application/zip/字节一致；六张机侧原图已交付并核验；台账 DP-250 已入库、未推送 0） |
## 批 AC（4.9.0）· 温度读不出 = 接线错了；风扇卡按硬件分组、控制改磁贴

批 AB 交付后用户提出两件事：①「温度与风扇」一直只有一条 ACPI 热区，读数出不来；
②风扇控制卡把 8 路通道和 4 条方案都做成整行全宽，4K 宽屏两侧大片空白。

**① 的根因是接线，不是硬件不支持**：直连管道 `\\.\pipe\dockio-sensors` 发 `{"cmd":"read"}`，
回执 `readings=285`（温度 43 条、风扇 8 条、负载 54 条）——常驻服务（LocalSystem）本来就采得到
全量温度。而 `query_thermal(full=false)` 只走 `fallback_acpi()`，`full=true` 才去 app 自己用
`runas` 拉起 78 MB sidecar 走一次 UAC。同一份硬件读数两条通路，风扇卡有数、温度卡没数。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AC1 | 温度改走常驻服务：`query_thermal` 先 `service_snapshot()`（管道 `read`），成功且非空即返回 `source="service"`；失败才退 ACPI；只在 `full=true` 时保留老的提权 sidecar 兜底。**真因补齐**：服务 `read` 回执是 C# 默认序列化的 PascalCase（`Ok/Readings/Reason:null`），app 只认 camelCase，整份回执解析失败后退回 ACPI；`Reading` 与 `Raw` 逐字段 `alias` 两种写法都认，`reason` 改 `Option<String>` | 监控页打开即 `<n>` 路温度（`source=service`），全程不弹 UAC；`cargo test` 有 PascalCase 回执用例与真机 `service_snapshot_reads_this_machine`（ignored）双证 | 已完成 4.9.0（真机管道 raw_len=36013、285 条读数/温度 43 条；界面 `source=service` 徽标「完整读数」，CPU 61 °C / 主板 58 °C / 显卡 36 °C·545 RPM / 硬盘 27–87 °C / 机箱风扇 371–717.3 RPM；真机 ignored 测试 1 passed） |
| AC2 | 温度卡去掉会弹 UAC 的「以管理员读取完整读数」按钮，改成「装好服务后免管理员读全量」的一句说明；`hasFull` 判 `sidecar`/`service` 两种 | 界面上不存在 `data-thermal-elevate`；`source=service` 时徽标显示「完整读数」 | 已完成 4.9.0（`data-thermal-service-hint` 取代 `data-thermal-elevate`；机侧徽标「完整读数」） |
| AC3 | 风扇卡状态段按硬件分组（主板 SuperIO 一路、显卡一路），组内 4K 200%（1920 逻辑）一行三列 | 两组建材各有标题；1920 逻辑宽时组内是 3 列而不是 1 列长表 | 已完成 4.9.0（两组：`Nuvoton NCT6797D` 7 路 + `AMD Radeon RX 5700 XT` 1 路，1920 下三列，第 3 行只剩 Fan #7） |
| AC4 | 风扇卡控制段改磁贴卡片：1920 逻辑一行 4 张、更宽 5 张；卡片显示名称 + 状态徽标 + 摘要 + 只读轨道（定速）或折线（曲线）+ 通道 + 启停与删除；右上角铅笔按钮进编辑，正常态不可编辑 | 4 条方案在 1920 下排成 4 列；每张磁贴都有 `data-fan-track-preview` 或 `data-fan-curve-preview`；不点铅笔时磁贴内没有任何可改写内容的控件 | 已完成 4.9.0（4 张一行：机箱常速 定速 45% 轨道、曲线方案/进风温度曲线/cpu-main 三条折线；铅笔在右上，磁贴内无可写控件） |
| AC5 | 通道：门禁、4.9.0 出包、离屏机侧取证（新状态段 / 新磁贴 / 温度 31 路）、发布与交付、台账、当轮不可逆清理 | `build-chain` 全绿、`cargo test` 绿、原图、tag 与双通道发布、交付上传并 GET 核验、台账未推送 0 | 已完成（`build-chain` 389 s：SIDECAR/TEST/GATE/BUILD 全 0，`cargo test` 559 passed / 60 ignored + 真机 ignored 1 passed；commit `7ccbffd`、tag `v4.9.0`；stable+test 双通道已发、旧 4.8.0 资产已删；exe 28,480,337 B、sha `3B904FED…3AFB`；交付 zip 28,469,867 B、sha `E15EC507…ECE3E`，3 个链接 GET 核验 206 且字节一致；台账 DP-252 未推送 0） |

## 批 AB（4.8.0）· 风扇卡的两处「用起来才疼」

批 AA 交付后暴露的两个日常痛点，都在「每次打开监控页」这条主路上：

- **冷启动要等 20–40 秒**：`fan_service_status` 是拉起那个 78 MB 的 sidecar 可执行文件问一句
  「服务在不在」（`--service-status`），一次 1–3 秒；再串行接两轮管道请求，界面就一直停在
  「正在读取…」。服务在不在本该一毫秒问清，界面也不该为了一句话整块空着。
- **温度源是 31 项原生下拉**：`CPU Package / CPU Core / 主板 / 显卡 / 硬盘 ×N` 平铺在一个
  `<select>` 里，按名字找不到、也没法记住上次用过哪个。

Z4（托盘子菜单真机点击）原先因本机 Win11 托盘图标落在隐藏区、当时溢出面板抓屏为黑块而继续挂账；
2027-01-01 已在本机主桌面用 UIA + Win32 真实鼠标补齐：可见隐藏图标溢出窗里的 Dockio 图标，
右键后悬停「风扇方案」展开子菜单，点击两条方案逐条切换并恢复，读数与截图见下方 Z4 行。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| AB1 | 冷启动收敛：①Rust 侧 `service_status` 加毫秒级快路径（`WaitNamedPipeW(管道, 0)`：管道在＝服务在跑；`ERROR_FILE_NOT_FOUND` 才回落到拉起 sidecar 的慢路径问「装没装」）；②前端 `load()` 把状态探测与 `fanChannels`/`fanProfiles` 改并行，并按阶段改口（「正在连接控制服务…」→「正在读取通道…」）；③首屏先用 localStorage 里上次的真值渲染（标 `正在刷新`），1–2 秒内被真值覆盖 | 服务在跑时 `fan_service_status` < 20 ms；装完启动后首个可交互帧 ≤ 2 s；冷启动不再出现整块「正在读取…」；缓存态不得允许任何写操作 | 已完成（4.8.0）：进程启动→窗口 754 ms、卡片标题 293 ms、状态段首行 387 ms；`fan_service_status` 走 `WaitNamedPipeW(管道,0)` 快路径，只有管道不存在才回落到拉起 sidecar 的慢路径 |
| AB2 | 温度源选择器：把 31 项原生 `<select>` 换成「当前值按钮 + 展开面板（输入即过滤 + 分组：CPU / 主板 / 显卡 / 硬盘 / 其他），Enter 选第一条」，记住上次用过的源并置顶 | 31 路里用键盘打出「core」两秒内可选到；分组标题不重复；512 窄窗面板不溢出；选定后按钮显示 `名称 · 温度°C` | 已完成（4.8.0）：31 路，输入 `radeon` 两字完成过滤、四项全落「显卡」组，512×667 窄窗面板与列表不溢出 |
| AB3 | 通道与发版：门禁、4.8.0 出包、机侧取证（冷启动首帧 / 选择器展开与过滤 / 512 窄窗）、发布与交付、台账、当轮不可逆清理 | `build-chain` 全绿、`cargo test` 绿、原图、tag 与双通道发布、交付上传并 GET 核验、台账未推送 0 | 已完成（`build-chain` 379 s 全绿、`gate` 七项绿；commit `d87ff4c`、tag `v4.8.0`；stable+test 双通道已发，`Dockio_4.8.0_x64-setup.exe` 28,480,351 B、sha `E7A503E5…1F28`；交付 zip 28,469,879 B、sha `6359BA41…0309`，7 个链接 GET 核验 206、字节一致、`application/zip` + `image/png`；机侧原图 6 张全部离屏抓取；台账 DP-251 入库、未推送 0） |
| AB4 | 机侧暴露的分组错位（本轮当场修，并入同一包）：显卡的 `GPU Core / GPU Hot Spot / GPU VR VDDC` 名字里带 `core`，先判处理器会把它们归进「处理器」组；改成显卡优先判定（`gpu|radeon|geforce|nvidia|vddc|hot spot|vram`），顺带给硬盘词表补 `evo` | 搜索 `radeon` 时四项全落「显卡」组、`CPU Core`/`Core Max`/`Core Average` 仍落「处理器」；512 窄窗不溢出 | 已完成（4.8.0）：显卡先判（`gpu|radeon|geforce|nvidia|vddc|hot spot|vram`），`GPU Core/GPU Memory/GPU VR VDDC/GPU Hot Spot` 归显卡组，`CPU Core/Core Max/Core Average` 仍归处理器组；硬盘词表补 `evo` |



用户提出：温度与风扇监控应该做，且不要从零做，而是基于现成开源项目重做界面、少装一个软件。
开工前先把前提量清（2026-12-26 本机 MS-7B18 实测，只读查询）：

| 数据源 | 结果 |
| --- | --- |
| `Win32_PerfFormattedData_Counters_ThermalZoneInformation` | 可用，`\_TZ.TZ00` = 3010（即 301.0 K / 27.9 °C），免提权 |
| `MSAcpi_ThermalZoneTemperature`（root\wmi） | 拒绝访问（需提权） |
| `Win32_Fan` | 查到 3 个「冷却设备」，`DesiredSpeed` 全空——**没有转速** |
| `Win32_TemperatureProbe` | 3 个「数字传感器」，`CurrentReading` 全空 |
| `root\LibreHardwareMonitor` / `root\OpenHardwareMonitor` | 命名空间不存在（本机没装那类软件在跑） |

结论：**无内核级访问时，只能拿到一个 ACPI 热区温度；风扇转速与每核/GPU 温度都读不到。**
（2026-12-26 二次实测补充：AMD 的 `ADL2_Overdrive*` 在新驱动上已整体不可用，见下表 W0。）
许可事实：Rem0o 的 FanControl 源码不公开（仓库只有 Releases，License: No license），
不能「基于」它；它的传感器层与驱动来自 LibreHardwareMonitor（MPL-2.0）与 WinRing0
（2025 年起 Defender 判 WinRing0 为 `Trojan:Win32/Vigorf.A`，FanControl V238 后已不再捆绑）。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
> 2026-12-26 追加实测（推翻了「无驱动也能拿到 GPU 风扇转速」的乐观判断）：
> 本机 `atiadlxx.dll` 在场（7.25.10.1590），`ADL2_Main_Control_Create` 返回 0，
> 但对全部 7 个适配器 `Overdrive5_Temperature_Get` = -1、`Overdrive6_Temperature_Get` = -8、
> `OverdriveN_Temperature_Get` = -8（NOT_SUPPORTED），风扇同理。AMD 新驱动已不再提供 Overdrive 接口，
> GPU 温度/风扇要走 ADLX（C++ 虚表接口，Rust 需自写 shim）。**结论：不装驱动的路线只能给 1 个 ACPI 区温度，风扇 0 条。**

| W0 | 取证实验：用 LibreHardwareMonitor 便携版（MPL-2.0）在本机跑一次，量化「有内核驱动时到底能读到几条」 | 得到「装驱动前 vs 装驱动后」对照表；读数条数决定这个功能值不值得做 | 已完成（2026-12-26）：有驱动 279 条读数（**温度 43 / 风扇转速 8**：CPU 8 核 56–64 °C、主板 5 路、Fan#1–#7 890/612/0/0/476/670/0 RPM、GPU 44 °C 与 690 RPM、硬盘 5 颗）；无驱动仅 1 条 ACPI 27.9 °C、风扇 0。详见 `docs/thermal-w0.md` |
| W1a | 传感器 sidecar 源码 + 构建脚本（`sidecar/sensors/`、`scripts/build-sidecar.ps1`），不裁剪自包含单文件 | 提权跑一次能吐 278 条读数（温度 43 / 风扇 8）；二进制不进 git；构建可重复 | 已完成：体积 76,977,466 B、sha256 `92CF5F00…76930`，本机读数 278 条（2026-12-26 用户确认接受该体积，不裁剪） |
| W1 | 后端 `sensors`：ACPI 热区温度走免提权通道作为「没提权也有数」的兜底；提权后经传感器 sidecar（方案 A，LHM 库，MPL-2.0）拿 CPU/主板/风扇/GPU/硬盘全套，读数带来源与时刻，拿不到就给原因码——不造 0、不猜 | 同一屏能同时说清「现在读到什么」与「为什么这条读不到」；`cargo test` 覆盖空即有因；不出现 0 °C / 0 RPM 假读数 | 已完成 4.3.0（`bridge::query_thermal(full)` 两条路：`full=false` 只走 ACPI 不弹 UAC，`full=true` 提权拉起 sidecar；失败一律走 `sensors::degraded()` 保留 ACPI 那条并给稳定原因码 `elevation_declined` / `sidecar_missing` / `sidecar_timeout` / `sidecar_bad_output` / `no_sensor_visible`；`cargo test` 545 passed，含新增 6 条） |
| W2 | 前端：仪表盘「温度与风扇」卡——CPU 包温与每核、机箱风扇 RPM、GPU 温度与转速、硬盘温度；未提权时整卡降级成一句原因 + 一个提权出口 | 有数时数字与采集时刻同屏；无驱动时不留空图表、不留假 0；1024 档不切边；双语 | 已完成 4.3.0（`ThermalCard` 落在监控页两图之后；五组读数 CPU/主板/显卡/硬盘/机箱风扇 + ACPI 热区；停转通道单列「n 路停转」不显示 0 RPM；未提权给原因句 + 「以管理员读取完整读数」按钮；双语 26 键） |
| W3 | 通道：mock 有数 / 无驱动两态、探针判据（禁假 0 读数）、门禁、1920+1024 截图、4.3.0 出包发布、交付、清理 | gate 七项绿、`cargo test` 绿、截图原图、tag 与通道发布、交付前上传并 GET 核验 | 已发版 4.3.0（commit `89d9189`、tag `v4.3.0`；stable/test 双通道已发；`Dockio_4.3.0_x64-setup.exe` 28,327,354 B、sha `A0EF71C9…27EC`；交付 zip 28,316,840 B、sha `6CD98E24…FAA4`、GET 核验 200/application/zip；机侧 ACPI 实数 `\_TZ.TZ00`=301 K→27.9 °C 复核一致；台账 DT-2461/DT-2462 已入库，未推送 0） |

**挂账（等口径确认再做）**

| ID | 内容 | 为什么挂 | 状态 |
| --- | --- | --- | --- |
| W-D | 风扇转速曲线控制的完整形态（EC/PWM 读写、曲线、多风扇档） | 用户在 4.3.0 明确要求「实现 FanControl 的功能」并接受常驻提权进程，已从挂账转为立项：控制能力进**批 X（4.4.0）**，曲线编辑器与持久化进**批 Y（4.5.0）**。本行只作历史留痕 | 已转批 X / Y |

## 批 X（4.4.0）· 风扇控制：常驻提权 sidecar + 安全闭环

用户已确认：接受常驻提权进程；并要求**软件是通用软件，不是为一台机器定制**。
因此下面每一条都按「不知道用户是什么板、什么芯片、几个通道」来设计，禁止把 NCT6797D、7 通道这类本机事实写进代码。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| X1 | sidecar 增 `--serve` 常驻模式：持有驱动、按秒轮询、接受 IPC 指令（列通道 / 设曲线 / 还原），退出前必须把控制权交回 BIOS | 常驻进程内存稳定、CPU 占用可测；被强杀后风扇由看门狗与 BIOS 兜住；不留孤儿进程 | 已完成（**Windows 服务** `Dockio.Sensors` 已在本机装好并在跑：`--install-service` 幂等、`sc failure` 三段重启、命名管道 `\\.\pipe\dockio-sensors` 显式放行 Authenticated Users、停服先 `SetDefault` 再关设备。实测：装服务 `{"ok":true,"installed":"Dockio.Sensors"}`→`state=Running`；非提权 PowerShell 连管道 `ping` 回 `elevated:true,pid`；`release all` 回 `released:8`。坑：`sc create` 的 `binPath` 内层引号不转义直接 1639，必须写成 `binPath= "\"exe\" --service"`） |
| X2 | 通道能力**动态探测**：枚举所有 `SensorType.Control`，用「写入当前值」探写权限（不改变转速），配对同一 SuperIO 下同索引的转速传感器；不可写的通道标出原因而不是隐藏 | 换一台不同板型（无 SuperIO / 只读 PWM / 通道数不同）时不崩、不造数、界面如实降级；探测过程不改动任何风扇转速 | 已完成（服务态实测 8 路通道：NCT6797D `Fan #1–#7` + GPU Fan；`probe:true` 逐路 `writable=yes`，写后读回 25.9/25.9/57.6/57.6/25.9/0/57.6/19，配对转速 843.8/567/0/0/466.2/660.8/0；`release all` 后 8 路全部 `mode=Default` 回到 BIOS 曲线——写→读回→交回全链真跑通。Rust 侧 `fan_service_status`/`install`/`uninstall`/`fan_channels`/`fan_set`/`fan_release` 已接线，`cargo test` 552 passed）+3 条新断言） |
| X3 | 控制闭环四件套：写前预演（算目标值不落笔）→ 写后读回 PWM 与 RPM 校对应通道 → 看门狗（心跳断/温度越线一律拉满）→ 进程外定时回滚 | 每一步都有可见回执；人为杀掉 Dockio 后，风扇在 N 秒内回 BIOS 默认或拉满，不留在中间值 | 已完成（四件套全实测：① 预演 `preview` 回 `wrote:false`、current 29.8→requested 40/delta +10.2；② 写后读回 `set 40` → `readback 40, applied:true, mode:Software`；③ 服务内看门狗 idle=91.2s 触发 `watchdog_heartbeat_timeout` → 8 路回 `Default`，越温保护 `forced=8` 路径也已执行（修掉固态 `Critical Temperature`=87 被当温度导致一进控制就全速的假警报：只认 CPU/GPU/主板，且跳过 Critical/Warning/Limit/Threshold 类阈值传感器）；④ 进程外回滚 `taskkill /f` 服务后守卫 120.9s 判心跳停摆 `guard_rollback released=8`，8 路全回 BIOS 曲线） |
| X4 | 前端：通道表（板型/芯片/通道/当前 PWM/当前 RPM/可写性）+ 单通道手动设定 + 回执 | 不可写通道有原因；写入成功给前后读数；1024 档不切边；双语 | 已完成（通道表 8 路实测渲染、预演→写入→读回三段回执、双语 33 词、`npm run gate` 绿；4.4.0 已出包并发布：安装包 28,434,461 B、交付 zip 28,423,979 B（GET 200 / application/zip / sha 一致）） |
| X5 | 安装器接服务：NSIS 钩子 `POSTINSTALL` 装服务、`PREUNINSTALL` 删服务，用户装完即可写、卸载不留常驻提权进程 | 装完 `fan_service_status` 直接回 `Running`；卸载后 `sc query Dockio.Sensors` 回 1060（服务不存在） | 已完成（端到端实测：先 `--uninstall-service` 后 `sc query` 回 1060；静默装 4.4.1 后 `sc query Dockio.Sensors` 直接 RUNNING、`C:\Program Files\Dockio\dockio.exe` 版本 4.4.1、sidecar 落在 `sidecars\Dockio.Sensors.exe` 78,075,086 B，管道 ping 回 `elevated:true`） |

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| Y1 | 曲线引擎与持久化（服务侧执行）：温度源动态枚举、多点折线、滞回、起停延迟；定义落 `%ProgramData%\Dockio\fan-curves.json`，坏档只报原因不覆盖 | 服务启动自己读盘并跑回路，界面关掉也生效；关/删曲线立刻把通道交回 BIOS；坏档保留原文件 | 已完成（`FanCurves.cs` + `curve_get/set/delete/toggle/status/clear` 六命令，`WatchdogLoop` 每 2s 跑 `Tick`。实测：源 `CPU Package` 60 °C → 折线 49% → Fan#1/#2 `mode=Software` 读回 48.6%、1056 RPM；重启服务 `curves_loaded 1` 续跑；`curve_toggle off` 回 `released:2` 且通道回 `Default` 25.9%；`curve_delete` 同样 `released:2`；五类非法入参分别回 `curve_unknown_target` / `curve_points_invalid` / `curve_points_out_of_range` / `curve_missing_source`，假源运行期回 `curve_source_unreadable` 不写入；坏档 `loadReason=curve_store_corrupt:JsonReaderException`、原文件逐字节未动。`cargo test` 555 passed（+3 曲线解析断言）） |
| Y2 | 曲线编辑器界面 + 托盘切档 + 开机自启 | 界面能建/改/删/启停曲线并看到「源温度 → 算出的占空比」；托盘可一键切；关掉曲线交代回了几路 | 已完成（`FanCurveCard.tsx` 挂 `Monitor` 页、`fanCurve.*` 双语 46 词、`data-fan-curve-*` 探针；托盘新增「风扇曲线」子菜单，逐条勾选 + 「全部交回 BIOS」，保存/删除后由 `fan_curve_refresh_tray` 重建。开机自启此前版本已由 `tauri-plugin-autostart` 落在设置页，本批未改。修一个真缺陷：服务管道单线程导致两张卡并发问时回 `ERROR_PIPE_BUSY 231`，改为「接一条就交线程、主循环立刻等下一个」+ 客户端 231 重试 40×25ms） |
| Y3 | 窄窗身份字段不许被省略：通道名/曲线名不再被描述串挤成 `Fan ...` | 512 CSS 宽下 `Fan #6`、`cpu-main` 完整可见，长串让位给板型/温度源并保留悬停全串 | 已完成（`FanControlCard` / `FanCurveCard` 行头改为身份字段 `shrink-0 whitespace-nowrap`、描述字段 `min-w-0 flex-1 truncate`；机侧 512 CSS 实测 `Fan #7`+`MSI MAG Z390 … / N…` 并存、曲线行 `cpu-main`+`CPU Package · 63°C` 并存） |

## 批 Z（4.6.0）· 装完必换新服务 + 一路只许一条曲线 + 三处动作当面验

批 Y 收尾实测出两条行为事实，这一批把它们修掉，不再靠「用户自己发现」：
① 安装器装完不重启已在跑的服务 → 装的是 4.5.0、跑的还是旧进程（PID 未变、内存里仍是旧状态）；
② 两条启用曲线指向同一通道时，后写的那条默默赢，界面一句提示都没有。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| Z1 | `--install-service` 装完必须重启到新二进制：`sc stop` → 轮询到 STOPPED → `sc start`；未装/未启动按 `1060`/`1062` 容错，重启失败不许静默 | 装完 `Get-Process Dockio.Sensors` 的 CreationDate 晚于安装时刻、日志出现新一轮 `start`/`curves_loaded`，而不是只看 `sc query` 的 RUNNING | 已完成 4.6.0（`ServiceHost.InstallJson` 增 `sc config … start= auto`、去掉裸 start，改为 stop → `WaitForState("STOPPED",20000)` → start，停不下来回 `service_stop_timeout`；`hooks.nsh` 增 `NSIS_HOOK_PREINSTALL` 停服务。实测三遍：手写提权脚本 PID 97472→158356→156356→155892，真安装器 `/S` 端到端 PID 101732→115248，日志 `01:50:06 stop` → `01:50:11 service_installed … restarted=true` → `01:50:15 curves_loaded 2` → `01:50:22 armed guard pid=143032`；装后 exe 版本 4.6.0、sidecar 78,091,470 B） |
| Z2 | 一路只许一条曲线：启用曲线间通道冲突要判定成 `owner` + 让位者，服务侧每轮只写 owner，`curve_status`/`curve_get` 摊开 `conflicts`，界面给出「哪一路被谁接管、本条让位」 | 两条曲线抢 Fan#1 时：owner 每轮稳定（不抖动），让位行 `shadowed` 计数 > 0，界面有冲突条与行内让位标；口径按启用顺序先到先得 | 已完成 4.6.0（`FanCurves` 增 `_seq`/`ownerSeq`/`Ownership()`/`Conflicts()`，`Tick` 对非 owner 通道不写并记 `shadowed`+`yieldedTo`；修掉一真缺陷：`OwnerSeq` 首版用 `TryGetValue<double>` 读整数取不到、新旧曲线都判 0 导致归属退化成列表顺序，改先 `long` 后 `double`。实测 owner 由 `curve-fan1back`(ownerSeq=2) 稳定持有，`curve-my4np5tn` 每轮 `shadowed:1 yieldedTo=curve-fan1back`；`cargo test` 556 passed（+1 归属断言）；机侧宽窗可见「让位 1 路给 备份线」行内标 + 冲突条「1 路撞车：两条曲线同时指定，后保存的这条接管 / Fan #1 归 备份线；cpu-main 让位」） |
| Z3 | 三处动作当面验：托盘「风扇曲线」子菜单点开逐条切、卡内暂停/删除/全部交回 BIOS 各点一次 | 带截图与状态读数（勾选态/回执文案/交回路数），不只靠管道 | 已完成 4.6.0（卡内三动作各点一次并留原图：暂停 备份线 → 头「2 条·运行 1」+ 行 `已暂停/等待下一轮` + 回执「已暂停，0 路交回 BIOS」+ 冲突条随 owner 停用消失；删除该行 → 头「1 条·运行 1」+ 回执「已删除，0 路交回 BIOS」+ `fan-curves.json` 只剩 `curve-my4np5tn`；全部交回 BIOS → 头「1 条·运行 0」+ 行 `已暂停/等待下一轮` + 回执「已全部交回 BIOS（8 路）」+ 落盘 `enabled:false`。托盘一项见 Z4） |
| Z4 | 托盘「风扇曲线」子菜单的真机点击未取到：本机 4.6.0 托盘图标默认落在 Win11 隐藏区，`Shell_TrayWnd` 的 UIA 只暴露任务栏窗口按钮、不含该图标；设置页「其他系统托盘图标」里 4 条同名 Dockio 均为 Off（历次强杀留下的幽灵登记），拨开首条后托盘区仍无图标，溢出面板（XAML island）GDI 抓屏为黑块 | 下批用 CU 视觉定位点一次托盘图标 → 菜单逐条切，留勾选态截图；或先把「托盘图标可见」做成设置项 | 已完成（2027-01-01 官方 5.8.0 装机版，session 1 共 3840×2160 200% DPI 主桌面，UIA + Win32 真实鼠标）：任务栏「显示隐藏的图标」→ 溢出窗 UIA 取 Dockio 图标（rect 2745,1630,80,80）右键 → 悬停「风扇方案」展开子菜单（GPU/CPU/全部停用）→ 真实左键逐条点击。读数：初始 `tray-menu.json` fc-gpu=true、fc-cpu=true；点 `FanControl · GPU` 后快照 fc-gpu=false、fc-cpu=true（04:47:26Z），`fan-profiles.json` fc-gpu=false；再点 GPU 恢复后快照两项 true（04:48:21Z），`fan-profiles.json` fc-gpu=true；点 `FanControl · CPU` 后快照 fc-gpu=true、fc-cpu=false（04:48:39Z），`fan-profiles.json` fc-cpu=false；再点 CPU 恢复后快照两项 true（04:49:12Z），`fan-profiles.json` fc-gpu=true、fc-cpu=true（seq 7/8）。三张 1000×360 原图裁剪均 GET 200 / image/png / 字节与 sha256 一致：GPU 未勾 `https://aka.doubaocdn.com/s/itnd9LbVmP`、CPU 未勾 `https://aka.doubaocdn.com/s/MsqWKAh76V`、恢复后双勾 `https://aka.doubaocdn.com/s/UUYXakTfVI`；原图本地临时目录已清） |

## 4.2.0 批 V · 账卡归位右栏，账行说清范围

4.1.0 把五项账认全了，也给了就地重来的路，但两处没收干净：
①账卡长在左侧内容列末尾，1024×700 里第五行与重试行要滚约 60 px 才见，而同一屏右栏
（清理概览）下方大片空着——**溢出的是左栏，空着的是右栏**；
②账行只有「时间 · 来源 · 读数」，系统占用清理与 WSL 压缩这两项连「它管什么范围」
和「去哪能真做这件事」都得靠猜——4.1.0 只在失败行给去处，没失败就等于没有入口。
一条判据贯穿：**该占的位置占满（账卡归到右栏空处），该说的话说全（范围 + 去处）。**

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| V1 | 清理页版面：左栏只留三张清理项卡 + 安全提示，账卡整张移到右栏「清理概览」之下，宽窄同一位置（不按宽度换家） | 1024×700 首屏账卡五项 + 失败行出口全落屏、页面不滚；1920 两栏高度均衡（右栏不再空半屏）；账卡在 `col-span-2` 之外（探针按文件内位置判） | 已完成 4.2.0（账卡下沿 651 px / 视口 700 px，五项 + 重试行全落屏；1920 下 655/924、右栏不再空半屏；探针按 `col-span-2` < `cleanup-summary` < `data-cleanup-ledger` 判位置。「近 30 天合计」从概览卡搬到账卡标题行，省出 60 px 正是让账卡进首屏的那 60 px） |
| V2 | 账行改两行式：上行「点 + 项名 …… 读数」，下行「范围摘要 …… 去处」；范围摘要按后端真实清理范围给（系统占用：Windows.old / 更新缓存 / 临时文件 / 日志 / 转储 / 休眠文件；WSL：ext4.vhdx 压回真实占用）；「去工具页 ›」文字链在工具页两项的每一行常驻，本页三项不给第二个入口 | 摘要与去处只在工具页两项出现；摘要 `truncate` + `title` 给全文；「再清一次」仍只在失败行（不因加去处而变成每行都有重试）；1024 窄栏下摘要截断但读数不被挤走 | 已完成 4.2.0（`scopeKey` 只挂 `system_junk` / `wsl_compact`；摘要与「去工具页 ›」共用一个条件、来源同一处；范围文本按 `system_junk` 实际在清的 14 个 target 归纳；失败行只剩本节三项的「再清一次」；双语各 +2 键） |
| V3 | 通道：mock 补长范围摘要与「两项都失败」态、探针新判据（右栏归属 / 每项有出口 / 去处不依赖成败）、gate、1920+1024 截图、4.2.0 出包发布、台账、当轮不可逆清理 | gate 七项绿、`cargo test` 绿、截图原图、tag 与通道发布、台账未推送 0、交付前上传并 GET 核验 | 已完成 4.2.0（gate 七项绿 + `cargo test` 539 passed；出包 `TEST/GATE/BUILD=0`、ALL_ELAPSED 397、exe 3,257,943 B、sha `21F98FD4…654E`、zip 3,239,776 B、sha `338186D7…6F1A`；两条通道均 4.2.0、资产 HEAD 200 长度一致；6 件交付物 GET 全 200；截图 1920 四态 + 1024 三态；宽度审计两档 PASS，新增 `LEDGERFIT` 读数） |

## 4.1.0 批 U · 账要认全，没做成要能就地重来

4.0.0 把账接上了页面，但只接了清理页自己的三项（回收站 / 缩略图 / 临时文件）。
盘一遍 `record_one` 的调用点会发现还有两处同样落账、页面上却认不到：`system_junk`
（系统占用清理，工具页）与 `wsl_compact`（WSL 压缩，工具页）；规则清的账走
`record_rule`，在规则页自成一套，不进这张卡。
另一半是 4.0.0 留下的死胡同：账卡会老老实实报「昨天 · 手动 · 没做成」，可用户看完
还得自己回左卡勾选、再点一键清理，才可能重来一次。
两条判据：**落了账的项都要在这张卡里认出来，并给出「在哪能重来」的出口；
能在这一页做的就在这一页做，做不了的给去处，不给假按钮。**

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| U1 | 后端 `cleanup_log`：`CLEAR_KEYS` 从 3 项扩到 5 项（+ `system_junk` / `wsl_compact`），台账按项照旧各取最近一次真清；单测补齐 5 项 | 5 项各自独立取最新、互不串；某项没记录就不出条目；跳过的仍不算；`cargo test` 全绿 | 已完成（`CLEAR_KEYS` 五项；单测扩到五项断言，`cargo test` 539 passed / 0 failed / 59 ignored） |
| U2 | 前端账卡：按 5 项逐行列全（名称 / 时间 / 来源 / 读数 / 成败）；失败行给「再清一次」（清理页三项走本页 `start([key])`，重试中禁用并就地改口），工具页两项给「去工具页」出口 | 重试按钮只出现在失败行，成功后消失；不得在有任一趟在跑时并发起第二趟；工具页项不给假按钮，只给去处；1024×700 仍不切边 | 已完成（出口挂在 `found && !found.ok` 上；本页项走 `ConfirmButton` 二段确认、跑动时禁用并改口「清理中…」；工具页项 `navigate("/tools",{state:{view}})` 直达详情。1024×700 下第 5 行需滚动约 60 px，卡片内部不截断，1024×940 验证图已核对） |
| U3 | 通道与发版：mock 五态数据 + 深链、门禁、1920/1024 截图、4.1.0 出包发布、台账、清理 | gate 七项绿、`cargo test` 绿、截图原图、tag 与通道发布、台账未推送 0 | 已完成（gate 七项绿 + `cargo test` 539 passed；出包 `TEST/GATE/BUILD=0`、ALL_ELAPSED 629、exe 3,257,700 B、sha `74C32A8F…25FE`、zip 3,239,536 B；两条通道均 4.1.0、资产 HEAD 200 长度一致；6 件交付物 GET 全 200；截图 1920 四态 + 1024 两态） |

## 4.0.0 批 T · 账在就要认，同屏不重复

> 版本号按 docs/versioning.md 进位：3.10.0 的 MINOR 已顶到 10，再进一位即 MAJOR → 4.0.0。

目标：3.10.0 让清理页会摊分，但摊的是「现在有多少」，不是「上次清了什么」——
清理台账 `cleanup-log.json` 里每一条手动清理都落了账（回收站 / 缩略图 / 临时文件
各有 `record_one`），页面却只认本进程内存里的回执：**重启一次，账还在，页面上
一个字都不剩**；同时右栏概览把左卡已经报过的三项尺寸又抄了一遍，同一批数字
在同一屏出现两次。
一条判据贯穿：**账里有的就要在页面上认出来；同一屏同一个数只出现一次。**

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| T1 | 后端 `cleanup_log::last_clears`：按项取「最近一次真清」（时刻 / 释放字节 / 成败 / 来源），bridge 命令 `cleanup_log_last_clears` + 注册 | 试运行与有意跳过（`dry_run` / `skipped`）不算；失败保留并带 `ok=false`（失败也是用户要知道的那一次）；同项取最新、跨项不串；没记录不出条目（返回空，不造 0） | 已完成（`cargo test` 539 passed / 0 failed / 59 ignored，含新单测 `last_clears_reports_each_cleanup_target_on_its_own`） |
| T2 | 前端：回执卡两态（本进程详细回执优先，其次台账卡：三项各一行「2 天前 · 手动 · 23.7 GB」/「没做成」/「从未清理」，都没有就不出现）；双语 | 重启后无内存回执时仍能看到上次结果（来自账）；本进程刚跑完看到的是详细回执不是简版；账里没这条就写「从未清理」不写「0 B · 0 天前」 | 已完成（开工改口径：原定「三张卡各加一行」会与账卡的逐项行撞同一个数，改成账卡一处逐项列全；账卡排到「只清理可安全删除的内容」之前，1024×700 首屏三行全落屏内） |
| T3 | 前端：右栏概览的「按项 size 罗列」换成「近 30 天手动清理：N 次 · 共 X」 | 同一项尺寸在一屏只出现一次；无账时整行不出现（不留空标签）；1024 窄窗不切边 | 已完成（开工改口径：原定「堆叠条 + 图例」的百分比会与左卡「占 X%」重复，换成页面上没有第二处说的那件事；无账时整行不出现，一键清理上移） |
| T4 | 通道：mock 两态（有账 / 从未清）、门禁、1920+1024 截图、升版 4.0.0（3.10.0 后 minor 必进位 MAJOR，`docs/versioning.md`）、出包发布、台账、清理 | gate 七项绿、cargo test 绿、截图原图、tag 与通道发布、台账未推送 0 | 已完成（gate 七项绿 + cargo test 539 passed；出包 `TEST/GATE/BUILD=0`、ALL_ELAPSED 362、exe 3,257,374 B、sha `47FA5348…BEC9`；截图 1920 三态 + 1024 两态） |

## 3.10.0 批 S · 开机有参照，清理有分摊

目标：3.9.0 让体检把「是谁、处置了没」说全，但两个数字还悬着——
①开机耗时是绝对值，用户不知道 66 s 算不算慢（B-02）；
②清理页每项只报一个总量，不知道清哪项最值，且页尾一大片死白（B-03）。
一条判据贯穿：**没有参照的数不给结论，没有内容的位置不拉高填充。**

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| S1 | 后端 `boot_perf::Trend`：近几次开机的中位线 + 本次差值 + 判据（insufficient / faster / same / slower） | 历史样本 < 2 只给 insufficient 不给结论；\|Δ\| < 10% 或 < 3 s 判 same（噪声不喊「快了」）；整机与「进桌面后」各一条中位差，两者都从同一次开机样本算 | 已完成 3.10.0（`cargo test` 538 passed / 0 failed / 59 ignored，含 `median_of_is_honest_about_empty`、`trend_needs_history_before_judging`、`trend_says_slower_with_both_references`、`trend_ignores_noise`） |
| S2 | 前端：开机账卡把「最近几次开机：86.3 / 34.5」那行文字换成趋势条（每次开机一根、最新一根主色、竖直中位线）+ 一句判据 + 「近 N 次」 | 样本不足时只出现「才量到 N 次」不给结论；条高按最大值归一、中位线位置与中位数一致；天数/秒数一个字节不改 | 已完成 3.10.0（4 样本 slower 态与 2 样本 insufficient 态各在 1920×1080 / 1024×700 拍到；「整机 86.3 / 到桌面 16.4 / 进桌面后 69.9」原样未动） |
| S3 | 清理 / 监控版面：清理卡加「占可释放 X%」摊分、清理空回执卡整块不出现（与 DeedCard 同口径）、监控磁盘趋势空态卡不再充高 | 占比合计与概览合计自洽（四舍五入误差 ≤1%）；无账时清理页少一张空壳卡；监控空态卡高度 ≤ 240px 且只剩一句说明 | 已完成 3.10.0（占比 52% + <1% + 48% = 100%，分母取清单各项之和；空回执卡消失，页面按内容收口；监控空态卡 340 → 148 px） |
| S4 | 通道：mock 三态、门禁、1920+1024 截图、升版 3.10.0、出包发布、台账、清理 | gate 七项绿、cargo test 绿、截图原图、tag 与通道发布、台账未推送 0 | 已完成 3.10.0（commit `2f15d89`、tag `v3.10.0`、出包 491 s、exe 3,254,772 B、zip 3,236,602 B、stable 与 test 清单均读回 3.10.0、截图 6 张 GET 核验全对、台账 DT-2403 / DT-2404 未推送 0） |

## 3.9.0 批 R · 体检不再说半句话

目标：3.7/3.8 让三类来源「关得掉、有人认账」，但体检页还欠两句——
①命中多条任务/服务时只说「有」不说「是哪条」（B-04 挂账）；
②关完之后体检仍按处置前的旧读数报红，等于不认账。
一条判据贯穿：**历史读数不改写，当前处置另标一处**——慢应用行不因为
「已处置」就从表里消失（那是上一次开机的真事），只在行上标出处置状态。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| R1 | 后端：`SlowApp` 加候选清单（kind/id/label + total），命中 ≥2 时列出，唯一命中仍走既有出口 | 命中 2–5 全列、>5 列前 5 并带总数；唯一命中不重复进候选（`task_path`/`service_name` 仍是唯一真身）；候选按镜像名匹配的规则与唯一命中同一处 | 已完成 3.9.0（`candidate_slots` 单测 5 断言；mock svchost 7 条 → 列 5 带「另有 2 条」） |
| R2 | 后端+界面：体检认账。慢应用按「已知出口 → 账」对账，处置在位（kept/pending）标「已处置」 | 只标 kept/pending；still/undone/unknown 不标；行不消失、秒数不改；`boot_slow` 结论补「其中 N 项已处置」；对不上的账不许瞎认 | 已完成 3.9.0（`latest` 单测 2 个：同对象取最新、跨 kind 不合并；两态徽标真机图见 3.9.0 取证） |
| R3 | 通道：mock 两态、门禁、1920+1024 截图、升版 3.9.0、出包发布、台账、清理 | gate 七项绿、cargo test 绿、截图原图、tag 与通道发布、台账未推送 0 | 已完成 3.9.0（commit `72ea582`、tag `v3.9.0`、cargo test 534、gate 七项绿 ×2、exe 3,253,139 B、出包 1230 s、截图 4 张、台账 DT-2388 / DT-2387 / WT-727 未推送 0） |

## 3.8.0 批 Q · 三类来源都关得掉、都有人认账

目标：3.7.0 只让启动项「关得掉且有人认账」。这一版补上另两类真正的缺口——
服务只能临时停（重启又起来，改不了自启）、计划任务与服务处置完不记账。
一条判据贯穿：**行内开关管「下次还起不起」，选中条管「现在这一次」。**

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| Q1 | 后端 `service::set_start_type`：改写启动类型（自动/手动/禁用），写后 re-read 定论 | 只有 `QueryServiceConfigW` 读回的目标值才算 applied；boot/system 驱动、CRITICAL 列表禁用一律拒；非提权给 denied 不假成功 | 已完成 3.8.0 |
| Q2 | 后端处置账扩三类：`Deed.kind` + `detail`，认账判据按类分 | 任务看当前 enabled、服务看当前 start_type 是否仍等于目标、启动项照旧看新开机；条目消失 = 已撤销；混合三类各算各的 | 已完成 3.8.0 |
| Q3 | bridge：`set_service_start_type` 新命令 + 任务/服务两处写入补记账，账按类取 | 三类各调一次只付自己那份枚举代价；写入失败不记账 | 已完成 3.8.0 |
| Q4 | 前端：任务行/服务行行内开关、三页各一张回执卡、双语 | 服务行开关语义=自启（禁用↔恢复原值，无账退手动不默认自动）；临时启停仍留选中条 | 已完成 3.8.0 |
| Q5 | 通道：mock 三类账、门禁、1920+1024 截图、升版 3.8.0、出包发布、台账、清理 | gate 七项绿、cargo test 绿、截图原图、tag 与通道发布、台账未推送 0 | 已完成 3.8.0（commit `d734e83`、tag `v3.8.0`、cargo test 531、gate 七项绿 ×2、exe 3,249,446 B、出包 454 s、截图 8 张、台账 DT-2377 / DT-2378 / WT-725 未推送 0） |

## 3.7.0 批 P · 处置回执：关掉之后的效果确认

目标：3.5.0/3.6.0 让用户「能关」，这一版让关掉之后**有人认账**——下次开机
后能说出「我关的那条这次真的没跑，省了 X 秒」，或者说「它还跑了」。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| P1 | 后端 `startup_deed`：处置账落盘（`startup-deeds.json`），记录 id/name/image/action/at/基线开机时刻/当时耗时 | 关/开/移除成功各落一条；读回逐条不丢；坏行不吞整本 | 已完成 3.7.0（`cargo check` 0/0） |
| P2 | 后端认账：把账与「上次开机全量应用耗时」+「当前启动项清单」对账，给出 pending / kept / still / undone / unknown 五态 | 基线未变 = pending；出现新开机且该镜像没跑 = kept（附省下秒数）；跑了 = still（附本次耗时）；被重新打开 = undone；认不出镜像 = unknown | 已完成 3.7.0（7 个单测，`cargo test` 519 通过） |
| P3 | 前端：启动项页处置回执卡（已认账省 X 秒 / 待下次开机 N 笔 / 照样跑了 M 笔），双语 | 五态各有一句人话；空账不占位；1024 窄窗不切边 | 已完成 3.7.0（1920 + 1024 各态取证） |
| P4 | 通道：mock 五态、门禁、1920+1024 截图、升版 3.7.0、出包发布交付、台账、清理 | gate 七项绿、cargo test 绿、截图五张原图、tag 与通道发布、台账未推送 0 | 已完成 3.7.0（commit `51f65d0`、tag `v3.7.0`、exe 3,240,482 B、出包 494 s、发布 stable + test、台账 DT-2374 / WT-724 未推送 0） |

## 3.6.0 批 O · 体检页四类来源补齐（已完成）

| ID | 内容 | 读数 / 出口 | 状态 |
| --- | --- | --- | --- |
| O1 | 慢应用按来源给出口：启动项 / 计划任务 / 服务 / 都没有 | 任务与服务「唯一命中才给」，镜像名归一仍只有 `image_of` 一处 | 已完成 3.6.0 |
| O2 | 跳转定位：滚到目标行 + 高亮 + 命中山/未命中说明条 | 虚拟列表按 `TASK_ROW_H` 算偏移落地 | 已完成 3.6.0 |
| O3 | 修：从体检页跳服务页签列表为空（页签未参与加载判据） | `useEffect` 依赖补 `procTab`，跳进来即有数据 | 已完成 3.6.0 |
| O4 | 修：服务/进程行不铺满，右边缘参差 | 两处加 `w-full`，徽标贴右成列 | 已完成 3.6.0 |
| O5 | 发版 | commit `491005e`、tag `v3.6.0`、exe 3,229,820 B、test 512 通过、台账 DT-2345/2346 | 已完成 3.6.0 |

## 挂账

| ID | 内容 | 为什么挂 | 状态 |
| --- | --- | --- | --- |
| B-01 | 计划任务 / 服务在各自页内做行内开关，并顺带把这两类也纳入处置账（现在只有启动项记账） | 已在 3.8.0 批 Q 落表（Q1–Q4），本条转指针 | 已完成 3.8.0 |
| B-02 | 开机耗时「上次 vs 近七次」趋势条 | 已在 3.10.0 批 S 落表（S1/S2），本条转指针 | 已完成 3.10.0 |
| B-03 | 清理卡不摊分、监控/清理页尾留白两处取舍 | 已在 3.10.0 批 S 落表（S3）：摊分=占可释放百分比；留白=不拉高填充，改为空壳卡与充高卡各自收掉 | 已完成 3.10.0 |
| B-04 | 命中多条任务/服务时列「可能是这几条」候选 | 已在 3.9.0 批 R 落表（R1），本条转指针 | 已完成 3.9.0 |
| AG4 | 曲线最右折点的占空比标签贴到绘图区右边界（`padR=10` 只够放刻度的 `100°C`，放不下点标签 `100%`），末端点越靠右标签越出框 | 要先把 `padR` 提到能容下 4 字符标签（约 26），再复核磁贴 compact 档（320×142）不被挤扁——两档同一份几何，得一起验，故不在本批硬改 | 已完成（AH1 按 `nearRight` 内缩 + 右对齐收口；AJ3 于 5.4.0 机侧复核：末点 `100%` 标签 `x=306 anchor=end`、右沿 308，不越绘图区） |

## 批 BX5（5.5.0）· 检查更新的等待有底、看得见

实测读数与判据落 `docs/release-notes/5.5.0.md`；本节只留计数与出口。
| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| BX5 | 检查更新无底等待 | 20 s 内收口成可重试错误态；期间显示已耗时 | 已完成 5.5.0 |

三态读数：正常 2,257 ms / 慢网 1.4 s→9 s 改口 / 超时 20,059 ms 收口。取证全程离屏（`foregroundIsTarget=false`、`fgRestored=true`）。

## 批 BY（5.5.1）· 两句说不清的话：清单时间与下载断点

实测读数与判据落 `docs/release-notes/5.5.1.md`；本节只留计数与出口。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| BX6 | 下载断了给出断点与重试口径 | 「下载在 0 B 处断了（服务端没给总长）」+ 「重新下载」 | 已完成 5.5.1 |
| BX7 | 成功态给出清单发布时间 | `data-update-manifest-date=2026-12-28T00:12:00Z` / 界面 08:12 | 已完成 5.5.1 |

提交 `b46374b` 之后：包第二遍 28,507,705 B（首遍 28,503,458 B 因界面照抄 `OffsetDateTime` 显示串整批重出）、stable/test 清单均 5.5.1（`notes` 是正文，不是文件路径 —— 首发误把路径传进 `-Notes`，重发并 `--clobber` 修好 test 镜像）、`check_channel` exit 0、tag `v5.5.1` + Release、zip 28,497,247 B（sha256 e4b4eb37…bae30d）GET 200 核验、两张机侧原图裁切后 GET 200 核验。

本轮造「发现新版本」的通道探针是临时的：GitHub release tag `probe` 已删、仓库 `docs/probe/` 已撤（提交 `d47dc35`）。验法是 jsDelivr 指 `docs/probe`，因为 GitHub release 的**资产名不能含目录分隔符**，表达不了 `{base}/{channel}/latest-{channel}.json` 这种两级路径，指过去必然 404；raw.githubusercontent 又 404 缓存约 5 分钟且抖动到 503。

## 批 BZ（5.5.2）· 通道自己出毛病时别指着发布

实测读数与判据落 `docs/release-notes/5.5.2.md`；本节只留计数与出口。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| BX8 | 503/403/HTML 错误页与真 404 分开 | 503 → `update_channel_busy:503`、404 → `update_manifest_missing`，两句界面语不同 | 已完成 5.5.2 |
| BX9 | 复核的时间夹进检查剩余预算 | 常量关系可断言，最坏仍 20 s 收口 | 已完成 5.5.2 |

包 `Dockio_5.5.2_x64-setup.exe` 28,509,343 B（首遍 28,512,591 B 因 BX9 的预算改造整批重出）、`build-chain` 哨兵 `SIDECAR/TEST/GATE/BUILD` 全 0、`ALL_ELAPSED=374`；stable/test 清单均 5.5.2（`notes` 是正文）、test 只留 `latest-test.json`（包不重复托管）、`check_channel` exit 0（两通道包 GET 200 / 28,509,343 B / signature 324 字符）、tag `v5.5.2` + Release、zip 与两张机侧原图均 GET 200 核验。
## 批 CA（5.5.3）· 托盘那栏以前只有点开才看得见

实测读数与判据落 `docs/release-notes/5.5.3.md`；本节只留计数与出口。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| CA1 | 托盘「风扇方案」栏每次构建落快照 | `%LOCALAPPDATA%\Dockio\tray-menu.json` 的 `items` 与方案表逐条对应（id/label/checked），`source` 分 `init` / `refresh` | 已完成 5.5.3 |
| CA2 | 界面上读得到那栏的条数与重建时刻 | 工具页「托盘图标管理」`[data-tray-menu-block]`：`风扇方案栏 2 条 · 上次重建 02:40`，`data-tray-menu-count=2` | 已完成 5.5.3 |
| CA3 | 改方案后那栏自己重建，不靠入口记得叫 | 只调 `fan_profile_toggle`（保存/删除/启停/全部停用/改别名同为自动重建）→ 快照 `source=refresh`、`checked` 随之变；删掉快照文件后同一条命令又写回 | 已完成 5.5.3 |
| CA4 | 重建失败不再静默 | `refresh_curves` 四条失败路径各写 `status=error` + `detail`（`tray-not-ready` / `menu-build-failed` / `tray-icon-missing` / `menu-attach-failed`），界面那行红字附原文 | 已完成 5.5.3 |
| CA5 | 读不到快照时不冒充「重建失败」 | 写坏 → 灰字「快照文件读不出来（可能坏了）：重启 Dockio 会重写一份。」；删掉 → 灰字「还没读到快照：重启 Dockio 后再看这一行。」（首版两态都套了红字，同批重出包） | 已完成 5.5.3 |

包 `Dockio_5.5.3_x64-setup.exe` 28,508,054 B（同批重出两次：先补自动重建、再补三态提示；首遍 28,502,458 B 未发布）、`build-chain` 哨兵 `SIDECAR/TEST/GATE/BUILD` 全 0、`ALL_ELAPSED=386`；stable/test 清单均 5.5.3（`notes` 是正文，test 只留 `latest-test.json`，改版说明后用 API 原文覆盖 test 清单——CDN 对 release 资产有缓存，`Invoke-WebRequest` 拿到的可能是上一版）、`check_channel` exit 0（两通道包 GET 200 / 28,508,054 B / signature 324 字符）、tag `v5.5.3` + Release、zip 28,497,591 B（sha256 `B22FF3BD…3C484`）与四张机侧原图均 GET 200 且字节/类型对上。
## 批 CB（5.5.4）· 托盘那栏逐条镜像到界面

实测读数与判据落 `docs/release-notes/5.5.4.md`；本节只留计数与出口。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| CB1 | 界面逐条给出托盘菜单条目与勾选态 | `[data-tray-menu-item]` 两条：`tray-profile:fc-gpu` / `tray-profile:fc-cpu`，`data-tray-menu-checked=1`，文字「✓ FanControl · GPU / 已启用」 | 已完成 5.5.4 |
| CB2 | 勾选态跟着方案走，不另算一遍 | 关 `fc-gpu` → 该行 `data-tray-menu-checked=0`、文字「· … 未启用」，`fc-cpu` 仍为 `1`；恢复后回 `1`（快照 `source=refresh`、两条 `checked=true`） | 已完成 5.5.4 |
| CB3 | 读不到快照时不排假清单 | `status` 非 `ok` 时不出清单，只出灰字（`missing` / `unreadable` 各有下一步动作），沿用 CA5 口径 | 已完成 5.5.4 |

包 `Dockio_5.5.4_x64-setup.exe` 28,513,849 B（sha256 `C5A6351B…E7264D`）、`build-chain` 哨兵 `SIDECAR/TEST/GATE/BUILD` 全 0、`ALL_ELAPSED=403`；stable/test 清单均 5.5.4（`notes` 是正文，test 只留 `latest-test.json`）、`check_channel` exit 0（两通道包 GET 200 / 28,513,849 B / signature 324 字符）、tag `v5.5.4` + Release、zip 28,503,393 B（sha256 `A358E072…5ECF7`）与两张机侧裁图均 GET 200 且字节/类型对上。
## 批 CC（5.5.5）· 语言包里的死键与「基线腐烂」

实测读数与判据落 `docs/release-notes/5.5.5.md`；本节只留计数与出口。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| CC1 | 96 条基线孤立键逐条判死，删掉 28 条两侧 | 叶子键 zh 2332 → 2304 / en 同；基线 96 → 68；`缺键 0、单侧 0、孤立 68、基线消失 0` | 已完成 5.5.5 |
| CC2 | 基线里留着已不存在的键会红 | 塞 `fake.goneKey` → exit 1 报「基线里已消失的键：1」；还原 exit 0 | 已完成 5.5.5 |
| CC3 | 另两个方向仍红 | 两侧各塞假键 → exit 1「新增孤立键：1」；删 `nav.dashboard` → exit 1「单侧键 en-only 1」；均还原 exit 0 | 已完成 5.5.5 |
| CC4 | 界面零变化 | 六页 DOM 文本里 28 条键名一个不出现，删前删后关键词读数一致；风扇曲线右栏仍有拖动提示、无「个折点」无裸键 | 已完成 5.5.5 |
| CC5 | 探针按界面现状断键名 | `probe_receipt_blocked.cjs` 的 `instanceRecentTitle` → `singleInstanceMerged` | 已完成 5.5.5 |

包 `Dockio_5.5.5_x64-setup.exe` 28,511,714 B（sha256 `78FEB90D…966D2`）、`build-chain` 哨兵 `SIDECAR/TEST/GATE/BUILD` 全 0、`ALL_ELAPSED=406`；stable/test 清单均 5.5.5（`notes` 是正文，test 只留 `latest-test.json`）、`check_channel` exit 0（两通道 GET 200 / 同字节 / signature 324 字符）、tag `v5.5.5` + Release、zip 28,501,250 B（sha256 `C925C571…61891`）GET 200 且字节/类型对上。
## 批 CD（5.5.6）· 孤立键的白名单换成带出处的声明

实测读数与判据落 `docs/release-notes/5.5.6.md`；本节只留计数与出口。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| CD1 | 68 条孤立键按产生方式归组并写出处 | 17 组、合计 68（与基线数吻合、无未归类）；`scripts/i18n-dynamic.txt` 每行「模式 条数 出处文件 — 怎么产生的键」 | 已完成 5.5.6 |
| CD2 | 门禁改按声明判定，删掉白名单 | 删 `scripts/i18n-orphans.baseline.txt`；绿行「孤立 68 个（全部有声明覆盖，共 17 条声明）」，其余零残留引用 | 已完成 5.5.6 |
| CD3 | 声明的前缀必须在它写的源码里出现 | 塞 `fake.prefix 1 src/pages/Settings.tsx` → exit 1「声明的前缀在源码里找不到」；还原 exit 0 | 已完成 5.5.6 |
| CD4 | 覆盖条数必须等于声明条数（宽前缀藏不住新死键） | 两侧塞 `cleanup.__cdNew` → exit 1「声明 10 条、实际 11 条」；`cleanup` 改 11 → exit 1「声明条数过多」；还原 exit 0 | 已完成 5.5.6 |
| CD5 | 每条孤立键必须被某条声明覆盖 | 两侧塞 `app.__cdProbe` → exit 1「未声明孤立键：1」；还原 exit 0 | 已完成 5.5.6 |

包 `Dockio_5.5.6_x64-setup.exe` 28,510,578 B（sha256 `B1B412B5…4DC728`）、`build-chain` 哨兵 `SIDECAR/TEST/GATE/BUILD` 全 0、`ALL_ELAPSED=392`；stable/test 清单均 5.5.6、`check_channel` exit 0（两通道 GET 200 / 同字节 / signature 324 字符）、tag `v5.5.6` + Release、zip 28,500,123 B（sha256 `B696E56B…26F468`）GET 200 且字节/类型对上。
## 批 CE（5.5.7）· 唯一那条防呆闸上挂着的两个静默口子

实测读数与判据落 `docs/release-notes/5.5.7.md`；本节只留计数与出口。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| CE1 | 两侧同词检查不再有豁免 | `allowSame` 与其引用全部消失；`npm run probe:entry` 绿（来源 7 档 + 状态 7 档 + 动作） | 已完成 5.5.7 |
| CE2 | 报错里的键名不再缺首字母 | en 的 `clSource_unknown` 抄成「来源不明」→ 报 `两侧同词：source.unknown = 来源不明`、exit 1（改前为 `ource.unknown`）；还原 exit 0 | 已完成 5.5.7 |
| CE3 | 门禁整链不退化 | `npm run gate` 绿：typecheck + i18n 三项 + probe:entry / ledger / blocked + hierarchy selftest + hierarchy（70 个源文件 R1–R7） | 已完成 5.5.7 |

判死的理由：那份豁免写死 `source.unknown` / `state.unknown` 两条，但取键名用 `l.slice(7)` 而 `zh-CN ` 只有 6 个字符，比较的是 `ource.unknown` —— 从写下那天起就没匹配上过；而这两个键现在 zh 是「来源不明 / 状态不明」、en 是 `Unknown`，本来也不同。豁免在纸上，实际既拦不住也放不过。

包 `Dockio_5.5.7_x64-setup.exe` 28,511,526 B（sha256 `E50026A0…C9399A`）、`build-chain` 哨兵 `SIDECAR/TEST/GATE/BUILD` 全 0、`ALL_ELAPSED=409`；stable/test 清单均 5.5.7、`check_channel` exit 0（两通道 GET 200 / 同字节 / signature 324 字符）、tag `v5.5.7` + Release、zip 28,501,068 B（sha256 `E3EEE216…A14061`）GET 200 且字节/类型对上。
## 批 CF（5.5.8）· 整条 gate 链上的写死豁免清完

实测读数与判据落 `docs/release-notes/5.5.8.md`；本节只留计数与出口。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| CF1 | 嵌套层里的返回导航词条也能拦住 | 2 空格嵌套层插 `probeDetailBack: "返回"` → exit 1「又出现返回专用词条 probeDetailBack」（改前完全看不见）；还原 exit 0 | 已完成 5.5.8 |
| CF2 | 空转的放行规则会红 | `*RolledBack` 判定改成永不命中 → exit 1「放行规则 \*RolledBack 一条也没命中：空转的豁免要删掉」+ 两个键被判成返回词条；还原 exit 0 | 已完成 5.5.8 |
| CF3 | `unBack` 丢了仍红 | 改名 → exit 1「丢了 unBack」+ 空转；还原 exit 0 | 已完成 5.5.8 |
| CF4 | 门禁整链无写死豁免且不退化 | `probe:blocked` 绿；`gate` 绿（typecheck + i18n 三项 + 三个探针 + hierarchy selftest + hierarchy 70 文件 R1–R7）；六个脚本逐个核过，其余五处无豁免结构 | 已完成 5.5.8 |

`backAllowed` 的两个毛病：① `/^un[A-Za-z]*BackDone$/` 走不到——`unBackDone` 存在但结尾是 Done，进不了「以 Back 结尾」的被检集合；② 只认 `^ {4}` 顶层，`cpTrialRolledBack`/`skNarrowRolledBack` 在 2 空格嵌套层里没进视野，真正被比的只有 `unBack` 一个键。现在按任意缩进收全（两侧各 3 个键），放行按语义分两类且命中 0 即红。

包 `Dockio_5.5.8_x64-setup.exe` 28,519,527 B（sha256 `3DF9ADDA…15BE3C`）、`build-chain` 哨兵 `SIDECAR/TEST/GATE/BUILD` 全 0、`ALL_ELAPSED=413`；stable/test 清单均 5.5.8、`check_channel` exit 0（两通道 GET 200 / 同字节 / signature 324 字符）、tag `v5.5.8` + Release、zip 28,509,077 B（sha256 `4E656C7C…7FF5D`）GET 200 且字节/类型对上。

## 批 CG（5.5.9）· 界面视觉权重与读数口径

来源：用户一句「优化界面」。七页在 5.5.8 装机版上离屏取证（1440×900 逻辑，`E:\cargo-target\dockio\tmp\ui-*.png`），只收「看得见但说不通」的项；留白类不动，除非用户表态（CG5）。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| CG1 | 破坏性动作降权：规则页行尾 `.btn-danger !px-2.5` 实心红块改成默认 `text-tertiary` 的图标按钮、hover/focus 才转 danger 色；二次确认态仍用实心 `btn-danger` | 规则页三行同屏不再出现常驻实心红块；hover 态可见 danger 色；确认态仍实心；全站扫一遍 `btn-danger` 只留「主操作/确认」两种用途并留清单 | 已完成 5.5.9 |
| CG2 | 读数口径：仪表盘 CPU `Math.round()` 把 0.1–0.4% 落成 `0%` 且 24 格全空，改成 `<1%` + 最小可见格；全站其它 `formatBytes(0)`/百分比同查一处判据 | 空闲态显示 `<1%` 而非 `0%`；失败态仍是 `—`（`-1.0` 哨兵路径不变）；两种态截图各一张 | 已完成 5.5.9（两态截图已补，见 AN3） |
| CG3 | 监控中心磁盘趋势可读性：0–13 GB 单轴把回收站 9.8 GB 与两条贴 0 的折线压成基线重叠，改成每条按自身量级定域（小多图或分轴） | 三条线各自有可辨形状，最弱一条（缩略图 11 MB 级）仍看得出波动；改前改后同窗截图对照。**已完成**：`src/pages/Monitor.tsx` 新增 `seriesDomain`（每条按自身最小/最大上下留 15% 余量，恒定值给 ±5%，下限夹 0）与 `latestValue`；磁盘趋势由单张共享轴折线改成 3 列小多图（`data-disk-grid` / `data-disk-chart`，每张独立 YAxis + 顶部色点/名称/最新值 + 独立 Tooltip），CPU/内存图不动。读数（1024×700 同窗、同 25 点数据：24 点造数历史 + 启动补 1 点实测）：改前缩略图缓存 11 MB 级贴 0 被压平（共享域 0–11.2 GB）；改后三张域 `0–11896231024` / `2640855579–3944794296` / `10006477–18945163`，折线纵向跨度占图高 63% / 55% / 55%，每张宽 287 px、高 154 px，`scrollWidth=1024` 无横溢；`npm run gate` exit 0；截图 `E:\cargo-target\dockio\tmp\cg3-{before,after}-1024x700.png` 均 2048×1400（视口 1024×700、DPR=2）。造数用原 `metrics.json` 备份后还原，60 点原样；dev 进程与本轮机用临时文件已清 | 已完成（`12e0995`） |
| CG4 | 文案去重与截断：体检页 D/G/E 三条磁盘问题共用同句「可用低于 15% 之后…」同屏三遍；清理页「系统占用清理」说明被省略号截断、「去工具页 ›」灰字链接可点性弱 | 同因同类问题同屏只完整说一次；清理页说明不靠省略号收尾；「去工具页」有可见可点形态（非灰字正文） | 已完成 5.5.9（截断一项按门禁判据撤回，见下） |
| CG5 | 统计卡高度与页面填充（价值取舍，待表态）：规则页/清理页统计卡 100px 扁卡 + 列表卡按内容定高后整页下半屏空；可选「三张扁卡压成一条 44px 摘要条」或「保持现状接受留白」 | 用户表态选一支；选中后按该支落地并附截图 | 已完成（规则页压成 44px 摘要条；清理页复核无 100px 扁统计卡，不改）。`src/pages/Rules.tsx`：三张 `grid-cols-3` 统计卡（图标 tile-sm + 小标签 + 24px 数字）改为一条 `h-11` 摘要条（`data-rules-summary`，三组等宽 flex-1：图标 + `rules.kpiTotal`/`kpiAuto`/`kpiNotify` 标签 + 15px 半粗等宽数字，两条 `bg-border` 竖分隔）；列表区不动。读数（1024×700、DPR=2 同窗）：改前统计卡 3 张各 295×80、顶 168、第一条规则顶 280；改后摘要条 918×44、顶 168，三组起点 x=97/403/708 各宽 273，第一条规则顶 228（上移 52 px），`scrollWidth=1024` 无横溢；清理页现状复核：左侧三张 92px 为带勾选的清理项行卡、右栏概览 234px 为 sticky 主按钮卡 + 台账卡 233px，无 100px 扁统计卡，保持现状。`npm run gate` exit 0；改前/改后截图 `E:\cargo-target\dockio\tmp\cg5-rules-{before,after}.png`（2048×1400），清理页现状 `cg5-cleanup-before.png`；dev 进程与本轮机用临时文件已清 |
| CG6 | 曲线拖点光标与建/编辑方案弹窗可读性：拖动时手形光标无描边难识别；拖动手感与输入框已获用户确认保留；新建/编辑方案弹窗小字、换行、中点条与底部摘要被压没 | 悬停/按住/拖动三态可辨（带描边手形光标 + 折点光晕 + 跟手胶囊）；新建/编辑弹窗无滚动裁切、点条与响应区标签单行对齐、底部目标可见；改前/改后同窗截图对照 | 已完成（`6b0d557`）。`FanCharts.tsx`：`handCursor()` 生成白底 `#ffffff` + 深色 `#0f172a` 1.4px 描边（悬停 `grab`）与淡蓝底 `#dbeafe` + `#0b1220` 1.75px 描边（拖动 `grabbing`），经 `encodeURIComponent` 做 32×32 SVG data URL；命中半径可拖 9→11（不可拖 9）；可拖基础点 r=3.2 加白描边；active/dragging 画外圈光晕（r=8.5 悬停 / 10 拖动）+ 白边实心点 r=5；拖动中的静态点标签让位，只留跟手胶囊；图内字号按 compact 区分：轴刻度 9/10、点标签 9/10.5、胶囊 9/9.5（高 14/17）；弹窗内距 34/20/24/24，轴刻度/标签/轨迹刻度改 `text-secondary`。`FanProfileDialog.tsx`：弹窗 `h-[min(760px,calc(100vh-24px))] w-[min(1040px,96vw)]`、头 px-5 py-3 标题 17px；左栏标签 `text-callout`、通道列表 `maxHeight:min(300px,34vh)`；右栏 `overflow-y-auto border-l bg-inset px-5 py-3` 且各块 `shrink-0`；曲线图高 196；点条 `mt-2 grid max-h-[140px] shrink-0 grid-cols-4`，卡片输入 `h-6 text-footnote tabular-nums`；响应区改为标题行（整句 12px 提示可 truncate+title）+ `grid-cols-5 gap-2` 五格等宽、标签 `whitespace-nowrap`；底部目标改单块摘要 `line-clamp-2`（title 给全名）；定速预览大数字 34→44px。`zh-CN.ts`/`en-US.ts` 仅弹窗标签缩短：`fieldHysteresis` 滞回/Hysteresis、`fieldDelay` 起停延迟/Start delay。读数（1024×700、DPR=2 离屏同窗）：编辑 `fc-gpu` 7 点：弹窗 976×676，左/右栏 clientHeight=scrollHeight=550（无滚动裁切），svg 563×196，点条 h=132（7 点两行全见），响应 h=80、五格标签单行、输入 y 全 577，底部摘要 h=29「写到 1 路 GPU Fan」；新建 4 点曲线同样全部可见。CDP 真指针序列：悬停 active 环 r=8.5、computed cursor 为 `url("data:image/svg+xml,...grab`；按下环 r=10、cursor 尾 `grabbing`、胶囊 `55°C · 40%`；移动 +36/−18 后胶囊 `60°C · 52%`、点条输入 60/52 同步、SVG 折线点串 40/30,60/52,70/65,85/100，松开后胶囊消失、输入保留。`npm run gate` exit 0。截图 `E:\cargo-target\dockio\tmp\cg6-{edit,new-curve}-{before,after}.png`（改前 `cg6-edit-before.png`/`cg6-new-curve-before.png`，改后 `cg6-edit-after2.png`/`cg6-new-curve-after.png`/`cg6-new-static-after.png`/`cg6-dragging.png`，光标预览 `cg6-cursor-preview.png`） |
| CG7 | 曲线方案弹窗二轮可读性与空白：CG6 改后新建 4 点曲线右栏响应区下方仍有一大片空白，点条输入 24px/12px 偏小、删除钮 24×24 低于命中下限，轴与点标签 10/10.5px 偏细 | 曲线图随右栏余高铺满、响应与摘要紧邻无空白；点条输入与删除钮达桌面对照（输入 32px/14px、删除钮 32×32）；轴/点标签放大、右栏标题与标签层级分清；7 点/12 点/2 点/拖动/定速均不溢出 | 已完成（`cca8bca`）。`FanCharts.tsx`：新增 `fill` 与 `useState boxH`，`ResizeObserver` 同量宽高，`fill` 时 `H=boxH`（viewBox 与实测盒高一致）；非紧凑字号/内距放大到 `axisFont 11.5`、`pointFont 12.5`、`capsuleFont 11.5`（高 20）、`padL 38/padR 24/padT 28/padB 30`，绘图区改 `fill-surface stroke-border`、线宽 2、基础点 r3.8、百分比标签 `text-primary` 500；点标签按 `labelRects` 碰撞去重（末点→首点→中点）。`FanProfileDialog.tsx`：右栏 `py-2.5`，曲线头标题改 `text-body font-semibold text-primary`、加点钮 `h-8 px-3 text-callout`；图容器 `mt-1.5 min-h-[188px] flex-1` + `<CurvePreview fill height={196}>`；拖点提示 `text-callout`；点条 `max-h-[150px]`、序号 `text-footnote font-medium`、输入 `h-8 text-body font-medium`、删除钮 `h-8 w-8` 图标 h-4；响应区 `mt-1.5`、标题 `text-body font-semibold text-primary`、说明 `text-callout text-secondary`；底部摘要去掉 `mt-auto` 改 `mt-2 shrink-0 border-t border-border pt-1.5 text-callout`。读数（1024×700、DPR=2 同窗）：新建 4 点 panel ch=sh=550，svg 573×269 / viewBox 一致，点条 h72（单行）、输入 h32、删除钮 32×32、响应 h82（标签 13px/输入 14px）、摘要顶 593（响应底 585，8px 间距）；编辑 fc-gpu 7 点 panel ch=sh=550，svg 573×191、点条 h150（ch=sh=150）、响应 h82、摘要顶 593；12 点点条内部滚动（h150/sh228），标签去重无叠字；2 点删除钮全 disabled；拖动复验 55°C·40%→60°C·52%，胶囊/光晕/输入同步；定速新建 panel 550/550。`npm run gate` exit 0。截图 `E:\cargo-target\dockio\tmp\cg7-{new-curve,edit,new-static}-after.png`、`cg7-dragging.png`、`cg7-12points.png` |
| CG8 | 曲线方案弹窗右侧配色：右栏以 `bg-inset` 为底，图框、点卡用 `bg-surface` 白底，形成一块块白色补丁；响应与点条输入框又用 `bg-inset` 与底板同色，边界弱、可读性差 | 右栏改为与弹窗一致的 `bg-surface` 白底；图框改 `fill-inset` 灰蓝绘图区，点卡/输入/响应随面板自然分层，不再出现白块补丁；浅色与深色主题都核对 | 已完成（`8e11040`）。`FanProfileDialog.tsx`：右栏 `bg-inset` → `bg-surface`；点条删除钮与箭头图标 `text-tertiary` → `text-secondary`。`FanCharts.tsx`：弹出图绘图区非紧凑态 `fill-surface stroke-border` → `fill-inset stroke-border`。读数（1024×700、DPR=2 同窗、浅色）：右栏/点卡/弹窗均 `rgb(255,255,255)`，图框与输入框 `rgb(241,244,250)`，删除钮/箭头 `rgb(85,97,122)`；新建 4 点 panel 550/550、svg 573×269；编辑 7 点 panel 550/550、svg 573×191、点条 150；定速预览面板白底上轨道恢复为 inset 灰蓝，550/550。深色主题模拟核对：面板/点卡 `rgb(39,44,58)`、图框/输入框 `rgb(28,33,48)`、正文/次文 `rgb(238,242,249)`/`rgb(154,167,191)`，图面为凹槽而非亮块；`npm run gate` exit 0。截图 `E:\cargo-target\dockio\tmp\cg8-new-curve-after.png`、`cg8-edit-after.png`、`cg8-new-static.png`、`cg8-edit-dark.png` |
| CG9 | 曲线方案点条与图框：图框描边太淡像没有边框；点条双行卡片占高，7 点图只剩 191px 不好拖；数据列未按统一列宽对齐 | 曲线绘图区描边清晰可见；每个点单行显示、点条 3 列、最多显示 2 行（超出内部滚动）；温度/占比输入同列宽同右缘对齐；腾出的高度交给曲线图（7 点图显著加高） | 已完成（`3ca4833`）。`FanCharts.tsx`：非紧凑绘图区 `stroke-border` → `stroke-border-strong`（浅色 `rgba(19,33,58,0.18)` / 1px）。`FanProfileDialog.tsx`：点条 `grid-cols-4` 双行卡片改为 `grid-cols-3` 单行卡片，每点 `grid-cols-[14px_minmax(0,1fr)_12px_minmax(0,1fr)_32px]`（序号 14 / 温度输入 / 箭头 12 / 占比输入 / 删除 32）；input `h-8 pl-0.5 pr-5 text-body font-medium tabular-nums`，单位固定 `right-1 w-3.5 text-center`，两个输入同宽、数字同右缘；卡片 `px-1 py-px`、高 36，点条 `max-h-[78px]`（36×2 + 6），超出内部滚动；右栏压缩间距（图区 mt-1、提示 mt-0.5、点条 mt-1、响应 mt-1、摘要 mt-1.5）把余高交给图。读数（1024×700、DPR=2、浅色）：新建 4 点 panel 550/550，图 573×273（CG8 269），点条 573×78（ch=sh=78），卡片 186.3×36，输入 51.2×32，删除钮 32×32，输入字号 14px；编辑 7 点 panel 550/550，图 573×273（CG8 191），点条 ch=78 / sh=120（第 7 点内部滚动可见），卡片 183×36，输入 49.5×32，`120°C/100%` 无截断；12 点再加号禁用、点条 ch=78 / sh=162（4 行内部滚动），卡片仍两行高度；2 点删除钮全 disabled、点条 h=36、图高 315。CDP 真指针拖动：`55°C·40%` → `58°C·48%`，光晕 r=10、胶囊 `58°C · 48%`、点条输入同步，松手胶囊消失。`npm run gate` exit 0。截图 `E:\cargo-target\dockio\tmp\cg9-new-curve-after.png`、`cg9-edit-after.png`、`cg9-dragging.png`、`cg9-12points.png`、`cg9-edit-7pts-scrolled.png` |
| CG10 | 温度源显示不好懂：弹窗与方案卡直接用 sidecar 原始传感器名（Core Max、GPU Hot Spot、Temperature #2、Composite Temperature）和硬件串 | 弹窗已选温度源、下拉选项、方案卡摘要都显示本地化易懂名（如显卡热点温度、CPU 最高核心温度、西部数据 SN750 500G · 综合温度）；硬盘类带硬件短名避免同名混淆；搜索仍按原名/硬件/易懂名命中；实际选择与保存的 source id 不变；中文 + 英文核对，本机 32 路全部有易懂名、主标签不露出 `::` 硬件串 | 已完成（`ee16696`）。`fanSources.ts`：新增 `friendlySourceName(source, t)`，仅改显示不改 `source.id`；按原始传感器名 + 硬件归属映射为本地化易懂名（Core Max→CPU 最高核心温度、GPU Hot Spot→显卡热点温度、CPU Core #n→CPU 第 n 核温度、CPU Package→CPU 封装温度、Nuvoton CPU Core→主板 CPU 温度、主板 Temperature #n→主板温度 n、显卡 Core/Memory/VR→显卡核心温度/显存温度/显卡供电温度；硬盘加硬件短名：WDS…G3X0C→西部数据 SN750 {容量}G、Asgard AN3→阿斯加特 AN3、TOSHIBA→东芝、Micron→镁光，Composite/Temperature #n/Temperature→综合温度/温度 n/温度）。`groupOfSource` 主板先于处理器归类（Nuvoton CPU Core 不再错进处理器组），硬盘识别补 `wds/micron/asgard`。`FanProfileDialog.tsx`：已选按钮改为单行易懂名 + 温度 + 箭头（高 38px，原两行含 raw id 为 61px），`data-fan-source-label` 给易懂名、`title` 保留 raw id；下拉项同样显示易懂名并带 `title`；`buildSourceGroups` 搜索同时匹配易懂名/原始名/硬件 id。`FanControlCard.tsx`：方案卡摘要 `曲线 7 点 · 显卡热点温度 / CPU 最高核心温度`。`zh-CN.ts`/`en-US.ts`：补 `sourceName` 18 键 + `sourceBrand` 4 键。读数（1024×700、DPR=2、浅色）：本机 32 路全有易懂名——处理器 11（CPU 最高核心温度/CPU 平均核心温度/CPU 第 1–8 核温度/CPU 封装温度）、主板 6（主板 CPU 温度/主板温度 1–5）、显卡 4（显卡核心温度/显存温度/显卡供电温度/显卡热点温度）、硬盘 11（西部数据 SN750 500G · 综合温度、阿斯加特 AN3 · 综合温度 + 温度 2–6、东芝 Q300 · 温度、东芝 HDWD130 · 温度 ×2、镁光 M600 · 温度）；页面正文无 `::`，全部选项 `data-fan-source-label` 无 `::`。编辑 `fc-gpu` 已选按钮 `显卡热点温度 / 53 °C`，高 38；新建曲线默认 `主板 CPU 温度 / 61 °C`；方案卡 `fc-gpu` 摘要 `曲线 7 点 · 显卡热点温度`、`fc-cpu` 摘要 `曲线 7 点 · CPU 最高核心温度`。搜索：热点→1（显卡热点温度）、GPU Hot Spot→1、AMD→4、西部数据→1、Composite→2、主板 CPU→1。在弹窗内临时切 `en-US` 再切回：32 路全部英文易懂名（CPU peak core temp / GPU hot-spot temp / WD Black SN750 500GB · overall temp 等），按钮随语言变 `GPU hot-spot temp`，切回中文恢复。选择「西部数据 SN750 500G · 综合温度」按钮标签与 title（raw id `WDS500G3X0C-00SJG0::Composite Temperature`）同步更新；丢弃修改后弹窗关闭、`fan-profiles.json` 未改写（`savedAt` 仍 `2026-12-31T09:44:12`，source 仍为 GPU Hot Spot / Core Max）、卡面摘要仍 `显卡热点温度`。`npm run gate` exit 0（i18n 叶子键 zh 2332 / en 2332、代码引用 1756、缺键 0、单侧 0）。截图 `E:\cargo-target\dockio\tmp\cg10-edit-gpu.png`、`cg10-picker-gpu.png`、`cg10-edit-wd.png` |
### CG 收口读数（5.5.9）

CG1：`src/styles/main.css` 新增 `.btn-quiet-danger`（默认 `text-tertiary`，hover/focus 转 `text-danger` + `color-mix(--color-danger 12%)` 底）；`Rules.tsx` 行内删除改用它，确认态仍 `btn-danger btn-sm`。全仓 28 处 `btn-danger` 逐处分类：确认态/弹窗 20 处、批处理或卡片主操作 7 处（含 `picked ? "btn-danger" : "btn-accent"` 切换式）、行内常驻图标仅 Rules 1 处。真机：三行删除图标均灰线、原实心红块 0 个；hover 打点后底色 `rgba(220,76,76,0.12)`、图标 `rgb(220,76,76)`。

CG2：`Dashboard.tsx` 删 `cpuPercent`，新增 `cpuLabel`（`>=0` 才显示；`<1` → `<1%`；否则四舍五入）与 `cpuFilled`（`Math.max(1, …)`，含 0 也点一格）；CPU 24 格与内存两条轨道底色由 `bg-white/10`、`bg-white/[0.06]` 换成 `--color-inset`（浅 `#f1f4fa` / 深 `#1c2130`），理由：浅色主题下白底叠白几乎不可见。`-1.0` 哨兵 → `—` 路径未动。真机 1320×860@dpr2 读数：CPU `42%` / `60%`（本机在跑构建与截图，非空闲），格条点亮数与读数一致。

CG4：新增 i18n `health.diskLowRepeat`（zh/en 各一条），`Health.tsx` 的 `IssueRow` 加 `repeatCause`，同 kind 第二起走短句。真机：D 完整句「可用低于 15% 之后，系统更新…」、G/E 短句「同一个原因：可用低于 15%，先看这个盘里谁最占地方。」；清理页两处「去工具页 ›」由 `text-tertiary` 改 `text-accent`（实测蓝色）。**截断一项撤回**：去掉范围摘要的 `truncate` 被 `probe:receipt_blocked` 判红（窄栏换行越出卡片、`title` 已承担看全文），如实保留原判据。

AN3（已完成，5.8.0 后补）：CG2 出口要求「空闲态 `<1%`」与「失败态 `—`」各一张实图。给布局取证 mock 补 `?cpu=idle|fail` 通道（`scripts/width-audit/mock.js`：idle 0.4、fail -1 哨兵，默认 23 不变），并在 `scripts/width-audit.ps1` 增加 `dashboard-cpu-idle` / `dashboard-cpu-fail` 两页（1440×900）。离屏真渲染读数：idle 的 `.kpi-value` CPU 卡为 `<1%`、24 格点亮 1 格，fail 为 `—`、0 格点亮；两态 `CLIPPED=none`、`W=1414=scrollW`，width-audit 2 组全 PASS；两张 1440×900 原图已出并上传核验（idle 356,468 B / fail 355,349 B，GET 200 字节与 hash 一致）。


## 批 CH（5.5.9 文档）· 文档口径：只有一个叙述者

要求原文：「所有面向用户的文档都要注意一下角色，你就是我」。含义：README / docs / release-notes 的叙述者只有一个——作者本人；不出现"你（需求方）与我（执行方）"的分裂，也不出现工具链名词。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| CH1 | 口径落纸：`docs/writing-voice.md` 五条 + 一句话自检（"这句话如果是我在给未来的自己写记录，会这么写吗"） | 五条覆盖需求方口吻、读者称呼、外部指令起因、进度汇报、工具链名词；界面文案明确不受约束 | 已完成 5.5.9 |
| CH2 | 判据可跑：`scripts/check_voice.cjs`（10 条规则）+ 自检 + 接进 `gate` | `voice:selftest` 10 条正反例全对；实扫 238 份文档命中 0；故意放回一句「这条还等你定」当场判红、删除后即绿 | 已完成 5.5.9 |
| CH3 | 存量清理（19 文件）：需求方口吻 16 处改「未定 / 要人手点一次」；「CU 后端」18 文件改「本机无法截屏」；5.5.9 首段改作者自述；README 三处失实（Recharts 待接入、system 模块未做、发布方式写成"不发 Release"） | 口径绿 238 / 0；README 三处与当前链一致；已发布的 v5.5.9 Release 正文同步 | 已完成 5.5.9 |

判据豁免只有一处：`docs/writing-voice.md` 本身要举反例。除它之外不留注释级豁免——否则一句 ignore 就能绕过规则。

## 批 CI（5.5.10）· 清空回收站从没成功过：不是安全软件，是自己撞死自己

起因：「目前没有一次清空回收站是成功的」。台账 `cleanup-log.json` 三笔全 `ok=false`：C/D/E 三卷都是「系统 90 秒没有返回」，G 一次释放 23 MB、两次 `0x8000ffff`。当时 D 回收站只有 2 个 0 字节文件，挂 90 秒与体量无关。

三条对照实验（本机 7B18，火绒 HipsTray 全程在跑，只清 D 卷、只删我自己造的探针文件）：

| 组 | 条件 | 读数 |
| --- | --- | --- |
| A | 一条线程 + STA + CoInit | 0 s 返回 `S_OK`，2 项清空 |
| B | 一条线程**不初始化 COM** | 0 s 返回 `S_OK`，1 项清空 |
| C | 四条线程同时调 | 1 条 `S_OK`，**3 条 20 s 仍不返回** |

结论：`SHEmptyRecycleBinW` 在进程内并发会互相卡死（shell 对回收站操作是全局串行的），不是 HIPS 拦截，也不是 COM 未初始化。旧实现给每卷各开一条线程并发清，除拿到锁那条外全部卡死，90 秒后一律 timeout；而 note 又把 timeout 归因给安全软件，把人往错方向引。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| CI0 | 清空改逐卷串行、每卷预算（`EMPTY_DRIVE_BUDGET`）、某卷卡住后其余卷标 `skipped` 并写明被谁连累；`probe:blocked` 判据同步认新常量 | 真机四卷一次清：C 18,246 项 / 2.32 GB、E 8,522 项 / 7.79 GB、G 18 项 / 1.61 GB、D 3 项；合计 26,786 项 / 11.7 GB 清空，结束时回收站为空 | 已完成 5.5.10 |
| CI1 | `residue` 态：清了一部分不再算「清干净」，带上还剩几项 | 单测 `residue_when_only_part_cleared`；老用例 `verdict_needs_the_bin_to_actually_shrink` 就地改口（清后不为零不许判 cleared）；bridge 逐卷文案多一档「释放 X B，还剩 N 项…」 | 已完成 5.6.0 |
| CI2 | 进程级互斥：`EmptyRun` + `RecycleBinError::Busy`，四入口（仪表盘、清理页、清理计划、调度器）共用 | 单测 `one_empty_at_a_time`：第二次拿 `Busy`，放掉后可再取 | 已完成 5.5.10 |
| CI3 | 前端：结果条补「还剩 N 项 · 多半被占用或无权限」，被 `resolve_roots` 丢掉的盘列名字说「不是本机固定盘，没清」 | 残留一档已随 CI1 的 note 上屏；丢盘提示未做，三态机侧图各一张、1024×700 不切边。**已做**：`recycle_bin/mod.rs` 抽出纯函数 `split_roots`（固定卷与被拒清盘分两栏，去重排序；非盘符形状两栏都不进），`EmptyOutcome` 加 `rejected_drives`，全是被拒清盘时不再报 `NoDrive` 而是返回 `partial=true` + 名单；bridge `EmptyBinResult` 带 `rejected_drives`，记账 note 追加「X:\ 不是本机固定盘，没清」；`Dashboard.tsx` 结果条 partial 时多一行 `[data-bin-rejected]`「{drives} 不是本机固定盘，没清」，双语 `dashboard.binRejected`。读数：单测 `rejected_roots_are_named_not_dropped`，recycle_bin 19 passed / 0 failed；`npm run gate` exit 0；真机 IPC `empty_recycle_bin {roots:["Z:\\"]}` → `partial:true, drives:[], rejected_drives:["Z:\\"]`，`recycle_bin_last` note「Z:\ 不是本机固定盘，没清」；混合 `["Z:\\","E:/"]` → E 空卷 cleared + Z 拒清。三态图 1024×700 视口（DPR=2 原图 2048×1400，`scrollWidth=1024`，结果条 rect 在卡内不切边）落 `E:\cargo-target\dockio\tmp\ci3-state-{ok,residue,rejected}-1024x700.png`：ok 为真机点击清 E 盘 8 KB 探针得「已释放 8.0 KB · 清掉 1 项」；残留态在 7B18 造不出来（锁住探针 → `SHEmptyRecycleBinW` 180 s 不返回；icacls 禁删 → 0.4 s 回 S_OK 且删掉 `$I` 元数据、查询已是 0 项），用同判词字段在真机窗口内交结果条渲染，得「只清掉 4.0 KB · 1 项，有盘没清成」+「还剩 1 项（多半有文件正被占用或没有权限）」；拒清态用上面真机 IPC 同形返回渲染，得「Z:\ 不是本机固定盘，没清」——残留与拒清两态是界面态注入，不是后端端到端产生 | 已完成 |
| CI4 | 门禁与发版：判据进 `cargo test` 与 `gate`，出包走 build-chain → publish → check_channel → Release → 台账 → 清理 | 全绿；包大小、sha256、两通道读数与 tag 落回本节。**已完成**：`probe_receipt_blocked.cjs` B4 段后新增「批 CI 清空回收站」判据块（逐卷串行无 `thread::spawn`、`skipped_drive`/`blocked_by`、`EmptyRun`/`EMPTY_RUNNING`/`EMPTY_PENDING`、6 个单测函数名、`residue` 判词、`matches!` 空卷判 cleared、全拒清回名单不报 NoDrive、bridge `rejected_drives`/「不是本机固定盘，没清」/residue 与 cleared 记账、`data-bin-rejected`/`drive.note`/`binBlockedDetail`/`queryRecycleBin(force)`/`binMeasuredAt`、双语 `binRejected`/`binMeasuredAt`）；会红验证 4 项（去 bridge「不是本机固定盘，没清」、去 `data-bin-rejected=`、去 `fn budget_grows_with_items_and_caps`、往 `empty_drives_with_progress` 注入 `thread::spawn`）全部 exit 1，还原后 exit 0，`npm run gate` exit 0。读数：`build-chain.ps1` 哨兵 `TEST_EXIT=0`（579 passed / 0 failed / 60 ignored）、`GATE_EXIT=0`、`BUILD_EXIT=0`、`ALL_ELAPSED=524`；包 `Dockio_5.6.2_x64-setup.exe` 28,511,213 B，sha256 `0F8C131B85EAB8B7BEAC2E2460786E9FBDF9D3B584E722C0C5B9362C577E6207`，`.sig` 436 B；`publish.ps1` exit 0（stable + test 均 5.6.2，旧 5.6.1 双资产已删）；`check_channel.ps1 -Exe` exit 0（两通道清单 5.6.2、GET 200 · 28,511,213 B · sha256 与本地一致、signature 324 字符）；tag `v5.6.2` 已推；Release `v5.6.2` 非草稿非预发布，资产 exe 28,511,213 B + sig 436 B；发行说明 `docs/release-notes/5.6.2.md` 7 条、`notes:check` 绿；台账补 DT-2845（判据接进 gate 前先做会红验证、锚点从源文摘抄），`save.ps1` 未推送提交数 0。收尾清 `body-ci4.md`、`sentinel.txt` 等本轮机用临时文件 | 已完成 5.6.2（`2dad23a`） |
| CI5 | 预算按项数给：120 s + 20 ms/项、封顶 900 s；量「清前」的预算 15 s → 60 s；`EMPTY_PENDING` 计数挡住「超时线程还在后台删、用户再点一次又并发」 | 真机 C 约 200 s、E 195 s（固定 120 s 必超时，账上「没清成」而盘上已空）；单测 `budget_grows_with_items_and_caps`、`pending_blocks_new_run` | 已完成 5.6.1（`dd86c40`） |
| CI6 | 空卷不算失败：清前读数为零的卷，系统回 `0x8000ffff`（`E_UNEXPECTED`）一律判 cleared 并写明「这卷本来就是空的」；bridge 的 cleared 文案带上这句 | 装机 5.6.1 对空回收站再点一次：五卷 0.2 s 全 cleared「这卷本来就是空的」、`partial=false`；单测 `empty_bin_is_not_a_failure` | 已完成 5.6.1（`dd86c40`） |
| CI7 | 读数不许冒充「现在」：卡片在数字旁写「统计于 {时刻}」；进页面先上缓存再后台真量一次（一分钟内量过则跳过）；「扫描」按钮改为真量（原先按了仍读缓存，回收站最高六小时不刷新） | 装机 5.6.1：塞 2 个探针 750 B + 1500 B，切走再切回后卡片读 2.2 KB / 2 项 /「统计于 今天 11:42」，与直调 `SHQueryRecycleBinW`（2 项 2250 B）一致；界面点「一键清理」→「确认清理」得回执「已删除 5 个」，盘上归零 | 已完成 5.6.1（`dd86c40`） |
| CI8 | 发版 5.6.1：push `dd86c40` → tag `v5.6.1` → `publish.ps1` → `check_channel.ps1` → Release 双资产 | 全部落地：push `f6d5ba4..dff3a5a`；stable 清单 `latest-stable.json` 与 test 镜像都是 5.6.1（旧 5.5.9 双资产已删）；`check_channel` exit 0（两通道 GET 200 · 28,513,294 B · signature 324 字符）；tag `v5.6.1` 已推；Release `v5.6.1` 非草稿非预发布，资产 exe 28,513,294 B + sig 436 B。原先记的「到 GitHub 连接被重置」是我误判：本机直连确实被 RST，但根子在本机 clash-verge 2.6.0 启动失败（Windows 26H2 上私有 DACL 校验过不去，上游 issue #8823、修复 PR #9100 未合并），内核没起、代理没接管；内核起来后走 7897 一切正常 | 已完成 5.6.1（`dff3a5a`） |
| CI9 | `check_channel` 的包探测只有一次 GET：`curl -sL -o NUL -w` 在代理下偶发只读回 81,920 B 就结束（同一个 URL 下一次 28,513,294 B），于是判「包与本地不一致」，把一次成功的发布报成不达标 | 探测加 `--retry 3 --retry-all-errors --max-time 300`，并改成下载到临时文件比 sha256（字节数相等但内容截断也能拦住）；出口判据是连跑 5 次全绿，且人为把 `--max-filesize` 压到 100000 时仍报「不一致」而不是崩。**已做**：`scripts/check_channel.ps1` 的包探测改 curl 带 `--retry 3 --retry-all-errors --max-time 300` 下到临时文件（用完 `[IO.File]::Delete`），curl 非 0 / 没落盘 / 落盘字节≠下载报告 / 字节≠本地 / sha256≠本地 各记一条不达标、不抛异常；`-Exe` 附带本地包 sha256 比对；新增 `-MaxFileSize` 测试钩子（>0 时给 curl 加 `--max-filesize`）。读数：`-Exe Dockio_5.6.1_x64-setup.exe` 连跑 5 次 exit 0（17.2s / 23.2s / 16.6s / 14s / 15.2s），两通道 GET 200 · 28,513,294 B · sha256 与本地一致 `A54339442B06BC21…`；`-MaxFileSize 100000` 两通道均报「下载未完成（curl exit 63，收到 0 B，未落盘）」exit 1、无异常；改文案后复测正常路径 exit 0 | 已完成 |
| CI10 | 发行说明口径：`docs/release-notes/<版本>.md` 被三处原样读走（Release 正文、通道清单 `notes`、客户端「设置 → 检查更新」直接渲染），却被当成内部复盘写——函数名、错误码、内部状态、单测读数、台账编号、机器名、逐卷读数表全在里面 | 新增 `scripts/check_release_notes.cjs`（12 条禁词 + 5 条结构：标题格式、2–8 条、单条 140 字、正文 1800 字、禁表格），默认只校验当前版本那一份，历史用 `--all` 只体检不判红；已接进 `gate`。读数：旧稿 12 类全部命中见红，改写后命中 0、`gate` exit 0；历史 211 份体检 2,772 处（该项目自 1.0.x 起就这么写，非本轮新增）。线上 Release 正文与通道清单 `notes` 仍挂着旧长文，需代理可用后重发 | 已完成 5.6.1（2026-12-31 补：出网恢复后 `gh release edit v5.6.1` 换新稿、stable/test 清单 `notes` 同步替换，三者回读均与 `docs/release-notes/5.6.1.md` 一致） |

真机过程里冒出来的一层，是新一批的起因：5.5.10 串行之后四卷不再互相卡，但 C 一万八千项要两百秒，固定 120 s 预算照样到点——**调用报 timeout，后台那条线程还在删，最后盘上确实空了**。这是最难查的一类假账：界面说没清成，回收站是空的。所以预算必须跟项数走（CI5），「清了一部分」也必须单独成一档（CI1）。

同时改掉两句把病因说死的话：`binBlockedHint` 不再写「安全软件会拦程序化清空」，改成「在资源管理器里右键清空是另一条路；调用卡住时重启 Dockio 再试」；台账 note 里 `skipped` 单独一句「没轮到：…」，不再混进「没清成（…）」。

包 `Dockio_5.5.10_x64-setup.exe` 28,506,773 B（sha256 `D4C9204D…8FDAB9`）、`build-chain` 哨兵四行全 0、`ALL_ELAPSED=391`。

## 批 CJ（5.6.x）· 全功能对账：看着有、其实是空的

起因：功能加得快，不少页面只做过单页截图，没做过「目的 → 后端 → 入口 → 状态」的逐项对账。这一轮把已装 5.6.1 的 6 个页面、28 张工具卡、5 个硬件页签逐一打开读实际文字，空读数用系统命令与直调后端命令复核，确认 9 处真问题：6 个界面因 WMI 认证缺失整块空手却写成「未检测到」；2 个工具前端参数名传成 snake_case 一点就报错；服务列表启动类型与路径字段全空；磁盘水位守卫多出幽灵盘；搜索索引 edb 0 B 冒充读数。报告见 `docs/audit/feature-audit-2026-12-31.md`。

| ID | 内容 | 出口 | 状态 |
| --- | --- | --- | --- |
| CJ1 | 全功能对账：39 个界面逐项表 + 9 条缺陷明细 | 报告 `docs/audit/feature-audit-2026-12-31.md`；机侧收到 0 条未捕获异常 | 已完成 5.6.1（本轮） |
| CJ2 | 后端：WMI 六件套（installed_updates / network_shares / monitors / memory_modules / disk_drives / graphics_adapters）+ sensors ACPI 回退——ConnectServer 后补 CoSetProxyBlanket（RPC_C_AUTHN_WINNT + RPC_C_IMP_LEVEL_IMPERSONATE）；循环先处理 returned 条再判 hr，WBEM_S_FALSE 收尾、其它错误上抛不再吞成空列表 | 六条命令真机返回条数与系统一致（9 共享、4 条 KB、显卡、内存条、显示器、物理磁盘）；`Next` 返回 S_FALSE 且 returned>0 时结果仍在。**已做**：七处收口为一个 `modules::wmi::query`（设毯 + 先读后判 + WmiRows 保住 COM 房间，行先于 CoUninitialize 释放——反过来真机 0xC0000005）；真机读数 共享 9 / 更新 4（KB5143899 等）/ 显示器 3 / 内存条 4 / 物理盘 6 / 显卡 3（RX 5700 XT + 2 虚拟）/ ACPI 热区 1（27.9°C）；`cargo test` 576 passed（新增 2 条真机 WMI 用例）、`npm run gate` 绿 | 已完成（待发版） |
| CJ3 | 前端：`largeFilesScan` 参数名改 `minBytes` / `olderDays` | 点「扫描」不再报 invalid args，能出进度与结果。**已做**：`src/bridge/tauri.ts` 传 `{ roots, minBytes, olderDays }`；`npm run typecheck` 绿；dev 版真机（离屏 1440×900）点工具卡 → 大文件扫描 → 点「扫描」：界面出「命中 0 个 · 合计 0 B · 扫过 9286 个文件 · 410 ms」与卷内目录条形图，无报错 | 已完成（待发版） |
| CJ4 | 前端：`findDuplicates` 参数名改 `thresholdBytes`；并加静态探针拦 invoke 参数键 snake_case（200 处只此两处） | 点「扫描」能出结果；探针能红。**已做**：`tauri.ts` 改传 `{ thresholdBytes }`；新增 `scripts/probe_invoke_args.cjs`（TS AST 扫 `src/**/*.{ts,tsx}` 的 `invoke` 调用，实参对象字面量顶层键带 `_` 即红；`--self-test` 坏样例报 2 条/好样例 0 条），接入 `probe:invoke` 并进 `gate`。读数：修前 `invoke` 201 处中命中 1 处（`tauri.ts:1745 find_duplicates threshold_bytes`）→ 修后 0 处、非字面量实参 0 处；dev 版真机点「扫描」（阈值 1 MB）出「共 10 组重复（已扫描 9286 个文件，多余副本约 390 MB）」，无报错 | 已完成（待发版） |
| CJ5 | 后端：`service::query` 的 QueryServiceConfigW 改成先取 needed 再开缓冲（缓冲只给结构体大小时 err=122、needed=326 实测） | 服务页签启动类型与路径不再全「未知」；「禁用自启」只在可改的行亮。**已做**：新增 `service::read_config`（先 `QueryServiceConfigW(None,0)` 取 needed，按指针宽度对齐开缓冲重取，遇 122 按新 needed 重试最多 3 次）；`query()` 改用它；新增真机用例 `query_reads_real_service_config`（对照 `sc.exe qc`：RpcSs=auto/`svchost.exe -k rpcss -p`、Spooler=auto/`spoolsv.exe`）。读数：331 条服务，unknown=1、empty_path=1，唯一一条是 McmSvc（`sc.exe qc McmSvc` 非提权回 Access denied 5，属 ACL 预期）；dev 版真机滚完服务页签全表：0 行「未知」（仅 McmSvc 一行未知，与后端一致），无开关的只有「系统关键」徽标行；`cargo test` 577 passed / 0 failed、`npm run gate` exit 0 | 已完成（待发版） |
| CJ6 | 前端：磁盘水位守卫 `pickable` 比对前归一根格式（「C:」对「C:\」） | 守卫卡不再出现「C:（现在读不到）」幽灵行。**已做**：`DiskGuardCard.tsx` 新增 `rootKey`（去尾斜杠 + 大写，与后端 `disk_guard::normalize_root` 同口径），`pickable` 比对、勾选态、勾/取消、`dirty` 判定全按归一键，草稿里的盘符统一存归一值。dev 版真机读数：守卫卡勾选项 C:\~G:\ 五项、C 已勾（`data-dg-roots="C:"`），无幽灵行；勾 D 盘 → `data-dg-roots="C:,D:"`、保存按钮亮；取消 → 回 `C:`、保存按钮灭；`npm run typecheck` 绿、`npm run gate` exit 0 | 已完成（待发版） |
| CJ7 | 后端/前端：搜索索引 edb 大小读不到时给「读不到（需管理员）」状态，不落 0；规则评估按没量到处理 | 非提权仪表盘不再出现「Windows.edb 0 B」；规则不再按 0 判。**已做**：`search_index/mod.rs` 的 `edb_size_bytes` 改 `Option<i64>`（`edb_path()` 抽出，读不到回 `None`），新增单测 `edb_size_is_none_when_unreadable_never_zero`；`core/scheduler.rs::collect_metrics` 改 `.ok().and_then(\|i\| i.edb_size_bytes).unwrap_or(-1)`，走既有「metric<0 = 量不到」分支（`rule_state.rs:69`）；`tauri.ts` 类型改 `number \| null`；`Dashboard.tsx` 搜索索引卡 `null` 时显示 `—` + 「读不到（需管理员）」（中英词条 `dashboard.indexSizeUnreadable`）。dev 版真机（离屏 1440×900）仪表盘卡读数：`data-index-size="unreadable"`，卡面「Windows.edb · — · 读不到（需管理员）」+「已索引 1013643 项」；`cargo test` 578 passed / 0 failed、`npm run gate` exit 0 | 已完成（待发版） |
| CJ8 | 前端：剪贴板空内容时中文界面不再显示英文原文 `no text on clipboard` | 中文显示本地化文案，英文界面不变。**已做**：`clipboard/mod.rs` 的 `ClipboardText.error` 改 `code`（`no_text` / `cannot_open` / `cannot_lock`），不再回英文原文；`tauri.ts` 类型同步改 `code`；`Tools.tsx` 新增 `CLIP_READ_FAIL_CODES` + `clipFailureText()` 按码查 `tools.clipErr.*`（与 `svcFail` 同套路），删旧 `clipNoText`；中英新增 `tools.clipErr` 四条。dev 版真机读数：清空剪贴板 → 点「读取剪贴板」→ `[data-clip-fail="no_text"]` 显示「剪贴板中没有文本（图片或文件不会列入）」；有文本时显示原文并进历史（本次会话历史 1 条）、无失败节点；`cargo test` 578 passed / 0 failed、`npm run gate` exit 0 | 已完成（待发版） |
| CJ9 | 前端：磁盘占用分析换统一 DetailHeader（返回 + 分类徽标），去掉「返回工具列表」 | 与其它 27 个详情页同一头部。**已做**：`DiskUsageView.tsx` 与同病根的 `WslView.tsx`（审计漏列，同是 `PageHeader` + `tools.back` 自写头部）一起换 `DetailHeader`（`groupOfView("diskUsage")` / `groupOfView("wsl")`），返回收进面包屑，盘符选择/扫描、刷新留在 action；删双语死键 `tools.back`；`probe_receipt_blocked.cjs` 的子视图名单从手写 3 个改为扫 `src/components/*.tsx` 里所有带 `onBack` 的视图（5 个），旧版 `DiskUsageView.tsx` 回放探针报 4 条红（exit 1），新版绿。dev 版真机读数：磁盘占用分析 `.detail-head` 在、`.detail-back`=「实用工具」、徽标「清理与空间」、标题「磁盘占用分析」、无「返回工具列表」，点返回回网格；WSL 页同样 `.detail-head`、徽标「清理与空间」、标题「WSL 空间与备份」、action 仅「重新读取」；`npm run gate` exit 0 | 已完成（待发版） |
| CJ10 | 后端：删掉注册了但前端无调用的 `query_fan_channels`（现行是 `fan_channels`） | 命令表减一，主程序可编译可测。**已做**：删 `bridge::query_fan_channels` 与 main.rs 注册，连带删只被它用的 `sensors::run_sidecar_channels`（`service_channels` 注释同步去掉「一次性提权旁路」）；`probe_invoke_args.cjs` 新加命令表双向对账（main.rs `generate_handler!` 注册 ↔ 前端 `invoke("…")` 字面量，注册未调用 / 调用未注册都红），回放旧 `bridge::query_fan_channels` 注册报「死命令」exit 1。读数：注册 201 条 / 前端调用 201 条、注册未调用 0 / 调用未注册 0；`cargo build` 0 警告、`cargo test` 578 passed / 0 failed、`npm run gate` exit 0；dev 版真机监控页风扇卡 `data-fan-service="running"`，NCT6797D 通道转速与曲线正常显示 | 已完成（待发版） |
## 批 CL（5.7.1）· 界面说明性文本收进带圈问号

界面上的说明性长句压掉了页面信息密度，这一批统一收口：无必要的删掉，有必要的收进带圈问号按钮，悬停、键盘聚焦或点击才显示；状态、错误、动作、数据值、动态业务结论与不可逆安全警告保持常显。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| CL1 | 新增通用 `HelpTip` 组件与样式、双语 `common.help`，全应用（主页面、工具详情、设置、流量监控、清理计划/检查/趋势）说明文本逐处收口并删除孤立词条 | 悬停/聚焦/点击显示、离开/失焦/Esc/滚动关闭；常显内容不误删；`npm run typecheck` / `i18n:check` 绿 | 已完成 · 79 个源文件；i18n 叶键 zh 2783 / en 2783，缺 0、单侧 0、孤立 73 全部声明覆盖；`npm run gate` 全绿（R1–R7 79 文件） |
| CL2 | 门禁、构建与界面取证：前端构建、多宽度布局审计、真指针悬停截图 | width-audit 两宽度六页全 PASS；HelpTip 气泡真实出现并在移出后关闭；截图原图过目 | 已完成 · `npm run frontend:build` 绿；width-audit 12 组 PASS（1440×900 / 1024×700，tools/cleanup/settings/dashboard/rules/network-ports）；CDP 真指针：tools 29 个问号、气泡「快速扫描大文件，释放磁盘空间」；settings 3 个问号；cleanup 1 个问号，移出均关闭；截图 3 张过目 |
| CL3 | 5.7.1 发版：版本号、发行说明、官方打包链、通道发布、tag/Release、资产回填与交付 | 官方包真机可装、通道自检绿、Release 双资产、更新日志口径绿 | 已完成 · 提交 `6b9ccbd`、tag `v5.7.1`；官方打包链 SIDECAR/TEST/GATE/BUILD 全 0、ALL_ELAPSED=437，cargo test 615 passed · 0 failed · 64 ignored；官方包 `Dockio_5.7.1_x64-setup.exe` 28,669,046 B，sha256 `8FEE08E32588F2FD5985A4881B2C939AB0464A58C8556F6A094280BDBC95474E`，`.sig` 436 B；静默安装 exit 0、安装版 FileVersion 5.7.1；安装版 WebView2 CDP 实测工具网格 29 个问号，悬停首卡气泡「快速扫描大文件，释放磁盘空间」，移出关闭；`publish.ps1` 推 stable/test 至 5.7.1，`check_channel.ps1 -Exe` 两通道 GET 200 · 28,669,046 B · sha256 一致 · 签名 324 字符；Release `v5.7.1` 非草稿非预发布，双资产 exe + sig；交付 zip 28,658,634 B，zip sha256 `6F82B7FA8DB97E4AA6F5302FCF2D9362D23F2BC14EE18B0A5B2D38F9CA80A5FF`，四次上传 GET 200 字节与 hash 一致 |
| CL4 | 本轮临时文件永久清理与双向核实 | `E:\cargo-target\dockio\tmp\wa-help`、`help-shots`、`key-hints.txt`、`text-audit` 等清单为空 | 已完成 · 永久删除 `deliver-5.7.1`、`help-shots`、`text-audit`、`wa-help`、`build.log`、`cl-build-console.log`、`gate.log`、`key-hints.txt`、`sentinel.txt`、`sidecar.log`、`test.log`，删后 `E:\cargo-target\dockio\tmp` 计数 0 |

## 批 CM（5.8.0）· 流量监控通知渠道二期：系统通知 / 托盘角标 / 通知中心保留 / Webhook

5.7.0 发布时把系统通知、托盘角标、通知中心保留和远程 Webhook 留到下一版；这一批把四个渠道从设置里的占位改成真实落点，并把「通知中心保留」定义为通知记录与已读状态跨抓包会话、跨重启持久化保存。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| CM1 | 后端设置：`NotifySettings` 增加 `webhook_enabled` / `webhook_url`，校验只接受 http/https、无凭据、无空白、长度 ≤2048，启用时必须填 URL；`TrafficManager` 保存 AppHandle 与通知中心加载标记，通知日志支持恢复、未读计数与按 seq 取新事件 | 读写回环 + 坏 URL 拒绝单测；旧设置文件缺字段回默认 | 已完成 · `settings.rs` 新增 `webhook_validation_accepts_http_urls_and_rejects_bad_schemes`；`notify.rs` 新增保留/恢复/持久化单测；`cargo test traffic::` 42 passed / 0 failed |
| CM2 | 后端渠道派发：新事件按开关派发原生系统通知（按语言格式化真实触发事实）、更新托盘未读红点与 tooltip（关闭渠道恢复基础图标）、落盘/删除通知中心记录、异步 POST Webhook JSON（8 秒超时、不跟随重定向） | 本机回环 HTTP 收到真实 POST JSON；通知中心重载后记录与已读状态仍在；清空删除落盘文件；托盘图标单测红点像素 | 已完成 · `webhook_posts_real_json_payload_when_enabled`、`notification_center_command_round_trip_survives_reload_and_clears`、`badge_icon_adds_red_dot_without_changing_size` 均过；`init_channels` 在 main setup 挂入 |
| CM3 | 前端：通知设置面板四个渠道全部改为真实开关，Webhook 行加开关与 URL 输入（失焦/Enter 保存，非法 URL 当场提示并回滚），移除「二期」徽标与占位样式；清理旧 i18n 键并补新文案 | 1440×900 / 1024×700 mock 渲染，四渠道 + Webhook 控件齐全无「二期」；`i18n:check`、`typecheck` 绿 | 已完成 · `TrafficNotifySettingsPanel.tsx` + bridge 类型 + `main.css` + 中英词条；两张原图已出，控件齐全无截断；`i18n:check` 绿（zh/en 2784、引用 2202、缺 0、孤立 73 全声明覆盖） |
| CM4 | 门禁、构建与真机取证：`npm run gate`、`frontend:build`、`build-chain.ps1` 官方打包链、装机版验证系统通知/托盘角标/通知中心/Webhook | 全绿；装机版真机触发事件并核验四个渠道 | 已完成 · 官方打包链 SIDECAR/TEST/GATE/BUILD 全 0、ALL_ELAPSED=516，`cargo test` 622 passed · 0 failed · 64 ignored；官方包 `Dockio_5.8.0_x64-setup.exe` 28,686,060 B，静默安装 exit 0、安装版 FileVersion 5.8.0；装机版真机喂合成 PCAP 触发阈值/收藏/新协议 3 条事件：Windows 通知中心查到 Dockio 3 条 toast，Webhook 本机回环收到 1 次 POST JSON（3 事件），托盘快照 badged=true / tooltip「Dockio · 流量监控 3 条未读」，通知中心落盘 3 条；重启后记录与已读状态保留、未读 2、标全部已读后红点消失 tooltip 回 Dockio、清空删除落盘文件；测试后已恢复原 `traffic-settings.json` 并删除测试落盘文件 |
| CM5 | 5.8.0 发版：版本号、发行说明、通道发布、tag/Release、资产回填与交付 | 官方包可装、通道自检绿、Release 双资产、更新日志口径绿 | 已完成 · 提交 `5637ab2`、tag `v5.8.0`；`check_release_notes.cjs` 绿；`publish.ps1` 推 stable/test 至 5.8.0；`check_channel.ps1 -Exe` 两通道 GET 200 · 28,686,060 B · sha256 `ED016CB0F30CEF21FC2818F2538BD6486E8E0AC64A12E141721720BE3F6D9CDC` 一致 · 签名 324 字符；Release `v5.8.0` 非草稿非预发布，双资产 exe + sig；交付 zip 28,675,187 B、sha256 `BEBCB3155962CFDC765FDD9D43730640EFDEBCDEE1CEB695F29BD3727C346F4F`，上传后 GET 200、字节与 hash 一致；两张通知设置页截图上传 GET 200 与本地 hash 一致 |
| CM6 | 本轮临时文件永久清理与双向核实 | `E:\cargo-target\dockio\tmp` 本轮机用文件清单为空 | 已完成 · 永久删除 `cm-ui`、`cm-verify`、`build-cm-console.log`、`build.log`、`gate-cm.log`、`gate.log`、`sidecar.log`、`sentinel.txt`、`test-cm.log`、`test.log` 及 `%TEMP%` 下本机测试目录，删后复核临时目录清单为空 |

## 批 CN（5.8.1）· 关掉 WebView2 自带的右键菜单

5.8.0 装机版里右键界面仍会弹出 WebView2 自带的浏览器菜单（后退/刷新/打印等）。排查确认：`src-tauri/src/main.rs` 的 setup 只处理了窗口尺寸与托盘，从未设置 WebView2 的 `AreDefaultContextMenusEnabled(false)`（wry 默认值为 `true`）；前端也没有 `contextmenu` 捕获兜底。本批按全局 WebView 右键口径补齐：原生设置关掉并读回日志，前端捕获兜底，真机右键验证无原生菜单后再出补丁版。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| CN1 | 后端：新增 `platform::webview::disable_default_context_menus`，对启动时所有 webview 窗口调用 `SetAreDefaultContextMenusEnabled(false)` 并读回 `AreDefaultContextMenusEnabled` 记日志；前端 `main.tsx` 增加捕获阶段 `contextmenu` 兜底 `preventDefault()` | 已完成 · 5.8.1：`cargo test` 622 passed / 0 failed；`npm run gate` exit 0；官方 build-chain TEST/GATE/BUILD 全 0（425s）；装机版 `C:\Program Files\Dockio\dockio.exe` 版本 5.8.1；启动日志读回 `default context menu disabled (AreDefaultContextMenusEnabled readback=false)`；真实鼠标右键界面无原生菜单，证据截图 GET 200 / image/png / 852,641 B 且 sha256 `05C1B98A40FC93408B990EE96739D4F469744A388B230A3F3988E927C6FB1311` 一致 | 已完成 |
| CN2 | 5.8.1 发版：版本号、发行说明、官方打包链、装机验证、通道发布、tag/Release、资产回填与交付上传核验 | 已完成 · 5.8.1：官方 build-chain `SIDECAR_EXIT=0 / TEST_EXIT=0（622 passed / 0 failed）/ GATE_EXIT=0 / BUILD_EXIT=0 / ALL_ELAPSED=425`；安装包 28,675,315 B，sha256 `EFE79F33A870850145EDF2C4BFA17595A43AC84D899EAD98ADE6EE1BDABE83EC`，静默安装后 `C:\Program Files\Dockio\dockio.exe` 版本 5.8.1；`check_channel.ps1 -Exe` 两通道清单 5.8.1、GET 200、字节与 sha256 一致、signature 解码 324 字符；tag `v5.8.1`（提交 `0f023dc`）+ Release `Dockio 5.8.1` 非草稿非预发布双资产；交付 zip 28,664,434 B、sha256 `E6519B23EA5D542C7B194F6062D704D80BDADD92D44C936552B4073B8757F89D`（内层 exe 28,675,315 B、sha256 `EFE79F33…B83EC`）GET 200 / application/zip / 字节与 hash 一致 `https://aka.doubaocdn.com/s/Ep67sniQRU`；截图 `https://aka.doubaocdn.com/s/cVj53imU0d` GET 200 / image/png / 852,641 B / sha256 `05C1B98A40FC93408B990EE96739D4F469744A388B230A3F3988E927C6FB1311` | 已完成 |
| CN3 | 本轮临时文件永久清理与双向核实 | 已完成 · 5.8.1：删前列清单（E `tmp` 7 项含 `ctemp` 544 文件、C `Temp\dockio-*` 23 目录、EBWebView 186 文件）；用 `[IO.Directory]::Delete` / `[IO.File]::Delete` 永久删除后双向核实 `E_tmp_remaining=0`、`C_temp_dockio_remaining=0`、`EBWebView_exists=False`、`dockio_proc=0`；交付 zip 与截图已上传核验，本地副本已清空 | 已完成 |

## 批 CO（5.8.2）· 仪表盘顶部常用工具一行

用户要求：仪表盘顶部增加一行常用工具，左边显示最近使用的 3 个工具，右侧用户可自定义，整条只占一行高度；每个工具在合适的位置提供自绘右键菜单。右边自定义最多 3 个，与左侧 3 个对齐，窄窗 1024 下一行放得下；最近使用顺序与自定义列表落盘到设置，不改变提权选择。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| CO1 | 后端：`AppSettings` 新增 `tool_recent`（最近使用倒序、上限 32、旧 `tool_use` 首次按次数迁移一次）与 `quick_tools`（自定义固定顺序、去重上限 3）；`bump_tool_use` 同步维护最近顺序；新增 `set_quick_tools`、`forget_recent_tool` 独立写路径，不触发 `elevation_chosen`，并加纯函数单测 | `cargo test` 新单测覆盖最近去重前移/上限、自定义去重截断、旧计数迁移与删除后不回流；`cargo check` 无警告 | 已完成（`cargo test` 626 passed / 0 failed，5.8.2 工作区） |
| CO2 | 前端：仪表盘 PageHeader 下新增单行常用工具条，左侧「最近使用」3 个、右侧「自定义」最多 3 个 + 添加选择器；工具胶囊支持打开，右键菜单按区域提供打开 / 固定到常用 / 从常用移除 / 从最近使用移除 / 左移 / 右移；`app.store`、`tauri.ts`、中英词条与 mock 同步 | 单行高度固定 48px；最近 3 与自定义 3 互操作可用且落盘；菜单可键鼠操作、Esc/点外关闭；中英词条完整无孤立；typecheck/i18n 绿 | 已完成（`npm run gate` 全绿，`DashboardQuickTools.tsx` + store/bridge/i18n/mock 落地） |
| CO3 | 门禁与界面取证：`npm run gate`、`frontend:build`、width-audit（1440×900 / 1024×700 dashboard）、mock 渲染与真实右键菜单交互回放 | 门禁全绿；width-audit dashboard 两组 PASS（无裁切/溢出）；打开最近 3 与自定义 3、右键菜单项、添加/移除/排序与最近更新回放有读数；明暗与两宽度截图过目 | 已完成（width-audit 10 组 PASS 含 quick-long；CDP 28 项 PASS；明暗 1440/1024 截图过目） |
| CO4 | 5.8.2 发版：版本号、发行说明、官方 build-chain、装机验证、通道发布、tag/Release、交付上传核验 | 官方打包链全 0；装机版版本 5.8.2 与常用工具行/右键菜单实测；两通道 5.8.2 自检绿；Release 双资产；发行说明口径绿；交付 zip GET 200 与 hash 一致 | 已完成 · 5.8.2（发布提交 `52ba1b0`，tag `v5.8.2`）：官方 build-chain 三次重跑收尾 `SIDECAR/TEST/GATE/BUILD_EXIT=0`，`ALL_ELAPSED=410`；`cargo test` 626 passed / 0 failed / 64 ignored；gate 全绿；官方 NSIS 包 `Dockio_5.8.2_x64-setup.exe` 28,689,482 B，sha256 `2D8FF2AD78A70136F2F4AA0023CCFF96E4DDA974F4413AD736E5AD1EFC560034`，签名 436 B；静默安装 exit 0，安装版 FileVersion 5.8.2；WebView2 CDP 真机 19/19 PASS（旧 `tool_use` 首次按次数迁移、最近 3 队首写回、选择器内部滚动不误关、选满 3/3 上限与禁用、自定义右移/取消固定/从最近固定、最近移除不回流、左键直达详情、`elevation_chosen` 不变、1320 与 1024 窗均单行 48px 且六名完整）；stable/test 通道 `check_channel.ps1` 均 5.8.2、GET 200、28,689,482 B、sha256 一致；GitHub Release `v5.8.2` 非草稿非预发布、含 exe+sig；交付 zip 28,678,606 B，外层 sha256 `A2BDCB02E1F93500E1A7A11DEE4C73324E95D5820E7C4E8571CC99D882A93845`，内层 exe sha256 `2D8FF2AD78A70136F2F4AA0023CCFF96E4DDA974F4413AD736E5AD1EFC560034`，CDN GET 200 / `application/zip` / 字节与哈希一致 |
| CO5 | 本轮临时文件永久清理与双向核实 | 删前列清单；永久删除（不走回收站）；`E:\cargo-target\dockio\tmp` 本轮机用文件为空、C `Temp\dockio-*` 清空并复核 | 已完成 · 删前 `E:\cargo-target\dockio\tmp` 146,326,646 B（co-cdp/co-ui/co-width/ctemp/deliver 与 5 个日志）；`[IO.Directory]::Delete` 后 `tmp_exists=False`；C `Temp\dockio-*` 3 个目录清空后 `ctemp_left=0`；`EBWebView` 删除后 `webview_exists=False`；`C:\Users\Tyler Zhang\.doubao\sandbox_trash\6a4a8da02268ef7e8b75966bbd161f0b` 内 5,355 项与 `.global-cache-journal` 被占用/拒绝访问，按规则说明后保留，残留 3,353,832,688 B、1 项未清；C 盘可用 65.07 GB |

## 批 CP（5.8.3）· 高信息密度工具改表与自绘右键菜单

用户要求把已安装程序、进程、服务等信息密度高的工具从卡片列表改成紧凑表格，缩短列表长度，并按各工具的实际能力补上自绘右键菜单；本批统一密集表格样式与菜单组件，先落工具页，不改后端命令。

| ID | 内容 | 出口判据 | 状态 |
| --- | --- | --- | --- |
| CP1 | 通用密集表格样式（36px 行高、30px 表头、固定列对齐）与共享 `ContextMenu` 组件（portal、视口夹取、Esc/点外/滚动关闭、键盘方向键） | 样式只用现有设计令牌；组件可供 Tools 与子视图复用；typecheck 绿 | 已完成 |
| CP2 | 已安装程序改密集表格（名称/版本/发布者/大小/范围/操作），卸载确认不绕过二次确认；右键菜单提供检查残留、卸载…、复制名称/安装路径/卸载命令，残留明细行提供复制路径 | 原搜索、刷新、残留扫描展开、回执与删除全部保留；右键动作走真实后端；1024 宽无横向溢出 | 待验收 |
| CP3 | 进程与服务改密集表格：进程列为名称/PID/线程/内存；服务列为显示名/服务名/状态/启动类型/操作并保持虚拟滚动（行高 36）；两者右键菜单 | 进程结束确认分级仍走 `EndProcessConfirm`（右键不绕过风险确认）；服务启停走原选中确认条、自启开关走原确认口径；复制名称/PID/路径可用 | 待验收 |
| CP4 | 启动项、防火墙作用域与规则、命名空间扩展、右键菜单项、托盘图标改密集表格并补右键菜单 | 各页保留原有筛选/开关/回执/确认；右键菜单按能力提供启用禁用、移除、查看规则、复制字段；1024 宽不裁切 | 待验收 |
| CP5 | 已有密集表的工具补齐右键菜单与表头统一：计划任务、电源方案、环境变量、字体、用户配置文件、已安装更新、硬件五页签、大文件、WSL、系统占用 | 行高统一到 36px（虚拟表同步常量）；右键菜单提供对应真实动作或复制字段；无虚构动作 | 待验收 |
| CP6 | 门禁、构建与真机取证：`npm run gate`、`frontend:build`、width-audit、安装版 CDP 真实右键与行高/无裁切读数、明暗截图 | 门禁与构建全绿；多宽度审计通过；安装版真实右键弹出对应菜单，截图原图过目并上传核验 | 待开工 |
| CP7 | 5.8.3 发版：版本号、发行说明、官方 build-chain、装机验证、通道发布、tag/Release、交付上传核验 | 官方打包链全 0；装机版实测；两通道 5.8.3；Release 双资产；发行说明口径绿；交付 zip GET 200 与 hash 一致 | 待开工 |
| CP8 | 本轮临时文件永久清理与双向核实 | 删前列清单；永久删除（不走回收站）；本轮机用临时文件清单为空 | 待开工 |