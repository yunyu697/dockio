import type { DiagnosticsReport, NetdiagProbe } from "../bridge/tauri";

/**
 * 诊断页的两块纯逻辑搬家到这里，界面与导出报告共用同一份判断：
 * 结论优先级、回归判定、折叠阈值。以前它们写在页面里，导出时再抄一遍就等于
 * 允许「界面说没变慢、报告说变慢」这种自相矛盾，所以只留一份。
 */
export type Translate = (key: string, options?: Record<string, unknown>) => string;

const TARGET_KEYS = ["gateway", "github", "microsoft", "cloudflare", "baidu", "loopback"];
const ERROR_KINDS = ["dns", "empty", "connect", "icmp", "http", "invalid"];

/** 目标名与失败分类都是后端给的稳定键，界面语言换掉也只有这里跟着换。 */
export function targetLabel(name: string, t: Translate): string {
  return t(`tools.netdiagTarget.${TARGET_KEYS.includes(name) ? name : "github"}`);
}

export function errorLabel(kind: string | null, t: Translate): string {
  return t(`tools.netdiagErr.${kind && ERROR_KINDS.includes(kind) ? kind : "other"}`);
}

/**
 * 哪一层断了是这一页的全部意义，所以只回一个 i18n 键，正文由调用方决定。
 * 由内向外判：回环断了好比「连自己都不通」，外面几行再绿也没有意义。
 */
export function diagVerdictKey(report: DiagnosticsReport | null): string {
  if (!report) return "tools.netdiagEmpty";
  const loopback = report.probes.find((p) => p.name === "loopback");
  if (loopback && !loopback.ok) return "tools.netdiagVerdictLocal";
  const gatewayProbe = report.probes.find((p) => p.name === "gateway");
  if (gatewayProbe && !gatewayProbe.ok) return "tools.netdiagVerdictLan";
  const named = report.probes.filter((p) => p.dns_ms !== null);
  if (named.length > 0 && named.every((p) => p.addresses.length === 0))
    return "tools.netdiagVerdictDns";
  if (report.egress.ip === null) return "tools.netdiagVerdictEgress";
  if (report.probes.some((p) => !p.ok)) return "tools.netdiagVerdictPartial";
  return "tools.netdiagVerdictOk";
}

export interface RegressionItem {
  key: string;
  label: string;
  text: string;
  failed: boolean;
}

/**
 * 修复动作的 id 与后端 `netdiag::repair::ACTIONS` 一一对应。这里只存 id，
 * 命令行在后端，界面拿不到也就不可能被改成别的命令。
 */
export const REPAIR_IDS = ["flush_dns", "register_dns", "renew_dhcp", "reset_winsock"] as const;
export type RepairId = (typeof REPAIR_IDS)[number];

/** 会先断网再恢复、或需要重启的动作，界面必须二次确认。 */
export const REPAIR_RISKY: readonly RepairId[] = ["renew_dhcp", "reset_winsock"];

/**
 * 按这一轮诊断给出该修哪几层。两层同时坏时两层都列——DNS 坏了不等于网关没坏，
 * 早先的「else if」会让「网关不通」这种最该续租的情况反而只拿到清缓存。
 * 顺序固定按代价从小到大（与后端 ACTIONS 同序），会断网的排在后面。
 * 没有失败就返回空数组：把「没坏」也列成待修行，等于教人乱点。
 */
export function repairPlan(report: DiagnosticsReport | null): RepairId[] {
  if (!report) return [];
  const failed = report.probes.filter((p) => !p.ok);
  const dnsBroken = failed.some((p) => p.error_kind === "dns" || p.error_kind === "empty");
  const lanBroken = failed.some((p) => p.name === "gateway");
  const egressBroken = report.egress.ip === null;
  if (failed.length === 0 && !egressBroken) return [];

  const wanted = new Set<RepairId>();
  if (dnsBroken) {
    wanted.add("flush_dns");
    wanted.add("register_dns");
  }
  if (lanBroken) wanted.add("renew_dhcp");
  // 站点/出口不通但 DNS 与网关都正常：先清缓存（最轻），再看要不要升级。
  if (!dnsBroken && !lanBroken) wanted.add("flush_dns");
  // 大面积失败才升级到重置 Winsock：它会断网并要求重启，不能当第一手。
  if (failed.length >= 3) wanted.add("reset_winsock");
  return REPAIR_IDS.filter((id) => wanted.has(id));
}

