import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowLeft, ChevronRight, Loader2, RefreshCw, ScanSearch, Square } from "lucide-react";
import { useTranslation } from "react-i18next";
import { PageHeader } from "@/components/PageHeader";
import {
  diskUsageCancel,
  diskUsageDrives,
  diskUsageLevel,
  diskUsageScan,
  formatBytes,
  onDiskUsageDone,
  onDiskUsageProgress,
  type DuChild,
  type DuDone,
  type DuDrive,
  type DuLevel,
  type DuProgress,
} from "@/bridge/tauri";

/** Blocks on the map and rows in the list share one cap, so both tell the same
 * story; everything past it folds into a single "other" tile. */
const LIST_N = 12;

type Rect = { x: number; y: number; w: number; h: number };

/**
 * Squarified treemap (Bruls, Huizing, van Wijk). Values are laid out in the
 * order given, which must be descending so the biggest block lands top-left.
 * Areas are proportional to `values`; the caller passes pixel dimensions.
 */
function squarify(values: number[], w: number, h: number): Rect[] {
  const rects: Rect[] = [];
  const total = values.reduce((sum, v) => sum + v, 0);
  if (total <= 0 || w <= 0 || h <= 0) return rects;

  let rest = values.map((v, i) => ({ i, a: (v / total) * w * h }));
  let x = 0;
  let y = 0;
  let rw = w;
  let rh = h;

  while (rest.length > 0) {
    const side = Math.min(rw, rh);
    let row: { i: number; a: number }[] = [];
    let rowArea = 0;
    let best = Number.POSITIVE_INFINITY;

    for (const candidate of rest) {
      const thickness = (rowArea + candidate.a) / side;
      let worst = 0;
      for (const item of [...row, candidate]) {
        const length = item.a / thickness;
        worst = Math.max(worst, Math.max(thickness / length, length / thickness));
      }
      if (row.length === 0 || worst <= best) {
        row = [...row, candidate];
        rowArea += candidate.a;
        best = worst;
      } else {
        break;
      }
    }

    // Place the row along the shorter remaining side.
    if (rw >= rh) {
      const colW = rowArea / rh;
      let oy = y;
      for (const item of row) {
        const cellH = item.a / colW;
        rects[item.i] = { x, y: oy, w: colW, h: cellH };
        oy += cellH;
      }
      x += colW;
      rw -= colW;
    } else {
      const rowH = rowArea / rw;
      let ox = x;
      for (const item of row) {
        const cellW = item.a / rowH;
        rects[item.i] = { x: ox, y, w: cellW, h: rowH };
        ox += cellW;
      }
      y += rowH;
      rh -= rowH;
    }
    rest = rest.slice(row.length);
  }
  return rects;
}

interface Props {
  onBack: () => void;
}

