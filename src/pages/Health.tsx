import { useEffect, useState } from "react";
import {
  Activity,
  Cable,
  FolderX,
  Gauge,
  HardDrive,
  Images,
  Rocket,
  RefreshCw,
  ShieldCheck,
  Trash2,
  type LucideIcon,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { PageHeader } from "@/components/PageHeader";
import {
  formatBytes,
  relaunchElevated,
  type BootPerf,
  type HealthIssue,
} from "@/bridge/tauri";
import { useHealthStore } from "@/stores/health.store";

/**
 * 体检页。
 *
 * 这一页只做三件事：跑一次只读检查、把结论按严重度摊开、每条给一个能落地的出口。
 * 它自己不动手——清空、禁用、结束进程都在各自的页面里带着确认走，这样
 * 「体检」和「动手」永远是两件事，误点不会造成后果。
 */

/** 处置出口 → 路由。工具页统一用 `?view=` 直达那件工具。 */
const ACTION_ROUTE: Record<string, string> = {
  cleanup: "/cleanup",
  "tools-startup": "/tools?view=startup",
  "tools-ports": "/tools?view=network",
  "tools-disk": "/tools?view=diskUsage",
};

const KIND_ICON: Record<string, LucideIcon> = {
  disk_low: HardDrive,
  recycle_bin: Trash2,
  temp_files: FolderX,
  startup_dead: Rocket,
  startup_crowd: Rocket,
  port_owner_gone: Cable,
  boot_slow: Gauge,
  thumb_cache: Images,
};

/** 严重度只分三档配色：红=会出事，橙=该安排了，蓝=知道一下。 */
const SEVERITY_TILE: Record<string, string> = {
  high: "tile tile-red tile-sm",
  medium: "tile tile-amber tile-sm",
  low: "tile tile-blue tile-sm",
};

function clockOf(unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });
}

function IssueRow({
  issue,
  repeatCause = false,
}: {
  issue: HealthIssue;
  /** 同一个原因在这一屏前面已经完整说过一次（多盘同时低余量），只留一句短的。 */
  repeatCause?: boolean;
}) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const Icon = KIND_ICON[issue.kind] ?? Activity;
  const tile = SEVERITY_TILE[issue.severity] ?? SEVERITY_TILE.low;
  const route = ACTION_ROUTE[issue.action];
  // 开机账那条结论：慢应用清单可能为空（那次开机没有单独超阈值的应用），
  // 此时不能把 {top}/{topsec} 那几个占位符露在界面上。
  const detailKey =
    issue.kind === "boot_slow" && !issue.params.top
      ? `health.kind.${issue.kind}.detailShort`
      : `health.kind.${issue.kind}.detail`;

  return (
    <div
      className="flex items-start gap-4 border-t border-[color:var(--line)] px-5 py-4 first:border-t-0"
      data-health-issue={issue.kind}
      data-health-severity={issue.severity}
    >
      <div className={tile}>
        <Icon className="h-[18px] w-[18px]" strokeWidth={1.8} />
      </div>
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline gap-3">
          <span className="text-body font-medium text-primary">
            {t(`health.kind.${issue.kind}.title`, issue.params)}
          </span>
          {issue.measured_at ? (
            <span className="ml-auto shrink-0 text-caption text-tertiary">
              {t("health.readAt", { time: clockOf(issue.measured_at) })}
            </span>
          ) : null}
        </div>
        <p className="mt-1 text-callout text-secondary">
          {repeatCause ? t("health.diskLowRepeat") : t(detailKey, issue.params)}
        </p>
        {/* 已处置几项单起一行：结论里的秒数是那次开机的事实，处置情况是另一件事。 */}
        {issue.kind === "boot_slow" && issue.params.handled ? (
          <p className="mt-1 text-caption text-tertiary" data-health-handled={issue.params.handled}>
            {t("health.boot.handledNote", { count: Number(issue.params.handled) })}
          </p>
        ) : null}
      </div>
      {route ? (
        <button
          type="button"
          className="btn btn-secondary btn-sm shrink-0"
          onClick={() => navigate(route)}
        >
          {t("health.goFix")}
        </button>
      ) : null}
    </div>
  );
}

function secOf(ms: number): string {
  return (ms / 1000).toFixed(1);
}

