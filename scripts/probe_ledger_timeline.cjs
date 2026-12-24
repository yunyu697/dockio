// 改动账时间轴的契约探针：三层同一套字段名，少一处就红。
//
// 这一层最容易出的错不是「没写」，而是「写了但名字对不上」：Rust 序列化出
// `rounds_total`，TS 里写成 `roundsTotal`，界面永远显示不出东西却谁也不报错。
// 所以把 Rust 结构体、桥接类型、组件标记、双语词一次性对一遍。
const fs = require("fs");
const path = require("path");

const root = process.argv[2] || ".";
const read = (rel) => fs.readFileSync(path.join(root, rel), "utf8");

const problems = [];
const need = (name, haystack, token) => {
  if (!haystack.includes(token)) problems.push(`${name} 缺 ${token}`);
};

const rust = read("src-tauri/src/modules/cleanup_plan/mod.rs");
const bridge = read("src/bridge/tauri.ts");
const ui = read("src/components/CleanupChangeLedger.tsx");
const zh = read("src/i18n/locales/zh-CN.ts");
const en = read("src/i18n/locales/en-US.ts");

// 1) Rust 侧：结构体、逐轮判弱、上限截断。
need("cleanup_plan/mod.rs", rust, "pub struct ChangeRound");
need("cleanup_plan/mod.rs", rust, "pub const CHANGE_ROUNDS_SHOWN");
for (const fn of ["plan_rounds_of", "narrow_rounds_of", "weak_tail", "tail_rounds"]) {
  need("cleanup_plan/mod.rs", rust, `fn ${fn}(`);
}
for (const field of ["rounds", "rounds_total", "weak_streak", "rollback_by", "unvoted"]) {
  need("cleanup_plan/mod.rs", rust, `pub ${field}:`);
}
// 每轮的语境：为什么这一轮不算数，四个数都要在。
for (const field of ["idle", "planned", "blocked", "failed"]) {
  need("cleanup_plan/mod.rs", rust, `pub ${field}:`);
}

// 2) 桥接侧：字段名必须与序列化名逐字一致。
for (const field of ["rounds", "rounds_total", "weak_streak", "rollback_by", "unvoted"]) {
  need("tauri.ts", bridge, `${field}:`);
}
for (const field of ["idle", "planned", "blocked", "failed"]) {
  need("tauri.ts", bridge, `${field}:`);
}
need("tauri.ts", bridge, "export interface ChangeRound");

// 3) 界面侧：可展开、逐轮、末尾连弱、退回者各有一个可取证的标记。
for (const mark of [
  "data-change-timeline",
  "data-change-rounds",
  "data-change-round=",
  "data-change-round-weak",
  "data-change-round-idle",
  "data-change-round-blocked",
  "data-change-round-failed",
  "data-change-round-planned",
  "data-change-tail",
  "data-change-rounds-more",
  "data-change-waiting",
]) {
  need("CleanupChangeLedger.tsx", ui, mark);
}
for (const key of [
  "ledTimeline",
  "ledTimelineHide",
  "ledWeak",
  "ledRoundsMore",
  "ledTailWeak",
  "ledByAuto",
  "ledByManual",
  "ledIdleRound",
  "ledBlockedRound",
  "ledFailedRound",
  "ledPlanned",
  "ledWaiting",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 4) 退回者只认两个值：自动与手动；第三个数会让界面静默显示空。
for (const who of ['"auto"', '"manual"']) {
  need("cleanup_plan/mod.rs", rust, who);
}

if (problems.length) {
  console.log("探针红：");
  for (const p of problems) console.log("  - " + p);
  process.exit(1);
}
console.log("探针绿：Rust 字段 / 桥接类型 / 界面标记 / 双语词 四层同名，时间轴与每轮语境可取证。");
