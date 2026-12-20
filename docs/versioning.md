# 版本号规则 / Versioning

> 与 Portio 仓库同一套规则。本文件是唯一口径。脚本分工：`scripts/version.py` 只做格式校验与下一版推算（不写文件）；`scripts/set_version.py` 把选定版本写进三处清单与 `Cargo.lock`；`scripts/check_versions.py` 强制四处一致且合规。

## 1. 格式 / Format

配置文件内**不带** `v` 前缀；界面标题、安装包文件名、对外展示时再加 `v`。

| 阶段 | 配置写法 | 展示写法 | 示例 |
|---|---|---|---|
| 正式 Final | `MAJOR.MINOR.PATCH` | `vMAJOR.MINOR.PATCH` | `1.0.0` → `v1.0.0` |
| Alpha | `MAJOR.MINOR.PATCH-AlphaN` | `vMAJOR.MINOR.PATCH-AlphaN` | `1.0.0-Alpha1` |
| Beta | `MAJOR.MINOR.PATCH-BetaN` | `vMAJOR.MINOR.PATCH-BetaN` | `1.0.0-Beta1` |
| RC | `MAJOR.MINOR.PATCH-RCN` | `vMAJOR.MINOR.PATCH-RCN` | `1.0.0-RC1` |

- 阶段名固定写作 **Alpha**、**Beta**、**RC**（首字母大写），不要写成 `alpha` / `beta` / `rc`。
- 预发布计数 `N` 从 1 开始。

## 2. 数字范围与进位 / Range & Carry

- `MAJOR` 不限；`MINOR`、`PATCH` 取值 **0–10**，**不得出现 11**。
- `PATCH` 加到 11 时：`PATCH` 归 0，`MINOR` 进 1；`MINOR` 加到 11 时：`MINOR` 归 0，`MAJOR` 进 1。
- 预发布计数 `N` 取值 **1–9**；同阶段做满 9 次，进位到下一 `PATCH` 重新从 `1` 起：`1.2.3-Alpha9` → `1.2.4-Alpha1`，`1.2.3-Beta9` → `1.2.4-Beta1`。
  - 上限是 9 而不是 10，因为 semver 里带字母的预发布标识符按 ASCII 逐字比较，`Alpha10` 会排在 `Alpha9` **前面**（`1`<`9`），自动更新就此不再提示新版本。

### 进位对照表

| 当前版本 | 动作 | 结果 |
|---|---|---|
| `1.2.9` | patch +1 | `1.2.10` |
| `1.2.10` | patch +1 | `1.3.0` |
| `1.10.3` | patch +1 | `1.10.4`（minor 未满 11，不进位） |
| `1.10.9` | minor +1 | `2.0.0` |
| `1.2.3-Alpha9` | 同阶段推进 | `1.2.4-Alpha1` |
| `1.2.3-Beta9` | 同阶段推进 | `1.2.4-Beta1` |
| `1.2.3-RC9` | 同阶段推进 | `1.2.4-RC1` |
| `1.2.10-Alpha9` | 同阶段推进 | `1.3.0-Alpha1` |

## 3. 阶段单向 / One-way Stages

`Alpha → Beta → RC → Final`，阶段只能向前，不可倒退：

- 不允许从 `RC` 回到 `Beta` 或 `Alpha`，也不允许从 `Beta` 回到 `Alpha`；
- 同一基线上：`AlphaN → Beta1 → RC1`；同阶段重复推进则计数 +1（满 9 进位，见第 2 节）；
- 正式版可重新进入预发布阶段并从计数 1 起，脚本不做强制拦截。

## 4. 版本一致 / Single Source

以下四处的版本必须**完全相同**，由 `scripts/check_versions.py` 强制校验：

1. `package.json` → `version`
2. `src-tauri/Cargo.toml` → `[package] version`
3. `src-tauri/tauri.conf.json` → `version`
4. `src-tauri/Cargo.lock` → 本包 `dockio` 的 `version`

## 5. 发布步骤 / Release Steps

```powershell
# 1. 由当前版本推算下一版（纯计算，只打印结果，不写文件）
python scripts/version.py next 1.0.5-Alpha3 stage Beta

# 2. 把选定的版本号写进三处清单与 Cargo.lock（写入前先做合规校验）
python scripts/set_version.py 1.0.5-Beta1

# 3. 一致性与合规校验（退出码非 0 即不通过）
python scripts/check_versions.py

# 4. 生成本地安装包（NSIS），并自动清理旧版本安装包
npm run build

# 5. 发到对应更新通道（通道由版本号推出，见第 8 节）
powershell -File scripts/publish.ps1
```

## 6. 本地安装包留存 / Bundle Retention

- 本地 `bundle/` 目录**只保留最新 2 个版本**的 NSIS 安装包；更早版本由 `scripts/cleanup_bundles.py` 永久删除。
- Windows 仅出 NSIS：MSI 打包要求预发布版本段纯数字，`AlphaN`/`RCN` 含字母会被拒（与 Portio 一致）。
- 删除方式为直接解除文件目录项链接，**不经过回收站**，避免被清理的旧包再次占用磁盘。
- 无法解析版本号或版本不合规的安装包一律保留并告警，不误删。
- 手动清理：`python scripts/cleanup_bundles.py`；预演：`--dry-run`。

## 7. 注意事项 / Notes

- **大小写排序**：`Alpha`(A=65) < `Beta`(B=66) < `RC`(R=82)；若混用小写，排序会颠倒。阶段名一律大写。
- **0.x 内部版本不对外发布**；首个对外版本为 `1.0.0-Alpha1`。
- 里程碑与对外版本对照：内部迭代 `v0.1` 不发 → `v0.2` 对外即 `1.0.0-Alpha1` → `1.0.0-Alpha2` → `1.0.0-Beta1` → `1.0.0-RC1` → `1.0.0`。

## 8. 更新通道 / Update Channels

版本号决定它进哪条**发布通道**，不另行标注，避免版本号与通道两处各说各话：

| 版本 | 发布通道 | `python scripts/version.py channel <ver>` |
|---|---|---|
| `1.0.8-Alpha8` | `alpha` | `alpha` |
| `1.0.8-Beta2` | `beta` | `beta` |
| `1.0.8-RC1` | `rc` | `rc` |
| `1.0.8` | `stable` | `stable` |

- 四条发布通道各留一份 Release 归档；**客户端只看两个开关**：测试版（读 `test`，由 alpha/beta/rc 发布时镜像）与正式版（读 `stable`）。详见 `docs/updates.md`。
- 客户端**只升不降**：切到正式版不会回滚到更低的版本号。
- 发布流程与密钥管理见 `docs/updates.md`。
