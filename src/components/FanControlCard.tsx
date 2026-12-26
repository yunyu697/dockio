import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Gauge, ShieldCheck } from "lucide-react";
import {
  fanChannels,
  fanPreview,
  fanRelease,
  fanServiceInstall,
  fanServiceStatus,
  fanSet,
  fanTouch,
  type FanChannel,
  type FanChannelSnapshot,
  type FanServiceStatus,
} from "@/bridge/tauri";

/**
 * 风扇控制卡（批 X）。
 *
 * 口径：
 * · 控制走已安装的 Dockio.Sensors 服务，界面本身不提权——按一次「应用」不弹 UAC；
 * · 每次动手前先预演（只算不写），把「当前 → 目标」和本次写入凭什么能成先摆出来；
 * · 写后读回的是通道自己的实际 PWM 与配对转速，不是把入参回显；
 * · 界面每 20s 摸一次心跳；心跳断、温度越线、服务停机都有兜底（由服务侧执行）。
 */
export function FanControlCard() {
  const { t } = useTranslation();
  const [status, setStatus] = useState<FanServiceStatus | null>(null);
  const [snap, setSnap] = useState<FanChannelSnapshot | null>(null);
  const [failed, setFailed] = useState("");
  const [busy, setBusy] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [installNote, setInstallNote] = useState("");
  const [drafts, setDrafts] = useState<Record<string, number>>({});
  const [receipts, setReceipts] = useState<Record<string, string>>({});
  const [rowBusy, setRowBusy] = useState<string>("");
  const [guards, setGuards] = useState<{ heartbeatSec: number; guardSec: number; cpuC: number; gpuC: number; boardC: number } | null>(null);

  const load = useCallback(async (probe = false) => {
    setBusy(true);
    try {
      const st = await fanServiceStatus();
      setStatus(st);
      if (st.installed && st.state === "Running") {
        const s = await fanChannels(probe);
        setSnap(s);
        setFailed(s.ok ? "" : s.reason ?? "");
      } else {
        setSnap(null);
        setFailed("");
      }
    } catch (e) {
      setFailed(String(e));
      setSnap(null);
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    void load(false);
  }, [load]);

  // 心跳：界面还在看，服务就不该把风扇判成「没人管」。
  useEffect(() => {
    if (!status?.installed || status.state !== "Running") return;
    const timer = window.setInterval(() => {
      void fanTouch().catch(() => {});
    }, 20000);
    return () => window.clearInterval(timer);
  }, [status?.installed, status?.state]);

  const channels = useMemo(() => snap?.channels ?? [], [snap?.channels]);
  const running = status?.installed === true && status.state === "Running";

  const valueOf = (ch: FanChannel) => drafts[ch.id] ?? Math.round(ch.percent ?? 50);

  const apply = async (ch: FanChannel) => {
    const target = valueOf(ch);
    setRowBusy(ch.id);
    try {
      // 先预演：这一次会写成什么样、能不能写，都不落笔先算清。
      const plan = await fanPreview(ch.id, target);
      if (plan.guards) setGuards(plan.guards);
      if (!plan.ok) {
        setReceipts((p) => ({ ...p, [ch.id]: t("monitor.fan.receiptFailed", { reason: plan.reason ?? "" }) }));
        return;
      }
      if (plan.willWrite === false) {
        setReceipts((p) => ({ ...p, [ch.id]: t("monitor.fan.notElevated") }));
        return;
      }

      const r = await fanSet(ch.id, target);
      if (!r.ok) {
        setReceipts((p) => ({ ...p, [ch.id]: t("monitor.fan.receiptFailed", { reason: r.reason ?? "" }) }));
        return;
      }
      const got = r.readback ?? null;
      const rpm = r.fanRpm != null && r.fanRpm > 0 ? `${Math.round(r.fanRpm)} RPM` : "";
      setReceipts((p) => ({
        ...p,
        [ch.id]: r.applied
          ? t("monitor.fan.receiptApplied", { got: got ?? "—", want: r.requested ?? target, rpm })
          : t("monitor.fan.receiptMismatch", { got: got ?? "—", want: r.requested ?? target }),
      }));
      await load(false);
    } catch (e) {
      setReceipts((p) => ({ ...p, [ch.id]: t("monitor.fan.receiptFailed", { reason: String(e) }) }));
    } finally {
      setRowBusy("");
    }
  };

  const release = async (ch: FanChannel) => {
    setRowBusy(ch.id);
    try {
      const r = await fanRelease(ch.id);
      setReceipts((p) => ({
        ...p,
        [ch.id]: r.ok
          ? t("monitor.fan.receiptReleased")
          : t("monitor.fan.receiptFailed", { reason: r.reason ?? "" }),
      }));
      await load(false);
    } catch (e) {
      setReceipts((p) => ({ ...p, [ch.id]: t("monitor.fan.receiptFailed", { reason: String(e) }) }));
    } finally {
      setRowBusy("");
    }
  };

  const install = async () => {
    setInstalling(true);
    setInstallNote("");
    try {
      const r = await fanServiceInstall();
      setInstallNote(
        r.ok
          ? t("monitor.fan.installDone")
          : t("monitor.fan.installFailed", { step: r.step ?? "", exit: r.exit ?? 0 }),
      );
      await load(false);
    } catch (e) {
      setInstallNote(t("monitor.fan.installFailed", { step: String(e), exit: 0 }));
    } finally {
      setInstalling(false);
    }
  };

  const writableLabel = (ch: FanChannel) =>
    ch.writable === "yes"
      ? t("monitor.fan.writableYes")
      : ch.writable === "no"
        ? t("monitor.fan.writableNo")
        : t("monitor.fan.writableUnknown");

  const modeLabel = (ch: FanChannel) =>
    /software/i.test(ch.mode) ? t("monitor.fan.modeSoftware") : t("monitor.fan.modeDefault");

  const guardText = guards
    ? t("monitor.fan.guardNote", {
        hb: guards.heartbeatSec,
        cpu: guards.cpuC,
        gpu: guards.gpuC,
        board: guards.boardC,
      })
    : t("monitor.fan.guardNoteShort");

  return (
    <div className="card" data-fan-card="1" data-fan-service={status ? (running ? "running" : status.state.toLowerCase()) : "unknown"}>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-2.5">
          <div className="tile tile-blue tile-sm">
            <Gauge className="h-4 w-4" />
          </div>
          <span className="text-callout font-medium text-primary">{t("monitor.fan.title")}</span>
          {status ? (
            <span
              className={`badge ${running ? "text-success" : "text-tertiary"}`}
              data-fan-badge={running ? "running" : status.state.toLowerCase()}
            >
              {running
                ? t("monitor.fan.serviceRunning")
                : status.installed
                  ? t("monitor.fan.serviceStopped")
                  : t("monitor.fan.serviceAbsent")}
            </span>
          ) : null}
        </div>
        <div className="flex items-center gap-2">
          {running ? (
            <>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                disabled={busy}
                onClick={() => void load(true)}
                data-fan-probe="1"
              >
                {busy ? t("monitor.fan.reading") : t("monitor.fan.probe")}
              </button>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                disabled={busy}
                onClick={() => void load(false)}
                data-fan-refresh="1"
              >
                {t("monitor.fan.refresh")}
              </button>
            </>
          ) : (
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={installing}
              onClick={() => void install()}
              data-fan-install="1"
            >
              {installing ? t("monitor.fan.installing") : t("monitor.fan.install")}
            </button>
          )}
        </div>
      </div>

      {!running ? (
        <div className="mt-3 rounded-lg bg-inset px-3 py-2 text-caption text-secondary" data-fan-hint="1">
          {status?.installed ? t("monitor.fan.stoppedHint") : t("monitor.fan.installNote")}
          {installNote ? <div className="mt-1 text-tertiary">{installNote}</div> : null}
        </div>
      ) : channels.length === 0 ? (
        <div className="mt-3 text-footnote text-secondary" data-fan-empty="1">
          {busy ? t("monitor.fan.reading") : t("monitor.fan.noChannel")}
          {failed ? <div className="mt-1 text-caption text-warning">{failed}</div> : null}
        </div>
      ) : (
        <div className="mt-3 space-y-2">
          {channels.map((ch) => {
            const pct = valueOf(ch);
            const receipt = receipts[ch.id];
            const rowed = rowBusy === ch.id;
            return (
              <div
                key={ch.id}
                className="rounded-lg bg-inset px-3 py-2"
                data-fan-row="1"
                data-fan-writable={ch.writable}
                data-fan-mode={/software/i.test(ch.mode) ? "software" : "default"}
              >
                <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                  <span className="shrink-0 whitespace-nowrap text-footnote text-primary" title={ch.id}>
                    {ch.name}
                  </span>
                  <span className="min-w-0 max-w-[18rem] flex-1 truncate text-caption text-tertiary" title={ch.hardware}>
                    {ch.hardware}
                  </span>
                  <span className={`badge shrink-0 ${ch.writable === "yes" ? "text-success" : "text-tertiary"}`}>
                    {writableLabel(ch)}
                  </span>
                </div>

                <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-2">
                  <span className="text-caption text-secondary" data-fan-pwm={ch.id}>
                    {ch.percent != null ? `${Math.round(ch.percent)}%` : t("monitor.fan.pwmUnknown")}
                  </span>
                  <span className="text-caption text-tertiary" data-fan-rpm={ch.id}>
                    {ch.fanRpm != null && ch.fanRpm > 0
                      ? `${Math.round(ch.fanRpm)} RPM`
                      : t("monitor.fan.rpmStopped")}
                  </span>
                  <span className="text-caption text-tertiary">{modeLabel(ch)}</span>

                  <div className="ml-auto flex flex-wrap items-center gap-2">
                    <input
                      type="range"
                      min={0}
                      max={100}
                      step={1}
                      value={pct}
                      disabled={rowed}
                      onChange={(e) => setDrafts((p) => ({ ...p, [ch.id]: Number(e.target.value) }))}
                      className="w-28 md:w-36"
                      data-fan-slider={ch.id}
                      aria-label={t("monitor.fan.sliderLabel", { name: ch.name })}
                    />
                    <span className="w-9 text-right text-caption text-primary tabular-nums">{pct}%</span>
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      disabled={rowed}
                      onClick={() => void apply(ch)}
                      data-fan-apply={ch.id}
                    >
                      {rowed ? t("monitor.fan.applying") : t("monitor.fan.apply")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      disabled={rowed}
                      onClick={() => void release(ch)}
                      data-fan-release={ch.id}
                    >
                      {t("monitor.fan.release")}
                    </button>
                  </div>
                </div>

                {receipt ? (
                  <div className="mt-1 text-caption text-secondary" data-fan-receipt={ch.id}>
                    {receipt}
                  </div>
                ) : null}
              </div>
            );
          })}
        </div>
      )}

      <div className="mt-3 flex items-start gap-2 rounded-lg bg-inset px-3 py-2" data-fan-guard="1">
        <ShieldCheck className="mt-0.5 h-3.5 w-3.5 shrink-0 text-success" />
        <span className="min-w-0 flex-1 text-caption text-tertiary">{guardText}</span>
      </div>
    </div>
  );
}
