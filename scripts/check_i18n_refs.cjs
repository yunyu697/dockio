/**
 * 双语键的三向检查（批 BO 起；批 CD 把「孤立键白名单」换成「带出处的声明」）。
 *
 * 旧版本只查 `t("tools.*")` 一个命名空间：monitor / settings / cleanup 这些段的键，正反两个
 * 方向都没人看。孤立键就是这样漏掉的 —— 5.4.3 重排风扇弹窗右栏时删掉了唯一引用
 * `monitor.fan.curveDragHint` 的那一行，键还在两个语言包里，gate 全绿，界面上却再没有
 * 「图上能拖」这句话。
 *
 * 现在做三件事：
 *   1. 正向：代码里**所有** `t("字面量")` 的键，必须在 zh / en 两侧都存在。
 *   2. 单侧：两个语言包的叶子键集合必须一致。
 *   3. 反向：语言包里有、代码里从没用过字面量引用的键（孤立键），必须被
 *      `scripts/i18n-dynamic.txt` 里的一条声明覆盖。
 *
 * 反向为什么要有声明文件：合法用法会把键名放进常量、模板或函数返回值
 * （`const key = \`monitor.fan.reason.${code}\`` 之后再 `t(key)`、行数据里放 `labelKey`），
 * 静态解析看不到这些引用。批 BO 的做法是一份孤立键白名单，谁都能往里塞、看不出「凭什么这条算合法」；
 * 批 CC 清掉 28 条真死键后，批 CD 把剩下的 68 条按产生方式归成 17 组，每组都要写出处文件。
 *
 * 声明有三道闸，任一条不过都红：
 *   a. 声明里的模式必须真的出现在它写的那份源码里（声明一个源码里没有的前缀 = 凭空造豁免）。
 *   b. 每个模式当前覆盖的条数必须等于声明条数：多一条说明有新的死键被宽前缀盖住，
 *      少一条说明键删了而声明没改。
 *   c. 语言包里的每条孤立键都必须被某条声明覆盖，否则算未声明孤立键。
 */
const fs = require("fs");
const cp = require("child_process");

const DECL = "scripts/i18n-dynamic.txt";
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

// 声明行：<模式> <条数> <出处文件> — <这条模式怎么产生键>
const decls = fs.existsSync(DECL)
  ? fs
      .readFileSync(DECL, "utf8")
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter((s) => s && !s.startsWith("#"))
      .map((line) => {
        const m = line.match(/^(\S+)\s+(\d+)\s+(\S+)/);
        if (!m) return { bad: line };
        const pattern = m[1];
        return { pattern, isPrefix: pattern.endsWith("."), count: Number(m[2]), src: m[3] };
      })
  : [];

// 模式按「字符串前缀」匹配（结尾那个点是给人看的，匹配时去掉）：
//   `settings.sec` 要能匹配 `settings.secAppearance`——键名不是按点分层的。
// 最长匹配优先：`cleanup.` 与更具体的前缀同时命中时，归给更具体的那条。
function claim(key) {
  let best = null;
  for (const d of decls) {
    if (d.bad) continue;
    const p = d.pattern.replace(/\.$/, "");
    if ((key === p || key.startsWith(p)) && (!best || p.length > best.p.length)) best = { d, p };
  }
  return best ? best.d : null;
}

const problems = [];
for (const d of decls) {
  if (d.bad) {
    problems.push("声明行格式不对（要「模式 条数 出处」）：" + d.bad);
    continue;
  }
  const literal = d.pattern.replace(/\.$/, "");
  if (!fs.existsSync(d.src)) {
    problems.push("声明指向的源码不存在：" + d.pattern + " → " + d.src);
  } else if (!fs.readFileSync(d.src, "utf8").includes(literal)) {
    problems.push("声明的前缀在源码里找不到：" + d.pattern + " 不在 " + d.src);
  }
}

const owned = new Map(decls.filter((d) => !d.bad).map((d) => [d, []]));
const fresh = [];
for (const k of orphans) {
  const d = claim(k);
  if (!d || d.bad) fresh.push(k);
  else owned.get(d).push(k);
}
for (const [d, keys] of owned) {
  if (keys.length > d.count) {
    problems.push(
      "声明条数不够：" +
        d.pattern +
        " 声明 " +
        d.count +
        " 条、实际 " +
        keys.length +
        " 条（多出来的是新出现的死键，别拿宽前缀盖住）",
    );
  } else if (keys.length < d.count) {
    problems.push(
      "声明条数过多：" +
        d.pattern +
        " 声明 " +
        d.count +
        " 条、实际 " +
        keys.length +
        " 条（键删了，声明该跟着改）",
    );
  }
}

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
  console.log("未声明孤立键（语言包里有、代码从没引用、声明里也没有）：" + fresh.length);
  for (const k of fresh) console.log("  " + k);
  console.log("  要么把它用回去，要么删掉；确认是「键名存在变量/模板里」的合法用法，再写进 " + DECL);
}
if (problems.length) {
  bad = true;
  for (const p of problems) console.log(p);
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
    " 个（全部有声明覆盖，共 " +
    decls.length +
    " 条声明）",
);
