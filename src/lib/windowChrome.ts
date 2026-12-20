/**
 * 无边框窗口的窗口级动作（最小化 / 最大化 / 关闭 / 拖动 / 边缘缩放）。
 *
 * 每个函数都先做 Tauri 特性检测：离屏探针是在普通 Edge 里跑 dist 的，没有
 * __TAURI_INTERNALS__，直接 getCurrentWindow() 会抛错并把整页打白。检测不过就
 * 静默 no-op，探针照样能量布局，真机行为不受影响。
 */

export type ResizeDirection =
  | "North"
  | "South"
  | "East"
  | "West"
  | "NorthEast"
  | "NorthWest"
  | "SouthEast"
  | "SouthWest";

type ChromeWindow = {
  minimize(): Promise<void>;
  toggleMaximize(): Promise<void>;
  close(): Promise<void>;
  isMaximized(): Promise<boolean>;
  startDragging(): Promise<void>;
  startResizeDragging(direction: ResizeDirection): Promise<void>;
};

function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

async function withWindow<T>(fn: (win: ChromeWindow) => Promise<T>, fallback: T): Promise<T> {
  if (!inTauri()) return fallback;
  try {
    const api = await import("@tauri-apps/api/window");
    return await fn(api.getCurrentWindow() as unknown as ChromeWindow);
  } catch {
    // 窗口已销毁或权限缺失时保持安静，不把异常抛给界面。
    return fallback;
  }
}

export const minimizeWindow = () => withWindow((win) => win.minimize(), undefined);
export const toggleMaximizeWindow = () => withWindow((win) => win.toggleMaximize(), undefined);
export const closeWindow = () => withWindow((win) => win.close(), undefined);
export const startWindowDrag = () => withWindow((win) => win.startDragging(), undefined);
export const startWindowResize = (direction: ResizeDirection) =>
  withWindow((win) => win.startResizeDragging(direction), undefined);

export const windowIsMaximized = () => withWindow((win) => win.isMaximized(), false);
