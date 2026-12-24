import type { InstanceState } from "../bridge/tauri";
import { reportStamp } from "./diagReport";

/** 行内只给「几点几分几秒」：同一次运行内的记录不会跨天，日期在这一行是噪音。 */
export function clockStamp(ms: number): string {
  return reportStamp(ms).slice(11);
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
  out.push(
    `- handoff_waited_ms: ${state.handoff_waited_ms === null ? "none" : state.handoff_waited_ms}`,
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
  out.push("");
  return out.join("\n");
}
