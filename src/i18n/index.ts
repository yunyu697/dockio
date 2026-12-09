import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import { zhCN } from "./locales/zh-CN";
import { enUS } from "./locales/en-US";

export const locales = [
  { code: "zh-CN", label: "简体中文" },
  { code: "en-US", label: "English" },
] as const;

i18n.use(initReactI18next).init({
  resources: {
    "zh-CN": { translation: zhCN },
    "en-US": { translation: enUS },
  },
  fallbackLng: "zh-CN",
  supportedLngs: ["zh-CN", "en-US"],
  // Copy uses single-brace placeholders ({count}); i18next defaults to
  // double braces, which used to print the raw token at runtime.
  interpolation: { escapeValue: false, prefix: "{", suffix: "}" },
});

export default i18n;
