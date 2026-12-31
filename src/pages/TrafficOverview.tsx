import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  Activity,
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  Cable,
  Clock,
  Download,
  FileText,
  Filter,
  Globe,
  Loader2,
  Pause,
  Play,
  RefreshCw,
  ShieldCheck,
  Square,
  Star,
  Terminal,
  TriangleAlert,
  Undo2,
  Wifi,
} from "lucide-react";
import {
  formatBytes,
  trafficFavoritesSet,
  trafficSettingsGet,
  type TrafficFavorites,
  type TrafficRankRow,
  type TrafficSnapshot,
} from "@/bridge/tauri";

export type DataUnit = "bits" | "bytes" | "packets";
export type DataMode = "total" | "rate";

type Props = {
  snapshot: TrafficSnapshot;
  busy: "start" | "stop" | "pause" | null;
  dataUnit: DataUnit;
  dataMode: DataMode;
  onDataUnitChange: (unit: DataUnit) => void;
  onDataModeChange: (mode: DataMode) => void;
  onTogglePause: () => void;
  onStop: () => void;
};

type RankKind = "hosts" | "services" | "programs";
type SortState = "default" | "desc" | "asc";

const BYTE_UNITS = ["B", "KB", "MB", "GB", "TB"];
const BIT_UNITS = ["bit", "Kbit", "Mbit", "Gbit", "Tbit"];
const RANK_TONES = ["blue", "green", "amber", "cyan", "gray"] as const;
const EMPTY_FAVORITES: TrafficFavorites = { hosts: [], services: [], programs: [] };

function errorText(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === "string") return e;
  return String(e);
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function fmtElapsed(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return `${pad2(h)}:${pad2(m)}:${pad2(s)}`;
}

function baseName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

function trimNum(v: number, digits: number): string {
  let s = v.toFixed(digits);
  if (s.includes(".")) s = s.replace(/\.?0+$/, "");
  return s;
}

function massUnit(value: number, kind: "bytes" | "bits"): { n: number; label: string } {
  const step = kind === "bytes" ? 1024 : 1000;
  const labels = kind === "bytes" ? BYTE_UNITS : BIT_UNITS;
  let n = value;
  let i = 0;
  while (n >= step && i < labels.length - 1) {
    n /= step;
    i += 1;
  }
  return { n, label: labels[i] };
}

function fmtMass(value: number, kind: "bytes" | "bits", perSec: boolean, t: TFunction): string {
  const safe = Number.isFinite(value) && value > 0 ? value : 0;
  const suffix = perSec ? t("traffic.ovPerSecond") : "";
  if (safe === 0) return `0 ${kind === "bytes" ? "B" : "bit"}${suffix}`;
  const { n, label } = massUnit(safe, kind);
  const digits = label === (kind === "bytes" ? "B" : "bit") ? 0 : n >= 100 ? 0 : n >= 10 ? 1 : 2;
  return `${trimNum(n, digits)} ${label}${suffix}`;
}

function fmtPackets(value: number, perSec: boolean, t: TFunction): string {
  const n = Number.isFinite(value) && value > 0 ? Math.round(value) : 0;
  const suffix = perSec ? t("traffic.ovPerSecond") : "";
  return `${n.toLocaleString()} ${t("traffic.ovUnitPacketShort")}${suffix}`;
}

function fmtValue(value: number, unit: DataUnit, perSec: boolean, t: TFunction): string {
  if (unit === "packets") return fmtPackets(value, perSec, t);
  return fmtMass(value, unit, perSec, t);
}

function rateText(bitsPerSec: number, packetsPerSec: number, unit: DataUnit, t: TFunction): string {
  if (unit === "packets") return fmtPackets(packetsPerSec, true, t);
  return fmtMass(unit === "bytes" ? bitsPerSec / 8 : bitsPerSec, unit, true, t);
}

function rowMetric(
  row: TrafficRankRow,
  unit: DataUnit,
  mode: DataMode
): { value: number; share: number } {
  if (mode === "rate") {
    if (unit === "packets") return { value: row.ratePps, share: row.packetRateShare };
    if (unit === "bytes") return { value: row.rateBps / 8, share: row.rateShare };
    return { value: row.rateBps, share: row.rateShare };
  }
  if (unit === "packets") return { value: row.packets, share: row.packetShare };
  if (unit === "bytes") return { value: row.totalBytes, share: row.byteShare };
  return { value: row.totalBytes * 8, share: row.byteShare };
}

function fmtShare(pct: number): string {
  if (!Number.isFinite(pct) || pct <= 0) return "0%";
  if (pct >= 10) return `${Math.round(pct)}%`;
  return `${trimNum(pct, 1)}%`;
}

