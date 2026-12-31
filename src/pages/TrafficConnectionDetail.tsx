import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  Check,
  ChevronDown,
  Copy,
  Download,
  ExternalLink,
  Globe,
  Loader2,
  Monitor,
  RefreshCw,
  Star,
  TriangleAlert,
  X,
} from "lucide-react";
import { DetailHeader } from "@/components/DetailHeader";
import { groupOfView } from "@/lib/toolsCatalog";
import {
  formatBytes,
  trafficConnectionDetail,
  trafficExportReport,
  trafficFavoritesSet,
  trafficPickDirectory,
  trafficPing,
  trafficSettingsGet,
  writeClipboardText,
  type TrafficConnection,
  type TrafficConnectionDetail as TrafficConnectionDetailData,
  type TrafficFavorites,
  type TrafficReportResult,
  type TrafficSnapshot,
} from "@/bridge/tauri";
import type { DataUnit } from "@/pages/TrafficOverview";

type Props = {
  snapshot: TrafficSnapshot;
  connectionId: string;
  dataUnit: DataUnit;
  onBack: () => void;
};

type ExportFormat = "csv" | "json" | "html";
type PingState = {
  status: "idle" | "loading" | "ok" | "err";
  rttMs?: number;
  error?: string;
};
type DbStatus = {
  country: boolean;
  asn: boolean;
  blacklist: boolean;
} | null;

const BYTE_UNITS = ["B", "KB", "MB", "GB", "TB"];
const BIT_UNITS = ["bit", "Kbit", "Mbit", "Gbit", "Tbit"];
const EMPTY_FAVORITES: TrafficFavorites = { hosts: [], services: [], programs: [] };

function errorText(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === "string") return e;
  return String(e);
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function stamp(d = new Date()): string {
  return `${d.getFullYear()}${pad2(d.getMonth() + 1)}${pad2(d.getDate())}-${pad2(d.getHours())}${pad2(d.getMinutes())}${pad2(d.getSeconds())}`;
}

function fmtTime(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "—";
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
}

function joinPath(dir: string, name: string): string {
  const trimmed = dir.replace(/[\\/]+$/, "");
  const sep = trimmed.includes("\\") ? "\\" : "/";
  return `${trimmed}${sep}${name}`;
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

function serviceValid(service: string): boolean {
  return !!service && service !== "-";
}

function hasPorts(c: TrafficConnection): boolean {
  return c.localPort > 0 || c.remotePort > 0;
}

function joinHost(ip: string, port: number): string {
  if (!ip) return "—";
  const host = ip.includes(":") && !ip.startsWith("[") ? `[${ip}]` : ip;
  return port > 0 ? `${host}:${port}` : host;
}

function isIpv4(ip: string): boolean {
  const parts = ip.split(".");
  if (parts.length !== 4) return false;
  return parts.every((p) => /^\d{1,3}$/.test(p) && Number(p) <= 255);
}

function isUnicastIpv4(ip: string): boolean {
  if (!isIpv4(ip)) return false;
  const first = Number(ip.split(".")[0]);
  if (first === 0 || first >= 224) return false;
  return ip !== "255.255.255.255";
}

type AddressKind =
  | "loopback"
  | "private"
  | "linklocal"
  | "multicast"
  | "unspecified"
  | "ipv6"
  | "public"
  | "unknown";

function addressKind(ip: string): AddressKind {
  if (!ip) return "unknown";
  if (isIpv4(ip)) {
    const parts = ip.split(".").map(Number);
    const [a, b] = parts;
    if (ip === "0.0.0.0") return "unspecified";
    if (a === 127) return "loopback";
    if (a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168)) return "private";
    if (a === 169 && b === 254) return "linklocal";
    if (a >= 224 && a <= 239) return "multicast";
    if (a === 255) return "unspecified";
    return "public";
  }
  if (ip.includes(":")) {
    const lower = ip.toLowerCase();
    if (lower === "::1") return "loopback";
    if (lower === "::") return "unspecified";
    if (lower.startsWith("fe80:")) return "linklocal";
    if (lower.startsWith("ff")) return "multicast";
    return "ipv6";
  }
  return "unknown";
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

function hasHostFavorite(favorites: TrafficFavorites, host: string): boolean {
  return favorites.hosts.some((x) => x.toLowerCase() === host.toLowerCase());
}

function programTone(program: string): string {
  const tones = ["blue", "green", "amber", "cyan"];
  let h = 0;
  for (let i = 0; i < program.length; i += 1) h = (h * 31 + program.charCodeAt(i)) >>> 0;
  return tones[h % tones.length];
}

async function copyText(text: string): Promise<boolean> {
  try {
    await writeClipboardText(text);
    return true;
  } catch {
    // 桌面端命令不可用时回落到浏览器剪贴板 / 选区复制。
  }
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // 裁剪版 WebView 可能拒绝 Clipboard API，回落到选区复制。
  }
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}

