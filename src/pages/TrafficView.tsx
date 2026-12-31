import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Activity,
  Cable,
  Check,
  ExternalLink,
  FileText,
  FolderOpen,
  Globe,
  Info,
  Loader2,
  Lock,
  Pause,
  Play,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Square,
  TriangleAlert,
  Undo2,
  Wifi,
  X,
} from "lucide-react";
import { DetailHeader } from "@/components/DetailHeader";
import { groupOfView } from "@/lib/toolsCatalog";
import {
  formatBytes,
  trafficOpenNpcapDownload,
  trafficPause,
  trafficPickDirectory,
  trafficPickPcapFile,
  trafficProbePcap,
  trafficSnapshot,
  trafficStart,
  trafficStartPcap,
  trafficStatus,
  trafficStop,
  type TrafficAdapter,
  type TrafficPcapInfo,
  type TrafficSnapshot,
  type TrafficStatus,
} from "@/bridge/tauri";

const DEFAULT_DLL_PATH = "C:\\Windows\\System32\\Npcap\\wpcap.dll";

type Source = "device" | "file";
type Stage = "setup" | "waiting" | "running";

function errText(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === "string") return e;
  return String(e);
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function clockTime(d: Date): string {
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
}

function defaultPcapName(): string {
  const d = new Date();
  return `dockio-${d.getFullYear()}${pad2(d.getMonth() + 1)}${pad2(d.getDate())}-${pad2(d.getHours())}${pad2(d.getMinutes())}.pcap`;
}

function baseName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

function defaultDevice(adapters: TrafficAdapter[]): string {
  const up = adapters.filter((a) => a.isUp);
  const wired = up.find((a) => !a.isLoopback);
  if (wired) return wired.device;
  if (up[0]) return up[0].device;
  return adapters[0]?.device ?? "";
}

function adapterIcon(a: TrafficAdapter) {
  if (a.isLoopback) return <RefreshCw className="h-4 w-4" />;
  const lower = `${a.name} ${a.description}`.toLowerCase();
  if (/(wi-?fi|wlan|wireless|无线)/.test(lower)) return <Wifi className="h-4 w-4" />;
  if (/(ethernet|以太网|gbe|lan)/.test(lower)) return <Cable className="h-4 w-4" />;
  return <Globe className="h-4 w-4" />;
}

function ToggleCheck({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={checked}
      aria-label={label}
      title={label}
      disabled={disabled}
      className={`tm-check${checked ? " on" : ""}`}
      onClick={() => onChange(!checked)}
    >
      {checked && <Check className="h-3 w-3" />}
    </button>
  );
}

