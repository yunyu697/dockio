import type { InstanceState, LaunchSourceName } from "../bridge/tauri";
import { reportStamp } from "./diagReport";

/** 行内只给「几点几分几秒」：同一次运行内的记录不会跨天，日期在这一行是噪音。 */
export function clockStamp(ms: number): string {
  return reportStamp(ms).slice(11);
}

/**
 * 「上次怎么结束的」对应的双语键。回执、设置页、诊断共用这一处映射——
 * 三处各写一套三元表达式，早晚会有一处漏掉新结局。
 */
export function exitKindKey(kind: "normal" | "update" | "elevated" | "panic"): string {
  if (kind === "normal") return "settings.instanceExitNormal";
  if (kind === "update") return "settings.instanceExitUpdate";
  if (kind === "panic") return "settings.instanceExitPanic";
  return "settings.instanceExitElevated";
}

/** 「跑了多久」：切成秒/分/小时三档，超过一天按小时给——这里不需要更细的单位。 */
export function spanParts(ms: number): { key: string; n: number } {
  if (ms < 60_000) return { key: "settings.instanceSpanSec", n: Math.max(1, Math.round(ms / 1000)) };
  if (ms < 3_600_000) return { key: "settings.instanceSpanMin", n: Math.round(ms / 60_000) };
  return { key: "settings.instanceSpanHour", n: Math.round(ms / 3_600_000) };
}

/**
 * 「这一份是谁拉起来的」对应的双语键。设置页、回执、诊断三处共用一处映射——
 * 各写一套 switch，加第五种来源时必有一处漏掉。
 */
export function originKey(kind: LaunchSourceName): string {
  if (kind === "boot") return "settings.instanceOriginBoot";
  if (kind === "update") return "settings.instanceOriginUpdate";
  if (kind === "elevated") return "settings.instanceOriginElevated";
  return "settings.instanceOriginManual";
}

/**
 * 「复制诊断」要的那一段文本。
 *
 * 刻意写成 `key=value` 的英文块而不是中文句子：这段东西是拿去贴给别人看的，
 * 能被搜索、能跨语言读，比读起来顺口更重要；人看的那一屏在界面上已经有了。
 * 最近的记录全给（最多 10 条），不按界面的三次截断——复制就是为了要全。
 */
export function buildInstanceReport(state: InstanceState, appVersion: string): string {
  const out: string[] = [];
  out.push("# Dockio single-instance diagnostics", "");
  out.push(`- version: ${appVersion || "unknown"}`);
  out.push(`- primary: ${state.primary}`);
  out.push(`- merged: ${state.merged}`);
  out.push(`- burst_10m: ${state.burst}`);
  // 这一份是怎么起来的、一周被拉起几次：光看 merged 分不出「被点开」和「被系统拉起」。
  out.push(`- origin: ${state.origin ?? "none"}`);
  out.push(
    `- origins_7d: ${state.origins_total}` +
      (state.origins.length === 0
        ? ""
        : ` (${state.origins.map((row) => `${row.source}=${row.count}`).join(" ")})`),
  );
  out.push(
    `- handoff_waited_ms: ${state.handoff_waited_ms === null ? "none" : state.handoff_waited_ms}`,
  );
  // 端点接管与静默失败：这两行是「点了图标却没弹窗」唯一能查的地方。
  const inherited = state.inherited_endpoint;
  out.push(
    `- inherited_endpoint: ${inherited.state}` +
      (inherited.state === "none" ? "" : ` (pid=${inherited.pid} port=${inherited.port})`),
  );
  out.push(
    `- unreached_7d: ${state.unreached_7d}` +
      (state.unreached_last_ms === null
        ? ""
        : ` last=${reportStamp(state.unreached_last_ms)}`),
  );
  out.push("", `## recent (${state.recent.length}, newest first)`, "");
  if (state.recent.length === 0) {
    out.push("- none");
  } else {
    for (const record of state.recent) {
      const ago = Math.round(record.ago_ms / 1000);
      out.push(
        `- #${record.seq} source=${record.source} raised=${record.raised} ` +
          `at=${reportStamp(record.at_ms)} ago=${ago}s`,
      );
    }
  }
  // 上次运行那一段：要判断「是不是一关机就丢」只能靠它。
  out.push("", `## previous run`, "");
  if (state.previous === null) {
    out.push("- none");
  } else {
    out.push(`- started=${reportStamp(state.previous.started_ms)}`);
    out.push(`- merges=${state.previous.records.length}`);
    out.push(
      state.previous.ended === null
        ? "- last_exit=none"
        : `- last_exit=${state.previous.ended.kind} at=${reportStamp(state.previous.ended.at_ms)}`,
    );
    out.push(
      state.previous.duration_ms === null
        ? "- duration_ms=none"
        : `- duration_ms=${state.previous.duration_ms}`,
    );
    for (const record of state.previous.records) {
      out.push(
        `- source=${record.source} raised=${record.raised} at=${reportStamp(record.at_ms)}`,
      );
    }
  }
  out.push("");
  return out.join("\n");
}
