import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Thermometer } from "lucide-react";
import { queryThermal, type ThermalReading, type ThermalSnapshot } from "@/bridge/tauri";
import { seedWarm, takeWarm } from "@/lib/monitorWarm";

/// 温度与风扇：先说清「现在读到什么」，再说清「为什么这条读不到」。
/// 读全量读数只走常驻服务（LocalSystem），既不需要管理员也不弹 UAC；
/// 服务没装时才退回 ACPI 热区，并说清去哪装。

interface Group {
  key: "zone" | "cpu" | "mainboard" | "gpu" | "storage" | "fan";
  labelKey: string;
  primary: string;
  detail: string;
}

const round1 = (v: number) => (Math.round(v * 10) / 10).toFixed(1).replace(/\.0$/, "");

function pick(readings: ThermalReading[], kinds: string[], type: string) {
  return readings.filter((r) => kinds.includes(r.kind) && r.type === type);
}

function range(values: number[]) {
  if (values.length === 0) return "";
  const min = Math.min(...values);
  const max = Math.max(...values);
  const f = (v: number) => round1(v);
  return min === max ? f(min) : `${f(min)}–${f(max)}`;
}

export function ThermalCard() {
  const { t } = useTranslation();
  // 启动预热里已经有这一份就先摆出来：硬件读数跟「点没点开这一页」无关，
  // 开门先看到数字，再等这一轮真值覆盖。
  const [snap, setSnap] = useState<ThermalSnapshot | null>(() => takeWarm()?.thermal ?? null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string>("");

  const load = useCallback(async (full: boolean) => {
    setBusy(true);
    setFailed("");
    try {
      const next = await queryThermal(full);
      setSnap(next);
      seedWarm({ thermal: next });
    } catch (e) {
      // 命令本身失败（IPC 断了 / 被系统拦下）与「读不到传感器」是两回事，分开说。
      setFailed(String(e));
    } finally {
      setBusy(false);
    }
  }, []);

  // 首屏只读免提权那一路：有数就先摆出来，用户想看全再点。
  useEffect(() => {
    void load(false);
  }, [load]);

  const groups = useMemo<Group[]>(() => {
    const readings = snap?.readings ?? [];
    if (readings.length === 0) return [];

    const out: Group[] = [];

    // 免提权那一路只给 ACPI 热区，也要摆出来：空着一片会让人以为卡没做好。
    const zones = pick(readings, ["ThermalZone"], "Temperature");
    if (zones.length) {
      const hottest = zones.reduce((a, b) => (b.value > a.value ? b : a));
      out.push({
        key: "zone",
        labelKey: "monitor.thermal.acpiZone",
        primary: `${round1(hottest.value)} °C`,
        detail:
          zones.length > 1
            ? t("monitor.thermal.zoneDetail", { n: zones.length })
            : hottest.name,
      });
    }

    const cpuPackage = readings.find(
      (r) => r.kind === "Cpu" && r.type === "Temperature" && /package/i.test(r.name),
    );
    const cpuCores = pick(readings, ["Cpu"], "Temperature").filter((r) =>
      /^cpu core #\d+$/i.test(r.name.trim()),
    );
    const cpuPrimary = cpuPackage ?? cpuCores.sort((a, b) => b.value - a.value)[0];
    if (cpuPrimary) {
      out.push({
        key: "cpu",
        labelKey: "monitor.thermal.cpu",
        primary: `${round1(cpuPrimary.value)} °C`,
        detail: cpuCores.length
          ? t("monitor.thermal.cpuCores", {
              n: cpuCores.length,
              max: round1(Math.max(...cpuCores.map((c) => c.value))),
            })
          : t("monitor.thermal.cpuPackage"),
      });
    }

    const boardTemps = pick(readings, ["Motherboard"], "Temperature");
    if (boardTemps.length) {
      out.push({
        key: "mainboard",
        labelKey: "monitor.thermal.mainboard",
        primary: `${round1(Math.max(...boardTemps.map((r) => r.value)))} °C`,
        detail: t("monitor.thermal.mainboardDetail", { n: boardTemps.length }),
      });
    }

    const gpuTemps = pick(readings, ["GpuAmd", "GpuNvidia", "GpuIntel"], "Temperature");
    const gpuFan = pick(readings, ["GpuAmd", "GpuNvidia", "GpuIntel"], "Fan");
    if (gpuTemps.length || gpuFan.length) {
      const core =
        gpuTemps.find((r) => /^gpu core$/i.test(r.name.trim())) ??
        gpuTemps.find((r) => /core/i.test(r.name)) ??
        gpuTemps[0];
      const fanPart = gpuFan.length ? ` · ${round1(gpuFan[0].value)} RPM` : "";
      out.push({
        key: "gpu",
        labelKey: "monitor.thermal.gpu",
        primary: core ? `${round1(core.value)} °C${fanPart}` : `${round1(gpuFan[0].value)} RPM`,
        detail: gpuFan.length ? t("monitor.thermal.gpuFan") : t("monitor.thermal.gpuTempOnly"),
      });
    }

    const disks = pick(readings, ["Storage"], "Temperature");
    if (disks.length) {
      out.push({
        key: "storage",
        labelKey: "monitor.thermal.storage",
        primary: `${range(disks.map((r) => r.value))} °C`,
        detail: t("monitor.thermal.storageDetail", { n: disks.length }),
      });
    }

    const boardFans = pick(readings, ["Motherboard"], "Fan");
    if (boardFans.length) {
      const spinning = boardFans.filter((r) => r.value >= 1);
      const stopped = boardFans.length - spinning.length;
      out.push({
        key: "fan",
        labelKey: "monitor.thermal.fan",
        // 停转的通道数是这台机器当下的事实，不是每个通道都给了转速；
        // 一台都没有转时也别显示 0 RPM 冒充「有读数」。
        primary: spinning.length
          ? `${range(spinning.map((r) => r.value))} RPM`
          : t("monitor.thermal.fanAllStopped"),
        detail: spinning.length
          ? t("monitor.thermal.fanDetail", { n: spinning.length, off: stopped })
          : t("monitor.thermal.fanDetailOff", { n: stopped }),
      });
    }

    return out;
  }, [snap, t]);

  const source = snap?.source ?? "";
  const reason = snap?.reason ?? "";
  const reasonKey = reason.split(":")[0];
  // 服务（source=service）与老 sidecar（source=sidecar）都是全量读数；只有 ACPI 热区是残的。
  const hasFull = source === "sidecar" || source === "service";
  const reasonText = useMemo(() => {
    if (failed) return t("monitor.thermal.reasonCommand", { detail: failed });
    if (!reason) return "";
    switch (reasonKey) {
      case "acpi_only":
        return "";
      case "no_thermal_zone":
        return t("monitor.thermal.reasonNoZone");
      case "elevation_declined":
        return t("monitor.thermal.reasonDeclined");
      case "sidecar_missing":
        return t("monitor.thermal.reasonMissing");
      case "sidecar_timeout":
        return t("monitor.thermal.reasonTimeout");
      case "no_sensor_visible":
        return t("monitor.thermal.reasonNoSensor");
      case "not_elevated":
        return t("monitor.thermal.reasonNotElevated");
      case "acpi_failed":
        return t("monitor.thermal.reasonAcpiFailed");
      default:
        return t("monitor.thermal.reasonOther");
    }
  }, [failed, reason, reasonKey, t]);

  const collected = useMemo(() => {
    if (!snap?.collected_at) return "";
    if (snap.collected_at.startsWith("unix:")) {
      const secs = Number(snap.collected_at.slice(5));
      if (!Number.isFinite(secs) || secs <= 0) return "";
      return new Date(secs * 1000).toLocaleTimeString([], {
        hour: "2-digit",
        minute: "2-digit",
      });
    }
    const d = new Date(snap.collected_at);
    return Number.isNaN(d.getTime())
      ? snap.collected_at
      : d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  }, [snap?.collected_at]);

  return (
    <div className="card" data-thermal-card="1" data-thermal-source={source || "none"}>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2.5">
          <div className="tile tile-amber tile-sm">
            <Thermometer className="h-4 w-4" />
          </div>
          <span className="text-callout font-medium text-primary">{t("monitor.thermal.title")}</span>
          {source ? (
            <span
              className={`badge ${hasFull ? "text-success" : "text-tertiary"}`}
              data-thermal-badge={source}
            >
              {hasFull ? t("monitor.thermal.sourceFull") : t("monitor.thermal.sourceAcpi")}
            </span>
          ) : null}
        </div>
        <div className="flex items-center gap-3">
          {collected ? (
            <span className="text-caption text-tertiary" data-thermal-time={collected}>
              {t("monitor.thermal.collectedAt", { time: collected })}
            </span>
          ) : null}
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            disabled={busy}
            onClick={() => void load(false)}
            data-thermal-refresh="1"
          >
            {busy ? t("monitor.thermal.reading") : t("monitor.thermal.refresh")}
          </button>
        </div>
      </div>

      {groups.length > 0 ? (
        <div className="mt-3 grid grid-cols-2 gap-x-6 gap-y-3 md:grid-cols-3">
          {groups.map((g) => (
            <div key={g.key} className="min-w-0" data-thermal-group={g.key}>
              <div className="text-caption text-tertiary">{t(g.labelKey)}</div>
              <div className="truncate text-headline text-primary" title={g.primary}>
                {g.primary}
              </div>
              <div className="truncate text-caption text-tertiary" title={g.detail}>
                {g.detail}
              </div>
            </div>
          ))}
        </div>
      ) : (
        <div className="mt-3 text-footnote text-secondary" data-thermal-empty="1">
          {busy ? t("monitor.thermal.reading") : t("monitor.thermal.noReading")}
        </div>
      )}

      {/* 只拿到 ACPI 时，说清为什么只有一条，以及去哪把服务装上——不再摆会弹 UAC 的按钮。 */}
      {!hasFull ? (
        <div className="mt-3 rounded-lg bg-inset px-3 py-2">
          <div className="text-caption text-secondary" data-thermal-hint="1">
            {reasonText || t("monitor.thermal.acpiOnly")}
          </div>
          <div className="mt-1 text-caption text-tertiary" data-thermal-service-hint="1">
            {t("monitor.thermal.serviceHint")}
          </div>
        </div>
      ) : reasonText ? (
        <div className="mt-3 text-caption text-warning" data-thermal-hint="1">
          {reasonText}
        </div>
      ) : null}
    </div>
  );
}
