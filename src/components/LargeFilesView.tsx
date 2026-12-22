import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Copy, FileSearch, Loader2, Square, X } from "lucide-react";
import {
  formatBytes,
  largeFilesCancel,
  largeFilesRoots,
  largeFilesScan,
  largeFilesStatus,
  onLargeFilesDone,
  onLargeFilesProgress,
  writeClipboardText,
  type LargeFilesProgress,
  type LargeFilesResult,
  type LargeFilesRoot,
} from "@/bridge/tauri";

/**
 * 大文件扫描 v2。
 *
 * 两件事这版才做对：
 * 1. 扫哪里由用户定——一个塞满的 D 盘不该因为「不在个人文件夹底下」就永远
 *    搜不出来；盘符与个人目录都能选，多选。
 * 2. 年龄是条件之一——真正占着不肯走的，多半是一两年没人碰的东西。
 *
 * 只读：只 stat，不打开、不改、不删。扫描在后台线程跑，可随时停止。
 */

const THRESHOLDS: { mb: number; key: string }[] = [
  { mb: 100, key: "lfSize100" },
  { mb: 500, key: "lfSize500" },
  { mb: 1024, key: "lfSize1g" },
  { mb: 5120, key: "lfSize5g" },
];

const AGES: { days: number; key: string }[] = [
  { days: 0, key: "lfAgeAny" },
  { days: 180, key: "lfAge180" },
  { days: 365, key: "lfAge365" },
  { days: 730, key: "lfAge730" },
];

type SortKey = "size" | "age" | "name";

