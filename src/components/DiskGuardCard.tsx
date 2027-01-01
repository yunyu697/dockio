import { useCallback, useEffect, useMemo, useState } from "react";
import { HelpTip } from "./HelpTip";
import { Gauge, Loader2, ShieldAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import {
  diskGuardCheck,
  diskGuardSave,
  diskGuardStatus,
  formatBytes,
  queryDiskVolumes,
  type CleanupPlan,
  type DiskGuardStatus,
  type GuardDrive,
  type VolumeInfo,
} from "@/bridge/tauri";

/**
 * 磁盘水位守卫：盘见底时按点名的那条计划自己动手。
 *
 * 为什么单独一张卡、而且放在计划页而不是设置页：它改变的是「计划什么时候跑」，
 * 用户配完计划的下一个念头就是「夜里关着机谁来清」——答案就在这张卡里。
 *
 * 四个字段都是显式保存，不做「改一下立刻落盘」：这张卡存的是自动删文件的授权，
 * 手滑拨一下就生效，代价比多点一次按钮大。
 *
 * 盯的盘是多选：一块盘一条线，D 盘写满一样会卡住整机。谁先见底谁先动，
 * 两块同时见底先救余量最少的那块。
 */

/**
 * 盘符比较口径与后端 `disk_guard::normalize_root` 一致：`C:\`、`c:/`、` C: ` 都是同一块盘。
 *
 * 后端回给前端的 `roots` 是归一后的 `C:`，而 `query_disk_volumes` 给的是 `C:\`。
 * 不归一就按原串比，等于每块已选的盘都对不上号：勾选项全变未勾，还凭空多出一行
 * 「（现在读不到）」的幽灵盘。
 */
function rootKey(root: string): string {
  return root.trim().replace(/[\\/]+$/, "").toUpperCase();
}

function rootKeys(list: string[]): string {
  return list.map(rootKey).join(",");
}

export function DiskGuardCard({ plans }: { plans: CleanupPlan[] }) {
  const { t } = useTranslation();
  const [status, setStatus] = useState<DiskGuardStatus | null>(null);
  const [volumes, setVolumes] = useState<VolumeInfo[]>([]);
  const [draft, setDraft] = useState<{
    enabled: boolean;
    roots: string[];
    freeGb: string;
    planId: string;
    cooldownHours: string;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);

  const hydrate = useCallback((next: DiskGuardStatus) => {
    setStatus(next);
    setDraft({
      enabled: next.enabled,
      // 草稿里的盘符一律存归一值（`C:`），勾选、比较、保存都用同一口径。
      roots: (next.roots.length > 0 ? next.roots : [next.root]).map(rootKey),
      freeGb: String(next.free_gb),
      planId: next.plan_id,
      cooldownHours: String(Math.round((next.cooldown_min / 60) * 10) / 10),
    });
  }, []);

  const load = useCallback(async () => {
    setFailure(null);
    try {
      const [next, list] = await Promise.all([diskGuardStatus(), queryDiskVolumes()]);
      hydrate(next);
      setVolumes(list);
    } catch (err) {
      setFailure(String(err));
    }
  }, [hydrate]);

  useEffect(() => {
    void load();
  }, [load]);

  /** 能勾的盘：系统里读到的 + 配着但现在插不到的那些（外接盘拔了也要能取消）。 */
  const pickable = useMemo(() => {
    const listed: Array<{ root: string; free: number; total: number }> = volumes.map(
      (volume) => ({ root: volume.root, free: volume.free_bytes, total: volume.total_bytes }),
    );
    for (const root of draft?.roots ?? []) {
      if (!listed.some((item) => rootKey(item.root) === rootKey(root))) {
        listed.push({ root, free: 0, total: 0 });
      }
    }
    return listed;
  }, [volumes, draft]);

  /** 最紧的那块盘：卡里那句「还差多少」只说这块，不把几块盘的数混着说。 */
  const tightest = useMemo(() => {
    const drives: GuardDrive[] = status?.drives ?? [];
    return drives.reduce<GuardDrive | null>((best, drive) => {
      if (drive.free_bytes === null) {
        return best;
      }
      if (!best || best.free_bytes === null || best.free_bytes > drive.free_bytes) {
        return drive;
      }
      return best;
    }, null);
  }, [status]);

  const dirty = useMemo(() => {
    if (!draft || !status) {
      return false;
    }
    const saved = status.roots.length > 0 ? status.roots : [status.root];
    return (
      draft.enabled !== status.enabled ||
      rootKeys(draft.roots) !== rootKeys(saved) ||
      draft.freeGb !== String(status.free_gb) ||
      draft.planId !== status.plan_id ||
      draft.cooldownHours !== String(Math.round((status.cooldown_min / 60) * 10) / 10)
    );
  }, [draft, status]);

  const toggleRoot = (root: string, on: boolean) => {
    if (!draft) {
      return;
    }
    const key = rootKey(root);
    const roots = on
      ? draft.roots.includes(key)
        ? draft.roots
        : [...draft.roots, key]
      : draft.roots.filter((value) => value !== key);
    setDraft({ ...draft, roots });
  };

  const save = async () => {
    if (!draft || draft.roots.length === 0) {
      return;
    }
    setBusy(true);
    setFailure(null);
    setNote(null);
    try {
      const freeGb = Number.parseInt(draft.freeGb, 10);
      const hours = Number.parseFloat(draft.cooldownHours);
      const next = await diskGuardSave({
        enabled: draft.enabled,
        root: draft.roots[0],
        roots: draft.roots,
        free_gb: Number.isFinite(freeGb) ? freeGb : (status?.free_gb ?? 10),
        plan_id: draft.planId,
        cooldown_min: Number.isFinite(hours) ? Math.round(hours * 60) : (status?.cooldown_min ?? 180),
        last_at: status?.last_at ?? null,
        last_try: status?.last_try ?? null,
        last_note: status?.last_note ?? "",
      });
      hydrate(next);
      setNote(t("tools.dgSaved"));
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  };

  const checkNow = async () => {
    setBusy(true);
    setFailure(null);
    setNote(null);
    try {
      const before = status?.last_at ?? null;
      const next = await diskGuardCheck();
      hydrate(next);
      setNote(
        next.last_at !== null && next.last_at !== before
          ? t("tools.dgCheckedFired")
          : t("tools.dgCheckedIdle"),
      );
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  };

  const stateText = status ? t(`tools.dgState_${status.state}`) : "";
  const line = status?.last_at
    ? t("tools.dgLast", {
        time: new Date(status.last_at * 1000).toLocaleString(),
        note: status.last_note || "—",
      })
    : t("tools.dgNever");

  return (
    <div className="card mb-3" data-disk-guard>
      <div className="mb-1 flex flex-wrap items-center gap-2">
        {status?.state === "short" || status?.state === "cooling" ? (
          <ShieldAlert className="h-4 w-4 text-warning" />
        ) : (
          <Gauge className="h-4 w-4 text-secondary" />
        )}
        <span className="flex items-center gap-1.5 text-headline text-primary">
          {t("tools.dgTitle")}
          <HelpTip text={t("tools.dgHint")} />
        </span>
        {status && (
          <span
            className={`badge ${status.state === "short" ? "text-warning" : ""}`}
            data-dg-state={status.state}
          >
            {stateText}
          </span>
        )}
      </div>

      {!draft ? (
        <div className="flex items-center gap-2 text-body text-secondary">
          <Loader2 className="h-4 w-4 animate-spin" />
          {t("common.loading")}
        </div>
      ) : (
        <>
          <div className="mb-3 flex flex-wrap items-start gap-x-6 gap-y-3">
            <label className="flex items-center gap-2 pb-1.5 text-body text-primary">
              <input
                type="checkbox"
                checked={draft.enabled}
                onChange={(e) => setDraft({ ...draft, enabled: e.target.checked })}
                data-dg-enable
              />
              <span>{t("tools.dgEnable")}</span>
            </label>

            <div className="flex flex-col gap-1">
              <span className="flex items-center gap-1.5 text-footnote text-secondary">
                {t("tools.dgRoots")}
                <HelpTip text={t("tools.dgRootsHint")} />
              </span>
              <div className="flex flex-wrap gap-x-4 gap-y-1" data-dg-roots={draft.roots.join(",")}>
                {pickable.map((volume) => (
                  <label key={volume.root} className="flex items-center gap-2 text-body text-primary">
                    <input
                      type="checkbox"
                      checked={draft.roots.some((value) => rootKey(value) === rootKey(volume.root))}
                      onChange={(e) => toggleRoot(volume.root, e.target.checked)}
                      data-dg-root={volume.root}
                    />
                    <span>
                      {volume.total > 0
                        ? t("tools.dgRootOption", {
                            root: volume.root,
                            free: formatBytes(volume.free),
                            total: formatBytes(volume.total),
                          })
                        : t("tools.dgRootGone", { root: volume.root })}
                    </span>
                  </label>
                ))}
              </div>
              {draft.roots.length === 0 && (
                <span className="text-caption text-warning">
                  {t("tools.dgRootsEmpty")}
                </span>
              )}
            </div>

            <label className="flex flex-col gap-1">
              <span className="text-footnote text-secondary">{t("tools.dgFree")}</span>
              <div className="flex items-center gap-2">
                <input
                  className="input w-20"
                  inputMode="numeric"
                  value={draft.freeGb}
                  onChange={(e) => setDraft({ ...draft, freeGb: e.target.value })}
                  data-dg-free
                />
                <span className="text-footnote text-tertiary">GB</span>
              </div>
            </label>

            <label className="flex flex-col gap-1">
              <span className="text-footnote text-secondary">{t("tools.dgPlan")}</span>
              <select
                className="input w-48"
                value={draft.planId}
                onChange={(e) => setDraft({ ...draft, planId: e.target.value })}
                data-dg-plan
              >
                <option value="">{t("tools.dgPlanNone")}</option>
                {plans.map((plan) => (
                  <option key={plan.id} value={plan.id}>
                    {plan.name}
                  </option>
                ))}
                {draft.planId !== "" && !plans.some((plan) => plan.id === draft.planId) && (
                  <option value={draft.planId}>{t("tools.dgPlanGone")}</option>
                )}
              </select>
            </label>

            <label className="flex flex-col gap-1">
              <span className="text-footnote text-secondary">{t("tools.dgCooldown")}</span>
              <div className="flex items-center gap-2">
                <input
                  className="input w-20"
                  inputMode="decimal"
                  value={draft.cooldownHours}
                  onChange={(e) => setDraft({ ...draft, cooldownHours: e.target.value })}
                  data-dg-cooldown
                />
                <span className="text-footnote text-tertiary">{t("tools.dgCooldownUnit")}</span>
              </div>
            </label>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              className="btn btn-secondary"
              onClick={() => void save()}
              disabled={busy || !dirty || draft.roots.length === 0}
            >
              {busy ? <Loader2 className="h-4 w-4 animate-spin" /> : null}
              {t("tools.dgSave")}
            </button>
            <button className="btn btn-ghost" onClick={() => void checkNow()} disabled={busy}>
              {t("tools.dgCheck")}
            </button>
            {status?.state === "cooling" && status.next_at && (
              <span className="text-footnote text-tertiary">
                {t("tools.dgCooldownLeft", {
                  time: new Date(status.next_at * 1000).toLocaleTimeString(),
                })}
              </span>
            )}
            <span className="text-footnote text-secondary">
              {t("tools.dgPlanLine", {
                plan: status?.plan_name || t("tools.dgPlanNone"),
                extra: status && !status.plan_enabled ? t("tools.dgPlanOff") : "",
              })}
            </span>
          </div>

          {status && status.drives.length > 0 && (
            <div className="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-footnote">
              {status.drives.map((drive) => (
                <span
                  key={drive.root}
                  className={
                    drive.state === "short" || drive.state === "cooling"
                      ? "text-warning"
                      : "text-secondary"
                  }
                  data-dg-drive={drive.state}
                >
                  {t("tools.dgDriveRow", {
                    root: drive.root,
                    free:
                      drive.free_bytes === null
                        ? t("tools.dgUnknown")
                        : formatBytes(drive.free_bytes),
                    line: `${status.free_gb} GB`,
                    state: t(`tools.dgState_${drive.state}`),
                  })}
                </span>
              ))}
            </div>
          )}

          {status && status.report.spell_secs >= 86400 && (
            <div className="mt-2" data-dg-spell={status.report.spell_secs}>
              <div className="text-footnote text-warning">
                {t("tools.dgSpell", {
                  hours: Math.floor(status.report.spell_secs / 3600),
                  n: status.report.tried.filter((fire) => fire.escalated).length,
                  size: formatBytes(status.report.spell_freed),
                })}
              </div>
              <div className="mt-1 flex flex-wrap gap-x-3 gap-y-1 text-caption text-tertiary">
                {status.report.tried.map((fire, index) => (
                  <span key={`${fire.at}-${index}`}>
                    {t("tools.dgSpellOne", {
                      time: new Date(fire.at * 1000).toLocaleTimeString(),
                      plan: fire.plan_name || t("tools.dgPlanNone"),
                      got:
                        fire.freed_bytes > 0
                          ? formatBytes(fire.freed_bytes)
                          : t("tools.dgSpellEmpty"),
                    })}
                  </span>
                ))}
              </div>
              <div
                className={`mt-1 text-footnote ${status.report.stuck ? "text-warning" : "text-secondary"}`}
                data-dg-spell-next
              >
                {status.report.stuck
                  ? t("tools.dgSpellStuck", {
                      root: tightest?.root ?? status.root,
                      gap: formatBytes(
                        Math.max(0, status.free_gb * 1024 ** 3 - (tightest?.free_bytes ?? 0)),
                      ),
                      plan: status.plan_name || t("tools.dgPlanNone"),
                    })
                  : status.hands.length > 0
                    ? t("tools.dgSpellNext", {
                        plan: status.hands[0].name,
                        size: status.hands[0].guess
                          ? t("tools.dgSpellGuess")
                          : formatBytes(status.hands[0].bytes),
                      })
                    : t("tools.dgSpellWait")}
              </div>
            </div>
          )}
          {status && status.report.empty_streak >= 2 && (
            <div className="mt-2 text-footnote text-warning" data-dg-empty={status.report.empty_streak}>
              {t("tools.dgEmpty", {
                n: status.report.empty_streak,
                plan: status.plan_name || t("tools.dgPlanNone"),
                hours: Math.round((status.cooldown_now / 60) * 10) / 10,
              })}
            </div>
          )}
          <div className="mt-2 text-caption text-tertiary" data-dg-last>
            {line}
          </div>
          {note && <div className="mt-2 text-footnote text-success">{note}</div>}
          {failure && <div className="mt-2 break-all text-footnote text-danger">{failure}</div>}
        </>
      )}
    </div>
  );
}
