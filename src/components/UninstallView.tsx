import { useCallback, useEffect, useMemo, useState } from "react";
import { HelpTip } from "./HelpTip";
import { Loader2, PackageX, RefreshCw, Search } from "lucide-react";
import { useTranslation } from "react-i18next";
import { DetailHeader } from "@/components/DetailHeader";
import { groupOfView } from "@/lib/toolsCatalog";
import { ConfirmButton } from "@/components/ConfirmButton";
import {
  formatBytes,
  programResidueErase,
  programResidueScan,
  programUninstall,
  queryInstalledPrograms,
  relaunchElevated,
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

  /**
   * 点卸载：后端会把「实际拉起的程序、有没有活着、退出码/输出」一并带回来。
   *
   * 之前这里只要 spawn 成功就写「已启动」，而 cmd 找不到路径也只是自己退出
   * 9009 —— 于是界面永远说成功，用户看到的是一个点了没反应的假按钮。
   * 现在成功/失败都贴在这一行下面，失败要能看见原因。
   */
  const runUninstall = async (program: InstalledProgram) => {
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
          <div className="flex flex-col gap-2">
            {shown.map((program) => {
              const scan = scans[program.id];
              const receipt = receipts[program.id];
              const rowBusy = busy?.endsWith(program.id) ?? false;
              const scanBusy = busy === `scan:${program.id}`;
              return (
                <div key={program.id} className="rounded-lg border border-border">
                  <div className="flex flex-wrap items-center gap-3 px-4 py-3 row-hover">
                    <div className="icon-chip text-secondary">
                      <PackageX className="h-4 w-4" />
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-body text-primary">{program.name}</div>
                      <div className="truncate text-footnote text-secondary">
                        {[
                          program.version,
                          program.publisher,
                          program.size_bytes > 0 ? formatBytes(program.size_bytes) : "",
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </div>
                      {program.install_location && (
                        <div className="truncate font-mono text-footnote text-tertiary">
                          {program.install_location}
                        </div>
                      )}
                    </div>
                    <span className="badge">
                      {program.scope === "hkcu"
                        ? t("tools.uninstallScopeHkcu")
                        : t("tools.uninstallScopeHklm")}
                    </span>
                    <div className="flex items-center gap-2">
                      <button
                        className="btn btn-secondary"
                        disabled={rowBusy || scanBusy}
                        onClick={() => void runScan(program)}
                      >
                        {scanBusy ? (
                          <Loader2 className="h-4 w-4 animate-spin" />
                        ) : (
                          <Search className="h-4 w-4" />
                        )}
                        {t("tools.instResidue")}
                      </button>
                      {program.uninstall_string || program.quiet_uninstall_string ? (
                        <ConfirmButton
                          className="btn btn-secondary"
                          confirmClassName="btn btn-danger"
                          label={t("tools.instUninstall")}
                          confirmLabel={t("tools.instUninstallConfirm")}
                          cancelLabel={t("common.cancel")}
                          disabled={rowBusy || scanBusy}
                          onConfirm={() => void runUninstall(program)}
                        />
                      ) : (
                        <span className="text-footnote text-tertiary">
                          {t("tools.instNoUninstaller")}
                        </span>
                      )}
                    </div>
                  </div>

                  {receipt && (
                    <div
                      className={`whitespace-pre-wrap break-all border-t px-4 py-3 text-footnote ${
                        receipt.ok
                          ? "border-border text-secondary"
                          : "border-danger/40 text-primary"
                      }`}
                    >
                      {receipt.text}
                      {receipt.needsAdmin && (
                        <div className="mt-2 flex flex-wrap items-center gap-2">
                          <span className="text-tertiary">{t("tools.instUninstNeedsAdmin")}</span>
                          <button className="btn btn-secondary" onClick={() => void runElevate()}>
                            {t("tools.instElevate")}
                          </button>
                        </div>
                      )}
                    </div>
                  )}

                  {scan && (
                    <div className="border-t border-border px-4 py-3">
                      <div className="mb-2 flex flex-wrap items-center gap-3">
                        <span className="text-body text-primary">
                          {t("tools.instResidueTotal", {
                            count: scan.items.length,
                            size: formatBytes(
                              scan.items.reduce((sum, item) => sum + item.bytes, 0),
                            ),
                          })}
                        </span>
                        <span className="text-footnote text-tertiary">
                          {t("tools.instResidueScanned", { count: scan.scanned_entries })}
                        </span>
                        {scan.items.length > 0 && (
                          <ConfirmButton
                            className="btn btn-danger ml-auto"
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
                        <div className="text-body text-secondary">
                          {t("tools.instResidueEmpty", { name: program.name })}
                        </div>
                      ) : (
                        <div className="flex flex-col gap-1.5">
                          {scan.items.map((item) => (
                            <div
                              key={`${item.kind}:${item.path}`}
                              className="flex flex-wrap items-center gap-2 rounded-md bg-surface-raised px-3 py-2"
                            >
                              <span className="badge">{kindLabel(item.kind)}</span>
                              <span className="min-w-0 flex-1 truncate font-mono text-footnote text-primary">
                                {item.path}
                              </span>
                              <span className="text-footnote text-tertiary">
                                {item.bytes > 0 ? formatBytes(item.bytes) : item.reason}
                              </span>
                              <ConfirmButton
                                className="btn btn-ghost"
                                confirmClassName="btn btn-danger"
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
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
