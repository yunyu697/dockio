import type { Say } from "../bridge/tauri";

/** 一句话的三种格式化出口：日期、字节、多久。语言相关的进位留给调用方。 */
export interface SayFormat {
  date: (unix: number) => string;
  bytes: (bytes: number) => string;
  /** 只给「平静期还剩多久」用，单位词由各页按语言给；不给就照秒数原样插。 */
  span?: (secs: number) => string;
}

type Translate = (key: string, params?: Record<string, unknown>) => string;

/**
 * 参数名决定怎么格式化——**这是与后端的约定**，不是各页的偏好：
 * `at` / `when` 是时刻，`size` / `avg` / `now` / `threshold` / `used` / `gap` /
 * `held` 是字节，`wait` 是秒，`age` 是天。名混了就会把字节说成日期，所以只在
 * `core::say` / `core::why` 里定名。
 *
 * `avg` 必须算字节：结论句里「每轮平均 {avg}」原来由界面自己 `formatBytes` 好再
 * 塞进去，搬到后端给原始数之后，漏掉这条就会把「11.8 MB」写成「12345678」。
 */
const AS_DATE = new Set(["at", "when"]);
const AS_BYTES = new Set(["size", "avg", "now", "threshold", "used", "gap", "held"]);
const AS_SPAN = new Set(["wait"]);

/**
 * 把后端给的一句话翻译成人话。
 *
 * 句子由后端选（`core::say`）：哪一档说哪句话是判据，写在渲染层就会三页各一套、
 * 改档位要改三处。这里只做两件事——按参数名格式化、交给 i18n 插值。
 * 后端没给句子时返回空串，界面不要自己兜一句假话。
 */
export function sayText(
  say: Say | null | undefined,
  t: Translate,
  fmt: SayFormat,
): string {
  if (!say || !say.key) return "";
  const params: Record<string, string | number> = {};
  for (const [name, value] of Object.entries(say.params ?? {})) {
    if (AS_DATE.has(name)) params[name] = fmt.date(value);
    else if (AS_BYTES.has(name)) params[name] = fmt.bytes(value);
    else if (AS_SPAN.has(name)) params[name] = fmt.span ? fmt.span(value) : value;
    else params[name] = value;
  }
  return t(say.key, params);
}