/** 只报两类退化：上轮可达这轮不通、连接耗时涨了 15 ms 且涨了 25% 以上。 */
export function slowdownOf(
  probe: NetdiagProbe,
  previous: DiagnosticsReport | null,
): number | null {
  const prev = previous?.probes.find((q) => q.name === probe.name && q.host === probe.host);
  if (!prev || !prev.ok || !probe.ok) return null;
  if (prev.connect_ms === null || probe.connect_ms === null) return null;
  const delta = probe.connect_ms - prev.connect_ms;
  // 噪声地板：不到 15 ms、或不到上轮的 25%，都算抖动，不写成「变慢」。
  if (delta < 15 || delta < prev.connect_ms * 0.25) return null;
  return delta;
}

export function regressionItems(
  report: DiagnosticsReport,
  previous: DiagnosticsReport | null,
  t: Translate,
): RegressionItem[] {
  if (!previous) return [];
  return report.probes.flatMap((probe): RegressionItem[] => {
    const prev = previous.probes.find((q) => q.name === probe.name && q.host === probe.host);
    if (!prev) return [];
    if (prev.ok && !probe.ok) {
      return [
        {
          key: `${probe.name}-fail`,
          label: targetLabel(probe.name, t),
          text: t("tools.netdiagNowFailing"),
          failed: true,
        },
      ];
    }
    const delta = slowdownOf(probe, previous);
    return delta === null
      ? []
      : [
          {
            key: `${probe.name}-slow`,
            label: targetLabel(probe.name, t),
            text: `+${delta} ms`,
            failed: false,
          },
        ];
  });
}

/**
 * 全线断掉时，六行一模一样的「本次不通」只是噪音：失败超过两条折成一句，
 * 变慢超过三条也只列前三条——这一行是提要，不是明细。
 */
export function regressionLines(
  report: DiagnosticsReport,
  previous: DiagnosticsReport | null,
  t: Translate,
): RegressionItem[] {
  const items = regressionItems(report, previous, t);
  const fails = items.filter((r) => r.failed);
  const slows = items.filter((r) => !r.failed);
  const head: RegressionItem[] =
    fails.length > 2
      ? [
          {
            key: "fails",
            label: "",
            text: t("tools.netdiagFailingMany", { count: fails.length }),
            failed: true,
          },
        ]
      : fails;
  const shownSlows = slows.slice(0, 3);
  const out = [...head, ...shownSlows];
  if (slows.length > shownSlows.length) {
    out.push({
      key: "more",
      label: "",
      text: t("tools.netdiagMore", { count: slows.length - shownSlows.length }),
      failed: false,
    });
  }
  return out;
}

const pad = (n: number) => String(n).padStart(2, "0");

