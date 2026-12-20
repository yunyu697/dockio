import { useEffect, useState } from "react";
import { windowOnScreen } from "@/bridge/tauri";

/**
 * 窗口是不是真的在用户眼前。
 *
 * 托盘常驻 + `--autostart` 隐藏启动时，页面照样挂载、照样跑 effect，但用户
 * 看不到任何东西。真机 2026-12-21 量到：隐藏启动后一个核被吃满约三分钟，根因
 * 就是仪表盘挂载时顺手起了一次 %TEMP% 全量走盘（17.2 万文件）。
 *
 * 判据不能只看 DOM：真机实测隐藏启动时 WebView2 的 `document.visibilityState`
 * 仍是 `visible`、`hasFocus()` 也仍报 true。所以以原生窗口状态为准（后端
 * `window_on_screen`），DOM 事件只当「可能变了」的触发点，另外每 15 秒对一次表，
 * 免得托盘里点出来之后一直停在旧读数上。
 */
const RECHECK_MS = 15_000;

export function useWindowVisible(): boolean {
  // 初值故意取 false：启动那一刻还没问过原生窗口，先按「不在眼前」处理，
  // 让重活等到第一次对表之后再说。
  const [visible, setVisible] = useState(false);

  useEffect(() => {
    let alive = true;

    const sync = () => {
      windowOnScreen()
        .then((onScreen) => {
          if (alive) setVisible(onScreen);
        })
        .catch(() => {
          if (alive) setVisible(true);
        });
    };

    sync();
    const timer = window.setInterval(sync, RECHECK_MS);
    document.addEventListener("visibilitychange", sync);
    window.addEventListener("focus", sync);
    window.addEventListener("blur", sync);
    return () => {
      alive = false;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", sync);
      window.removeEventListener("focus", sync);
      window.removeEventListener("blur", sync);
    };
  }, []);

  return visible;
}
