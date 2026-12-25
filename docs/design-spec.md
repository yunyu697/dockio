# Dockio 设计规范（对齐 Apple HIG · macOS）

> 本文件是 Dockio 界面的**唯一视觉基准**。所有页面、组件、新增控件都按这里的 token 与规则实现，
> 不再逐点手调样式。规范提炼自 Apple《Human Interface Guidelines — Designing for macOS》
> 及 Typography / Layout / Color / Buttons 章节，并按 Windows 桌面（Tauri + React + Tailwind）
> 的指针交互与信息密度做了适配。
>
> 参考基准：<https://developer.apple.com/cn/design/human-interface-guidelines/designing-for-macos>

## 1. 设计原则

| 原则 | HIG 依据 | Dockio 落地要求 |
| --- | --- | --- |
| 层级清晰（Hierarchy） | 用字号、字重、表面层级区分重要性，不靠堆砌颜色 | 严格使用 §6 排版阶梯与 §4 表面层级；一个元素只承担一个层级角色 |
| 减少嵌套（Reduce nesting） | 利用大屏优势，用更少的嵌套层和模态呈现更多内容 | 卡片内不再套卡片；列表/表单平铺到同一表面；弹窗仅用于破坏性确认 |
| 合理密度（Density） | 维持合理信息密度，让用户轻松找到内容 | 桌面指针环境密度高于触控；间距走 §7 阶梯，不留拍脑袋的数值 |
| 一致反馈（Feedback） | 自定义按钮必须有按压/悬停/禁用状态 | 所有可点控件具备 hover、active、disabled、focus-visible 状态 |
| 样式区分主次（Style over size） | 用样式而非按钮尺寸区分首选操作；同组按钮同高 | 每个视图主操作 1–2 个；主次通过 accent / secondary / ghost 样式区分 |
| 明暗自适应（Adaptivity） | 系统色随明暗与提高对比度自动适配；自定义色必须提供明暗两套 | 颜色只引用 token；禁止在组件里写死 hex；明暗双套见 §11 |
| 可个性化（Personalization） | 支持用户自选外观、布局与常用视图 | 主题、语言、自启等偏好走设置页；布局固定侧边栏 + 内容区 |

## 2. 信息架构与布局

### 2.1 整体框架

```
┌──────────┬──────────────────────────────────────┐
│ Sidebar  │ TopBar（搜索 / 主题 / 通知 / 状态）     │
│ 248/64  ├──────────────────────────────────────┤
│          │ 内容区 main（可滚动）                   │
│          │  页面外边距 p-6 = 24px                 │
└──────────┴──────────────────────────────────────┘
```

- **侧边栏**：两档宽度——展开 248px、折叠 64px（`.side` / `.side-rail`，宽度只由外壳决定）；独立 `sidebar` 表面。展开态是品牌字标 + 文字导航；折叠态是一列 40×40 图标（图标 18px，行高与展开一致），名称靠向右浮出的 `.nav-tip`，顶部品牌位换成产品图标。收起/展开开关在侧栏底部，状态存 `sidebar_collapsed`。
- **工具页**：四段分类（清理与空间 / 系统与硬件 / 网络 / 交互与外观），段头＝标题 + 条数 + 右侧细线；上方一行筛选胶囊（`chip` / `chip-on`），选中态用 `accent-soft` 底 + `accent-line` 边 + accent 字，**不得**复用导航渐变。图标底色＝分类色（青/蓝/绿/橙，见 §3.4），一条颜色通道只回答一个问题。
- **顶栏**：高 `h-14`（56px），底部分隔线；左侧搜索，右侧图标按钮与状态点。
- **内容区**：`p-6`（24px）外边距，纵向滚动；页面内最大宽度按需（设置类表单 `max-w-2xl`）。

### 2.2 网格与间距

- 卡片网格列间距统一 `gap-4`（16px）；纵向区块间距 `mt-4` / `space-y-4`。
- 带标题的分组：标题与下方内容之间留 `space-y-2`（8px），上一区块与标题之间留 `mt-6`（24px），避免拥挤（HIG: titled rows need extra vertical spacing）。
- 表单行内控件间距 `gap-2`（8px）；标签与控件间距 `gap-2`。

