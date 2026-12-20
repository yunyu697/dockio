import { useEffect, useState } from "react";

/**
 * 窗口是不是真的在用户眼前。
 *
 * 托盘常驻 + `--autostart` 隐藏启动时，页面照样挂载、照样跑 effect，但用户
 * 看不到任何东西。真机 2026-12-21 量到：隐藏启动后一个核被吃满约三分钟，根因
 * 就是仪表盘挂载时顺手起了一次 %TEMP% 全量走盘（17.2 万文件）。这种活只该在
 * 用户看着的时候做。
 *
 * 判据取 WebView 的 `document.visibilityState` 加上焦点：窗口被最小化、躲到
 * 托盘、或者用户切到别的程序，都算「不在眼前」。
 */
export function useWindowVisible(): boolean {
  const [visible, setVisible] = useState(() => isVisible());

  useEffect(() => {
    const sync = () => setVisible(isVisible());
    document.addEventListener("visibilitychange", sync);
    window.addEventListener("focus", sync);
    window.addEventListener("blur", sync);
    return () => {
      document.removeEventListener("visibilitychange", sync);
      window.removeEventListener("focus", sync);
      window.removeEventListener("blur", sync);
    };
  }, []);

  return visible;
}

function isVisible(): boolean {
  if (typeof document === "undefined") return true;
  if (document.visibilityState === "hidden") return false;
  // 有的 WebView 在窗口离屏后仍报 visible，焦点是第二道判据。
  return typeof document.hasFocus === "function" ? document.hasFocus() : true;
}
