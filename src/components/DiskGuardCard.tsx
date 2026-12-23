import { useCallback, useEffect, useMemo, useState } from "react";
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
 */
export function DiskGuardCard({ plans }: { plans: CleanupPlan[] }) {
  const { t } = useTranslation();
  const [status, setStatus] = useState<DiskGuardStatus | null>(null);
  const [volumes, setVolumes] = useState<VolumeInfo[]>([]);
  const [draft, setDraft] = useState<{
    enabled: boolean;
    root: string;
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
      root: next.root,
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

  const dirty = useMemo(() => {
    if (!draft || !status) {
      return false;
    }
    return (
      draft.enabled !== status.enabled ||
      draft.root !== status.root ||
      draft.freeGb !== String(status.free_gb) ||
      draft.planId !== status.plan_id ||
      draft.cooldownHours !== String(Math.round((status.cooldown_min / 60) * 10) / 10)
    );
  }, [draft, status]);

  const save = async () => {
    if (!draft) {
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
        root: draft.root,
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
        <span className="text-headline text-primary">{t("tools.dgTitle")}</span>
        {status && (
          <span
            className={`badge ${status.state === "short" ? "text-warning" : ""}`}
            data-dg-state={status.state}
          >
            {stateText}
          </span>
        )}
      </div>
      <div className="mb-3 text-caption text-tertiary">{t("tools.dgHint")}</div>

      {!draft ? (
        <div className="flex items-center gap-2 text-body text-secondary">
          <Loader2 className="h-4 w-4 animate-spin" />
          {t("common.loading")}
        </div>
      ) : (
        <>
          <div className="mb-3 flex flex-wrap items-end gap-x-6 gap-y-3">
            <label className="flex items-center gap-2 pb-1.5 text-body text-primary">
              <input
                type="checkbox"
                checked={draft.enabled}
                onChange={(e) => setDraft({ ...draft, enabled: e.target.checked })}
                data-dg-enable
              />
              <span>{t("tools.dgEnable")}</span>
            </label>

            <label className="flex flex-col gap-1">
              <span className="text-footnote text-secondary">{t("tools.dgRoot")}</span>
              <select
                className="input w-64"
                value={draft.root}
                onChange={(e) => setDraft({ ...draft, root: e.target.value })}
                data-dg-root
              >
                {volumes.map((volume) => (
                  <option key={volume.root} value={volume.root}>
                    {t("tools.dgRootOption", {
                      root: volume.root,
                      free: formatBytes(volume.free_bytes),
                      total: formatBytes(volume.total_bytes),
                    })}
                  </option>
                ))}
                {!volumes.some((volume) => volume.root === draft.root) && (
                  <option value={draft.root}>{draft.root}</option>
                )}
              </select>
            </label>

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
            <button className="btn btn-secondary" onClick={() => void save()} disabled={busy || !dirty}>
              {busy ? <Loader2 className="h-4 w-4 animate-spin" /> : null}
              {t("tools.dgSave")}
            </button>
            <button className="btn btn-ghost" onClick={() => void checkNow()} disabled={busy}>
              {t("tools.dgCheck")}
            </button>
            {status && (
              <span className="text-footnote text-secondary">
                {t("tools.dgReading", {
                  root: status.root,
                  free:
                    status.free_bytes === null
                      ? t("tools.dgUnknown")
                      : formatBytes(status.free_bytes),
                  line: `${status.free_gb} GB`,
                  plan: status.plan_name || t("tools.dgPlanNone"),
                  extra: status.plan_enabled ? "" : t("tools.dgPlanOff"),
                })}
              </span>
            )}
            {status?.state === "cooling" && status.next_at && (
              <span className="text-footnote text-tertiary">
                {t("tools.dgCooldownLeft", {
                  time: new Date(status.next_at * 1000).toLocaleTimeString(),
                })}
              </span>
            )}
          </div>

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
                      root: status.root,
                      gap: formatBytes(
                        Math.max(0, status.free_gb * 1024 ** 3 - (status.free_bytes ?? 0)),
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
