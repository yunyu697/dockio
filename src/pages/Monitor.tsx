import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Activity } from "lucide-react";
import {
  CartesianGrid,
  Legend,
  Line,
  LineChart,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import { PageHeader } from "@/components/PageHeader";
import { ThermalCard } from "@/components/ThermalCard";
import { FanCurveCard } from "@/components/FanCurveCard";
import { FanControlCard } from "@/components/FanControlCard";
import {
  formatBytes,
  getMetricHistory,
  querySystemMetrics,
  type MetricSample,
} from "@/bridge/tauri";

interface TrendPoint {
  time: string;
  recycle_bin: number | null;
  search_index: number | null;
  thumbnail_cache: number | null;
}

interface CpuMemPoint {
  time: string;
  cpu: number | null;
  mem: number | null;
}

/// Samples retained for the CPU / memory trend; captured locally at a higher
/// cadence than the 300s background poll, since these are live performance dials.
const MAX_CPU_MEM_POINTS = 60;
const CPU_MEM_POLL_SECS = 5;

// Series colors come from tokens so the light theme gets its own values.
// Hard-coded hex here would ignore the theme switch entirely.
const SERIES = [
  { key: "recycle_bin", color: "var(--color-accent)", labelKey: "dashboard.recycleBin" },
  { key: "search_index", color: "var(--color-violet)", labelKey: "dashboard.searchIndex" },
  { key: "thumbnail_cache", color: "var(--color-success)", labelKey: "dashboard.thumbnailCache" },
] as const;

const CPU_MEM_SERIES = [
  { key: "cpu", color: "var(--color-warning)", labelKey: "dashboard.cpu" },
  { key: "mem", color: "var(--color-success)", labelKey: "dashboard.memory" },
] as const;

const orNull = (v: number) => (v < 0 ? null : v);

function toPoint(sample: MetricSample): TrendPoint {
  const time = new Date(sample.timestamp * 1000).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });
  return {
    time,
    recycle_bin: orNull(sample.recycle_bin),
    search_index: orNull(sample.search_index),
    thumbnail_cache: orNull(sample.thumbnail_cache),
  };
}

function toCpuMemPoint(sample: MetricSample): CpuMemPoint {
  // Second-level precision: these samples arrive every 5s, so minute-only
  // labels would stack every point onto the same tick.
  const time = new Date(sample.timestamp * 1000).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
  return {
    time,
    cpu: orNull(sample.cpu_percent),
    mem: orNull(sample.mem_percent),
  };
}