### 2.3 对齐

- 同一行的控件、文字、图标沿同一基线对齐；列表项左对齐，右侧操作/数值右对齐。
- 卡片内边距统一 `p-5`（20px）；不允许个别卡片用 `p-4` / `p-6` 自行其是。

## 3. 颜色语义

> 颜色全部来自 `tokens.css` 的 CSS 变量，经 `tailwind.config.js` 映射为工具类。**禁止**在组件中写死 hex / rgba。

### 3.1 表面层级（Surface scale）

| Token | 角色 | 用途 |
| --- | --- | --- |
| `bg` | 页面底色 | 内容区最底层 |
| `sidebar` | 侧栏表面 | 侧边栏背景 |
| `surface` | 卡片表面 | 卡片、弹层默认背景 |
| `surface-hover` | 悬停表面 | 导航项/行 hover、徽章底、图标块底 |
| `surface-raised` | 浮起表面 | 浮层、下拉、按下抬起 |
| `inset` | 内凹表面 | 输入框、文本域、内嵌井（well） |

### 3.2 文本层级

| Token | 角色 | 对比度要求 |
| --- | --- | --- |
| `text-primary` | 主要文字、标题、当前值 | 与所在表面 ≥ 4.5:1 |
| `text-secondary` | 标签、辅助说明、次级正文 | ≥ 4.5:1 |
| `text-tertiary` | 占位、禁用、时间戳等最弱信息 | ≥ 3:1 |

### 3.3 强调与语义色

| Token | 允许用途 | 禁止用途 |
| --- | --- | --- |
| `accent` | 主按钮、选中态、链接、激活导航、焦点环 | 普通装饰文字、非交互标签 |
| `success` | 成功/已清理/正常状态 | 品牌点缀 |
| `warning` | 待处理、注意、阈值预警 | 危险操作 |
| `danger` | 删除、错误、失败、危险操作 | 普通提示 |
| `violet` | 图表系列/次要类别区分 | 错误或状态语义 |

**一致性规则**：同一颜色不得在不同位置表达不同含义（HIG: avoid using the same color to mean different things）。

### 3.4 分类色（工具网格）

| 分类 | tone | 色相 | 用途 |
| --- | --- | --- | --- |
| 清理与空间 | `teal` | 172° | 工具网格图标底 |
| 系统与硬件 | `blue` | 199° | 同上 |
| 网络 | `green` | 142° | 同上 |
| 交互与外观 | `orange` | 32° | 同上 |

- 一条颜色通道只回答一个问题：分类色只表示「这张卡属于哪一类」，不再兼职表示「会不会改系统」；危险动作由详情页的确认框承担。
- 紫色不进语义色表：它只是可选配色支，用作分类色会让人误以为还有第五类。
- 同一屏里「选中/当前」的含义已由导航渐变独占，分类色不得再做渐变填充或用作选中态。
### 3.5 边框与分隔

- `border`：默认卡片/控件描边；`border-strong`：hover、强调描边。
- 分隔优先用边框线，不用浅色色块硬切。

## 4. 阴影与层级（Elevation）

| Token | 用途 |
| --- | --- |
| `shadow-card` | 静止卡片 |
| `shadow-raised` | 卡片 hover / 浮起 |
| `shadow-pop` | 弹层、下拉、气泡 |
| `shadow-focus` | 焦点环（focus-visible） |

层级靠表面 + 阴影共同表达；不通过加重边框或放大阴影来制造层级。

## 5. 圆角（Radius scale）

收敛为四档 + 胶囊，**不再使用** 8/10/14/18 之外的自造圆角。

| Token | 值 | 用途 |
| --- | --- | --- |
| `rounded-sm` | 6px | 小标签、紧凑徽章、输入框内元素 |
| `rounded-md` | 8px | 按钮、输入框、徽章、图标块、普通控件 |
| `rounded-lg` | 12px | 卡片 |
| `rounded-xl` | 16px | 大弹层、图片/图表容器 |
| `rounded-pill` | 999px | 开关、圆形头像、胶囊按钮 |

