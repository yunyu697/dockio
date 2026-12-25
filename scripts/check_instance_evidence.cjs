#!/usr/bin/env node
/**
 * B5 真机三项实测的证据读取器——只读磁盘上的台账，绝不启动 Dockio。
 *
 * 为什么要有这个脚本：提权重启、更新后重启、UAC 真装这三件事都发生在
 * 「用户点确认」的那一瞬间，探针验不到、单测更验不到。能验的只有事后留下的账：
 *   - instance.origins.log  这一份是怎么起来的（boot / manual / update / elevated）
 *   - instance.runs.log     上一轮怎么结束的（E 行 kind 与 source 同名）
 *   - 注册表里的 DisplayVersion  装进去的到底是哪个版本、装到哪
 * 三样都在，就算实测过；缺一样就是没测，不许拿「应该没问题」顶。
 *
 * 用法：
 *   node scripts/check_instance_evidence.cjs                     # 看现状
 *   node scripts/check_instance_evidence.cjs --expect 1.5.0-Alpha6   # 顺带核对装进去的版本
 *   node scripts/check_instance_evidence.cjs --expect-all       # 三项任缺即 exit 1（给门禁用）
 *   node scripts/check_instance_evidence.cjs --dir <路径>        # 指定 app data 目录
 */

const fs = require("fs");
const path = require("path");
const { execFileSync } = require("child_process");

const args = process.argv.slice(2);
function opt(name, dflt = null) {
  const i = args.indexOf(name);
  return i >= 0 && args[i + 1] && !args[i + 1].startsWith("--") ? args[i + 1] : dflt;
}
// 三份 instance 台账落在 LOCALAPPDATA\com.dockio.desktop（Rust 侧 instance_dir 就是这里），
// 而设置、指标那些 json 在 Roaming。以前只认 Roaming，结果台账明明写出来了也判「不存在」。
// 两个都看：Local 有就认 Local，没有落回 Roaming，都没有才算没写出台账。
const APP_DATA =
  opt("--dir") ||
  [
    path.join(process.env.LOCALAPPDATA || "", "com.dockio.desktop"),
    path.join(process.env.APPDATA || "", "com.dockio.desktop"),
  ].find((dir) => dir && fs.existsSync(dir)) ||
  path.join(process.env.LOCALAPPDATA || "", "com.dockio.desktop");
const EXPECT_VERSION = opt("--expect");
const EXPECT_ALL = args.includes("--expect-all");

const SOURCE_WORDS = {
  boot: "开机自启",
  manual: "手动打开",
  update: "更新后重启",
  elevated: "提权重启",
  plan: "计划触发",
  topup: "补清触发",
  rule: "规则触发",
  cancelled: "被撤销",
  guard: "低盘守护",
  unknown: "认不出",
};

function readText(file) {
  try {
    return fs.readFileSync(file, "utf8");
  } catch {
    return "";
  }
}

/** origins：每行 `<ms>\t<source>`；认不出的行跳过，与 Rust 侧同口径。 */
function parseOrigins(text) {
  const rows = [];
  for (const line of text.split(/\r?\n/)) {
    const [msRaw, src, ...rest] = line.trim().split("\t");
    if (!msRaw || !src || rest.length) continue;
    const ms = Number(msRaw);
    if (!Number.isFinite(ms) || ms <= 0) continue;
    rows.push({ ms, source: src });
  }
  return rows.sort((a, b) => a.ms - b.ms);
}

/** runs：`R <ms>` 开块、`M <ms>\t<source>` 合并、`E <ms>\t<kind>` 结束。 */
function parseRuns(text) {
  const blocks = [];
  let cur = null;
  for (const line of text.split(/\r?\n/)) {
    const raw = line.trim();
    if (!raw) continue;
    const [head, tail] = raw.split("\t");
    const [tag, msRaw] = head.split(/\s+/);
    const ms = Number(msRaw);
    if (!Number.isFinite(ms)) continue;
    if (tag === "R") {
      cur = { started: ms, merges: [], ended: null };
      blocks.push(cur);
    } else if (tag === "M" && cur) {
      cur.merges.push({ ms, source: tail || "unknown" });
    } else if (tag === "E" && cur) {
      cur.ended = { ms, kind: tail || "unknown" };
    }
  }
  return blocks;
}

