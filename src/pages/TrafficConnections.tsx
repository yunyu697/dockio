import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Download,
  Filter,
  FilterX,
  Loader2,
  ShieldAlert,
  Star,
  TriangleAlert,
  X,
} from "lucide-react";
import {
  formatBytes,
  trafficExportReport,
  trafficFavoritesSet,
  trafficPickDirectory,
  trafficSettingsGet,
  type TrafficConnection,
  type TrafficFavorites,
  type TrafficReportResult,
  type TrafficSnapshot,
} from "@/bridge/tauri";
import type { DataMode, DataUnit } from "@/pages/TrafficOverview";

type Props = {
  snapshot: TrafficSnapshot;
  dataUnit: DataUnit;
  dataMode: DataMode;
  onSelect?: (connectionId: string) => void;
  initialService?: string;
};

type SortDir = "default" | "desc" | "asc";
type ColKey = "localIp" | "localPort" | "remoteIp" | "remotePort" | "protocol" | "service" | "program";
type ExportFormat = "csv" | "json" | "html";

const PAGE_SIZE = 30;
const BYTE_UNITS = ["B", "KB", "MB", "GB", "TB"];
const BIT_UNITS = ["bit", "Kbit", "Mbit", "Gbit", "Tbit"];
const EMPTY_FAVORITES: TrafficFavorites = { hosts: [], services: [], programs: [] };
const EMPTY_COL_FILTERS: Record<ColKey, string> = {
  localIp: "",
  localPort: "",
  remoteIp: "",
  remotePort: "",
  protocol: "",
  service: "",
  program: "",
};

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

function connMetric(c: TrafficConnection, unit: DataUnit, mode: DataMode): number {
  if (mode === "rate") {
    if (unit === "packets") return c.ratePps;
    if (unit === "bytes") return c.rateBps / 8;
    return c.rateBps;
  }
  if (unit === "packets") return c.packets;
  const total = c.bytesIn + c.bytesOut;
  return unit === "bytes" ? total : total * 8;
}