## 6. 排版阶梯（Typography）

对齐 HIG Text Styles（Title / Headline / Body / Subhead / Footnote / Caption），按桌面密度收敛。
字重只允许 `400 / 500 / 600 / 700`，不在组件里写其他字重。

| 语义类 | 字号 / 行高 | 字重 | HIG 对照 | 用途 |
| --- | --- | --- | --- | --- |
| `title-1` | 22 / 28 | 700 | Large Title | 极少使用的大标题 |
| `title-2` | 18 / 24 | 600 | Title 2 | 页面标题（PageHeader） |
| `headline` | 15 / 20 | 600 | Headline | 卡片标题、分组标题、列表主行强调 |
| `body` | 14 / 20 | 400 | Body | 正文、按钮文字、表单正文 |
| `callout` | 13 / 18 | 400 | Callout | 次级正文、小按钮文字 |
| `subhead` | 13 / 18 | 600 | Subhead | 列表项主行（强调） |
| `footnote` | 12 / 16 | 400 | Footnote | 辅助说明、hint |
| `caption` | 11 / 14 | 400 | Caption | 时间戳、最小标注 |

- 数值/统计（卡片大数字）：`headline` 加大一档至 `text-2xl`（24/28, 600），仅用于仪表盘数值。
- 行高随字号走，不单独覆盖；长正文段使用 `body`。
- 字体栈：`Segoe UI / Microsoft YaHei UI / Inter / system-ui`；等宽用于 CLSID、路径、数值：`Cascadia Code / Consolas`。

## 7. 间距阶梯（Spacing）

4px 基准，仅使用以下档位；内边距/外边距/间距都从这里取。

| Token | 值 | 典型用途 |
| --- | --- | --- |
| `space-1` | 4px | 图标与文字紧贴、微小间隙 |
| `space-2` | 8px | 行内控件间距、标签间距、紧凑纵向间距 |
| `space-3` | 12px | 列表项内分组、表单区块 |
| `space-4` | 16px | 网格间距、卡片间纵向间距 |
| `space-5` | 20px | 卡片内边距 |
| `space-6` | 24px | 页面外边距、大区块间距 |
| `space-8` | 32px | 大段分区 |

## 8. 控件规格

### 8.1 按钮（Buttons）

HIG：点击目标足够大；每视图突出按钮 1–2 个；同组按钮同高；必须有按压态。

| 类型 | 类 | 高度 | 内边距 | 圆角 | 文字 | 用途 |
| --- | --- | --- | --- | --- | --- | --- |
| 主按钮 | `btn-accent` | 36px | `px-4` | `md` | `body` | 视图首选操作，每视图 1–2 个 |
| 次要按钮 | `btn-secondary` | 36px | `px-4` | `md` | `body` | 常规次操作 |
| 幽灵按钮 | `btn-ghost` | 36px | `px-3` | `md` | `body` | 低强度操作、行内图标按钮 |
| 危险按钮 | `btn-danger` | 36px | `px-4` | `md` | `body` | 删除/清空等破坏性操作 |
| 图标按钮 | `icon-btn` | 36×36 | 0（图标四周留 ≥8px） | `md` | 图标 18px | 刷新、编辑、关闭等 |

- 小尺寸按钮（表单紧凑行）：高 28px，`px-2.5`，文字 `callout`；仅在空间受限的行内使用。
- 同排按钮必须同高；不要用大小区分主次，用样式区分。
- 状态：默认 / hover（表面或亮度变化）/ active（按压）/ disabled（`opacity-50`，不可点）/ focus-visible（`shadow-focus`）。

### 8.2 输入控件（Inputs）

| 控件 | 高度 | 内边距 | 圆角 | 背景 |
| --- | --- | --- | --- | --- |
| 文本输入 / 下拉 | 36px | `px-3` | `md` | `inset` |

- 状态：默认描边 → hover `border-strong` → focus `accent` 描边 + `shadow-focus`；占位文字 `tertiary`。
- 复选框 / 单选：16×16，强调色 `accent-accent`。