export function LargeFilesView() {
  const { t } = useTranslation();
  const [roots, setRoots] = useState<LargeFilesRoot[]>([]);
  const [picked, setPicked] = useState<string[]>([]);
  const [minMb, setMinMb] = useState(500);
  const [olderDays, setOlderDays] = useState(180);
  const [scanning, setScanning] = useState(false);
  const [progress, setProgress] = useState<LargeFilesProgress | null>(null);
  const [result, setResult] = useState<LargeFilesResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [sort, setSort] = useState<SortKey>("size");
  const [copied, setCopied] = useState<string | null>(null);

  // 可扫的根：个人目录默认勾上，盘符留给用户自己加——整盘扫一遍是要花时间的。
  useEffect(() => {
    let alive = true;
    void largeFilesRoots()
      .then((list) => {
        if (!alive) return;
        setRoots(list);
        setPicked(list.filter((r) => r.kind === "folder").map((r) => r.path));
      })
      .catch((err) => alive && setError(String(err)));
    return () => {
      alive = false;
    };
  }, []);

  // 视图被换掉再回来时，接上还在跑的扫描，或把上一次的结论接回来。
  useEffect(() => {
    let alive = true;
    void largeFilesStatus()
      .then((status) => {
        if (!alive) return;
        setScanning(status.running);
        if (status.running) setProgress(status.progress);
        if (status.result) setResult(status.result);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    let disposed = false;
    let offProgress: (() => void) | undefined;
    let offDone: (() => void) | undefined;

    void onLargeFilesProgress((p) => {
      if (!disposed) setProgress(p);
    }).then((fn) => {
      if (disposed) fn();
      else offProgress = fn;
    });

    void onLargeFilesDone((r) => {
      if (disposed) return;
      setScanning(false);
      setResult(r);
    }).then((fn) => {
      if (disposed) fn();
      else offDone = fn;
    });

    return () => {
      disposed = true;
      offProgress?.();
      offDone?.();
    };
  }, []);

  const toggleRoot = (path: string) => {
    setPicked((prev) =>
      prev.includes(path) ? prev.filter((p) => p !== path) : [...prev, path],
    );
  };

  const start = useCallback(async () => {
    if (picked.length === 0) {
      setError(t("tools.lfNoRoots"));
      return;
    }
    setError(null);
    setResult(null);
    setProgress(null);
    setScanning(true);
    try {
      await largeFilesScan(picked, minMb * 1024 * 1024, olderDays);
    } catch (err) {
      const text = String(err);
      if (text.includes("busy")) {
        // 上一次还没收尾：保持 scanning，进度条会继续走。
        return;
      }
      setScanning(false);
      setError(text);
    }
  }, [minMb, olderDays, picked, t]);

  const stop = useCallback(async () => {
    try {
      await largeFilesCancel();
    } catch (err) {
      setError(String(err));
    }
  }, []);

  const copyPath = useCallback(
    async (path: string) => {
      try {
        await writeClipboardText(path);
        setCopied(path);
        window.setTimeout(() => setCopied((cur) => (cur === path ? null : cur)), 1600);
      } catch (err) {
        setError(String(err));
      }
    },
    [],
  );

  const rows = useMemo(() => {
    const list = result ? [...result.entries] : [];
    if (sort === "size") list.sort((a, b) => b.size_bytes - a.size_bytes);
    if (sort === "age") list.sort((a, b) => b.age_days - a.age_days);
    if (sort === "name") list.sort((a, b) => a.name.localeCompare(b.name));
    return list;
  }, [result, sort]);

  const topGroups = result ? result.groups.slice(0, 6) : [];
  const groupPeak = topGroups.length > 0 ? topGroups[0].bytes : 0;

  const stopLabel = (stopReason: LargeFilesResult["stop_reason"]) => {
    if (stopReason === "cancelled") return t("tools.lfStopCancelled");
    if (stopReason === "files") return t("tools.lfStopFiles");
    if (stopReason === "time") return t("tools.lfStopTime");
    return null;
  };

  return (
    <div className="card">
      <div className="mb-3">
        <div className="text-body font-medium text-primary">{t("tools.lfTitle")}</div>
        <div className="mt-0.5 text-caption text-tertiary">{t("tools.lfSubtitle")}</div>
      </div>

      {error && <div className="mb-3 text-body text-danger">{error}</div>}

      <div className="mb-3">
        <div className="mb-1.5 text-footnote text-secondary">{t("tools.lfRoots")}</div>
        <div className="flex flex-wrap gap-1.5">
          {roots.map((root) => {
            const on = picked.includes(root.path);
            return (
              <button
                key={root.path}
                className={`badge ${on ? "text-primary" : "text-tertiary"}`}
                style={
                  on
                    ? {
                        borderColor: "var(--color-accent-line)",
                        background: "var(--color-accent-soft)",
                      }
                    : undefined
                }
                title={root.path}
                onClick={() => toggleRoot(root.path)}
              >
                {root.label}
                {on && <X className="ml-1 h-3 w-3" />}
              </button>
            );
          })}
          {roots.length === 0 && (
            <span className="text-footnote text-tertiary">{t("tools.lfNoRootsFound")}</span>
          )}
        </div>
      </div>

      <div className="mb-3 flex flex-wrap items-end gap-3">
        <label className="flex flex-col gap-1 text-footnote text-secondary">
          {t("tools.lfSize")}
          <select
            className="input w-32"
            value={minMb}
            onChange={(e) => setMinMb(Number(e.target.value))}
          >
            {THRESHOLDS.map((row) => (
              <option key={row.mb} value={row.mb}>
                {t(`tools.${row.key}`)}
              </option>
            ))}
          </select>
        </label>
        <label className="flex flex-col gap-1 text-footnote text-secondary">
          {t("tools.lfAge")}
          <select
            className="input w-32"
            value={olderDays}
            onChange={(e) => setOlderDays(Number(e.target.value))}
          >
            {AGES.map((row) => (
              <option key={row.days} value={row.days}>
                {t(`tools.${row.key}`)}
              </option>
            ))}
          </select>
        </label>
        <button className="btn btn-secondary" disabled={scanning} onClick={() => void start()}>
          {scanning ? (
            <Loader2 className="h-4 w-4 animate-spin" />
          ) : (
            <FileSearch className="h-4 w-4" />
          )}
          {t("tools.lfScan")}
        </button>
        {scanning && (
          <button className="btn btn-ghost" onClick={() => void stop()}>
            <Square className="h-4 w-4" />
            {t("tools.lfStop")}
          </button>
        )}
      </div>

      {scanning && (
        <div className="mb-3 text-footnote text-secondary">
          {t("tools.lfProgress", {
            scanned: progress?.scanned ?? 0,
            matched: progress?.matched ?? 0,
            bytes: formatBytes(progress?.bytes ?? 0),
          })}
          {progress?.current && (
            <div className="mt-0.5 truncate font-mono text-caption text-tertiary">
              {progress.current}
            </div>
          )}
        </div>
      )}

      {result && (
        <>
          <div className="mb-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-footnote text-secondary">
            <span>
              {t("tools.lfSummary", {
                matched: result.matched,
                bytes: formatBytes(result.bytes),
                scanned: result.scanned_files,
                ms: result.elapsed_ms,
              })}
            </span>
            {result.truncated && <span className="badge">{t("tools.lfTruncated")}</span>}
            {stopLabel(result.stop_reason) && (
              <span className="badge text-warning">{stopLabel(result.stop_reason)}</span>
            )}
          </div>

          {topGroups.length > 0 && (
            <div className="mb-3">
              <div className="mb-1.5 text-footnote text-secondary">{t("tools.lfByFolder")}</div>
              <div className="flex flex-col gap-1">
                {topGroups.map((group) => {
                  const width = groupPeak > 0 ? Math.max(2, (group.bytes / groupPeak) * 100) : 0;
                  return (
                    <div key={group.label || "__root__"} className="flex items-center gap-2">
                      <span className="w-40 truncate text-footnote text-secondary">
                        {group.label || t("tools.lfInRoot")}
                      </span>
                      <span
                        className="h-2 rounded-pill"
                        style={{
                          width: `${width}%`,
                          maxWidth: "100%",
                          background: "var(--color-accent)",
                        }}
                      />
                      <span className="font-mono text-caption text-tertiary">
                        {formatBytes(group.bytes)} · {group.count}
                      </span>
                    </div>
                  );
                })}
              </div>
            </div>
          )}

          {rows.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.lfEmpty")}</div>
          ) : (
            <div className="flex flex-col">
              <div className="flex items-center gap-3 border-b border-border px-2 pb-1 text-caption text-tertiary">
                <SortHead
                  label={t("tools.lfColName")}
                  active={sort === "name"}
                  onClick={() => setSort("name")}
                  className="flex-1"
                />
                <SortHead
                  label={t("tools.lfColAge")}
                  active={sort === "age"}
                  onClick={() => setSort("age")}
                  className="w-24 text-right"
                />
                <SortHead
                  label={t("tools.lfColSize")}
                  active={sort === "size"}
                  onClick={() => setSort("size")}
                  className="w-24 text-right"
                />
                <span className="w-16" />
              </div>
              {rows.map((file) => (
                <div
                  key={file.path}
                  className="flex items-center gap-3 rounded-md px-2 py-1.5 row-hover"
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2">
                      <span className="truncate text-body text-primary">{file.name}</span>
                      {file.group && <span className="badge">{file.group}</span>}
                    </div>
                    <div className="truncate font-mono text-caption text-tertiary">
                      {file.path}
                    </div>
                  </div>
                  <span className="w-24 text-right text-footnote text-secondary">
                    {file.modified_ms > 0
                      ? t("tools.lfDaysAgo", { days: file.age_days })
                      : "—"}
                  </span>
                  <span className="w-24 text-right font-mono text-footnote text-secondary">
                    {formatBytes(file.size_bytes)}
                  </span>
                  <button
                    className="btn btn-ghost w-16 justify-center px-1"
                    title={t("tools.lfCopy")}
                    onClick={() => void copyPath(file.path)}
                  >
                    {copied === file.path ? (
                      <span className="text-caption text-success">{t("tools.lfCopied")}</span>
                    ) : (
                      <Copy className="h-3.5 w-3.5" />
                    )}
                  </button>
                </div>
              ))}
            </div>
          )}
        </>
      )}

      <div className="mt-3 text-footnote text-tertiary">{t("tools.lfHint")}</div>
    </div>
  );
}

function SortHead({
  label,
  active,
  onClick,
  className,
}: {
  label: string;
  active: boolean;
  onClick: () => void;
  className?: string;
}) {
  return (
    <button
      className={`${className ?? ""} text-left ${active ? "text-primary" : "text-tertiary"}`}
      onClick={onClick}
    >
      {label}
      {active ? " ↓" : ""}
    </button>
  );
}
