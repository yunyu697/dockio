import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowLeft, ChevronRight, Loader2, RefreshCw, ScanSearch, Square } from "lucide-react";
import { useTranslation } from "react-i18next";
import { PageHeader } from "@/components/PageHeader";
import {
  diskUsageCancel,
  diskUsageDrives,
  diskUsageLevel,
  diskUsageScan,
  diskUsageStatus,
  formatBytes,
  onDiskUsageDone,
  onDiskUsageProgress,
  type DuChild,
  type DuDone,
  type DuDrive,
  type DuLevel,
  type DuProgress,
  type DuStopReason,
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
  /** When the walk we are looking at ended, in this view's lifetime. Null means
   * the result was inherited from an earlier visit and has no readable clock. */
  const [doneAt, setDoneAt] = useState<number | null>(null);
  const [scanning, setScanning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [hover, setHover] = useState<{ key: string; x: number; y: number } | null>(null);
  const [box, setBox] = useState({ w: 0, h: 0 });

  const mapRef = useRef<HTMLDivElement | null>(null);
  /** Directory currently shown. Kept in a ref so the poller always reads the
   * latest one without re-arming the interval. */
  const drillRef = useRef(0);
  /** The backend outlives this component: a scan keeps walking while the user
   * is on another page. This flag stops the mount-time probe from overwriting
   * a scan the user just started by hand. */
  const startedHere = useRef(false);

  const loadLevel = useCallback(async (id: number) => {
    try {
      const slice = await diskUsageLevel(id, LIST_N);
      drillRef.current = slice.id;
      setLevel(slice);
      return slice;
    } catch (e) {
      setError(String(e));
      return undefined;
    }
  }, []);

  /** Take over whatever the backend is doing — running walk or finished tree.
   * Without this, leaving the page mid-scan and coming back showed an idle
   * "start scan" over a walk that was still eating the disk. */
  const attach = useCallback(async () => {
    try {
      const status = await diskUsageStatus();
      if (!status.root) return false;
      setRoot((prev) => prev || status.root);
      drillRef.current = 0;
      if (status.running) {
        setScanning(true);
        setDone(null);
        setDoneAt(null);
      } else if (status.finished) {
        setScanning(false);
        setDone({
          root: status.root,
          total_bytes: status.bytes,
          files: status.scanned,
          dirs: status.dirs,
          denied: status.denied,
          stop_reason: status.stop_reason,
          elapsed_ms: status.elapsed_ms,
        });
        setDoneAt(null);
      } else {
        return false;
      }
      await loadLevel(0);
      return true;
    } catch {
      return false;
    }
  }, [loadLevel]);

  /** Drill to another directory (crumb or block click). */
  const drillTo = useCallback(
    (id: number) => {
      setHover(null);
      setError(null);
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

  // Re-attach to a walk that started before this component existed.
  useEffect(() => {
    let alive = true;
    void (async () => {
      if (startedHere.current) return;
      const attached = await attach();
      if (!alive || !attached) return;
    })();
    return () => {
      alive = false;
    };
  }, [attach]);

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
      setDoneAt(Date.now());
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
  // waiting behind a progress bar. The first few reads come fast: the first
  // frame should have blocks, not a spinner, and the root level is usually
  // spliced within a couple hundred milliseconds.
  useEffect(() => {
    if (!scanning) return;
    let stopped = false;
    let timer = 0;
    let fast = 0;

    const tick = async () => {
      const slice = await loadLevel(drillRef.current);
      if (stopped) return;
      if (slice && !slice.scanning) {
        // The walk ended without us hearing the event (unmounted, or the event
        // landed before the listener was armed). Re-read the summary.
        setScanning(false);
        void attach();
        return;
      }
      const empty = !slice || (slice.children.length === 0 && slice.own_size === 0);
      if (empty && fast < 12) {
        fast += 1;
        timer = window.setTimeout(tick, 120);
      } else {
        timer = window.setTimeout(tick, 400);
      }
    };

    void tick();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [scanning, loadLevel, attach]);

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
    startedHere.current = true;
    setError(null);
    setLevel(null);
    setDone(null);
    setDoneAt(null);
    setProgress(null);
    drillRef.current = 0;
    setScanning(true);
    try {
      await diskUsageScan(root);
    } catch (e) {
      const code = String(e);
      // "busy" means a walk we did not start is still going: join it rather
      // than dropping into an idle state nobody can stop.
      if (code.includes("busy")) {
        const attached = await attach();
        if (!attached) setScanning(false);
        return;
      }
      setScanning(false);
      setError(code.includes("not_a_dir") ? t("tools.duErrNotDir") : code);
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

  const finishClock = doneAt
    ? new Date(doneAt).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })
    : null;
  const stopReason: DuStopReason = done?.stop_reason ?? "none";

  /** The status line says three different things, not two: running, stopped by
   * hand, finished. Calling a manual stop "scanned" is what made the old view
   * lie about the result. */
  const statusText = scanning
    ? t("tools.duLive", {
        count: progress?.scanned ?? level?.files ?? 0,
        size: formatBytes(progress?.bytes ?? level?.size ?? 0),
      })
    : !done
      ? ""
      : stopReason === "cancelled"
        ? t("tools.duStopped", { time: finishClock ?? "" })
        : finishClock
          ? t("tools.duCached", { time: finishClock })
          : t("tools.duCachedBare");

  const dotTone = scanning
    ? "animate-pulse bg-accent"
    : stopReason === "none"
      ? "bg-success"
      : stopReason === "cancelled"
        ? "bg-tertiary"
        : "bg-warning";

  const reasonNote = !done || stopReason === "none" ? null : stopReason === "cancelled"
    ? { text: t("tools.duStopNote"), warn: false }
    : stopReason === "files"
      ? { text: t("tools.duCapFiles"), warn: true }
      : stopReason === "nodes"
        ? { text: t("tools.duCapNodes"), warn: true }
        : { text: t("tools.duCapDepth"), warn: true };

  return (
    <div className="flex h-full min-h-0 flex-col">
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

      <div className="card flex min-h-0 flex-1 flex-col">
        {error && <div className="mb-3 text-body text-danger">{error}</div>}

        {/* Breadcrumb — every crumb is a jump target. The hit box is padded past
            the 28px row so a 18px label still gives a 34px target. */}
        <div className="flex h-7 items-center gap-1.5 text-callout text-secondary">
          {level ? (
            level.crumbs.map((crumb, i) => (
              <span key={crumb.id} className="flex min-w-0 items-center gap-1.5">
                {i > 0 && <ChevronRight className="h-3.5 w-3.5 shrink-0 text-tertiary" />}
                <button
                  className={`-mx-2 -my-2 max-w-[220px] truncate px-2 py-2 transition-colors hover:text-primary ${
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
          {level && statusText && (
            <span
              className="ml-auto flex items-center gap-1.5 text-footnote text-tertiary"
              title={scanning ? t("tools.duCursor", { path: progress?.current ?? "" }) : undefined}
            >
              <span className={`h-1.5 w-1.5 rounded-pill ${dotTone}`} />
              {statusText}
            </span>
          )}
        </div>

        {!level ? (
          scanning ? (
            <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-2 text-center">
              <Loader2 className="h-5 w-5 animate-spin text-accent" />
              <div className="text-body text-secondary">{t("tools.duScanning")}</div>
              <div className="max-w-[520px] truncate text-footnote text-tertiary" title={progress?.current ?? ""}>
                {progress?.current ?? t("tools.duStarting")}
              </div>
            </div>
          ) : (
            <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-2 text-center">
              <div className="text-body text-secondary">{t("tools.duEmptyHint")}</div>
            </div>
          )
        ) : (
          <>
            <div className="mt-2 flex min-h-0 flex-1 gap-4">
              {/* Treemap */}
              <div
                ref={mapRef}
                data-du-map=""
                className="relative h-full min-w-0 flex-1 overflow-hidden rounded-[10px] bg-[var(--color-inset)]"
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
                        aria-disabled={!drillable}
                        className={`absolute overflow-hidden rounded-sm text-left transition-[filter] duration-100 ${
                          drillable ? "cursor-pointer" : "cursor-default"
                        }`}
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
                    className="pointer-events-none absolute z-10 w-[274px] rounded-[9px] border border-border-strong bg-[var(--color-surface-raised)] p-3 shadow-pop"
                    style={{
                      left: Math.min(Math.max(hoverCell.rect.x + 10, 8), Math.max(8, box.w - 282)),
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
                    <div className="mt-2 border-t border-border pt-2 text-caption text-secondary">
                      {hoverCell.child?.has_children ? t("tools.duDrill") : t("tools.duLeaf")}
                    </div>
                  </div>
                )}
              </div>

              {/* Top list — exact numbers for the same blocks */}
              <div className="flex min-h-0 w-[296px] shrink-0 flex-col">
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
                        aria-disabled={!drillable}
                        className={`row-hover grid grid-cols-[18px_1fr_auto] items-center gap-2 rounded-sm px-1.5 py-[3.5px] text-left ${
                          drillable ? "cursor-pointer" : "cursor-default"
                        }`}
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
                          <span className="block truncate text-[13px] leading-[17px] text-primary">{item.label}</span>
                          <span className="mt-1 block h-[3px] overflow-hidden rounded-pill bg-[var(--chart-track)]">
                            <span
                              className="block h-full rounded-pill bg-accent"
                              style={{
                                width: `${maxItem > 0 ? Math.max(2, (item.size / maxItem) * 100) : 0}%`,
                              }}
                            />
                          </span>
                        </span>
                        <span className="text-right text-[12px] leading-4 text-secondary" style={{ fontVariantNumeric: "tabular-nums" }}>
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

            <div
              className="mt-2.5 flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-border pt-2.5 text-footnote text-tertiary"
              style={{ fontVariantNumeric: "tabular-nums" }}
            >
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
              {reasonNote && (
                <span className={reasonNote.warn ? "text-warning" : undefined}>{reasonNote.text}</span>
              )}
            </div>
          </>
        )}
      </div>
    </div>
  );
}
