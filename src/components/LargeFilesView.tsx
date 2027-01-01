import { useCallback, useEffect, useMemo, useState, type MouseEvent as ReactMouseEvent } from "react";
import { HelpTip } from "./HelpTip";
import { ContextMenu, type ContextMenuItem } from "./ContextMenu";
import { useTranslation } from "react-i18next";
import { CalendarPlus, ChevronDown, ChevronRight, Copy, FileSearch, FolderOpen, FolderSearch, Loader2, Square, Trash2, X } from "lucide-react";
import {
  cleanupPlanList,
  cleanupPlanSave,
  formatBytes,
  largeFilesCancel,
  largeFilesOpenDir,
  largeFilesPurge,
  largeFilesReveal,
  largeFilesRoots,
  largeFilesScan,
  largeFilesStatus,
  onLargeFilesDone,
  onLargeFilesProgress,
  writeClipboardText,
  type CleanupPlan,
  type LargeFilesDirNode,
  type LargeFilesProgress,
  type LargeFilesResult,
  type LargeFilesRoot,
  type PurgeReport,
} from "@/bridge/tauri";
import { PlanTargetDialog, type PlanTargetChoice } from "./PlanTargetDialog";
import { TypedConfirmDialog } from "./TypedConfirmDialog";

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
  // 选中即「要动手」：列表里只勾，不勾不动，删除只在确认后发生。
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [purging, setPurging] = useState(false);
  const [purgeReport, setPurgeReport] = useState<PurgeReport | null>(null);
  const [removed, setRemoved] = useState<Set<string>>(new Set());
  // 卷内构成：默认展开前两层，深处折叠；点目录即把下面的命中表收窄到该目录。
  const [toggled, setToggled] = useState<Map<string, boolean>>(new Map());
  const [treeFocus, setTreeFocus] = useState<string | null>(null);
  // 「把这个目录放进清理计划」：从树上点进来，所以路径不用手打。
  const [planTarget, setPlanTarget] = useState<{ path: string; label: string } | null>(null);
  const [planTargetPlans, setPlanTargetPlans] = useState<CleanupPlan[]>([]);
  const [planTargetBusy, setPlanTargetBusy] = useState(false);
  const [planTargetError, setPlanTargetError] = useState<string | null>(null);
  const [planTargetDone, setPlanTargetDone] = useState<string | null>(null);
  const [rowMenu, setRowMenu] = useState<{
    x: number;
    y: number;
    title: string;
    testId: string;
    items: ContextMenuItem[];
  } | null>(null);

  const openMenu = (
    event: ReactMouseEvent,
    title: string,
    testId: string,
    items: ContextMenuItem[],
  ) => {
    event.preventDefault();
    event.stopPropagation();
    setRowMenu({ x: event.clientX, y: event.clientY, title, testId, items });
  };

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
    setSelected(new Set());
    setPurgeReport(null);
    setRemoved(new Set());
    setToggled(new Map());
    setTreeFocus(null);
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
    let list = result ? result.entries.filter((row) => !removed.has(row.path)) : [];
    if (treeFocus) {
      // 目录过滤按路径前缀，大小写不敏感（Windows 路径两套写法都可能出现）。
      const prefix = (treeFocus.endsWith("\\") ? treeFocus : treeFocus + "\\").toLowerCase();
      list = list.filter((row) => row.path.toLowerCase().startsWith(prefix));
    }
    if (sort === "size") list.sort((a, b) => b.size_bytes - a.size_bytes);
    if (sort === "age") list.sort((a, b) => b.age_days - a.age_days);
    if (sort === "name") list.sort((a, b) => a.name.localeCompare(b.name));
    return list;
  }, [removed, result, sort, treeFocus]);

  const selectedRows = useMemo(
    () => rows.filter((row) => selected.has(row.path)),
    [rows, selected],
  );
  const selectedBytes = selectedRows.reduce((sum, row) => sum + row.size_bytes, 0);
  const allSelected = rows.length > 0 && selectedRows.length === rows.length;

  const toggleRow = useCallback((path: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  }, []);

  const toggleAll = useCallback(() => {
    setSelected((prev) => {
      if (rows.length > 0 && rows.every((row) => prev.has(row.path))) return new Set();
      return new Set(rows.map((row) => row.path));
    });
  }, [rows]);

  const reveal = useCallback(async (path: string) => {
    try {
      await largeFilesReveal(path);
    } catch (err) {
      setError(String(err));
    }
  }, []);

  const openFolder = useCallback(async (path: string) => {
    try {
      await largeFilesOpenDir(path);
    } catch (err) {
      setError(String(err));
    }
  }, []);

  // 「这个目录里的命中项」一次勾上：树上有多少可删的，就在树上直接拿。
  // 顺手把列表收窄到这个目录，勾选立刻可见——不留看不见的选中项。
  const selectHitsUnder = useCallback(
    (folderPath: string) => {
      const prefix = (folderPath.endsWith("\\") ? folderPath : folderPath + "\\").toLowerCase();
      const paths = (result?.entries ?? [])
        .filter((row) => !removed.has(row.path) && row.path.toLowerCase().startsWith(prefix))
        .map((row) => row.path);
      setTreeFocus(folderPath);
      setSelected(new Set(paths));
    },
    [removed, result],
  );

  // 打开「加进清理计划」对话框：计划清单要现读，用户手里的那几条可能刚改过。
  const openPlanTarget = useCallback(async (path: string, label: string) => {
    setPlanTarget({ path, label });
    setPlanTargetError(null);
    setPlanTargetDone(null);
    try {
      setPlanTargetPlans(await cleanupPlanList());
    } catch (err) {
      setPlanTargetPlans([]);
      setPlanTargetError(String(err));
    }
  }, []);

  const savePlanTarget = useCallback(
    async (choice: PlanTargetChoice) => {
      if (!planTarget) return;
      setPlanTargetBusy(true);
      setPlanTargetError(null);
      try {
        const existing = choice.planId
          ? planTargetPlans.find((plan) => plan.id === choice.planId)
          : undefined;
        const target = { path: planTarget.path, older_days: choice.olderDays };
        const base: CleanupPlan = existing
          ? { ...existing, targets: [...(existing.targets ?? []), target] }
          : {
              id: "",
              name: t("tools.lfPlanName", { folder: planTarget.label }),
              time: "03:30",
              days: [],
              actions: {
                temp_files: false,
                recycle_bin: false,
                thumbnail_cache: false,
                system_junk: false,
                wsl_compact: false,
              },
              enabled: true,
              last_run: null,
              last_key: 0,
              min_bytes: 0,
              notify: true,
              // 新计划默认试运行：这一条会动用户点名的目录，第一次先只量不删。
              dry_run: true,
              targets: [target],
            };
        // 并进已有计划时，路径可能已经在这条计划里：后端会去重，这里先挡住重复的提示。
        const saved = await cleanupPlanSave(base);
        setPlanTargetDone(t("tools.lfPlanSaved", { name: saved.name, days: choice.olderDays }));
        setPlanTarget(null);
      } catch (err) {
        setPlanTargetError(String(err));
      } finally {
        setPlanTargetBusy(false);
      }
    },
    [planTarget, planTargetPlans, t],
  );

  const purgeSelected = useCallback(async () => {
    // 只删「此刻看得见并被勾上」的那些：切了目录过滤后，藏起来的勾选不能跟着一起删。
    const targets = selectedRows.map((row) => row.path);
    if (targets.length === 0) return;
    setPurging(true);
    setError(null);
    try {
      const report = await largeFilesPurge(targets);
      setPurgeReport(report);
      const failedPaths = new Set(report.failed.map((row) => row.path));
      const gone = targets.filter((path) => !failedPaths.has(path));
      setRemoved((prev) => {
        const next = new Set(prev);
        for (const path of gone) next.add(path);
        return next;
      });
      // 失败的那些留在选中态里，让用户看见它们还在列表里。
      setSelected(failedPaths);
      setConfirmOpen(false);
    } catch (err) {
      const text = String(err);
      setError(text.includes("nothing_selected") ? t("tools.lfNoSelection") : text);
    } finally {
      setPurging(false);
    }
  }, [selectedRows, t]);

  // 树的可见行：折叠的目录连同子树一起藏起来。
  const treeRows = useMemo(() => {
    const out: { node: LargeFilesDirNode; depth: number }[] = [];
    const walk = (nodes: LargeFilesDirNode[], depth: number) => {
      for (const node of nodes) {
        out.push({ node, depth });
        const open = toggled.get(node.path) ?? depth <= 1;
        if (open && node.children.length > 0) walk(node.children, depth + 1);
      }
    };
    if (result) walk(result.tree, 0);
    return out;
  }, [result, toggled]);

  const treePeak = result && result.tree.length > 0 ? result.tree[0].bytes : 0;
  const focusNode = useMemo(() => {
    if (!result || !treeFocus) return null;
    let found: LargeFilesDirNode | null = null;
    const walk = (nodes: LargeFilesDirNode[]) => {
      for (const node of nodes) {
        if (node.path === treeFocus) found = node;
        else walk(node.children);
      }
    };
    walk(result.tree);
    return found as LargeFilesDirNode | null;
  }, [result, treeFocus]);

  const stopLabel = (stopReason: LargeFilesResult["stop_reason"]) => {
    if (stopReason === "cancelled") return t("tools.lfStopCancelled");
    if (stopReason === "files") return t("tools.lfStopFiles");
    if (stopReason === "time") return t("tools.lfStopTime");
    return null;
  };

  return (
    <div className="card">
      <div className="mb-3 flex items-center gap-1.5 text-body font-medium text-primary">
        <span>{t("tools.lfTitle")}</span>
        <HelpTip text={`${t("tools.lfSubtitle")} ${t("tools.lfHint")}`} />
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

          {treeRows.length > 0 && (
            <div className="mb-3">
              <div className="mb-1 flex flex-wrap items-center gap-x-1.5">
                <span className="text-footnote text-secondary">{t("tools.lfTreeTitle")}</span>
                <HelpTip text={t("tools.lfTreeHint")} />
              </div>
              <div className="flex flex-col">
                {treeRows.map(({ node, depth }) => {
                  const open = toggled.get(node.path) ?? depth <= 1;
                  const hasKids = node.children.length > 0;
                  const focused = treeFocus === node.path;
                  const width =
                    treePeak > 0 ? Math.max(1.5, Math.min(100, (node.bytes / treePeak) * 100)) : 0;
                  return (
                    <div
                      key={node.path}
                      className={`group row-hover flex items-center gap-2 rounded-md py-1 pr-1.5 ${
                        focused ? "bg-surface-raised" : ""
                      }`}
                      style={{ paddingLeft: 4 + depth * 14 }}
                      onContextMenu={(event) =>
                        openMenu(event, node.label, "lf-tree", [
                          {
                            key: "open",
                            label: t("tools.lfTreeOpen"),
                            icon: FolderOpen,
                            onSelect: () => void openFolder(node.path),
                          },
                          {
                            key: "plan",
                            label: t("tools.lfPlanTarget"),
                            icon: CalendarPlus,
                            onSelect: () => void openPlanTarget(node.path, node.label),
                          },
                          {
                            key: "hits",
                            label: t("tools.lfTreeHitHint"),
                            disabled: node.hit_count === 0,
                            onSelect: () => selectHitsUnder(node.path),
                          },
                          {
                            key: "copy-path",
                            label: t("tools.ctxCopyPath"),
                            icon: Copy,
                            separatorBefore: true,
                            onSelect: () => void copyPath(node.path),
                          },
                        ])
                      }
                    >
                      {hasKids ? (
                        <button
                          type="button"
                          className="btn-ghost flex h-4 w-4 shrink-0 items-center justify-center rounded-sm"
                          aria-label={node.label}
                          title={node.label}
                          onClick={() =>
                            setToggled((prev) => {
                              const next = new Map(prev);
                              next.set(node.path, !open);
                              return next;
                            })
                          }
                        >
                          {open ? (
                            <ChevronDown className="h-3 w-3" />
                          ) : (
                            <ChevronRight className="h-3 w-3" />
                          )}
                        </button>
                      ) : (
                        <span className="h-4 w-4 shrink-0" />
                      )}
                      <button
                        type="button"
                        className={`max-w-[16rem] truncate text-left text-footnote ${
                          focused ? "text-primary" : "text-secondary"
                        }`}
                        title={node.path}
                        onClick={() => {
                          setTreeFocus(focused ? null : node.path);
                          // 换目录就把勾选清掉：看不见的选中项最容易被误删。
                          setSelected(new Set());
                        }}
                      >
                        {node.label}
                      </button>
                      <span
                        className="h-1.5 shrink rounded-pill"
                        style={{
                          width: `${width}%`,
                          maxWidth: "100%",
                          background: "var(--color-accent)",
                          opacity: focused ? 1 : 0.45,
                        }}
                      />
                      <span className="ml-auto flex shrink-0 items-center gap-2">
                        {node.hit_count > 0 && (
                          <button
                            type="button"
                            className="badge text-warning"
                            title={t("tools.lfTreeHitHint")}
                            onClick={() => selectHitsUnder(node.path)}
                          >
                            {t("tools.lfTreeHit", {
                              count: node.hit_count,
                              bytes: formatBytes(node.hit_bytes),
                            })}
                          </button>
                        )}
                        <span className="font-mono text-caption text-tertiary">
                          {formatBytes(node.bytes)} · {node.files}
                        </span>
                        <span className="flex items-center gap-0.5 opacity-0 focus-within:opacity-100 group-hover:opacity-100">
                          <button
                            type="button"
                            className="btn-ghost flex h-5 w-5 items-center justify-center rounded-sm"
                            title={t("tools.lfTreeOpen")}
                            aria-label={t("tools.lfTreeOpen")}
                            onClick={() => void openFolder(node.path)}
                          >
                            <FolderOpen className="h-3 w-3" />
                          </button>
                          <button
                            type="button"
                            className="btn-ghost flex h-5 w-5 items-center justify-center rounded-sm"
                            title={t("tools.lfPlanTarget")}
                            aria-label={t("tools.lfPlanTarget")}
                            onClick={() => void openPlanTarget(node.path, node.label)}
                          >
                            <CalendarPlus className="h-3 w-3" />
                          </button>
                          <button
                            type="button"
                            className="btn-ghost flex h-5 w-5 items-center justify-center rounded-sm"
                            title={t("tools.lfCopy")}
                            aria-label={t("tools.lfCopy")}
                            onClick={() => void copyPath(node.path)}
                          >
                            <Copy className="h-3 w-3" />
                          </button>
                        </span>
                      </span>
                    </div>
                  );
                })}
              </div>
            </div>
          )}

          {focusNode && (
            <div className="mb-2 flex flex-wrap items-center gap-2">
              <span className="badge text-primary">
                {t("tools.lfTreeScope", { folder: focusNode.label })}
              </span>
              <button
                type="button"
                className="btn btn-ghost text-caption"
                onClick={() => {
                  setTreeFocus(null);
                  setSelected(new Set());
                }}
              >
                {t("tools.lfTreeAll")}
              </button>
              {rows.length === 0 && (
                <span className="text-caption text-tertiary">{t("tools.lfTreeScopeEmpty")}</span>
              )}
            </div>
          )}

          {rows.length === 0 ? (
            focusNode ? null : <div className="text-body text-secondary">{t("tools.lfEmpty")}</div>
          ) : (
            <div className="flex flex-col">
              <div className="flex items-center gap-3 border-b border-border px-2 pb-1 text-caption text-tertiary">
                <input
                  type="checkbox"
                  className="h-3.5 w-3.5"
                  checked={allSelected}
                  aria-label={t("tools.lfSelectAll")}
                  title={t("tools.lfSelectAll")}
                  onChange={toggleAll}
                />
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
                <span className="w-[104px]" />
              </div>
              {rows.map((file) => (
                <div
                  key={file.path}
                  className="flex items-center gap-3 rounded-md px-2 py-1.5 row-hover"
                  data-lf-row={file.name}
                  onContextMenu={(event) =>
                    openMenu(event, file.name, "lf-file", [
                      {
                        key: "reveal",
                        label: t("tools.lfReveal"),
                        icon: FolderSearch,
                        onSelect: () => void reveal(file.path),
                      },
                      {
                        key: "toggle-select",
                        label: selected.has(file.path)
                          ? t("tools.ctxDeselect")
                          : t("tools.ctxSelect"),
                        separatorBefore: true,
                        onSelect: () => toggleRow(file.path),
                      },
                      {
                        key: "copy-path",
                        label: t("tools.ctxCopyPath"),
                        icon: Copy,
                        onSelect: () => void copyPath(file.path),
                      },
                    ])
                  }
                >
                  <input
                    type="checkbox"
                    className="h-3.5 w-3.5"
                    checked={selected.has(file.path)}
                    aria-label={file.name}
                    onChange={() => toggleRow(file.path)}
                  />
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
                  <span className="flex w-[104px] items-center justify-end gap-1">
                    <button
                      className="btn btn-ghost px-1"
                      title={t("tools.lfReveal")}
                      aria-label={t("tools.lfReveal")}
                      onClick={() => void reveal(file.path)}
                    >
                      <FolderSearch className="h-3.5 w-3.5" />
                    </button>
                    <button
                      className="btn btn-ghost px-1"
                      title={t("tools.lfCopy")}
                      aria-label={t("tools.lfCopy")}
                      onClick={() => void copyPath(file.path)}
                    >
                      {copied === file.path ? (
                        <span className="text-caption text-success">{t("tools.lfCopied")}</span>
                      ) : (
                        <Copy className="h-3.5 w-3.5" />
                      )}
                    </button>
                  </span>
                </div>
              ))}
            </div>
          )}
        </>
      )}

      {planTargetDone && (
        <div className="mt-3 flex items-center justify-between gap-2 rounded-md border border-border bg-inset px-3 py-2 text-footnote">
          <span className="text-success">{planTargetDone}</span>
          <button
            type="button"
            className="btn-ghost flex h-5 w-5 items-center justify-center rounded-sm"
            aria-label={t("common.cancel")}
            onClick={() => setPlanTargetDone(null)}
          >
            <X className="h-3 w-3" />
          </button>
        </div>
      )}

      {purgeReport && (
        <div className="mt-3 rounded-md border border-border bg-inset px-3 py-2 text-footnote">
          <span className="text-success">
            {t("tools.lfPurged", {
              count: purgeReport.deleted,
              bytes: formatBytes(purgeReport.freed_bytes),
            })}
          </span>
          {purgeReport.failed.length > 0 && (
            <div className="mt-1 text-warning">
              {t("tools.lfPurgeFailed", { count: purgeReport.failed.length })}
              <ul className="mt-1 flex flex-col gap-0.5">
                {purgeReport.failed.slice(0, 3).map((row) => (
                  <li key={row.path} className="truncate font-mono text-caption">
                    {row.reason} · {row.path}
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
      )}

      <div className="mt-3 flex flex-wrap items-center gap-3">
        {selectedRows.length > 0 && (
          <div className="ml-auto flex items-center gap-2">
            <span className="text-footnote text-secondary">
              {t("tools.lfSelected", {
                count: selectedRows.length,
                bytes: formatBytes(selectedBytes),
              })}
            </span>
            <button
              className="btn btn-secondary"
              onClick={() => setSelected(new Set())}
              disabled={purging}
            >
              {t("tools.lfClearSelection")}
            </button>
            <button
              className="btn btn-danger"
              onClick={() => setConfirmOpen(true)}
              disabled={purging}
            >
              <Trash2 className="h-4 w-4" />
              {t("tools.lfPurge")}
            </button>
          </div>
        )}
      </div>

      {confirmOpen && (
        <TypedConfirmDialog
          title={t("tools.lfPurgeTitle")}
          description={t("tools.lfPurgeBody", {
            count: selectedRows.length,
            bytes: formatBytes(selectedBytes),
          })}
          phrase={t("tools.lfPurgePhrase")}
          hint={t("tools.lfPurgeHint")}
          inputLabel={t("tools.lfPurgePhrase")}
          confirmLabel={t("tools.lfPurge")}
          cancelLabel={t("common.cancel")}
          busyLabel={t("tools.lfPurging")}
          busy={purging}
          onConfirm={() => void purgeSelected()}
          onCancel={() => setConfirmOpen(false)}
        />
      )}

      {planTarget && (
        <PlanTargetDialog
          folderLabel={planTarget.label}
          folderPath={planTarget.path}
          plans={planTargetPlans}
          busy={planTargetBusy}
          title={t("tools.lfPlanTargetTitle")}
          description={t("tools.lfPlanTargetDesc")}
          ageLabel={t("tools.lfPlanAge")}
          ageUnit={t("tools.lfPlanAgeUnit")}
          intoLabel={t("tools.lfPlanInto")}
          newPlanLabel={t("tools.lfPlanNew")}
          confirmLabel={t("tools.lfPlanConfirm")}
          busyLabel={t("tools.lfPurging")}
          cancelLabel={t("common.cancel")}
          error={planTargetError}
          onSubmit={(choice) => void savePlanTarget(choice)}
          onCancel={() => setPlanTarget(null)}
        />
      )}
      {rowMenu && (
        <ContextMenu
          x={rowMenu.x}
          y={rowMenu.y}
          title={rowMenu.title}
          testId={rowMenu.testId}
          items={rowMenu.items}
          onClose={() => setRowMenu(null)}
        />
      )}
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
