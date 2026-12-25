#!/usr/bin/env node
/**
 * 工具卡描述的词条覆盖闸门。
 *
 * 为什么单独一条：网格卡的描述是 `t(`tools.desc.${entry.key}`)` 拼出来的，
 * key 只存在于 toolsCatalog.ts 里，i18n 引用扫描根本看不到它——
 * 2026-12-25 机侧截图就撞到「系统占用」卡片把 `tools.desc.systemJunk` 原样打在界面上。
 * 静态扫描发现不了这种动态拼接，只能拿目录表去对词条。
 *
 * 判据：TOOLS 里每个 key，必须在两个 locale 的 `tools.desc` 里各有一条非空字符串。
 */
const fs = require("fs");
const path = require("path");

const root = process.argv[2] || ".";
const catPath = path.join(root, "src/lib/toolsCatalog.ts");
const locales = [
  ["zh-CN", path.join(root, "src/i18n/locales/zh-CN.ts")],
  ["en-US", path.join(root, "src/i18n/locales/en-US.ts")],
];

function read(p) {
  if (!fs.existsSync(p)) {
    console.error(`FAIL 缺少文件：${p}`);
    process.exit(1);
  }
  return fs.readFileSync(p, "utf8");
}

// TOOLS 条目形如 { key: "largeFiles", view: ..., icon: ..., group: "cleanup" }
const catSrc = read(catPath);
const entryKeys = [...catSrc.matchAll(/\{\s*key:\s*"([A-Za-z0-9_]+)"/g)].map((m) => m[1]);
if (entryKeys.length === 0) {
  console.error("FAIL toolsCatalog.ts 里没抓到任何 key（正则失效？）");
  process.exit(1);
}

/** 取 `desc: { ... }` 这一层（花括号配平，避免截到下一个兄弟段） */
function descBlock(src, file) {
  const at = src.indexOf("    desc: {");
  if (at < 0) {
    console.error(`FAIL ${file} 里找不到 tools.desc 段`);
    process.exit(1);
  }
  const open = src.indexOf("{", at);
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}") {
      depth--;
      if (depth === 0) return src.slice(open + 1, i);
    }
  }
  console.error(`FAIL ${file} 的 tools.desc 段没有闭合`);
  process.exit(1);
}

/** 词条表：key → 值（只收这一层的标量，注释与嵌套对象不收） */
function entries(block) {
  const map = new Map();
  for (const line of block.split(/\r?\n/)) {
    const m = line.match(/^\s+([A-Za-z0-9_]+):\s*(?:"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)')\s*,?\s*$/);
    if (m) map.set(m[1], (m[2] ?? m[3] ?? "").trim());
  }
  return map;
}

let bad = 0;
for (const [tag, file] of locales) {
  const map = entries(descBlock(read(file), file));
  const missing = entryKeys.filter((k) => !map.has(k));
  const empty = entryKeys.filter((k) => map.has(k) && map.get(k).length === 0);
  console.log(`${tag}: tools.desc ${map.size} 条，目录 ${entryKeys.length} 个`);
  if (missing.length) {
    console.error(`  FAIL ${tag} 缺词条：${missing.join(", ")}`);
    bad++;
  }
  if (empty.length) {
    console.error(`  FAIL ${tag} 空词条：${empty.join(", ")}`);
    bad++;
  }
}

if (bad) {
  console.error(`tools.desc 覆盖：${bad} 项不通过`);
  process.exit(1);
}
console.log(`OK tools.desc 覆盖 ${entryKeys.length} 个工具 × 2 语言`);
