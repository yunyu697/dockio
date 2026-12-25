# B5 真机验收：提权重启 / 更新后重启 / UAC 真装

排期里唯一零实测的一段，也是唯一必须有人在机器前确认的一段。三项都发生在
「UAC 弹窗被点掉」的那一瞬间——单测验不到，探针也验不到，能验的只有事后留下的账。

证据只有三样，缺一样就是没测过：

| 证据 | 位置 | 说明 |
| --- | --- | --- |
| 启动台账 | `%LOCALAPPDATA%\com.dockio.desktop\instance.origins.log` | 每行 `<ms>\t<来源>`；来源 `elevated` / `update` 就是这两件事的物证 |
| 运行台账 | 同目录 `instance.runs.log` | `E <ms>\t<结束原因>`，旧进程以 `elevated` / `update` 收尾 |
| 安装形态 | 注册表 `…\Uninstall\Dockio` 的 `DisplayVersion` + `InstallLocation` | 版本对不对、是不是装进 `Program Files`（机器级＝真的过了一次 UAC） |

> 台账在 **Local** 那份 app data 目录（Rust 侧 `instance_dir` 取的是 `LOCALAPPDATA`），
> 设置、指标那些 json 在 Roaming。读取器两个都看，Local 有就认 Local。

一键读证据：

```powershell
npm run probe:instance -- --expect 1.5.0-Alpha6
npm run probe:instance -- --expect 1.5.0-Alpha6 --expect-all   # 三项任缺即 exit 1
```

脚本只读磁盘，不启动 Dockio、不弹窗、不动前台。

## ⑯ UAC 真装一次

**步骤**

1. 确认当前装的是哪个版本：`npm run probe:instance`（会打印「已安装」一行）。
   B5 开始时本机是 `1.0.6-Alpha6`（2026-12-09 装的），远落后于仓库版本。
2. 运行 `Dockio_<版本>_x64-setup.exe`，在 UAC 弹窗上点「是」。
3. 装完等 Dockio 自己起来，然后关掉它。

**判据**

- 注册表 `DisplayVersion` 等于目标版本，且 `InstallLocation` 指向 `C:\Program Files\Dockio`。
- `%APPDATA%\com.dockio.desktop` 里的 `settings.json` / 台账仍在（升级不是全新安装，
  用户数据不该被装丢）。

**失败分支**

- 版本没变：安装器被静默取消（UAC 被点「否」）或旧实例没退干净。先杀进程再装一次。
- 装到了 `%LOCALAPPDATA%\Programs\Dockio`：那是当前用户级安装，没走 UAC，
  ⑯ 不算通过。

## ⑭ 提权重启

**步骤**

1. 正常打开 Dockio（非管理员）。
2. 设置页点「以管理员身份重启」，在 UAC 弹窗上点「是」。
3. 新窗口起来后，确认标题栏/设置页显示的是已提权状态。

**判据**

- `instance.origins.log` 新增一行来源为 `elevated`。
- `instance.runs.log` 里上一块以 `E <ms>\televated` 收尾（旧进程是「换手」退出，不是崩溃）。
- 新进程没有走「重复启动被合并」那条路：`instance.runs.log` 里不该多出 `M …\tmanual`。

**失败分支**

- origins 有了 `elevated` 但 runs 没记 `E …elevated`：换手路径没记账，属于代码缺陷，要修。
- 弹了 UAC 点「否」：应当返回 `elevated: false` 且原窗口仍在（这是正确行为，不是失败），
  但不算测过 ⑭——要重来一次并点是。

## ⑮ 更新后重启

**步骤**

1. 装好 `1.5.0-Alpha6`（先完成 ⑯），并让它正常起过一次——交接标记是这个版本才会写的。
2. 从 Alpha6 走应用内更新到**下一版**（Alpha7），在 UAC 上点「是」。
   > 本机原先的 `1.0.6-Alpha6` 早于交接标记这个功能，从它升到 Alpha6 这一趟一定被记成
   > `manual`——那是正确行为。⑮ 必须有「旧版写过标记」这一端，所以只能 Alpha6 → Alpha7。
