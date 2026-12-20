# 自绘标题栏与图标重做（Alpha6）离屏读数 + 真机取证

日期：2026-12-20 · 版本 1.0.8-Alpha6 · 机器 MS-7B18 · 真机 3840×2160 / Windows 200% 缩放 · 离屏 1280×800

## 1. 本轮做了什么

**图标**：现用金色 3D 工具箱在界面里和系统任务栏/开始菜单里都不合群。先生成式试了一轮（琥珀工具箱、青底开箱、单色线性、蓝底 D、黑金抽屉），全部否决——生成模型给的是渐变、软阴影、透视和细节噪声，缩到 16px 就是一块糊。改手写 SVG 几何（单色/双色平涂、不用渐变与阴影），再按尺寸逐档栅格化。

三案定稿（源文件 `assets/icons-src/*.svg`，19 档 PNG 在 `assets/icons-src/png/`）：

| 案 | 形态 | 配色 | 16px 读作 |
|---|---|---|---|
| A 工具箱 | 箱体 + 盖缝 + 两个锁扣 + 拱形提手 | 琥珀 `#E8B44A` / 板 `#1F2124` | 一个带把手的方箱 |
| B 扳手 | 封闭环 + 斜柄，沿柄轴用底色切出环口 | `#F2F6F5` / 板 `#123B3A` | 开口扳手 |
| C 负形 D | 外 D 减内 D（`fill-rule=evenodd`），白描形落在深蓝板 | 白 / 板 `#2F5BD4` | 一个字母 D |

过程里被否掉的中间形态：A 第一版把手做成箱体孔洞（像水桶）、第二版像垃圾桶/油漆桶；B 第一版弧线方向反了成钩子；C 第一版「白 D + 腹腔三条槽」像吃豆人/笑脸；另有一版线条箱被读成挂锁、一版抽屉被读成列表，直接废弃。

**全套落地**：`scripts/make_icons.py` 逐尺寸重新渲染后分装到 `src-tauri/icons/`——`icon.ico` 是手写 ICO 容器，7 帧（16/24/32/48/64/128/256）各自塞该尺寸自己的渲染，不用 Pillow 从 256 重采样；另有 `32x32/64x64/128x128/128x128@2x/icon.png`、托盘 `tray-16/20/24/32.png`、`Square*Logo/StoreLogo` 那一批。包内当前用的是**候选 A**，换案只改一个参数（`--candidate`）。

**标题栏**：`decorations: false`，标题栏、窗口键、缩放边全部自绘。
- `src/components/TopBar.tsx` 变标题栏：56 高、`select-none`、右侧不留 padding 让窗口键贴边；搜索区与主题/铃铛标 `data-no-drag`。
- `src/components/Sidebar.tsx` 品牌块改 56 高横排（`AppMark` 22 + Dockio/tagline），与顶栏同心，一并成为左上角拖动区。
- `src/components/WindowControls.tsx`：三键 46×56、10px 线性图标，关闭键 hover 走 Windows 惯例红 `#C42B1C` + 白色图形；最大化/还原图形按 `isMaximized` 在 resize 时同步。
- `src/components/WindowFrame.tsx`：8 条隐形缩放带（四边 5px、四角 8px，cursor 对应），最大化时整层不渲染。
- `src/lib/windowChrome.ts`：窗口动作先探 `__TAURI_INTERNALS__` 再动态 import，异常一律 fallback——纯浏览器里跑离屏探针不会白屏。
- `src/lib/dragRegion.ts`：不用 `data-tauri-drag-region`（只在真机注入脚本里存在，探针里没有就形成两套行为），统一走 `startWindowDrag()`；`mousedown` 里 `event.detail > 1` 直接 return，否则 `startDragging` 会进系统移动循环、把随后的 dblclick 吞掉。
- `src-tauri/capabilities/default.json`：`core:default` 不含窗口写权限，补 `allow-minimize / allow-toggle-maximize / allow-is-maximized / allow-close / allow-start-dragging / allow-start-resize-dragging`。
- i18n 加 `win.*` 四条；`AppMark.tsx` 是候选 A 几何的内联 SVG。

