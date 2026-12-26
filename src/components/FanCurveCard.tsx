import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { LineChart, Plus, ShieldCheck, Trash2 } from "lucide-react";
import {
  fanChannels,
  fanCurveClear,
  fanCurveDelete,
  fanCurveLive,
  fanCurves,
  fanCurveRefreshTray,
  fanCurveSave,
  fanCurveToggle,
  fanServiceStatus,
  fanTouch,
  type FanChannel,
  type FanCurve,
  type FanCurveConflict,
  type FanCurveLive,
  type FanCurveState,
} from "@/bridge/tauri";

/**
 * 风扇曲线编辑器（批 Y / Y2）。
 *
 * 口径（批 Y 定下的五条）：
 * · 曲线跑在服务里：这里保存的是「定义」，关掉窗口风扇仍按曲线走；
 * · 定义落 %ProgramData%\Dockio\fan-curves.json，服务启动自己读；
 * · 形态是多点折线 + 滞回 + 起停延迟，不做任意曲线——可判定、可验收；
 * · 温度源只列当前真读得到数的那几路，不猜哪一路最准；
 * · 关掉/删掉一条曲线就把它占的通道交回 BIOS，风扇不会卡在最后一个百分比上。
 */
type Draft = {
  id: string;
  name: string;
  source: string;
  targets: string[];
  points: [number, number][];
  hysteresisPercent: number;
  startDelaySec: number;
};

const PRESET_POINTS: [number, number][] = [
  [40, 30],
  [55, 40],
  [70, 65],
  [85, 100],
];

