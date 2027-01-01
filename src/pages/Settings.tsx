import { useEffect, useRef, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { PageHeader } from "@/components/PageHeader";
import { HelpTip } from "@/components/HelpTip";
import { Switch } from "@/components/Switch";
import { useAppStore, type ElevationMode, type Locale } from "@/stores/app.store";
import {
  getAutostart,
  getInstallScope,
  getInstanceState,
  isElevated,
  relaunchElevated,
  setAutostart,
  getBuildInfo,
  checkUpdate,
  installUpdate,
  onUpdateProgress,
  onUpdateCheckProgress,
  writeClipboardText,
  formatBytes,
  UPDATE_CHANNELS,
  type BuildInfo,
  type InstanceState,
  type InstallScope,
  type UpdateChannel,
  type UpdateCheckProgress,
  type UpdateInfo,
  type UpdateProgress,
} from "@/bridge/tauri";
import { buildInstanceReport, clockStamp, exitKindKey, originKey, spanParts } from "@/lib/instanceReport";
import i18n from "@/i18n";

/** 旧版存过 alpha/beta/rc，一律归到测试版；只认 test / stable 两个值。 */
function toUpdateChannel(v: string): UpdateChannel {
  return v === "stable" ? "stable" : "test";
}

/** 设置页这一行只给三次：再多就成日志了，要查全的去看回执。 */
const RECENT_SHOWN = 3;

/** 清单里的 `pub_date` 是 ISO-8601（UTC）。界面上要的是本机的「哪天几点」：
 *  判断清单是不是刚推的，看 GMT 字符串等于没看。 */
function formatManifestDate(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** 六张卡单页纵排时要滚过外观、语言、提权才看得到单实例，所以按「你在改什么」分段。
 *  段落在 URL 上：`#/settings?tab=instance` 可直接贴给人看。 */
const SETTINGS_SECTIONS = ["appearance", "system", "instance", "update"] as const;
type SettingsSection = (typeof SETTINGS_SECTIONS)[number];

const SECTION_LABEL: Record<SettingsSection, string> = {
  appearance: "settings.secAppearance",
  system: "settings.secSystem",
  instance: "settings.secInstance",
  update: "settings.secUpdate",
};

function toSection(raw: string | null): SettingsSection {
  return SETTINGS_SECTIONS.includes(raw as SettingsSection)
    ? (raw as SettingsSection)
    : "appearance";
}

export function Settings() {
  const { t } = useTranslation();
  const [searchParams, setSearchParams] = useSearchParams();
  const fromUrl = toSection(searchParams.get("tab"));
  // 四段常驻之后，「当前段」只决定左栏哪一条亮着、滚到哪里，不再决定谁渲染：
  // 切换式分段在宽窗口里只留两行设置项，其余全是空的。
  const [active, setActive] = useState<SettingsSection>(fromUrl);
  const initialSection = useRef(fromUrl).current;
  const bodyRef = useRef<HTMLDivElement>(null);

  const scrollToSection = (key: SettingsSection) => {
    document.getElementById(`settings-${key}`)?.scrollIntoView({ block: "start" });
  };

  const gotoSection = (next: SettingsSection) => {
    const params = new URLSearchParams(searchParams);
    // 第一段是默认段，不留参数：地址栏干净，返回时也不会多出一条历史。
    if (next === "appearance") params.delete("tab");
    else params.set("tab", next);
    setSearchParams(params, { replace: true });
    setActive(next);
    scrollToSection(next);
  };
  const { theme, locale, elevation, settings, patchPreference } = useAppStore();
  const [scope, setScope] = useState<InstallScope | null>(null);
  // 真实提权状态（token 里有没有提权），不是用户偏好。
  const [elevatedNow, setElevatedNow] = useState<boolean | null>(null);
  // The persisted flag is a mirror; the OS entry is the source of truth.
  const [autostartOn, setAutostartOn] = useState<boolean | null>(null);
  // 单实例闸门的状态：这一份是不是唯一的那个、本次运行合并过几次重复启动。
  const [instance, setInstance] = useState<InstanceState | null>(null);
  // 「复制诊断」的结果只留 2 秒：按钮自己是回执，不需要第二行字。
  const [copied, setCopied] = useState<"ok" | "fail" | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [restartPrompt, setRestartPrompt] = useState(false);

  // ---- 更新通道 ----
  const [build, setBuild] = useState<BuildInfo | null>(null);
  // null = 还没选过，跟随当前构建所在的通道。
  const [pickedChannel, setPickedChannel] = useState<UpdateChannel | null>(null);
  const [checking, setChecking] = useState(false);
  const [found, setFound] = useState<UpdateInfo | null>(null);
  const [checked, setChecked] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState<UpdateProgress | null>(null);
  // 失败句记三样：给人看的一句、给排查的原文、以及下一步该走哪个按钮。
  // 检查失败下一步是「重试检查」，下载断了下一步是「重新下载」——同一句「重试」
  // 会把人指到错的按钮上。
  const [updateError, setUpdateError] = useState<{
    text: string;
    raw: string;
    retry: "check" | "install";
  } | null>(null);
  // 检查更新的阶段与耗时：null = 没在检查。后端每 500 ms 交一次心跳。
  const [checkPhase, setCheckPhase] = useState<UpdateCheckProgress["phase"] | null>(null);
  const [checkElapsed, setCheckElapsed] = useState(0);

  const storedChannel = settings?.update_channel
    ? toUpdateChannel(settings.update_channel)
    : null;
  const activeChannel: UpdateChannel =
    pickedChannel ?? storedChannel ?? build?.channel ?? "test";

  useEffect(() => {
    void getInstallScope()
      .then(setScope)
      .catch(() => undefined);
    void isElevated()
      .then(setElevatedNow)
      .catch(() => setElevatedNow(null));
    void getAutostart()
      .then((s) => setAutostartOn(s.enabled))
      .catch(() => setAutostartOn(false));
    void getInstanceState()
      .then(setInstance)
      .catch(() => setInstance(null));
    void getBuildInfo()
      .then(setBuild)
      .catch(() => undefined);
  }, []);

  // 深链（#/settings?tab=instance）进来直接落到那一段。只认第一次：
  // 之后滚动只看位置，不再回头改写地址。
  useEffect(() => {
    if (initialSection === "appearance") return undefined;
    const id = window.setTimeout(() => scrollToSection(initialSection), 60);
    return () => window.clearTimeout(id);
  }, [initialSection]);

  // 滚动时点亮「最靠上、且已经越过页签条底边的那一段」，让页签和眼前的内容对得上。
  useEffect(() => {
    const scroller = bodyRef.current?.closest(".app-main");
    if (!scroller) return undefined;
    const onScroll = () => {
      // 阈值必须跟着吸顶页签走，不能是个写死的数：段首靠 scroll-margin-top（56）停在
      // 页签下方约 35 px，阈值比它小的话，点「系统」跳过去之后滚动事件会把高亮判回
      // 「外观」——页签上亮着的那一段不是你正在看的那一段。
      const tabsBottom =
        (document.querySelector(".settings-tabs-wrap")?.getBoundingClientRect().bottom ?? 0) + 40;
      let current: SettingsSection = "appearance";
      for (const key of SETTINGS_SECTIONS) {
        const el = document.getElementById(`settings-${key}`);
        if (el && el.getBoundingClientRect().top <= tabsBottom) current = key;
      }
      setActive((prev) => (prev === current ? prev : current));
    };
    scroller.addEventListener("scroll", onScroll, { passive: true });
    return () => scroller.removeEventListener("scroll", onScroll);
  }, []);

  // 下载进度由后端主动推；安装器接管后进程会重启，这层监听随窗口一起消失。
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void onUpdateProgress(setProgress).then((fn) => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, []);

  // 检查更新的心跳：只认 connecting / slow，done 只表示这一轮收口（耗时留着给失败句）。
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void onUpdateCheckProgress((ev) => {
      if (ev.phase === "done") {
        setCheckElapsed(ev.elapsed_ms);
        return;
      }
      setCheckPhase(ev.phase);
      setCheckElapsed(ev.elapsed_ms);
    }).then((fn) => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, []);

  const switchLocale = (l: Locale) => {
    void patchPreference({ locale: l });
    i18n.changeLanguage(l);
  };

  const toggleAutostart = async (next: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await setAutostart(next);
      setAutostartOn(next);
      await patchPreference({ autostart: next });
    } catch (e) {
      setError(t("settings.autostartFailed", { error: String(e) }));
      // Re-read the real state so the switch never claims a change that failed.
      try {
        const actual = await getAutostart();
        setAutostartOn(actual.enabled);
      } catch {
        setAutostartOn(false);
      }
    } finally {
      setBusy(false);
    }
  };

  const chooseElevation = async (mode: ElevationMode) => {
    if (mode === elevation) return;
    await patchPreference({ elevation: mode });
    setError(null);
    setRestartPrompt(true);
  };

  const applyElevation = async () => {
    setBusy(true);
    try {
      // On success the process exits here; a dismissed UAC prompt returns and
      // leaves this instance running with its old privileges.
      const result = await relaunchElevated();
      if (!result.elevated) {
        setError(t("settings.elevationDeclined"));
        setRestartPrompt(false);
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const chooseChannel = (next: UpdateChannel) => {
    setPickedChannel(next);
    void patchPreference({ update_channel: next });
    // 换了通道，上一轮的结果就不再适用。
    setFound(null);
    setChecked(false);
    setProgress(null);
    setUpdateError(null);
  };

  // 插件原文（含 reqwest / URL / JSON 细节）对用户没有意义，只留作兜底：
  // 认得的码各给一句「发生了什么 + 下一步能做什么」，并指出下一步该点哪个按钮。
  const describeUpdateError = (
    e: unknown,
  ): { text: string; raw: string; retry: "check" | "install" } => {
    const raw = String(e);
    const check = (text: string) => ({ text, raw, retry: "check" as const });
    if (raw.includes("update_timeout")) return check(t("settings.updateTimeout"));
    if (raw.includes("update_offline")) return check(t("settings.updateOffline"));
    if (raw.includes("update_manifest_missing")) return check(t("settings.updateManifestMissing"));
    // 通道自己出问题：update_channel_busy:<状态码> / update_channel_status:<状态码>。
    // 这两条要和「还没发到这个版本」分开说，否则用户会去催发布，而真正该做的是等一会儿。
    if (raw.startsWith("update_channel_busy:")) {
      const status = raw.split(":", 2)[1];
      return check(t("settings.updateChannelBusy", { status }));
    }
    if (raw.startsWith("update_channel_status:")) {
      const status = raw.split(":", 2)[1];
      return check(t("settings.updateChannelStatus", { status }));
    }
    if (raw.includes("update_manifest_bad")) return check(t("settings.updateManifestBad"));
    // 下载断点：update_failed_download:<已下字节>:<总字节|0>:<插件原文>。
    // 三段定死、其余全归原文（原文自己带冒号），所以只切前三刀。
    if (raw.startsWith("update_failed_download:")) {
      const head = raw.split(":", 3);
      const done = Number(head[1]) || 0;
      const total = Number(head[2]) || 0;
      const text =
        total > 0
          ? t("settings.updateDownloadBroken", {
              done: formatBytes(done),
              total: formatBytes(total),
              percent: Math.min(100, Math.round((done / total) * 100)),
            })
          : t("settings.updateDownloadBrokenNoTotal", { done: formatBytes(done) });
      return { text, raw, retry: "install" };
    }
    return check(t("settings.updateFailed", { error: raw.replace(/^update_failed:/, "") }));
  };

  const runCheck = async () => {
    setChecking(true);
    setUpdateError(null);
    setFound(null);
    setChecked(false);
    setCheckPhase("connecting");
    setCheckElapsed(0);
    try {
      const info = await checkUpdate(activeChannel);
      setFound(info);
      setChecked(true);
    } catch (e) {
      setUpdateError(describeUpdateError(e));
    } finally {
      setChecking(false);
      setCheckPhase(null);
    }
  };

  const runInstall = async () => {
    setInstalling(true);
    setUpdateError(null);
    setProgress(null);
    try {
      // 成功时安装器接管并重启进程，走不到下面；返回即代表中途失败或已是最新。
      await installUpdate(activeChannel);
      setInstalling(false);
      setChecked(false);
    } catch (e) {
      // 失败也要留住最后一次进度：断点与总量就在那条进度里。
      setUpdateError(describeUpdateError(e));
      setInstalling(false);
    }
  };
  const downloadedPct =
    progress && progress.total && progress.total > 0
      ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100))
      : null;

  // 距今多久：只给三档，够判断「刚才点的」还是「一小时前开机自启的」。
  const ago = (ms: number) => {
    if (ms < 60_000) return t("settings.instanceAgoSec", { n: Math.max(1, Math.round(ms / 1000)) });
    if (ms < 3_600_000) return t("settings.instanceAgoMin", { n: Math.round(ms / 60_000) });
    return t("settings.instanceAgoHour", { n: Math.round(ms / 3_600_000) });
  };

  // 摊开的回执说得清「刚才」，说不清「这半天」：要交给别人看时点这里。
  const copyInstanceReport = async () => {
    if (!instance) return;
    try {
      await writeClipboardText(buildInstanceReport(instance, build?.version ?? ""));
      setCopied("ok");
    } catch {
      setCopied("fail");
    }
    window.setTimeout(() => setCopied(null), 2000);
  };

  return (
    <div className="page">
      <PageHeader title={t("settings.title")} />

      {/* 四段仍在一页里常驻，页签只回答「跳到哪一段」。
          用一条吸顶的顶部页签替掉左侧 180px 纵栏：纵栏在宽窗口里除了把正文往右
          推 180px 之外没多出一个入口，滚到第二屏还看不见；横排页签吸在顶上，
          滚到哪一段都能当场改主意，宽度也全还给内容。 */}
      <div className="settings-tabs-wrap">
        <nav className="settings-tabs" aria-label={t("settings.sections")} data-settings-tabs="1">
          {SETTINGS_SECTIONS.map((key) => (
            <button
              key={key}
              type="button"
              onClick={() => gotoSection(key)}
              aria-current={active === key ? "page" : undefined}
              data-settings-section={key}
              className={`settings-tab ${active === key ? "settings-tab-on" : ""}`}
            >
              {t(SECTION_LABEL[key])}
            </button>
          ))}
        </nav>
      </div>

      <div className="settings-body" ref={bodyRef}>
        <section
          id="settings-appearance"
          data-settings-block="appearance"
          className="settings-block"
        >
          <h2 className="settings-block-title">{t(SECTION_LABEL.appearance)}</h2>
          {/* 2.10.0 之前这一段是一张长条卡、两个字段行竖排，窗口一宽右侧整片空着。
              现在「一个问题一张卡」，两列并排（窄窗自动收成一列）。 */}
          <div className="settings-grid">
          <div className="card">
            <div className="field-row">
              <div className="field-label">{t("settings.theme")}</div>
              <div className="field-value">
                <div className="seg">
                  {(["dark", "light", "system"] as const).map((m) => (
                    <button
                      key={m}
                      onClick={() => void patchPreference({ theme: m })}
                      className={`seg-item ${theme === m ? "seg-item-on" : ""}`}
                    >
                      {t(`settings.theme${m[0].toUpperCase()}${m.slice(1)}`)}
                    </button>
                  ))}
                </div>
              </div>
            </div>
          </div>

          <div className="card">
            <div className="field-row">
              <div className="field-label">{t("settings.language")}</div>
              <div className="field-value">
                <div className="seg">
                  <button
                    onClick={() => switchLocale("zh-CN")}
                    className={`seg-item ${locale === "zh-CN" ? "seg-item-on" : ""}`}
                  >
                    简体中文
                  </button>
                  <button
                    onClick={() => switchLocale("en-US")}
                    className={`seg-item ${locale === "en-US" ? "seg-item-on" : ""}`}
                  >
                    English
                  </button>
                </div>
              </div>
            </div>
          </div>
        </div>
        </section>

        <section
          id="settings-system"
          data-settings-block="system"
          className="settings-block"
        >
          <h2 className="settings-block-title">{t(SECTION_LABEL.system)}</h2>
          {/* 「系统行为」段原本是提权卡 + 自启卡：两张卡各自带一张 16px 标题，
              而左栏已经写着段名。现在按「一个问题一张卡」排：范围与自启各占半列，
              提权那张内容最多（两档单选 + 当前事实 + 重启提示），跨整行。
              范围读不到也留这张卡（显示「—」）：否则半列空一格，比没有信息更像坏掉。 */}
        <div className="settings-grid">
            <div className="card">
            <div className="field-row">
              <div className="field-label">{t("settings.scope")}</div>
              <div className="field-value">
                {scope ? (
                  <>
                    <div className="flex items-center gap-1.5">
                      <div className="text-body text-primary">
                        {scope.kind === "machine"
                          ? t("settings.scopeMachine")
                          : scope.kind === "user"
                            ? t("settings.scopeUser")
                            : t("settings.scopePortable")}
                      </div>
                      <HelpTip
                        text={
                          scope.kind === "machine"
                            ? t("settings.scopeHintMachine")
                            : scope.kind === "user"
                              ? t("settings.scopeHintUser")
                              : t("settings.scopeHintPortable")
                        }
                      />
                    </div>
                  </>
                ) : (
                  <div className="text-body text-tertiary">—</div>
                )}
              </div>
            </div>
            </div>

          <div className="card">
            <div className="field-row">
              <div className="field-label flex items-center gap-1.5">
                <span>{t("settings.autostart")}</span>
                <HelpTip text={t("settings.autostartHint")} />
              </div>
              <div className="field-value flex items-center justify-end gap-3">
                <Switch
                  checked={autostartOn ?? false}
                  onChange={(v) => void toggleAutostart(v)}
                  disabled={busy || autostartOn === null}
                  label={t("settings.autostart")}
                />
              </div>
            </div>
          </div>

          <div className="card settings-card-wide">
          <div className="field-row">
            <div className="field-label">{t("settings.elevation")}</div>
            <div className="field-value">
              <div className="space-y-2.5 text-body text-primary">
                <label className="flex cursor-pointer items-center gap-2.5">
                  <input
                    type="radio"
                    name="elevation"
                    checked={elevation === "uac"}
                    onChange={() => void chooseElevation("uac")}
                    disabled={busy}
                    className="h-4 w-4 accent-accent"
                  />
                  {t("settings.elevationDefault")}
                </label>
                <label className="flex cursor-pointer items-center gap-2.5">
                  <input
                    type="radio"
                    name="elevation"
                    checked={elevation === "elevated"}
                    onChange={() => void chooseElevation("elevated")}
                    disabled={busy}
                    className="h-4 w-4 accent-accent"
                  />
                  {t("settings.elevationElevated")}
                </label>
              </div>
              {/* 偏好 ≠ 事实：单选只是「想怎么跑」，这里如实报当前进程有没有提权。 */}
              {elevatedNow !== null && (
                <div className="mt-2.5 flex items-center gap-1.5 text-footnote">
                  <span className="text-secondary">{t("settings.elevationNow")}</span>
                  <span
                    className={`inline-flex items-center gap-1.5 ${elevatedNow ? "text-success" : "text-secondary"}`}
                  >
                    <span
                      className={`h-1.5 w-1.5 rounded-full ${elevatedNow ? "bg-success" : "bg-white/25"}`}
                    />
                    {elevatedNow ? t("settings.elevationNowYes") : t("settings.elevationNowNo")}
                  </span>
                </div>
              )}
              {elevatedNow === false && elevation === "elevated" && (
                <div className="mt-1.5 text-caption text-secondary">
                  {t("settings.elevationMismatch")}
                </div>
              )}
              {restartPrompt && (
                <div className="mt-3 flex flex-wrap items-center gap-2 rounded-md bg-surface-hover px-3 py-2.5">
                  <span className="text-footnote text-secondary">{t("settings.elevationRestart")}</span>
                  <button className="btn-accent btn-sm" onClick={() => void applyElevation()} disabled={busy}>
                    {t("settings.elevationRestartNow")}
                  </button>
                  <button
                    className="btn-ghost btn-sm"
                    onClick={() => setRestartPrompt(false)}
                    disabled={busy}
                  >
                    {t("settings.elevationLater")}
                  </button>
                </div>
              )}
            </div>
          </div>
          </div>
        </div>
        </section>

        {/* 单实例：不是开关，是事实。重复启动走的是合并，界面只报「开没开、合了几次」。
            这一卡带若干行事实（最近合并、上次运行、启动来源、端点），跨整行不挤。 */}
        <section
          id="settings-instance"
          data-settings-block="instance"
          className="settings-block"
        >
          <h2 className="settings-block-title">{t(SECTION_LABEL.instance)}</h2>
        <div className="settings-grid">
        <div className="card settings-card-wide" data-single-instance={instance?.primary ? "1" : "0"}>
          <div className="flex items-center justify-between gap-3">
            <div className="min-w-0">
              <div className="flex items-center gap-1.5">
                <span className="text-body text-primary">{t("settings.singleInstance")}</span>
                <HelpTip text={t("settings.singleInstanceHint")} />
              </div>
              <div className="mt-1 flex items-center gap-1.5 text-footnote text-secondary">
                <span
                  className={`h-1.5 w-1.5 rounded-full ${instance?.primary ? "bg-success" : "bg-white/25"}`}
                />
                {t("settings.singleInstanceOnly")}
              </div>
            </div>
            <div
              className="shrink-0 text-footnote text-secondary"
              data-instance-merged={instance?.merged ?? 0}
            >
              {instance === null
                ? "—"
                : instance.merged > 0
                  ? t("settings.singleInstanceMerged", { count: instance.merged })
                  : t("settings.singleInstanceQuiet")}
            </div>
          </div>
          {/* 最近三次：只报来源与距今，够回答「刚才那一下到底进没进来」。 */}
          {instance && instance.recent.length > 0 && (
            <div
              className="mt-2 flex flex-wrap gap-x-3 gap-y-1 text-footnote text-tertiary"
              data-instance-recent={instance.recent.length}
            >
              {instance.recent.slice(0, RECENT_SHOWN).map((record) => (
                <span key={record.seq} data-merge-source={record.source}>
                  {t(
                    record.source === "login" ? "settings.instanceSrcLogin" : "settings.instanceSrcUser",
                  )}{" "}
                  · {ago(record.ago_ms)}
                </span>
              ))}
            </div>
          )}
          {/* 上次运行那一笔：关机前是不是也被合并过，只有盘上的流水说得清。 */}
          {instance && (
            <div
              className="mt-2 text-footnote text-tertiary"
              data-instance-prev={
                instance.previous ? instance.previous.records.length : "none"
              }
            >
              {instance.previous === null
                ? t("settings.instancePrevEmpty")
                : `${t("settings.instancePrevRun")} · ${clockStamp(instance.previous.started_ms)} · ${
                    instance.previous.records.length > 0
                      ? t("settings.instancePrevMerged", { count: instance.previous.records.length })
                      : t("settings.singleInstanceQuietPrev")
                  } · ${
                    instance.previous.ended
                      ? t(exitKindKey(instance.previous.ended.kind))
                      : t("settings.instanceExitUnknown")
                  }${
                    instance.previous.duration_ms === null
                      ? ""
                      : ` · ${t("settings.instanceSpanLabel")} ${t(
                          spanParts(instance.previous.duration_ms).key,
                          { n: spanParts(instance.previous.duration_ms).n },
                        )}`
                  }`}
            </div>
          )}
          {/* 这一份是谁拉起来的、一周被拉起几次：合并数说不清「它怎么老是自己出来」。 */}
          {instance && (
            <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-footnote text-tertiary">
              <span data-instance-origin={instance.origin ?? "none"}>
                {t("settings.instanceOriginLabel")} ·{" "}
                {instance.origin === null ? "—" : t(originKey(instance.origin))}
              </span>
              <span data-instance-origins7d={instance.origins_total}>
                {instance.origins_total === 0
                  ? t("settings.instanceOriginsNone")
                  : t("settings.instanceOrigins7d", { count: instance.origins_total })}
              </span>
              {instance.origins.map((row) => (
                <span key={row.source} data-origin-source={row.source} className="text-secondary">
                  {t(originKey(row.source))} {row.count}
                </span>
              ))}
            </div>
          )}
          {/* 静默失败与端点残留：「点了没反应」过去只能靠猜，这两句是它唯一的账。
              都没有时整行不出现——空着的一行只会让人以为哪里坏了。 */}
          {instance &&
            (instance.unreached_7d > 0 || instance.inherited_endpoint.state !== "none") && (
            <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-footnote text-tertiary">
              {instance.unreached_7d > 0 && (
                <span data-instance-unreached={instance.unreached_7d}>
                  {t("settings.instanceUnreached", { count: instance.unreached_7d })}
                  {instance.unreached_last_ms !== null
                    ? ` · ${clockStamp(instance.unreached_last_ms)}`
                    : ""}
                </span>
              )}
              {instance.inherited_endpoint.state === "orphan" && (
                <span data-instance-endpoint="orphan">{t("settings.instanceEndpointOrphan")}</span>
              )}
              {instance.inherited_endpoint.state === "live" && (
                <span data-instance-endpoint="live">
                  {t("settings.instanceEndpointLive", { pid: instance.inherited_endpoint.pid })}
                </span>
              )}
            </div>
          )}
          {/* 摊开的回执说得清「刚才」，说不清「这半天」：要交给别人看时从这里复制全量。 */}
          <div className="mt-2 flex items-center gap-2">
            <button
              className="btn-ghost btn-sm"
              data-instance-report-copy
              disabled={!instance}
              onClick={() => void copyInstanceReport()}
            >
              {t("settings.instanceCopyReport")}
            </button>
            {copied && (
              <span className="text-footnote text-tertiary" data-instance-report-copied={copied}>
                {t(copied === "ok" ? "settings.instanceCopied" : "settings.instanceCopyFailed")}
              </span>
            )}
          </div>
        </div>
        </div>
        </section>

        <section
          id="settings-update"
          data-settings-block="update"
          className="settings-block"
        >
          <h2 className="settings-block-title">{t(SECTION_LABEL.update)}</h2>
        <div className="settings-grid">
        <div className="card settings-card-wide">
          <div className="field-row">
            <div className="field-label flex items-center gap-1.5">
              <span>{t("settings.updateChannel")}</span>
              <HelpTip text={`${t("settings.updateChannelHint")} ${t("settings.updateNote")}`} />
            </div>
            <div className="field-value">
              <div className="flex flex-wrap items-center gap-2">
                <div className="chipbar">
                  {UPDATE_CHANNELS.map((c) => (
                    <button
                      key={c}
                      onClick={() => chooseChannel(c)}
                      disabled={checking || installing}
                      className={`chip ${activeChannel === c ? "chip-on" : ""}`}
                    >
                      {t(`settings.channel${c[0].toUpperCase()}${c.slice(1)}`)}
                    </button>
                  ))}
                </div>
                {build && (
                  <span className="font-mono text-footnote text-tertiary">v{build.version}</span>
                )}
              </div>
            </div>
          </div>

          {found && (
            <div className="mt-3 rounded-md bg-surface-hover px-3 py-2.5">
              <div className="text-body text-primary">
                {t("settings.updateAvailable", { version: found.version })}
              </div>
              {/* 只报版本号看不出清单新旧：发布只做一半时，「发现 5.5.0」可能是
                  三天前的旧清单。发布时间给到分钟，够判断是不是刚推的。 */}
              {found.date && (
                <div
                  className="mt-1 text-footnote text-tertiary"
                  data-update-manifest-date={found.date}
                >
                  {t("settings.updateManifestDate", { date: formatManifestDate(found.date) })}
                </div>
              )}
              {found.notes && (
                <div className="mt-1 max-h-32 overflow-y-auto whitespace-pre-line text-footnote text-secondary">
                  {found.notes}
                </div>
              )}
              <button
                className="btn-accent btn-sm mt-2"
                onClick={() => void runInstall()}
                disabled={installing}
              >
                {installing ? t("settings.updateInstalling") : t("settings.updateInstall")}
              </button>
            </div>
          )}

          {/* 断了也留着这条：进度条停在哪，就是断点在哪。只消失不解释，
              用户会以为是界面出错。 */}
          {(installing || (updateError && progress)) && (
            <div className="mt-3">
              <div className="text-footnote text-secondary">
                {progress?.phase === "installing"
                  ? t("settings.updateInstalling")
                  : t("settings.updateDownloading", {
                      percent: downloadedPct ?? "—",
                      done: formatBytes(progress?.downloaded ?? 0),
                      total: progress?.total ? formatBytes(progress.total) : "?",
                    })}
              </div>
              <div className="mt-1.5 h-1.5 w-full overflow-hidden rounded-full bg-sidebar">
                <div
                  className="h-full rounded-full bg-accent transition-[width] duration-200"
                  style={{ width: `${downloadedPct ?? 8}%` }}
                />
              </div>
            </div>
          )}

          {updateError && (
            <div
              className="mt-2 flex flex-wrap items-center gap-2"
              data-update-error={updateError.text}
              data-update-error-raw={updateError.raw}
            >
              <span className="text-footnote text-danger">{updateError.text}</span>
              <button
                className="btn-ghost btn-sm"
                onClick={() => void (updateError.retry === "install" ? runInstall() : runCheck())}
                disabled={checking || installing}
              >
                {updateError.retry === "install"
                  ? t("settings.updateDownloadRetry")
                  : t("settings.updateRetry")}
              </button>
            </div>
          )}

          {/* 检查/安装是这一段唯一的动作，落在卡底与字段行用一条 hairline 分开：
              它不回答「设成什么」，只回答「现在去问一次」。 */}
          <div className="card-actions">
            {checking && (
              <span
                className="mr-auto self-center text-footnote text-secondary"
                data-update-check-phase={checkPhase ?? ""}
                data-update-check-elapsed={checkElapsed}
              >
                {checkPhase === "slow"
                  ? t("settings.updateSlow", { sec: Math.max(1, Math.round(checkElapsed / 1000)) })
                  : t("settings.updateConnecting", {
                      sec: Math.max(0, Math.round(checkElapsed / 1000)),
                    })}
              </span>
            )}
            {checked && !found && (
              <span className="mr-auto self-center text-footnote text-secondary">
                {t("settings.updateUpToDate")}
              </span>
            )}
            <button
              className="btn-secondary btn-sm"
              onClick={() => void runCheck()}
              disabled={checking || installing}
            >
              {checking ? t("settings.updateChecking") : t("settings.updateCheck")}
            </button>
          </div>
        </div>
        </div>
        </section>

        {error && <div className="text-footnote text-danger">{error}</div>}
      </div>
    </div>
  );
}