export function DiskUsageView({ onBack }: Props) {
  const { t } = useTranslation();

  const [drives, setDrives] = useState<DuDrive[]>([]);
  const [root, setRoot] = useState("");
  const [level, setLevel] = useState<DuLevel | null>(null);
  const [progress, setProgress] = useState<DuProgress | null>(null);
  const [done, setDone] = useState<DuDone | null>(null);
  const [scanning, setScanning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [hover, setHover] = useState<{ key: string; x: number; y: number } | null>(null);
  const [box, setBox] = useState({ w: 0, h: 0 });

  const mapRef = useRef<HTMLDivElement | null>(null);
  /** Directory currently shown. Kept in a ref so the poller always reads the
   * latest one without re-arming the interval. */
  const drillRef = useRef(0);

  const loadLevel = useCallback(async (id: number) => {
    try {
      const slice = await diskUsageLevel(id, LIST_N);
      drillRef.current = slice.id;
      setLevel(slice);
      setError(null);
      return slice;
    } catch (e) {
      setError(String(e));
      return undefined;
    }
  }, []);

  /** Drill to another directory (crumb or block click). */
  const drillTo = useCallback(
    (id: number) => {
      setHover(null);
      void loadLevel(id);
    },
    [loadLevel],
  );

  // Drives are cheap to enumerate; do it once per visit.
  useEffect(() => {
    let alive = true;
    void diskUsageDrives()
      .then((list) => {
        if (!alive) return;
        setDrives(list);
        setRoot((prev) => prev || list[0]?.root || "");
      })
      .catch((e) => alive && setError(String(e)));
    return () => {
      alive = false;
    };
  }, []);

  // Scan lifecycle is push-based: progress ticks, then one done event.
  useEffect(() => {
    let disposed = false;
    let unlistenProgress: (() => void) | undefined;
    let unlistenDone: (() => void) | undefined;

    void onDiskUsageProgress((p) => {
      if (!disposed) setProgress(p);
    }).then((fn) => {
      if (disposed) fn();
      else unlistenProgress = fn;
    });

    void onDiskUsageDone((d) => {
      if (disposed) return;
      setScanning(false);
      setDone(d);
      void loadLevel(drillRef.current);
    }).then((fn) => {
      if (disposed) fn();
      else unlistenDone = fn;
    });

    return () => {
      disposed = true;
      unlistenProgress?.();
      unlistenDone?.();
    };
  }, [loadLevel]);

  // While the walk runs, the tree keeps growing, so the visible level is re-read
  // on a short interval. That is what makes the map fill in live instead of
  // waiting behind a progress bar. Polling stops on the done event, and also
  // self-terminates if the backend reports the tree finished.
  useEffect(() => {
    if (!scanning) return;
    let stopped = false;
    void loadLevel(drillRef.current);
    const timer = window.setInterval(() => {
      if (stopped) return;
      void loadLevel(drillRef.current).then((slice) => {
        if (slice && !slice.scanning) setScanning(false);
      });
    }, 400);
    return () => {
      stopped = true;
      window.clearInterval(timer);
    };
  }, [scanning, loadLevel]);

  // The map draws in pixel space, so it needs the real content box, not a guess.
  // It is measured synchronously on mount so the first live frame already has
  // blocks instead of flashing the "waiting" overlay for one paint.
  useLayoutEffect(() => {
    const el = mapRef.current;
    if (!el) return;
    setBox({ w: el.clientWidth, h: el.clientHeight });
    const ro = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect) setBox({ w: rect.width, h: rect.height });
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [level === null]);

  async function startScan() {
    if (!root || scanning) return;
    setError(null);
    setLevel(null);
    setDone(null);
    setProgress(null);
    drillRef.current = 0;
    setScanning(true);
    try {
      await diskUsageScan(root);
    } catch (e) {
      setScanning(false);
      setError(String(e));
    }
  }

  async function stopScan() {
    try {
      await diskUsageCancel();
    } catch (e) {
      setError(String(e));
    }
  }

  // One ranked list feeds both the map and the side list, so a block and its row
  // always say the same thing. The folder's own files are an item like any other:
  // on a drive root they are often the single biggest chunk.
  const items = useMemo(() => {
    if (!level) return [];
    const list: {
      key: string;
      label: string;
      size: number;
      files: number;
      child?: DuChild;
      others: number;
    }[] = [];
    if (level.own_size > 0) {
      list.push({
        key: "self",
        label: t("tools.duSelfFiles"),
        size: level.own_size,
        files: level.own_files,
        others: 0,
      });
    }
    for (const child of level.children) {
      if (child.size <= 0) continue;
      list.push({
        key: `c${child.id}`,
        label: child.name,
        size: child.size,
        files: child.files,
        child,
        others: 0,
      });
    }
    if (level.other_size > 0) {
      list.push({
        key: "other",
        label: t("tools.duOther", { count: level.other_count }),
        size: level.other_size,
        files: 0,
        others: level.other_count,
      });
    }
    return list.sort((a, b) => b.size - a.size);
  }, [level, t]);

  const cells = useMemo(() => {
    const rects = squarify(items.map((item) => item.size), box.w, box.h);
    return items
      .map((item, rank) => ({ ...item, rank, rect: rects[rank] }))
      .filter((cell): cell is typeof cell & { rect: Rect } => Boolean(cell.rect));
  }, [items, box.w, box.h]);

  const hoverCell = useMemo(
    () => (hover ? cells.find((c) => c.key === hover.key) : undefined),
    [hover, cells],
  );

  const total = level?.size ?? 0;
  const maxItem = items[0]?.size ?? 0;

  const finishClock = done
    ? new Date().toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })
    : null;

  return (
    <div>
      <PageHeader
        title={t("tools.diskUsage")}
        subtitle={t("tools.duSubtitle")}
        action={
          <div className="flex items-center gap-2">
            <button className="btn btn-ghost" onClick={onBack}>
              <ArrowLeft className="h-4 w-4" />
              {t("tools.back")}
            </button>
            {drives.length > 0 && (
              <select
                className="input"
                value={root}
                disabled={scanning}
                onChange={(e) => setRoot(e.target.value)}
                aria-label={t("tools.duDrive")}
              >
                {drives.map((d) => (
                  <option key={d.root} value={d.root}>
                    {d.label}
                  </option>
                ))}
              </select>
            )}
            {scanning ? (
              <button className="btn btn-secondary" onClick={() => void stopScan()}>
                <Square className="h-4 w-4" />
                {t("tools.duStop")}
              </button>
            ) : (
              <button className="btn btn-accent" disabled={!root} onClick={() => void startScan()}>
                {done ? <RefreshCw className="h-4 w-4" /> : <ScanSearch className="h-4 w-4" />}
                {done ? t("tools.duRescan") : t("tools.duScan")}
              </button>
            )}
          </div>
        }
      />

      <div className="card flex flex-col">
        {error && <div className="mb-3 text-body text-danger">{error}</div>}

        {/* Breadcrumb — every crumb is a jump target. */}
        <div className="flex h-7 items-center gap-1.5 text-callout text-secondary">
          {level ? (
            level.crumbs.map((crumb, i) => (
              <span key={crumb.id} className="flex min-w-0 items-center gap-1.5">
                {i > 0 && <ChevronRight className="h-3.5 w-3.5 shrink-0 text-tertiary" />}
                <button
                  className={`max-w-[220px] truncate transition-colors hover:text-primary ${
                    i === level.crumbs.length - 1 ? "font-semibold text-primary" : ""
                  }`}
                  onClick={() => drillTo(crumb.id)}
                >
                  {crumb.name}
                </button>
              </span>
            ))
          ) : (
            <span className="text-tertiary">{t("tools.duIdle")}</span>
          )}
          {level && (
            <span className="ml-auto flex items-center gap-1.5 text-footnote text-tertiary">
              <span
                className={`h-1.5 w-1.5 rounded-pill ${scanning ? "animate-pulse bg-accent" : "bg-success"}`}
              />
              {scanning
                ? t("tools.duLive", {
                    count: progress?.scanned ?? level.files,
                    size: formatBytes(progress?.bytes ?? level.size),
                  })
                : finishClock
                  ? t("tools.duCached", { time: finishClock })
                  : ""}
            </span>
          )}
        </div>

        {!level ? (
          scanning ? (
            <div className="flex flex-1 flex-col items-center justify-center gap-2 py-24 text-center">
              <Loader2 className="h-5 w-5 animate-spin text-accent" />
              <div className="text-body text-secondary">{t("tools.duScanning")}</div>
              <div className="max-w-[520px] truncate text-footnote text-tertiary" title={progress?.current ?? ""}>
                {progress?.current ?? t("tools.duStarting")}
              </div>
            </div>
          ) : (
            <div className="flex flex-1 flex-col items-center justify-center gap-2 py-24 text-center">
              <div className="text-body text-secondary">{t("tools.duEmptyState")}</div>
              <div className="text-footnote text-tertiary">{t("tools.duEmptyHint")}</div>
            </div>
          )
        ) : (
          <>
            <div className="mt-2 flex min-h-0 gap-4">
              {/* Treemap */}
              <div
                ref={mapRef}
                className="relative h-[430px] min-w-0 flex-1 overflow-hidden rounded-lg bg-[var(--color-inset)]"
                onMouseLeave={() => setHover(null)}
              >
                {cells.length === 0 ? (
                  <div className="flex h-full flex-col items-center justify-center gap-1 text-center">
                    {level.scanning ? (
                      <>
                        <Loader2 className="h-4 w-4 animate-spin text-accent" />
                        <div className="text-body text-secondary">{t("tools.duScanning")}</div>
                        <div className="text-footnote text-tertiary">{t("tools.duArrivingHint")}</div>
                      </>
                    ) : (
                      <>
                        <div className="text-body text-secondary">{t("tools.duNoChildren")}</div>
                        <div className="text-footnote text-tertiary">
                          {t("tools.duLeafNote", {
                            files: level.files.toLocaleString(),
                            size: formatBytes(level.size),
                          })}
                        </div>
                      </>
                    )}
                  </div>
                ) : (
                  cells.map((cell) => {
                    const w = Math.max(0, cell.rect.w - 2);
                    const h = Math.max(0, cell.rect.h - 2);
                    const tone = cell.key === "other" ? "var(--chart-other)" : `var(--chart-${Math.min(cell.rank + 1, 5)})`;
                    const soft = cell.rank >= 3;
                    const showLabel = w > 78 && h > 44;
                    const showSize = w > 78 && h > 64;
                    const drillable = Boolean(cell.child?.has_children);
                    return (
                      <button
                        key={cell.key}
                        type="button"
                        disabled={!drillable}
                        className="absolute overflow-hidden rounded-sm text-left transition-[filter] duration-100 disabled:cursor-default"
                        style={{
                          left: cell.rect.x + 1,
                          top: cell.rect.y + 1,
                          width: w,
                          height: h,
                          background: tone,
                          color: soft ? "var(--chart-label-soft)" : "var(--chart-label)",
                          boxShadow:
                            hover?.key === cell.key
                              ? "inset 0 0 0 2px var(--chart-focus)"
                              : undefined,
                        }}
                        onMouseEnter={() =>
                          setHover({
                            key: cell.key,
                            x: cell.rect.x,
                            y: cell.rect.y,
                          })
                        }
                        onClick={() => {
                          if (cell.child && drillable) drillTo(cell.child.id);
                        }}
                      >
                        {showLabel && (
                          <span className="block px-2.5 pt-1.5">
                            <span className="block truncate text-[14px] font-semibold leading-[18px]">
                              {cell.label}
                            </span>
                            {showSize && (
                              <span className="mt-0.5 block truncate text-[11.5px] leading-4 opacity-80">
                                {formatBytes(cell.size)} ·{" "}
                                {total > 0 ? ((cell.size / total) * 100).toFixed(1) : "0.0"}%
                              </span>
                            )}
                          </span>
                        )}
                      </button>
                    );
                  })
                )}

                {hoverCell && hover && hover.x >= 0 && (
                  <div
                    className="pointer-events-none absolute z-10 w-[268px] rounded-md border border-border-strong bg-[var(--color-surface-raised)] p-3 shadow-pop"
                    style={{
                      left: Math.min(Math.max(hoverCell.rect.x + 10, 8), Math.max(8, box.w - 276)),
                      top: Math.min(hoverCell.rect.y + 10, Math.max(8, box.h - 172)),
                    }}
                  >
                    <div className="break-all text-footnote text-primary">
                      {hoverCell.child
                        ? `${level.path}\\${hoverCell.child.name}`
                        : hoverCell.key === "self"
                          ? `${level.path}\\*`
                          : hoverCell.label}
                    </div>
                    <div className="mt-2 flex justify-between text-footnote text-secondary">
                      <span>{t("tools.duSize")}</span>
                      <span className="font-semibold text-primary" style={{ fontVariantNumeric: "tabular-nums" }}>
                        {formatBytes(hoverCell.size)} ·{" "}
                        {total > 0 ? ((hoverCell.size / total) * 100).toFixed(1) : "0.0"}%
                      </span>
                    </div>
                    {(hoverCell.child || hoverCell.key === "self") && (
                      <div className="mt-1 flex justify-between text-footnote text-secondary">
                        <span>{t("tools.duFileCount")}</span>
                        <span className="font-semibold text-primary" style={{ fontVariantNumeric: "tabular-nums" }}>
                          {hoverCell.child
                            ? `${hoverCell.child.files.toLocaleString()} / ${hoverCell.child.dirs.toLocaleString()}`
                            : hoverCell.files.toLocaleString()}
                        </span>
                      </div>
                    )}
                    <div className="mt-2 border-t border-border pt-2 text-caption text-tertiary">
                      {hoverCell.child?.has_children ? t("tools.duDrill") : t("tools.duLeaf")}
                    </div>
                  </div>
                )}
              </div>

              {/* Top list — exact numbers for the same blocks */}
              <div className="flex w-[296px] shrink-0 flex-col">
                <div className="flex items-baseline justify-between pb-2">
                  <div className="section-title">{t("tools.duTop", { count: LIST_N })}</div>
                  <div className="text-caption text-tertiary">{formatBytes(total)}</div>
                </div>
                <div className="flex flex-col gap-0.5 overflow-hidden">
                  {items.slice(0, LIST_N).map((item, i) => {
                    const share = total > 0 ? item.size / total : 0;
                    const drillable = Boolean(item.child?.has_children);
                    return (
                      <button
                        key={item.key}
                        type="button"
                        disabled={!drillable}
                        className="row-hover grid grid-cols-[18px_1fr_auto] items-center gap-2 rounded-sm px-1.5 py-[3.5px] text-left disabled:cursor-default"
                        style={{
                          background:
                            hover?.key === item.key ? "var(--color-accent-soft)" : undefined,
                        }}
                        onMouseEnter={() => setHover({ key: item.key, x: -1, y: -1 })}
                        onClick={() => item.child && drillable && drillTo(item.child.id)}
                      >
                        <span className="text-right text-caption text-tertiary" style={{ fontVariantNumeric: "tabular-nums" }}>
                          {i + 1}
                        </span>
                        <span className="min-w-0">
                          <span className="block truncate text-callout text-primary">{item.label}</span>
                          <span className="mt-1 block h-[3px] overflow-hidden rounded-pill bg-[var(--chart-track)]">
                            <span
                              className="block h-full rounded-pill bg-accent"
                              style={{
                                width: `${maxItem > 0 ? Math.max(2, (item.size / maxItem) * 100) : 0}%`,
                              }}
                            />
                          </span>
                        </span>
                        <span className="text-right text-footnote text-secondary" style={{ fontVariantNumeric: "tabular-nums" }}>
                          {formatBytes(item.size)}
                          <span className="block text-[10.5px] leading-[13px] text-tertiary">
                            {(share * 100).toFixed(1)}%
                          </span>
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>
            </div>

            <div className="mt-2.5 flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-border pt-2.5 text-footnote text-tertiary" style={{ fontVariantNumeric: "tabular-nums" }}>
              <span className="text-secondary">
                {t("tools.duFooterFiles", {
                  files: level.files.toLocaleString(),
                  dirs: level.dirs.toLocaleString(),
                })}
              </span>
              {done && <span>{t("tools.duElapsed", { seconds: (done.elapsed_ms / 1000).toFixed(1) })}</span>}
              {done && done.denied > 0 && (
                <span>{t("tools.duDenied", { count: done.denied })}</span>
              )}
              {done?.truncated && <span className="text-warning">{t("tools.duTruncated")}</span>}
              {scanning ? (
                <span className="ml-auto flex min-w-0 items-center gap-1.5">
                  <span className="h-1.5 w-1.5 shrink-0 animate-pulse rounded-pill bg-accent" />
                  <span className="truncate" title={progress?.current ?? ""}>
                    {progress?.current ?? t("tools.duStarting")}
                  </span>
                </span>
              ) : (
                <span className="ml-auto text-tertiary">{t("tools.duReadOnly")}</span>
              )}
            </div>
          </>
        )}
      </div>
    </div>
  );
}
