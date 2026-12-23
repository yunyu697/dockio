#!/usr/bin/env node
/**
 * 占位符门禁：**全项目只认一种洞**。
 *
 * 起因：`src/i18n/index.ts` 把 i18next 的 prefix/suffix 设成 `{` / `}`，而两个
 * 语言文件里还留着 432 处 `{{name}}`。i18next 的单花括号正则匹配不到双花括号，
 * 这些句子在界面上是**原样输出**的——`近 {{days}} 天` 就这么一路发到线上。
 * 文案里出现花括号没人会当成 bug 去查，只能靠门禁拦。
 *
 * 三条判据：
 * 1. 不许出现 `{{`：双花括号一律视为写错。
 * 2. 每个 `{name}` 必须是合法洞名（字母开头、只含字母数字下划线），不允许有空洞 `{}`。
 * 3. 两侧语言文件的洞名集合必须一致：一侧多出来的洞，说明另一侧那句话漏了参数，
 *    运行时会渲染成「—」。
 */

const fs = require("fs");
const path = require("path");

const root = path.resolve(__dirname, "..");
const files = ["src/i18n/locales/zh-CN.ts", "src/i18n/locales/en-US.ts"];

const HOLE = /\{([A-Za-z_][A-Za-z0-9_]*)\}/g;
/** 判「这一坨是不是合法洞」要用不带 g 的版本：带 g 的 test 会残留 lastIndex。 */
const HOLE_ONE = /^\{[A-Za-z_][A-Za-z0-9_]*\}$/;
/** 任何花括号都要能被洞名正则吃掉，剩下的就算野生花括号。 */
const ANY_BRACE = /\{[^{}]*\}/g;

/** 把 `key: "…"` 里的字符串体抠出来，只看文案，不看键名与注释。 */
function stringsOf(src) {
  const out = [];
  // 单行形式：`key: "…",`
  const single = /:\s*"((?:[^"\\]|\\.)*)"/g;
  let m;
  while ((m = single.exec(src))) out.push(m[1]);
  // 折行形式：`key:` 换行后 `"…"`
  const wrapped = /:\s*\n\s*"((?:[^"\\]|\\.)*)"/g;
  while ((m = wrapped.exec(src))) out.push(m[1]);
  return out;
}

let fail = 0;
const report = (msg) => {
  console.log(`  ✗ ${msg}`);
  fail += 1;
};

const holes = {};

for (const rel of files) {
  const src = fs.readFileSync(path.join(root, rel), "utf8");
  const name = path.basename(rel);

  if (src.includes("{{")) {
    const at = src.slice(0, src.indexOf("{{")).split("\n").length;
    report(`${name}:${at} 出现双花括号「{{」——全项目只认单花括号 {name}`);
  }

  const set = new Set();
  for (const body of stringsOf(src)) {
    const braces = body.match(ANY_BRACE) || [];
    const bad = braces.filter((b) => !HOLE_ONE.test(b));
    if (bad.length) {
      report(`${name}: 文案里有不成洞的花括号 ${JSON.stringify(bad.slice(0, 3))}`);
    }
    for (const hit of body.match(HOLE) || []) set.add(hit.slice(1, -1));
  }
  holes[name] = set;
  console.log(`${name}: 洞名 ${set.size} 个`);
}

const [zh, en] = [holes["zh-CN.ts"], holes["en-US.ts"]];
const onlyZh = [...zh].filter((n) => !en.has(n));
const onlyEn = [...en].filter((n) => !zh.has(n));
if (onlyZh.length) report(`只有中文用到的洞：${onlyZh.join(", ")}（英文那句漏了参数）`);
if (onlyEn.length) report(`只有英文用到的洞：${onlyEn.join(", ")}（中文那句漏了参数）`);

if (fail) {
  console.log(`\n门禁红：${fail} 处占位符问题`);
  process.exit(1);
}
console.log("\n门禁绿：全部单花括号，两侧洞名一致");