export function TrafficView({ onBack }: { onBack: () => void }) {
  const { t } = useTranslation();

  const [status, setStatus] = useState<TrafficStatus | null>(null);
  const [statusLoading, setStatusLoading] = useState(true);
  const [statusError, setStatusError] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [updatedAt, setUpdatedAt] = useState<Date | null>(null);

  const [source, setSource] = useState<Source>("device");
  const [stage, setStage] = useState<Stage>("setup");
  const [snapshot, setSnapshot] = useState<TrafficSnapshot | null>(null);

  const [selectedDevice, setSelectedDevice] = useState("");
  const [bpfEnabled, setBpfEnabled] = useState(false);
  const [bpfText, setBpfText] = useState("");

  const [exportEnabled, setExportEnabled] = useState(false);
  const [exportName, setExportName] = useState(() => defaultPcapName());
  const [exportDir, setExportDir] = useState("");

  const [pcapPath, setPcapPath] = useState("");
  const [pcapInfo, setPcapInfo] = useState<TrafficPcapInfo | null>(null);
  const [pickingFile, setPickingFile] = useState(false);
  const [probing, setProbing] = useState(false);

  const [busy, setBusy] = useState<"start" | "stop" | "pause" | null>(null);
  const [captureError, setCaptureError] = useState<string | null>(null);
  const [pickError, setPickError] = useState<string | null>(null);

  const mountedRef = useRef(true);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const applyStatus = useCallback((st: TrafficStatus) => {
    setStatus(st);
    setUpdatedAt(new Date());
    setSelectedDevice((prev) => {
      if (prev && st.adapters.some((a) => a.device === prev)) return prev;
      return defaultDevice(st.adapters);
    });
  }, []);

  const loadStatus = useCallback(
    async (mode: "initial" | "refresh") => {
      if (mode === "refresh") setRefreshing(true);
      else setStatusLoading(true);
      try {
        const st = await trafficStatus();
        if (!mountedRef.current) return;
        applyStatus(st);
        setStatusError(null);
      } catch (e) {
        if (!mountedRef.current) return;
        setStatusError(t("traffic.statusFailed", { error: errText(e) }));
      } finally {
        if (!mountedRef.current) return;
        setRefreshing(false);
        setStatusLoading(false);
      }
    },
    [applyStatus, t]
  );

  // 首次进入：读驱动/网卡状态，并恢复后端仍在进行的会话（离开页面再回来时不丢状态）。
  useEffect(() => {
    let cancelled = false;
    (async () => {
      setStatusLoading(true);
      try {
        const st = await trafficStatus();
        if (cancelled) return;
        applyStatus(st);
        setStatusError(null);
      } catch (e) {
        if (cancelled) return;
        setStatusError(t("traffic.statusFailed", { error: errText(e) }));
      } finally {
        if (!cancelled) setStatusLoading(false);
      }
      try {
        const snap = await trafficSnapshot("rate");
        if (cancelled) return;
        if (snap.running) {
          setSnapshot(snap);
          if (snap.source === "file") {
            setSource("file");
            setPcapPath(snap.filePath);
            setPcapInfo(
              snap.filePath ? { fileSize: snap.fileSize, linkType: snap.linkType } : null
            );
          } else {
            setSource("device");
            if (snap.device) setSelectedDevice(snap.device);
          }
          setStage(snap.totalPackets > 0 ? "running" : "waiting");
        }
      } catch {
        // 没有会话时后端返回空闲快照或空结果，忽略即可。
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [applyStatus, t]);

  // 等待态 / 运行态轮询真实快照。
  useEffect(() => {
    if (stage === "setup") return;
    let cancelled = false;
    let timer: number | undefined;
    const poll = async () => {
      try {
        const next = await trafficSnapshot("rate");
        if (cancelled) return;
        setSnapshot(next);
        if (next.error) {
          setCaptureError(next.error);
          setStage("setup");
          return;
        }
        if (stage === "waiting") {
          if (next.totalPackets > 0) {
            setStage("running");
          } else if (!next.running) {
            setCaptureError(t("traffic.noPackets"));
            setStage("setup");
            return;
          }
        } else if (stage === "running" && next.source !== "file" && !next.running) {
          // 实时捕获在界面之外被停止：回到准备页，不把已停的会话画成仍在监控。
          setStage("setup");
          setSnapshot(null);
          return;
        }
      } catch {
        // 单次轮询失败不打断界面，下一拍再试。
      }
      if (!cancelled) timer = window.setTimeout(poll, 500);
    };
    timer = window.setTimeout(poll, 300);
    return () => {
      cancelled = true;
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [stage, t]);

  const driverReady = !!status?.npcapReady;
  const adapterList = status?.adapters ?? [];
  const selectedAdapter = useMemo(
    () => adapterList.find((a) => a.device === selectedDevice) ?? null,
    [adapterList, selectedDevice]
  );

  const refreshStatus = async () => {
    setStatusError(null);
    await loadStatus("refresh");
  };

  const pickPcapFile = async () => {
    setPickError(null);
    setPickingFile(true);
    try {
      const path = await trafficPickPcapFile();
      if (!path) return;
      setPcapPath(path);
      setPcapInfo(null);
      setProbing(true);
      try {
        const info = await trafficProbePcap(path);
        if (mountedRef.current) setPcapInfo(info);
      } catch (e) {
        if (mountedRef.current) setPickError(t("traffic.probeFailed", { error: errText(e) }));
      } finally {
        if (mountedRef.current) setProbing(false);
      }
    } catch (e) {
      setPickError(t("traffic.probeFailed", { error: errText(e) }));
    } finally {
      if (mountedRef.current) setPickingFile(false);
    }
  };

  const clearPcapFile = () => {
    setPcapPath("");
    setPcapInfo(null);
    setPickError(null);
    setProbing(false);
  };

  const pickExportDir = async () => {
    setCaptureError(null);
    try {
      const dir = await trafficPickDirectory();
      if (dir) setExportDir(dir);
    } catch (e) {
      setCaptureError(errText(e));
    }
  };

  const openNpcapDownload = async () => {
    setCaptureError(null);
    try {
      await trafficOpenNpcapDownload();
    } catch (e) {
      setCaptureError(errText(e));
    }
  };

  const startDevice = async () => {
    setCaptureError(null);
    if (!driverReady) return;
    if (!selectedAdapter) {
      setCaptureError(t("traffic.needAdapter"));
      return;
    }
    if (exportEnabled) {
      if (!exportDir.trim()) {
        setCaptureError(t("traffic.pcapNeedDir"));
        return;
      }
      const name = exportName.trim();
      if (!name || name.includes("..") || /[\\/]/.test(name)) {
        setCaptureError(t("traffic.pcapBadName"));
        return;
      }
    }
    setBusy("start");
    try {
      const bpf = bpfEnabled ? bpfText.trim() : "";
      const snap = await trafficStart(
        selectedAdapter.device,
        bpf,
        exportEnabled ? exportDir.trim() : "",
        exportEnabled ? exportName.trim() : ""
      );
      if (!mountedRef.current) return;
      setSnapshot(snap);
      setStage(snap.totalPackets > 0 ? "running" : "waiting");
    } catch (e) {
      if (mountedRef.current) setCaptureError(t("traffic.startFailed", { error: errText(e) }));
    } finally {
      if (mountedRef.current) setBusy(null);
    }
  };

  const startFile = async () => {
    setCaptureError(null);
    if (!driverReady) return;
    if (!pcapPath) {
      setCaptureError(t("traffic.needFile"));
      return;
    }
    setBusy("start");
    try {
      const bpf = bpfEnabled ? bpfText.trim() : "";
      const snap = await trafficStartPcap(pcapPath, bpf);
      if (!mountedRef.current) return;
      setSnapshot(snap);
      setStage(snap.totalPackets > 0 ? "running" : "waiting");
    } catch (e) {
      if (mountedRef.current) setCaptureError(t("traffic.startFailed", { error: errText(e) }));
    } finally {
      if (mountedRef.current) setBusy(null);
    }
  };

  const stopSession = async (after?: () => void) => {
    setCaptureError(null);
    setBusy("stop");
    try {
      await trafficStop();
      if (!mountedRef.current) return;
      setStage("setup");
      setSnapshot(null);
      after?.();
    } catch (e) {
      if (mountedRef.current) setCaptureError(t("traffic.stopFailed", { error: errText(e) }));
    } finally {
      if (mountedRef.current) setBusy(null);
    }
  };

  const togglePause = async () => {
    if (!snapshot) return;
    setCaptureError(null);
    setBusy("pause");
    try {
      const next = await trafficPause(!snapshot.paused);
      if (mountedRef.current) setSnapshot(next);
    } catch (e) {
      if (mountedRef.current) setCaptureError(t("traffic.pauseFailed", { error: errText(e) }));
    } finally {
      if (mountedRef.current) setBusy(null);
    }
  };

  const handleBack = () => {
    // CK8 没有后台驻留的监控入口：离开页面即停止当前捕获/分析，不留下看不见的后台抓包。
    if (stage === "setup") {
      onBack();
      return;
    }
    if (snapshot?.running) {
      stopSession(onBack);
      return;
    }
    setStage("setup");
    setSnapshot(null);
    onBack();
  };

  const isFile = source === "file";
  const headerBadge = (() => {
    if (statusLoading && !status) {
      return (
        <span className="badge tm-badge tm-badge-neutral">
          <Loader2 className="h-3 w-3 animate-spin" />
          {t("traffic.badgeChecking")}
        </span>
      );
    }
    if (stage === "waiting" || stage === "running") {
      const snapIsFile = snapshot?.source === "file";
      if (snapIsFile) {
        if (stage === "running" && !snapshot?.running) {
          return (
            <span className="badge tm-badge tm-badge-offline">
              <Check className="h-3 w-3" />
              {t("traffic.badgeDone")}
            </span>
          );
        }
        return (
          <span className="badge tm-badge tm-badge-offline">
            <span className="tm-dot" aria-hidden />
            {t("traffic.badgeOffline")}
          </span>
        );
      }
      if (stage === "running" && snapshot?.paused) {
        return (
          <span className="badge tm-badge tm-badge-paused">
            <Pause className="h-3 w-3" />
            {t("traffic.badgePaused")}
          </span>
        );
      }
      return (
        <span className="badge tm-badge tm-badge-ready">
          <span className="tm-dot tm-dot-live" aria-hidden />
          {t("traffic.badgeMonitoring")}
        </span>
      );
    }
    if (isFile) {
      return (
        <span className="badge tm-badge tm-badge-offline">
          <span className="tm-dot" aria-hidden />
          {t("traffic.badgeOffline")}
        </span>
      );
    }
    if (driverReady) {
      return (
        <span className="badge tm-badge tm-badge-ready">
          <span className="tm-dot" aria-hidden />
          {t("traffic.badgeReady", { version: status?.version || "—" })}
        </span>
      );
    }
    return (
      <span className="badge tm-badge tm-badge-missing">
        <span className="tm-dot" aria-hidden />
        {t("traffic.badgeDriverMissing")}
      </span>
    );
  })();

  const bpfPlaceholder = isFile ? t("traffic.bpfPlaceholderFile") : t("traffic.bpfPlaceholderDevice");
  const bpfHint = isFile ? t("traffic.bpfHintFile") : t("traffic.bpfHintDevice");
  const bpfCardDisabled = !driverReady;
  const selectedLabel = selectedAdapter
    ? `${selectedAdapter.name}${selectedAdapter.addresses.length ? ` · ${selectedAdapter.addresses[0]}` : ""}`
    : t("traffic.notSelected");

  const renderBpfCard = () => (
    <section className={`card tm-side-card${bpfCardDisabled ? " is-dim" : ""}`}>
      <div className="tm-card-head">
        <div className="min-w-0">
          <h3 className="tm-side-title">{t("traffic.bpfTitle")}</h3>
          <p className="tm-side-sub">
            {isFile ? t("traffic.bpfSubFile") : t("traffic.bpfSubDevice")}
          </p>
        </div>
        <ToggleCheck
          checked={bpfEnabled}
          onChange={setBpfEnabled}
          label={t("traffic.bpfEnable")}
          disabled={bpfCardDisabled}
        />
      </div>
      <textarea
        className="input tm-bpf-input"
        rows={2}
        value={bpfText}
        onChange={(e) => setBpfText(e.target.value)}
        placeholder={bpfPlaceholder}
        disabled={!bpfEnabled || bpfCardDisabled}
        spellCheck={false}
        aria-label={t("traffic.bpfLabel")}
      />
      <p className="tm-side-hint">{bpfHint}</p>
    </section>
  );

  const renderDeviceSetup = () => {
    if (statusLoading && !status) {
      return (
        <div className="tm-loading">
          <Loader2 className="h-5 w-5 animate-spin" />
          <span>{t("traffic.loadingStatus")}</span>
        </div>
      );
    }
    if (!status) {
      return (
        <div className="tm-loading tm-error-state">
          <TriangleAlert className="h-5 w-5" />
          <span className="tm-error-state-text">
            {statusError || t("traffic.statusFailed", { error: "—" })}
          </span>
          <button type="button" className="btn btn-secondary btn-sm" onClick={refreshStatus}>
            <RefreshCw className="h-3.5 w-3.5" />
            {t("traffic.recheck")}
          </button>
        </div>
      );
    }
    if (!driverReady) {
      const dll = status?.dllPath || DEFAULT_DLL_PATH;
      return (
        <div className="tm-setup-grid">
          <section className="card tm-setup-card tm-main-card">
            <div className="tm-empty">
              <span className="tm-empty-ic">
                <ShieldAlert className="h-6 w-6" />
              </span>
              <h2 className="tm-empty-title">{t("traffic.driverMissingTitle")}</h2>
              <p className="tm-empty-text">{t("traffic.driverMissingText")}</p>
              {status?.error && <p className="tm-empty-error">{status.error}</p>}
              <div className="tm-empty-actions">
                <button type="button" className="btn btn-accent" onClick={openNpcapDownload}>
                  <ExternalLink className="h-4 w-4" />
                  {t("traffic.openNpcap")}
                </button>
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={refreshStatus}
                  disabled={refreshing}
                >
                  <RefreshCw className={`h-3.5 w-3.5${refreshing ? " animate-spin" : ""}`} />
                  {refreshing ? t("traffic.rechecking") : t("traffic.recheck")}
                </button>
              </div>
              <div className="tm-empty-foot">
                <span className="tm-empty-path" title={dll}>
                  {t("traffic.detectPath", { path: dll })}
                </span>
                <span className="tm-empty-count">{t("traffic.noAdapters")}</span>
              </div>
            </div>
          </section>
          <div className="tm-setup-side">
            {renderBpfCard()}
            <section className="card tm-side-card is-dim">
              <div className="tm-card-head">
                <div className="min-w-0">
                  <h3 className="tm-side-title">{t("traffic.pcapTitle")}</h3>
                  <p className="tm-side-sub">{t("traffic.pcapSub")}</p>
                </div>
                <ToggleCheck
                  checked={exportEnabled}
                  onChange={setExportEnabled}
                  label={t("traffic.pcapEnable")}
                  disabled
                />
              </div>
              <div className="tm-pcap-form">
                <input
                  className="input tm-mono"
                  value={exportName}
                  readOnly
                  disabled
                  placeholder={t("traffic.pcapNamePlaceholder")}
                  aria-label={t("traffic.pcapFileName")}
                />
                <div className="tm-dir-row">
                  <input
                    className="input tm-mono"
                    value={exportDir}
                    readOnly
                    disabled
                    placeholder={t("traffic.pcapDirPlaceholder")}
                    aria-label={t("traffic.pcapDir")}
                  />
                  <button
                    type="button"
                    className="btn btn-secondary tm-dirbtn"
                    disabled
                    aria-label={t("traffic.pcapChooseDir")}
                    title={t("traffic.pcapChooseDir")}
                  >
                    <FolderOpen className="h-4 w-4" />
                  </button>
                </div>
              </div>
            </section>
            <section className="card tm-info-card is-alert">
              <h3 className="tm-info-alerttitle">
                <TriangleAlert className="h-4 w-4" />
                {t("traffic.installThenStart")}
              </h3>
              <p className="tm-info-alerttext">{t("traffic.npcapInstallHint")}</p>
              <div className="tm-info-foot">
                <span className="tm-selected">{t("traffic.driverStatusMissing")}</span>
                <button type="button" className="btn btn-accent" disabled>
                  <Play className="h-3.5 w-3.5" />
                  {t("traffic.startMonitor")}
                </button>
              </div>
            </section>
          </div>
        </div>
      );
    }
    return (
      <div className="tm-setup-grid">
        <section className="card tm-setup-card tm-main-card">
          <div className="tm-card-head">
            <div className="min-w-0">
              <h2 className="tm-card-title">{t("traffic.adaptersTitle")}</h2>
              <p className="tm-card-sub">{t("traffic.adaptersSub")}</p>
            </div>
          </div>
          {adapterList.length === 0 ? (
            <div className="tm-empty tm-empty-inline">
              <span className="tm-empty-ic">
                <Globe className="h-5 w-5" />
              </span>
              <h3 className="tm-empty-title">{t("traffic.noAdapters")}</h3>
              <p className="tm-empty-text">{t("traffic.noAdaptersHint")}</p>
            </div>
          ) : (
            <div className="tm-adapter-list" role="radiogroup" aria-label={t("traffic.adaptersTitle")}>
              {adapterList.map((a) => {
                const sel = a.device === selectedDevice;
                const addrText = a.addresses.length ? a.addresses.join(" · ") : t("traffic.noAddress");
                const metaText = `${addrText}${a.mac ? ` · MAC ${a.mac}` : ""}`;
                return (
                  <button
                    key={a.device}
                    type="button"
                    role="radio"
                    aria-checked={sel}
                    className={`tm-adapter${sel ? " on" : ""}${a.isUp ? "" : " off"}`}
                    onClick={() => setSelectedDevice(a.device)}
                  >
                    <span className="tm-adapter-ic">{adapterIcon(a)}</span>
                    <span className="tm-adapter-main">
                      <span className="tm-adapter-name">
                        <span className="tm-adapter-title" title={a.name}>
                          {a.name}
                        </span>
                        {a.isLoopback && <span className="tm-tag">{t("traffic.loopback")}</span>}
                        {a.isUp && <span className="tm-tag tm-tag-on">{t("traffic.connected")}</span>}
                      </span>
                      <span className="tm-adapter-desc" title={a.description}>
                        {a.description || "—"}
                      </span>
                      <span className="tm-adapter-meta" title={metaText}>
                        {metaText}
                      </span>
                    </span>
                    <span className={`tm-radio${sel ? " on" : ""}`} aria-hidden>
                      {sel && <span className="tm-radio-dot" />}
                    </span>
                  </button>
                );
              })}
            </div>
          )}
          <div className="tm-card-foot">
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={refreshStatus}
              disabled={refreshing}
            >
              <RefreshCw className={`h-3.5 w-3.5${refreshing ? " animate-spin" : ""}`} />
              {refreshing ? t("traffic.refreshing") : t("traffic.refreshAdapters")}
            </button>
            <span className="tm-foot-note">
              {updatedAt
                ? t("traffic.adaptersUpdated", {
                    time: clockTime(updatedAt),
                    count: adapterList.length,
                  })
                : ""}
            </span>
          </div>
        </section>
        <div className="tm-setup-side">
          {renderBpfCard()}
          <section className={`card tm-side-card${exportEnabled ? "" : " is-dim"}`}>
            <div className="tm-card-head">
              <div className="min-w-0">
                <h3 className="tm-side-title">{t("traffic.pcapTitle")}</h3>
                <p className="tm-side-sub">{t("traffic.pcapSub")}</p>
              </div>
              <ToggleCheck
                checked={exportEnabled}
                onChange={setExportEnabled}
                label={t("traffic.pcapEnable")}
              />
            </div>
            <div className="tm-pcap-form">
              <input
                className="input tm-mono"
                value={exportName}
                onChange={(e) => setExportName(e.target.value)}
                disabled={!exportEnabled}
                placeholder={t("traffic.pcapNamePlaceholder")}
                aria-label={t("traffic.pcapFileName")}
                spellCheck={false}
              />
              <div className="tm-dir-row">
                <input
                  className="input tm-mono"
                  value={exportDir}
                  readOnly
                  disabled={!exportEnabled}
                  placeholder={t("traffic.pcapDirPlaceholder")}
                  aria-label={t("traffic.pcapDir")}
                />
                <button
                  type="button"
                  className="btn btn-secondary tm-dirbtn"
                  onClick={pickExportDir}
                  disabled={!exportEnabled}
                  aria-label={t("traffic.pcapChooseDir")}
                  title={t("traffic.pcapChooseDir")}
                >
                  <FolderOpen className="h-4 w-4" />
                </button>
              </div>
            </div>
            <p className="tm-side-hint">{t("traffic.pcapHint")}</p>
          </section>
          <section className="card tm-info-card">
            <div className="tm-info-rows">
              <div className="tm-inforow">
                <Lock className="h-3.5 w-3.5" />
                <span>{t("traffic.localNote")}</span>
              </div>
              <div className="tm-inforow">
                <ShieldCheck className="h-3.5 w-3.5" />
                <span>
                  {t("traffic.driverStatusReady", { version: status?.version || "—" })}
                </span>
              </div>
              <div className="tm-inforow">
                <Info className="h-3.5 w-3.5" />
                <span>{t("traffic.startHintDevice")}</span>
              </div>
            </div>
            <div className="tm-info-foot">
              <span className="tm-selected" title={selectedLabel}>
                {selectedLabel}
              </span>
              <button
                type="button"
                className="btn btn-accent"
                onClick={startDevice}
                disabled={busy === "start" || !selectedAdapter}
              >
                {busy === "start" ? (
                  <Loader2 className="h-4 w-4 animate-spin" />
                ) : (
                  <Play className="h-3.5 w-3.5" />
                )}
                {busy === "start" ? t("traffic.starting") : t("traffic.startMonitor")}
              </button>
            </div>
          </section>
        </div>
      </div>
    );
  };

  const renderFileSetup = () => {
    const fileName = pcapPath ? baseName(pcapPath) : "";
    const fileSize = pcapInfo?.fileSize ?? 0;
    const linkType = pcapInfo?.linkType ?? "";
    return (
      <div className="tm-setup-grid">
        <section className="card tm-setup-card tm-main-card">
          <div className="tm-card-head">
            <div className="min-w-0">
              <h2 className="tm-card-title">{t("traffic.fileTitle")}</h2>
              <p className="tm-card-sub">{t("traffic.fileSub")}</p>
            </div>
          </div>
          {pcapPath ? (
            <div className="tm-filedrop">
              <span className="tm-fileic">
                <FileText className="h-5 w-5" />
              </span>
              <div className="tm-fileinfo">
                <div className="tm-filename" title={fileName}>
                  {fileName}
                </div>
                <div className="tm-filepath" title={pcapPath}>
                  {pcapPath}
                </div>
                <div className="tm-filemeta">
                  {probing ? (
                    <span className="tm-filemeta-item">
                      <Loader2 className="h-3 w-3 animate-spin" />
                      {t("traffic.fileProbing")}
                    </span>
                  ) : (
                    <>
                      {pcapInfo && (
                        <span className="tm-filemeta-item">{formatBytes(fileSize)}</span>
                      )}
                      {linkType && <span className="tm-tag">{linkType}</span>}
                    </>
                  )}
                </div>
              </div>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={pickPcapFile}
                disabled={pickingFile}
              >
                {t("traffic.fileReplace")}
              </button>
            </div>
          ) : (
            <div className="tm-filepick">
              <div className="tm-filepick-ic">
                <FileText className="h-6 w-6" />
              </div>
              <button
                type="button"
                className="btn btn-secondary"
                onClick={pickPcapFile}
                disabled={pickingFile}
              >
                {pickingFile ? (
                  <Loader2 className="h-4 w-4 animate-spin" />
                ) : (
                  <FolderOpen className="h-4 w-4" />
                )}
                {t("traffic.fileChoose")}
              </button>
              <p className="tm-filehint">{t("traffic.fileReadOnly")}</p>
            </div>
          )}
          {pcapPath && (
            <p className="tm-file-note">
              {linkType ? t("traffic.fileLinkKnown", { linkType }) : t("traffic.fileLinkUnknown")}
            </p>
          )}
          {!driverReady && (
            <div className="alert tm-file-alert">
              <TriangleAlert className="h-4 w-4 shrink-0" />
              <span>{t("traffic.npcapNeededForFile")}</span>
            </div>
          )}
          <div className="tm-card-foot">
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={clearPcapFile}
              disabled={!pcapPath}
            >
              <X className="h-3.5 w-3.5" />
              {t("traffic.fileClear")}
            </button>
            <span className="tm-foot-note">
              {pcapPath ? t("traffic.fileReady") : t("traffic.fileNone")}
            </span>
          </div>
        </section>
        <div className="tm-setup-side">
          {renderBpfCard()}
          <section className="card tm-side-card">
            <div className="tm-card-head">
              <div className="min-w-0">
                <h3 className="tm-side-title">{t("traffic.capTitle")}</h3>
                <p className="tm-side-sub">{t("traffic.capSub")}</p>
              </div>
            </div>
            <ul className="tm-cap-list">
              <li>
                <span className="tm-cap-dot" aria-hidden />
                <span className="tm-cap-name">{t("traffic.capProgram")}</span>
                <span className="tm-cap-val">{t("traffic.capUnsupported")}</span>
              </li>
              <li>
                <span className="tm-cap-dot" aria-hidden />
                <span className="tm-cap-name">{t("traffic.capRate")}</span>
                <span className="tm-cap-val">{t("traffic.capUnsupported")}</span>
              </li>
              <li>
                <span className="tm-cap-dot" aria-hidden />
                <span className="tm-cap-name">{t("traffic.capPing")}</span>
                <span className="tm-cap-val">{t("traffic.capUnsupported")}</span>
              </li>
              <li>
                <span className="tm-cap-dot" aria-hidden />
                <span className="tm-cap-name">{t("traffic.capPcap")}</span>
                <span className="tm-cap-val">{t("traffic.capUnsupported")}</span>
              </li>
            </ul>
          </section>
          {!driverReady ? (
            <section className="card tm-info-card is-alert">
              <h3 className="tm-info-alerttitle">
                <TriangleAlert className="h-4 w-4" />
                {t("traffic.driverMissingTitle")}
              </h3>
              <p className="tm-info-alerttext">{t("traffic.fileDriverHint")}</p>
              <div className="tm-info-foot">
                <span className="tm-selected">{t("traffic.driverStatusMissing")}</span>
                <button type="button" className="btn btn-accent" disabled>
                  <Play className="h-3.5 w-3.5" />
                  {t("traffic.startAnalyze")}
                </button>
              </div>
            </section>
          ) : (
            <section className="card tm-info-card">
              <div className="tm-info-rows">
                <div className="tm-inforow">
                  <Info className="h-3.5 w-3.5" />
                  <span>{t("traffic.stillSupported")}</span>
                </div>
              </div>
              <div className="tm-info-foot">
                <span className="tm-selected">
                  {pcapPath
                    ? t("traffic.readingFileSize", { size: formatBytes(fileSize) })
                    : t("traffic.fileNone")}
                </span>
                <button
                  type="button"
                  className="btn btn-accent"
                  onClick={startFile}
                  disabled={!pcapPath || probing || busy === "start"}
                >
                  {busy === "start" ? (
                    <Loader2 className="h-4 w-4 animate-spin" />
                  ) : (
                    <Play className="h-3.5 w-3.5" />
                  )}
                  {busy === "start" ? t("traffic.starting") : t("traffic.startAnalyze")}
                </button>
              </div>
            </section>
          )}
        </div>
      </div>
    );
  };

  const renderWaiting = () => {
    const waitIsFile = snapshot?.source === "file";
    const fileName = snapshot?.filePath ? baseName(snapshot.filePath) : "";
    const adapterBadge = [snapshot?.adapterName, snapshot?.adapterDesc].filter(Boolean).join(" · ");
    const bpfActive = !!snapshot?.bpf;
    const bpfBadge = bpfActive
      ? t("traffic.bpfActive", { expr: snapshot?.bpf ?? "" })
      : t("traffic.bpfNone");
    const pcapBadge = snapshot?.pcapPath
      ? t("traffic.pcapOn", { name: baseName(snapshot.pcapPath) })
      : t("traffic.pcapOff");
    return (
      <div className="tm-wait-wrap">
        <section className="card tm-wait-card">
          <div className="tm-wait-ic">
            <Loader2 className="h-6 w-6 animate-spin" />
          </div>
          <h2 className="tm-wait-title">
            {waitIsFile ? t("traffic.waitingFileTitle") : t("traffic.waitingTitle")}
          </h2>
          <p className="tm-wait-text">
            {waitIsFile ? t("traffic.waitingFileText") : t("traffic.waitingText")}
          </p>
          <div className="tm-wait-badges">
            {waitIsFile ? (
              <>
                <span className="badge tm-waitbadge" title={fileName}>
                  <FileText className="h-3 w-3 shrink-0" />
                  <span className="tm-waitval">{fileName}</span>
                </span>
                <span className="badge tm-waitbadge">
                  {formatBytes(snapshot?.fileSize ?? 0)}
                </span>
                {snapshot?.linkType && (
                  <span className="badge tm-waitbadge">{snapshot.linkType}</span>
                )}
              </>
            ) : (
              <>
                <span className="badge tm-waitbadge" title={adapterBadge}>
                  <Cable className="h-3 w-3 shrink-0" />
                  <span className="tm-waitval">{adapterBadge || "—"}</span>
                </span>
                <span className="badge tm-waitbadge" title={bpfBadge}>
                  <span className="tm-waitval">{bpfBadge}</span>
                </span>
                <span className="badge tm-waitbadge" title={pcapBadge}>
                  <span className="tm-waitval">{pcapBadge}</span>
                </span>
              </>
            )}
          </div>
          <button
            type="button"
            className="btn btn-secondary"
            onClick={() => stopSession()}
            disabled={busy === "stop"}
          >
            {busy === "stop" ? (
              <Loader2 className="h-4 w-4 animate-spin" />
            ) : (
              <Square className="h-3.5 w-3.5" />
            )}
            {waitIsFile ? t("traffic.stopAnalyze") : t("traffic.stopMonitor")}
          </button>
          <p className="tm-wait-hint">
            {waitIsFile ? t("traffic.waitingFileHint") : t("traffic.waitingHint")}
          </p>
        </section>
      </div>
    );
  };

  const renderRunning = () => {
    if (!snapshot) {
      return (
        <div className="tm-loading">
          <Loader2 className="h-5 w-5 animate-spin" />
          <span>{t("traffic.loadingStatus")}</span>
        </div>
      );
    }
    const runIsFile = snapshot.source === "file";
    const live = snapshot.running;
    const paused = snapshot.paused;
    const title = runIsFile
      ? live
        ? t("traffic.waitingFileTitle")
        : t("traffic.fileDoneTitle")
      : paused
        ? t("traffic.pausedTitle")
        : t("traffic.liveTitle");
    const fileName = snapshot.filePath ? baseName(snapshot.filePath) : "";
    const sub = runIsFile
      ? live
        ? t("traffic.runFileSub", {
            packets: snapshot.totalPackets.toLocaleString(),
            bytes: formatBytes(snapshot.totalBytes),
          })
        : t("traffic.runFileDoneSub", {
            packets: snapshot.totalPackets.toLocaleString(),
            bytes: formatBytes(snapshot.totalBytes),
            connections: snapshot.connections.length,
          })
      : t("traffic.runLiveSub", {
          adapter: snapshot.adapterName || snapshot.device || "—",
          packets: snapshot.totalPackets.toLocaleString(),
          bytes: formatBytes(snapshot.totalBytes),
        });
    const rateTotal = snapshot.currentInBps + snapshot.currentOutBps;
    return (
      <div className="tm-run">
        <section className="card tm-run-strip">
          <div className="tm-run-head">
            <div className="tm-run-lead">
              <span
                className={`tm-rundot${live ? " live" : " done"}${paused ? " paused" : ""}`}
                aria-hidden
              />
              <div className="min-w-0">
                <h2 className="tm-run-title">{title}</h2>
                <p className="tm-run-sub" title={runIsFile ? fileName : sub}>
                  {runIsFile && fileName ? `${fileName} · ` : ""}
                  {sub}
                </p>
              </div>
            </div>
            <div className="tm-run-actions">
              {live && !runIsFile && (
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={togglePause}
                  disabled={busy === "pause"}
                >
                  {paused ? <Play className="h-3.5 w-3.5" /> : <Pause className="h-3.5 w-3.5" />}
                  {paused ? t("traffic.resume") : t("traffic.pause")}
                </button>
              )}
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => (live ? stopSession() : (setStage("setup"), setSnapshot(null)))}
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
          {runIsFile && !live && <p className="tm-run-note">{t("traffic.fileDoneHint")}</p>}
        </section>
        <div className="tm-stat-grid">
          <div className="card tm-stat">
            <div className="tm-stat-label">{t("traffic.statBytes")}</div>
            <div className="tm-stat-value">{formatBytes(snapshot.totalBytes)}</div>
            <div className="tm-stat-sub">
              ↓ {formatBytes(snapshot.inboundBytes)} · ↑ {formatBytes(snapshot.outboundBytes)}
            </div>
          </div>
          <div className="card tm-stat">
            <div className="tm-stat-label">{t("traffic.statPackets")}</div>
            <div className="tm-stat-value">{snapshot.totalPackets.toLocaleString()}</div>
            <div className="tm-stat-sub">
              ↓ {snapshot.inboundPackets.toLocaleString()} · ↑{" "}
              {snapshot.outboundPackets.toLocaleString()}
            </div>
          </div>
          <div className="card tm-stat">
            <div className="tm-stat-label">{t("traffic.statConnections")}</div>
            <div className="tm-stat-value">{snapshot.connections.length.toLocaleString()}</div>
            <div className="tm-stat-sub">
              {t("traffic.statDropped", { n: snapshot.droppedPackets.toLocaleString() })}
            </div>
          </div>
          {!runIsFile && (
            <div className="card tm-stat">
              <div className="tm-stat-label">{t("traffic.statRate")}</div>
              <div className="tm-stat-value">{formatBytes(rateTotal)}/s</div>
              <div className="tm-stat-sub">
                ↓ {formatBytes(snapshot.currentInBps)}/s · ↑{" "}
                {formatBytes(snapshot.currentOutBps)}/s
              </div>
            </div>
          )}
        </div>
      </div>
    );
  };

  return (
    <div className="tm-page">
      <DetailHeader
        title={t("tools.traffic")}
        subtitle={isFile ? t("traffic.subtitleFile") : t("traffic.subtitleDevice")}
        group={groupOfView("traffic")}
        onBack={handleBack}
        action={headerBadge}
      />

      {(statusError || captureError || pickError) && (
        <div className="tm-alerts">
          {statusError && (
            <div className="alert tm-alert" role="alert">
              <TriangleAlert className="h-4 w-4 shrink-0" />
              <span className="tm-alert-text">{statusError}</span>
              <button
                type="button"
                className="tm-iconbtn"
                onClick={() => setStatusError(null)}
                aria-label={t("traffic.dismiss")}
                title={t("traffic.dismiss")}
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          )}
          {captureError && (
            <div className="alert tm-alert" role="alert">
              <TriangleAlert className="h-4 w-4 shrink-0" />
              <span className="tm-alert-text">{captureError}</span>
              <button
                type="button"
                className="tm-iconbtn"
                onClick={() => setCaptureError(null)}
                aria-label={t("traffic.dismiss")}
                title={t("traffic.dismiss")}
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          )}
          {pickError && (
            <div className="alert tm-alert" role="alert">
              <TriangleAlert className="h-4 w-4 shrink-0" />
              <span className="tm-alert-text">{pickError}</span>
              <button
                type="button"
                className="tm-iconbtn"
                onClick={() => setPickError(null)}
                aria-label={t("traffic.dismiss")}
                title={t("traffic.dismiss")}
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          )}
        </div>
      )}

      {stage === "setup" && (
        <>
          <div className="tm-source-tabs" role="tablist" aria-label={t("traffic.sourceAria")}>
            <button
              type="button"
              role="tab"
              aria-selected={source === "device"}
              className={`tm-source${source === "device" ? " on" : ""}`}
              onClick={() => {
                setSource("device");
                setCaptureError(null);
              }}
            >
              <span className="tm-source-ic">
                <Activity className="h-4 w-4" />
              </span>
              <span className="tm-source-main">
                <span className="tm-source-title">{t("traffic.sourceDevice")}</span>
                <span className="tm-source-sub">{t("traffic.sourceDeviceSub")}</span>
              </span>
              <span className={`tm-radio${source === "device" ? " on" : ""}`} aria-hidden>
                {source === "device" && <span className="tm-radio-dot" />}
              </span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={source === "file"}
              className={`tm-source${source === "file" ? " on" : ""}`}
              onClick={() => {
                setSource("file");
                setCaptureError(null);
              }}
            >
              <span className="tm-source-ic">
                <FileText className="h-4 w-4" />
              </span>
              <span className="tm-source-main">
                <span className="tm-source-title">{t("traffic.sourceFile")}</span>
                <span className="tm-source-sub">{t("traffic.sourceFileSub")}</span>
              </span>
              <span className={`tm-radio${source === "file" ? " on" : ""}`} aria-hidden>
                {source === "file" && <span className="tm-radio-dot" />}
              </span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={false}
              className="tm-source is-off"
              disabled
              title={t("traffic.sourceIpfixSoon")}
            >
              <span className="tm-source-ic">
                <Globe className="h-4 w-4" />
              </span>
              <span className="tm-source-main">
                <span className="tm-source-title">
                  {t("traffic.sourceIpfix")}
                  <span className="tm-tag tm-tag-phase">{t("traffic.phaseTwo")}</span>
                </span>
                <span className="tm-source-sub">{t("traffic.sourceIpfixSub")}</span>
              </span>
              <span className="tm-radio" aria-hidden />
            </button>
          </div>

          {isFile ? renderFileSetup() : renderDeviceSetup()}
        </>
      )}

      {stage === "waiting" && renderWaiting()}
      {stage === "running" && renderRunning()}
    </div>
  );
}