## 2. 离屏读数（headless Edge + dist + IPC 桩，1280×800）

| 项 | 读数 |
|---|---|
| header | `248,0,1032×56`（左侧让出 248 侧栏） |
| 品牌块高 | 56；brandCenterY = headerCenterY = **28**（同心，无 1px 错位） |
| AppMark | 22×22 at (22,17) |
| 三个窗口键 | 各 46×56，close 右缘 = 1280（严丝合缝贴窗口右缘） |
| 缩放带 | 8 条（四边 5px、四角 8px），cursor 各自正确 |
| 搜索胶囊 | 288×36 at (762,10) |
| 页面横向溢出 | `pageOverflowX = 0`；`bodyOverflowY = 0`；`main` 584/584 |
| 关闭键 hover | 底色 `#C42B1C`，图形转白 |

窗口调用链（桩记录 `__WIN_CALLS`）：

- 依次点三键 → `plugin:window|minimize` / `toggle_maximize` / `close`，各一次。
- 标题栏空白双击 → `start_dragging` **一次** + `toggle_maximize` **一次**（加 `detail > 1` 守卫前是两次 `start_dragging`，dblclick 的第二次点击被系统移动循环吃掉）。
- 在搜索胶囊里按下 → 不触发拖动，`document.activeElement` 是 `INPUT`。

亮/暗两套截图各一张，标题栏、品牌块、窗口键在两套主题下同位置同尺寸。

## 3. 真机取证（`release\dockio.exe`，PrintWindow 2× 位图）

- 无系统标题栏；三键在右上且贴右边缘；Win11 圆角保留。
- 双击标题栏空白：`IsZoomed` False → True，rect `294,82,1627,950` → `-7,-7,1926,1038`；最大化时中键变「还原」双矩形图形，缩放带消失。
- 最大化态再双击标题栏：`IsZoomed` True → False，rect 回到 `294,82,1627,950`。
- 截图只用 `PrintWindow(PW_RENDERFULLCONTENT=2)` 到 2× 位图：`CopyFromScreen` 与 `GetWindowRect` 在 200% DPI 虚拟化下坐标系对不上，试了 4 种组合才对上。

## 4. 已知代价

- **拖动只有调用级证据**：合成输入（`SetCursorPos` + `mouse_event`）能触发双击最大化/还原，但按住拖动时窗口 delta 恒为 (0,0)——系统的模态移动循环不吃合成移动，自动化验不了。要么人手拖一次，要么后面换非模态实现。
- **亮色主题真机截图没取到**：用合成点击点主题按钮两次都没生效（坐标按 2× 反推为逻辑 1421,110），原因未查明。亮色证据目前只有离屏 `titlebar-light.png`。
- **无边框后没有系统阴影/贴边吸附**：拖动到屏幕边缘不会半屏吸附，也没有 Aero Snap 的拖拽预览。要这两样得自己接 `WM_NCHITTEST` / 吸附逻辑。
- **无边框窗口的系统菜单没了**：Alt+空格仍能弹（系统给），但窗口左上角右键不出菜单。
- 图标换案要重跑 `make_icons.py` 再重构建；托盘 16px 用的是该尺寸独立渲染，不是缩放。

## 5. 本轮踩到的自身缺陷

- SVG 根节点带固定 `width/height` → 小视口截图直接裁成白图。栅格化脚本改成只留 `viewBox`。
- `Page.captureScreenshot` 默认把底板白铺进来 → 圆角外一圈白角。加 `Emulation.setDefaultBackgroundColorOverride` alpha=0 才是真透明。
- 离屏探针若不 `Page.addScriptToEvaluateOnNewDocument` 提前注入 IPC 桩，首屏先报 `Cannot read properties of undefined (reading 'invoke')`，截图带红条。
- `core:default` 不含窗口写权限，缺权限时按钮点了没反应、也不报错。

## 6. 遗留

- 三案选型等用户拍板；当前包内是 A。
- 覆盖安装未做：本机仍是旧版本，Alpha6 只出包留档。
- 仪表盘真机上仍有「读取超时，请点重试重新采样」红条（磁盘/内存/CPU 卡都有数据），与本轮改动无关，未深究。
