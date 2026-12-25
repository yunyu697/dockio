import { useEffect } from "react";
import {
  Activity,
  Cable,
  FolderX,
  HardDrive,
  Rocket,
  RefreshCw,
  ShieldCheck,
  Trash2,
  type LucideIcon,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { PageHeader } from "@/components/PageHeader";
import { formatBytes, type HealthIssue } from "@/bridge/tauri";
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

function IssueRow({ issue }: { issue: HealthIssue }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const Icon = KIND_ICON[issue.kind] ?? Activity;
  const tile = SEVERITY_TILE[issue.severity] ?? SEVERITY_TILE.low;
  const route = ACTION_ROUTE[issue.action];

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
          {t(`health.kind.${issue.kind}.detail`, issue.params)}
        </p>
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
          {issues.map((issue) => (
            <IssueRow key={issue.id} issue={issue} />
          ))}
        </div>
      ) : null}

      {unmeasured.length > 0 ? (
        <div className="card mb-4 flex flex-col gap-2 px-5 py-4" data-health-unmeasured>
          <span className="text-callout font-medium text-primary">{t("health.unmeasuredTitle")}</span>
          {unmeasured.map((row) => (
            <div key={row.key} className="flex items-center justify-between gap-4">
              <span className="text-callout text-secondary">
                {t(`health.unmeasured.${row.key}`, { defaultValue: t("health.unmeasured.other") })}
              </span>
              <button
                type="button"
                className="btn btn-secondary btn-sm shrink-0"
                onClick={() => navigate(ACTION_ROUTE[row.action] ?? "/cleanup")}
              >
                {t("health.unmeasuredCta")}
              </button>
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
