import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import { zhCN } from "./locales/zh-CN";
import { enUS } from "./locales/en-US";

export const locales = [
  { code: "zh-CN", label: "简体中文" },
  { code: "en-US", label: "English" },
] as const;

/**
 * 洞里没值就填一个「—」，绝不把洞名漏到界面上。
 *
 * i18next 缺参数时的默认行为是**原样保留** `{now}`，于是文案里会冒出花括号。
 * 这个后处理把没被替换掉的洞统一填成「—」：界面上看到破折号，说明「这个数不存在」，
 * 与「这个数是 0」是两回事（门槛没配 ≠ 门槛是 0 B）。同一个洞只 warn 一次，
 * 漏参在控制台里一眼能数清楚，也不会把日志刷爆。
 */
const holes: string[] = [];
const warned = new Set<string>();

i18n.use({
  type: "postProcessor",
  name: "fill-missing-holes",
  process: (value: unknown, key: string, options: Record<string, unknown>) => {
    if (typeof value !== "string") return value;
    return value.replace(/\{([A-Za-z_][A-Za-z0-9_]*)\}/g, (hole: string, name: string) => {
      if (options && Object.prototype.hasOwnProperty.call(options, name)) return hole;
      holes.push(`${key}.${name}`);
      if (!warned.has(key)) {
        warned.add(key);
        console.warn(`[i18n] ${key} 缺参数 ${name}，已显示「—」`);
      }
      return "—";
    });
  },
});

/** 这次启动以来漏过参数的洞（`键.洞名`），去重。只给排查用。 */
export const missingHoles = () => Array.from(new Set(holes));

i18n.use(initReactI18next).init({
  resources: {
    "zh-CN": { translation: zhCN },
    "en-US": { translation: enUS },
  },
  fallbackLng: "zh-CN",
  supportedLngs: ["zh-CN", "en-US"],
  // **全项目只认一种洞：单花括号 `{name}`。**
  //
  // 这里曾被设成 `{` 而语言文件里还有 216 处 `{{name}}`——i18next 的单花括号
  // 正则匹配不到 `{{name}}`，于是那些句子把 `{{days}}` 原样端到了界面上，一次
  // 也没被替换过。归一之后由 `scripts/check_i18n_placeholders.cjs` 关卡：
  // 谁再写双花括号，门禁直接红。
  interpolation: { escapeValue: false, prefix: "{", suffix: "}" },
  postProcess: ["fill-missing-holes"],
});

export default i18n;
