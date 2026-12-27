/**
 * 双语键的三向检查（批 BO 起）。
 *
 * 旧版本只查 `t("tools.*")` 一个命名空间：monitor / settings / cleanup 这些段的键，正反两个
 * 方向都没人看。孤立键就是这样漏掉的 —— 5.4.3 重排风扇弹窗右栏时删掉了唯一引用
 * `monitor.fan.curveDragHint` 的那一行，键还在两个语言包里，gate 全绿，界面上却再没有
 * 「图上能拖」这句话。
 *
 * 现在做三件事：
 *   1. 正向：代码里**所有** `t("字面量")` 的键，必须在 zh / en 两侧都存在。
 *   2. 单侧：两个语言包的叶子键集合必须一致。
 *   3. 反向：语言包里有、代码里从没用过字面量引用的键（孤立键），与基线比对；
 *      新增孤立键即红，基线内的放过。
 *
 * 反向为什么用基线而不是直接判红：大量合法用法把键名存在常量或模板里
 * （`const key = \`monitor.fan.reason.${code}\`` 之后再 `t(key)`、`scopeKey: "cleanup.scopeX"`），
 * 静态解析看不到这些引用。直接判红会天天误报，只好把存量孤立键钉成基线，
 * 让「新出现的孤立」变成一件会红的事。基线里已删除的键不报错，只在输出里提一句。
 */
const fs = require("fs");
const cp = require("child_process");

const BASELINE = "scripts/i18n-orphans.baseline.txt";
const ZH = "src/i18n/locales/zh-CN.ts";
const EN = "src/i18n/locales/en-US.ts";

function loadLocale(file) {
  const text = fs.readFileSync(file, "utf8");
  const start = text.indexOf("{", text.indexOf("export const"));
  const end = text.lastIndexOf("}");
  // 语言包是纯字面量对象，直接求值比逐行解析可靠：同键写一行、值里含冒号都不会漏取。
  return new Function("return " + text.slice(start, end + 1))();
}

function leaves(obj, prefix = "", out = []) {
  for (const [k, v] of Object.entries(obj)) {
    const p = prefix ? prefix + "." + k : k;
    if (v && typeof v === "object") leaves(v, p, out);
    else out.push(p);
  }
  return out;
}

const zh = leaves(loadLocale(ZH));
const en = leaves(loadLocale(EN));
const zhs = new Set(zh);
const ens = new Set(en);

const files = cp
  .execSync("git ls-files src", { encoding: "utf8" })
  .trim()
  .split("\n")
  .filter((f) => /\.tsx?$/.test(f) && !f.includes("i18n/locales/"));

const used = new Set();
const dynPrefixes = new Set();
for (const f of files) {
  const t = fs.readFileSync(f, "utf8");
  for (const m of t.matchAll(/\bt\(\s*"([^"]+)"/g)) used.add(m[1]);
  for (const m of t.matchAll(/\bt\(\s*'([^']+)'/g)) used.add(m[1]);
  for (const m of t.matchAll(/\bt\(\s*"([^"]+)\."\s*\+/g)) dynPrefixes.add(m[1]);
  for (const m of t.matchAll(/\bt\(\s*`([^`$]*)\$\{/g)) dynPrefixes.add(m[1].replace(/\.$/, ""));
}

const missing = [...used].filter((k) => !zhs.has(k) || !ens.has(k)).sort();
const zhOnly = zh.filter((k) => !ens.has(k)).sort();
const enOnly = en.filter((k) => !zhs.has(k)).sort();
const isDyn = (k) => [...dynPrefixes].some((p) => k === p || k.startsWith(p + "."));
const orphans = zh.filter((k) => !used.has(k) && !isDyn(k)).sort();

const baseline = fs.existsSync(BASELINE)
  ? fs
      .readFileSync(BASELINE, "utf8")
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter((s) => s && !s.startsWith("#"))
  : [];
const baseSet = new Set(baseline);
const fresh = orphans.filter((k) => !baseSet.has(k));
const stale = baseline.filter((k) => !orphans.includes(k));

let bad = false;
if (missing.length) {
  bad = true;
  console.log("缺键（代码用了、语言包没有）：" + missing.length);
  for (const k of missing) console.log("  " + k);
}
if (zhOnly.length || enOnly.length) {
  bad = true;
  console.log("单侧键（两个语言包不一致）：zh-only " + zhOnly.length + " / en-only " + enOnly.length);
  for (const k of [...zhOnly, ...enOnly]) console.log("  " + k);
}
if (fresh.length) {
  bad = true;
  console.log("新增孤立键（语言包里有、代码从没引用）：" + fresh.length);
  for (const k of fresh) console.log("  " + k);
  console.log("  要么把它用回去，要么删掉；确认是「键名存在变量/模板里」的合法用法，再写进 " + BASELINE);
}
// 基线腐烂也要红（批 CC）：基线里留着一行已经不存在的键，说明有人删了键却没删基线行。
// 过去只打一句「基线可清理」，没人看，基线就这样越攒越像真的（BN3 的键删掉后还挂在里面）。
if (stale.length) {
  bad = true;
  console.log("基线里已消失的键（语言包里没了、基线还留着）：" + stale.length);
  for (const k of stale) console.log("  " + k);
  console.log("  删键时把 " + BASELINE + " 里对应那行一起删掉。");
}

if (bad) {
  console.log("i18n:check 红");
  process.exit(1);
}
console.log(
  "i18n 绿：叶子键 zh " +
    zh.length +
    " / en " +
    en.length +
    "，代码引用 " +
    used.size +
    " 个，缺键 0，单侧 0，孤立 " +
    orphans.length +
    " 个（全部在基线内），基线里已消失 " +
    stale.length +
    " 个"
);
if (stale.length) console.log("基线可清理：" + stale.join(", "));
