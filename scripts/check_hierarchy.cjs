#!/usr/bin/env node
/*
 * 层级门禁（2.10.0）
 *
 * design-spec §10.3 的三条层级判据以前只写在文档里，靠人记得住。这个脚本把它们
 * 里能静态判的两条做成闸门，另加一条端口表几何：
 *
 *   R1 选中态不许借主按钮：`? "btn-accent" : "btn-secondary|btn-ghost"` 是「多选一」
 *      的写法，选中那档会拿到渐变底+投影，读起来像「这几个都是要执行的动作」。
 *      枚举档位应进底槽（`.seg` / `.chipbar`），选中态用 `.seg-item-on` / `.chip-on`。
 *      注意：`? "btn-accent" : "btn-danger"` 是「启用 / 停止」这一个动作的两种脸，
 *      合法，不在本规则内。
 *
 *   R2 底槽不许手写：`rounded-lg border border-border p-0.5` 是 `.chipbar` / `.seg`
 *      的定义体，散在调用点就会出现「这个槽 2px 内距、那个 3px」的漂移。
 *
 *   R3 端口表地址列必须带 `.port-ep`：窄窗折两行、宽窗单行省略都靠它，
 *      常量里漏掉类名就等于退回「IPv6 只靠 title 兜底」。
 *
 * 匹配前先剥掉注释，避免把说明文字当代码（DT-2135）。`--self-test` 用内置样本
 * 反证每条规则真的会红——门禁最怕的是正则写死了、永远不命中还一路绿。
 */
const fs = require("node:fs");
const path = require("node:path");

const ROOT = process.argv.find((a) => a === "--self-test") ? null : (process.argv[2] || ".");
const SELF_TEST = process.argv.includes("--self-test");

/** 剥掉 // 行注释与块注释，保留行号（替换成等长空白 + 保留换行）。 */
function stripComments(src) {
  let out = "";
  let i = 0;
  let state = "code"; // code | line | block | str | tpl
  let quote = "";
  while (i < src.length) {
    const ch = src[i];
    const nx = src[i + 1];
    if (state === "code") {
      if (ch === "/" && nx === "/") {
        state = "line";
        out += "  ";
        i += 2;
        continue;
      }
      if (ch === "/" && nx === "*") {
        state = "block";
        out += "  ";
        i += 2;
        continue;
      }
      if (ch === '"' || ch === "'" || ch === "`") {
        state = "str";
        quote = ch;
        out += ch;
        i += 1;
        continue;
      }
      out += ch;
      i += 1;
      continue;
    }
    if (state === "line") {
      if (ch === "\n") {
        state = "code";
        out += "\n";
      } else {
        out += " ";
      }
      i += 1;
      continue;
    }
    if (state === "block") {
      if (ch === "*" && nx === "/") {
        state = "code";
        out += "  ";
        i += 2;
        continue;
      }
      out += ch === "\n" ? "\n" : " ";
      i += 1;
      continue;
    }
    // str：保留内容，遇到同种引号收尾（不处理转义嵌套，够用）
    if (ch === "\\" ) {
      out += ch + (nx ?? "");
      i += 2;
      continue;
    }
    if (ch === quote) {
      state = "code";
      out += ch;
      i += 1;
      continue;
    }
    out += ch;
    i += 1;
  }
  return out;
}

const RULES = [
  {
    id: "R1",
    name: "选中态借主按钮",
    hint: "枚举档位改用 .seg/.chipbar + .seg-item-on/.chip-on，选中态不拿渐变主按钮",
    // 前缀可能是 "btn btn-accent" 也可能是 "btn-accent"，故首尾都放开
    re: /\?\s*"[^"]*btn-accent[^"]*"\s*:\s*"btn-(?:secondary|ghost)"/g,
  },
  {
    id: "R2",
    name: "底槽手写",
    hint: "改用 .chipbar（28px 片）或 .seg（32px 片），内距/圆角只在一处定义",
    re: /rounded-lg border border-border p-0\.5/g,
  },
  {
    id: "R3",
    name: "端口表地址列缺 .port-ep",
    hint: "PORT_COL_ENDPOINT 必须包含 port-ep，窄窗靠它折两行",
    re: /const PORT_COL_ENDPOINT = "(?![^"]*port-ep)[^"]*"/g,
  },
];

function collectFiles(dir, acc) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === "node_modules" || entry.name === "dist" || entry.name.startsWith(".")) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) collectFiles(full, acc);
    else if (/\.(tsx|ts)$/.test(entry.name)) acc.push(full);
  }
  return acc;
}

function lineOf(text, index) {
  let n = 1;
  for (let i = 0; i < index; i += 1) if (text[i] === "\n") n += 1;
  return n;
}

function scan(files) {
  const hits = [];
  for (const file of files) {
    const raw = fs.readFileSync(file, "utf8");
    const code = stripComments(raw);
    for (const rule of RULES) {
      rule.re.lastIndex = 0;
      let m;
      while ((m = rule.re.exec(code)) !== null) {
        hits.push({
          rule: rule.id,
          name: rule.name,
          hint: rule.hint,
          file: path.relative(ROOT ?? ".", file).replace(/\\/g, "/"),
          line: lineOf(code, m.index),
          text: m[0].slice(0, 90),
        });
      }
    }
  }
  return hits;
}

if (SELF_TEST) {
  const samples = {
    R1: 'className={`btn ${a === b ? "btn-accent" : "btn-secondary"}`}',
    R2: '<div className="flex gap-1 rounded-lg border border-border p-0.5">',
    R3: 'const PORT_COL_ENDPOINT = "min-w-0 shrink truncate [flex:0.85_1_0%]";',
  };
  let bad = 0;
  for (const rule of RULES) {
    rule.re.lastIndex = 0;
    const ok = rule.re.test(stripComments(samples[rule.id]));
    console.log(`${rule.id} self-test: ${ok ? "命中（规则有效）" : "未命中（规则已死）"}  <- ${samples[rule.id]}`);
    if (!ok) bad += 1;
  }
  // 反证：合法的开/关动作不能被 R1 抓到
  const legit = stripComments('className={on ? "btn-accent" : "btn-danger"}');
  RULES[0].re.lastIndex = 0;
  if (RULES[0].re.test(legit)) {
    console.log('R1 反问：启停动作被误报（不该命中）');
    bad += 1;
  } else {
    console.log("R1 反问：启停动作未误报（正确）");
  }
  process.exit(bad === 0 ? 0 : 1);
}

const srcDir = path.join(ROOT, "src");
if (!fs.existsSync(srcDir)) {
  console.error(`层级门禁：找不到 ${srcDir}`);
  process.exit(1);
}

const files = collectFiles(srcDir, []);
const hits = scan(files);

if (hits.length === 0) {
  console.log(`层级门禁：${files.length} 个源文件，R1/R2/R3 全部通过`);
  process.exit(0);
}

console.error(`层级门禁：${hits.length} 处违规`);
for (const h of hits) {
  console.error(`  [${h.rule} ${h.name}] ${h.file}:${h.line}  ${h.text}`);
  console.error(`     -> ${h.hint}`);
}
process.exit(1);
