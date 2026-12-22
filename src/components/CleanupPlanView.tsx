import { useCallback, useEffect, useMemo, useState } from "react";
import { AlarmClock, ArrowLeft, FolderOpen, Loader2, RefreshCw, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { PageHeader } from "@/components/PageHeader";
import { ConfirmButton } from "@/components/ConfirmButton";
import { Switch } from "@/components/Switch";
import {
  cleanupPlanDelete,
  cleanupPlanHistory,
  cleanupPlanStats,
  type CleanupStats,
  cleanupPlanList,
  cleanupPlanRun,
  cleanupPlanSave,
  cleanupPlanSetEnabled,
  formatBytes,
  largeFilesOpenDir,
  type CleanupActions,
  type CleanupPlan,
  type CleanupPlanTarget,
  type CleanupRun,
} from "@/bridge/tauri";

const DAY_KEYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"] as const;
type DayKey = (typeof DAY_KEYS)[number];

const ACTION_KEYS = ["temp_files", "recycle_bin", "thumbnail_cache", "wsl_compact"] as const;

const EMPTY_ACTIONS: CleanupActions = {
  temp_files: false,
  recycle_bin: false,
  thumbnail_cache: false,
  wsl_compact: false,
};

interface Draft {
  id: string;
  name: string;
  time: string;
  days: DayKey[];
  actions: CleanupActions;
  /** 门槛按 MB 输入，0 表示不设。存盘前换成字节。 */
  minMb: string;
  notify: boolean;
  /** 到点只测算、不删除。新计划默认开，关掉才是真删。 */
  dryRun: boolean;
  /** 点名的目录：只清其中 N 天以上没动过的文件。 */
  targets: CleanupPlanTarget[];
}

function emptyDraft(): Draft {
  return {
    id: "",
    name: "",
    time: "03:30",
    days: [],
    actions: { ...EMPTY_ACTIONS },
    minMb: "0",
    notify: true,
    dryRun: true,
    targets: [],
  };
}

function draftOf(plan: CleanupPlan): Draft {
  return {
    id: plan.id,
    name: plan.name,
    time: plan.time,
    days: plan.days.filter((d): d is DayKey =>
      (DAY_KEYS as readonly string[]).includes(d),
    ),
    actions: { ...plan.actions },
    minMb: plan.min_bytes > 0 ? String(Math.round(plan.min_bytes / (1024 * 1024))) : "0",
    notify: plan.notify,
    dryRun: plan.dry_run,
    targets: (plan.targets ?? []).map((target) => ({ ...target })),
  };
}

function stamp(unix: number): string {
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(
    d.getMinutes(),
  )}`;
}

/**
 * 清理计划：按「星期 + 时刻」跑一组清理动作。
 *
 * 规则页管的是阈值（回收站超过 5 GB 就提醒），这里管的是时间（每周一 03:30
 * 清临时文件与缩略图）。计划只复用已有的三个清理模块，自己不实现删除；
 * 每个计划都能先试运行，试运行只统计不删。
 */
export function CleanupPlanView({ onBack }: { onBack: () => void }) {
  const { t } = useTranslation();
  const [plans, setPlans] = useState<CleanupPlan[] | null>(null);
  const [history, setHistory] = useState<CleanupRun[]>([]);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [stats, setStats] = useState<CleanupStats | null>(null);
  /** 手工粘贴的目录路径；大文件页的树是另一条入口，两条都通到同一份 targets。 */
  const [targetInput, setTargetInput] = useState("");

  const load = useCallback(async () => {
    setFailure(null);
    try {
      const [list, runs, aggregate] = await Promise.all([
        cleanupPlanList(),
        cleanupPlanHistory(),
        cleanupPlanStats(30),
      ]);
      setPlans(list);
      setHistory(runs);
      setStats(aggregate);
    } catch (err) {
      setFailure(String(err));
      setPlans([]);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const dayLabel = useCallback(
    (day: DayKey) => t(`tools.cpDay${day[0].toUpperCase()}${day.slice(1)}`),
    [t],
  );

  const actionLabel = useCallback(
    (key: string) =>
      key === "temp_files"
        ? t("tools.cpActTemp")
        : key === "recycle_bin"
          ? t("tools.cpActBin")
          : key === "thumbnail_cache"
            ? t("tools.cpActThumb")
            : key === "wsl_compact"
              ? t("tools.cpActWsl")
              : key === "folder"
                ? t("tools.cpActFolder")
                : key,
    [t],
  );

  const scheduleLabel = useCallback(
    (plan: CleanupPlan) => {
      if (plan.days.length === 0) return t("tools.cpEveryDayAt", { time: plan.time });
      const days = plan.days
        .filter((d): d is DayKey => (DAY_KEYS as readonly string[]).includes(d))
        .map(dayLabel)
        .join(" ");
      return t("tools.cpDaysAt", { days, time: plan.time });
    },
    [dayLabel, t],
  );

  const addTarget = () => {
    const path = targetInput.trim();
    if (!path || !draft) return;
    if (draft.targets.some((item) => item.path.toLowerCase() === path.toLowerCase())) {
      setFailure(t("tools.cpTargetDup"));
      return;
    }
    setDraft({ ...draft, targets: [...draft.targets, { path, older_days: 30 }] });
    setTargetInput("");
    setFailure(null);
  };

  const save = async () => {
    if (!draft) return;    const actions = draft.actions;
    if (
      !actions.temp_files &&
      !actions.recycle_bin &&
      !actions.thumbnail_cache &&
      !actions.wsl_compact &&
      draft.targets.length === 0
    ) {
      setFailure(t("tools.cpNeedAction"));
      return;
    }
    const minMb = Number(draft.minMb.trim() || "0");
    if (!Number.isFinite(minMb) || minMb < 0) {
      setFailure(t("tools.cpMinInvalid"));
      return;
    }
    setBusy("save");
    setFailure(null);
    try {
      const saved = await cleanupPlanSave({
        id: draft.id,
        name: draft.name.trim(),
        time: draft.time,
        days: [...draft.days],
        actions,
        enabled: true,
        last_run: null,
        last_key: 0,
        min_bytes: Math.round(minMb * 1024 * 1024),
        notify: draft.notify,
        dry_run: draft.dryRun,
        targets: draft.targets.map((target) => ({
          path: target.path,
          older_days: target.older_days,
        })),
      });
      setMessage(t("tools.cpSaved", { name: saved.name, time: scheduleLabel(saved) }));
      setDraft(null);
      await load();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const toggleEnabled = async (plan: CleanupPlan, enabled: boolean) => {
    setBusy(`enable:${plan.id}`);
    try {
      const updated = await cleanupPlanSetEnabled(plan.id, enabled);
      setPlans((prev) => (prev ?? []).map((p) => (p.id === updated.id ? updated : p)));
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const remove = async (plan: CleanupPlan) => {
    setBusy(`delete:${plan.id}`);
    try {
      await cleanupPlanDelete(plan.id);
      setMessage(t("tools.cpDeleted", { name: plan.name }));
      await load();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const run = async (plan: CleanupPlan, dryRun: boolean) => {
    setBusy(`run:${plan.id}:${dryRun ? "dry" : "real"}`);
    setFailure(null);
    try {
      const result = await cleanupPlanRun(plan.id, dryRun);
      setMessage(
        t(dryRun ? "tools.cpDryDone" : "tools.cpRunDone", {
          name: plan.name,
          size: formatBytes(result.freed_bytes),
        }),
      );
      setExpanded(plan.id);
      await load();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const outcomeLine = (run: CleanupRun) => (
    <div className="mt-2 flex flex-col gap-1 border-t border-border pt-2">
      {run.outcomes.map((o) => (
        <div key={o.key} className="flex flex-wrap items-baseline gap-2 text-footnote">
          <span className="w-24 shrink-0 text-secondary">{actionLabel(o.key)}</span>
          <span className="font-mono text-primary">{formatBytes(o.bytes)}</span>
          {o.skipped && <span className="badge">{t("tools.cpGatedTag")}</span>}
          <span className={o.ok ? "text-tertiary" : "text-danger"}>{o.note}</span>
        </div>
      ))}
    </div>
  );

  const listed = plans ?? [];
  const historyShown = useMemo(() => history.slice(0, 8), [history]);

  return (
    <div>
      <PageHeader
        title={t("tools.cleanupPlan")}
        subtitle={t("tools.cpSubtitle")}
        action={
          <div className="flex items-center gap-2">
            <button className="btn btn-ghost" onClick={onBack}>
              <ArrowLeft className="h-4 w-4" />
              {t("tools.cpBack")}
            </button>
            <button
              className="btn btn-secondary"
              onClick={() => void load()}
              disabled={busy !== null}
            >
              <RefreshCw className={`h-4 w-4 ${busy === null ? "" : "animate-spin"}`} />
              {t("tools.cpRefresh")}
            </button>
            <button
              className="btn btn-accent"
              onClick={() => {
                setDraft(emptyDraft());
                setMessage(null);
                setFailure(null);
              }}
              disabled={draft !== null}
            >
              {t("tools.cpNew")}
            </button>
          </div>
        }
      />

      {message && (
        <div className="card mb-3 whitespace-pre-wrap break-all border-success/40 text-body text-primary">
          {message}
        </div>
      )}

      {/* 计划页自己也要有成效读数：不用回仪表盘就知道这堆计划到底省了多少 */}
      {stats && (
        <div className="card mb-3 flex flex-wrap items-center gap-x-6 gap-y-2 text-body text-primary">
          <div>
            <span className="text-secondary">{t("tools.cpStatsFreed")}</span>
            <span className="ml-2 font-mono">
              {formatBytes(stats.freed_bytes)}
            </span>
          </div>
          <div>
            <span className="text-secondary">{t("tools.cpStatsRuns")}</span>
            <span className="ml-2 font-mono">{stats.runs}</span>
          </div>
          {stats.gated > 0 && (
            <div className="text-secondary">
              {t("tools.cpStatsGated", { count: stats.gated })}
            </div>
          )}
          <div className="text-secondary">
            {stats.next_run
              ? t("tools.cpStatsNext", {
                  name: stats.next_run.name,
                  time: new Date(
                    Date.now() + stats.next_run.in_minutes * 60_000,
                  ).toLocaleString(undefined, {
                    weekday: "short",
                    hour: "2-digit",
                    minute: "2-digit",
                  }),
                })
              : t("tools.cpStatsNoNext")}
          </div>
          <div className="text-tertiary text-caption">{t("tools.cpCatchup")}</div>
        </div>
      )}

      {failure && (
        <div className="card mb-3 whitespace-pre-wrap break-all border-danger/40 text-body text-primary">
          {failure}
        </div>
      )}

      {draft && (
        <div className="card mb-3">
          <div className="mb-3 text-headline text-primary">
            {draft.id ? t("tools.cpEditTitle") : t("tools.cpNewTitle")}
          </div>

          <div className="mb-3 flex flex-wrap items-end gap-3">
            <label className="flex min-w-[16rem] flex-1 flex-col gap-1">
              <span className="text-footnote text-secondary">{t("tools.cpName")}</span>
              <input
                className="input"
                value={draft.name}
                placeholder={t("tools.cpNamePlaceholder")}
                maxLength={40}
                onChange={(e) => setDraft({ ...draft, name: e.target.value })}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-footnote text-secondary">{t("tools.cpTime")}</span>
              <input
                className="input w-32"
                type="time"
                value={draft.time}
                onChange={(e) => setDraft({ ...draft, time: e.target.value })}
              />
            </label>
          </div>

          <div className="mb-3 flex flex-col gap-1">
            <span className="text-footnote text-secondary">{t("tools.cpDays")}</span>
            <div className="flex flex-wrap items-center gap-1.5">
              {DAY_KEYS.map((day) => {
                const on = draft.days.includes(day);
                return (
                  <button
                    key={day}
                    className={`btn-sm ${on ? "btn-accent" : "btn-secondary"}`}
                    onClick={() =>
                      setDraft({
                        ...draft,
                        days: on
                          ? draft.days.filter((d) => d !== day)
                          : [...draft.days, day],
                      })
                    }
                  >
                    {dayLabel(day)}
                  </button>
                );
              })}
              <span className="ml-1 text-footnote text-tertiary">
                {draft.days.length === 0 ? t("tools.cpDaysEmptyMeans") : ""}
              </span>
            </div>
          </div>

          <div className="mb-3 flex flex-col gap-1">
            <span className="text-footnote text-secondary">{t("tools.cpActions")}</span>
            <div className="flex flex-col gap-1.5">
              {ACTION_KEYS.map((key) => (
                <label key={key} className="flex items-center gap-2 text-body text-primary">
                  <input
                    type="checkbox"
                    checked={draft.actions[key]}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        actions: { ...draft.actions, [key]: e.target.checked },
                      })
                    }
                  />
                  <span>{actionLabel(key)}</span>
                </label>
              ))}
            </div>
          </div>

          <div className="mb-3 flex flex-col gap-1">
            <span className="text-footnote text-secondary">{t("tools.cpTargets")}</span>
            <div className="flex flex-col gap-1.5">
              {draft.targets.map((target, index) => (
                <div
                  key={target.path}
                  className="flex flex-wrap items-center gap-2 rounded-md border border-border px-2 py-1.5"
                >
                  <span className="min-w-0 flex-1 truncate font-mono text-footnote text-primary">
                    {target.path}
                  </span>
                  <input
                    className="input w-20"
                    inputMode="numeric"
                    value={target.older_days}
                    aria-label={t("tools.cpTargetAge")}
                    onChange={(e) => {
                      const days = Number(e.target.value.replace(/[^\d]/g, ""));
                      setDraft({
                        ...draft,
                        targets: draft.targets.map((item, i) =>
                          i === index
                            ? { ...item, older_days: Number.isFinite(days) ? days : 0 }
                            : item,
                        ),
                      });
                    }}
                  />
                  <span className="text-caption text-tertiary">{t("tools.cpTargetDays")}</span>
                  <button
                    type="button"
                    className="btn-ghost flex h-5 w-5 items-center justify-center rounded-sm"
                    title={t("tools.lfTreeOpen")}
                    aria-label={t("tools.lfTreeOpen")}
                    onClick={() => void largeFilesOpenDir(target.path).catch(() => {})}
                  >
                    <FolderOpen className="h-3 w-3" />
                  </button>
                  <button
                    type="button"
                    className="btn-ghost flex h-5 w-5 items-center justify-center rounded-sm"
                    title={t("tools.cpTargetRemove")}
                    aria-label={t("tools.cpTargetRemove")}
                    onClick={() =>
                      setDraft({
                        ...draft,
                        targets: draft.targets.filter((_, i) => i !== index),
                      })
                    }
                  >
                    <X className="h-3 w-3" />
                  </button>
                </div>
              ))}
            </div>
            <div className="mt-1 flex flex-wrap items-center gap-2">
              <input
                className="input min-w-0 flex-1 font-mono"
                placeholder={t("tools.cpTargetPlaceholder")}
                value={targetInput}
                onChange={(e) => setTargetInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") addTarget();
                }}
              />
              <button
                type="button"
                className="btn btn-secondary"
                onClick={addTarget}
                disabled={targetInput.trim().length === 0 || draft.targets.length >= 8}
              >
                {t("tools.cpTargetAdd")}
              </button>
            </div>
            <span className="text-caption text-tertiary">{t("tools.cpTargetHint")}</span>
          </div>

          <div className="mb-3 flex flex-wrap items-end gap-3">
            <label className="flex flex-col gap-1">
              <span className="text-footnote text-secondary">{t("tools.cpMinBytes")}</span>
              <div className="flex items-center gap-2">
                <input
                  className="input w-28"
                  inputMode="numeric"
                  value={draft.minMb}
                  onChange={(e) => setDraft({ ...draft, minMb: e.target.value })}
                />
                <span className="text-footnote text-tertiary">MB</span>
              </div>
            </label>
            <label className="flex items-center gap-2 pb-1.5 text-body text-primary">
              <input
                type="checkbox"
                checked={draft.dryRun}
                onChange={(e) => setDraft({ ...draft, dryRun: e.target.checked })}
              />
              <span>{t("tools.cpPlanDry")}</span>
            </label>
            <label className="flex items-center gap-2 pb-1.5 text-body text-primary">
              <input
                type="checkbox"
                checked={draft.notify}
                onChange={(e) => setDraft({ ...draft, notify: e.target.checked })}
              />
              <span>{t("tools.cpNotify")}</span>
            </label>
            <span className="mb-2 text-footnote text-tertiary">{t("tools.cpMinHint")}</span>
          </div>

          {!draft.dryRun && (
            <div className="mb-3 rounded-[--radius-sm] border border-warning/40 px-3 py-2 text-footnote text-primary">
              {t("tools.cpPlanRealWarn")}
            </div>
          )}

          <div className="flex items-center gap-2">
            <button className="btn btn-accent" onClick={() => void save()} disabled={busy !== null}>
              {busy === "save" && <Loader2 className="h-4 w-4 animate-spin" />}
              {t("tools.cpSave")}
            </button>
            <button className="btn btn-ghost" onClick={() => setDraft(null)}>
              {t("common.cancel")}
            </button>
          </div>
        </div>
      )}

      <div className="card">
        {plans === null ? (
          <div className="flex items-center gap-2 text-body text-secondary">
            <Loader2 className="h-4 w-4 animate-spin" />
            {t("common.loading")}
          </div>
        ) : listed.length === 0 ? (
          <div className="text-body text-secondary">{t("tools.cpNoPlans")}</div>
        ) : (
          <div className="flex flex-col gap-2">
            {listed.map((plan) => {
              const runBusy = busy?.startsWith(`run:${plan.id}`) ?? false;
              const last = plan.last_run;
              return (
                <div key={plan.id} className="rounded-lg border border-border">
                  <div className="flex flex-wrap items-center gap-3 px-4 py-3 row-hover">
                    <div className="icon-chip text-secondary">
                      <AlarmClock className="h-4 w-4" />
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-body text-primary">{plan.name}</div>
                      <div className="truncate text-footnote text-secondary">
                        {scheduleLabel(plan)}
                      </div>
                      {(plan.targets?.length ?? 0) > 0 && (
                        <div className="truncate font-mono text-caption text-tertiary">
                          {(plan.targets ?? [])
                            .map(
                              (target) =>
                                `${target.path} · ${target.older_days}${t("tools.cpTargetDaysShort")}`,
                            )
                            .join("  ·  ")}
                        </div>
                      )}
                    </div>
                    <div className="flex flex-wrap items-center gap-1">
                      {ACTION_KEYS.filter((k) => plan.actions[k]).map((k) => (
                        <span key={k} className="badge">
                          {actionLabel(k)}
                        </span>
                      ))}
                      {(plan.targets?.length ?? 0) > 0 && (
                        <span className="badge">
                          {t("tools.cpTargetBadge", { count: plan.targets?.length ?? 0 })}
                        </span>
                      )}
                      {plan.min_bytes > 0 && (
                        <span className="badge">
                          {t("tools.cpMinBadge", { size: formatBytes(plan.min_bytes) })}
                        </span>
                      )}
                      <span className="badge">
                        {plan.dry_run ? t("tools.cpPlanDryTag") : t("tools.cpPlanRealTag")}
                      </span>
                    </div>
                    <Switch
                      checked={plan.enabled}
                      onChange={(next) => void toggleEnabled(plan, next)}
                      disabled={busy !== null}
                      label={plan.name}
                    />
                    <div className="flex items-center gap-2">
                      <button
                        className="btn btn-ghost"
                        onClick={() => setExpanded(expanded === plan.id ? null : plan.id)}
                        disabled={!last}
                      >
                        {last ? t("tools.cpLastRunToggle") : t("tools.cpNeverRun")}
                      </button>
                      <button
                        className="btn btn-secondary"
                        onClick={() => void run(plan, true)}
                        disabled={busy !== null || !plan.enabled}
                      >
                        {runBusy && <Loader2 className="h-4 w-4 animate-spin" />}
                        {t("tools.cpDryRun")}
                      </button>
                      <ConfirmButton
                        label={t("tools.cpRunNow")}
                        confirmLabel={t("tools.cpRunNowConfirm")}
                        cancelLabel={t("common.cancel")}
                        className="btn btn-secondary"
                        confirmClassName="btn btn-danger"
                        disabled={busy !== null || !plan.enabled}
                        onConfirm={() => void run(plan, false)}
                      />
                      <button
                        className="btn btn-ghost"
                        onClick={() => {
                          setDraft(draftOf(plan));
                          setMessage(null);
                          setFailure(null);
                        }}
                        disabled={busy !== null}
                      >
                        {t("tools.cpEdit")}
                      </button>
                      <ConfirmButton
                        label={t("tools.cpDelete")}
                        confirmLabel={t("tools.cpDeleteConfirm")}
                        cancelLabel={t("common.cancel")}
                        disabled={busy !== null}
                        onConfirm={() => void remove(plan)}
                      />
                    </div>
                  </div>
                  {expanded === plan.id && last && (
                    <div className="px-4 pb-3">
                      <div className="text-footnote text-secondary">
                        {t("tools.cpLastRun", {
                          at: stamp(last.at),
                          size: formatBytes(last.freed_bytes),
                        })}
                        {last.dry_run ? ` · ${t("tools.cpDryTag")}` : ""}
                        {last.gated ? ` · ${t("tools.cpGatedTag")}` : ""}
                      </div>
                      {last.gated && last.reason && (
                        <div className="mt-1 text-footnote text-tertiary">{last.reason}</div>
                      )}
                      {outcomeLine(last)}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}

        <div className="mt-3 flex flex-col gap-1 text-footnote text-tertiary">
          <div>{t("tools.cpHint")}</div>
          <div>{t("tools.cpHintWsl")}</div>
          <div>{t("tools.cpHintMirror")}</div>
        </div>
      </div>

      {historyShown.length > 0 && (
        <div className="card mt-3">
          <div className="mb-2 text-headline text-primary">{t("tools.cpHistory")}</div>
          <div className="flex flex-col gap-1">
            {historyShown.map((item) => (
              <div
                key={`${item.at}-${item.dry_run}-${item.freed_bytes}`}
                className="flex flex-wrap items-baseline gap-3 text-footnote"
              >
                <span className="font-mono text-secondary">{stamp(item.at)}</span>
                <span className="text-primary">{formatBytes(item.freed_bytes)}</span>
                <span className="text-tertiary">
                  {item.dry_run
                    ? t("tools.cpDryTag")
                    : item.gated
                      ? t("tools.cpGatedTag")
                      : t("tools.cpRealTag")}
                </span>
                <span className="text-tertiary">
                  {item.outcomes
                    .map((o) => `${actionLabel(o.key)}${o.skipped ? t("tools.cpSkipSuffix") : ""}`)
                    .join(" · ")}
                </span>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
