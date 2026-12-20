import type { CSSProperties, ReactNode, RefObject } from "react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";

/**
 * Fixed-height windowing for row lists that can run to hundreds of items.
 *
 * The scroll container is owned by the caller (`.write-pane-list`); this
 * component only fills it with a spacer of the full content height plus the
 * handful of rows that intersect the viewport. Row heights must be uniform:
 * every row is one line of text, so a wrapped cell would desync the spacer.
 *
 * `scrollHeight` therefore reports the true full content height while the DOM
 * holds ~20 rows instead of 220.
 */
type VirtualRowsProps<T> = {
  items: T[];
  rowHeight: number;
  renderRow: (item: T, index: number) => ReactNode;
  /** Rows rendered above/below the viewport. 8 keeps fast wheel scrolls filled. */
  overscan?: number;
  /**
   * Vertical space between row slots that the row itself does not paint (the
   * list used to get it from `gap`). It is subtracted from the spacer so the
   * last row does not leave a phantom strip below it.
   */
  gap?: number;
  scrollerRef: RefObject<HTMLElement | null>;
  /** Re-measure when the row count or viewport changes (e.g. action bar opened). */
  remeasureKey?: string | number;
  rowKey: (item: T, index: number) => string;
  listDataAttr?: string;
};

export function VirtualRows<T>({
  items,
  rowHeight,
  renderRow,
  overscan = 8,
  gap = 0,
  scrollerRef,
  remeasureKey,
  rowKey,
  listDataAttr,
}: VirtualRowsProps<T>) {
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(0);
  const frame = useRef(0);

  const read = useCallback(() => {
    const el = scrollerRef.current;
    if (!el) return;
    setScrollTop(el.scrollTop);
    setViewport(el.clientHeight);
  }, [scrollerRef]);

  // A cleared frame id in the cleanup keeps a trailing rAF from writing state
  // after the list unmounts (switching tools views while scrolling).
  useEffect(() => {
    const el = scrollerRef.current;
    if (!el) return;
    const onScroll = () => {
      if (frame.current) return;
      frame.current = window.requestAnimationFrame(() => {
        frame.current = 0;
        read();
      });
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    const ro = new ResizeObserver(read);
    ro.observe(el);
    read();
    return () => {
      el.removeEventListener("scroll", onScroll);
      ro.disconnect();
      if (frame.current) window.cancelAnimationFrame(frame.current);
      frame.current = 0;
    };
  }, [read, scrollerRef]);

  // Opening the action bar shortens the list viewport; the window must follow
  // immediately or the visible rows stay where the taller viewport put them.
  useLayoutEffect(read, [read, remeasureKey, items.length]);

  const total = Math.max(0, items.length * rowHeight - gap);
  const first = Math.max(0, Math.floor(scrollTop / rowHeight) - overscan);
  const visible = Math.ceil((viewport || rowHeight) / rowHeight) + overscan * 2;
  const last = Math.min(items.length, first + visible);

  const slice: ReactNode[] = [];
  for (let i = first; i < last; i += 1) {
    const style: CSSProperties = {
      position: "absolute",
      top: i * rowHeight,
      left: 0,
      right: 0,
      // The slot is `rowHeight` tall but only `rowHeight - gap` belongs to the
      // row: the rest is the visual gap, which the spacer does not count either.
      // Otherwise the last row hangs past the spacer and adds a phantom scroll.
      height: rowHeight - gap,
    };
    slice.push(
      <div key={rowKey(items[i], i)} style={style} data-virtual-row="" data-index={i}>
        {renderRow(items[i], i)}
      </div>,
    );
  }

  return (
    <div
      className="relative w-full shrink-0"
      style={{ height: total }}
      data-virtual-total={items.length}
      data-virtual-row-height={rowHeight}
      {...(listDataAttr ? { [listDataAttr]: "" } : {})}
    >
      {slice}
    </div>
  );
}
