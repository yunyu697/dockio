/**
 * 一条流水「叫什么」——来源、状态、动作这三个词的唯一查法。
 *
 * 此前这三件事各写各的：台账页认四种来源、趋势页与建议区各抄一份动作标签、
 * 仪表盘只认两种来源（`rule` 与 `topup` 掉进「手动」那一支，于是规则半夜自己
 * 清了 3 GB，仪表盘写着「手动 · 3 GB」）。
 *
 * 现在词从后端来（`core::entry_word` 定闭集与优先级），这里只负责查语言包：
 * 认不出的键一律说「不明」，不许顶替成某一个具体值——「手动」和「完成」都是有
 * 信息量的断言，不能拿来当默认值。
 */
import type { TFunction } from "i18next";
import type { CleanupLogEntry } from "@/bridge/tauri";

/** 来源的闭集，与后端 `core::entry_word::Source::key` 一一对应。 */
export const SOURCE_KEYS = [
  "plan",
  "topup",
  "rule",
  "manual",
  "cancelled",
  "guard",
  "unknown",
] as const;

/**
 * 状态的闭集。前四个与后端 `core::entry_word::State::key` 一致，
 * `unknown` 只用于「后端没给这个词」——状态本身在后端是四值全枚举，
 * 真出现缺项就是版本对不上，这时候说「不明」而不是猜一个。
 */
export const STATE_KEYS = [
  "done",
  "dry",
  "skipped",
  "failed",
  "running",
  "interrupted",
  "unknown",
] as const;

const SOURCE_SET: readonly string[] = SOURCE_KEYS;
const STATE_SET: readonly string[] = STATE_KEYS;

/** 目录目标的键带路径（`folder:D:\Apps`）：只显示类名的话一行行全都一样。 */
const FOLDER_PREFIX = "folder:";

/** 来源 → 界面词。`tools.clSource_*`。 */
export function sourceText(raw: string | undefined, t: TFunction): string {
  const key = raw && SOURCE_SET.includes(raw) ? raw : "unknown";
  return t(`tools.clSource_${key}`);
}

/** 状态 → 界面词。`tools.clStateDone` 这类沿用早先的键名（首字母大写）。 */
export function stateText(raw: string | undefined, t: TFunction): string {
  const key = raw && STATE_SET.includes(raw) ? raw : "unknown";
  return t(`tools.clState${key.charAt(0).toUpperCase()}${key.slice(1)}`);
}

/**
 * 动作键 → 界面词。带路径的目录目标要把路径带出来；认不出的键原样显示，
 * 「有没有这个词」只在这里判断一次。
 */
export function actionText(raw: string, t: TFunction): string {
  if (raw.startsWith(FOLDER_PREFIX)) {
    return t("tools.clAction_folderOf", { path: raw.slice(FOLDER_PREFIX.length) });
  }
  const known = t(`tools.clAction_${raw}`, { defaultValue: "" });
  return known || raw;
}

/** 台账一行的来源词：用后端给的闭集键，不从 `source` 再推一遍。 */
export function entrySourceText(row: CleanupLogEntry, t: TFunction): string {
  return sourceText(row.source_key, t);
}

/** 台账一行的状态词：同上，优先级由后端定。 */
export function entryStateText(row: CleanupLogEntry, t: TFunction): string {
  return stateText(row.state_key, t);
}

export { FOLDER_PREFIX };