function niceCeil(v: number): number {
  if (!Number.isFinite(v) || v <= 0) return 1;
  const exp = Math.floor(Math.log10(v));
  const f = v / Math.pow(10, exp);
  const nf = f <= 1 ? 1 : f <= 2 ? 2 : f <= 3 ? 3 : f <= 5 ? 5 : f <= 8 ? 8 : 10;
  return nf * Math.pow(10, exp);
}

function hashTone(name: string): (typeof RANK_TONES)[number] {
  let h = 0;
  for (let i = 0; i < name.length; i += 1) h = (h * 31 + name.charCodeAt(i)) >>> 0;
  return RANK_TONES[h % RANK_TONES.length];
}

function isFavorite(favorites: TrafficFavorites, kind: RankKind, name: string): boolean {
  return favorites[kind].some((x) => x.toLowerCase() === name.toLowerCase());
}

function normalizeFavorites(raw: Partial<TrafficFavorites> | null | undefined): TrafficFavorites {
  return {
    hosts: Array.isArray(raw?.hosts) ? raw!.hosts.filter((x) => typeof x === "string") : [],
    services: Array.isArray(raw?.services)
      ? raw!.services.filter((x) => typeof x === "string")
      : [],
    programs: Array.isArray(raw?.programs)
      ? raw!.programs.filter((x) => typeof x === "string")
      : [],
  };
}

function captureIcon(snapshot: TrafficSnapshot) {
  if (snapshot.source === "file") return <FileText aria-hidden />;
  const lower = `${snapshot.adapterName} ${snapshot.adapterDesc}`.toLowerCase();
  if (/(loopback|回环)/.test(lower)) return <RefreshCw aria-hidden />;
  if (/(wi-?fi|wlan|wireless|无线)/.test(lower)) return <Wifi aria-hidden />;
  return <Cable aria-hidden />;
}

function serviceVisual(name: string): {
  tone: (typeof RANK_TONES)[number];
  icon: ReactNode;
} {
  const upper = name.toUpperCase();
  if (upper === "HTTPS" || upper === "TLS") {
    return { tone: "blue", icon: <ShieldCheck aria-hidden /> };
  }
  if (upper === "QUIC") return { tone: "green", icon: <Activity aria-hidden /> };
  if (upper === "DNS") return { tone: "amber", icon: <Globe aria-hidden /> };
  if (upper === "HTTP") return { tone: "cyan", icon: <Globe aria-hidden /> };
  if (upper === "SSH") return { tone: "gray", icon: <Terminal aria-hidden /> };
  return { tone: hashTone(name), icon: <Globe aria-hidden /> };
}