/** 报告里的时间要能脱离本机读：固定 `YYYY-MM-DD HH:MM:SS`，不跟系统区域格式走。 */
export function reportStamp(ms: number): string {
  const d = new Date(ms);
  return (
    `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ` +
    `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
  );
}

/** 默认文件名带采集时间：同一天的几次导出不会互相覆盖。 */
export function reportFileName(ms: number): string {
  const d = new Date(ms);
  return `dockio-netdiag-${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}-${pad(
    d.getHours(),
  )}${pad(d.getMinutes())}${pad(d.getSeconds())}.md`;
}

/** 表格单元里不能有裸竖线和换行，否则一行数据会把整张表挤歪。 */
const cell = (text: string) => text.replace(/\r?\n/g, " ").replace(/\|/g, "\\|").trim();

const latency = (value: number | null) => (value === null ? "—" : `${value} ms`);

function addressCell(probe: NetdiagProbe): string {
  // ICMP 行（网关）的「解析地址」就是它自己的主机地址，再抄一遍只是重复。
  if (probe.kind === "icmp" || probe.addresses.length === 0) return "—";
  const head = probe.addresses.slice(0, 2).join("<br>");
  return probe.addresses.length > 2 ? `${head}<br>+${probe.addresses.length - 2}` : head;
}

export interface ReportInput {
  report: DiagnosticsReport;
  previous: DiagnosticsReport | null;
  appVersion: string;
  t: Translate;
}

/**
 * 导出一份能直接贴进工单或发给别人的 Markdown 报告。
 *
 * 只写「这次采到了什么」，不写建议——报告会被单独阅读，越配方越容易被当成结论；
 * 原始错误文本照抄，译文只出现在分类词上，方便别人搜索原文。
 */
export function buildDiagReport({ report, previous, appVersion, t }: ReportInput): string {
  const out: string[] = [];
  out.push(`# ${t("tools.netdiagReportTitle")}`, "");
  // 标点也别写死在代码里：全角冒号 / 括号带进英文报告就是一眼机器翻译。
  out.push(`- ${t("tools.netdiagReportCheckedAt", { at: reportStamp(report.checked_at_ms) })}`);
  // 结论句本身就以「结论：」开头（界面直接铺一整句），这里不再加一层标签，
  // 否则报告里会出现「结论：结论：……」。
  out.push(`- ${t(diagVerdictKey(report))}`);
  out.push("");

  out.push(`## ${t("tools.netdiagReportOverview")}`, "");
  out.push(`| ${t("tools.netdiagReportColItem")} | ${t("tools.netdiagReportColValue")} |`);
  out.push("| --- | --- |");
  out.push(
    `| ${t("tools.netdiagGateway")} | ${cell(report.gateway ?? t("tools.netdiagGatewayNone"))} |`,
  );
  out.push(
    `| ${t("tools.netdiagEgress")} | ${cell(
      report.egress.ip
        ? t("tools.netdiagReportEgressLine", {
            ip: report.egress.ip,
            source: report.egress.source,
          })
        : t("tools.netdiagReportEgressFailLine", {
            detail: report.egress.error
              ? `${errorLabel(report.egress.error_kind, t)} · ${report.egress.error}`
              : errorLabel(report.egress.error_kind, t),
          }),
    )} |`,
  );
  if (report.egress.attempts.length > 0) {
    out.push(
      `| ${t("tools.netdiagReportChain")} | ${cell(report.egress.attempts.join(" → "))} |`,
    );
  }
  out.push("");

  out.push(`## ${t("tools.netdiagReportTargets")}`, "");
  out.push(
    `| ${t("tools.netdiagColTarget")} | ${t("tools.netdiagReportColHost")} | ${t(
      "tools.netdiagColAddress",
    )} | ${t("tools.netdiagColDns")} | ${t("tools.netdiagColConnect")} | ${t(
      "tools.netdiagColResult",
    )} |`,
  );
  out.push("| --- | --- | --- | --- | --- | --- |");
  for (const probe of report.probes) {
    // ICMP 行没有端口，写成「192.168.1.1:0」会被当成一个真的端口。
    const host = probe.kind === "icmp" ? probe.host : `${probe.host}:${probe.port}`;
    out.push(
      `| ${cell(targetLabel(probe.name, t))} | ${cell(host)} | ${addressCell(probe)} | ${latency(
        probe.dns_ms,
      )} | ${latency(probe.connect_ms)} | ${
        probe.ok ? t("tools.netdiagOk") : t("tools.netdiagFail")
      } |`,
    );
  }
  out.push("");

  const failures = report.probes.filter((p) => !p.ok);
  if (failures.length > 0) {
    out.push(`## ${t("tools.netdiagReportFailures")}`, "");
    out.push(
      `| ${t("tools.netdiagColTarget")} | ${t("tools.netdiagReportColClass")} | ${t(
        "tools.netdiagReportColRaw",
      )} |`,
    );
    out.push("| --- | --- | --- |");
    for (const probe of failures) {
      out.push(
        `| ${cell(targetLabel(probe.name, t))} | ${cell(
          errorLabel(probe.error_kind, t),
        )} | ${cell(probe.error ?? "—")} |`,
      );
    }
    out.push("");
  }

  if (previous) {
    out.push(
      `## ${t("tools.netdiagReportCompare", { at: reportStamp(previous.checked_at_ms) })}`,
      "",
    );
    const lines = regressionLines(report, previous, t);
    if (lines.length === 0) {
      out.push(`- ${t("tools.netdiagCompareSame")}`);
    } else {
      for (const line of lines) {
        out.push(`- ${line.label ? `${line.label}：` : ""}${line.text}`);
      }
    }
    out.push("");
  }

  out.push(
    "---",
    appVersion
      ? t("tools.netdiagReportFooter", { version: appVersion })
      : t("tools.netdiagReportFooterBare"),
    "",
  );
  return out.join("\n");
}
