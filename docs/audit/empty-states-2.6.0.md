# 空态清点 · 2.6.0

判据只有一条：**这一屏没有数据时，用户知道下一步做什么，且那一步在这一屏就能点到。**
只有文案、没有可点的东西，不算有出口；有出口但不在这一屏（要回别的页），记为「半出口」。

清点范围：工具网格的 28 张卡（硬件六视图在网格里合成一张，各自算一行）。

## 一、就地出口（空态旁边就有按钮）

| 卡片 | 空态文案 | 出口 | 证据 |
| --- | --- | --- | --- |
| 大文件 | `tools.lfEmpty` / `lfTreeScopeEmpty` | 门槛与大小/年龄就在同一卡内，调完即重扫 | 门槛控件同卡 |
| 磁盘占用 | `tools.duEmptyHint` | 「开始扫描」（卡头主按钮） | `DiskUsageView` 的 `duScan` |
| 清理计划 | `tools.cpNoPlans` | 「新建计划」 | 同卡主按钮 |
| 清理日志·对账 | `tools.crEmpty` | **本轮补**「去看清理计划」 | `crGoPlans` |
| 防火墙·规则筛选 | `tools.fwRuleEmpty` | **本轮补**「清除筛选」（仅当筛选非空） | `fwRuleClearFilter` |
| 清理趋势 | `tools.caNoPlans` | 「去清理计划页建一条」+ 跳转 | `CleanupTrend` |
| 体检/规则 | `rules.emptyRule` | 「新建规则」 | 同类主按钮 |
| 排除规则 | `tools.skEmpty` | 就在配置行内，可直接加 | `CleanupSkipRules` |

## 二、卡头刷新即出口（空表格上方一直有刷新）

| 卡片 | 空态文案 | 出口 |
| --- | --- | --- |
| 重复文件 | `tools.dupEmpty` | 卡头刷新/重扫 |
| 卸载残留 | `tools.uninstallEmpty` | 卡头「刷新」(`tools.uninstallRefresh`) |
| 进程 / 服务 | `tools.processesEmpty` / `svcEmpty` | 卡头刷新 |
| 网络适配器 | `tools.adapterEmpty` | 卡头刷新 |
| 网络诊断 | `tools.netdiagEmpty` | 卡头「开始诊断」 |
| 网络共享 | `tools.networkSharesEmpty` | 卡头刷新 |
| 防火墙 | `tools.fwEmpty` | 卡头刷新 |
| 开机启动 | `tools.startupEmpty` | 卡头刷新 |
| 右键菜单 | `tools.menuEmpty` | 卡头刷新 |
| 此电脑图标 | `tools.nsEmpty` / `nsThirdPartyEmpty` | 卡头刷新 |
| 硬件六视图 | `sysEmpty` `disksEmpty` `diskDrivesEmpty` `memoryModulesEmpty` `graphicsEmpty` `monitorsEmpty` | 卡头刷新（页内切 tab 不动数据） |
| 任务 / 电源 / 环境变量 / 字体 / 更新 / 配置文件 | `tasksEmpty` `powerEmpty` `envEmpty` `fontsEmpty` `updatesEmpty` `profilesEmpty` | 卡头刷新 |
| 系统垃圾 / 清理日志 | 卡内扫描/时间范围切换 | 卡头与筛选 |

## 三、说明性空态（本来就没有可做的事，写清原因即可）

| 卡片 | 文案 | 为什么不需要动作 |
| --- | --- | --- |
| WSL | `tools.wslEmpty`「本机没有已安装的 WSL 发行版」 | 装不装 WSL 不归这个工具管，给了按钮也是错的入口 |
| 托盘 | `tools.trayEmpty`「暂未记录托盘图标」 | 有图标才记录，空就是没发生 |
| 删不掉清单 | `tools.ftEmpty`「最近没有删不掉的项」 | 空是好事，不该催用户做事 |
| 回收站 | `dashboard.binEmpty` | 空是好事，卡头有刷新 |
| 单实例回执 | `settings.instancePrevEmpty` | 说明上上次没有合并发生 |
| 计划预检 | `tools.pfEmpty` | 表单提示：没勾动作就跑不出结果 |
| 系统垃圾档位 | `tools.junkKeepEmpty` / `cpDaysEmptyMeans` | 输入区说明，不是空表 |
| 磁盘守卫 | `tools.dgRootsEmpty` / `dgSpellEmpty` | 配置校验与状态标签 |

## 四、本轮改动

- `tools.crEmpty`：原来只有一句「到点跑过之后这里会摆出来」，看完不知道要干嘛。补「去看清理计划」按钮（`onGoPlans` 由 `CleanupLogView` 透传，Tools 已有这个出口）。
- `tools.fwRuleEmpty`：空有两种成因——筛选挡住、或本来没规则。前者不给一键清空，用户只能猜自己输错了。补「清除筛选」，仅在筛选非空时出现。

## 五、没做（附理由）

- 给「说明性空态」也塞按钮：会变成假出口（点了没结果），比没有更差。
- 给新用户自动跑扫描：扫描是重活（大文件与磁盘占用会读满盘），不能一进页面就替用户跑。