export function TrafficConnectionDetail({
  snapshot,
  connectionId,
  dataUnit,
  onBack,
}: Props) {
  const { t } = useTranslation();
  const isFile = snapshot.source === "file";
  const programSupported = !!snapshot.programSupported;

  const [detail, setDetail] = useState<TrafficConnectionDetailData | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [favorites, setFavorites] = useState<TrafficFavorites>(EMPTY_FAVORITES);
  const [favLoaded, setFavLoaded] = useState(false);
  const [favSaving, setFavSaving] = useState(false);
  const [favError, setFavError] = useState<string | null>(null);
  const [dbStatus, setDbStatus] = useState<DbStatus>(null);

  const [pingState, setPingState] = useState<PingState>({ status: "idle" });
  const [copied, setCopied] = useState<"local" | "remote" | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  const [exportOpen, setExportOpen] = useState(false);
  const [exporting, setExporting] = useState<ExportFormat | null>(null);
  const [exportReceipt, setExportReceipt] = useState<TrafficReportResult | null>(null);
  const [exportError, setExportError] = useState<string | null>(null);
  const exportRef = useRef<HTMLDivElement>(null);
  const [showRaw, setShowRaw] = useState(false);

  const loadedIdRef = useRef<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setFavLoaded(false);
    setFavError(null);
    trafficSettingsGet()
      .then((view) => {
        if (cancelled) return;
        setFavorites(normalizeFavorites(view?.favorites));
        setDbStatus({
          country: !!view?.countryStatus?.loaded,
          asn: !!view?.asnStatus?.loaded,
          blacklist: !!view?.blacklistStatus?.loaded,
        });
        setFavLoaded(true);
      })
      .catch((e) => {
        if (cancelled) return;
        setFavError(t("traffic.inFavLoadFailed", { error: errorText(e) }));
      });
    return () => {
      cancelled = true;
    };
  }, [t]);

  const favReady = favLoaded && !favError;

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
    };
  }, []);

  useEffect(() => {
    const isNew = loadedIdRef.current !== connectionId;
    if (isNew) {
      loadedIdRef.current = connectionId;
      setDetail(null);
      setLoading(true);
      setLoadError(null);
      setPingState({ status: "idle" });
      setShowRaw(false);
      setCopied(null);
      setExportReceipt(null);
      setExportError(null);
      setExportOpen(false);
      setExporting(null);
    }
    let cancelled = false;
    trafficConnectionDetail(connectionId)
      .then((next) => {
        if (cancelled) return;
        setDetail(next);
        setLoading(false);
        setLoadError(null);
      })
      .catch((e) => {
        if (cancelled) return;
        setLoading(false);
        setLoadError(errorText(e));
      });
    return () => {
      cancelled = true;
    };
  }, [connectionId, snapshot.elapsedMs]);

  useEffect(() => {
    if (!exportOpen) return;
    const onDown = (e: MouseEvent) => {
      if (!exportRef.current?.contains(e.target as Node)) setExportOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [exportOpen]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (exportOpen) {
        setExportOpen(false);
        return;
      }
      onBack();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [exportOpen, onBack]);

  const initial = snapshot.connections.find((c) => c.id === connectionId) ?? null;
  const c: TrafficConnection | null = detail ?? initial;

  const toggleFavorite = async () => {
    if (!favReady || !c || !c.remoteIp || favSaving) return;
    const prev = favorites;
    const exists = hasHostFavorite(prev, c.remoteIp);
    const nextHosts = exists
      ? prev.hosts.filter((x) => x.toLowerCase() !== c.remoteIp.toLowerCase())
      : [...prev.hosts, c.remoteIp];
    const next: TrafficFavorites = { ...prev, hosts: nextHosts };
    setFavorites(next);
    setFavSaving(true);
    setFavError(null);
    try {
      const saved = await trafficFavoritesSet(next);
      setFavorites(normalizeFavorites(saved));
    } catch (e) {
      setFavorites(prev);
      setFavError(t("traffic.inFavSaveFailed", { error: errorText(e) }));
    } finally {
      setFavSaving(false);
    }
  };

  const handleCopy = async (which: "local" | "remote", text: string) => {
    if (!text) return;
    const ok = await copyText(text);
    if (!ok) return;
    setCopied(which);
    if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
    copyTimerRef.current = window.setTimeout(() => setCopied(null), 1600);
  };

  const canPing = !isFile && !!c && isUnicastIpv4(c.remoteIp);

  const runPing = async () => {
    if (!c || !canPing || pingState.status === "loading") return;
    setPingState({ status: "loading" });
    try {
      const res = await trafficPing(c.remoteIp, 1000);
      setPingState({ status: "ok", rttMs: res.rttMs });
    } catch (e) {
      setPingState({ status: "err", error: errorText(e) });
    }
  };

  const handleExport = async (fmt: ExportFormat) => {
    setExportOpen(false);
    if (!detail || exporting) return;
    setExporting(fmt);
    setExportError(null);
    setExportReceipt(null);
    try {
      const dir = await trafficPickDirectory();
      if (!dir) return;
      const path = joinPath(dir, `dockio-connection-${stamp()}.${fmt}`);
      const result = await trafficExportReport(fmt, path, [detail.id]);
      setExportReceipt(result);
    } catch (e) {
      setExportError(t("traffic.inExportFailed", { error: errorText(e) }));
    } finally {
      setExporting(null);
    }
  };

  const chart = useMemo(() => {
    const hist = (detail?.history ?? []).slice(-60);
    if (hist.length === 0) return null;
    const lastT = hist[hist.length - 1].tMs;
    const inVals = hist.map((p) =>
      dataUnit === "packets" ? p.inPps ?? 0 : dataUnit === "bytes" ? p.inBps / 8 : p.inBps
    );
    const outVals = hist.map((p) =>
      dataUnit === "packets" ? p.outPps ?? 0 : dataUnit === "bytes" ? p.outBps / 8 : p.outBps
    );
    const xs = hist.map((p) => Math.max(0, Math.min(1, 1 - (lastT - p.tMs) / 60000)));
    const yMax = niceCeil(Math.max(0, ...inVals, ...outVals));
    const W = 1000;
    const H = 180;
    const yOf = (v: number) => H - (Math.max(0, Math.min(yMax, v)) / yMax) * H;
    const toLine = (vals: number[]) =>
      vals
        .map((v, i) => `${i === 0 ? "M" : "L"}${(xs[i] * W).toFixed(1)} ${yOf(v).toFixed(1)}`)
        .join(" ");
    const toArea = (vals: number[]) => {
      if (vals.length < 2) return "";
      const xFirst = (xs[0] * W).toFixed(1);
      const xLast = (xs[xs.length - 1] * W).toFixed(1);
      return `${toLine(vals)} L${xLast} ${H} L${xFirst} ${H} Z`;
    };
    return {
      lineIn: toLine(inVals),
      lineOut: toLine(outVals),
      areaIn: toArea(inVals),
      areaOut: toArea(outVals),
      single: hist.length === 1,
      cx: xs[0] * W,
      cyIn: yOf(inVals[0]),
      cyOut: yOf(outVals[0]),
    };
  }, [detail?.history, dataUnit]);

  const rawParams = detail
    ? {
        id: detail.id,
        direction: detail.direction,
        protocol: detail.protocol,
        service: detail.service,
        localIp: detail.localIp,
        localPort: detail.localPort,
        remoteIp: detail.remoteIp,
        remotePort: detail.remotePort,
        program: detail.program,
        programPath: detail.programPath,
        pid: detail.pid,
        bytesIn: detail.bytesIn,
        bytesOut: detail.bytesOut,
        packets: detail.packets,
        rateBps: detail.rateBps,
        ratePps: detail.ratePps,
        avgBps: detail.avgBps,
        firstSeenMs: detail.firstSeenMs,
        lastSeenMs: detail.lastSeenMs,
        messages: detail.messages,
        countryCode: detail.countryCode,
        countryName: detail.countryName,
        asn: detail.asn,
        asnOrg: detail.asnOrg,
        blacklisted: detail.blacklisted,
        peakInBps: detail.peakInBps,
        peakOutBps: detail.peakOutBps,
        historyPoints: detail.history.length,
      }
    : null;

  const headerSubtitle = c
    ? [
        programSupported && c.program && c.program !== "?" && c.program !== "-" ? c.program : "",
        joinHost(c.remoteIp, c.remotePort),
        serviceValid(c.service) ? c.service : "",
        c.protocol,
      ]
        .filter(Boolean)
        .join(" · ")
    : "";

  const fav = c ? hasHostFavorite(favorites, c.remoteIp) : false;
  const noteVisible = !!(favError || exportReceipt || exportError || (loadError && detail));

  const headerActions = (
    <div className="tm-detail-head-actions">
      <button
        type="button"
        className={`btn btn-secondary btn-sm tm-detail-fav-btn${fav ? " on" : ""}`}
        disabled={!favReady || favSaving || !detail || !c?.remoteIp}
        aria-pressed={fav}
        title={fav ? t("traffic.inFavRemove", { ip: c?.remoteIp ?? "" }) : t("traffic.inFavAdd", { ip: c?.remoteIp ?? "" })}
        onClick={() => void toggleFavorite()}
      >
        <Star className="h-3.5 w-3.5" aria-hidden />
        {fav ? t("traffic.dtFavOn") : t("traffic.dtFavOff")}
        <span className="tm-enh">{t("traffic.ovEnh")}</span>
      </button>
      <div className="tm-export-wrap tm-detail-export-wrap" ref={exportRef}>
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          disabled={!detail || !!exporting}
          aria-haspopup="menu"
          aria-expanded={exportOpen}
          title={t("traffic.dtExport")}
          onClick={() => setExportOpen((v) => !v)}
        >
          {exporting ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
          ) : (
            <Download className="h-3.5 w-3.5" />
          )}
          {exporting ? t("traffic.inExporting") : t("traffic.dtExport")}
          <ChevronDown className="h-3 w-3" />
        </button>
        {exportOpen && (
          <div className="tm-export-menu" role="menu">
            <div className="tm-export-head">{t("traffic.dtExportHead")}</div>
            {(["csv", "json", "html"] as ExportFormat[]).map((fmt) => (
              <button
                key={fmt}
                type="button"
                role="menuitem"
                className="tm-export-item"
                onClick={() => void handleExport(fmt)}
              >
                {fmt.toUpperCase()}
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );

  const renderEndpoint = (
    which: "local" | "remote",
    roleLabel: string,
    badge: ReactNode,
    ip: string,
    port: number,
    meta: ReactNode
  ) => (
    <section className="card tm-endpoint">
      <div className="tm-ep-head">
        <span className="tm-ep-role">{roleLabel}</span>
        {badge}
      </div>
      <div className="tm-ep-addr">
        <span className="tm-ep-flag" aria-hidden>
          <Globe />
        </span>
        <span className="tm-mono tm-ep-addr-text" title={joinHost(ip, port)}>
          {joinHost(ip, port)}
        </span>
        <button
          type="button"
          className={`tm-ep-copy${copied === which ? " on" : ""}`}
          disabled={!ip}
          title={copied === which ? t("traffic.dtCopied") : t("traffic.dtCopyIp")}
          aria-label={copied === which ? t("traffic.dtCopied") : t("traffic.dtCopyIp")}
          onClick={() => void handleCopy(which, ip)}
        >
          {copied === which ? <Check aria-hidden /> : <Copy aria-hidden />}
        </button>
      </div>
      <div className="tm-ep-meta">{meta}</div>
    </section>
  );

  return (
    <>
      <DetailHeader
        title={t("traffic.dtTitle")}
        subtitle={headerSubtitle}
        group={groupOfView("traffic")}
        onBack={onBack}
        backLabel={t("traffic.dtBackList")}
        action={headerActions}
      />

      {(favError || loadError || exportReceipt || exportError) && (
        <div className="tm-alerts">
          {favError && (
            <div className="tm-ov-favwarn" role="alert">
              <TriangleAlert aria-hidden />
              <span>{favError}</span>
            </div>
          )}
          {loadError && detail && (
            <div className="tm-conn-note err" role="alert">
              <TriangleAlert aria-hidden />
              <span className="tm-conn-note-text">
                {t("traffic.dtRefreshFailed", { error: loadError })}
              </span>
            </div>
          )}
          {exportReceipt && (
            <div className="tm-conn-note ok" role="status">
              <Check aria-hidden />
              <span className="tm-conn-note-text">
                {t("traffic.inExportDone", {
                  rows: exportReceipt.rows,
                  size: formatBytes(exportReceipt.bytes),
                  path: exportReceipt.path,
                })}
              </span>
              <button
                type="button"
                className="tm-iconbtn"
                aria-label={t("traffic.dismiss")}
                title={t("traffic.dismiss")}
                onClick={() => setExportReceipt(null)}
              >
                <X aria-hidden />
              </button>
            </div>
          )}
          {exportError && (
            <div className="tm-conn-note err" role="alert">
              <TriangleAlert aria-hidden />
              <span className="tm-conn-note-text">{exportError}</span>
              <button
                type="button"
                className="tm-iconbtn"
                aria-label={t("traffic.dismiss")}
                title={t("traffic.dismiss")}
                onClick={() => setExportError(null)}
              >
                <X aria-hidden />
              </button>
            </div>
          )}
        </div>
      )}

      {loading && !detail ? (
        <div className="tm-detail-loading">
          <Loader2 className="h-5 w-5 animate-spin" />
          <span>{t("traffic.dtLoading")}</span>
        </div>
      ) : loadError && !detail ? (
        <div className="card tm-detail-error" role="alert">
          <div className="tm-empty-ic">
            <TriangleAlert aria-hidden />
          </div>
          <div className="tm-empty-title">{t("traffic.dtUnavailableTitle")}</div>
          <div className="tm-empty-text">{loadError}</div>
          <button type="button" className="btn btn-secondary btn-sm" onClick={onBack}>
            {t("traffic.dtBackList")}
          </button>
        </div>
      ) : !c ? (
        <div className="tm-detail-loading">
          <span>{t("traffic.dtUnavailableTitle")}</span>
        </div>
      ) : (
        <div className="tm-ov tm-detail">
          <div className={`tm-detail-layout${noteVisible ? " with-note" : ""}`}>
            <div className="tm-detail-col">
              {renderEndpoint(
                "local",
                t("traffic.dtSourceRole"),
                <span className="badge tm-detail-badge blue">
                  <Monitor aria-hidden />
                  {t("traffic.dtLocalBadge")}
                </span>,
                c.localIp,
                c.localPort,
                <>
                  <div className="tm-ep-line">
                    <span className="k">{t("traffic.dtAddrKind")}</span>
                    <span className="v">
                      {t(`traffic.dtKind_${addressKind(c.localIp)}`)} · {t("traffic.dtLocalIf")}
                    </span>
                  </div>
                  {c.pid > 0 && (
                    <div className="tm-ep-line">
                      <span className="k">PID</span>
                      <span className="v tm-mono">{c.pid}</span>
                    </div>
                  )}
                </>
              )}
              {renderEndpoint(
                "remote",
                t("traffic.dtDestRole"),
                <span className="badge tm-detail-badge">
                  <Globe aria-hidden />
                  {t("traffic.dtRemoteBadge")}
                </span>,
                c.remoteIp,
                c.remotePort,
                <>
                  <div className="tm-ep-line">
                    <span className="k">ASN</span>
                    <span className="v">
                      {c.asn > 0
                        ? `${c.asnOrg || "—"} · AS${c.asn}`
                        : t("traffic.dtNoGeo")}
                    </span>
                  </div>
                  <div className="tm-ep-line">
                    <span className="k">{t("traffic.dtCountry")}</span>
                    <span className="v">
                      {c.countryName || c.countryCode
                        ? `${c.countryName || c.countryCode}${c.countryCode && c.countryName && c.countryCode !== c.countryName ? ` (${c.countryCode})` : ""}`
                        : t("traffic.dtNoGeo")}
                    </span>
                  </div>
                </>
              )}

              <section className="card tm-detail-msg-card">
                <div className="tm-card-head">
                  <div className="min-w-0">
                    <div className="tm-card-title">{t("traffic.dtMsgTitle")}</div>
                    <div className="tm-card-sub">{t("traffic.dtMsgSub")}</div>
                  </div>
                </div>
                {c.messages.length > 0 ? (
                  <div className="tm-msg-list">
                    {c.messages.map((m) => (
                      <span key={m} className="tm-msg-chip">
                        {m}
                      </span>
                    ))}
                  </div>
                ) : (
                  <div className="tm-detail-muted">{t("traffic.dtMsgEmpty")}</div>
                )}
                <div className="tm-detail-hint">{t("traffic.dtMsgHint")}</div>
              </section>
            </div>

            <div className="tm-detail-col">
              <section className="card tm-detail-facts-card">
                <div className="tm-card-head">
                  <div className="min-w-0">
                    <div className="tm-card-title">{t("traffic.dtInfoTitle")}</div>
                    <div className="tm-card-sub">{t("traffic.dtInfoSub")}</div>
                  </div>
                  <span
                    className={`badge tm-detail-badge${
                      isFile ? " neutral" : snapshot.paused ? " amber" : " green"
                    }`}
                  >
                    <span className="tm-detail-dot" aria-hidden />
                    {isFile
                      ? t("traffic.dtStatusOffline")
                      : snapshot.paused
                        ? t("traffic.dtStatusPaused")
                        : snapshot.running
                          ? t("traffic.dtStatusActive")
                          : t("traffic.dtStatusDone")}
                  </span>
                </div>
                <div className="tm-facts-grid">
                  <div className="tm-kv">
                    <div className="k">{t("traffic.dtFactProtocol")}</div>
                    <div className="v">{c.protocol || "—"}</div>
                  </div>
                  {hasPorts(c) && (
                    <div className="tm-kv">
                      <div className="k">{t("traffic.dtFactService")}</div>
                      <div className="v">
                        {serviceValid(c.service) ? c.service : "—"}
                        <small>
                          {t("traffic.dtFactServiceSub", {
                            port: c.remotePort > 0 ? c.remotePort : c.localPort,
                          })}
                        </small>
                      </div>
                    </div>
                  )}
                  <div className="tm-kv">
                    <div className="k">{t("traffic.dtFirstSeen")}</div>
                    <div className="v tm-mono tm-kv-time">{fmtTime(c.firstSeenMs)}</div>
                  </div>
                  <div className="tm-kv">
                    <div className="k">{t("traffic.dtLastSeen")}</div>
                    <div className="v tm-mono tm-kv-time">{fmtTime(c.lastSeenMs)}</div>
                  </div>
                  <div className="tm-kv">
                    <div className="k">
                      {t("traffic.dtTxLabel", {
                        dir: c.direction === "out" ? t("traffic.dtOutgoing") : t("traffic.dtIncoming"),
                      })}
                    </div>
                    <div className="v">
                      {dataUnit === "packets"
                        ? fmtPackets(c.packets, false, t)
                        : fmtValue(
                            dataUnit === "bytes"
                              ? (c.direction === "out" ? c.bytesOut : c.bytesIn)
                              : (c.direction === "out" ? c.bytesOut : c.bytesIn) * 8,
                            dataUnit,
                            false,
                            t
                          )}
                      <small>
                        {dataUnit === "packets"
                          ? t("traffic.dtTxSubPackets")
                          : t("traffic.dtTxSubBytes", {
                              unit:
                                dataUnit === "bytes"
                                  ? t("traffic.ovUnitBytes")
                                  : t("traffic.ovUnitBits"),
                            })}
                      </small>
                    </div>
                  </div>
                  <div className="tm-kv">
                    <div className="k">{t("traffic.dtDirection")}</div>
                    <div className="v">
                      {c.direction === "out" ? t("traffic.dtOutgoing") : t("traffic.dtIncoming")}
                    </div>
                  </div>

                  {programSupported && hasPorts(c) && c.program !== "-" && (
                    <div className="tm-kv wide">
                      <div className="k">{t("traffic.dtFactProgram")}</div>
                      <div className="tm-prog-box">
                        <span className={`tm-prog-ic ${programTone(c.program || "?")}`}>
                          {(c.program && c.program !== "?" ? c.program[0] : "?").toUpperCase()}
                        </span>
                        <div className="tm-pb-main">
                          <div className="tm-pb-name">
                            {c.program && c.program !== "?" ? c.program : t("traffic.inUnknownProgram")}
                            <span
                              className={`badge tm-detail-badge${
                                c.program && c.program !== "?" ? " green" : " neutral"
                              }`}
                            >
                              {c.program && c.program !== "?" ? t("traffic.dtProgKnown") : t("traffic.dtProgUnknown")}
                            </span>
                          </div>
                          <div className="tm-pb-path tm-mono" title={c.programPath}>
                            {c.pid > 0 && c.programPath
                              ? `PID ${c.pid} · ${c.programPath}`
                              : c.programPath || t("traffic.dtNoPath")}
                          </div>
                        </div>
                      </div>
                    </div>
                  )}

                  {canPing && (
                    <div className="tm-kv wide">
                      <div className="k">{t("traffic.dtLatencyLabel")}</div>
                      <div className="tm-latency-box" data-ping-state={pingState.status}>
                        <div className="tm-latency-val">
                          {pingState.status === "ok" ? (
                            <>
                              <b className="tm-detail-ping-val">{pingState.rttMs}</b>
                              <span>{t("traffic.dtPingResult")}</span>
                            </>
                          ) : pingState.status === "loading" ? (
                            <span>{t("traffic.dtPinging")}</span>
                          ) : pingState.status === "err" ? (
                            <span className="tm-latency-err">{pingState.error}</span>
                          ) : (
                            <span>{t("traffic.dtPingIdle")}</span>
                          )}
                        </div>
                        <button
                          type="button"
                          className="btn btn-secondary btn-sm tm-detail-ping-btn"
                          disabled={pingState.status === "loading"}
                          onClick={() => void runPing()}
                        >
                          {pingState.status === "loading" ? (
                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                          ) : (
                            <RefreshCw className="h-3.5 w-3.5" />
                          )}
                          {pingState.status === "ok" || pingState.status === "err"
                            ? t("traffic.dtPingAgain")
                            : t("traffic.dtPing")}
                        </button>
                      </div>
                    </div>
                  )}
                </div>
              </section>

              <section className="card tm-detail-trend-card">
                <div className="tm-card-head">
                  <div className="min-w-0">
                    <div className="tm-card-title">
                      {t("traffic.dtTrendTitle")}
                      <span className="tm-enh">{t("traffic.ovEnh")}</span>
                    </div>
                    <div className="tm-card-sub">{t("traffic.dtTrendSub")}</div>
                  </div>
                  <div className="tm-detail-legend">
                    <span>
                      <i style={{ background: "var(--tm-in)" }} />
                      {t("traffic.dtLegendIn")}
                    </span>
                    <span>
                      <i style={{ background: "var(--tm-out)" }} />
                      {t("traffic.dtLegendOut")}
                    </span>
                  </div>
                </div>
                <div className="tm-detail-chart">
                  {chart ? (
                    <svg
                      viewBox="0 0 1000 180"
                      preserveAspectRatio="none"
                      role="img"
                      aria-label={t("traffic.dtTrendTitle")}
                    >
                      <defs>
                        <linearGradient id="tmDetailFillIn" x1="0" y1="0" x2="0" y2="1">
                          <stop offset="0%" style={{ stopColor: "var(--tm-in)", stopOpacity: 0.3 }} />
                          <stop offset="100%" style={{ stopColor: "var(--tm-in)", stopOpacity: 0 }} />
                        </linearGradient>
                        <linearGradient id="tmDetailFillOut" x1="0" y1="0" x2="0" y2="1">
                          <stop offset="0%" style={{ stopColor: "var(--tm-out)", stopOpacity: 0.24 }} />
                          <stop offset="100%" style={{ stopColor: "var(--tm-out)", stopOpacity: 0 }} />
                        </linearGradient>
                      </defs>
                      {chart.areaIn && <path d={chart.areaIn} fill="url(#tmDetailFillIn)" />}
                      {chart.areaOut && <path d={chart.areaOut} fill="url(#tmDetailFillOut)" />}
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
                      {chart.single && (
                        <>
                          <circle cx={chart.cx} cy={chart.cyIn} r={4} fill="var(--tm-in)" />
                          <circle cx={chart.cx} cy={chart.cyOut} r={4} fill="var(--tm-out)" />
                        </>
                      )}
                    </svg>
                  ) : (
                    <div className="tm-detail-chart-empty">
                      {loading ? (
                        <Loader2 className="h-4 w-4 animate-spin" />
                      ) : (
                        <span>{isFile ? t("traffic.dtTrendOffline") : t("traffic.dtTrendEmpty")}</span>
                      )}
                    </div>
                  )}
                </div>
                <div className="tm-detail-chart-x">
                  {[60, 45, 30, 15, 0].map((n, i) => (
                    <span key={n}>
                      {i === 4 ? t("traffic.ovChartNow") : t("traffic.ovSecAgo", { n })}
                    </span>
                  ))}
                </div>
              </section>
            </div>

            <div className="tm-detail-col">
              <section className="card tm-detail-stats-card">
                <div className="tm-card-head">
                  <div className="min-w-0">
                    <div className="tm-card-title">
                      {t("traffic.dtStatsTitle")}
                      <span className="tm-enh">{t("traffic.ovEnh")}</span>
                    </div>
                    <div className="tm-card-sub">{t("traffic.dtStatsSub")}</div>
                  </div>
                  <span className="badge tm-detail-badge">{c.protocol || "—"}</span>
                </div>
                <div className="tm-metrics-grid">
                  <div className="tm-metric-box">
                    <div className="l">{t("traffic.dtMetricIn")}</div>
                    <div className="v">
                      {dataUnit === "packets"
                        ? "—"
                        : fmtValue(dataUnit === "bytes" ? c.bytesIn : c.bytesIn * 8, dataUnit, false, t)}
                    </div>
                  </div>
                  <div className="tm-metric-box">
                    <div className="l">{t("traffic.dtMetricOut")}</div>
                    <div className="v">
                      {dataUnit === "packets"
                        ? "—"
                        : fmtValue(dataUnit === "bytes" ? c.bytesOut : c.bytesOut * 8, dataUnit, false, t)}
                    </div>
                  </div>
                  <div className="tm-metric-box">
                    <div className="l">{t("traffic.dtMetricPackets")}</div>
                    <div className="v">{Math.round(c.packets).toLocaleString()}</div>
                  </div>
                  <div className="tm-metric-box">
                    <div className="l">{t("traffic.dtMetricAvg")}</div>
                    <div className="v">
                      {dataUnit === "packets"
                        ? (() => {
                            const sec = Math.max(1, (c.lastSeenMs - c.firstSeenMs) / 1000);
                            return fmtPackets(c.packets / sec, true, t);
                          })()
                        : fmtMass(
                            dataUnit === "bytes" ? c.avgBps / 8 : c.avgBps,
                            dataUnit,
                            true,
                            t
                          )}
                    </div>
                  </div>
                </div>
                {(() => {
                  const total = c.bytesIn + c.bytesOut;
                  const inPct = total > 0 ? (c.bytesIn / total) * 100 : 0;
                  const outPct = total > 0 ? (c.bytesOut / total) * 100 : 0;
                  return (
                    <>
                      <div className="tm-split-bar" aria-hidden>
                        <i style={{ width: `${inPct}%`, background: "var(--tm-in)" }} />
                        <i style={{ width: `${outPct}%`, background: "var(--tm-out)" }} />
                      </div>
                      <div className="tm-split-legend">
                        <span>{t("traffic.dtSplitIn", { pct: fmtShare(inPct) })}</span>
                        <span>{t("traffic.dtSplitOut", { pct: fmtShare(outPct) })}</span>
                      </div>
                    </>
                  );
                })()}
              </section>

              <section className="card tm-detail-risk-card">
                <div className="tm-card-head">
                  <div className="min-w-0">
                    <div className="tm-card-title">
                      {t("traffic.dtRiskTitle")}
                      <span className="tm-enh">{t("traffic.ovEnh")}</span>
                    </div>
                    <div className="tm-card-sub">{t("traffic.dtRiskSub")}</div>
                  </div>
                  <span className={`badge tm-detail-badge ${c.blacklisted ? " red" : " green"}`}>
                    <span className="tm-detail-dot" aria-hidden />
                    {c.blacklisted ? t("traffic.dtBlacklisted") : t("traffic.dtNotBlacklisted")}
                  </span>
                </div>
                <div className="tm-kv-list">
                  <div className="tm-kv-line">
                    <span className="k">{t("traffic.dtAddrKind")}</span>
                    <span className="v">{t(`traffic.dtKind_${addressKind(c.remoteIp)}`)}</span>
                  </div>
                  <div className="tm-kv-line">
                    <span className="k">{t("traffic.dtAsnLine")}</span>
                    <span className="v">
                      {c.asn > 0
                        ? `AS${c.asn}${c.asnOrg ? ` · ${c.asnOrg}` : ""}`
                        : t("traffic.dtNoGeo")}
                    </span>
                  </div>
                  <div className="tm-kv-line">
                    <span className="k">{t("traffic.dtBlacklistLine")}</span>
                    <span className={`v ${c.blacklisted ? " danger" : " ok"}`}>
                      {c.blacklisted ? t("traffic.dtHit") : t("traffic.dtMiss")}
                    </span>
                  </div>
                  <div className="tm-kv-line">
                    <span className="k">{t("traffic.dtSourceLine")}</span>
                    <span className="v">
                      {isFile ? t("traffic.dtSourceFile") : t("traffic.dtSourceLive")}
                    </span>
                  </div>
                  <div className="tm-kv-line">
                    <span className="k">{t("traffic.dtGeoDbLine")}</span>
                    <span className="v">
                      {dbStatus === null
                        ? t("traffic.dtGeoUnknown")
                        : dbStatus.country || dbStatus.asn
                          ? t("traffic.dtGeoLoaded")
                          : t("traffic.dtGeoNotLoaded")}
                    </span>
                  </div>
                </div>
                <div className="tm-detail-hint">{t("traffic.dtRiskHint")}</div>
                <div className="tm-detail-actions">
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm tm-detail-raw-btn"
                    aria-expanded={showRaw}
                    onClick={() => setShowRaw((v) => !v)}
                  >
                    <ExternalLink className="h-3.5 w-3.5" />
                    {showRaw ? t("traffic.dtRawHide") : t("traffic.dtRawShow")}
                  </button>
                </div>
                {showRaw && rawParams && (
                  <pre className="tm-detail-raw-pre">{JSON.stringify(rawParams, null, 2)}</pre>
                )}
              </section>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
