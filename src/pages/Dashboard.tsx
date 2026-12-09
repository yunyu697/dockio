import { useCallback, useEffect, useState } from "react";
import {
  Trash2,
  Database,
  ImageIcon,
  FolderX,
  HardDrive,
  MemoryStick,
  Cpu,
  RefreshCw,
  CircleCheck,
  History,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { PageHeader } from "@/components/PageHeader";
import { ConfirmButton } from "@/components/ConfirmButton";
import {
  queryRecycleBin,
  emptyRecycleBin,
  querySearchIndex,
  rebuildSearchIndex,
  queryThumbnailCache,
  cleanupThumbnailCache,
  querySystemMetrics,
  queryTempFiles,
  scanTempFiles,
  formatBytes,
  RULE_TARGET_KEYS,
  type RecycleBinInfo,
  type SearchIndexInfo,
  type SystemMetrics,
  type TempFilesInfo,
  type ThumbnailCacheInfo,
} from "@/bridge/tauri";
import { useEventsStore } from "@/stores/events.store";

/** Ring gauge used by the disk card; stroke gradients are token colours only. */
function Donut({ percent, label }: { percent: number | null; label: string }) {
  const size = 132;
  const stroke = 12;
  const radius = (size - stroke) / 2;
  const circumference = 2 * Math.PI * radius;
  const value = Math.max(0, Math.min(100, percent ?? 0));
  const dash = (value / 100) * circumference;

  return (
    <div className="relative shrink-0" style={{ width: size, height: size }}>
      <svg width={size} height={size} className="-rotate-90">
        <defs>
          <linearGradient id="donut-stroke" x1="0" y1="0" x2="1" y2="1">
            <stop offset="0%" stopColor="#38bdf8" />
            <stop offset="100%" stopColor="#22d3ee" />
          </linearGradient>
        </defs>
        <circle
          cx={size / 2}
          cy={size / 2}
          r={radius}
          fill="none"
          stroke="rgba(255,255,255,0.08)"
          strokeWidth={stroke}
        />
        <circle
          cx={size / 2}
          cy={size / 2}
          r={radius}
          fill="none"
          stroke="url(#donut-stroke)"
          strokeWidth={stroke}
          strokeLinecap="round"
          strokeDasharray={`${dash} ${circumference}`}
          className="transition-all duration-500"
        />
      </svg>
      <div className="absolute inset-0 flex flex-col items-center justify-center">
        <span className="text-[26px] font-bold leading-8 text-primary">{label}</span>
        <span className="text-caption text-tertiary">已使用</span>
      </div>
    </div>
  );
}

function CardHead({
  icon,
  title,
  tone = "blue",
  action,
}: {
  icon: React.ReactNode;
  title: string;
  tone?: string;
  action?: React.ReactNode;
}) {
  return (
    <div className="flex items-center gap-2.5">
      <div className={`tile tile-${tone} tile-sm`}>{icon}</div>
      <span className="text-callout font-medium text-primary">{title}</span>
      {action && <div className="ml-auto">{action}</div>}
    </div>
  );
}

export function Dashboard() {
  const { t } = useTranslation();
  const events = useEventsStore((s) => s.events);
  const [bin, setBin] = useState<RecycleBinInfo | null>(null);
  const [index, setIndex] = useState<SearchIndexInfo | null>(null);
  const [thumb, setThumb] = useState<ThumbnailCacheInfo | null>(null);
  const [sys, setSys] = useState<SystemMetrics | null>(null);
  const [temp, setTemp] = useState<TempFilesInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [indexBusy, setIndexBusy] = useState(false);
  const [thumbBusy, setThumbBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    setError(null);
    // Each probe fills its own card: one slow or failing query must not blank
    // the whole dashboard, and a probe that never answers must not leave the
    // card spinning forever.
    const probe = <T,>(task: Promise<T>, apply: (v: T) => void) =>
      Promise.race([
        task,
        new Promise<never>((_, reject) =>
          setTimeout(() => reject(new Error("probe-timeout")), 8000),
        ),
      ])
        .then(apply)
        .catch((e) => {
          const message = String(e);
          setError(
            message.includes("probe-timeout")
              ? t("common.probeTimeout")
              : message,
          );
        });
    await Promise.allSettled([
      probe(queryRecycleBin(), setBin),
      probe(querySearchIndex(), setIndex),
      probe(queryThumbnailCache(), setThumb),
      probe(querySystemMetrics(), setSys),
    ]);
  }, [t]);

  useEffect(() => {
    refresh();
  }, [refresh]);

  // Temp size is a heavy disk walk: seed from the cache first, then let the
  // background scan fill the card once it finishes. It does not block the rest
  // of the dashboard.
  useEffect(() => {
    let cancelled = false;
    queryTempFiles()
      .then((cached) => {
        if (!cancelled && cached) setTemp(cached);
      })
      .catch(() => {});
    scanTempFiles()
      .then((info) => {
        if (!cancelled) setTemp(info);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);

  const onEmpty = async () => {
    setBusy(true);
    try {
      await emptyRecycleBin();
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const onRebuildIndex = async () => {
    setIndexBusy(true);
    try {
      await rebuildSearchIndex("reindex");
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setIndexBusy(false);
    }
  };

  const onCleanupThumb = async () => {
    setThumbBusy(true);
    try {
      await cleanupThumbnailCache();
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setThumbBusy(false);
    }
  };

  const memUsed = sys ? Math.max(0, sys.mem_total_bytes - sys.mem_available_bytes) : 0;
  const memPct =
    sys && sys.mem_total_bytes > 0 ? Math.round((memUsed / sys.mem_total_bytes) * 100) : null;
  const diskUsed = sys ? Math.max(0, sys.disk_total_bytes - sys.disk_free_bytes) : 0;
  const diskPct =
    sys && sys.disk_total_bytes > 0 ? Math.round((diskUsed / sys.disk_total_bytes) * 100) : null;
  const cpuPercent = sys && sys.cpu_percent >= 0 ? Math.round(sys.cpu_percent) : null;
  const diskScope = t("dashboard.diskScope", { root: sys?.disk_root ?? "C:" });

  return (
    <div>
      <PageHeader title={t("dashboard.title")} subtitle={t("dashboard.subtitle")} />

      {error && <div className="alert mb-4">{error}</div>}

      <div className="grid grid-cols-3 gap-4">
        {/* Disk */}
        <div className="card">
          <CardHead icon={<HardDrive className="h-4 w-4" />} title={t("dashboard.disk")} tone="blue" />
          <div className="mt-4 flex items-center gap-5">
            <Donut percent={diskPct} label={diskPct !== null ? `${diskPct}%` : "—"} />
            <div className="min-w-0 flex-1">
              <div className="text-footnote text-secondary">{diskScope}</div>
              <div className="mt-1 text-subhead text-primary">
                {sys
                  ? `${formatBytes(diskUsed)} / ${formatBytes(sys.disk_total_bytes)}`
                  : t("common.loading")}
              </div>
              <div className="mt-3 h-1.5 w-full overflow-hidden rounded-pill bg-white/10">
                <div
                  className="h-full rounded-pill bg-gradient-to-r from-[#38bdf8] to-[#22d3ee] transition-all duration-500"
                  style={{ width: `${diskPct ?? 0}%` }}
                />
              </div>
              <div className="mt-2 text-caption text-tertiary">
                {t("dashboard.available", { size: formatBytes(sys?.disk_free_bytes ?? 0) })}
              </div>
            </div>
          </div>
        </div>

        {/* Memory */}
        <div className="card">
          <CardHead
            icon={<MemoryStick className="h-4 w-4" />}
            title={t("dashboard.memory")}
            tone="teal"
          />
          <div className="mt-4">
            <div className="flex items-end justify-between">
              <div className="kpi-value">
                {sys ? formatBytes(memUsed) : "—"}
                <span className="ml-1 text-body font-normal text-tertiary">
                  / {sys ? formatBytes(sys.mem_total_bytes) : "—"}
                </span>
              </div>
              <span className="text-subhead text-primary">{memPct !== null ? `${memPct}%` : "—"}</span>
            </div>
            <div className="mt-3 h-1.5 w-full overflow-hidden rounded-pill bg-white/10">
              <div
                className="h-full rounded-pill bg-gradient-to-r from-[#2dd4bf] to-[#22d3ee] transition-all duration-500"
                style={{ width: `${memPct ?? 0}%` }}
              />
            </div>
            <div className="mt-4 grid grid-cols-2 gap-3">
              <div>
                <div className="text-caption text-tertiary">{t("dashboard.used")}</div>
                <div className="mt-0.5 text-subhead text-primary">{formatBytes(memUsed)}</div>
              </div>
              <div>
                <div className="text-caption text-tertiary">{t("dashboard.availableLabel")}</div>
                <div className="mt-0.5 text-subhead text-primary">
                  {sys ? formatBytes(sys.mem_available_bytes) : "—"}
                </div>
              </div>
            </div>
          </div>
        </div>

        {/* CPU */}
        <div className="card">
          <CardHead icon={<Cpu className="h-4 w-4" />} title={t("dashboard.cpu")} tone="orange" />
          <div className="mt-4">
            <div className="flex items-end justify-between">
              <div className="kpi-value">{cpuPercent !== null ? `${cpuPercent}%` : "—"}</div>
              <span className="text-caption text-tertiary">{t("dashboard.cpuNow")}</span>
            </div>
            <div className="mt-3 flex gap-1">
              {Array.from({ length: 24 }).map((_, i) => {
                const filled = cpuPercent !== null && i < Math.round((cpuPercent / 100) * 24);
                return (
                  <span
                    key={i}
                    className={`h-6 flex-1 rounded-sm ${
                      filled
                        ? "bg-gradient-to-t from-[#3f7cf6] to-[#22d3ee]"
                        : "bg-white/[0.06]"
                    }`}
                  />
                );
              })}
            </div>
            <div className="mt-4 flex items-center justify-between text-footnote text-secondary">
              <span>{t("dashboard.cpuHint")}</span>
              <button className="btn btn-ghost h-7 px-2 text-caption" onClick={refresh}>
                <RefreshCw className="h-3.5 w-3.5" />
                {t("common.retry")}
              </button>
            </div>
          </div>
        </div>
      </div>

      <div className="mt-4 grid grid-cols-2 gap-4">
        {/* Recycle bin */}
        <div className="card">
          <CardHead
            icon={<Trash2 className="h-4 w-4" />}
            title={t("dashboard.recycleBin")}
            tone="teal"
            action={
              <ConfirmButton
                label={t("dashboard.emptyNow")}
                confirmLabel={t("dashboard.emptyConfirm")}
                cancelLabel={t("rules.cancel")}
                onConfirm={onEmpty}
                disabled={busy || !bin}
              />
            }
          />
          <div className="mt-5 flex items-end justify-between gap-4">
            <div>
              <div className="kpi-value">{bin ? formatBytes(bin.size_bytes) : "—"}</div>
              <div className="mt-1 text-footnote text-secondary">
                {bin
                  ? t("dashboard.binItems", { count: bin.item_count })
                  : t("common.loading")}
              </div>
            </div>
            <div className="flex h-16 w-16 items-center justify-center rounded-xl bg-white/[0.04]">
              <Trash2 className="h-8 w-8 text-secondary" strokeWidth={1.4} />
            </div>
          </div>
          <div className="mt-4 flex items-center gap-1.5 text-caption text-tertiary">
            <CircleCheck className="h-3.5 w-3.5" />
            {t("dashboard.binHint")}
          </div>
        </div>

        {/* Search index */}
        <div className="card">
          <CardHead
            icon={<Database className="h-4 w-4" />}
            title={t("dashboard.searchIndex")}
            tone="blue"
            action={
              <button
                className="btn btn-secondary h-8 px-3 text-callout"
                onClick={onRebuildIndex}
                disabled={indexBusy || !index}
              >
                <RefreshCw className={`h-3.5 w-3.5 ${indexBusy ? "animate-spin" : ""}`} />
                {t("dashboard.rebuild")}
              </button>
            }
          />
          <div className="mt-5 flex items-end justify-between gap-4">
            <div>
              <div className="text-footnote text-secondary">Windows.edb</div>
              <div className="kpi-value mt-0.5">
                {index ? formatBytes(index.edb_size_bytes) : "—"}
              </div>
            </div>
            <div className="rounded-lg border border-border px-3 py-2 text-right">
              <div className="text-caption text-tertiary">{t("dashboard.indexStatus")}</div>
              <div className="mt-0.5 inline-flex items-center gap-1.5 text-footnote text-success">
                <span className="h-1.5 w-1.5 rounded-full bg-success" />
                {index ? t(`dashboard.status.${index.status}`) : t("common.loading")}
              </div>
            </div>
          </div>
          <div className="mt-4 grid grid-cols-2 gap-3 text-footnote">
            <div className="flex items-center gap-2 text-secondary">
              <Database className="h-3.5 w-3.5 text-tertiary" />
              {index ? t("dashboard.indexItems", { count: index.item_count }) : "—"}
            </div>
            <div className="flex items-center gap-2 text-secondary">
              <History className="h-3.5 w-3.5 text-tertiary" />
              {index && index.items_to_index > 0
                ? t("dashboard.indexPending", { count: index.items_to_index })
                : t("dashboard.indexClean")}
            </div>
          </div>
        </div>
      </div>

      <div className="mt-4 grid grid-cols-3 gap-4">
        {/* Thumbnail cache */}
        <div className="card">
          <CardHead
            icon={<ImageIcon className="h-4 w-4" />}
            title={t("dashboard.thumbnailCache")}
            tone="violet"
          />
          <div className="mt-4 kpi-value">{thumb ? formatBytes(thumb.size_bytes) : "—"}</div>
          <div className="mt-1 text-footnote text-secondary">
            {thumb ? `${thumb.file_count} ${t("common.items")}` : t("common.loading")}
          </div>
          <div className="mt-4 flex gap-2">
            <ConfirmButton
              label={t("dashboard.clearThumb")}
              confirmLabel={t("dashboard.clearConfirm")}
              cancelLabel={t("rules.cancel")}
              onConfirm={onCleanupThumb}
              className="btn-secondary"
              disabled={thumbBusy || !thumb}
            />
          </div>
        </div>

        {/* Temp files */}
        <div className="card">
          <CardHead
            icon={<FolderX className="h-4 w-4" />}
            title={t("dashboard.tempFiles")}
            tone="orange"
          />
          <div className="mt-4 kpi-value">{temp ? formatBytes(temp.size_bytes) : "—"}</div>
          <div className="mt-1 text-footnote text-secondary">
            {temp ? `${temp.file_count} ${t("common.items")}` : t("common.loading")}
          </div>
          <div className="mt-4 text-caption text-tertiary">{t("dashboard.tempHint")}</div>
        </div>

        {/* Recent activity */}
        <div className="card">
          <CardHead
            icon={<History className="h-4 w-4" />}
            title={t("dashboard.recentActivity")}
            tone="green"
          />
          <div className="mt-3.5 space-y-2.5">
            {events.length === 0 ? (
              <div className="text-footnote text-tertiary">{t("dashboard.noActivity")}</div>
            ) : (
              events.slice(0, 4).map((ev, i) => {
                const key = RULE_TARGET_KEYS[ev.target] ?? ev.target;
                return (
                  <div key={`${ev.fired_at}-${i}`} className="flex items-start gap-2.5">
                    <span className="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-success" />
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-footnote text-primary">
                        {t(`rules.${key}`)}
                      </div>
                      <div className="text-caption text-tertiary">
                        {new Date(ev.fired_at).toLocaleString()}
                      </div>
                    </div>
                    <span className="shrink-0 text-caption text-secondary">
                      {ev.executed ? t("dashboard.firedAuto") : t("dashboard.firedNotify")}
                    </span>
                  </div>
                );
              })
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