function stamp(ms) {
  if (!ms) return "—";
  const d = new Date(ms);
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(
    d.getMinutes(),
  )}`;
}

function word(s) {
  return SOURCE_WORDS[s] || s;
}

/** 注册表里装进去的版本与安装位置。两个 hive 都问，谁有算谁。 */
function readInstalled() {
  const hives = [
    "HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Dockio",
    "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Dockio",
  ];
  for (const key of hives) {
    try {
      const out = execFileSync("reg", ["query", key], { encoding: "utf8" });
      const ver = (out.match(/DisplayVersion\s+REG_SZ\s+(\S+)/) || [])[1] || null;
      const loc = (out.match(/InstallLocation\s+REG_SZ\s+(.+)/) || [])[1] || null;
      if (ver) return { version: ver.trim(), location: (loc || "").trim(), hive: key.startsWith("HKLM") ? "机器级" : "当前用户" };
    } catch {
      /* 这个 hive 没有，问下一个 */
    }
  }
  return null;
}

const originsText = readText(path.join(APP_DATA, "instance.origins.log"));
const runsText = readText(path.join(APP_DATA, "instance.runs.log"));
const unreachedText = readText(path.join(APP_DATA, "instance.unreached.log"));
const origins = parseOrigins(originsText);
const blocks = parseRuns(runsText);
const installed = readInstalled();

const hasOrigin = (src) => origins.some((r) => r.source === src);
const hasExit = (kind) => blocks.some((b) => b.ended && b.ended.kind === kind);

console.log("== 台账 ==");
console.log(`  app data：${APP_DATA}${fs.existsSync(APP_DATA) ? "" : "   （不存在）"}`);
console.log(
  `  origins ${origins.length} 行 / runs ${blocks.length} 块 / unreached ${
    unreachedText.trim() ? unreachedText.trim().split(/\r?\n/).length : 0
  } 行`,
);
if (installed) {
  console.log(
    `  已安装：${installed.version}（${installed.hive}，${installed.location || "位置未知"}）`,
  );
} else {
  console.log("  已安装：注册表里没有 Dockio 的卸载项");
}

if (origins.length) {
  const span = `${stamp(origins[0].ms)} → ${stamp(origins[origins.length - 1].ms)}`;
  const mix = {};
  for (const r of origins) mix[r.source] = (mix[r.source] || 0) + 1;
  console.log(`  启动台账：${span}`);
  console.log(
    `  ${Object.entries(mix)
      .map(([k, v]) => `${word(k)} ${v}`)
      .join(" / ")}`,
  );
  console.log("  最近 5 条：");
  for (const r of origins.slice(-5)) console.log(`    ${stamp(r.ms)}  ${word(r.source)}`);
}

if (blocks.length) {
  console.log("  runs 块：");
  for (const b of blocks) {
    const end = b.ended ? `${word(b.ended.kind)} @ ${stamp(b.ended.ms)}` : "没结束记录";
    console.log(
      `    起 ${stamp(b.started)}｜合并 ${b.merges.length} 次｜结束 ${end}`,
    );
  }
}

// 三项判定。每项都要「启动台账 + 运行台账」两侧同时在场：单侧只是半个证据。
const checks = [];

{
  const originOk = hasOrigin("elevated");
  const exitOk = hasExit("elevated");
  checks.push({
    name: "⑭ 提权重启",
    ok: originOk && exitOk,
    why: originOk && exitOk
      ? "启动台账有「提权重启」一行，运行台账也记了旧进程以 elevated 收尾"
      : `启动台账${originOk ? "有" : "缺"}、运行台账${exitOk ? "有" : "缺"}——只有一侧不算测过`,
    todo: "设置页点「以管理员身份重启」并在 UAC 上点是",
  });
}

{
  const originOk = hasOrigin("update");
  const exitOk = hasExit("update");
  checks.push({
    name: "⑮ 更新后重启",
    ok: originOk && exitOk,
    why: originOk && exitOk
      ? "启动台账有「更新后重启」一行，运行台账也记了旧进程以 update 收尾"
      : `启动台账${originOk ? "有" : "缺"}、运行台账${exitOk ? "有" : "缺"}——只有一侧不算测过`,
    todo: "从旧版本应用内更新，让安装器自己把新版本拉起来",
  });
}

{
  const versionOk = EXPECT_VERSION
    ? installed && installed.version === EXPECT_VERSION
    : Boolean(installed);
  const machineOk = Boolean(installed && /Program Files/i.test(installed.location || ""));
  checks.push({
    name: "⑯ UAC 真装",
    ok: versionOk && machineOk,
    why: !installed
      ? "注册表里没有 Dockio"
      : `装的是 ${installed.version}${EXPECT_VERSION ? `（期望 ${EXPECT_VERSION}）` : ""}，位置 ${
          installed.location || "未知"
        }${machineOk ? "（机器级，说明 UAC 弹窗被确认过）" : "（不是机器级，未经过 UAC 提权写入）"}`,
    todo: "运行一次 setup.exe 并在 UAC 上点是",
  });
}

console.log("\n== B5 三项 ==");
for (const c of checks) {
  console.log(`  ${c.ok ? "PASS" : "FAIL"}  ${c.name}`);
  console.log(`        ${c.why}`);
  if (!c.ok) console.log(`        要做：${c.todo}`);
}

const failed = checks.filter((c) => !c.ok);
if (failed.length) {
  console.log(`\n结论：${checks.length - failed.length}/${checks.length} 项有证据，${failed.length} 项还没实测。`);
  process.exit(EXPECT_ALL ? 1 : 0);
}
console.log(`\n结论：${checks.length}/${checks.length} 项都有证据，B5 可以收口。`);