export function Monitor() {
  const { t } = useTranslation();
  const [points, setPoints] = useState<TrendPoint[]>([]);
  const [cpuMem, setCpuMem] = useState<CpuMemPoint[]>([]);
  // Seed the CPU/memory chart from persisted history once, then let the 5s
  // local sampler own it. Re-seeding on every refresh would erase those samples.
  const seededRef = useRef(false);

  const refresh = useCallback(async () => {
    try {
      const history = await getMetricHistory();
      setPoints(history.map(toPoint));
      if (!seededRef.current) {
        setCpuMem(history.slice(-MAX_CPU_MEM_POINTS).map(toCpuMemPoint));
        seededRef.current = true;
      }
    } catch {
      // Keep whatever is already on screen; an empty read is not proof of zero.
    }
  }, []);

  useEffect(() => {
    void refresh();
    const id = setInterval(() => void refresh(), 30_000);
    return () => clearInterval(id);
  }, [refresh]);

  useEffect(() => {
    let cancelled = false;

    const sample = async () => {
      try {
        const m = await querySystemMetrics();
        if (cancelled) return;
        const memPct =
          m.mem_total_bytes > 0
            ? Math.round(
                ((m.mem_total_bytes - m.mem_available_bytes) / m.mem_total_bytes) * 100,
              )
            : null;
        const point: CpuMemPoint = {
          time: new Date().toLocaleTimeString([], {
            hour: "2-digit",
            minute: "2-digit",
            second: "2-digit",
          }),
          cpu: m.cpu_percent >= 0 ? Math.round(m.cpu_percent) : null,
          mem: memPct,
        };
        setCpuMem((prev) => {
          const next = [...prev, point];
          return next.length > MAX_CPU_MEM_POINTS
            ? next.slice(next.length - MAX_CPU_MEM_POINTS)
            : next;
        });
      } catch {
        // A missed sample must not break the chart; wait for the next poll.
      }
    };

    void sample();
    const id = setInterval(() => void sample(), CPU_MEM_POLL_SECS * 1000);
    return () => {
      cancelled = true;
      clearInterval(id);
    };
  }, []);

  // 有数据时两张图各占一半高度、把页面撑满；没数据时卡只到内容需要，
  // 一个 240px 高的空框比一句「暂无数据」更让人以为哪里坏了。
  // 一空一有数据时，空的那行只给内容高、有的那行吃掉剩下的高度——空态卡不再
  // 撑高，图也不被顶出一条假缝。
  const hasTrend = points.length > 0 || cpuMem.length > 0;
  const rowTemplate =
    points.length === 0 && cpuMem.length > 0
      ? "auto minmax(0, 1fr)"
      : cpuMem.length === 0 && points.length > 0
        ? "minmax(0, 1fr) auto"
        : undefined;

  return (
    <div className="page">
      <PageHeader title={t("monitor.title")} subtitle={t("monitor.subtitle")} />

      <div
        className={`grid grid-cols-1 gap-4 ${hasTrend ? "page-fill" : ""}`}
        style={rowTemplate ? { gridTemplateRows: rowTemplate } : undefined}
      >
        <div
          className={`card ${
            points.length > 0 ? "flex min-h-[220px] flex-col" : "self-start"
          }`}
        >
          <div className="mb-3 flex items-center justify-between gap-3">
            <span className="text-headline text-primary">{t("monitor.diskTrend")}</span>
            <span
              className="shrink-0 text-caption text-tertiary"
              data-last-sample={points.length}
            >
              {points.length > 0
                ? t("monitor.sampledAt", { time: points[points.length - 1].time })
                : t("monitor.neverSampled")}
            </span>
          </div>
          {points.length === 0 ? (
            <div className="empty-panel" data-empty-panel="1">
              <span className="text-body text-tertiary">{t("monitor.noData")}</span>
              <span className="text-caption text-tertiary">{t("monitor.noDataHint")}</span>
            </div>
          ) : (
            <div className="min-h-0 flex-1">
              <ResponsiveContainer width="100%" height="100%">
              <LineChart data={points} margin={{ top: 8, right: 16, bottom: 8, left: 8 }}>
                <CartesianGrid strokeDasharray="3 3" stroke="var(--color-border)" />
                <XAxis dataKey="time" tick={{ fontSize: 11 }} stroke="var(--color-text-secondary)" />
                <YAxis
                  tickFormatter={(v) => formatBytes(Number(v))}
                  tick={{ fontSize: 11 }}
                  stroke="var(--color-text-secondary)"
                  width={72}
                />
                <Tooltip
                  formatter={(value) => [formatBytes(Number(value)), ""]}
                  contentStyle={{
                    background: "var(--color-surface)",
                    border: "1px solid var(--color-border)",
                    borderRadius: 10,
                    fontSize: 12,
                  }}
                />
                <Legend wrapperStyle={{ fontSize: 12 }} />
                {SERIES.map(({ key, color, labelKey }) => (
                  <Line
                    key={key}
                    type="monotone"
                    dataKey={key}
                    name={t(labelKey)}
                    stroke={color}
                    strokeWidth={2}
                    dot={false}
                    connectNulls
                  />
                ))}
              </LineChart>
              </ResponsiveContainer>
            </div>
          )}
        </div>

        <div
          className={`card ${
            cpuMem.length > 0 ? "flex min-h-[220px] flex-col" : "self-start"
          }`}
        >
          <div className="mb-3 flex items-center justify-between gap-3">
            <span className="text-headline text-primary">{t("monitor.cpuMemTrend")}</span>
            <span className="shrink-0 text-caption text-tertiary" data-cpu-sample={cpuMem.length}>
              {cpuMem.length > 0
                ? t("monitor.sampledAt", { time: cpuMem[cpuMem.length - 1].time })
                : t("monitor.neverSampled")}
            </span>
          </div>
          {cpuMem.length === 0 ? (
            <div className="empty-panel" data-empty-panel="1">
              <span className="text-body text-tertiary">{t("monitor.noData")}</span>
              <span className="text-caption text-tertiary">{t("monitor.noDataHint")}</span>
            </div>
          ) : (
            <div className="min-h-0 flex-1">
              <ResponsiveContainer width="100%" height="100%">
              <LineChart data={cpuMem} margin={{ top: 8, right: 16, bottom: 8, left: 8 }}>
                <CartesianGrid strokeDasharray="3 3" stroke="var(--color-border)" />
                <XAxis
                  dataKey="time"
                  tick={{ fontSize: 11 }}
                  stroke="var(--color-text-secondary)"
                  interval="preserveStartEnd"
                  minTickGap={28}
                />
                <YAxis
                  domain={[0, 100]}
                  tickFormatter={(v) => `${v}%`}
                  tick={{ fontSize: 11 }}
                  stroke="var(--color-text-secondary)"
                  width={56}
                />
                <Tooltip
                  formatter={(value) => [`${value}%`, ""]}
                  contentStyle={{
                    background: "var(--color-surface)",
                    border: "1px solid var(--color-border)",
                    borderRadius: 10,
                    fontSize: 12,
                  }}
                />
                <Legend wrapperStyle={{ fontSize: 12 }} />
                {CPU_MEM_SERIES.map(({ key, color, labelKey }) => (
                  <Line
                    key={key}
                    type="monotone"
                    dataKey={key}
                    name={t(labelKey)}
                    stroke={color}
                    strokeWidth={2}
                    dot={false}
                    connectNulls
                  />
                ))}
              </LineChart>
              </ResponsiveContainer>
            </div>
          )}
        </div>
      </div>

      {/* 温度与风扇：图之后、口径卡之前——先看曲线，再看这台机器热到什么程度。 */}
      <ThermalCard />

      {/* 风扇控制：紧接着温度卡——先看热到什么程度，再看能不能动手。 */}
      <FanControlCard />

      {/* 风扇曲线：手动控制之后给「按温度自己走」——曲线落在服务侧，关掉窗口也生效。 */}
      <FanCurveCard />

      {/* 没数据时页面下方原本是整片空：把「这一页在盯什么、多久采一次、留多久」
          落成一张卡，空态自己也说得清，不靠留白解释。 */}
      <div className="card">
        <div className="flex items-center gap-2.5">
          <div className="tile tile-blue tile-sm">
            <Activity className="h-4 w-4" />
          </div>
          <span className="text-callout font-medium text-primary">{t("monitor.cadenceTitle")}</span>
        </div>
        <div className="mt-3 grid grid-cols-2 gap-x-6 gap-y-2 text-footnote text-secondary">
          <div>{t("monitor.cadenceDisk")}</div>
          <div>{t("monitor.cadenceCpu")}</div>
          <div>{t("monitor.cadenceKeep")}</div>
          <div>{t("monitor.cadenceWhere")}</div>
        </div>
      </div>
    </div>
  );
}