### 8.3 徽章与图标块

- 徽章 `badge`：`px-2.5 py-1`，`text-xs`（footnote），底 `surface-hover`，圆角 `sm`；`badge-accent` 文字 `accent` + `accent-soft` 底。
- 图标块 `icon-chip`：40×40，底 `surface-hover`，圆角 `md`，图标 20px。

### 8.4 开关（Switch）

- 轨道 `h-6 w-11`（24×44），圆角 `pill`；滑块 18px；开启 `accent`，关闭 `border`。
- 禁用态透明度 50%，不可点击。

### 8.5 点击目标

- 桌面指针环境：可点控件最小 32×32px；图标按钮 36×36px；图标与边缘留足内边距，保证点按注册（HIG image button ~10px padding）。

## 9. 图标

- 统一使用 `lucide-react`；尺寸档位：16（行内小图标）/ 18（导航、图标按钮）/ 20（图标块）/ 24（卡片主图标）。
- 图标颜色随文字层级或语义色；不自行填充多色。
- 图标与相邻文字垂直居中对齐。

## 10. 页面组件约定

| 组件 | 规范 |
| --- | --- |
| `PageHeader` | 标题 `title-2`，副标题 `body` 次级；右侧 `action` 区放主操作按钮；下边距 `mb-5`（20px） |
| `StatCard` | 标题 `footnote` 次级；主数值 `text-2xl` 600；hint `footnote`；图标块 40×40 |
| 列表项 | 左侧图标块 + 主行 `subhead` / 副行 `footnote`，右侧操作与状态右对齐；项间距 `space-y-3` |
| 空状态 | 居中 `body` / `tertiary`，留足纵向空间 |
| 错误提示 | `alert` 组件：danger 描边 + 浅底，`footnote` |

## 11. 明暗主题

- 主题：`dark`（默认）/ `light` / `system`（跟随系统）；由 `data-theme` 驱动 token 切换。
- 每一个自定义颜色都必须在 `:root,[data-theme=dark]` 与 `[data-theme=light]` 两套中定义。
- 暗色下阴影更深、边框对比略强；亮色下阴影更浅、边框更细。
- 不依赖纯白底 + 纯黑文字表达「选中态」（HIG: system reserves that style for toggled state）。

## 12. 落地约束（新增页面 / 控件前自查）

1. **只用 token 与组件类**：颜色、间距、圆角、字号、高度一律引用 §3–§8 的工具类；不写裸 `px-?` 颜色、不新增圆角/字号档位。
2. **层级复用组件**：卡片用 `.card`，按钮用 `.btn-*`，输入用 `.input`，徽章用 `.badge*`，图标块用 `.icon-chip`；不在页面里重写这些表面。
3. **主次按钮**：先确认本视图首选操作；主按钮不超过 2 个。
4. **状态齐全**：可点控件补全 hover / active / disabled / focus-visible。
5. **明暗双查**：新增颜色必须给两套；切换主题后检查对比与可读。
6. **密度对齐**：间距落在 §7 阶梯；卡片内边距 `p-5`，网格间距 `gap-4`。
7. **文案层级**：标题走 §6 阶梯，不放大字号加粗来临时强调。

## 13. 与 Apple 平台的差异说明

Dockio 运行于 Windows，以下为对 HIG 的有意适配，不视为偏离规范：

- **点击目标**：HIG 触控建议 44×44pt；桌面指针环境收紧到最小 32、图标按钮 36，以保持桌面密度。
- **字体**：无 SF Pro，使用 Segoe UI / 微软雅黑 UI / Inter 回退；字重与行高对齐 HIG 阶梯。
- **窗口框架**：Tauri 无边框自绘顶栏，替代 macOS 菜单栏 / 工具栏约定；导航入口收在左侧边栏。
- **控件外观**：开关、按钮为 Web 实现，视觉对齐 macOS 圆角与层级，不复刻 AppKit 材质（vibrancy）。
- **配色**：品牌强调色为 Dockio 蓝，不套用 macOS 系统色；语义色保持跨平台一致。
