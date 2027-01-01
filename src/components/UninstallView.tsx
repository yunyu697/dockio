import { Fragment, useCallback, useEffect, useMemo, useState, type MouseEvent as ReactMouseEvent } from "react";
import { HelpTip } from "./HelpTip";
import { Copy, Loader2, PackageX, RefreshCw, Search, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { DetailHeader } from "@/components/DetailHeader";
import { groupOfView } from "@/lib/toolsCatalog";
import { ConfirmButton } from "@/components/ConfirmButton";
import { ContextMenu, type ContextMenuItem } from "@/components/ContextMenu";
import {
  formatBytes,
  programResidueErase,
  programResidueScan,
  programUninstall,
  queryInstalledPrograms,
  relaunchElevated,
  writeClipboardText,
  type InstalledProgram,
  type ResidueItem,
  type ResidueScan,
} from "@/bridge/tauri";

/** 一次卸载尝试的回执。贴在那一行下面，不再只往页顶塞。 */
interface UninstallReceipt {
  ok: boolean;
  text: string;
  /** MSI 卸载 + Dockio 未提权：给一个「以管理员重启」的出口。 */
  needsAdmin: boolean;
}

interface RowMenu {
  x: number;
  y: number;
  title: string;
  items: ContextMenuItem[];
}

/** 密集表列宽：名称 / 发布者 / 大小 / 范围 / 操作；表头与每行共用。 */
const INST_COLS = "minmax(0, 1.5fr) minmax(0, 1fr) 68px 56px 188px";

/**
 * 已安装程序：卸载 + 残留清理。
 *
 * 卸载永远交给程序自己的卸载程序（`UninstallString`），Dockio 不替它删文件；
 * 卸完再按名字与安装路径找残留——装过的目录、AppData/ProgramData、开始菜单与
 * 桌面快捷方式、还活着的 Uninstall 键。删除是不可逆的，逐条二次确认。
 */
export function UninstallView({ onBack }: { onBack: () => void }) {
  const { t } = useTranslation();
  const [programs, setPrograms] = useState<InstalledProgram[] | null>(null);
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [scans, setScans] = useState<Record<string, ResidueScan>>({});
  const [message, setMessage] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [receipts, setReceipts] = useState<Record<string, UninstallReceipt>>({});
  const [pendingUninstall, setPendingUninstall] = useState<InstalledProgram | null>(null);
  const [rowMenu, setRowMenu] = useState<RowMenu | null>(null);

  const load = useCallback(async () => {
    setFailure(null);
    try {
      const list = await queryInstalledPrograms();
      setPrograms(list);
    } catch (err) {
      setFailure(String(err));
      setPrograms([]);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const shown = useMemo(() => {
    const list = programs ?? [];
    const q = filter.trim().toLowerCase();
    if (!q) return list;
    return list.filter(
      (p) =>
        p.name.toLowerCase().includes(q) ||
        p.publisher.toLowerCase().includes(q) ||
        p.install_location.toLowerCase().includes(q),
    );
  }, [programs, filter]);

  const copy = (text: string) => {
    if (!text) return;
    void writeClipboardText(text).catch((err) => setFailure(String(err)));
  };

  /**
   * 点卸载：后端会把「实际拉起的程序、有没有活着、退出码/输出」一并带回来。
   *
   * 之前这里只要 spawn 成功就写「已启动」，而 cmd 找不到路径也只是自己退出
   * 9009 —— 于是界面永远说成功，用户看到的是一个点了没反应的假按钮。
   * 现在成功/失败都贴在这一行下面，失败要能看见原因。
   */
  const runUninstall = async (program: InstalledProgram) => {
    setPendingUninstall(null);
    setBusy(`uninstall:${program.id}`);
    setMessage(null);
    setFailure(null);
    try {
      const started = await programUninstall(program.id);
      const headline = started.exited
        ? t("tools.instUninstExited", { code: started.exit_code ?? 0 })
        : t("tools.instUninstRunning", { pid: started.pid ?? 0 });
      setReceipts((prev) => ({
        ...prev,
        [program.id]: {
          ok: true,
          text: `${t("tools.instUninstallLaunched", {
            name: program.name,
            command: started.command,
          })}\n${headline}`,
          needsAdmin: started.needs_admin,
        },
      }));
    } catch (err) {
      setReceipts((prev) => ({
        ...prev,
        [program.id]: { ok: false, text: String(err), needsAdmin: false },
      }));
    } finally {
      setBusy(null);
    }
  };

  const runElevate = async () => {
    setFailure(null);
    try {
      const result = await relaunchElevated();
      if (!result.elevated) setMessage(t("tools.instElevateDeclined"));
    } catch (err) {
      setFailure(String(err));
    }
  };

  const runScan = async (program: InstalledProgram) => {
    setBusy(`scan:${program.id}`);
    setMessage(null);
    setFailure(null);
    try {
      const scan = await programResidueScan(
        program.name,
        program.install_location,
        program.id,
      );
      setScans((prev) => ({ ...prev, [program.id]: scan }));
      if (scan.items.length === 0) {
        setMessage(t("tools.instResidueEmpty", { name: program.name }));
      }
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const dropItem = (programId: string, path: string) => {
    setScans((prev) => {
      const scan = prev[programId];
      if (!scan) return prev;
      return {
        ...prev,
        [programId]: { ...scan, items: scan.items.filter((i) => i.path !== path) },
      };
    });
  };

  const runErase = async (program: InstalledProgram, item: ResidueItem) => {
    setBusy(`erase:${item.path}`);
    setFailure(null);
    try {
      const done = await programResidueErase(item.kind, item.path, program.name);
      dropItem(program.id, item.path);
      setMessage(
        t("tools.instResidueErased", {
          path: done.path,
          size: formatBytes(done.freed_bytes),
        }),
      );
    } catch (err) {
      setFailure(`${item.path}：${String(err)}`);
    } finally {
      setBusy(null);
    }
  };

  const runEraseAll = async (program: InstalledProgram, scan: ResidueScan) => {
    setBusy(`eraseAll:${program.id}`);
    setFailure(null);
    const failures: string[] = [];
    let freed = 0;
    let done = 0;
    for (const item of scan.items) {
      try {
        const result = await programResidueErase(item.kind, item.path, program.name);
        freed += result.freed_bytes;
        done += 1;
        dropItem(program.id, item.path);
      } catch (err) {
        failures.push(`${item.path}：${String(err)}`);
      }
    }
    setBusy(null);
    setMessage(
      t("tools.instResidueErasedAll", {
        name: program.name,
        count: done,
        size: formatBytes(freed),
      }),
    );
    if (failures.length > 0) setFailure(failures.join("\n"));
  };

  const kindLabel = (kind: string) =>
    kind === "registry"
      ? t("tools.instKindRegistry")
      : kind === "file"
        ? t("tools.instKindFile")
        : t("tools.instKindDir");

  const openProgramMenu = (event: ReactMouseEvent, program: InstalledProgram) => {
    event.preventDefault();
    event.stopPropagation();
    const rowBusy = busy?.endsWith(program.id) ?? false;
    const scanBusy = busy === `scan:${program.id}`;
    const uninstallCommand = program.uninstall_string || program.quiet_uninstall_string;
    const items: ContextMenuItem[] = [
      {
        key: "scan",
        label: t("tools.instResidue"),
        icon: Search,
        disabled: rowBusy || scanBusy,
        onSelect: () => void runScan(program),
      },
      {
        key: "uninstall",
        label: `${t("tools.instUninstall")}…`,
        icon: Trash2,
        danger: true,
        disabled: rowBusy || scanBusy || !uninstallCommand,
        onSelect: () => setPendingUninstall(program),
      },
      {
        key: "copy-name",
        label: t("tools.ctxCopyName"),
        icon: Copy,
        separatorBefore: true,
        onSelect: () => copy(program.name),
      },
      {
        key: "copy-location",
        label: t("tools.ctxCopyPath"),
        icon: Copy,
        disabled: !program.install_location,
        onSelect: () => copy(program.install_location),
      },
      {
        key: "copy-uninstall",
        label: t("tools.ctxCopyCommand"),
        icon: Copy,
        disabled: !uninstallCommand,
        onSelect: () => copy(uninstallCommand),
      },
    ];
    setRowMenu({ x: event.clientX, y: event.clientY, title: program.name, items });
  };

  const openResidueMenu = (event: ReactMouseEvent, item: ResidueItem) => {
    event.preventDefault();
    event.stopPropagation();
    setRowMenu({
      x: event.clientX,
      y: event.clientY,
      title: item.path,
      items: [
        {
          key: "copy-residue-path",
          label: t("tools.ctxCopyPath"),
          icon: Copy,
          onSelect: () => copy(item.path),
        },
      ],
    });
  };

  return (
    <div>
      <DetailHeader
        title={t("tools.uninstall")}
        subtitle={t("tools.uninstallSubtitle")}
        group={groupOfView("uninstall")}
        onBack={onBack}
        action={
          <div className="flex items-center gap-1.5">
            <button className="btn btn-secondary" onClick={() => void load()} disabled={busy !== null}>
              <RefreshCw className={`h-4 w-4 ${busy === null ? "" : "animate-spin"}`} />
              {t("tools.uninstallRefresh")}
            </button>
            <HelpTip text={t("tools.uninstallHint")} />
          </div>
        }
      />

      {message && (
        <div className="card mb-3 whitespace-pre-wrap break-all border-success/40 text-body text-primary">
          {message}
        </div>
      )}
      {failure && (
        <div className="card mb-3 whitespace-pre-wrap break-all border-danger/40 text-body text-primary">
          {failure}
        </div>
      )}

      <div className="card">
        <div className="mb-3 flex flex-wrap items-center gap-2">
          <div className="relative min-w-0 flex-1">
            <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-tertiary" />
            <input
              className="input w-full pl-9"
              value={filter}
              onChange={(event) => setFilter(event.target.value)}
              placeholder={t("tools.instSearch")}
              spellCheck={false}
            />
          </div>
          <span className="text-footnote text-tertiary">
            {programs === null
              ? t("common.loading")
              : t("tools.uninstallCount", { count: programs.length })}
          </span>
        </div>

        {pendingUninstall && (
          <div
            className="mb-3 flex flex-wrap items-center gap-2 rounded-md border border-danger/40 bg-surface-raised px-3 py-2"
            data-inst-confirm={pendingUninstall.id}
          >
            <div className="min-w-0 flex-1">
              <div className="truncate text-footnote font-medium text-primary">
                {t("tools.ctxUninstallTitle", { name: pendingUninstall.name })}
              </div>
              <div className="text-footnote text-secondary">{t("tools.ctxUninstallBody")}</div>
            </div>
            <button
              className="btn btn-danger btn-sm"
              disabled={busy !== null}
              data-inst-confirm-go=""
              onClick={() => void runUninstall(pendingUninstall)}
            >
              {t("tools.instUninstallConfirm")}
            </button>
            <button
              className="btn btn-ghost btn-sm"
              disabled={busy !== null}
              data-inst-confirm-cancel=""
              onClick={() => setPendingUninstall(null)}
            >
              {t("common.cancel")}
            </button>
          </div>
        )}

        {programs === null ? (
          <div className="flex items-center gap-2 text-body text-secondary">
            <Loader2 className="h-4 w-4 animate-spin" />
            {t("common.loading")}
          </div>
        ) : shown.length === 0 ? (
          <div className="text-body text-secondary">
            {filter.trim() ? t("tools.instNoMatch") : t("tools.uninstallEmpty")}
          </div>
        ) : (
          <div>
            <div className="dtable-head" style={{ gridTemplateColumns: INST_COLS }}>
              <span>{t("tools.instColName")}</span>
              <span>{t("tools.instColPublisher")}</span>
              <span className="dtable-num">{t("tools.instColSize")}</span>
              <span>{t("tools.instColScope")}</span>
              <span className="text-right">{t("tools.instColAction")}</span>
            </div>
            {shown.map((program) => {
              const scan = scans[program.id];
              const receipt = receipts[program.id];
              const rowBusy = busy?.endsWith(program.id) ?? false;
              const scanBusy = busy === `scan:${program.id}`;
              const canUninstall = Boolean(
                program.uninstall_string || program.quiet_uninstall_string,
              );
              return (
                <Fragment key={program.id}>
                  <div
                    className="dtable-row row-hover"
                    style={{ gridTemplateColumns: INST_COLS }}
                    data-inst-row={program.id}
                    title={program.install_location || program.name}
                    onContextMenu={(event) => openProgramMenu(event, program)}
                  >
                    <span className="dtable-cell flex items-center gap-2">
                      <PackageX className="h-3.5 w-3.5 shrink-0 text-tertiary" aria-hidden="true" />
                      <span className="truncate text-primary">{program.name}</span>
                      {program.version && (
                        <span className="shrink-0 text-tertiary">{program.version}</span>
                      )}
                    </span>
                    <span className="dtable-cell" title={program.publisher}>
                      {program.publisher || "—"}
                    </span>
                    <span className="dtable-cell dtable-num" title={String(program.size_bytes)}>
                      {program.size_bytes > 0 ? formatBytes(program.size_bytes) : "—"}
                    </span>
                    <span className="dtable-cell">
                      <span className="badge">
                        {program.scope === "hkcu"
                          ? t("tools.uninstallScopeHkcu")
                          : t("tools.uninstallScopeHklm")}
                      </span>
                    </span>
                    <span className="dtable-actions">
                      <button
                        className="chip"
                        disabled={rowBusy || scanBusy}
                        onClick={() => void runScan(program)}
                        data-inst-scan={program.id}
                      >
                        {scanBusy ? (
                          <Loader2 className="h-3 w-3 animate-spin" />
                        ) : (
                          <Search className="h-3 w-3" />
                        )}
                        {t("tools.instResidue")}
                      </button>
                      {canUninstall ? (
                        <button
                          className="chip"
                          disabled={rowBusy || scanBusy}
                          onClick={() => setPendingUninstall(program)}
                          data-inst-uninstall={program.id}
                        >
                          <Trash2 className="h-3 w-3" />
                          {t("tools.instUninstall")}
                        </button>
                      ) : (
                        <span className="text-tertiary">{t("tools.instNoUninstaller")}</span>
                      )}
                    </span>
                  </div>

                  {receipt && (
                    <div
                      className={`dtable-expand whitespace-pre-wrap break-all ${
                        receipt.ok ? "text-secondary" : "border-danger/40 text-primary"
                      }`}
                      data-inst-receipt={program.id}
                    >
                      {receipt.text}
                      {receipt.needsAdmin && (
                        <div className="mt-2 flex flex-wrap items-center gap-2">
                          <span className="text-tertiary">{t("tools.instUninstNeedsAdmin")}</span>
                          <button className="btn btn-secondary btn-sm" onClick={() => void runElevate()}>
                            {t("tools.instElevate")}
                          </button>
                        </div>
                      )}
                    </div>
                  )}

                  {scan && (
                    <div className="dtable-expand" data-inst-scan-panel={program.id}>
                      <div className="mb-2 flex flex-wrap items-center gap-3">
                        <span className="text-primary">
                          {t("tools.instResidueTotal", {
                            count: scan.items.length,
                            size: formatBytes(
                              scan.items.reduce((sum, item) => sum + item.bytes, 0),
                            ),
                          })}
                        </span>
                        <span className="text-tertiary">
                          {t("tools.instResidueScanned", { count: scan.scanned_entries })}
                        </span>
                        {scan.items.length > 0 && (
                          <ConfirmButton
                            className="btn btn-danger btn-sm ml-auto"
                            label={t("tools.instResidueEraseAll")}
                            confirmLabel={t("tools.instResidueEraseAllConfirm", {
                              count: scan.items.length,
                            })}
                            cancelLabel={t("common.cancel")}
                            disabled={busy !== null}
                            onConfirm={() => void runEraseAll(program, scan)}
                          />
                        )}
                      </div>

                      {scan.items.length === 0 ? (
                        <div className="text-secondary">
                          {t("tools.instResidueEmpty", { name: program.name })}
                        </div>
                      ) : (
                        <div className="flex flex-col gap-1">
                          {scan.items.map((item) => (
                            <div
                              key={`${item.kind}:${item.path}`}
                              className="flex flex-wrap items-center gap-2 rounded-md border border-border px-3 py-1.5"
                              data-inst-residue={item.path}
                              onContextMenu={(event) => openResidueMenu(event, item)}
                            >
                              <span className="badge">{kindLabel(item.kind)}</span>
                              <span
                                className="min-w-0 flex-1 truncate font-mono text-primary"
                                title={item.path}
                              >
                                {item.path}
                              </span>
                              <span className="text-tertiary">
                                {item.bytes > 0 ? formatBytes(item.bytes) : item.reason}
                              </span>
                              <ConfirmButton
                                className="btn btn-ghost btn-sm"
                                confirmClassName="btn btn-danger btn-sm"
                                label={t("tools.instResidueDelete")}
                                confirmLabel={t("tools.instResidueDeleteConfirm")}
                                cancelLabel={t("common.cancel")}
                                disabled={busy !== null}
                                onConfirm={() => void runErase(program, item)}
                              />
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  )}
                </Fragment>
              );
            })}
          </div>
        )}
      </div>

      {rowMenu && (
        <ContextMenu
          x={rowMenu.x}
          y={rowMenu.y}
          title={rowMenu.title}
          items={rowMenu.items}
          testId="uninstall"
          onClose={() => setRowMenu(null)}
        />
      )}
    </div>
  );
}
