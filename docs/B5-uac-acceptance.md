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

⑮ 这次的走法不是应用内更新，而是直接跑了安装包。三条证据能把它与真更新区分开：

1. `runs` 里没有 `E …\tupdate`——这个收尾是 `update_install` 在 `app.restart()` 之前写的，
   走了应用内更新就一定有；没有就是那条路没被执行。
2. 08:53 那一块只有 `R`、没有收尾——安装器直接把旧进程杀掉了，不是应用自己换手退出。
3. 09:41 起来的那一份记成 `manual` 是**正确**的：没人写过交接标记（`instance.update-handoff`
   不存在），安装器拉起的新进程本来就该算手动打开。

结论：⑮ 需要一个**比当前安装版本更高的在线版本**，且必须从设置页点「下载并安装」。
`stable` 与 `test` 现在都是 2.0.0，所以下一步是发 2.0.1，再从 2.0.0 走一次应用内更新。

## 这一批怎么走

B5 在核查 ⑮ 时发现一处真会假失败的代码缺口（更新交接只靠环境变量，安装器拉起的
新进程继承不到），已在 `1.5.0-Alpha6` 里改为落盘标记，因此这一批**占一个版本号**：

1. 装 `Dockio_1.5.0-Alpha6_x64-setup.exe`，UAC 点「是」→ ⑯。
2. 设置页点「以管理员身份重启」，UAC 点「是」→ ⑭。
3. 装回较旧版本，走应用内更新到 Alpha6 → ⑮（也是那处落盘标记的唯一验收点）。
4. 三项后跑 `npm run probe:instance -- --expect 1.5.0-Alpha6 --expect-all`，
   `3/3` 才勾 `docs/PLAN-2.0.0.md` 的 B5 行。

若 ⑭ 实测发现换手没记账，那就不是「实测走流程」，而是 B5 里真的有一块代码要修——
按缺陷处理，改完重测。