function fmtByteSplit(bytes: number, unit: "bits" | "bytes", t: TFunction): string {
  return fmtValue(unit === "bytes" ? bytes : bytes * 8, unit, false, t);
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

function matchText(value: string | number, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return String(value).toLowerCase().includes(q);
}

function countryKey(c: TrafficConnection): string {
  return c.countryCode || c.countryName || "";
}

function asnKey(c: TrafficConnection): string {
  return c.asn > 0 ? String(c.asn) : "";
}

function programKey(c: TrafficConnection): string {
  return c.program && c.program !== "-" ? c.program : "";
}

function joinHostForRow(ip: string, port: number): string {
  if (!ip) return "—";
  const host = ip.includes(":") && !ip.startsWith("[") ? `[${ip}]` : ip;
  return port > 0 ? `${host}:${port}` : host;
}

function serviceValid(service: string): boolean {
  return !!service && service !== "-";
}

function serviceClass(service: string): string {
  const upper = service.toUpperCase();
  if (upper === "QUIC") return " green";
  if (upper === "DNS") return " amber";
  if (upper === "HTTP" || upper === "SSH") return " cyan";
  return "";
}

function programTone(program: string): string {
  const tones = ["blue", "green", "amber", "cyan"];
  let h = 0;
  for (let i = 0; i < program.length; i += 1) h = (h * 31 + program.charCodeAt(i)) >>> 0;
  return tones[h % tones.length];
}

function pageItems(current: number, total: number): Array<number | "gap"> {
  if (total <= 7) return Array.from({ length: total }, (_, i) => i + 1);
  const wanted = new Set<number>([1, total, current, current - 1, current + 1]);
  if (current <= 3) [2, 3, 4].forEach((n) => wanted.add(n));
  if (current >= total - 2) [total - 3, total - 2, total - 1].forEach((n) => wanted.add(n));
  const nums = [...wanted].filter((n) => n >= 1 && n <= total).sort((a, b) => a - b);
  const out: Array<number | "gap"> = [];
  for (let i = 0; i < nums.length; i += 1) {
    if (i > 0 && nums[i] - nums[i - 1] > 1) out.push("gap");
    out.push(nums[i]);
  }
  return out;
}

export function TrafficConnections({
  snapshot,
  dataUnit,
  dataMode,
  onSelect,
  initialService,
}: Props) {
  const { t } = useTranslation();
  const isFile = snapshot.source === "file";
  const mode: DataMode = isFile ? "total" : dataMode;
  const programSupported = !!snapshot.programSupported;

  const [favorites, setFavorites] = useState<TrafficFavorites>(EMPTY_FAVORITES);
  const [favLoaded, setFavLoaded] = useState(false);
  const [favError, setFavError] = useState<string | null>(null);
  const [favSaving, setFavSaving] = useState<string | null>(null);

  const [colFilters, setColFilters] = useState<Record<ColKey, string>>(() => ({
    ...EMPTY_COL_FILTERS,
    service: initialService ?? "",
  }));
  const [onlyFav, setOnlyFav] = useState(false);
  const [onlyBlacklist, setOnlyBlacklist] = useState(false);
  const [country, setCountry] = useState("");
  const [asn, setAsn] = useState("");
  const [program, setProgram] = useState("");
  const [sortDir, setSortDir] = useState<SortDir>("default");
  const [page, setPage] = useState(1);

  const [exportOpen, setExportOpen] = useState(false);
  const [exporting, setExporting] = useState<ExportFormat | null>(null);
  const [exportReceipt, setExportReceipt] = useState<TrafficReportResult | null>(null);
  const [exportError, setExportError] = useState<string | null>(null);
  const exportRef = useRef<HTMLDivElement>(null);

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
        setFavError(t("traffic.inFavLoadFailed", { error: errorText(e) }));
      });
    return () => {
      cancelled = true;
    };
  }, [t]);

  const favReady = favLoaded && !favError;

  useEffect(() => {
    if (!exportOpen) return;
    const onDown = (e: MouseEvent) => {
      if (!exportRef.current?.contains(e.target as Node)) setExportOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [exportOpen]);

  const toggleHostFavorite = async (host: string) => {
    if (!favReady || !host || favSaving) return;
    const prev = favorites;
    const exists = hasHostFavorite(prev, host);
    const nextHosts = exists
      ? prev.hosts.filter((x) => x.toLowerCase() !== host.toLowerCase())
      : [...prev.hosts, host];
    const next: TrafficFavorites = { ...prev, hosts: nextHosts };
    setFavorites(next);
    setFavSaving(`host:${host}`);
    setFavError(null);
    try {
      const saved = await trafficFavoritesSet(next);
      setFavorites(normalizeFavorites(saved));
    } catch (e) {
      setFavorites(prev);
      setFavError(t("traffic.inFavSaveFailed", { error: errorText(e) }));
    } finally {
      setFavSaving(null);
    }
  };

  const options = useMemo(() => {
    const countries = new Map<string, string>();
    const asns = new Map<string, string>();
    const programs = new Set<string>();
    for (const c of snapshot.connections) {
      const ck = countryKey(c);
      if (ck && !countries.has(ck)) {
        const code = c.countryCode || "";
        const name = c.countryName || "";
        countries.set(ck, name && code && name !== code ? `${name} (${code})` : name || code);
      }
      const ak = asnKey(c);
      if (ak && !asns.has(ak)) {
        asns.set(ak, `AS${c.asn}${c.asnOrg ? ` · ${c.asnOrg}` : ""}`);
      }
      if (programSupported) {
        const pk = programKey(c);
        if (pk) programs.add(pk);
      }
    }
    return {
      countries: [...countries.entries()].sort((a, b) => a[1].localeCompare(b[1])),
      asns: [...asns.entries()].sort((a, b) => Number(a[0]) - Number(b[0])),
      programs: [...programs].sort((a, b) => a.localeCompare(b)),
    };
  }, [snapshot.connections, programSupported]);

  const filtered = useMemo(() => {
    const rows = snapshot.connections.filter((c) => {
      if (onlyFav && !hasHostFavorite(favorites, c.remoteIp)) return false;
      if (onlyBlacklist && !c.blacklisted) return false;
      if (country && countryKey(c) !== country) return false;
      if (asn && asnKey(c) !== asn) return false;
      if (programSupported && program && programKey(c) !== program) return false;
      if (!matchText(c.localIp, colFilters.localIp)) return false;
      if (!matchText(c.localPort, colFilters.localPort)) return false;
      if (!matchText(c.remoteIp, colFilters.remoteIp)) return false;
      if (!matchText(c.remotePort, colFilters.remotePort)) return false;
      if (!matchText(c.protocol, colFilters.protocol)) return false;
      if (!matchText(serviceValid(c.service) ? c.service : "—", colFilters.service)) return false;
      if (
        programSupported &&
        !matchText(programKey(c) || "—", colFilters.program)
      )
        return false;
      return true;
    });
    if (sortDir === "default") return rows;
    const sorted = [...rows].sort((a, b) => connMetric(a, dataUnit, mode) - connMetric(b, dataUnit, mode));
    return sortDir === "asc" ? sorted : sorted.reverse();
  }, [
    snapshot.connections,
    onlyFav,
    onlyBlacklist,
    favorites,
    country,
    asn,
    program,
    programSupported,
    colFilters,
    sortDir,
    dataUnit,
    mode,
  ]);

  const pageCount = Math.max(1, Math.ceil(filtered.length / PAGE_SIZE));
  const currentPage = Math.min(page, pageCount);
  const pageRows = filtered.slice((currentPage - 1) * PAGE_SIZE, currentPage * PAGE_SIZE);

  const filterKey = JSON.stringify([
    colFilters,
    onlyFav,
    onlyBlacklist,
    country,
    asn,
    program,
    sortDir,
    dataUnit,
    dataMode,
    programSupported,
  ]);

  useEffect(() => {
    setPage(1);
  }, [filterKey]);

  useEffect(() => {
    if (page > pageCount) setPage(pageCount);
  }, [page, pageCount]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.metaKey) return;
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      const el = e.target as HTMLElement | null;
      const tag = el?.tagName?.toLowerCase();
      if (tag === "input" || tag === "textarea" || tag === "select" || el?.isContentEditable) return;
      e.preventDefault();
      setPage((prev) => {
        const cur = Math.min(prev, pageCount);
        const next = e.key === "ArrowRight" ? cur + 1 : cur - 1;
        return Math.max(1, Math.min(pageCount, next));
      });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [pageCount]);

  const hasFilters =
    onlyFav ||
    onlyBlacklist ||
    !!country ||
    !!asn ||
    !!program ||
    Object.values(colFilters).some((v) => v.trim() !== "");

  const clearFilters = () => {
    setColFilters({ ...EMPTY_COL_FILTERS });
    setOnlyFav(false);
    setOnlyBlacklist(false);
    setCountry("");
    setAsn("");
    setProgram("");
    setPage(1);
  };

  const setCol = (key: ColKey, value: string) => {
    setColFilters((prev) => ({ ...prev, [key]: value }));
  };

  const aggregate = useMemo(() => {
    let inBytes = 0;
    let outBytes = 0;
    let packets = 0;
    let rateBps = 0;
    let ratePps = 0;
    for (const c of filtered) {
      inBytes += c.bytesIn;
      outBytes += c.bytesOut;
      packets += c.packets;
      rateBps += c.rateBps;
      ratePps += c.ratePps;
    }
    const totalBytes = inBytes + outBytes;
    let totalText: string;
    if (mode === "rate") {
      totalText = fmtValue(
        dataUnit === "packets" ? ratePps : dataUnit === "bytes" ? rateBps / 8 : rateBps,
        dataUnit,
        true,
        t
      );
    } else {
      totalText = fmtValue(
        dataUnit === "packets" ? packets : dataUnit === "bytes" ? totalBytes : totalBytes * 8,
        dataUnit,
        false,
        t
      );
    }
    const canSplit = mode === "total" && dataUnit !== "packets";
    return {
      totalText,
      canSplit,
      inText: canSplit ? fmtByteSplit(inBytes, dataUnit as "bits" | "bytes", t) : "",
      outText: canSplit ? fmtByteSplit(outBytes, dataUnit as "bits" | "bytes", t) : "",
    };
  }, [filtered, mode, dataUnit, t]);

  const sortLabel =
    sortDir === "desc"
      ? t("traffic.ovSortDesc")
      : sortDir === "asc"
        ? t("traffic.ovSortAsc")
        : t("traffic.ovSortDefault");

  const cycleSort = () => {
    setSortDir((prev) => (prev === "default" ? "desc" : prev === "desc" ? "asc" : "default"));
  };

  const handleExport = async (fmt: ExportFormat) => {
    setExportOpen(false);
    if (exporting) return;
    setExporting(fmt);
    setExportError(null);
    setExportReceipt(null);
    try {
      const dir = await trafficPickDirectory();
      if (!dir) return;
      const path = joinPath(dir, `dockio-connections-${stamp()}.${fmt}`);
      const result = await trafficExportReport(
        fmt,
        path,
        filtered.map((c) => c.id)
      );
      setExportReceipt(result);
    } catch (e) {
      setExportError(t("traffic.inExportFailed", { error: errorText(e) }));
    } finally {
      setExporting(null);
    }
  };

  const renderProgramCell = (c: TrafficConnection): ReactNode => {
    if (!programSupported) return null;
    if (!c.program || c.program === "-") {
      return <span className="tm-prog-cell"><span className="tm-unknown">—</span></span>;
    }
    if (c.program === "?") {
      return (
        <span className="tm-prog-cell">
          <span className="tm-prog-dot gray">?</span>
          <span className="tm-unknown">{t("traffic.inUnknownProgram")}</span>
        </span>
      );
    }
    return (
      <span className="tm-prog-cell" title={c.programPath || c.program}>
        <span className={`tm-prog-dot ${programTone(c.program)}`}>
          {c.program[0].toUpperCase()}
        </span>
        <span className="tm-prog-name">{c.program}</span>
      </span>
    );
  };

  const gridClass = `tm-conn-grid${programSupported ? "" : " no-prog"}`;
  const navItems = pageItems(currentPage, pageCount);

  return (
    <>
      <section className="card tm-conn-filter-card" aria-label={t("traffic.inFiltersAria")}>
        <div className="tm-conn-filters">
          <button
            type="button"
            className={`tm-conn-chip${onlyFav ? " on" : ""}`}
            aria-pressed={onlyFav}
            disabled={!favReady}
            title={t("traffic.inFilterFavHint")}
            onClick={() => setOnlyFav((v) => !v)}
          >
            <Star aria-hidden />
            {t("traffic.inFilterFav")}
          </button>
          <button
            type="button"
            className={`tm-conn-chip${onlyBlacklist ? " on" : ""}`}
            aria-pressed={onlyBlacklist}
            title={t("traffic.inFilterBlacklistHint")}
            onClick={() => setOnlyBlacklist((v) => !v)}
          >
            <ShieldAlert aria-hidden />
            {t("traffic.inFilterBlacklist")}
          </button>

          <label className="tm-conn-select">
            <span className="tm-conn-select-label">{t("traffic.inCountryLabel")}</span>
            <select
              value={country}
              onChange={(e) => setCountry(e.target.value)}
              title={t("traffic.inCountryLabel")}
            >
              <option value="">{t("traffic.inCountryAll")}</option>
              {options.countries.map(([key, label]) => (
                <option key={key} value={key}>
                  {label}
                </option>
              ))}
            </select>
            <ChevronDown aria-hidden />
          </label>

          <label className="tm-conn-select">
            <span className="tm-conn-select-label">{t("traffic.inAsnLabel")}</span>
            <select value={asn} onChange={(e) => setAsn(e.target.value)} title={t("traffic.inAsnLabel")}>
              <option value="">{t("traffic.inAsnAll")}</option>
              {options.asns.map(([key, label]) => (
                <option key={key} value={key}>
                  {label}
                </option>
              ))}
            </select>
            <ChevronDown aria-hidden />
          </label>

          {programSupported && (
            <label className="tm-conn-select">
              <span className="tm-conn-select-label">{t("traffic.inProgramLabel")}</span>
              <select
                value={program}
                onChange={(e) => setProgram(e.target.value)}
                title={t("traffic.inProgramLabel")}
              >
                <option value="">{t("traffic.inProgramAll")}</option>
                {options.programs.map((p) => (
                  <option key={p} value={p}>
                    {p === "?" ? t("traffic.inUnknownProgram") : p}
                  </option>
                ))}
              </select>
              <ChevronDown aria-hidden />
            </label>
          )}

          <span className="tm-conn-filter-hint">{t("traffic.inFilterHint")}</span>

          {hasFilters && (
            <button
              type="button"
              className="tm-conn-chip tm-clear-chip"
              onClick={clearFilters}
              title={t("traffic.inClear")}
            >
              <FilterX aria-hidden />
              {t("traffic.inClear")}
            </button>
          )}
        </div>
      </section>

      {favError && (
        <div className="tm-ov-favwarn" role="alert">
          <TriangleAlert aria-hidden />
          <span>{favError}</span>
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

      <section
        className={`card tm-table-card${exportReceipt || exportError ? " with-note" : ""}`}
        aria-label={t("traffic.inTableTitle")}
      >
        <div className="tm-conn-head">
          <div className="tm-conn-head-left">
            <span className="tm-card-title">{t("traffic.inTableTitle")}</span>
            <span className="tm-rank-count">{filtered.length.toLocaleString()}</span>
            <span className="tm-conn-head-hint">{t("traffic.inTableHint")}</span>
          </div>
          <div className="tm-export-wrap" ref={exportRef}>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={!!exporting || filtered.length === 0}
              aria-haspopup="menu"
              aria-expanded={exportOpen}
              title={t("traffic.inExport")}
              onClick={() => setExportOpen((v) => !v)}
            >
              {exporting ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              {exporting ? t("traffic.inExporting") : t("traffic.inExport")}
              <ChevronDown className="h-3 w-3" />
            </button>
            {exportOpen && (
              <div className="tm-export-menu" role="menu">
                <div className="tm-export-head">
                  {t("traffic.inExportRows", { n: filtered.length.toLocaleString() })}
                </div>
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

        <div className="tm-table-scroll">
          <div className={`${gridClass} tm-thead`}>
            <span aria-hidden />
            <span>{t("traffic.inColSourceIp")}</span>
            <span>{t("traffic.inColSourcePort")}</span>
            <span>{t("traffic.inColDestIp")}</span>
            <span>{t("traffic.inColDestPort")}</span>
            <span>{t("traffic.inColProtocol")}</span>
            <span>{t("traffic.inColService")}</span>
            {programSupported && (
              <span className="tm-col-program">
                {t("traffic.inColProgram")}
                <span className="tm-enh">{t("traffic.ovEnh")}</span>
              </span>
            )}
            <button
              type="button"
              className="tm-th-sort"
              title={t("traffic.ovSortTitle", { state: sortLabel })}
              aria-label={t("traffic.ovSortTitle", { state: sortLabel })}
              onClick={cycleSort}
            >
              {t("traffic.inColData")}
              {sortDir === "desc" ? (
                <ArrowDown aria-hidden />
              ) : sortDir === "asc" ? (
                <ArrowUp aria-hidden />
              ) : (
                <ArrowUpDown aria-hidden />
              )}
            </button>
          </div>

          <div className={`${gridClass} tm-frow`}>
            <span className="tm-frow-ic" aria-hidden>
              <Filter />
            </span>
            <input
              className="tm-finput"
              value={colFilters.localIp}
              onChange={(e) => setCol("localIp", e.target.value)}
              placeholder={t("traffic.inFilterSourceIp")}
              aria-label={t("traffic.inFilterSourceIp")}
            />
            <input
              className="tm-finput"
              value={colFilters.localPort}
              onChange={(e) => setCol("localPort", e.target.value)}
              placeholder={t("traffic.inFilterPort")}
              aria-label={t("traffic.inFilterSourcePort")}
            />
            <input
              className="tm-finput"
              value={colFilters.remoteIp}
              onChange={(e) => setCol("remoteIp", e.target.value)}
              placeholder={t("traffic.inFilterDestIp")}
              aria-label={t("traffic.inFilterDestIp")}
            />
            <input
              className="tm-finput"
              value={colFilters.remotePort}
              onChange={(e) => setCol("remotePort", e.target.value)}
              placeholder={t("traffic.inFilterPort")}
              aria-label={t("traffic.inFilterDestPort")}
            />
            <input
              className="tm-finput"
              value={colFilters.protocol}
              onChange={(e) => setCol("protocol", e.target.value)}
              placeholder={t("traffic.inColProtocol")}
              aria-label={t("traffic.inFilterProtocol")}
            />
            <input
              className="tm-finput"
              value={colFilters.service}
              onChange={(e) => setCol("service", e.target.value)}
              placeholder={t("traffic.inColService")}
              aria-label={t("traffic.inFilterService")}
            />
            {programSupported && (
              <input
                className="tm-finput"
                value={colFilters.program}
                onChange={(e) => setCol("program", e.target.value)}
                placeholder={t("traffic.inFilterProgram")}
                aria-label={t("traffic.inFilterProgram")}
              />
            )}
            <span aria-hidden />
          </div>

          {filtered.length === 0 ? (
            <div className="tm-empty-state">
              <div className="tm-empty-ic">
                {snapshot.connections.length === 0 && !hasFilters ? <Filter aria-hidden /> : <FilterX aria-hidden />}
              </div>
              <div className="tm-empty-title">
                {snapshot.connections.length === 0 && !hasFilters
                  ? t("traffic.inEmptyNoDataTitle")
                  : t("traffic.inEmptyTitle")}
              </div>
              <div className="tm-empty-text">
                {snapshot.connections.length === 0 && !hasFilters
                  ? t("traffic.inEmptyNoDataText")
                  : t("traffic.inEmptyText")}
              </div>
            </div>
          ) : (
            pageRows.map((c) => {
              const fav = hasHostFavorite(favorites, c.remoteIp);
              const zero = c.bytesIn + c.bytesOut === 0 && c.packets === 0;
              const svc = serviceValid(c.service) ? c.service : "—";
              const value = connMetric(c, dataUnit, mode);
              const favDisabled = !favReady || !!favSaving;
              return (
                <div
                  key={c.id}
                  className={`${gridClass} tm-trow ${c.direction === "out" ? "out" : "in"}${zero ? " zero" : ""}`}
                  role={onSelect ? "button" : undefined}
                  tabIndex={onSelect ? 0 : undefined}
                  aria-label={
                    onSelect
                      ? t("traffic.inRowAria", {
                          remote: joinHostForRow(c.remoteIp, c.remotePort),
                        })
                      : undefined
                  }
                  title={c.blacklisted ? t("traffic.inBlacklisted") : undefined}
                  onClick={onSelect ? () => onSelect(c.id) : undefined}
                  onKeyDown={
                    onSelect
                      ? (e) => {
                          if (e.target !== e.currentTarget) return;
                          if (e.key === "Enter" || e.key === " ") {
                            e.preventDefault();
                            onSelect(c.id);
                          }
                        }
                      : undefined
                  }
                >
                  <button
                    type="button"
                    className={`tm-conn-star${fav ? " on" : ""}`}
                    disabled={favDisabled}
                    aria-pressed={fav}
                    aria-label={
                      fav
                        ? t("traffic.inFavRemove", { ip: c.remoteIp })
                        : t("traffic.inFavAdd", { ip: c.remoteIp })
                    }
                    title={
                      fav
                        ? t("traffic.inFavRemove", { ip: c.remoteIp })
                        : t("traffic.inFavAdd", { ip: c.remoteIp })
                    }
                    onClick={(e) => {
                      e.stopPropagation();
                      void toggleHostFavorite(c.remoteIp);
                    }}
                    onKeyDown={(e) => e.stopPropagation()}
                  >
                    <Star aria-hidden />
                  </button>
                  <span className="tm-conn-ip tm-mono">{c.localIp || "—"}</span>
                  <span className="tm-conn-port tm-mono">{c.localPort > 0 ? c.localPort : "—"}</span>
                  <span className="tm-conn-ip tm-mono" title={c.countryName || c.countryCode || undefined}>
                    {c.remoteIp || "—"}
                  </span>
                  <span className="tm-conn-port tm-mono">{c.remotePort > 0 ? c.remotePort : "—"}</span>
                  <span className="tm-conn-proto">
                    <span className="tm-proto-chip">{c.protocol || "—"}</span>
                  </span>
                  <span className={`tm-svc${serviceValid(c.service) ? serviceClass(c.service) : " tm-unknown"}`}>
                    {svc}
                  </span>
                  {programSupported && renderProgramCell(c)}
                  <span className="tm-conn-num">{fmtValue(value, dataUnit, mode === "rate", t)}</span>
                </div>
              );
            })
          )}
        </div>

        {filtered.length > 0 && (
          <>
            <div className="tm-agg-row">
              <div className="tm-agg-left">
                <span className="tm-agg-label">{t("traffic.inAggLabel")}</span>
                {aggregate.canSplit && (
                  <>
                    <span className="tm-agg-kv">
                      <i style={{ background: "var(--tm-in)" }} />
                      {t("traffic.inAggIn")} {aggregate.inText}
                    </span>
                    <span className="tm-agg-kv">
                      <i style={{ background: "var(--tm-out)" }} />
                      {t("traffic.inAggOut")} {aggregate.outText}
                    </span>
                  </>
                )}
              </div>
              <span className="tm-agg-total">{aggregate.totalText}</span>
            </div>

            <div className="tm-table-foot">
              <span className="tm-foot-showing">
                {t("traffic.inFootShowing", {
                  from: (currentPage - 1) * PAGE_SIZE + 1,
                  to: Math.min(currentPage * PAGE_SIZE, filtered.length),
                  total: filtered.length.toLocaleString(),
                  size: PAGE_SIZE,
                })}
              </span>
              <span className="tm-foot-hint">
                <span className="tm-kbd">Ctrl</span>
                <span className="tm-kbd">←</span>
                <span className="tm-kbd">→</span>
                {t("traffic.inPageHint")}
              </span>
              <div className="tm-pager">
                <button
                  type="button"
                  className="tm-page-btn"
                  disabled={currentPage <= 1}
                  aria-label={t("traffic.inPrevPage")}
                  title={t("traffic.inPrevPage")}
                  onClick={() => setPage((p) => Math.max(1, Math.min(pageCount, p) - 1))}
                >
                  <ChevronLeft aria-hidden />
                </button>
                {navItems.map((item, i) =>
                  item === "gap" ? (
                    <span key={`gap-${i}`} className="tm-page-gap">
                      …
                    </span>
                  ) : (
                    <button
                      key={item}
                      type="button"
                      className={`tm-page-btn${item === currentPage ? " on" : ""}`}
                      aria-current={item === currentPage ? "page" : undefined}
                      aria-label={t("traffic.inPage", { n: item })}
                      onClick={() => setPage(item)}
                    >
                      {item}
                    </button>
                  )
                )}
                <button
                  type="button"
                  className="tm-page-btn"
                  disabled={currentPage >= pageCount}
                  aria-label={t("traffic.inNextPage")}
                  title={t("traffic.inNextPage")}
                  onClick={() => setPage((p) => Math.min(pageCount, Math.min(pageCount, p) + 1))}
                >
                  <ChevronRight aria-hidden />
                </button>
              </div>
            </div>
          </>
        )}
      </section>
    </>
  );
}