function stampOf(iso: string): string {
  return new Date(iso).toLocaleString([], {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/** 一格读数：标签在上、数字在下，数字等宽，横排时对得齐。 */
function BootStat({ label, value, tone }: { label: string; value: string; tone?: string }) {
  return (
    <div className="flex flex-col gap-1">
      <span className="text-caption text-tertiary">{label}</span>
      <span className={`text-body font-medium tabular-nums ${tone ?? "text-primary"}`}>
        {value}
      </span>
    </div>
  );
}

/**
 * 开机耗时的参照条。
 *
 * 「86.3 秒」自己不含信息——同一台机器上 34 秒和 90 秒都出现过。所以这里画的
 * 不是装饰：每根柱子就是一次真实开机（老在左、新在右），虚线是历史中位数，
 * 右边那句判词只在历史够两次时才出现。样本不足时把「才量到几次」说出来，
 * 而不是拿一次开机冒充「平时」。
 */
function TrendRow({ boot }: { boot: BootPerf }) {
  const { t } = useTranslation();
  const trend = boot.trend;
  const ordered = [...boot.samples].reverse();
  const max = Math.max(
    1,
    ...ordered.map((s) => s.boot_ms),
    trend.boot_median_ms ?? 0,
  );
  const medianPct =
    trend.boot_median_ms === null ? null : (trend.boot_median_ms / max) * 100;

  const med = trend.boot_median_ms === null ? "—" : secOf(trend.boot_median_ms);
  const delta = Math.abs(trend.boot_delta_ms ?? 0);
  const sentence =
    trend.verdict === "insufficient"
      ? t("health.boot.trendShort", { count: trend.count })
      : trend.verdict === "slower"
        ? t("health.boot.trendSlower", { count: trend.count, med, delta: secOf(delta) })
        : trend.verdict === "faster"
          ? t("health.boot.trendFaster", { count: trend.count, med, delta: secOf(delta) })
          : t("health.boot.trendSame", { count: trend.count, med });

  const tone =
    trend.verdict === "slower"
      ? "text-[color:var(--color-warning)]"
      : trend.verdict === "faster"
        ? "text-[color:var(--color-success)]"
        : "text-secondary";

  const postDelta = trend.post_delta_ms;
  // 样本不足时连这句也收起来：「多忙了 51.4 秒」只有拿一次开机当基准才成立。
  const postKey =
    trend.verdict !== "insufficient" && postDelta !== null && Math.abs(postDelta) >= 1000
      ? postDelta > 0
        ? "health.boot.trendPostSlower"
        : "health.boot.trendPostFaster"
      : null;

  return (
    <div
      className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 border-t border-[color:var(--line)] px-5 py-3"
      data-health-trend={trend.verdict}
    >
      <div className="min-w-0">
        <div className="text-caption text-tertiary">
          {t("health.boot.trendTitle", { count: trend.count })}
        </div>
        <div className={`mt-0.5 text-caption ${tone}`} data-trend-sentence={trend.verdict}>
          {sentence}
        </div>
        {postKey ? (
          <div className="mt-0.5 text-caption text-tertiary" data-trend-post={postDelta}>
            {t(postKey, { delta: secOf(Math.abs(postDelta ?? 0)) })}
          </div>
        ) : null}
      </div>

      {/* 柱子固定 16px 宽：宽柱子像「进度条」，窄柱子才看得出是几次先后。
          底下那条细线是零点，虚线是历史中位数——两者都不带数字，是给眼睛的比例尺。 */}
      <div className="relative flex h-12 shrink-0 items-end gap-1.5 border-b border-[color:var(--color-border-strong)]">
        {medianPct !== null ? (
          <div
            className="pointer-events-none absolute -inset-x-1 border-t border-dashed opacity-60"
            style={{
              bottom: `${medianPct}%`,
              borderTopColor: "var(--color-text-tertiary)",
            }}
            data-trend-median={trend.boot_median_ms}
          />
        ) : null}
        {ordered.map((s, i) => {
          const isLatest = i === ordered.length - 1;
          return (
            <div
              key={s.at}
              className={`w-4 rounded-t-sm ${
                isLatest ? "bg-accent" : "bg-[color:var(--color-accent-line)]"
              }`}
              style={{ height: `${Math.max(8, (s.boot_ms / max) * 100)}%` }}
              title={`${stampOf(s.at)} · ${secOf(s.boot_ms)} s`}
              data-boot-bar={isLatest ? "latest" : "past"}
            />
          );
        })}
      </div>
    </div>
  );
}

/**
 * 开机账。
 *
 * 数字全部来自 Windows 自己写的诊断性能日志——和任务管理器「启动影响」
 * 同一份事实，所以这里不叫「评分」，叫「那次开机花了多久」。
 * 读不到（非管理员）时整张卡不出现，改由「没量到的项」给提权出口。
 */
function BootCard({ boot }: { boot: BootPerf }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  // 候选清单一次只摊开一行：摊开三行会把这张卡拉得比结论还长。
  const [expanded, setExpanded] = useState<string | null>(null);
  const latest = boot.samples[0];
  if (!latest) return null;

  const postTone =
    latest.post_boot_ms >= 60_000
      ? "text-[color:var(--color-danger)]"
      : latest.post_boot_ms >= 30_000
        ? "text-[color:var(--color-warning)]"
        : undefined;

  return (
    <div className="card mb-4 flex flex-col overflow-hidden" data-health-boot>
      <div className="flex items-center justify-between px-5 pt-4 pb-3">
        <span className="flex items-center gap-2 text-callout font-medium text-primary">
          <Gauge className="h-[15px] w-[15px] text-secondary" strokeWidth={1.9} />
          {t("health.boot.title")}
        </span>
        <span className="text-caption text-tertiary">
          {t("health.boot.at", { time: stampOf(latest.at) })}
        </span>
      </div>

      <div className="grid grid-cols-3 gap-4 border-t border-[color:var(--line)] px-5 py-4">
        <BootStat label={t("health.boot.total")} value={`${secOf(latest.boot_ms)} s`} />
        <BootStat
          label={t("health.boot.toDesktop")}
          value={`${secOf(latest.main_path_ms)} s`}
        />
        <BootStat
          label={t("health.boot.afterDesktop")}
          value={`${secOf(latest.post_boot_ms)} s`}
          tone={postTone}
        />
      </div>

      <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1 border-t border-[color:var(--line)] px-5 py-3">
        <span className="text-callout text-secondary">
          {t("health.boot.apps", { count: latest.startup_apps })}
        </span>
        <span className="text-caption text-tertiary">
          {t("health.boot.logonWait", { sec: secOf(latest.logon_wait_ms) })}
        </span>
      </div>

      <TrendRow boot={boot} />

      {boot.slow_apps.length > 0 ? (
        <>
          <div className="border-t border-[color:var(--line)] px-5 pt-3 pb-1 text-caption text-tertiary">
            {t("health.boot.slowTitle")}
          </div>
          {boot.slow_apps.map((app) => {
            const key = `${app.name}:${app.path}`;
            const open = expanded === key;
            const hasExit = Boolean(app.startup_id || app.task_path || app.service_name);
            const candidates = app.candidates ?? [];
            // 唯一出口、候选清单、什么都没有：三种情形给三种东西，不叠着给。
            const canList = !hasExit && candidates.length > 0;
            return (
              <div key={key} className="border-t border-[color:var(--line)]" data-health-slow-row={app.name}>
                <div
                  className="flex items-baseline gap-4 px-5 py-2.5"
                  data-health-slow={app.name}
                >
                  <span className="min-w-0 flex-1 truncate text-body text-primary" title={app.path}>
                    {app.name}
                  </span>
                  <span className="shrink-0 text-callout tabular-nums text-secondary">
                    {secOf(app.total_ms)} s
                  </span>
                  <span className="w-[132px] shrink-0 text-right text-caption text-tertiary">
                    {t("health.boot.extra", { sec: secOf(app.extra_ms) })}
                  </span>
                  {/* 处置过就标出来：这一行的秒数是处置前那次开机的，不标的话
                      用户关完回来看到同一行红字，会以为处置没生效。 */}
                  {app.deed ? (
                    <span
                      className={`chip shrink-0 ${app.deed.verdict === "kept" ? "chip-on" : ""}`}
                      data-health-deed={app.deed.verdict}
                      title={t(
                        app.deed.verdict === "pending"
                          ? "health.boot.deedPendingHint"
                          : "health.boot.deedHeldHint",
                      )}
                    >
                      {t(
                        app.deed.verdict === "pending"
                          ? "health.boot.deedPending"
                          : "health.boot.deedHeld",
                      )}
                    </span>
                  ) : null}
                  {/* 按来源给出口：自启项、计划任务、服务各去各的页；三处都认不出来
                      就列出候选让人自己认——命中多条不是「没法给出口」，是「答案不止一个」。 */}
                  {app.startup_id ? (
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm shrink-0"
                      onClick={() =>
                        navigate("/tools", { state: { view: "startup", focus: app.name } })
                      }
                      data-health-startup={app.name}
                    >
                      {t("health.boot.openStartup")}
                    </button>
                  ) : app.task_path ? (
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm shrink-0"
                      onClick={() =>
                        navigate("/tools", {
                          state: { view: "tasks", focus: app.name, focusPath: app.task_path },
                        })
                      }
                      data-health-task={app.name}
                    >
                      {t("health.boot.openTask")}
                    </button>
                  ) : app.service_name ? (
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm shrink-0"
                      onClick={() =>
                        navigate("/tools", {
                          state: { view: "processes", procTab: "service", focus: app.name },
                        })
                      }
                      data-health-service={app.name}
                    >
                      {t("health.boot.openService")}
                    </button>
                  ) : canList ? (
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm shrink-0"
                      aria-expanded={open}
                      onClick={() => setExpanded(open ? null : key)}
                      data-health-candidates={app.name}
                    >
                      {t("health.boot.candidatesTitle")}
                    </button>
                  ) : null}
                </div>
                {canList && open ? (
                  <div className="flex flex-col gap-1 bg-[color:var(--color-surface-hover)] px-5 pt-1 pb-3">
                    {candidates.map((c) => (
                      <div
                        key={`${c.kind}:${c.id}`}
                        className="flex items-baseline gap-3"
                        data-health-candidate={c.id}
                      >
                        <span
                          className="min-w-0 flex-1 truncate text-callout text-primary"
                          title={c.id}
                        >
                          {c.label}
                        </span>
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm shrink-0"
                          onClick={() =>
                            c.kind === "task"
                              ? navigate("/tools", {
                                  state: { view: "tasks", focus: app.name, focusPath: c.id },
                                })
                              : navigate("/tools", {
                                  state: { view: "processes", procTab: "service", focus: app.name },
                                })
                          }
                          data-health-open-candidate={c.id}
                        >
                          {t("health.boot.openCandidate")}
                        </button>
                      </div>
                    ))}
                    {app.candidate_total > candidates.length ? (
                      <span className="text-caption text-tertiary">
                        {t("health.boot.candidateMore", {
                          count: app.candidate_total - candidates.length,
                        })}
                      </span>
                    ) : null}
                  </div>
                ) : null}
              </div>
            );
          })}
        </>
      ) : null}
    </div>
  );
}

export function Health() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const report = useHealthStore((s) => s.report);
  const running = useHealthStore((s) => s.running);
  const error = useHealthStore((s) => s.error);
  const ranAt = useHealthStore((s) => s.ranAt);
  const run = useHealthStore((s) => s.run);

  // 首次进来自动查一次；store 里已经有单子就不再扫，切页回来看到的仍是同一份。
  useEffect(() => {
    if (!report && !running) void run();
  }, [report, running, run]);

  const issues = report?.issues ?? [];
  const unmeasured = report?.unmeasured ?? [];
  const dead = report?.startup.dead ?? [];
  const reclaimable = report?.reclaimable_bytes ?? 0;

  return (
    <div className="page">
      <PageHeader
        title={t("health.title")}
        subtitle={t("health.subtitle")}
        action={
          <button
            type="button"
            className="btn btn-accent"
            onClick={() => void run()}
            disabled={running}
          >
            <RefreshCw
              className={`h-[15px] w-[15px] ${running ? "animate-spin" : ""}`}
              strokeWidth={1.9}
            />
            {running ? t("health.running") : t("health.run")}
          </button>
        }
      />

      {error ? (
        <div className="mb-4 rounded-lg border border-[color:var(--danger-line)] bg-[color:var(--danger-soft)] px-4 py-2.5 text-callout text-[color:var(--danger)]">
          {error}
        </div>
      ) : null}

      <div className="mb-4 grid grid-cols-3 gap-4">
        <div className="card flex flex-col gap-2 px-5 py-4">
          <span className="text-caption text-tertiary">{t("health.kpi.issues")}</span>
          <span className="text-title1 font-semibold text-primary" data-health-issue-count>
            {report ? issues.length : "—"}
          </span>
        </div>
        <div className="card flex flex-col gap-2 px-5 py-4">
          <span className="text-caption text-tertiary">{t("health.kpi.reclaim")}</span>
          <span className="text-title1 font-semibold text-primary" data-health-reclaim>
            {report ? formatBytes(reclaimable) : "—"}
          </span>
        </div>
        <div className="card flex flex-col gap-2 px-5 py-4">
          <span className="text-caption text-tertiary">{t("health.kpi.startup")}</span>
          <span className="text-title1 font-semibold text-primary">
            {report ? report.startup.total : "—"}
          </span>
        </div>
      </div>

      {report && issues.length === 0 ? (
        <div className="card empty-panel mb-4" data-empty-panel>
          <div className="empty-panel-icon">
            <ShieldCheck className="h-6 w-6 text-emerald-400" strokeWidth={1.8} />
          </div>
          <div className="text-body font-medium text-primary">{t("health.empty.title")}</div>
          <p className="mt-1 max-w-[560px] text-callout text-secondary">{t("health.empty.hint")}</p>
        </div>
      ) : null}

      {issues.length > 0 ? (
        <div className="card mb-4 flex flex-col overflow-hidden" data-health-list>
          <div className="flex items-center justify-between px-5 pt-4 pb-3">
            <span className="text-callout font-medium text-primary">{t("health.listTitle")}</span>
            {ranAt ? (
              <span className="text-caption text-tertiary">
                {t("health.checkedAt", {
                  time: new Date(ranAt).toLocaleTimeString([], {
                    hour: "2-digit",
                    minute: "2-digit",
                  }),
                })}
              </span>
            ) : null}
          </div>
          {issues.map((issue, i) => (
            <IssueRow
              key={issue.id}
              issue={issue}
              // 只有「多盘低余量」会在一屏里连着出现同因结论；第 2 条起不再复述整句。
              repeatCause={
                issue.kind === "disk_low" &&
                issues.slice(0, i).some((prev) => prev.kind === "disk_low")
              }
            />
          ))}
        </div>
      ) : null}

      {report?.boot ? <BootCard boot={report.boot} /> : null}

      {unmeasured.length > 0 ? (
        <div className="card mb-4 flex flex-col gap-2 px-5 py-4" data-health-unmeasured>
          <span className="text-callout font-medium text-primary">{t("health.unmeasuredTitle")}</span>
          {unmeasured.map((row) => (
            <div key={row.key} className="flex items-center justify-between gap-4">
              <span className="text-callout text-secondary">
                {t(`health.unmeasured.${row.key}`, { defaultValue: t("health.unmeasured.other") })}
              </span>
              {row.action === "elevate" ? (
                <button
                  type="button"
                  className="btn btn-secondary btn-sm shrink-0"
                  onClick={() => {
                    // 提权副本启动成功后本进程会退出，之后的代码不用管。
                    void relaunchElevated().catch(() => {});
                  }}
                >
                  {t("health.elevateCta")}
                </button>
              ) : (
                <button
                  type="button"
                  className="btn btn-secondary btn-sm shrink-0"
                  onClick={() => navigate(ACTION_ROUTE[row.action] ?? "/cleanup")}
                >
                  {t("health.unmeasuredCta")}
                </button>
              )}
            </div>
          ))}
        </div>
      ) : null}

      <div className="card flex flex-col overflow-hidden" data-health-startup>
        <div className="flex items-center justify-between px-5 pt-4 pb-3">
          <span className="text-callout font-medium text-primary">{t("health.startup.deadTitle")}</span>
          <span className="text-caption text-tertiary">
            {report
              ? t("health.startup.summary", {
                  total: report.startup.total,
                  disabled: report.startup.disabled,
                })
              : "—"}
          </span>
        </div>
        {dead.length === 0 ? (
          <p className="border-t border-[color:var(--line)] px-5 py-3 text-callout text-secondary">
            {report ? t("health.startup.deadEmpty") : t("health.startup.needRun")}
          </p>
        ) : (
          dead.map((item) => (
            <div
              key={item.id}
              className="flex items-start gap-4 border-t border-[color:var(--line)] px-5 py-3"
              data-health-dead={item.id}
            >
              <div className="min-w-0 flex-1">
                <div className="truncate text-body text-primary">{item.name}</div>
                <div className="mt-0.5 truncate text-caption text-tertiary" title={item.command}>
                  {item.command}
                </div>
              </div>
              <button
                type="button"
                className="btn btn-secondary btn-sm shrink-0"
                onClick={() => navigate(ACTION_ROUTE["tools-startup"])}
              >
                {t("health.goFix")}
              </button>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
