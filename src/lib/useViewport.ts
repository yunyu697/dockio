import { useEffect, useState } from "react";

/** 窗口窄到这一档，侧栏自动收成图标轨：最窄窗口 1024 时，248px 的侧栏会把
 *  内容区压到 720px，五列固定宽度的行网格和详情页标题行都会互相挤。 */
export const NARROW_WIDTH = 1120;

const QUERY = `(max-width: ${NARROW_WIDTH - 1}px)`;

function matches(query: string): boolean {
  return typeof window !== "undefined" && window.matchMedia(query).matches;
}

/**
 * 只读的窗口宽度分档。自动收轨是渲染层的事，不写进用户设置：
 * 窗口拉宽后，侧栏回到用户自己定的那一态。
 */
export function useNarrowViewport(): boolean {
  const [narrow, setNarrow] = useState(() => matches(QUERY));

  useEffect(() => {
    const mq = window.matchMedia(QUERY);
    const onChange = () => setNarrow(mq.matches);
    onChange();
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  return narrow;
}