export function TrafficOverview({
  snapshot,
  busy,
  dataUnit,
  dataMode,
  onDataUnitChange,
  onDataModeChange,
  onTogglePause,
  onStop,
}: Props) {
  const { t } = useTranslation();
  const isFile = snapshot.source === "file";
  const live = !!snapshot.running;
  const paused = !!snapshot.paused;
  // 离线 PCAP 没有实时速率，数据表示固定按总计口径显示与排序。
  const mode: DataMode = isFile ? "total" : dataMode;

  const [favorites, setFavorites] = useState<TrafficFavorites>(EMPTY_FAVORITES);
  const [favLoaded, setFavLoaded] = useState(false);
  const [favError, setFavError] = useState<string | null>(null);
  const [favSaving, setFavSaving] = useState<string | null>(null);
  const [onlyFav, setOnlyFav] = useState<Record<RankKind, boolean>>({
    hosts: false,
    services: false,
    programs: false,
  });
  const [sortState, setSortState] = useState<Record<RankKind, SortState>>({
    hosts: "default",
    services: "default",
    programs: "default",
  });

  useEffect(() => {
    let cancelled = false;
    setFavLoaded(false);
    setFavError(null);
    trafficSettingsGet()
      .then((view) => {
        if (cancelled) return;
        setFavorites(normalizeFavorites(view?.favorites));
        setFavLoaded(true);
      })
      .catch((e) => {
        if (cancelled) return;
        setFavError(t("traffic.ovFavoriteLoadFailed", { error: errorText(e) }));
      });
    return () => {
      cancelled = true;
    };
  }, [t]);

  const favReady = favLoaded && !favError;

  const toggleFavorite = async (kind: RankKind, name: string) => {
    if (!favReady || favSaving) return;
    const prev = favorites;
    const exists = isFavorite(prev, kind, name);
    const nextList = exists
      ? prev[kind].filter((x) => x.toLowerCase() !== name.toLowerCase())
      : [...prev[kind], name];
    const next: TrafficFavorites = { ...prev, [kind]: nextList };
    setFavorites(next);
    setFavSaving(`${kind}:${name}`);
    setFavError(null);
    try {
      const saved = await trafficFavoritesSet(next);
      setFavorites(normalizeFavorites(saved));
    } catch (e) {
      setFavorites(prev);
      setFavError(t("traffic.ovFavoriteFailed", { error: errorText(e) }));
    } finally {
      setFavSaving(null);
    }
  };

  const favoriteTotal = favorites.hosts.length + favorites.services.length + favorites.programs.length;

  const hostGeo = useMemo(() => {
    const map = new Map<string, { countryCode: string; countryName: string; asnOrg: string }>();
    for (const c of snapshot.connections) {
      if (!map.has(c.remoteIp)) {
        map.set(c.remoteIp, {
          countryCode: c.countryCode || "",
          countryName: c.countryName || "",
          asnOrg: c.asnOrg || "",
        });
      }
    }
    return map;
  }, [snapshot.connections]);

  const serviceMeta = useMemo(() => {
    const map = new Map<string, { protocol: string; port: number }>();
    for (const c of snapshot.connections) {
      if (c.service && c.service !== "-" && !map.has(c.service)) {
        map.set(c.service, { protocol: c.protocol, port: c.remotePort });
      }
    }
    return map;
  }, [snapshot.connections]);

  const historyLast = snapshot.history.length
    ? snapshot.history[snapshot.history.length - 1]
    : null;
  const currentInPps = historyLast?.inPps ?? 0;
  const currentOutPps = historyLast?.outPps ?? 0;

  const rateIn = rateText(snapshot.currentInBps, currentInPps, dataUnit, t);
  const rateOut = rateText(snapshot.currentOutBps, currentOutPps, dataUnit, t);
  const rateTotal = rateText(
    snapshot.currentInBps + snapshot.currentOutBps,
    currentInPps + currentOutPps,
    dataUnit,
    t
  );

  const donut = useMemo(() => {
    const hasDrops = snapshot.droppedPackets > 0;
    const dropShare = hasDrops
      ? (snapshot.droppedPackets /
          Math.max(1, snapshot.totalPackets + snapshot.droppedPackets)) *
        100
      : 0;
    const remaining = 100 - dropShare;
    const inByteRatio =
      snapshot.totalBytes > 0
        ? snapshot.inboundBytes / snapshot.totalBytes
        : snapshot.totalPackets > 0
          ? snapshot.inboundPackets / snapshot.totalPackets
          : 0;
    const inSlice = Math.max(0, Math.min(remaining, remaining * inByteRatio));
    const outSlice = Math.max(0, remaining - inSlice);
    const hasTraffic = snapshot.totalBytes > 0 || snapshot.totalPackets > 0 || hasDrops;
    const stops: string[] = [];
    if (hasTraffic) {
      stops.push(`var(--tm-in) 0% ${inSlice}%`);
      stops.push(`var(--tm-out) ${inSlice}% ${inSlice + outSlice}%`);
      if (hasDrops) stops.push(`var(--tm-drop) ${inSlice + outSlice}% 100%`);
    }
    return {
      hasDrops,
      dropShare,
      inSlice,
      outSlice,
      ringBg: hasTraffic ? `conic-gradient(${stops.join(", ")})` : "var(--chart-track)",
      center: fmtValue(
        dataUnit === "packets" ? snapshot.totalPackets : dataUnit === "bytes" ? snapshot.totalBytes : snapshot.totalBytes * 8,
        dataUnit,
        false,
        t
      ),
      inValue: fmtValue(
        dataUnit === "packets" ? snapshot.inboundPackets : dataUnit === "bytes" ? snapshot.inboundBytes : snapshot.inboundBytes * 8,
        dataUnit,
        false,
        t
      ),
      outValue: fmtValue(
        dataUnit === "packets" ? snapshot.outboundPackets : dataUnit === "bytes" ? snapshot.outboundBytes : snapshot.outboundBytes * 8,
        dataUnit,
        false,
        t
      ),
    };
  }, [
    snapshot.totalBytes,
    snapshot.inboundBytes,
    snapshot.outboundBytes,
    snapshot.totalPackets,
    snapshot.inboundPackets,
    snapshot.outboundPackets,
    snapshot.droppedPackets,
    dataUnit,
    t,
  ]);

  const chart = useMemo(() => {
    if (isFile) return null;
    const hist = snapshot.history.slice(-60);
    if (hist.length === 0) return { empty: true as const };
    const endMs = Math.max(snapshot.elapsedMs, hist[hist.length - 1].tMs);
    const xs: number[] = [];
    const inVals: number[] = [];
    const outVals: number[] = [];
    let cumIn = 0;
    let cumOut = 0;
    let prevT = hist[0].tMs;
    for (let i = 0; i < hist.length; i += 1) {
      const p = hist[i];
      const dt = i === 0 ? 1 : Math.max(0.001, (p.tMs - prevT) / 1000);
      prevT = p.tMs;
      const inRate =
        dataUnit === "packets" ? p.inPps ?? 0 : dataUnit === "bytes" ? p.inBps / 8 : p.inBps;
      const outRate =
        dataUnit === "packets" ? p.outPps ?? 0 : dataUnit === "bytes" ? p.outBps / 8 : p.outBps;
      if (dataMode === "total") {
        cumIn += inRate * dt;
        cumOut += outRate * dt;
        inVals.push(cumIn);
        outVals.push(cumOut);
      } else {
        inVals.push(inRate);
        outVals.push(outRate);
      }
      xs.push(Math.max(0, Math.min(1, 1 - (endMs - p.tMs) / 60000)));
    }
    const maxVal = Math.max(0, ...inVals, ...outVals);
    const yMax = niceCeil(maxVal);
    const W = 1000;
    const H = 180;
    const toPath = (vals: number[]) =>
      vals
        .map((v, i) => {
          const x = (xs[i] * W).toFixed(1);
          const y = (H - (Math.max(0, Math.min(yMax, v)) / yMax) * H).toFixed(1);
          return `${i === 0 ? "M" : "L"}${x} ${y}`;
        })
        .join(" ");
    const toArea = (vals: number[]) => {
      if (vals.length < 2) return "";
      const line = toPath(vals);
      const xFirst = (xs[0] * W).toFixed(1);
      const xLast = (xs[xs.length - 1] * W).toFixed(1);
      return `${line} L${xLast} ${H} L${xFirst} ${H} Z`;
    };
    const summary =
      dataMode === "rate"
        ? t("traffic.ovChartPeak", { value: fmtValue(maxVal, dataUnit, true, t) })
        : t("traffic.ovChartWindowTotal", {
            value: fmtValue(inVals[inVals.length - 1] + outVals[outVals.length - 1], dataUnit, false, t),
          });
    return {
      empty: false as const,
      yMax,
      ticks: [yMax, (yMax * 2) / 3, yMax / 3, 0],
      lineIn: toPath(inVals),
      lineOut: toPath(outVals),
      areaIn: toArea(inVals),
      areaOut: toArea(outVals),
      summary,
      single: hist.length === 1,
    };
  }, [isFile, snapshot.history, snapshot.elapsedMs, dataUnit, dataMode, t]);

  const modeLabel = mode === "rate" ? t("traffic.ovModeRate") : t("traffic.ovModeTotal");

  const currentTitle = live
    ? isFile
      ? t("traffic.waitingFileTitle")
      : paused
        ? t("traffic.pausedTitle")
        : t("traffic.liveTitle")
    : t("traffic.fileDoneTitle");

  const renderRankCard = (kind: RankKind) => {
    const rawRows =
      kind === "hosts"
        ? snapshot.topHosts
        : kind === "services"
          ? snapshot.topServices
          : snapshot.topPrograms;
    const title =
      kind === "hosts"
        ? t("traffic.ovRankHost")
        : kind === "services"
          ? t("traffic.ovRankService")
          : t("traffic.ovRankProgram");
    const sub =
      kind === "hosts"
        ? `${t("traffic.ovRankHostSub")} · ${modeLabel}`
        : kind === "services"
          ? `${t("traffic.ovRankServiceSub")} · ${modeLabel}`
          : t("traffic.ovRankProgramSub");

    const enriched = rawRows.map((row) => ({ row, metric: rowMetric(row, dataUnit, mode) }));
    const dir = sortState[kind];
    const ordered =
      dir === "default"
        ? enriched
        : [...enriched].sort((a, b) =>
            dir === "asc" ? a.metric.value - b.metric.value : b.metric.value - a.metric.value
          );
    const visible = onlyFav[kind]
      ? ordered.filter((item) => isFavorite(favorites, kind, item.row.name))
      : ordered;
    const maxValue = visible.reduce((m, item) => Math.max(m, item.metric.value), 0);
    const sortIcon =
      dir === "desc" ? (
        <ArrowDown aria-hidden />
      ) : dir === "asc" ? (
        <ArrowUp aria-hidden />
      ) : (
        <ArrowUpDown aria-hidden />
      );
    const sortLabel =
      dir === "desc"
        ? t("traffic.ovSortDesc")
        : dir === "asc"
          ? t("traffic.ovSortAsc")
          : t("traffic.ovSortDefault");
    return (
      <section key={kind} className="card tm-rank-card" aria-label={title}>
        <div className="tm-card-head">
          <div className="min-w-0">
            <div className="tm-rank-title">
              <span>{title}</span>
              <span className="tm-rank-count">{visible.length}</span>
            </div>
            <div className="tm-rank-sub">{sub}</div>
          </div>
          <div className="tm-rank-actions">
            <button
              type="button"
              className={`tm-rank-chip${onlyFav[kind] ? " on" : ""}`}
              aria-pressed={onlyFav[kind]}
              title={t("traffic.ovOnlyFavorites")}
              onClick={() => setOnlyFav((prev) => ({ ...prev, [kind]: !prev[kind] }))}
            >
              <Star aria-hidden />
              {t("traffic.ovOnlyFavorites")}
            </button>
            <button
              type="button"
              className="tm-rank-sort"
              title={t("traffic.ovSortTitle", { state: sortLabel })}
              aria-label={t("traffic.ovSortTitle", { state: sortLabel })}
              onClick={() =>
                setSortState((prev) => ({
                  ...prev,
                  [kind]:
                    prev[kind] === "default" ? "desc" : prev[kind] === "desc" ? "asc" : "default",
                }))
              }
            >
              {sortIcon}
            </button>
          </div>
        </div>
        <div className="tm-rank-list">
          {visible.length === 0 ? (
            <div className="tm-rank-empty">
              <Star aria-hidden />
              <span>{onlyFav[kind] ? t("traffic.ovRankEmptyFav") : t("traffic.ovRankEmpty")}</span>
            </div>
          ) : (
            visible.map(({ row, metric }) => {
              const fav = isFavorite(favorites, kind, row.name);
              const favDisabled = !favReady || !!favSaving;
              const barWidth = maxValue > 0 ? Math.max(0, Math.min(100, (metric.value / maxValue) * 100)) : 0;
              let iconNode: ReactNode;
              let nameNode: ReactNode = row.name;
              let subNode: ReactNode = "";
              if (kind === "hosts") {
                const geo = hostGeo.get(row.name);
                const cc = (geo?.countryCode || "").toUpperCase();
                iconNode = (
                  <span
                    className="tm-flag-code"
                    title={cc ? geo?.countryName || cc : t("traffic.ovUnknownRegion")}
                    aria-label={t("traffic.ovFlagAria", { code: cc || "??" })}
                  >
                    {cc || "??"}
                  </span>
                );
                const parts = [geo?.countryName, geo?.asnOrg].filter((x): x is string => !!x);
                subNode = parts.length ? parts.join(" · ") : t("traffic.ovUnknownLocation");
              } else if (kind === "services") {
                const vis = serviceVisual(row.name);
                iconNode = (
                  <span className={`tm-rank-icon tm-tone-${vis.tone}`} aria-hidden>
                    {vis.icon}
                  </span>
                );
                const meta = serviceMeta.get(row.name);
                subNode = meta
                  ? t("traffic.ovServiceMeta", { proto: meta.protocol, port: meta.port })
                  : t("traffic.ovServiceByPort");
              } else {
                const unknown = !row.name || row.name === "?";
                if (unknown) {
                  nameNode = t("traffic.ovProgramUnknown");
                  subNode = t("traffic.ovProgramUnknownSub");
                  iconNode = (
                    <span className="tm-rank-icon tm-tone-gray" aria-hidden>
                      ?
                    </span>
                  );
                } else {
                  const first = row.name.trim().charAt(0).toUpperCase() || "?";
                  iconNode = (
                    <span className={`tm-rank-icon tm-tone-${hashTone(row.name)}`} aria-hidden>
                      {first}
                    </span>
                  );
                  subNode = t("traffic.ovProgramMeta", { n: row.connections });
                }
              }
              return (
                <div key={row.name} className="tm-rank-row">
                  <button
                    type="button"
                    className={`tm-rank-star${fav ? " on" : ""}`}
                    aria-pressed={fav}
                    aria-label={t("traffic.ovFavTitle", { name: row.name })}
                    title={favError ? favError : t("traffic.ovFavTitle", { name: row.name })}
                    disabled={favDisabled || !!favSaving}
                    onClick={() => void toggleFavorite(kind, row.name)}
                  >
                    <Star aria-hidden fill={fav ? "currentColor" : "none"} />
                  </button>
                  {iconNode}
                  <div className="tm-rank-main">
                    <div className="tm-rank-name" title={row.name}>
                      {nameNode}
                    </div>
                    <div className="tm-rank-subline" title={typeof subNode === "string" ? subNode : undefined}>
                      {subNode}
                    </div>
                    <div className="tm-rank-barline">
                      <div className="tm-mini-bar" aria-hidden>
                        <i style={{ width: `${barWidth}%` }} />
                      </div>
                    </div>
                  </div>
                  <div className="tm-rank-val">
                    {fmtValue(metric.value, dataUnit, mode === "rate", t)}
                    <span className="tm-rank-share">{fmtShare(metric.share)}</span>
                  </div>
                </div>
              );
            })
          )}
        </div>
        <div className="tm-rank-foot">
          <span>{t("traffic.ovRankFooter")}</span>
          <span>{t("traffic.ovRankShown", { n: visible.length })}</span>
        </div>
      </section>
    );
  };

  const elapsedText = fmtElapsed(snapshot.elapsedMs);
  const fileName = snapshot.filePath ? baseName(snapshot.filePath) : "";
  const localIp = snapshot.localAddresses[0] || "";

  return (
    <div className="tm-ov">
      <div className="tm-ov-bar">
        <div className="tm-ov-status">
          <span
            className={`tm-rundot${live ? " live" : " done"}${paused ? " paused" : ""}`}
            aria-hidden
          />
          <span className="tm-ov-status-text">{currentTitle}</span>
          {!live && isFile && (
            <span className="tm-ov-note-inline">{t("traffic.fileDoneHint")}</span>
          )}
        </div>
        <div className="tm-ov-actions">
          {live && !isFile && (
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={onTogglePause}
              disabled={busy === "pause"}
            >
              {busy === "pause" ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : paused ? (
                <Play className="h-3.5 w-3.5" />
              ) : (
                <Pause className="h-3.5 w-3.5" />
              )}
              {paused ? t("traffic.resume") : t("traffic.pause")}
            </button>
          )}
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={onStop}
            disabled={busy === "stop"}
          >
            {busy === "stop" ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : live ? (
              <Square className="h-3.5 w-3.5" />
            ) : (
              <Undo2 className="h-3.5 w-3.5" />
            )}
            {live ? t("traffic.stop") : t("traffic.backToSetup")}
          </button>
        </div>
      </div>

      {favError && (
        <div className="tm-ov-favwarn" role="alert">
          <TriangleAlert aria-hidden />
          <span>{favError}</span>
        </div>
      )}

      <div className="tm-capture-strip" title={isFile ? fileName : snapshot.adapterDesc}>
        <span className="tm-cs-main">
          {captureIcon(snapshot)}
          <span className="tm-cs-label">
            {isFile
              ? `${t("traffic.ovCaptureFile")} · ${fileName || "—"}`
              : `${t("traffic.ovCaptureLive")} · ${snapshot.adapterName || snapshot.device || "—"}${
                  snapshot.adapterDesc ? ` — ${snapshot.adapterDesc}` : ""
                }`}
          </span>
          {isFile ? (
            snapshot.fileSize > 0 ? (
              <span className="tm-cs-ip tm-mono">{formatBytes(snapshot.fileSize)}</span>
            ) : null
          ) : localIp ? (
            <span className="tm-cs-ip tm-mono">{localIp}</span>
          ) : null}
        </span>
        <span className="tm-cs-div" aria-hidden />
        <span className="tm-cs-item" title={snapshot.bpf || undefined}>
          <Filter aria-hidden />
          <span className="tm-cs-item-text">
            {snapshot.bpf ? t("traffic.bpfActive", { expr: snapshot.bpf }) : t("traffic.bpfNone")}
          </span>
        </span>
        {isFile ? (
          <span className="tm-cs-item">
            <Cable aria-hidden />
            <span className="tm-cs-item-text">
              {t("traffic.ovFootLink", { type: snapshot.linkType || "—" })}
            </span>
          </span>
        ) : (
          <span className="tm-cs-item" title={snapshot.pcapPath || undefined}>
            <Download aria-hidden />
            <span className="tm-cs-item-text">
              {snapshot.pcapPath
                ? t("traffic.pcapOn", { name: baseName(snapshot.pcapPath) })
                : t("traffic.pcapOff")}
            </span>
          </span>
        )}
        <span className="tm-cs-item">
          <Clock aria-hidden />
          <span className="tm-cs-item-text">
            {isFile
              ? t("traffic.ovElapsedFile", { time: elapsedText })
              : t("traffic.ovElapsed", { time: elapsedText })}
          </span>
        </span>
        <span className="tm-cs-spacer" aria-hidden />
        <span className="tm-cs-enh">
          <span className="tm-enh">{t("traffic.ovEnh")}</span>
          <span className="tm-cs-item-text">{t("traffic.ovCsEnhHint")}</span>
        </span>
      </div>

      <div className={`tm-ov-stats${isFile ? " is-three" : ""}`}>
        {!isFile && (
          <div className="card tm-ov-stat" title={t("traffic.ovStatRateHint")}>
            <div className="tm-ov-stat-label">{t("traffic.ovStatRate")}</div>
            <div className="tm-ov-stat-value">{rateTotal}</div>
            <div className="tm-ov-stat-sub">
              {t("traffic.ovStatFlowSub", { in: rateIn, out: rateOut })}
            </div>
          </div>
        )}
        <div className="card tm-ov-stat" title={t("traffic.ovStatFlowHint")}>
          <div className="tm-ov-stat-label">{t("traffic.ovStatFlow")}</div>
          <div className="tm-ov-stat-value">
            {fmtValue(
              dataUnit === "packets"
                ? snapshot.totalPackets
                : dataUnit === "bytes"
                  ? snapshot.totalBytes
                  : snapshot.totalBytes * 8,
              dataUnit,
              false,
              t
            )}
          </div>
          <div className="tm-ov-stat-sub">
            {t("traffic.ovStatFlowSub", {
              in: donut.inValue,
              out: donut.outValue,
            })}
          </div>
        </div>
        <div className="card tm-ov-stat" title={t("traffic.ovStatPacketsHint")}>
          <div className="tm-ov-stat-label">{t("traffic.ovStatPackets")}</div>
          <div className="tm-ov-stat-value">{snapshot.totalPackets.toLocaleString()}</div>
          <div className="tm-ov-stat-sub">
            {t("traffic.ovStatPacketsSub", { n: snapshot.droppedPackets.toLocaleString() })}
          </div>
        </div>
        {!isFile && (
          <div className="card tm-ov-stat" title={t("traffic.ovStatConnHint")}>
            <div className="tm-ov-stat-label">
              {t("traffic.ovStatConn")}
              <span className="tm-enh">{t("traffic.ovEnh")}</span>
            </div>
            <div className="tm-ov-stat-value">{snapshot.connections.length.toLocaleString()}</div>
            <div className="tm-ov-stat-sub">
              {t("traffic.ovStatConnSub", { n: favoriteTotal.toLocaleString() })}
            </div>
          </div>
        )}
      </div>

      <section className="card tm-ov-chart" aria-label={t("traffic.ovChartTitle")}>
        <div className="tm-card-head">
          <div className="min-w-0">
            <div className="tm-card-title">{t("traffic.ovChartTitle")}</div>
            <div className="tm-card-sub">{t("traffic.ovChartSub")}</div>
          </div>
          <div className="tm-ov-toggles">
            <div className="tm-seg" role="group" aria-label={t("traffic.ovUnitAria")}>
              {(["bits", "bytes", "packets"] as DataUnit[]).map((u) => (
                <button
                  key={u}
                  type="button"
                  className={`tm-seg-item${dataUnit === u ? " on" : ""}`}
                  aria-pressed={dataUnit === u}
                  onClick={() => onDataUnitChange(u)}
                >
                  {u === "bits"
                    ? t("traffic.ovUnitBits")
                    : u === "bytes"
                      ? t("traffic.ovUnitBytes")
                      : t("traffic.ovUnitPackets")}
                </button>
              ))}
            </div>
            <div className="tm-seg" role="group" aria-label={t("traffic.ovModeAria")}>
              {(isFile ? (["total"] as DataMode[]) : (["total", "rate"] as DataMode[])).map((m) => (
                <button
                  key={m}
                  type="button"
                  className={`tm-seg-item${mode === m ? " on" : ""}`}
                  aria-pressed={mode === m}
                  onClick={() => onDataModeChange(m)}
                >
                  {m === "total" ? t("traffic.ovModeTotal") : t("traffic.ovModeRate")}
                </button>
              ))}
            </div>
          </div>
        </div>

        <div className="tm-ov-chart-body">
          <div className="tm-donut-panel" title={t("traffic.ovDonutHint")}>
            <div className="tm-donut-ring" style={{ background: donut.ringBg }}>
              <div className="tm-donut-center">
                <b title={donut.center}>{donut.center}</b>
                <span>{t("traffic.ovDonutTotal")}</span>
              </div>
            </div>
            <div className="tm-donut-legend">
              <div className="tm-dl-row">
                <div className="tm-dl-top">
                  <i style={{ background: "var(--tm-in)" }} />
                  {t("traffic.ovDonutIn")}
                </div>
                <div className="tm-dl-val">
                  {donut.inValue}
                  <small>{fmtShare(donut.inSlice)}</small>
                </div>
              </div>
              <div className="tm-dl-row">
                <div className="tm-dl-top">
                  <i style={{ background: "var(--tm-out)" }} />
                  {t("traffic.ovDonutOut")}
                </div>
                <div className="tm-dl-val">
                  {donut.outValue}
                  <small>{fmtShare(donut.outSlice)}</small>
                </div>
              </div>
              {donut.hasDrops && (
                <div className="tm-dl-row">
                  <div className="tm-dl-top">
                    <i style={{ background: "var(--tm-drop)" }} />
                    {t("traffic.ovDonutDrop")}
                  </div>
                  <div className="tm-dl-val">
                    {t("traffic.ovDropValue", { n: snapshot.droppedPackets.toLocaleString() })}
                    <small>{fmtShare(donut.dropShare)}</small>
                  </div>
                </div>
              )}
            </div>
          </div>

          {isFile ? (
            <div className="tm-chart-wrap">
              <div className="tm-chart-offline">
                <div className="tm-chart-offline-row">
                  <FileText aria-hidden />
                  <b>{t("traffic.ovOfflineTitle")}</b>
                </div>
                <span>{t("traffic.ovOfflineText")}</span>
              </div>
            </div>
          ) : (
            <div className="tm-chart-wrap">
              <div className="tm-chart-legend">
                <span>
                  <i style={{ background: "var(--tm-in)" }} />
                  {dataMode === "rate" ? t("traffic.ovChartInRate") : t("traffic.ovChartInTotal")}
                </span>
                <span>
                  <i style={{ background: "var(--tm-out)" }} />
                  {dataMode === "rate" ? t("traffic.ovChartOutRate") : t("traffic.ovChartOutTotal")}
                </span>
                {chart && !chart.empty && <span className="tm-chart-peak">{chart.summary}</span>}
              </div>
              {chart && !chart.empty ? (
                <>
                  <div className="tm-chart-body">
                    <div className="tm-chart-y">
                      {chart.ticks.map((tick, i) => (
                        <span key={i}>{fmtValue(tick, dataUnit, dataMode === "rate", t)}</span>
                      ))}
                    </div>
                    <div className="tm-chart-plot">
                      <div className="tm-chart-grid" aria-hidden>
                        {[0, 1, 2, 3].map((i) => (
                          <i key={i} style={{ top: `${i * 33.333}%` }} />
                        ))}
                      </div>
                      <svg
                        viewBox="0 0 1000 180"
                        preserveAspectRatio="none"
                        role="img"
                        aria-label={t("traffic.ovChartTitle")}
                      >
                        <defs>
                          <linearGradient id="tmOvFillIn" x1="0" y1="0" x2="0" y2="1">
                            <stop offset="0%" style={{ stopColor: "var(--tm-in)", stopOpacity: 0.3 }} />
                            <stop offset="100%" style={{ stopColor: "var(--tm-in)", stopOpacity: 0 }} />
                          </linearGradient>
                          <linearGradient id="tmOvFillOut" x1="0" y1="0" x2="0" y2="1">
                            <stop offset="0%" style={{ stopColor: "var(--tm-out)", stopOpacity: 0.24 }} />
                            <stop offset="100%" style={{ stopColor: "var(--tm-out)", stopOpacity: 0 }} />
                          </linearGradient>
                        </defs>
                        {chart.areaIn && <path d={chart.areaIn} fill="url(#tmOvFillIn)" />}
                        {chart.areaOut && <path d={chart.areaOut} fill="url(#tmOvFillOut)" />}
                        <path
                          d={chart.lineIn}
                          fill="none"
                          stroke="var(--tm-in)"
                          strokeWidth={2}
                          vectorEffect="non-scaling-stroke"
                          strokeLinejoin="round"
                          strokeLinecap="round"
                        />
                        <path
                          d={chart.lineOut}
                          fill="none"
                          stroke="var(--tm-out)"
                          strokeWidth={1.7}
                          vectorEffect="non-scaling-stroke"
                          strokeLinejoin="round"
                          strokeLinecap="round"
                        />
                      </svg>
                    </div>
                  </div>
                  <div className="tm-chart-x">
                    {[60, 45, 30, 15, 0].map((n, i) => (
                      <span key={n}>
                        {i === 4 ? t("traffic.ovChartNow") : t("traffic.ovSecAgo", { n })}
                      </span>
                    ))}
                  </div>
                </>
              ) : (
                <div className="tm-chart-empty">
                  <Loader2 className="h-4 w-4 animate-spin" />
                  <span>{t("traffic.ovChartEmpty")}</span>
                </div>
              )}
            </div>
          )}
        </div>

        <div className="tm-chart-foot">
          <span>
            <Cable aria-hidden />
            {t("traffic.ovFootLink", { type: snapshot.linkType || "—" })}
          </span>
          <span title={snapshot.bpf || undefined}>
            <Filter aria-hidden />
            {snapshot.bpf ? t("traffic.bpfActive", { expr: snapshot.bpf }) : t("traffic.bpfNone")}
          </span>
          <span title={isFile ? fileName : snapshot.pcapPath || undefined}>
            {isFile ? (
              <>
                <FileText aria-hidden />
                {fileName || "—"}
              </>
            ) : (
              <>
                <Download aria-hidden />
                {snapshot.pcapPath
                  ? t("traffic.pcapOn", { name: baseName(snapshot.pcapPath) })
                  : t("traffic.pcapOff")}
              </>
            )}
          </span>
          <span className="tm-chart-foot-end">{t("traffic.ovChartFootLocal")}</span>
        </div>
      </section>

      <div
        className={`tm-rank-grid${snapshot.programSupported ? "" : " is-two"}`}
      >
        {renderRankCard("hosts")}
        {renderRankCard("services")}
        {snapshot.programSupported && renderRankCard("programs")}
      </div>
    </div>
  );
}
