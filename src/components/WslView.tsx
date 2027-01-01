import { useCallback, useEffect, useState, type MouseEvent as ReactMouseEvent } from "react";
import { HelpTip } from "./HelpTip";
import { ContextMenu, type ContextMenuItem } from "./ContextMenu";
import { Copy, HardDriveDownload, Loader2, RefreshCw, ShieldAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { DetailHeader } from "@/components/DetailHeader";
import { groupOfView } from "@/lib/toolsCatalog";
import { Switch } from "@/components/Switch";
import { ConfirmButton } from "@/components/ConfirmButton";
import {
  formatBytes,
  relaunchElevated,
  wslCompact,
  wslExport,
  wslLastError,
  wslList,
  wslSetSparse,
  writeClipboardText,
  type WslDistro,
  type WslSnapshot,
} from "@/bridge/tauri";

/**
 * WSL 空间与备份。
 *
 * 一屏解决三件事：每个发行版现在占多少（逻辑大小 vs 磁盘实际占用）、能压回来
 * 多少、怎么把整盘备份出去。vhdx 只增不减是这个页面的存在理由——在发行版里删
 * 了 40 GB，Windows 侧看不到任何变化，直到 compact 或转稀疏。
 *
 * 两个写操作都有前提：压缩要管理员且会 `wsl --shutdown`（影响所有发行版），
 * 稀疏转换走 WSL 3.x 的 `--manage`。前提不满足就直接说，不在背后弹 UAC。
 */
export function WslView({ onBack }: { onBack: () => void }) {
  const { t } = useTranslation();
  const [snapshot, setSnapshot] = useState<WslSnapshot | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [message, setMessage] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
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

  const openDistroMenu = (event: ReactMouseEvent, distro: WslDistro, rowBusy: boolean) => {
    event.preventDefault();
    event.stopPropagation();
    setRowMenu({
      x: event.clientX,
      y: event.clientY,
      title: distro.name,
      items: [
        {
          key: "export",
          label: t("tools.wslExport"),
          icon: HardDriveDownload,
          disabled: rowBusy,
          onSelect: () => void runExport(distro),
        },
        {
          key: "sparse",
          label: t("tools.wslSparse"),
          disabled: rowBusy || distro.version !== 2,
          onSelect: () => void runSparse(distro, !distro.sparse),
        },
        {
          key: "copy-name",
          label: t("tools.ctxCopyName"),
          icon: Copy,
          separatorBefore: true,
          onSelect: () => void copyField(distro.name),
        },
        {
          key: "copy-path",
          label: t("tools.ctxCopyPath"),
          icon: Copy,
          disabled: !distro.vhdx_path,
          onSelect: () => {
            if (distro.vhdx_path) void copyField(distro.vhdx_path);
          },
        },
      ],
    });
  };

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const next = await wslList();
      setSnapshot(next);
      if (!next.available && next.note) setFailure(next.note);
    } catch (err) {
      setFailure(String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const runExport = async (distro: WslDistro) => {
    setBusy(`export:${distro.name}`);
    setFailure(null);
    setMessage(null);
    try {
      const done = await wslExport(distro.name);
      if (done) {
        setMessage(
          t("tools.wslExported", {
            name: distro.name,
            size: formatBytes(done.bytes),
            path: done.path,
          }),
        );
      }
    } catch (err) {
      setFailure(String(err));
      const raw = await wslLastError().catch(() => "");
      if (raw) setFailure(`${String(err)}\n${raw}`);
    } finally {
      setBusy(null);
    }
  };

  const runCompact = async (distro: WslDistro) => {
    setBusy(`compact:${distro.name}`);
    setFailure(null);
    setMessage(null);
    try {
      const done = await wslCompact(distro.name);
      setMessage(
        t("tools.wslCompacted", {
          name: distro.name,
          freed: formatBytes(done.freed_bytes),
          before: formatBytes(done.before_bytes),
          after: formatBytes(done.after_bytes),
        }),
      );
      await load();
    } catch (err) {
      const text = String(err);
      if (text.includes("NEED_ADMIN")) {
        setFailure(t("tools.wslNeedAdmin"));
      } else {
        setFailure(text);
        const raw = await wslLastError().catch(() => "");
        if (raw) setFailure(`${text}\n${raw}`);
      }
    } finally {
      setBusy(null);
    }
  };

  /** 批量压缩：逐个压停着的 WSL2 发行版，跳过在跑的（压缩要关 WSL，不能踢掉它们）。 */
  const runCompactAll = async () => {
    const targets = stoppedTargets;
    if (targets.length === 0) return;
    setBusy("compact:all");
    setFailure(null);
    setMessage(null);
    let freed = 0;
    let ok = 0;
    const failed: string[] = [];
    for (const distro of targets) {
      try {
        const done = await wslCompact(distro.name);
        freed += done.freed_bytes;
        ok += 1;
      } catch (err) {
        const text = String(err);
        if (text.includes("NEED_ADMIN")) {
          setFailure(t("tools.wslNeedAdmin"));
          setBusy(null);
          await load();
          return;
        }
        failed.push(`${distro.name}: ${text}`);
      }
    }
    setMessage(
      t("tools.wslCompactAllDone", {
        ok,
        skipped: runningTargets.length,
        freed: formatBytes(freed),
      }),
    );
    if (failed.length > 0) {
      setFailure(`${t("tools.wslCompactAllFailed")}\n${failed.join("\n")}`);
    }
    setBusy(null);
    await load();
  };

  const runSparse = async (distro: WslDistro, sparse: boolean) => {
    setBusy(`sparse:${distro.name}`);
    setFailure(null);
    setMessage(null);
    try {
      const updated = await wslSetSparse(distro.name, sparse);
      // set_sparse 回的是跳过 CLI 的清单（没有状态、没有内部用量），合并时只取文件侧字段，
      // 状态沿用旧值，可回收量按新的占盘重算，随后再拉一次全量把真状态补齐。
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              distros: prev.distros.map((d) =>
                d.name === updated.name
                  ? {
                      ...d,
                      sparse: updated.sparse,
                      size_bytes: updated.size_bytes,
                      disk_bytes: updated.disk_bytes,
                      vhdx_path: updated.vhdx_path,
                      reclaimable_bytes:
                        d.used_bytes != null
                          ? Math.max(0, updated.disk_bytes - d.used_bytes)
                          : null,
                    }
                  : d,
              ),
            }
          : prev,
      );
      setMessage(t(sparse ? "tools.wslSparseOn" : "tools.wslSparseOff", { name: distro.name }));
      void load();
    } catch (err) {
      setFailure(String(err));
      const raw = await wslLastError().catch(() => "");
      if (raw) setFailure(`${String(err)}\n${raw}`);
    } finally {
      setBusy(null);
    }
  };

  const elevated = snapshot?.elevated ?? false;
  const distros = snapshot?.distros ?? [];
  const known = distros.filter((d) => d.reclaimable_bytes != null);
  const totalReclaim = known.reduce((sum, d) => sum + (d.reclaimable_bytes ?? 0), 0);
  const unknownCount = distros.length - known.length;
  // 压缩要先 wsl --shutdown，所以在跑的发行版不进批次：批量按钮只压停着的 WSL2。
  const stoppedTargets = distros.filter(
    (d) => d.version >= 2 && d.state.toLowerCase() !== "running",
  );
  const runningTargets = distros.filter((d) => d.state.toLowerCase() === "running");

  return (
    <div>
      <DetailHeader
        title={t("tools.wsl")}
        subtitle={t("tools.wslSubtitle")}
        group={groupOfView("wsl")}
        onBack={onBack}
        action={
          <div className="flex items-center gap-2">
            <button className="btn btn-secondary" onClick={() => void load()} disabled={loading}>
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.wslRefresh")}
            </button>
            <HelpTip
              text={[t("tools.wslHintEstimate"), t("tools.wslHintCompact"), t("tools.wslHintExport")].join(" ")}
            />
          </div>
        }
      />

      <div className="card mb-3 flex flex-wrap items-center gap-x-6 gap-y-2">
        <div className="text-body text-primary">
          {t("tools.wslVersion")}
          <span className="ml-2 font-mono text-secondary">
            {snapshot?.wsl_version ? snapshot.wsl_version : t("tools.wslUnknown")}
          </span>
        </div>
        <div className="text-body text-primary">
          {t("tools.wslElevation")}
          <span className={`ml-2 ${elevated ? "text-success" : "text-warning"}`}>
            {elevated ? t("tools.wslElevated") : t("tools.wslNotElevated")}
          </span>
        </div>
        <div className="text-body text-primary">
          {t("tools.wslReclaimTotal")}
          <span className="ml-2 font-mono text-secondary">
            {known.length === 0 ? t("tools.wslUnknown") : formatBytes(totalReclaim)}
          </span>
          {unknownCount > 0 && known.length > 0 && (
            <span className="ml-2 text-footnote text-tertiary">
              {t("tools.wslReclaimPartial", { count: unknownCount })}
            </span>
          )}
        </div>
        {!elevated && (
          <button
            className="btn btn-secondary ml-auto"
            onClick={() => void relaunchElevated()}
          >
            <ShieldAlert className="h-4 w-4" />
            {t("tools.wslElevate")}
          </button>
        )}
        <button
          className={elevated ? "btn btn-secondary ml-auto" : "btn btn-secondary"}
          onClick={() => void runCompactAll()}
          disabled={busy !== null || stoppedTargets.length === 0}
          title={
            runningTargets.length > 0
              ? t("tools.wslCompactAllRunning", { count: runningTargets.length })
              : undefined
          }
        >
          {busy === "compact:all" && <Loader2 className="h-4 w-4 animate-spin" />}
          {t("tools.wslCompactAll", { count: stoppedTargets.length })}
        </button>
      </div>

      {message && (
        <div className="card mb-3 border-success/40 text-body text-primary">{message}</div>
      )}
      {failure && (
        <div className="card mb-3 whitespace-pre-wrap border-danger/40 text-body text-primary">
          {failure}
        </div>
      )}

      {loading && distros.length === 0 ? (
        <div className="card flex items-center gap-2 text-body text-secondary">
          <Loader2 className="h-4 w-4 animate-spin" />
          {t("tools.wslLoading")}
        </div>
      ) : distros.length === 0 ? (
        <div className="card text-body text-secondary">
          {snapshot?.available ? t("tools.wslEmpty") : t("tools.wslUnavailable")}
        </div>
      ) : (
        <div className="flex flex-col gap-2">
          {distros.map((distro) => {
            const rowBusy = busy?.endsWith(distro.name) ?? false;
            // 实色 = vhdx 里真有数据的比例；剩下的浅色带就是压回去能省掉的。
            const usedShare =
              distro.used_bytes != null && distro.disk_bytes > 0
                ? Math.min(100, Math.round((distro.used_bytes / distro.disk_bytes) * 100))
                : 100;
            return (
              <div
                key={distro.name}
                className="card"
                data-wsl-row={distro.name}
                onContextMenu={(event) => openDistroMenu(event, distro, rowBusy)}
              >
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-body font-semibold text-primary">{distro.name}</span>
                  <span className="badge">WSL{distro.version}</span>
                  {distro.is_default && <span className="badge badge-accent">{t("tools.wslDefault")}</span>}
                  <span className="badge">
                    {distro.state
                      ? t(`tools.wslState_${distro.state}`, distro.state)
                      : t("tools.wslStateUnknown")}
                  </span>
                  {distro.sparse && <span className="badge">{t("tools.wslSparseBadge")}</span>}
                </div>

                <div className="mt-3 grid gap-3 md:grid-cols-[1fr_auto] md:items-center">
                  <div>
                    <div className="flex items-baseline gap-3 text-body">
                      <span className="font-mono text-primary">{formatBytes(distro.disk_bytes)}</span>
                      <span className="text-footnote text-tertiary">
                        {distro.used_bytes != null
                          ? t("tools.wslUsedInside", { size: formatBytes(distro.used_bytes) })
                          : t("tools.wslLogical", { size: formatBytes(distro.size_bytes) })}
                      </span>
                    </div>
                    {/* 占用条：实色是 vhdx 里真有数据的部分，尾巴上的浅色带就是压缩能还回去的。 */}
                    <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-border">
                      <div
                        className="h-full rounded-full bg-accent"
                        style={{ width: `${usedShare}%` }}
                      />
                    </div>
                    <div className="mt-1.5 text-footnote text-tertiary">
                      {distro.reclaimable_bytes == null
                        ? t("tools.wslReclaimUnknown")
                        : distro.reclaimable_bytes > 0
                          ? t("tools.wslReclaimable", {
                              size: formatBytes(distro.reclaimable_bytes),
                            })
                          : t("tools.wslNoReclaim")}
                      {distro.vhdx_path && (
                        <span className="ml-2 font-mono">{distro.vhdx_path}</span>
                      )}
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    <button
                      className="btn btn-secondary"
                      disabled={rowBusy}
                      onClick={() => void runExport(distro)}
                    >
                      {busy === `export:${distro.name}` ? (
                        <Loader2 className="h-4 w-4 animate-spin" />
                      ) : (
                        <HardDriveDownload className="h-4 w-4" />
                      )}
                      {t("tools.wslExport")}
                    </button>
                    <ConfirmButton
                      className="btn btn-secondary"
                      label={busy === `compact:${distro.name}` ? t("tools.wslCompacting") : t("tools.wslCompact")}
                      confirmLabel={t("tools.wslCompactConfirm")}
                      cancelLabel={t("common.cancel")}
                      disabled={rowBusy}
                      onConfirm={() => void runCompact(distro)}
                    />
                    <div className="flex items-center gap-2 pl-1">
                      <Switch
                        checked={distro.sparse}
                        disabled={rowBusy || distro.version !== 2}
                        onChange={(on) => void runSparse(distro, on)}
                        label={t("tools.wslSparse")}
                      />
                      <span className="text-footnote text-secondary">{t("tools.wslSparse")}</span>
                    </div>
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}
      {rowMenu && (
        <ContextMenu
          x={rowMenu.x}
          y={rowMenu.y}
          title={rowMenu.title}
          testId="wsl"
          items={rowMenu.items}
          onClose={() => setRowMenu(null)}
        />
      )}
    </div>
  );
}
