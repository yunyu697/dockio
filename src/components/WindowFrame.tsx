/**
 * 无边框窗口的 8 条隐形缩放边。
 *
 * decorations:false 之后系统不再提供边缘缩放，只能自己铺一层 5px 的命中带，
 * 拖到哪条就把哪条方向交给 startResizeDragging。命中带故意做窄：右侧和底部要
 * 让出页面滚动条的抓取区。
 */

import { useEffect, useState } from "react";
import { startWindowResize, windowIsMaximized, type ResizeDirection } from "@/lib/windowChrome";

const EDGES: { direction: ResizeDirection; className: string }[] = [
  { direction: "North", className: "left-2 right-2 top-0 h-[5px] cursor-ns-resize" },
  { direction: "South", className: "left-2 right-2 bottom-0 h-[5px] cursor-ns-resize" },
  { direction: "West", className: "top-2 bottom-2 left-0 w-[5px] cursor-ew-resize" },
  { direction: "East", className: "top-2 bottom-2 right-0 w-[5px] cursor-ew-resize" },
  { direction: "NorthWest", className: "left-0 top-0 h-2 w-2 cursor-nwse-resize" },
  { direction: "NorthEast", className: "right-0 top-0 h-2 w-2 cursor-nesw-resize" },
  { direction: "SouthWest", className: "left-0 bottom-0 h-2 w-2 cursor-nesw-resize" },
  { direction: "SouthEast", className: "right-0 bottom-0 h-2 w-2 cursor-nwse-resize" },
];

export function WindowFrame() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    let alive = true;
    const sync = () => {
      void windowIsMaximized().then((value) => {
        if (alive) setMaximized(value);
      });
    };
    sync();
    window.addEventListener("resize", sync);
    return () => {
      alive = false;
      window.removeEventListener("resize", sync);
    };
  }, []);

  // 最大化时四边贴着屏幕，再放缩放带只会挡住任务栏边缘的点击。
  if (maximized) return null;

  return (
    <div className="pointer-events-none fixed inset-0 z-[70]" data-window-frame="">
      {EDGES.map(({ direction, className }) => (
        <div
          key={direction}
          className={`pointer-events-auto absolute ${className}`}
          data-resize-edge={direction}
          onMouseDown={(event) => {
            if (event.button !== 0) return;
            event.preventDefault();
            void startWindowResize(direction);
          }}
        />
      ))}
    </div>
  );
}