export function FanCurveCard() {
  const { t } = useTranslation();
  const [state, setState] = useState<FanCurveState | null>(null);
  const [live, setLive] = useState<FanCurveLive | null>(null);
  const [channels, setChannels] = useState<FanChannel[]>([]);
  const [running, setRunning] = useState(false);
  const [failed, setFailed] = useState("");
  const [busy, setBusy] = useState(false);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [receipt, setReceipt] = useState("");
  const [rowBusy, setRowBusy] = useState("");

  const load = useCallback(async () => {
    setBusy(true);
    try {
      const status = await fanServiceStatus();
      const isRunning = status.installed && status.state === "Running";
      setRunning(isRunning);
      if (!isRunning) {
        setState(null);
        setLive(null);
        setChannels([]);
        setFailed("");
        return;
      }

      const [curves, snap, tick] = await Promise.all([fanCurves(), fanChannels(false), fanCurveLive()]);
      setState(curves);
      setChannels(snap.channels ?? []);
      setLive(tick);
      setFailed(curves.ok ? "" : curves.loadReason ?? "");
      void fanCurveRefreshTray().catch(() => {});
    } catch (e) {
      setFailed(String(e));
      setState(null);
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // 曲线在跑：界面只负责把「现在它读到多少、算出多少」摆出来，每 10s 刷一次。
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => {
      void fanCurveLive()
        .then((next) => setLive(next))
        .catch(() => {});
      void fanTouch().catch(() => {});
    }, 10000);
    return () => window.clearInterval(timer);
  }, [running]);

  const curves = useMemo(() => state?.curves ?? [], [state?.curves]);
  const sources = useMemo(() => state?.sources ?? [], [state?.sources]);
  const writableChannels = useMemo(
    () => channels.filter((c) => c.writable !== "no"),
    [channels],
  );

  const tickOf = (id: string) => live?.tick?.find((row) => row.id === id);

  // 一路只许一条曲线管（批 Z / Z2）：服务侧按「最后保存/启用者」定 owner，
  // 这里只负责把「谁管、谁让位」当面摆出来，不做第二套判定。
  const conflicts = useMemo<FanCurveConflict[]>(
    () => state?.conflicts ?? live?.conflicts ?? [],
    [state?.conflicts, live?.conflicts],
  );
  const nameOf = useCallback(
    (id: string) => curves.find((c) => c.id === id)?.name || id,
    [curves],
  );
  const channelName = useCallback(
    (id: string) => channels.find((c) => c.id === id)?.name ?? id.split("::").pop() ?? id,
    [channels],
  );
  const ownerNow = useMemo(() => {
    const map = new Map<string, string>();
    conflicts.forEach((row) => map.set(row.channel, row.owner));
    return map;
  }, [conflicts]);

  const startNew = () => {
    const source = sources[0]?.id ?? "";
    const targets = writableChannels.slice(0, 1).map((c) => c.id);
    setDraft({
      id: `curve-${Date.now().toString(36)}`,
      name: t("monitor.fanCurve.defaultName"),
      source,
      targets,
      points: PRESET_POINTS.map(([a, b]) => [a, b] as [number, number]),
      hysteresisPercent: 3,
      startDelaySec: 5,
    });
    setReceipt("");
  };

  const startEdit = (curve: FanCurve) => {
    setDraft({
      id: curve.id,
      name: curve.name ?? curve.id,
      source: curve.source,
      targets: [...curve.targets],
      points: curve.points.map(([a, b]) => [a, b] as [number, number]),
      hysteresisPercent: curve.hysteresisPercent ?? 3,
      startDelaySec: curve.startDelaySec ?? 5,
    });
    setReceipt("");
  };

  const save = async () => {
    if (!draft) return;
    setBusy(true);
    try {
      const res = await fanCurveSave({
        id: draft.id,
        name: draft.name.trim() || draft.id,
        source: draft.source,
        targets: draft.targets,
        points: draft.points,
        hysteresisPercent: draft.hysteresisPercent,
        startDelaySec: draft.startDelaySec,
        enabled: true,
      });
      setReceipt(
        res.ok
          ? t("monitor.fanCurve.saved", { n: draft.targets.length })
          : t("monitor.fanCurve.rejected", { reason: reasonText(res.reason ?? "") }),
      );
      if (res.ok) setDraft(null);
      await load();
    } catch (e) {
      setReceipt(t("monitor.fanCurve.rejected", { reason: String(e) }));
    } finally {
      setBusy(false);
      setRowBusy("");
    }
  };

  const toggle = async (curve: FanCurve) => {
    setRowBusy(curve.id);
    try {
      const next = !curve.enabled;
      const res = await fanCurveToggle(curve.id, next);
      setReceipt(
        res.ok
          ? next
            ? t("monitor.fanCurve.enabledNote", { n: res.released ?? 0 })
            : t("monitor.fanCurve.disabledNote", { n: res.released ?? 0 })
          : t("monitor.fanCurve.rejected", { reason: reasonText(res.reason ?? "") }),
      );
      await load();
    } catch (e) {
      setReceipt(t("monitor.fanCurve.rejected", { reason: String(e) }));
    } finally {
      setRowBusy("");
    }
  };

  const remove = async (curve: FanCurve) => {
    setRowBusy(curve.id);
    try {
      const res = await fanCurveDelete(curve.id);
      setReceipt(
        res.ok
          ? t("monitor.fanCurve.deleted", { n: res.released ?? 0 })
          : t("monitor.fanCurve.rejected", { reason: reasonText(res.reason ?? "") }),
      );
      await load();
    } catch (e) {
      setReceipt(t("monitor.fanCurve.rejected", { reason: String(e) }));
    } finally {
      setRowBusy("");
    }
  };

  const clearAll = async () => {
    setBusy(true);
    try {
      const res = await fanCurveClear();
      setReceipt(
        res.ok
          ? t("monitor.fanCurve.clearedNote", { n: res.released ?? 0 })
          : t("monitor.fanCurve.rejected", { reason: reasonText(res.reason ?? "") }),
      );
      await load();
    } catch (e) {
      setReceipt(t("monitor.fanCurve.rejected", { reason: String(e) }));
    } finally {
      setBusy(false);
    }
  };

  const reasonText = (code: string) => {
    const key = `monitor.fanCurve.reason.${code.split(":")[0]}`;
    const text = t(key);
    return text === key ? code : text;
  };

  const shortSource = (id: string) => {
    const hit = sources.find((s) => s.id === id);
    return hit ? `${hit.name} · ${Math.round(hit.value)}°C` : id.split("::").pop() ?? id;
  };

  return (
    <div
      className="card"
      data-fan-curve-card="1"
      data-fan-curve-service={running ? "running" : "stopped"}
      data-fan-curve-count={curves.length}
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-2.5">
          <div className="tile tile-blue tile-sm">
            <LineChart className="h-4 w-4" />
          </div>
          <span className="text-callout font-medium text-primary">{t("monitor.fanCurve.title")}</span>
          <span className="badge text-tertiary" data-fan-curve-badge={curves.filter((c) => c.enabled).length}>
            {t("monitor.fanCurve.count", {
              n: curves.length,
              active: curves.filter((c) => c.enabled).length,
            })}
          </span>
        </div>
        <div className="flex items-center gap-2">
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            disabled={!running || busy || draft !== null}
            onClick={startNew}
            data-fan-curve-new="1"
          >
            <Plus className="mr-1 h-3.5 w-3.5" />
            {t("monitor.fanCurve.new")}
          </button>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            disabled={!running || busy || curves.length === 0}
            onClick={() => void clearAll()}
            data-fan-curve-clear="1"
          >
            {t("monitor.fanCurve.clearAll")}
          </button>
        </div>
      </div>

      {!running ? (
        <div className="mt-3 rounded-lg bg-inset px-3 py-2 text-caption text-secondary" data-fan-curve-hint="stopped">
          {t("monitor.fanCurve.needService")}
        </div>
      ) : null}

      {running && curves.length === 0 && !draft ? (
        <div className="mt-3 text-footnote text-secondary" data-fan-curve-empty="1">
          {busy ? t("monitor.fanCurve.loading") : t("monitor.fanCurve.empty")}
        </div>
      ) : null}

      {curves.length > 0 ? (
        <div className="mt-3 space-y-2">
          {curves.map((curve) => {
            const tick = tickOf(curve.id);
            const rowed = rowBusy === curve.id;
            return (
              <div
                key={curve.id}
                className="rounded-lg bg-inset px-3 py-2"
                data-fan-curve-row="1"
                data-fan-curve-id={curve.id}
                data-fan-curve-enabled={curve.enabled ? "1" : "0"}
              >
                <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                  <span className="shrink-0 whitespace-nowrap text-footnote text-primary" title={curve.id}>
                    {curve.name || curve.id}
                  </span>
                  <span className="min-w-0 max-w-[16rem] flex-1 truncate text-caption text-tertiary">
                    {shortSource(curve.source)}
                  </span>
                  <span className="badge shrink-0 text-tertiary">
                    {t("monitor.fanCurve.targets", { n: curve.targets.length })}
                  </span>
                  <span
                    className={`badge shrink-0 ${curve.enabled ? "text-success" : "text-tertiary"}`}
                    data-fan-curve-state={curve.enabled ? "on" : "off"}
                  >
                    {curve.enabled ? t("monitor.fanCurve.on") : t("monitor.fanCurve.off")}
                  </span>
                  {tick?.shadowed ? (
                    <span
                      className="badge shrink-0 text-warning"
                      data-fan-curve-shadowed={curve.id}
                      title={t("monitor.fanCurve.shadowedHint", { n: tick.shadowed })}
                    >
                      {t("monitor.fanCurve.shadowed", {
                        n: tick.shadowed,
                        owner: nameOf(tick.yieldedTo ?? ""),
                      })}
                    </span>
                  ) : null}
                </div>

                <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-2">
                  <span className="text-caption text-secondary" data-fan-curve-live={curve.id}>
                    {tick
                      ? t("monitor.fanCurve.live", {
                          temp: tick.sourceTemp != null ? Math.round(tick.sourceTemp) : "—",
                          percent: tick.percent != null ? Math.round(tick.percent) : "—",
                        })
                      : t("monitor.fanCurve.liveIdle")}
                  </span>
                  {tick?.reason ? (
                    <span className="text-caption text-warning" data-fan-curve-reason={curve.id}>
                      {reasonText(tick.reason)}
                    </span>
                  ) : null}
                  <span className="text-caption text-tertiary">
                    {t("monitor.fanCurve.shape", {
                      points: curve.points.length,
                      hyst: curve.hysteresisPercent ?? 0,
                      delay: curve.startDelaySec ?? 0,
                    })}
                  </span>

                  <div className="ml-auto flex items-center gap-2">
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      disabled={rowed}
                      onClick={() => void toggle(curve)}
                      data-fan-curve-toggle={curve.id}
                    >
                      {curve.enabled ? t("monitor.fanCurve.turnOff") : t("monitor.fanCurve.turnOn")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      disabled={rowed}
                      onClick={() => startEdit(curve)}
                      data-fan-curve-edit={curve.id}
                    >
                      {t("monitor.fanCurve.edit")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      disabled={rowed}
                      onClick={() => void remove(curve)}
                      data-fan-curve-delete={curve.id}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      ) : null}

      {running && conflicts.length > 0 ? (
        <div
          className="mt-2 rounded-lg border border-border px-3 py-2"
          data-fan-curve-conflicts={conflicts.length}
        >
          <div className="text-caption text-warning">
            {t("monitor.fanCurve.conflictTitle", { n: conflicts.length })}
          </div>
          <div className="mt-1 space-y-0.5">
            {conflicts.map((row) => (
              <div
                key={row.channel}
                className="text-caption text-secondary"
                data-fan-curve-conflict={row.channel}
              >
                {t("monitor.fanCurve.conflictLine", {
                  channel: channelName(row.channel),
                  owner: nameOf(row.owner),
                  others: (row.others ?? []).map(nameOf).join(" / "),
                })}
              </div>
            ))}
          </div>
        </div>
      ) : null}

      {draft ? (
        <div className="mt-3 rounded-lg border border-border px-3 py-3" data-fan-curve-editor="1">
          <div className="grid gap-2 md:grid-cols-2">
            <label className="flex flex-col gap-1">
              <span className="text-caption text-tertiary">{t("monitor.fanCurve.fieldName")}</span>
              <input
                className="input"
                value={draft.name}
                onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                data-fan-curve-field="name"
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-caption text-tertiary">{t("monitor.fanCurve.fieldSource")}</span>
              <select
                className="input"
                value={draft.source}
                onChange={(e) => setDraft({ ...draft, source: e.target.value })}
                data-fan-curve-field="source"
              >
                {sources.map((s) => (
                  <option key={s.id} value={s.id}>
                    {`${s.name} · ${Math.round(s.value)}°C`}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-caption text-tertiary">{t("monitor.fanCurve.fieldHysteresis")}</span>
              <input
                type="number"
                min={0}
                max={20}
                className="input"
                value={draft.hysteresisPercent}
                onChange={(e) => setDraft({ ...draft, hysteresisPercent: Number(e.target.value) })}
                data-fan-curve-field="hysteresis"
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-caption text-tertiary">{t("monitor.fanCurve.fieldDelay")}</span>
              <input
                type="number"
                min={0}
                max={120}
                className="input"
                value={draft.startDelaySec}
                onChange={(e) => setDraft({ ...draft, startDelaySec: Number(e.target.value) })}
                data-fan-curve-field="delay"
              />
            </label>
          </div>

          <div className="mt-3">
            <span className="text-caption text-tertiary">{t("monitor.fanCurve.fieldTargets")}</span>
            <div className="mt-1 flex flex-wrap gap-x-4 gap-y-1">
              {writableChannels.length === 0 ? (
                <span className="text-caption text-warning">{t("monitor.fanCurve.noTarget")}</span>
              ) : (
                writableChannels.map((ch) => (
                  <label key={ch.id} className="flex items-center gap-1.5 text-caption text-secondary">
                    <input
                      type="checkbox"
                      checked={draft.targets.includes(ch.id)}
                      onChange={(e) => {
                        const next = e.target.checked
                          ? [...draft.targets, ch.id]
                          : draft.targets.filter((x) => x !== ch.id);
                        setDraft({ ...draft, targets: next });
                      }}
                      data-fan-curve-target={ch.id}
                    />
                    {ch.name}
                    {ownerNow.get(ch.id) && ownerNow.get(ch.id) !== draft.id ? (
                      <span className="text-tertiary" data-fan-curve-owner-now={ch.id}>
                        {t("monitor.fanCurve.ownerNow", { owner: nameOf(ownerNow.get(ch.id) ?? "") })}
                      </span>
                    ) : null}
                  </label>
                ))
              )}
            </div>
          </div>

          <div className="mt-3">
            <div className="flex items-center justify-between">
              <span className="text-caption text-tertiary">{t("monitor.fanCurve.fieldPoints")}</span>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() =>
                  setDraft({
                    ...draft,
                    points: [
                      ...draft.points,
                      [
                        Math.min(95, (draft.points[draft.points.length - 1]?.[0] ?? 60) + 5),
                        100,
                      ] as [number, number],
                    ],
                  })
                }
                data-fan-curve-addpoint="1"
              >
                {t("monitor.fanCurve.addPoint")}
              </button>
            </div>
            <div className="mt-1 space-y-1">
              {draft.points.map((point, index) => (
                <div key={index} className="flex items-center gap-2" data-fan-curve-point={index}>
                  <input
                    type="number"
                    className="input w-20"
                    value={point[0]}
                    onChange={(e) => {
                      const next = [...draft.points];
                      next[index] = [Number(e.target.value), point[1]];
                      setDraft({ ...draft, points: next });
                    }}
                    aria-label={t("monitor.fanCurve.pointTemp")}
                  />
                  <span className="text-caption text-tertiary">°C →</span>
                  <input
                    type="number"
                    className="input w-20"
                    value={point[1]}
                    onChange={(e) => {
                      const next = [...draft.points];
                      next[index] = [point[0], Number(e.target.value)];
                      setDraft({ ...draft, points: next });
                    }}
                    aria-label={t("monitor.fanCurve.pointPercent")}
                  />
                  <span className="text-caption text-tertiary">%</span>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    disabled={draft.points.length <= 2}
                    onClick={() => setDraft({ ...draft, points: draft.points.filter((_, i) => i !== index) })}
                    data-fan-curve-removepoint={index}
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))}
            </div>
            <CurvePreview points={draft.points} />
          </div>

          <div className="mt-3 flex items-center gap-2">
            <button
              type="button"
              className="btn btn-primary btn-sm"
              disabled={busy}
              onClick={() => void save()}
              data-fan-curve-save="1"
            >
              {busy ? t("monitor.fanCurve.saving") : t("monitor.fanCurve.save")}
            </button>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              disabled={busy}
              onClick={() => setDraft(null)}
              data-fan-curve-cancel="1"
            >
              {t("monitor.fanCurve.cancel")}
            </button>
          </div>
        </div>
      ) : null}

      {receipt ? (
        <div className="mt-2 text-caption text-secondary" data-fan-curve-receipt="1">
          {receipt}
        </div>
      ) : null}

      {state?.path ? (
        <div className="mt-2 text-caption text-tertiary" data-fan-curve-path="1">
          {t("monitor.fanCurve.store", { path: state.path })}
        </div>
      ) : null}

      <div className="mt-3 flex items-start gap-2 rounded-lg bg-inset px-3 py-2" data-fan-curve-guard="1">
        <ShieldCheck className="mt-0.5 h-3.5 w-3.5 shrink-0 text-success" />
        <span className="min-w-0 flex-1 text-caption text-tertiary">{t("monitor.fanCurve.guard")}</span>
      </div>

      {failed ? (
        <div className="mt-2 text-caption text-warning" data-fan-curve-failed="1">
          {reasonText(failed)}
        </div>
      ) : null}
    </div>
  );
}

/** 折线预览：只画这张折线本身，不给假刻度——温度 30–100、百分比 0–100 固定范围。 */
function CurvePreview({ points }: { points: [number, number][] }) {
  const sorted = [...points].sort((a, b) => a[0] - b[0]);
  const x = (temp: number) => ((Math.min(100, Math.max(30, temp)) - 30) / 70) * 260;
  const y = (percent: number) => 96 - (Math.min(100, Math.max(0, percent)) / 100) * 88;
  const line = sorted.map(([temp, percent]) => `${x(temp).toFixed(1)},${y(percent).toFixed(1)}`).join(" ");

  return (
    <svg
      viewBox="0 0 260 104"
      className="mt-2 h-24 w-full max-w-[26rem]"
      role="img"
      data-fan-curve-preview="1"
      aria-label="curve preview"
    >
      <rect x="0" y="0" width="260" height="104" rx="6" className="fill-inset" />
      <polyline points={line} fill="none" stroke="currentColor" strokeWidth="2" className="text-accent" />
      {sorted.map(([temp, percent], index) => (
        <circle key={index} cx={x(temp)} cy={y(percent)} r="2.5" className="fill-accent" />
      ))}
    </svg>
  );
}