3. 安装器装完会自己把新版本拉起来，不要手动再去点图标。

**判据**

- `instance.origins.log` 新增一行来源为 `update`。
- `instance.runs.log` 上一块以 `E <ms>\tupdate` 收尾。
- 起来之后的版本号是新版本（不是又起了一遍旧的）。

**失败分支**

- 装完没有任何新进程：安装器没拉起（静默安装或被杀），⑮ 不算通过。
- 起来了但记成 `manual`：更新交接标记没读到。本批已把「只靠环境变量」改成
  「落盘标记 `instance.update-handoff`，读完即删、十分钟有效」，若仍记成 `manual`，
  先查这份文件在不在 `%LOCALAPPDATA%\com.dockio.desktop\` 下——不在就是更新器没写标记。

## 实测记录

### 2026-12-25（2.0.0）

| 项 | 结果 | 证据 |
| --- | --- | --- |
| ⑯ UAC 真装 | 通过 | `DisplayVersion = 2.0.0`、`InstallLocation = "C:\Program Files\Dockio"`（机器级） |
| ⑭ 提权重启 | 通过 | `origins` 有 `1798162937333 elevated`；`runs` 上一块以 `E 1798162937216 elevated` 收尾 |
| ⑮ 更新后重启 | **未通过** | 无 `update` 来源行；`runs` 里没有 `E …update` |

**归因更正（同一份日志推翻初判）**：初判写成「走的是手动装包」，错。真机证据是：应用里点了
「下载并安装」，是我们自己的代码把顺序写错了，交接标记永远等不到执行。

1. `%APPDATA%\com.dockio.desktop\settings.json` 里 `update_channel = "stable"`，走的就是应用内更新。
2. `%TEMP%` 里有 `Dockio-2.0.0-updater-ES23Uu`——tauri updater 的下载目录，双击安装包不会产生。
3. 应用日志 `%LOCALAPPDATA%\com.dockio.desktop\logs\Dockio.log`（UTC）逐行：
   `01:41:46 running on_before_exit hook` → `01:41:46 Executing updater "...\Dockio-2.0.0-installer.exe"
   with parameters: "/P /UPDATE /R /ARGS"` → `01:41:52` 已是新实例（本地 09:41:52）。

真根因：`update_install` 把三项副作用（`DOCKIO_HANDOFF` 环境变量、`mark_update_handoff()`、
`note_exit(ExitKind::Update)`）写在 `download_and_install(...).await` **之后**。插件在 install
阶段走 `on_before_exit` 钩子并 spawn 安装器，安装器随即结束旧进程，`.await` 之后的代码没有执行者。
于是新版本认不出「装完更新交接上来的」，记成 `manual`；旧进程那一块 `R` 也没收尾。
这不是用户走错路。

修法（2.0.1）：三项副作用移进 `download_and_install` 的第二个回调（下载完成、安装器启动之前），
尾部只留 `app.restart()` 兜底；`scripts/probe_receipt_blocked.cjs` 加判据——`mark_update_handoff`
与 `ExitKind::Update` 必须出现在同一个调用的 `.await` 之前，否则探针红。

结论：⑮ 需要一个**比当前安装版本更高的在线版本**，且必须从设置页点「下载并安装」。
`stable` 与 `test` 现在都是 2.0.0，所以下一步是发 2.0.1，再从 2.0.0 走一次应用内更新。

## 复验怎么走（2.0.4）

⑯ 与 ⑭ 已在 2.0.0 通过，不用重做。只差 ⑮ 一项：

1. 本机现在装的是 `2.0.1`（**含**交接修复的那一版），保持不动——这一条是关键：发起更新的版本必须已经含修复。
2. 设置页 → 检查更新 → 出现「发现新版本 v2.0.4」→ 点「下载并安装」→ UAC 点「是」（⑮ 复验，同时把 2.0.4 装上）。
   装完再点「设置 → 权限 → 立即重启并提权」→ UAC 点「是」（⑭ 复验，2.0.3 里留存已够长，两项证据能同时留住）。
3. 两件都点完再跑 `npm run probe:instance -- --expect 2.0.4 --expect-all`，`3/3` 才算过。

判定口径（四样缺一不算通过）：`instance.origins.log` 里出现 `update` 来源行；`instance.runs.log` 里旧进程那一块以 `E …update` 收尾；注册表 `DisplayVersion` 变成 `2.0.4`；应用日志里有 `Executing updater` 那一行（防止「安装失败留下标记、下次手动打开被记成更新」这种假通过）。

若这次的 `origins` 仍记 `manual`，先看应用日志里 `.await` 之前那段有没有执行——
按现有判据，探针绿了就代表写法是对的，那问题就落在插件回调时机上，需要换交接点（例如改由安装器
参数把来源带进去），不要再往「用户点错了」上归因。

### 2026-12-25 第二次（2.0.0 → 2.0.1，仍未通过）

版本装上了（`DisplayVersion = 2.0.1`），但 `origins` 最新是 `elevated`、`runs` 里没有 `E …update`。
日志：`Executing updater "...Dockio-2.0.1-installer.exe" with parameters: "/P /UPDATE /R /ARGS --elevated-restart"`。

两条都记在这里，都不是用户的问题：

1. **发起更新的是 2.0.0**。修复在 2.0.1 里，而更新动作由被替换掉的旧二进制执行。要验证
   更新链路的修复，发起更新的那一版必须已经含修复——2.0.0 → 2.0.1 只能验证 2.0.0，验证不了 2.0.1。
2. **`pick_launch_source` 让提权优先于更新**。安装器重启时带 `--elevated-restart`（提权设置要求
   新进程也提权），两个信号必然同时在，提权把更新盖掉——只要有提权设置，⑮ 就永远判不过。
   2.0.2 改为更新优先。
### 2026-12-25 第三次（2.0.1 → 2.0.2，⑮⑯ 通过）

`DisplayVersion = 2.0.2`；`origins` 出现 `1798166437091 update`；`runs` 里 10:14 那块以
`E 1798166432628 update` 收尾；日志有 `Executing updater "...2.0.2-installer.exe" /P /UPDATE /R /ARGS --elevated-restart`。
2.0.1 的交接顺序修复 + 2.0.2 的来源优先级修复，两条都验到了。

⑭ 此时变成 FAIL，但不是它没通过过：10:09 那次提权重启的收尾行 `E …elevated` 被 10:40 的
更新块挤出文件——`instance.runs.log` 只留 2 块。两项验收各自要一块不同的收尾记录，
只留两块就注定互相顶掉。2.0.3 把留存提到 10 块，⑭ 需在新版上重新点一次。
### 2026-12-25 第四次（2.0.2 → 2.0.3）

⑭ 通过（`origins` 11:31 `提权重启`，`runs` 里 11:29 那块以 `E …elevated` 收尾）、
⑯ 通过（`DisplayVersion = 2.0.3`），但 ⑮ 转红：10:40 那块 `E …update` 被 11:31 的新块顶掉。

真因不是留存常量——`start_run_log` 开新块时只把**上一块**写回（`blocks.pop()` 之后只 format
那一块），常量调多大文件里都只有两块。2.0.4 抽出 `roll_run_log` 按窗口带整段历史，
并补单测与探针判据。⑮ 需在 2.0.4 上再走一次应用内更新。
### 2026-12-25 第五次（2.0.3 → 2.0.4）：三项同时绿

一次两连点（应用内更新到 2.0.4，装好后再点提权重启），`npm run probe:instance -- --expect 2.0.4 --expect-all`
三项全 PASS：

- ⑯：`DisplayVersion = 2.0.4`、`InstallLocation = C:\Program Files\Dockio`（机器级，UAC 被确认过）。
- ⑮：`origins` 11:51 `更新后重启`，`runs` 里 11:31 那块以 `E …update` 收尾。
- ⑭：`origins` 11:31 `提权重启`，`runs` 里 11:29 那块以 `E …elevated` 收尾。

关键是 `instance.runs.log` 这次同时留住了三块（11:29 / 11:31 / 11:51）——`roll_run_log` 把整段
历史带过去，两项验收的证据不再互相顶掉。B5 收口。