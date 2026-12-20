/**
 * 标题栏 / 窗口边缘的拖动入口。
 *
 * 不用 data-tauri-drag-region：那个属性只在真机 WebView 的注入脚本里生效，
 * 离屏探针里完全不存在，行为和真机会出现两套。这里统一走 windowChrome 的
 * startDragging，检测不过就是 no-op，两边一致。
 *
 * 交互元素（搜索框、图标按钮、窗口按钮）一律标 data-no-drag，并在按下时跳过，
 * 否则 mousedown 会被当成拖动，输入框拿不到焦点。
 */

import type { MouseEvent as ReactMouseEvent } from "react";
import { startWindowDrag, toggleMaximizeWindow } from "./windowChrome";

function isInteractive(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest("[data-no-drag]") !== null;
}

export function dragRegionHandlers() {
  return {
    onMouseDown: (event: ReactMouseEvent<HTMLElement>) => {
      if (event.button !== 0 || isInteractive(event.target)) return;
      // 双击的第二次按下不再起拖动：真机上 startDragging 会进系统移动循环，
      // 把随后的 dblclick 吃掉，最大化/还原就失效了。
      if (event.detail > 1) return;
      void startWindowDrag();
    },
    // 双击标题栏最大化 / 还原，和系统标题栏一致。
    onDoubleClick: (event: ReactMouseEvent<HTMLElement>) => {
      if (isInteractive(event.target)) return;
      void toggleMaximizeWindow();
    },
  };
}
