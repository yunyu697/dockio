/**
 * 处置回执的语气 → 颜色。
 *
 * 语气由后端 `core::receipt_tone` 一处给出（从回执刻度推，档位不另排），
 * 界面这里只认四档配色。此前体检页、规则页、计划页各自配一套：同一个
 * 「动了手没删到」三页都标黄，可「到期没动」在规则页标黄、在计划页标红，
 * 「成了」在规则页还是中性灰——同一件事三种颜色，颜色本身就成了一条判据，
 * 看哪个页面都得重新学一遍。
 */

/** 语气 → 文字色 class。`mute` 与 `wait` 同色：没有回执和在等，都不抢注意力。 */
export const TONE_CLASS: Record<string, string> = {
  ok: "text-success",
  wait: "text-tertiary",
  warn: "text-warning",
  bad: "text-danger",
  mute: "text-tertiary",
};

/** 后端没给语气（老回执、空回执）时按「不抢注意力」处理，绝不染成故障色。 */
export function toneClass(tone?: string | null): string {
  return (tone && TONE_CLASS[tone]) || "text-tertiary";
}
