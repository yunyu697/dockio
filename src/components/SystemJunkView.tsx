import { useCallback, useEffect, useMemo, useState, type MouseEvent as ReactMouseEvent } from "react";
import { Link } from "react-router-dom";
import { Copy, Loader2, RefreshCw, ShieldAlert, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { JUNK_HINT as HINT, JUNK_LABEL as LABEL, JUNK_RISK_COLOR as RISK_COLOR } from "@/lib/junkLabels";
import { ContextMenu, type ContextMenuItem } from "./ContextMenu";
import {
  formatBytes,
  openSystemSettings,
  relaunchElevated,
  systemJunkDelete,
  systemJunkScan,
  writeClipboardText,
  type JunkRow,
  type JunkScan,
  type JunkPurgeReport,
} from "@/bridge/tauri";

/**
 * 只报不删的档位各自对应系统里的哪一页。`swapfile` 不给出口：那是 Windows 自己
 * 按需生成的，用户在系统里也改不了。
 */
const SYSTEM_EXIT: Record<string, "hibernate" | "pagefile" | undefined> = {
  hibernate: "hibernate",
  pagefile: "pagefile",
  pagefile2: "pagefile",
  swapfile: undefined,
};

// 名字、解释与档位配色统一放在 `@/lib/junkLabels`：规则页与计划页的「清理范围 /
// 排除项」也要用同一份措辞，同一项在三处叫三个名字是迟早的事。
/**
 * 系统占用。
 *
 * 清理目标里的回收站/缩略图/临时文件只覆盖「用户自己的垃圾」。系统侧压着的
 * 那几块（更新缓存、传递优化、错误报告、崩溃转储、Windows.old）量级常常更大，
 * 而用户没有统一的地方看它们。这里一次列清：多大、删了会怎样、要不要提权。
 *
 * 只报的两项（休眠文件、页面文件）不给删除按钮：删它们不是清理，是关掉休眠
 * 或虚拟内存，属于改系统行为。读数照给，怎么做由用户在系统里决定。
 */
export function SystemJunkView() {
  const { t } = useTranslation();
  const [scan, setScan] = useState<JunkScan | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  /** 排除规则放过的那些：不是删失败，是按规则没删。 */
  const [ruleNote, setRuleNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  /** 勾中的可删项。默认只勾「安全」档：谨慎档要用户自己动手才勾。 */
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [report, setReport] = useState<JunkPurgeReport | null>(null);
  const [rowMenu, setRowMenu] = useState<{
    x: number;
    y: number;
    title: string;
    items: ContextMenuItem[];
  } | null>(null);

  const copyField = async (text: string) => {
    if (!text) return;
    try {
      await writeClipboardText(text);
    } catch (err) {
      setFailure(String(err));
    }
  };

  const openJunkMenu = (event: ReactMouseEvent, row: JunkRow) => {
    event.preventDefault();
    event.stopPropagation();
    const label = t(`tools.${LABEL[row.id] ?? "sysJunkUnknown"}`);
    const exit = SYSTEM_EXIT[row.id];
    const items: ContextMenuItem[] = [];
    if (row.deletable) {
      items.push({
        key: "toggle",
        label: picked.has(row.id) ? t("tools.ctxDeselect") : t("tools.ctxSelect"),
        disabled: busy || row.bytes === 0,
        onSelect: () => toggle(row),
      });
    }
    if (!row.deletable && row.present && exit) {
      items.push({
        key: "system-exit",
        label: t("tools.sysJunkSystemExit"),
        onSelect: () => void goSystem(exit),
      });
    }
    items.push(
      {
        key: "copy-name",
        label: t("tools.ctxCopyName"),
        icon: Copy,
        separatorBefore: items.length > 0,
        onSelect: () => void copyField(label),
      },
      {
        key: "copy-path",
        label: t("tools.ctxCopyPath"),
        icon: Copy,
        onSelect: () => void copyField(row.path),
      },
    );
    setRowMenu({ x: event.clientX, y: event.clientY, title: label, items });
  };

  const load = useCallback(async () => {
    setBusy(true);
    try {
      const next = await systemJunkScan();
      setScan(next);
      setFailure(null);
      // 重新扫完只保留仍然存在且仍可删的勾选，外加默认勾上安全档。
      setPicked((old) => {
        const keep = new Set(
          next.rows
            .filter((row) => row.deletable && old.has(row.id) && row.bytes > 0)
            .map((row) => row.id),
        );
        if (old.size === 0) {
          for (const row of next.rows) {
            if (row.deletable && row.risk === "safe" && row.bytes > 0) keep.add(row.id);
          }
        }
        return keep;
      });
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const rows = useMemo(() => scan?.rows ?? [], [scan]);
  const pickedBytes = useMemo(
    () => rows.filter((r) => picked.has(r.id)).reduce((sum, r) => sum + r.bytes, 0),
    [rows, picked],
  );
  const pickedAdmin = useMemo(
    () => rows.filter((r) => picked.has(r.id) && r.needs_admin).length,
    [rows, picked],
  );
  const cleanable = useMemo(
    () => rows.filter((r) => r.deletable).reduce((sum, r) => sum + r.bytes, 0),
    [rows],
  );

  /** 以管理员重启：UAC 被取消就留在这里，什么都不会变。 */
  const elevate = useCallback(async () => {
    setBusy(true);
    setFailure(null);
    try {
      const result = await relaunchElevated();
      if (!result.elevated) setFailure(t("tools.sysJunkElevateCancelled"));
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  }, [t]);

  const toggle = (row: JunkRow) => {
    if (!row.deletable) return;
    setPicked((old) => {
      const next = new Set(old);
      if (next.has(row.id)) next.delete(row.id);
      else next.add(row.id);
      return next;
    });
  };

  /** 只报档的出口：打开系统里对应的那一页，这里不假装能一键改。 */
  const goSystem = useCallback(async (target: "hibernate" | "pagefile") => {
    setFailure(null);
    try {
      await openSystemSettings(target);
    } catch (err) {
      setFailure(String(err));
    }
  }, []);

  const purge = useCallback(async () => {
    if (picked.size === 0) return;
    setBusy(true);
    setFailure(null);
    setNote(null);
    setRuleNote(null);
    setReport(null);
    try {
      const result = await systemJunkDelete([...picked]);
      setReport(result);
      setScan(result.scan);
      setPicked(new Set());
      setNote(
        result.failed > 0
          ? t("tools.sysJunkDonePartial", {
              size: formatBytes(result.freed),
              failed: result.failed,
            })
          : t("tools.sysJunkDone", {
              size: formatBytes(result.freed),
              count: result.removed,
            }),
      );
      // 排除规则挡下的那些：不是删失败，是我们按规则没删。单独说一句，
      // 否则「清了 0 字节」看着像没生效。
      setRuleNote(
        result.skipped_rule > 0
          ? t("tools.sysJunkRuleSkipped", {
              count: result.skipped_rule,
              size: formatBytes(result.skipped_rule_bytes),
            })
          : null,
      );
      if (result.skipped_admin.length > 0) {
        setFailure(t("tools.sysJunkSkippedAdmin", { count: result.skipped_admin.length }));
      }
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  }, [picked, t]);

  return (
    <div>
      <div className="mb-3 flex flex-wrap items-center gap-2">
        {failure && (
          <div className="whitespace-pre-wrap break-all text-body text-danger">{failure}</div>
        )}
        {note && <div className="text-body text-success">{note}</div>}
        {ruleNote && (
          <div className="text-body text-tertiary" data-junk-rule-skipped>
            {ruleNote}
          </div>
        )}
        <button
          className="btn btn-secondary btn-sm ml-auto"
          disabled={busy}
          onClick={() => void load()}
        >
          <RefreshCw className="h-3.5 w-3.5" />
          {t("tools.sysJunkRescan")}
        </button>
      </div>

      {!scan ? (
        <div className="flex items-center gap-2 text-body text-secondary">
          <Loader2 className="h-4 w-4 animate-spin" />
          {t("common.loading")}
        </div>
      ) : (
        <>
          <div className="mb-2 flex flex-wrap items-baseline gap-x-3 gap-y-1">
            <span className="text-body text-secondary">
              {t("tools.sysJunkTotal", { size: formatBytes(cleanable) })}
            </span>
            {/* 这一页能手动清，但不会自己盯着阈值。想「超阈值自动清安全档」的人
                该去规则页配一条，所以这里必须给出口，否则等于让人每回来点一次。 */}
            <Link
              to="/rules"
              className="text-footnote text-tertiary underline-offset-2 hover:text-secondary hover:underline"
            >
              {t("tools.sysJunkRuleExit")}
            </Link>
            {!scan.elevated && (
              <>
                <span className="flex items-center gap-1 text-footnote text-warning">
                  <ShieldAlert className="h-3.5 w-3.5" />
                  {t("tools.sysJunkNotElevated")}
                </span>
                {/* 光说「没提权」等于把问题丢回去：这一页的大件全在管理员那边，
                    不给重启入口，用户只能自己去右键。 */}
                <button
                  className="btn btn-secondary btn-sm"
                  disabled={busy}
                  onClick={() => void elevate()}
                >
                  <ShieldAlert className="h-3.5 w-3.5" />
                  {t("tools.sysJunkElevate")}
                </button>
              </>
            )}
          </div>

          <div className="card">
            {rows.map((row) => (
              <div
                key={row.id}
                className={`flex items-start gap-3 border-b border-border px-2 py-2 last:border-b-0 ${
                  row.deletable ? "row-hover cursor-pointer" : ""
                }`}
                onClick={() => toggle(row)}
                onContextMenu={(event) => openJunkMenu(event, row)}
                data-junk-row={row.id}
              >
                <input
                  type="checkbox"
                  className="mt-1"
                  checked={picked.has(row.id)}
                  disabled={!row.deletable || row.bytes === 0 || busy}
                  onChange={() => toggle(row)}
                  onClick={(e) => e.stopPropagation()}
                />
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-body text-primary">
                      {t(`tools.${LABEL[row.id] ?? "sysJunkUnknown"}`)}
                    </span>
                    {row.needs_admin && (
                      <span className="badge text-tertiary">{t("tools.sysJunkNeedsAdmin")}</span>
                    )}
                    <span className={`text-caption ${RISK_COLOR[row.risk] ?? "text-tertiary"}`}>
                      {t(`tools.sysJunkRisk_${row.risk}`)}
                    </span>
                  </div>
                  <div className="truncate font-mono text-caption text-tertiary">{row.path}</div>
                  <div className="text-caption text-tertiary">
                    {!row.present
                      ? row.error ?? t("tools.sysJunkAbsent")
                      : row.error
                        ? row.error
                        : t(`tools.${HINT[row.id] ?? "sysJunkUnknown"}`)}
                  </div>
                  {/* 只报不删的那两档：读数是它唯一能给的，出口必须给到系统里。
                      不给出口，用户看着 20 GB 的页面文件只能自己去翻控制面板。 */}
                  {!row.deletable && row.present && SYSTEM_EXIT[row.id] && (
                    <button
                      className="mt-1 text-footnote text-secondary underline underline-offset-2 hover:text-primary"
                      data-system-exit={SYSTEM_EXIT[row.id]}
                      title={
                        SYSTEM_EXIT[row.id] === "pagefile"
                          ? t("tools.sysJunkSystemExitPagefileHint")
                          : undefined
                      }
                      onClick={(e) => {
                        e.stopPropagation();
                        void goSystem(SYSTEM_EXIT[row.id]!);
                      }}
                    >
                      {t("tools.sysJunkSystemExit")}
                    </button>
                  )}
                </div>
                <div className="w-24 shrink-0 text-right">
                  {row.present ? (
                    <div className="font-mono text-body text-primary">{formatBytes(row.bytes)}</div>
                  ) : (
                    <div className="text-footnote text-tertiary">—</div>
                  )}
                  {row.present && row.files > 0 && (
                    <div className="text-caption text-tertiary">
                      {t("tools.sysJunkFiles", { count: row.files })}
                    </div>
                  )}
                  {row.truncated && (
                    <div className="text-caption text-warning">{t("tools.sysJunkTruncated")}</div>
                  )}
                </div>
              </div>
            ))}
          </div>

          <div className="mt-3 flex flex-wrap items-center gap-2">
            <span className="text-footnote text-tertiary">
              {t("tools.sysJunkPicked", {
                size: formatBytes(pickedBytes),
                count: picked.size,
              })}
            </span>
            {pickedAdmin > 0 && (
              <span className="text-footnote text-warning">
                {t("tools.sysJunkPickedAdmin", { count: pickedAdmin })}
              </span>
            )}
            <button
              className="btn btn-danger btn-sm ml-auto"
              disabled={busy || picked.size === 0}
              onClick={() => void purge()}
              title={t("tools.sysJunkPurgeHint")}
            >
              <Trash2 className="h-3.5 w-3.5" />
              {t("tools.sysJunkPurge")}
            </button>
          </div>

          {report && report.outcomes.length > 0 && (
            <div className="card mt-3">
              <div className="mb-1 text-footnote text-secondary">{t("tools.sysJunkReceipt")}</div>
              {report.outcomes.map((row) => (
                <div key={row.id} className="flex items-center gap-2 py-0.5 text-caption">
                  <span className="w-40 shrink-0 truncate text-secondary">
                    {t(`tools.${LABEL[row.id] ?? "sysJunkUnknown"}`)}
                  </span>
                  <span className="font-mono text-primary">{formatBytes(row.bytes)}</span>
                  <span className="text-tertiary">
                    {t("tools.sysJunkReceiptFiles", { count: row.removed })}
                  </span>
                  {row.failed > 0 && (
                    <span className="text-warning">
                      {t("tools.sysJunkReceiptFailed", { count: row.failed })}
                    </span>
                  )}
                </div>
              ))}
              <div className="mt-1 text-caption text-tertiary">{t("tools.sysJunkLogged")}</div>
            </div>
          )}
        </>
      )}
      {rowMenu && (
        <ContextMenu
          x={rowMenu.x}
          y={rowMenu.y}
          title={rowMenu.title}
          testId="junk"
          items={rowMenu.items}
          onClose={() => setRowMenu(null)}
        />
      )}
    </div>
  );
}
