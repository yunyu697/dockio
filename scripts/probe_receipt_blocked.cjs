// 计划回执「连着几轮被挡」的契约探针：四层同一套字段名，少一处就红。
//
// 这一段最容易出的错是「算了但没接到界面」：后端 `blocked.rounds` 算得对，
// 桥接类型漏一个字段，页面就永远不显示那一行，谁也不报错。所以把 Rust 结构体、
// 桥接类型、组件标记、双语词一次性对一遍。
const fs = require("fs");
const path = require("path");

const root = process.argv[2] || ".";
const read = (rel) => fs.readFileSync(path.join(root, rel), "utf8");

const problems = [];
const need = (name, haystack, token) => {
  if (!haystack.includes(token)) problems.push(`${name} 缺 ${token}`);
};

const dash = read("src/pages/Dashboard.tsx");
const rust = read("src-tauri/src/modules/cleanup_plan/mod.rs");
const bridge = read("src/bridge/tauri.ts");
const ui = read("src/components/CleanupPlanView.tsx");
const zh = read("src/i18n/locales/zh-CN.ts");
const en = read("src/i18n/locales/en-US.ts");
// 病根六档。这里写一份、后端写一份，两份顺序必须一致：界面按枚举取键，
// 探针又不逐档核对双语，多出一档就是一个显示键名的坑（DT-1778）。
const CAUSES = ["locked", "denied", "missing", "other", "held", "unknown"];

// 1) Rust 侧：结构体、往回数的函数、回执字段、填值的地方。
need("cleanup_plan/mod.rs", rust, "pub struct LeftoverStreak");
need("cleanup_plan/mod.rs", rust, "fn leftover_streak_of(");
need("cleanup_plan/mod.rs", rust, "pub blocked: LeftoverStreak");
need("cleanup_plan/mod.rs", rust, "receipt.blocked = leftover_streak_of(");
for (const field of ["rounds", "admin", "withheld", "since", "at"]) {
  need("cleanup_plan/mod.rs", rust, `pub ${field}:`);
}
// 只认真跑的轮次：这两个判断少了任何一条，试运行和被门槛挡的轮次都会被算成「被挡」。
need("cleanup_plan/mod.rs", rust, "!r.dry_run && !r.gated");

// 2) 桥接侧：字段名必须与序列化名逐字一致。
need("tauri.ts", bridge, "export interface LeftoverStreak");
need("tauri.ts", bridge, "blocked: LeftoverStreak;");
for (const field of ["rounds", "admin", "withheld", "since", "at"]) {
  need("tauri.ts", bridge, `${field}:`);
}

// 3) 界面侧：两种挡法各有一个可取证的标记，且提权按钮就在原地。
for (const mark of [
  "data-plan-receipt-blocked=",
  'data-plan-receipt-blocked-by="admin"',
  'data-plan-receipt-blocked-by="held"',
  "onElevate",
]) {
  need("CleanupPlanView.tsx", ui, mark);
}

// 4) 双语：两种挡法各一句，两侧都要有。
for (const key of ["cpRcBlockedAdmin", "cpRcBlockedHeld"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 5) 补清认账：补清那一轮要自己带标记，账要从「补清前欠的」与「补清后仍欠的」对差得来。
need("cleanup_plan/mod.rs", rust, "pub struct TopupAnswer");
need("cleanup_plan/mod.rs", rust, "fn topup_answer_of(");
need("cleanup_plan/mod.rs", rust, "pub topup: bool");
need("cleanup_plan/mod.rs", rust, "run.topup = true;");
need("cleanup_plan/mod.rs", rust, "pub topup_answer: Option<TopupAnswer>");
need("cleanup_plan/mod.rs", rust, "receipt.topup_answer = topup_answer_of(");
need("tauri.ts", bridge, "export interface TopupAnswer");
need("tauri.ts", bridge, "topup_answer?: TopupAnswer | null;");
for (const mark of ["data-plan-topup-answer=", "data-plan-topup-nothing="]) {
  need("CleanupPlanView.tsx", ui, mark);
}
// 补清轮是连续计数的分界；补清那一轮的原话要跟着账走（界面不解析它）。
need("cleanup_plan/mod.rs", rust, "if run.topup || run.leftover.total() == 0 {");
need("cleanup_plan/mod.rs", rust, "pub note: String,");
for (const mark of ["data-plan-topup-still=", "data-plan-topup-held="]) {
  need("CleanupPlanView.tsx", ui, mark);
}
for (const key of ["cpTopupCleared", "cpTopupNothing", "cpTopupStill", "cpTopupHeld"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 6) 跨页可见：首屏那条待办、以及通知里那句「连着第 N 轮」。
//    只在计划页说等于没说——只开仪表盘的人看到的还是「一切正常」。
need("cleanup_plan/mod.rs", rust, "pub plan_name: String");
need("cleanup_plan/mod.rs", rust, "receipt.plan_name = plan.name.clone();");
need("cleanup_plan/mod.rs", rust, "fn leftover_note(");
need("cleanup_plan/mod.rs", rust, "leftover_note(run.leftover.total(), streak)");
need("tauri.ts", bridge, "plan_name?: string;");
for (const mark of [
  "data-dashboard-blocked=",
  "data-dashboard-blocked-rounds=",
  "row.blocked.rounds > 1",
]) {
  need("Dashboard.tsx", dash, mark);
}
for (const key of ["blockedTodo", "blockedTodoMore"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 7) 逐项交代：没清到的每一项差什么、谁占着、下一步点哪儿。
need("cleanup_plan/mod.rs", rust, "pub struct BlockedItem");
need("cleanup_plan/mod.rs", rust, "fn blocked_cause(");
need("cleanup_plan/mod.rs", rust, "pub fn blocked_items_of(");
for (const field of ["pub side: String", "pub cause: String", "pub holders: Vec<String>", "pub has_path: bool"]) {
  need("cleanup_plan/mod.rs", rust, field);
}
// 谨慎档是有意没动，不能按失败原话给它贴一个病根。
need("cleanup_plan/mod.rs", rust, 'if side == "held" {');
need("tauri.ts", bridge, "export interface BlockedItem");
need("tauri.ts", bridge, "cleanup_plan_blocked_items");
need("main.rs", read("src-tauri/src/main.rs"), "bridge::cleanup_plan_blocked_items,");
for (const mark of [
  "data-plan-blocked-items=",
  "data-plan-blocked-cause=",
  "data-plan-blocked-release=",
  "data-plan-blocked-admin=",
]) {
  need("CleanupPlanView.tsx", ui, mark);
}
for (const cause of CAUSES) {
  need("zh-CN.ts", zh, `cpBlockedCause_${cause}:`);
  need("en-US.ts", en, `cpBlockedCause_${cause}:`);
}
for (const key of ["cpBlockedShow", "cpBlockedHolders", "cpBlockedNoPath", "cpBlockedRelease", "cpBlockedAdmin"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 8) 对账与汇总：被挡项要跟着后来的补清走，并且跨计划要能一句话说清。
//
// 这一段最容易出的错是「已经清掉了还在催」：计划行记的是那一轮欠什么，用户照着做完之后
// 那一条不会自己消失。只要台账对账这一步被拆掉，界面就会一直指着旧账。
need("cleanup_plan/mod.rs", rust, "fn cleared_after(");
need("cleanup_plan/mod.rs", rust, "fn latest_real_run<");
need("cleanup_plan/mod.rs", rust, "pub cleared_at: i64");
need(
  "cleanup_plan/mod.rs",
  rust,
  'const CAUSES: [&str; 6] = ["locked", "denied", "missing", "other", "held", "unknown"];',
);
need("cleanup_plan/mod.rs", rust, "pub fn blocked_summary(");
need("cleanup_plan/mod.rs", rust, "pub struct BlockedSummary");
need("cleanup_plan/mod.rs", rust, "pub counts: Vec<BlockedCount>");
need("cleanup_plan/mod.rs", rust, "pub rows: Vec<BlockedRow>");
// 基准轮不能再筛「有没有欠项」：全清了就该没有。
need("cleanup_plan/mod.rs", rust, ".filter(|r| r.plan_id == plan_id && !r.dry_run && !r.gated)");
need("tauri.ts", bridge, "export interface BlockedSummary");
need("tauri.ts", bridge, "cleanup_plan_blocked_summary");
need("tauri.ts", bridge, "cleared_at: number;");
need("main.rs", read("src-tauri/src/main.rs"), "bridge::cleanup_plan_blocked_summary,");
for (const mark of [
  "data-plan-blocked-sum=",
  "data-plan-blocked-sum-plans=",
  "data-plan-blocked-sum-settled=",
  "data-plan-blocked-sum-cause=",
  "data-plan-blocked-sum-row=",
  "data-plan-blocked-sum-go=",
  "data-plan-blocked-cleared=",
  "data-plan-blocked-settled=",
]) {
  need("CleanupPlanView.tsx", ui, mark);
}
for (const key of ["cpSumOpen", "cpSumPlans", "cpSumSettled", "cpSumGo", "cpSettled"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 9) 一处处置：汇总条说了「还卡着 N 项被占用」，接着就该能一次做完。
//
// 这一段盯的是「给了按钮却没有出口」：批量接口在，但只放开了占一一档，界面却对每一档
// 都摆按钮，用户按下去只会得到一句「这一档没有出口」。所以常量、命令、类型、标记、双语
// 要一起核，并且核「只有一档」这件事本身。
need("cleanup_plan/mod.rs", rust, 'const BATCH_CAUSES: [&str; 2] = ["locked", "denied"];');
// 提权那一份进程必须真读命令行的 `--retry-key=`：上一版只拼参数、不解析，
// 「以管理员重试」等于重启一次 Dockio 而一步没动。
need("cleanup_plan/mod.rs", rust, "pub fn retry_keys_arg<");
need("cleanup_plan/mod.rs", rust, "pub fn retry_keys(");
need("cleanup_plan/mod.rs", rust, 'arg.strip_prefix("--retry-key=")');
need("main.rs", read("src-tauri/src/main.rs"), "modules::cleanup_plan::retry_keys_arg(");
need("main.rs", read("src-tauri/src/main.rs"), "modules::cleanup_plan::retry_keys(&handle, &keys)");
need("bridge/mod.rs", read("src-tauri/src/bridge/mod.rs"), 'format!("--retry-key={key}")');
need("tauri.ts", bridge, "elevating: boolean;");
need("tauri.ts", bridge, "keys: string[];");
need("cleanup_plan/mod.rs", rust, "const BATCH_LIMIT: usize = 10;");
need("cleanup_plan/mod.rs", rust, "fn batch_allowed(");
need("cleanup_plan/mod.rs", rust, "fn batch_take(");
need("cleanup_plan/mod.rs", rust, "pub fn blocked_batch(");
need("cleanup_plan/mod.rs", rust, "pub struct BlockedBatch");
need("cleanup_plan/mod.rs", rust, "pub more: usize");
need("cleanup_plan/mod.rs", rust, "pub skipped: usize");
need("cleanup_plan/mod.rs", rust, "pub rows: Vec<BlockedBatchRow>");
// 没有可查路径的占用项不能混进批量：结束占用对它无从下手。
need("cleanup_plan/mod.rs", rust, "if key_path(&key).is_none() {");
need("bridge/mod.rs", read("src-tauri/src/bridge/mod.rs"), "pub async fn cleanup_plan_blocked_batch(");
need("main.rs", read("src-tauri/src/main.rs"), "bridge::cleanup_plan_blocked_batch,");
need("tauri.ts", bridge, "export interface BlockedBatch");
need("tauri.ts", bridge, "cleanup_plan_blocked_batch");
// 结束进程是唯一可能弄丢别人未保存内容的动作：批量必须先摊开「要结束谁」，用户点头再动。
need("cleanup_plan/mod.rs", rust, "pub fn blocked_batch_plan(");
need("cleanup_plan/mod.rs", rust, "pub struct BlockedBatchPlan");
need("cleanup_plan/mod.rs", rust, "pub holders: Vec<String>");
need("cleanup_plan/mod.rs", rust, "pub kept: Vec<String>");
need(
  "bridge/mod.rs",
  read("src-tauri/src/bridge/mod.rs"),
  "pub async fn cleanup_plan_blocked_batch_plan(",
);
need("main.rs", read("src-tauri/src/main.rs"), "bridge::cleanup_plan_blocked_batch_plan,");
need("tauri.ts", bridge, "export interface BlockedBatchPlan");
need("tauri.ts", bridge, "cleanup_plan_blocked_batch_plan");
for (const mark of [
  "data-plan-blocked-sum-batch=",
  "data-plan-blocked-sum-batch-done=",
  "data-plan-blocked-sum-batch-plan=",
  "data-plan-blocked-sum-batch-kept=",
  "data-plan-blocked-sum-batch-confirm=",
  "data-plan-blocked-sum-batch-cancel=",
]) {
  need("CleanupPlanView.tsx", ui, mark);
}
// 单条清单里的「结束占用」只在有可查路径时出现：没路径时按下去只会得到一句错话。
need("CleanupPlanView.tsx", ui, 'item.cause === "locked" && item.has_path');
// 界面判定必须与后端常量一致，别各写一份：两档能批量，其余四档没有出口。
need(
  "CleanupPlanView.tsx",
  ui,
  'const batchable = (cause: string) => cause === "locked" || cause === "denied";',
);
need("CleanupPlanView.tsx", ui, "if (out.elevating) {");
for (const key of [
  "cpBatchGo",
  "cpBatchEnded",
  "cpBatchDone",
  "cpBatchSkipped",
  "cpBatchMore",
  "cpBatchPlan",
  "cpBatchKept",
  "cpBatchConfirm",
  "cpBatchCancel",
  "cpBatchElevating",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 提权那一份是另一个进程，原来那份已经退了：结果只能落盘回话。
// 少了这条回执，「已交给管理员那一份」就永远停在交出去了，没人知道成没成。
need("cleanup_plan/mod.rs", rust, "const ELEVATE_RECEIPT: &str");
need("cleanup_plan/mod.rs", rust, "const ELEVATE_RECEIPT_TTL_MS: i64");
need("cleanup_plan/mod.rs", rust, "pub struct ElevateReceipt");
need("cleanup_plan/mod.rs", rust, "pub struct ElevateReceiptRow");
need("cleanup_plan/mod.rs", rust, "pub fn elevate_receipt_of(");
need("cleanup_plan/mod.rs", rust, "fn receipt_is_fresh(");
need("cleanup_plan/mod.rs", rust, "pub fn save_elevate_receipt(");
need("cleanup_plan/mod.rs", rust, "pub fn take_elevate_receipt(");
// 读到就删：同一件事反复报，用户会以为又发生了一次。
need("cleanup_plan/mod.rs", rust, "std::fs::remove_file(&path)");
need("cleanup_plan/mod.rs", rust, "if !receipt_is_fresh(receipt.at, now_ms()) {");
need(
  "bridge/mod.rs",
  read("src-tauri/src/bridge/mod.rs"),
  "pub fn cleanup_plan_elevate_receipt(",
);
need("bridge/mod.rs", read("src-tauri/src/bridge/mod.rs"), "if is_elevated() {");
need("main.rs", read("src-tauri/src/main.rs"), "bridge::cleanup_plan_elevate_receipt,");
need("main.rs", read("src-tauri/src/main.rs"), "save_elevate_receipt(&handle, &done)");
need("tauri.ts", bridge, "export interface ElevateReceipt");
need("tauri.ts", bridge, '"cleanup_plan_elevate_receipt"');
need("CleanupPlanView.tsx", ui, "data-plan-elevate-receipt=");
need("CleanupPlanView.tsx", ui, "data-plan-elevate-text");
need("CleanupPlanView.tsx", ui, "data-plan-elevate-close");
need("CleanupPlanView.tsx", ui, "cleanupPlanElevateReceipt()");
for (const key of ["cpElevDone", "cpElevDismiss"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 回执报了「没成 2 项」就得能接着处置：按回执里那几条重做，不重新归类整档。
need("cleanup_plan/mod.rs", rust, "pub fn retry_batch(");
need("cleanup_plan/mod.rs", rust, "fn retry_batch_scope(");
need("cleanup_plan/mod.rs", rust, "taken.truncate(BATCH_LIMIT)");
need(
  "bridge/mod.rs",
  read("src-tauri/src/bridge/mod.rs"),
  "pub async fn cleanup_plan_elevate_retry(",
);
need("main.rs", read("src-tauri/src/main.rs"), "bridge::cleanup_plan_elevate_retry,");
need("tauri.ts", bridge, "export function cleanupPlanElevateRetry(");
need("CleanupPlanView.tsx", ui, "cleanupPlanElevateRetry(keys)");
need("CleanupPlanView.tsx", ui, "data-plan-elevate-retry");
need("CleanupPlanView.tsx", ui, "!r.ok && r.attempts < ELEV_MANUAL_AFTER");
for (const key of ["cpElevRetry", "cpElevRetryElevating", "cpElevRetryDone"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 「再试」按第二遍还是同一句没成，就不该再让用户按第三遍：同一种办法试到次数上限，
// 改口把路径、占用者、试过几次摊给人看——否则按钮在事实等于装饰。
need("cleanup_plan/mod.rs", rust, "pub const ELEVATE_MANUAL_AFTER: u32");
need("cleanup_plan/mod.rs", rust, "const ELEVATE_ATTEMPTS: &str");
need("cleanup_plan/mod.rs", rust, "pub struct ElevateAttempts");
need("cleanup_plan/mod.rs", rust, "pub struct ManualItem");
// 成功要划掉失败史：不划掉，下次一失败就被算成第二次，人还没按就被判去人工看。
need("cleanup_plan/mod.rs", rust, "fn note_attempts(");
need("cleanup_plan/mod.rs", rust, "fn prune_attempts(");
need("cleanup_plan/mod.rs", rust, "fn split_manual(");
need("cleanup_plan/mod.rs", rust, "pub fn record_elevate_attempts(");
need("cleanup_plan/mod.rs", rust, "pub fn retry_gate(");
need("cleanup_plan/mod.rs", rust, "apply_attempts(receipt: &mut ElevateReceipt");
need("cleanup_plan/mod.rs", rust, "receipt.manual = manual_items(&receipt.rows)");
need("cleanup_plan/mod.rs", rust, "out.manual.push(manual_item(key, *n,");
need("cleanup_plan/mod.rs", rust, "_ = record_elevate_attempts(app, &pairs)");
// 一项都不剩时不许再弹 UAC：白输一次密码，看到的还是同一句没成。
need(
  "bridge/mod.rs",
  read("src-tauri/src/bridge/mod.rs"),
  "crate::modules::cleanup_plan::retry_gate(&app, &wanted)",
);
need("bridge/mod.rs", read("src-tauri/src/bridge/mod.rs"), "if go.is_empty() {");
need("tauri.ts", bridge, "export interface ManualItem");
need("tauri.ts", bridge, "manual: ManualItem[]");
need("tauri.ts", bridge, "attempts: number;");
need("CleanupPlanView.tsx", ui, "const ELEV_MANUAL_AFTER = 2;");
need("CleanupPlanView.tsx", ui, "data-plan-elevate-manual=");
need("CleanupPlanView.tsx", ui, "data-plan-elevate-manual-head");
need("CleanupPlanView.tsx", ui, "data-plan-elevate-manual-row");
need("CleanupPlanView.tsx", ui, "m.holders.length > 0");
for (const key of [
  "cpElevManualHead",
  "cpElevManualHolder",
  "cpElevManualFree",
  "cpElevManualTried",
  "cpElevRetryManual",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 人看清单不能只让人看：结束掉占用者就地再试一次。一个都不能结束的项不许给按钮。
need("cleanup_plan/mod.rs", rust, "pub fn release_manual(");
need("cleanup_plan/mod.rs", rust, "fn reset_elevate_attempt(");
need("cleanup_plan/mod.rs", rust, "if out.ended.is_empty() {");
need("cleanup_plan/mod.rs", rust, "pub can_release: bool");
need("cleanup_plan/mod.rs", rust, "can_release: found.iter().any(|h| h.may_end)");
need(
  "bridge/mod.rs",
  read("src-tauri/src/bridge/mod.rs"),
  "pub async fn cleanup_plan_manual_release(",
);
need("main.rs", read("src-tauri/src/main.rs"), "bridge::cleanup_plan_manual_release,");
need("tauri.ts", bridge, "export function cleanupPlanManualRelease(");
need("tauri.ts", bridge, "can_release: boolean;");
need("CleanupPlanView.tsx", ui, "cleanupPlanManualRelease(key)");
need("CleanupPlanView.tsx", ui, "data-plan-elevate-manual-release");
need("CleanupPlanView.tsx", ui, "data-plan-elevate-manual-stuck");
need("CleanupPlanView.tsx", ui, "m.can_release ?");
for (const key of [
  "cpElevManualCantRelease",
  "cpElevManualReleasedOk",
  "cpElevManualReleasedFail",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 结束进程是唯一可能弄丢别人未保存内容的动作，不许一键就走：先看会结束谁，
// 里面有浏览器 / 编辑器就停下来问一句。
const risky = read("src-tauri/src/core/risky.rs");
need("core/risky.rs", risky, "pub const RISKY_PROCESSES: &[(&str, RiskyKind)]");
need("core/risky.rs", risky, "pub enum RiskyKind");
need("core/risky.rs", risky, "pub fn risky_kind(");
need("core/risky.rs", risky, "pub fn risky_key(");
need("core/risky.rs", risky, "pub fn is_risky_process(");
// 判据只有一份：名单在 core::risky，本页只许引用。两处各写一份，迟早只改到一处。
if (rust.includes("RISKY_PROCESSES: &[&str]")) {
  problems.push("cleanup_plan/mod.rs 又留了一份名单（应只引用 core::risky）");
}
need("cleanup_plan/mod.rs", rust, "crate::core::risky::is_risky_process(&holder.name)");
need("cleanup_plan/mod.rs", rust, "pub struct ManualReleasePlan");
need("cleanup_plan/mod.rs", rust, "pub fn manual_release_plan(");
need("cleanup_plan/mod.rs", rust, "plan.risky.push(");
need(
  "bridge/mod.rs",
  read("src-tauri/src/bridge/mod.rs"),
  "pub async fn cleanup_plan_manual_release_plan(",
);
need("main.rs", read("src-tauri/src/main.rs"), "bridge::cleanup_plan_manual_release_plan,");
need("tauri.ts", bridge, "export interface ManualReleasePlan");
need("tauri.ts", bridge, "export function cleanupPlanManualReleasePlan(");
need("CleanupPlanView.tsx", ui, "cleanupPlanManualReleasePlan(m.key)");
need("CleanupPlanView.tsx", ui, "plan.risky.length === 0");
need("CleanupPlanView.tsx", ui, "setReleaseConfirm(plan)");
need("CleanupPlanView.tsx", ui, "data-plan-elevate-confirm=");
need("CleanupPlanView.tsx", ui, "data-plan-elevate-confirm-go");
need("CleanupPlanView.tsx", ui, "data-plan-elevate-confirm-cancel");
for (const key of [
  "cpElevReleaseConfirm",
  "cpElevReleaseConfirmGo",
  "cpElevReleaseConfirmCancel",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 结束进程有三个入口（清理计划结束占用、端口占用、系统占用），判据一份，
// 「会弄丢什么」三处都要说出来；只在其中一处说，等于另外两处假装无损。
const port = read("src-tauri/src/modules/port_usage/mod.rs");
const proc = read("src-tauri/src/modules/processes/mod.rs");
need("port_usage/mod.rs", port, "pub risky: bool");
need("port_usage/mod.rs", port, "pub risky_kind: String");
need("port_usage/mod.rs", port, "row.risky = risky::is_risky_process(&row.process)");
need("port_usage/mod.rs", port, "row.risky_kind = risky::risky_key(&row.process)");
need("processes/mod.rs", proc, "pub risky: bool");
need("processes/mod.rs", proc, "pub risky_kind: String");
need("processes/mod.rs", proc, "risky: risky::is_risky_process(&name)");
need("processes/mod.rs", proc, "risky_kind: risky::risky_key(&name)");
// 回执也要带：事后对账要能看出「那次关掉的是浏览器」。
need("port_usage/mod.rs", port, "risky_kind: risky::risky_key(&report.name)");
need("processes/mod.rs", proc, "risky_kind: risky::risky_key(&report.name)");
need("tauri.ts", bridge, "risky: boolean;");
need("tauri.ts", bridge, "risky_kind: string;");
const tools = read("src/pages/Tools.tsx");
need("Tools.tsx", tools, "data-ports-risky=");
need("Tools.tsx", tools, "data-proc-risky=");
need("Tools.tsx", tools, "portsPicked.terminable && portsPicked.risky");
need("Tools.tsx", tools, "procPicked.terminable && procPicked.risky");
need("Tools.tsx", tools, "data-risky-kind={portsPicked.risky_kind}");
need("Tools.tsx", tools, "data-risky-kind={procPicked.risky_kind}");
// 一句话里不许写死「一类进程」：类别由后端给，界面按类取词。
need("Tools.tsx", tools, "t(\"tools.riskyWarnFor\", { kind: riskyKindLabel(");
need("Tools.tsx", tools, "t(\"tools.riskyKilledFor\", { kind: riskyKindLabel(");
for (const key of ["riskyWarnFor", "riskyKilledFor"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}
for (const kind of ["browser", "editor", "office", "creative", "media", "other"]) {
  need("zh-CN.ts", zh, "      " + kind + ":");
  need("en-US.ts", en, "      " + kind + ":");
}
// 旧的「一类进程」两句已废：留着就是两条死键，还会被人再引一遍。
for (const dead of ["portsRiskyWarn:", "procRiskyWarn:", "riskyKilledSuffix:"]) {
  if (zh.includes(dead)) problems.push("zh-CN.ts 仍有废键 " + dead);
  if (en.includes(dead)) problems.push("en-US.ts 仍有废键 " + dead);
}

// 确认的摩擦要和代价相称：没有未保存内容的进程一步做完，浏览器/编辑器先问一句
// 「确认结束 X（PID n）？」。两个入口各写一套就会走成两套口径，所以共用一份实现。
const endCmp = read("src/components/EndProcessConfirm.tsx");
need("EndProcessConfirm.tsx", endCmp, "export function EndProcessConfirm(");
need("EndProcessConfirm.tsx", endCmp, 'const risky = riskyKind !== "";');
need("EndProcessConfirm.tsx", endCmp, 'data-end-armed="0"');
need("EndProcessConfirm.tsx", endCmp, 'data-end-armed="1"');
need("EndProcessConfirm.tsx", endCmp, "data-end-ask=");
need("EndProcessConfirm.tsx", endCmp, "data-end-risky-go=");
need("EndProcessConfirm.tsx", endCmp, 'data-end-mark={mark}');
need("EndProcessConfirm.tsx", endCmp, 't("tools.endAsk", { process: name, pid })');
need("Tools.tsx", tools, "<EndProcessConfirm");
need("Tools.tsx", tools, 'mark="ports"');
need("Tools.tsx", tools, 'mark="proc"');
need("Tools.tsx", tools, "riskyKind={portsPicked.risky_kind}");
need("Tools.tsx", tools, "riskyKind={procPicked.risky_kind}");
for (const key of ["endAsk", "endRiskyGo"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}
// 改走共用组件后，页面自己那两句「确认结束」和它的键都成了死键。
for (const dead of ["portsConfirmKill:", "procConfirmKill:"]) {
  if (zh.includes(dead)) problems.push("zh-CN.ts 仍有废键 " + dead);
  if (en.includes(dead)) problems.push("en-US.ts 仍有废键 " + dead);
}
for (const dead of ['confirmLabel={t("tools.portsConfirmKill")}', 'confirmLabel={t("tools.procConfirmKill")}']) {
  if (tools.includes(dead)) problems.push("Tools.tsx 仍在用旧确认按钮 " + dead);
}

// 结束一次进程只有两种结局：退了、请求发了但没退。三个入口原来各说各的——端口页
// 把没退当异常抛成一串中文、进程表压成布尔、清理计划干脆记成「已结束」。这里把
// 「一处判定 + 三处同词」钉住，谁再自己拼句子或自己算结局就会红。
const killmod = read("src-tauri/src/core/kill.rs");
const portFile = read("src-tauri/src/modules/port_usage/mod.rs");
const procFile = read("src-tauri/src/modules/processes/mod.rs");
need("core/kill.rs", killmod, "pub enum EndState");
need("core/kill.rs", killmod, "pub fn key(self) -> &'static str");
need("core/kill.rs", killmod, "pub struct EndReport");
need("core/kill.rs", killmod, "pub fn end_and_confirm(");
need("core/kill.rs", killmod, 'EndState::Gone => "gone"');
need("core/kill.rs", killmod, 'EndState::Running => "running"');
need("port_usage/mod.rs", portFile, "kill::end_and_confirm(pid, expected_process, 3000, 50)?");
need("port_usage/mod.rs", portFile, "pub state: String");
need("port_usage/mod.rs", portFile, "pub waited_ms: u64");
need("processes/mod.rs", procFile, "kill::end_and_confirm(pid, expected_process, 3000, 50)?");
need("processes/mod.rs", procFile, "pub state: String");
need("cleanup_plan/mod.rs", rust, "crate::core::kill::end_and_confirm(holder.pid, &holder.name, 1500, 150)");
need("cleanup_plan/mod.rs", rust, "pub stuck: Vec<String>");
need("cleanup_plan/mod.rs", rust, "crate::core::kill::EndState::Running =>");
need("cleanup_plan/mod.rs", rust, "个收到了结束请求但没退");
// 旧口径必须消失：各自拼的中文句子、被压成布尔的结局。
if (portFile.includes("3 秒内仍在进程表里")) problems.push("port_usage 仍在自己拼「3 秒内仍在进程表里」");
if (procFile.includes("pub gone: bool")) problems.push("processes 仍把结局压成 gone 布尔");
if (tools.includes("out.gone")) problems.push("Tools.tsx 仍在读 out.gone");
need("tauri.ts", bridge, "stuck: string[];");
need("Tools.tsx", tools, 't("tools.endStillRunning"');
need("Tools.tsx", tools, 'out.state !== "gone"');
need("CleanupFailureTally.tsx", read("src/components/CleanupFailureTally.tsx"), 't("tools.ftStuck"');
need("CleanupPlanView.tsx", ui, 't("tools.ftStuck"');
for (const key of ["endStillRunning", "ftStuck"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}
for (const dead of ["procKillLeft,"]) {
  if (zh.includes(dead)) problems.push("zh-CN.ts 仍有废键 " + dead);
  if (en.includes(dead)) problems.push("en-US.ts 仍有废键 " + dead);
}

// 端口释放是异步的：固定睡一觉再数，会把「还在释放」数成「没放掉」。这里钉住有界轮询 + 实测事实，
// 免得有人再换回一个 sleep。
need("port_usage/mod.rs", portFile, "const PORT_SETTLE_BUDGET_MS: u64 = 1500;");
need("port_usage/mod.rs", portFile, "const PORT_SETTLE_STEP_MS: u64 = 150;");
need("port_usage/mod.rs", portFile, "fn settle_time(samples: &[(u64, usize)]) -> Option<u64>");
need("port_usage/mod.rs", portFile, "pub settled: bool");
need("port_usage/mod.rs", portFile, "pub release_waited_ms: u64");
need("port_usage/mod.rs", portFile, "settled: settled_ms.is_some()");
need("tauri.ts", bridge, "settled: boolean;");
need("tauri.ts", bridge, "release_waited_ms: number;");
need("Tools.tsx", tools, "out.settled");
need("Tools.tsx", tools, 't("tools.portsReleasedPartial"');
need("Tools.tsx", tools, "(out.release_waited_ms / 1000).toFixed(1)");
for (const key of ["portsReleasedPartial"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}
// 只查生产代码那半：单测里等子进程退出时睡一觉是正常写法。
const portLive = portFile.split("#[cfg(test)]")[0];
if (portLive.includes("from_millis(300)")) {
  problems.push("port_usage 又退回固定睡 300ms 数一次端口");
}

// 端口表里那一行到底还有没有人：持有者已结束的残留行要说出来，并且不能再给结束入口。
need("port_usage/mod.rs", portFile, "pub owner_gone: bool");
need("port_usage/mod.rs", portFile, "fn owner_gone(pid: u32, names: &HashMap<u32, String>) -> bool");
need("port_usage/mod.rs", portFile, "row.owner_gone = owner_gone(row.pid, &processes);");
need("tauri.ts", bridge, "owner_gone: boolean;");
need("Tools.tsx", tools, "data-port-gone=\"1\"");
need("Tools.tsx", tools, "data-group-gone=\"1\"");
need("Tools.tsx", tools, "g.rows.some((r) => r.owner_gone)");
need("Tools.tsx", tools, "!portsPicked.owner_gone");
need("Tools.tsx", tools, 't("tools.portsGoneHint"');
need("Tools.tsx", tools, 't("tools.portsGoneTag"');
for (const key of ["portsGoneTag", "portsGoneOwner", "portsGoneHint"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}
if ((tools.match(/t\("tools\.portsGoneOwner"\)/g) || []).length < 2) {
  problems.push("按端口表和按进程表两处都要认「持有者已结束」，现在少了一处");
}

// 「卡了多久」要跨查询累计，才说得清端口是不是没交还。
need("port_usage/mod.rs", portFile, "pub gone_for_ms: u64");
need("port_usage/mod.rs", portFile, "fn gone_since() -> &'static Mutex<HashMap<String, Instant>>");
need("port_usage/mod.rs", portFile, "fn endpoint_key(row: &PortEntry) -> String");
need("port_usage/mod.rs", portFile, "fn gone_for_ms(first_seen: Instant, now: Instant) -> u64");
need("port_usage/mod.rs", portFile, "seen.retain(|key, _| live.contains(key));");
need("tauri.ts", bridge, "gone_for_ms: number;");
need("Tools.tsx", tools, "const PORT_STUCK_MS = 30000;");
need("Tools.tsx", tools, "const portsStuck = portRows.filter((r) => r.gone_for_ms >= PORT_STUCK_MS);");
need("Tools.tsx", tools, "data-ports-stuck=\"\"");
need("Tools.tsx", tools, 't("tools.portsStuck"');
for (const key of ["portsStuck"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}
if (!portFile.includes("HashMap<String, Instant>")) {
  problems.push("端口卡的时长没有跨查询记忆，界面只能从 0 开始");
}

// 「谁留下的」只能靠记忆：进程表里已经查不到它了。
need("port_usage/mod.rs", portFile, "pub gone_owner_name: String");
need("port_usage/mod.rs", portFile, "fn seen_names() -> &'static Mutex<HashMap<u32, String>>");
need("port_usage/mod.rs", portFile, "fn name_of(pid: u32, names: &HashMap<u32, String>) -> String");
need("port_usage/mod.rs", portFile, "names.retain(|pid, _| keep.contains(pid));");
need("port_usage/mod.rs", portFile, "row.gone_owner_name = name_of(row.pid, &names);");
need("tauri.ts", bridge, "gone_owner_name: string;");
need("Tools.tsx", tools, "r.gone_owner_name || t(\"tools.portsGoneOwner\")");
need("Tools.tsx", tools, "const portsStuckNames = (() => {");
need("Tools.tsx", tools, 't("tools.portsStuckFrom"');
for (const key of ["portsStuckOne", "portsStuckNoName", "portsStuckSep", "portsStuckFrom"]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 单实例闸门：三种「第二个进程」必须分开认，只认一条就会把提权链路焊死。
const inst = read("src-tauri/src/modules/single_instance/mod.rs");
const settingsUi = read("src/pages/Settings.tsx");
const mainRs = read("src-tauri/src/main.rs");
const bridgeRs = read("src-tauri/src/bridge/mod.rs");
const updRs = read("src-tauri/src/core/updater.rs");
need("single_instance/mod.rs", inst, 'const MUTEX_NAME: &str = "Local\\\\Dockio.SingleInstance.v1";');
need("single_instance/mod.rs", inst, "pub fn launch_intent<I: IntoIterator<Item = String>>(args: I) -> Intent");
need("single_instance/mod.rs", inst, "fn carried_work(arg: &str) -> bool");
need("single_instance/mod.rs", inst, 'if arg == "--careful-batch"');
need("single_instance/mod.rs", inst, 'filled("--topup-plan=") || filled("--retry-key=")');
need("single_instance/mod.rs", inst, "pub fn with_restart_marker(intent: Intent, restarting: bool) -> Intent");
need("single_instance/mod.rs", inst, "pub fn enter(intent: Intent, source: LaunchSource) -> Gate");
need("single_instance/mod.rs", inst, "fn parse_endpoint(text: &str) -> Option<(u32, u16)>");
need("single_instance/mod.rs", inst, "fn parse_request(line: &str) -> Option<MergeKind>");
need("single_instance/mod.rs", inst, "pub fn serve(listener: TcpListener, app: tauri::AppHandle)");
need("single_instance/mod.rs", inst, "let waited = wait_for_handoff();");
need("main.rs", mainRs, "modules::single_instance::enter(intent, launch_source)");
need("main.rs", mainRs, "modules::single_instance::Gate::Merged { reached } => {");
need("main.rs", mainRs, "modules::single_instance::serve(listener, handle.clone());");
need("bridge/mod.rs", bridgeRs, "pub fn get_instance_state()");
need("bridge/mod.rs", bridgeRs, 'launch_elevated_with(&["--elevated-restart".to_string()])');
need("updater.rs", updRs, 'std::env::set_var("DOCKIO_HANDOFF", "1");');

// 带活副本的放行必须排在拿闸门之前：排在后面等于「先撞墙再解释」，提权副本一样被挡。
const enterAt = inst.indexOf("pub fn enter(intent: Intent, source: LaunchSource) -> Gate");
const helperAt = inst.indexOf("if intent.kind == IntentKind::Helper", enterAt);
const gateAt = inst.indexOf("if !take_gate()", enterAt);
if (!(enterAt > -1 && helperAt > enterAt && gateAt > helperAt)) {
  problems.push("带活副本必须是进闸门的第一件事，否则提权补清会被当成第二个用户挡掉");
}
// 提权重启裸着参数起的那一份，和用户双击没有任何区别，闸门一定把它判成第二个用户。
if (bridgeRs.includes("launch_elevated_with(&[])")) {
  problems.push("提权重启还带着空参数：闸门会把它当成第二个用户，提权后一个窗口都不开");
}
// 更新重启同理：命令行认不出来，只能靠环境变量，缺了这一句装完更新 Dockio 就没了。
if (!updRs.includes('std::env::set_var("DOCKIO_HANDOFF", "1");')) {
  problems.push("更新装完重启没打换手标记，新进程会被闸门合并掉");
}

// 界面侧与桥接：状态要能核对，不能只是一句承诺。
need("tauri.ts", bridge, "export interface InstanceState");
need("tauri.ts", bridge, "export function getInstanceState(): Promise<InstanceState>");
need("Settings.tsx", settingsUi, "data-single-instance=");
need("Settings.tsx", settingsUi, "data-instance-merged=");
need("Settings.tsx", settingsUi, 't("settings.singleInstanceMerged", { count: instance.merged })');
for (const key of [
  "singleInstance",
  "singleInstanceOnly",
  "singleInstanceHint",
  "singleInstanceMerged",
  "singleInstanceQuiet",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 重复启动的可见回执：合并这件事必须能看见，否则「只允许一个实例」跟软件抽风同形。
const receiptUi = read("src/components/MergeReceipt.tsx");
const layoutUi = read("src/components/Layout.tsx");
need("single_instance/mod.rs", inst, 'const REQUEST_LOGIN: &str = "login\\n";');
need("single_instance/mod.rs", inst, "const RECENT_LIMIT: usize");
need("single_instance/mod.rs", inst, 'const MERGED_EVENT: &str = "instance://merged";');
need("single_instance/mod.rs", inst, "static MERGES: Mutex<VecDeque<MergeEntry>>");
need("single_instance/mod.rs", inst, "pub fn source(self) -> &'static str");
need("single_instance/mod.rs", inst, "fn request_of(intent: Intent) -> MergeKind");
need("single_instance/mod.rs", inst, "fn note_merged(kind: MergeKind, at: Instant) -> u64");
need("single_instance/mod.rs", inst, "fn push_recent(log: &mut VecDeque<MergeEntry>");
need("single_instance/mod.rs", inst, "let Some(kind) = parse_request(&line)");
need("single_instance/mod.rs", inst, "pub struct MergedEvent");
need("single_instance/mod.rs", inst, "pub struct MergeRecord");
need("single_instance/mod.rs", inst, "pub recent: Vec<MergeRecord>");
need("tauri.ts", bridge, "export interface MergedEvent");
need("tauri.ts", bridge, "export function onInstanceMerged(");
need("tauri.ts", bridge, 'export const INSTANCE_MERGED_EVENT = "instance://merged";');
need("tauri.ts", bridge, "recent: MergeRecord[];");
need("MergeReceipt.tsx", receiptUi, "data-merge-receipt=");
need("MergeReceipt.tsx", receiptUi, "data-merge-total=");
need("MergeReceipt.tsx", receiptUi, "onInstanceMerged(");
need("MergeReceipt.tsx", receiptUi, "t(\"settings.instanceDismiss\")");
need("Layout.tsx", layoutUi, "<MergeReceipt />");
need("Settings.tsx", settingsUi, "data-instance-recent=");
need("Settings.tsx", settingsUi, "data-merge-source=");
need("Settings.tsx", settingsUi, "instance.recent.slice(0, RECENT_SHOWN)");
need("Settings.tsx", settingsUi, "const RECENT_SHOWN = 3;");

// 事件必须真的发出去，否则界面那一行永远是空的。
if (!inst.includes("app.emit(") || !inst.includes("MERGED_EVENT")) {
  problems.push("合并了却没发回执事件：界面顶部那一行永远不出现，用户只看到窗口莫名跳出来");
}
// 登录自启那一份只记账不抢焦点：show_main 必须落在 User 分支里。
const serveAt = inst.indexOf("pub fn serve(listener: TcpListener, app: tauri::AppHandle)");
const userOnlyAt = inst.indexOf("if kind == MergeKind::User {", serveAt);
const showAt = inst.indexOf("show_main(&handle)", serveAt);
if (!(serveAt > -1 && userOnlyAt > serveAt && showAt > userOnlyAt)) {
  problems.push("登录自启也会叫窗口：用户正在别处干活，窗口被拽到前台");
}
// 回执要能关掉：只弹不收的浮层比没有更烦。
if (!receiptUi.includes("setEvent(null)")) {
  problems.push("合并回执没有关掉的出口");
}
// 回执必须挂在主内容外层，否则换页就没了，用户在设置页时看不到刚发生的事。
const layoutOutletAt = layoutUi.indexOf("<Outlet />");
const layoutReceiptAt = layoutUi.indexOf("<MergeReceipt />");
if (!(layoutReceiptAt > -1 && layoutOutletAt > layoutReceiptAt)) {
  problems.push("合并回执不在主内容之外：一换页就丢，跨页看不到");
}
for (const key of [
  "instanceSrcUser",
  "instanceSrcLogin",
  "instanceAgoSec",
  "instanceAgoMin",
  "instanceAgoHour",
  "instanceMergedNow",
  "instanceDismiss",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 回执能摊开看：折叠时一句交代，展开后每一列都得是真的（序号 / 来源 / 几点 / 叫没叫窗口）。
// 只报「合并了」等于让用户继续猜——这一段的判据就是「猜不动」。
const reportLib = read("src/lib/instanceReport.ts");
need("single_instance/mod.rs", inst, "struct MergeEntry");
need("single_instance/mod.rs", inst, "fn wall_ms_now() -> u64");
need("single_instance/mod.rs", inst, "pub seq: u64");
need("single_instance/mod.rs", inst, "pub at_ms: u64");
need("single_instance/mod.rs", inst, "pub raised: bool");
need("single_instance/mod.rs", inst, "raised: entry.kind == MergeKind::User");
need("tauri.ts", bridge, "seq: number;");
need("tauri.ts", bridge, "at_ms: number;");
need("tauri.ts", bridge, "raised: boolean;");
need("instanceReport.ts", reportLib, "export function clockStamp(ms: number): string");
need("instanceReport.ts", reportLib, "export function buildInstanceReport(");
need("instanceReport.ts", reportLib, "source=${record.source} raised=${record.raised}");
need("MergeReceipt.tsx", receiptUi, "data-merge-toggle");
need("MergeReceipt.tsx", receiptUi, "data-merge-expanded=");
need("MergeReceipt.tsx", receiptUi, "data-merge-detail=");
need("MergeReceipt.tsx", receiptUi, "data-merge-detail-seq=");
need("MergeReceipt.tsx", receiptUi, "data-merge-detail-raised=");
need("MergeReceipt.tsx", receiptUi, "clockStamp(record.at_ms)");
need("Settings.tsx", settingsUi, "data-instance-report-copy");
need("Settings.tsx", settingsUi, "data-instance-report-copied=");
need("Settings.tsx", settingsUi, "await writeClipboardText(buildInstanceReport(instance");

// 展开时不许自己收：用户正在读的那一屏被定时器收掉，比没有回执更糟。
if (!receiptUi.includes("if (expandedRef.current) return;")) {
  problems.push("回执的自动收没有看展开态：展开半秒就被收走");
}
if (!receiptUi.includes("if (expanded) window.clearTimeout(timer.current);")) {
  problems.push("展开后没停表：还在跑的那个定时器会把摊开的流水收掉");
}
// 复制出去的是全量：这里把 recent 截断成三条，等于把「要追溯」变成「看个大概」。
if (reportLib.includes("state.recent.slice(")) {
  problems.push("复制诊断里截断了记录：要给别人看的时候只给出最近几条");
}
// raised 只能来自后端记账，前端不许用 source 猜——登录自启在某些路径下也可能叫窗口。
if (/record\.source\s*===\s*["']user["']/.test(reportLib)) {
  problems.push("复制诊断用来源猜「有没有叫窗口」：这一列必须取后端的 raised");
}
// 剪贴板走既有命令，不留一条没人维护的第二条通路。
if (receiptUi.includes("navigator.clipboard") || settingsUi.includes("navigator.clipboard")) {
  problems.push("界面绕过 write_clipboard_text 直接用 navigator.clipboard：权限模型不一样，会静默失败");
}
for (const key of [
  "instanceExpand",
  "instanceCollapse",
  "instanceRaised",
  "instanceKeptQuiet",
  // 段标题当时叫 instanceRecentTitle，现在设置页改成一句 `singleInstanceMerged`
  //（「本次运行合并了 {count} 次重复启动」）。断的是「这一段标题必须存在」，键名跟着界面走。
  "singleInstanceMerged",
  "instanceCopyReport",
  "instanceCopied",
  "instanceCopyFailed",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 重复启动可对账：本次 + 上次运行两段。
// 判据是「关机前那一笔还找得到」——流水必须落盘、必须能读坏文件、必须裁得住，
// 界面上两段必须各自标出来源；缺任一条，两段就退化成一句「合并了 N 次」。
need("single_instance/mod.rs", inst, 'const RUN_LOG_FILE: &str = "instance.runs.log"');
need("single_instance/mod.rs", inst, "saturating_sub(RUN_LOG_BLOCKS)");
// 留存窗口必须覆盖一次验收流程：⑭ 与 ⑮ 各自要一块不同的收尾记录，
// 只留 2 块会让两项判据互相挤掉（2026-12-25 真机踩到）。
const runBlocks = (inst.match(/const RUN_LOG_BLOCKS: usize = (\d+);/) || [])[1];
// 开新块时必须把整窗历史带过去：只 format 上一块，窗口再大也只有两块。
if (!inst.includes("fn roll_run_log(")) {
  problems.push("没有 roll_run_log：开新块时会扔掉历史，两项验收的证据还是会互相顶掉");
}
if (inst.includes("std::slice::from_ref(block)")) {
  problems.push("start_run_log 又只把上一块写回了：留存窗口失效");
}
if (!runBlocks || Number(runBlocks) < 6) {
  problems.push("运行块只留 " + runBlocks + " 块：验完一项，另一项的证据就被挤掉了");
}
need("single_instance/mod.rs", inst, "const RUN_LOG_RECORDS: usize = 20");
need("single_instance/mod.rs", inst, "const PREV_DISPLAY_LIMIT: usize");
need("single_instance/mod.rs", inst, "const BURST_WINDOW_MS: u64");
need("single_instance/mod.rs", inst, "pub struct RunBlock");
need("single_instance/mod.rs", inst, "pub struct RunEntry");
need("single_instance/mod.rs", inst, "pub fn parse_runs(text: &str) -> Vec<RunBlock>");
need("single_instance/mod.rs", inst, "pub fn format_runs(blocks: &[RunBlock]) -> String");
need("single_instance/mod.rs", inst, "fn start_run_log() -> Option<RunBlock>");
need("single_instance/mod.rs", inst, "fn append_run_entry(entry: RunEntry)");
need("single_instance/mod.rs", inst, "append_run_entry(RunEntry { wall_ms, kind });");
need("single_instance/mod.rs", inst, "let previous = start_run_log();");
need("single_instance/mod.rs", inst, "pub previous: Option<PreviousRun>");
need("single_instance/mod.rs", inst, "pub burst: u64");
need("single_instance/mod.rs", inst, "fn burst_count(entries: &VecDeque<MergeEntry>, now_ms: u64) -> u64");
need("single_instance/mod.rs", inst, "fn previous_run_view(block: &RunBlock) -> PreviousRun");
need("single_instance/mod.rs", inst, "saturating_sub(RUN_LOG_RECORDS)");
need("single_instance/mod.rs", inst, "saturating_sub(RUN_LOG_BLOCKS)");
need("tauri.ts", bridge, "export interface PreviousRun");
need("tauri.ts", bridge, "export interface PrevRecord");
need("tauri.ts", bridge, "previous: PreviousRun | null;");
need("tauri.ts", bridge, "burst: number;");
need("MergeReceipt.tsx", receiptUi, "const BURST_SHOWN = 3;");
need("MergeReceipt.tsx", receiptUi, "data-merge-prev-run=");
need("MergeReceipt.tsx", receiptUi, "data-merge-prev-source=");
need("MergeReceipt.tsx", receiptUi, "data-merge-burst=");
need("MergeReceipt.tsx", receiptUi, "detail.burst >= BURST_SHOWN");
need("MergeReceipt.tsx", receiptUi, 't("settings.instancePrevRun")');
need("Settings.tsx", settingsUi, "data-instance-prev=");
need("Settings.tsx", settingsUi, "clockStamp(instance.previous.started_ms)");
need("instanceReport.ts", reportLib, "## previous run");
need("instanceReport.ts", reportLib, "burst_10m:");
for (const key of [
  "instanceThisRun",
  "instancePrevRun",
  "instancePrevEmpty",
  "instancePrevMerged",
  "singleInstanceQuietPrev",
  "instanceBurst",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}
// 读坏文件不能挡住开机：解析和读盘都不许把错误往上抛。
if (/fn parse_runs[\s\S]{0,900}?\?;/.test(inst)) {
  problems.push("读流水会因一行坏数据整块失败：手改过或半截写入就开不了机");
}
if (!inst.includes("std::fs::read_to_string(&path).unwrap_or_default()")) {
  problems.push("首次运行（文件还不存在）被当成错误：上一块流水永远读不到");
}
// 登录自启不算「你点了没反应」：连点提示只认用户自己按的那一类。
if (!/fn burst_count[\s\S]{0,600}?MergeKind::User/.test(inst)) {
  problems.push("连点计数没按来源过滤：开机自启一次也会被说成「你点了三次」");
}
// 没有上次记录时不许编一张空表冒充——两段的区别就在「有没有」。
if (!reportLib.includes("if (state.previous === null)")) {
  problems.push("复制诊断里没有上次运行那一段：交出去以后又只剩本次");
}
if (!receiptUi.includes("detail.previous === null ?")) {
  problems.push("回执的「上次运行」没有空态：第一次运行会显示一个空白栏");
}

// 上次是怎么结束的：三种正常收尾各记一笔，没记上就是被掐掉的。
// 判据是「肯承认不知道」——把没有收尾的记录默认说成正常退出，等于替用户把崩溃
// 说成他自己关的，这一栏就再也没有信息量。
const updaterRs = read("src-tauri/src/core/updater.rs");
need("single_instance/mod.rs", inst, "pub enum ExitKind");
need("single_instance/mod.rs", inst, "pub struct RunEnd");
need("single_instance/mod.rs", inst, "pub ended: Option<RunEnd>");
need("single_instance/mod.rs", inst, "pub fn note_exit(kind: ExitKind)");
need("single_instance/mod.rs", inst, 'ExitKind::Elevated => "elevated"');
need("single_instance/mod.rs", inst, "if EXIT_NOTED.swap(true, Ordering::SeqCst)");
need("single_instance/mod.rs", inst, 'format!("E {}\\t{}\\n"');
need("single_instance/mod.rs", inst, "end.wall_ms, end.kind.source()");
need("single_instance/mod.rs", inst, "pub ended: Option<PrevEnd>");
need("main.rs", mainRs, "tauri::RunEvent::Exit");
need("main.rs", mainRs, "modules::single_instance::note_exit(");
need("updater.rs", updaterRs, "single_instance::ExitKind::Update");
need("bridge/mod.rs", bridgeRs, "single_instance::ExitKind::Elevated");
need("tauri.ts", bridge, "ended: PrevEnd | null;");
need("tauri.ts", bridge, 'kind: "normal" | "update" | "elevated" | "panic";');
need("instanceReport.ts", reportLib, "export function exitKindKey(");
need("instanceReport.ts", reportLib, "last_exit=");
need("MergeReceipt.tsx", receiptUi, "data-merge-prev-ended=");
need("MergeReceipt.tsx", receiptUi, "clockStamp(detail.previous.ended.at_ms)");
need("Settings.tsx", settingsUi, "t(exitKindKey(instance.previous.ended.kind))");
for (const key of [
  "instanceExitNormal",
  "instanceExitUpdate",
  "instanceExitElevated",
  "instanceExitUnknown",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}
// 认不出的结局不许猜成正常退出。
if (!/fn parse\(text: &str\) -> Option<Self>[\s\S]{0,400}?_ => None/.test(inst)) {
  problems.push("收尾原因是穷举匹配而不是只认已知三种：手改过的值会被当成正常退出");
}
// 更新重启会被 Exit 再记一笔「正常退出」，真结局只许留一次。
if (!inst.includes("if EXIT_NOTED.swap(true, Ordering::SeqCst)")) {
  problems.push("收尾可以记多次：更新重启的结局会被后写的「正常退出」盖掉");
}
// 被合并掉的第二份退出不是「Dockio 关了」，不许动上一块流水。
if (!/pub fn note_exit[\s\S]{0,300}?!PRIMARY\.load\(Ordering::Relaxed\)/.test(inst)) {
  problems.push("note_exit 不看自己是不是唯一实例：第二份退出会把别人的账写脏");
}
// 三处入口都要落盘：只接一处，另外两条重启路径下次开机就变成「被掐掉」。
for (const [name, src, token] of [
  ["main.rs", mainRs, "RunEvent::Exit"],
  ["updater.rs", updaterRs, "ExitKind::Update"],
  ["bridge/mod.rs", bridgeRs, "ExitKind::Elevated"],
]) {
  if (!src.includes(token)) problems.push(`${name} 没接收尾记账：这条退出路径下次开机会显示成被强制结束`);
}

// B1：启动来源与频次。四块一套判据——
// ①来源四档穷举、②台账只记持闸门那一份、③7 天窗口不许写成「全部」、④四处显示同源。
need("single_instance/mod.rs", inst, "pub enum LaunchSource");
for (const [variant, name] of [
  ["Boot", "boot"],
  ["Manual", "manual"],
  ["Update", "update"],
  ["Elevated", "elevated"],
]) {
  need("single_instance/mod.rs", inst, `LaunchSource::${variant} => "${name}"`);
}
need("single_instance/mod.rs", inst, "pub fn pick_launch_source(");
// 装完更新那次重启同时带 --elevated-restart，两个信号必然同时在：更新必须优先，
// 否则「更新后重启」在提权设置下永远判不过（2026-12-25 真机踩到）。
const pickFn = (inst.split("pub fn pick_launch_source")[1] || "").split("fn origin_log_path")[0];
if (pickFn.indexOf("LaunchSource::Update") < 0 || pickFn.indexOf("LaunchSource::Update") > pickFn.indexOf("LaunchSource::Elevated")) {
  problems.push("来源合成里「更新」没排在「提权」之前：提权设置一开，更新永远记成提权");
}
need("single_instance/mod.rs", inst, "pub fn parse_origins(");
need("single_instance/mod.rs", inst, "pub fn origin_summary(");
need("single_instance/mod.rs", inst, "const ORIGIN_WINDOW_MS: u64 = 7 * 24 * 60 * 60 * 1000;");
need("single_instance/mod.rs", inst, "pub origin: Option<&'static str>");
need("single_instance/mod.rs", inst, "pub origins: Vec<OriginCount>");
need("single_instance/mod.rs", inst, "pub origins_total: u64");
need("tauri.ts", bridge, "origins_total: number;");
if (!/fn record_launch[\s\S]{0,900}?rows\.push\(\(now, source\)\)/.test(inst)) {
  problems.push("启动台账没在闸门立住之后写：第二份被合并的启动也会被算成一次开机");
}
if (!/PRIMARY\.store\(true, Ordering::Relaxed\);[\s\S]{0,400}?record_launch\(source\);/.test(inst)) {
  problems.push("record_launch 不在拿闸门之后：Helper 副本会往台账里加假行");
}
// 7 天窗口必须真按时间过筛，不许把台账整份当成「近 7 天」。
if (!/now_ms - \*ms > ORIGIN_WINDOW_MS/.test(inst)) {
  problems.push("启动频次没按 7 天过筛：一个月前的记录也会算进「近 7 天」");
}
// 时间被往回调过时不许把记录算成「刚发生」。
if (!/if \*ms > now_ms \|\| now_ms - \*ms > ORIGIN_WINDOW_MS/.test(inst)) {
  problems.push("启动频次没排掉「记录比现在还晚」的行：改过系统时间会算出假频次");
}
// main.rs 的三个信号必须都传进来：只传一个，提权重启会被记成「手动打开」。
// 「更新」这个信号现在由落盘标记与环境变量合成一个变量（updated）再传，判据随之改名；
// 两个来源缺一不可，单靠环境变量认不出安装器拉起的那一份。
if (!/pick_launch_source\([\s\S]{0,200}?launched_at_login[\s\S]{0,200}?updated[\s\S]{0,200}?--elevated-restart/.test(mainRs)) {
  problems.push("main.rs 没把三个启动信号一起交给来源判定：提权/更新会被记成手动");
}
if (!/let updated = [\s\S]{0,160}?take_update_handoff\(\)[\s\S]{0,120}?restart_marker_set\(\)/.test(mainRs)) {
  problems.push("main.rs 的更新信号只认了其中一路：安装器拉起的或自重启的会有一路记成手动");
}
need("tauri.ts", bridge, 'export type LaunchSourceName = "boot" | "manual" | "update" | "elevated";');
need("tauri.ts", bridge, "export interface OriginCount");
need("tauri.ts", bridge, "origin: LaunchSourceName | null;");
need("tauri.ts", bridge, "origins_total: number;");
need("instanceReport.ts", reportLib, "export function originKey(");
need("instanceReport.ts", reportLib, "origins_7d:");
need("Settings.tsx", settingsUi, "data-instance-origin=");
need("Settings.tsx", settingsUi, "data-instance-origins7d=");
need("Settings.tsx", settingsUi, "data-origin-source=");
need("MergeReceipt.tsx", receiptUi, "data-merge-origin=");
for (const key of [
  "instanceOriginLabel",
  "instanceOriginBoot",
  "instanceOriginManual",
  "instanceOriginUpdate",
  "instanceOriginElevated",
  "instanceOrigins7d",
  "instanceOriginsNone",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}

// 一次出包两块（1.5.0-Alpha1）：①崩溃单独记账 ②上次运行跑了多久。
// ①的判据是「崩溃不再混进『没记上』」——发布构建 panic=abort，钩子是唯一机会；
// ②的判据是「算不出就别算」——墙钟倒退时写 0 等于替用户编一个时长。
need("single_instance/mod.rs", inst, "ExitKind::Panic => \"panic\"");
need("single_instance/mod.rs", inst, '"panic" => Some(ExitKind::Panic)');
need("single_instance/mod.rs", inst, "pub duration_ms: Option<u64>");
need("single_instance/mod.rs", inst, "end.wall_ms.checked_sub(block.started_ms)");
need("main.rs", mainRs, "single_instance::note_exit(modules::single_instance::ExitKind::Panic)");
need("tauri.ts", bridge, '"normal" | "update" | "elevated" | "panic"');
need("tauri.ts", bridge, "duration_ms: number | null;");
need("instanceReport.ts", reportLib, "export function spanParts(");
need("instanceReport.ts", reportLib, "duration_ms=");
need("MergeReceipt.tsx", receiptUi, "spanParts(detail.previous.duration_ms).key");
need("Settings.tsx", settingsUi, "spanParts(instance.previous.duration_ms).key");
for (const key of [
  "instanceExitPanic",
  "instanceSpanLabel",
  "instanceSpanSec",
  "instanceSpanMin",
  "instanceSpanHour",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}
// 崩溃这一笔必须在写 panic.log 之前：顺序反了就可能只有日志没有 E 行。
if (!/note_exit\(modules::single_instance::ExitKind::Panic\);[\s\S]{0,600}?panic\.log/.test(mainRs)) {
  problems.push("panic 钩子里先写日志再记结局：abort 后可能只剩日志，下次开机又变成「没记上」");
}
// 时长不许拿「现在」凑：没有收尾就没有时长。
if (/duration_ms[\s\S]{0,200}?wall_ms_now\(\)/.test(inst)) {
  problems.push("上次运行的时长用「现在」凑出来：没有收尾的那次会被算成跑到此刻");
}
// 墙钟倒退必须留空，不许 clamp 成 0 冒充「跑了 0 秒」。
if (!/duration_ms: block[\s\S]{0,200}?checked_sub/.test(inst)) {
  problems.push("时长没做「算不出就留空」：时钟被调早会报出假时长");
}

// B2 单实例的边界。四块一套判据——
// ⑤端点孤儿自愈、⑥「没送进来」的兩种病因、⑦四条无用命令真删掉、⑧流水按时间留。
need("single_instance/mod.rs", inst, "pub enum InheritedEndpoint");
// 三种结局必须能一眼分开：默认外部标签会变成 {"Orphan":{…}}，界面得先解壳。
need("single_instance/mod.rs", inst, '#[serde(tag = "state", rename_all = "lowercase")]');
need("single_instance/mod.rs", inst, "Orphan { pid: u32, port: u16 }");
need("single_instance/mod.rs", inst, "Live { pid: u32, port: u16 }");
need("single_instance/mod.rs", inst, "const PROBE_TIMEOUT_MS: u64 = 300;");
need("tauri.ts", bridge, '| { state: "orphan"; pid: number; port: number }');
need("tauri.ts", bridge, '| { state: "live"; pid: number; port: number }');
// 端口探测必须是「连一下」，不能看 pid 活没活：pid 会被系统复用，端口不会说谎。
if (!/fn endpoint_listening[\s\S]{0,300}?connect_timeout/.test(inst)) {
  problems.push("端点存活判定没真连一次：pid 复用后会把活着的端点当孤儿删掉");
}
// 接管必须发生在 bind/write 之前：先写后读，自己的残文件就再也认不出来了。
if (!/fn publish_endpoint[\s\S]{0,600}?inherited_endpoint[\s\S]{0,600}?TcpListener::bind/.test(inst)) {
  problems.push("端点接管放在 bind 之后：残文件会被自己刚写的端点盖掉，孤儿永远清不掉");
}
need("single_instance/mod.rs", inst, "pub enum Delivery");
need("single_instance/mod.rs", inst, '"no-endpoint"');
need("single_instance/mod.rs", inst, '"no-answer"');
need("single_instance/mod.rs", inst, "const UNREACHED_KEEP_MS");
need("single_instance/mod.rs", inst, "pub fn parse_unreached(");
need("single_instance/mod.rs", inst, "pub fn unreached_summary(");
need("single_instance/mod.rs", inst, "pub unreached_7d: u64");
need("single_instance/mod.rs", inst, "pub unreached_last_ms: Option<u64>");
need("single_instance/mod.rs", inst, "pub inherited_endpoint: Option<InheritedEndpoint>");
// 「没送进来」必须真落账：只 eprintln 等于用户永远查不到这件事发生过。
if (!/let delivery = ask_holder\(kind\);[\s\S]{0,400}?record_unreached\(reason\)/.test(inst)) {
  problems.push("ask_holder 的结局没落盘：点了没反应这件事只留在 stderr 里");
}
need("Settings.tsx", settingsUi, "data-instance-unreached=");
need("Settings.tsx", settingsUi, 'data-instance-endpoint="orphan"');
need("Settings.tsx", settingsUi, 'data-instance-endpoint="live"');
need("instanceReport.ts", reportLib, "inherited_endpoint:");
need("instanceReport.ts", reportLib, "unreached_7d:");
for (const key of [
  "instanceUnreached",
  "instanceEndpointOrphan",
  "instanceEndpointLive",
]) {
  need("zh-CN.ts", zh, key + ":");
  need("en-US.ts", en, key + ":");
}
// 端点残留不许悄悄盖掉：还有一份在听时必须说出来（那是第二个 Dockio 的现场）。
if (!/InheritedEndpoint::Live \{ pid, port \}/.test(inst)) {
  problems.push("端点还在听时不记 Live：第二个 Dockio 会静默顶掉前一个的端点");
}
// ⑦ 四条命令真的删掉了——只在界面隐藏入口不算删，命令还在就是可被调用的死代码。
for (const dead of [
  "cleanup_checkup_union",
  "cleanup_checkup_snooze_kind",
  "cleanup_checkup_unsnooze_kind",
  "cleanup_checkup_unsnooze_all",
]) {
  for (const [name, src] of [
    ["bridge/mod.rs", bridgeRs],
    ["main.rs", mainRs],
    ["tauri.ts", bridge],
  ]) {
    if (src.includes(dead)) problems.push(`${name} 还留着 ${dead}：没有调用者的命令不该继续挂在注册表上`);
  }
}
// 但被它们连带用到的取数函数必须留着，否则归口页会跟着塌。
for (const kept of ["fn union_rows_of(", "fn checkup_docks_of("]) {
  if (!bridgeRs.includes(kept)) problems.push(`bridge/mod.rs 少了 ${kept}：删命令时把还在用的取数也删了`);
}
// ⑧ 流水上限按时间给，不按条数给：一天被点三十次的人不该在第三天丢账。
need("single_instance/mod.rs", inst, "const RUN_ENTRY_KEEP_MS");
if (/const RUN_LOG_RECORDS: usize = 20;/.test(inst)) {
  problems.push("合并流水还是「每块 20 条」：点得多的一天就把当天的账挤掉了");
}
if (!/filter\(\|entry\| newest\.saturating_sub\(entry\.wall_ms\) <= RUN_ENTRY_KEEP_MS\)/.test(inst)) {
  problems.push("流水裁剪没按时间窗：写得再多也只是条数上限换了个数字");
}

// B3 体检页出口补全。三块一套判据——
//   ⑨ 回收站卡片：空了不给破拆按钮、旧读数要说出来、上次清空要能回看；
//   ⑩ 只报档（休眠/页面文件）必须给系统出口，且出口只认两个写死的目标；
//   ⑪ 建议卡默认收起，收起态不许问后端。
{
  const logRs = read("src-tauri/src/modules/cleanup_log/mod.rs");
  const junkUi = read("src/components/SystemJunkView.tsx");
  const adviceUi = read("src/components/CleanupAdvice.tsx");

  // ⑨ 后端：最近一次清空从台账取，失败那次也认。
  need("cleanup_log/mod.rs", logRs, "pub fn last_recycle_clear(");
  need("cleanup_log/mod.rs", logRs, "pub fn last_recycle_clear_of(");
  need("bridge/mod.rs", bridgeRs, "pub fn recycle_bin_last(");
  need("bridge/mod.rs", bridgeRs, "pub struct RecycleBinLast");
  need("main.rs", mainRs, "bridge::recycle_bin_last,");
  need("tauri.ts", bridge, "export interface RecycleBinLast");
  need("tauri.ts", bridge, "export function recycleBinLast(");
  // 认最近的那条，不认第一条：台账是追加写的，取第一条会永远停在最早那次。
  if (!/max_by_key\(\|e\| e\.at\)/.test(logRs)) {
    problems.push("上次清空取的不是最近一条：台账追加写，取首条会永远报第一次");
  }
  // 失败那次字节是 0，若按「字节大于 0」筛就会被跳过——那正是最该被看见的一次。
  if (/last_recycle_clear[\s\S]{0,400}?filter\(\|e\| e\.bytes > 0\)/.test(logRs)) {
    problems.push("上次清空把 0 字节那次滤掉了：清空失败正好是 0 字节，等于永远看不见失败");
  }
  // 前端：空态、混合读数、上次清空三处出口，以及空态时禁用破拆按钮。
  need("Dashboard.tsx", dash, "const binEmpty =");
  need("Dashboard.tsx", dash, "const binMixed =");
  need("Dashboard.tsx", dash, "loadBinLast");
  need("Dashboard.tsx", dash, 'data-bin-last={binLast.ok ? "ok" : "failed"}');
  if (!/disabled=\{[^}]*binEmpty[^}]*\}/.test(dash)) {
    problems.push("回收站空着时「马上清空」还能点：那是一次纯破坏性动作，只会写一条「清空 0 项」");
  }
  for (const key of ["binEmpty", "binMixedAt", "binLastOk", "binLastFailed"]) {
    need("zh-CN.ts", zh, key + ":");
    need("en-US.ts", en, key + ":");
  }

  // ⑩ 只报档的出口：命令写死两个目标，别做成万能 cmd start。
  need("bridge/mod.rs", bridgeRs, "pub fn open_system_settings(");
  need("main.rs", mainRs, "bridge::open_system_settings,");
  need("tauri.ts", bridge, "export function openSystemSettings(");
  if (!/ms-settings:powersleep/.test(bridgeRs)) {
    problems.push("休眠档没有系统出口：20 GB 的 hiberfil 只报不给出路，用户只能自己翻设置");
  }
  if (!/SystemPropertiesAdvanced\.exe/.test(bridgeRs)) {
    problems.push("页面文件档没有系统出口：虚拟内存那页只能从系统属性进");
  }
  if (/Command::new\("cmd"\)/.test(bridgeRs) && /open_system_settings[\s\S]{0,600}?Command::new\("cmd"\)/.test(bridgeRs)) {
    problems.push("系统出口走 cmd：把用户传的目标拼进命令行就是一条万能 start");
  }
  need("SystemJunkView.tsx", junkUi, "const SYSTEM_EXIT");
  need("SystemJunkView.tsx", junkUi, "data-system-exit=");
  need("SystemJunkView.tsx", junkUi, "!row.deletable && row.present && SYSTEM_EXIT[row.id]");
  // swapfile 不给出口：那是 Windows 自己生成的，用户在系统里也改不了。
  if (/swapfile:\s*"(hibernate|pagefile)"/.test(junkUi)) {
    problems.push("swapfile 也给了系统出口：系统里没有对应的开关，点过去只会让人空转");
  }
  for (const key of ["sysJunkSystemExit", "sysJunkSystemExitPagefileHint"]) {
    need("zh-CN.ts", zh, key + ":");
    need("en-US.ts", en, key + ":");
  }

  // ⑪ 建议卡默认收起：收起态不查后端，展开才查。
  if (!/useState\(false\)/.test(adviceUi)) {
    problems.push("建议卡不是默认收起：一进体检页就铺满建议");
  }
  if (!/if \(!open\) return;/.test(adviceUi)) {
    problems.push("建议卡收起时仍在查后端：收起态不该为一次没人看的查询付代价");
  }
  need("CleanupAdvice.tsx", adviceUi, "data-advice-toggle={open ? \"open\" : \"closed\"}");
  for (const key of ["caShow", "caHide", "caCollapsed"]) {
    need("zh-CN.ts", zh, key + ":");
    need("en-US.ts", en, key + ":");
  }
}

// B4 清理与体积。两块一套判据——
//   ⑫ 回收站按卷真清：清前清后两次读数差才算释放，「系统回成功」不算；
//   ⑬ 排除规则下沉：临时文件与系统占用两条固定动作路径也得认规则。
{
  const recy = read("src-tauri/src/modules/recycle_bin/mod.rs");
  const tempRs = read("src-tauri/src/modules/temp_files/mod.rs");
  const junkRs = read("src-tauri/src/modules/system_junk/mod.rs");
  const schedRs = read("src-tauri/src/core/scheduler.rs");
  const planRs = read("src-tauri/src/modules/cleanup_plan/mod.rs");

  // ⑫ 三个「必须自己长出来」的能力：按卷、限时、前后对账。
  need("recycle_bin/mod.rs", recy, "pub struct EmptyDrive");
  need("recycle_bin/mod.rs", recy, "pub fn empty_drives(");
  need("recycle_bin/mod.rs", recy, "fn normalize_root(");
  need("recycle_bin/mod.rs", recy, "fn resolve_roots(");
  // 预算按卷给：并发调 SHEmptyRecycleBinW 会互相卡死（2026-12-29 三条对照：单线程 0 s
  // 返回、四线程只回一条），所以清空改逐卷串行、每卷一份预算；这个常量消失就等于
  // 「限时」被人摘掉了。
  need("recycle_bin/mod.rs", recy, "const EMPTY_DRIVE_BUDGET");
  need("recycle_bin/mod.rs", recy, "const HR_ACCESS_DENIED");
  need("recycle_bin/mod.rs", recy, "fn verdict(");
  // 真机事实：装了 HIPS（火绒）的机器上只能走系统接口，删文件一律 Access denied。
  if (!/SHEmptyRecycleBinW/.test(recy)) {
    problems.push("回收站清空不走系统接口了：$RECYCLE.BIN 被 HIPS 拦死，逐个删文件只会全拒");
  }
  // 释放量必须是差值。老实现把「清前有多少」当释放量，被拦时就是一条假账。
  if (!/\(self\.before_bytes - self\.after_bytes\)\.max\(0\)/.test(recy)) {
    problems.push("释放量不是清前清后的差：被拦住时会把「本来有多少」记成「清掉多少」");
  }
  if (/freed_bytes[\s\S]{0,160}?self\.before_bytes\b(?!\s*-)/.test(recy)) {
    problems.push("还有把清前体积当释放量的写法：清空失败也会记成回收了整站");
  }
  // 判词必须看差值：系统回 S_OK 但一个没少，是这台机器最常见的假成功。
  if (!/ab < bb \|\| ai < bi/.test(recy)) {
    problems.push("判词不看清后比清前少：系统回成功就直接算清掉，假成功认不出来");
  }
  // 没量到清后的数，不能说清了多少。
  if (!/measured: after\.is_some\(\)/.test(recy)) {
    problems.push("清后没量到也当量到了：慢卷会报一个凭空算出来的释放量");
  }
  // 外部传进来的卷根不能直接喂系统：只认本机固定卷。
  if (!/fixed\.iter\(\)\.any\(\|f\| f == &root\)/.test(recy)) {
    problems.push("按卷清空没校验卷根：任意字符串都能当清空目标传给系统接口");
  }
  // 超时必须如实报，不能装作清完了。
  if (!/"timeout"\.into\(\)/.test(recy)) {
    problems.push("没返回的卷不记超时：界面会显示「已清空」，实际一个字没动");
  }

  // bridge：命令要能吃「只清这几卷」，结果要把每卷结局带回去。
  need("bridge/mod.rs", bridgeRs, "roots: Option<Vec<String>>");
  need("bridge/mod.rs", bridgeRs, "pub struct EmptyBinResult");
  need("bridge/mod.rs", bridgeRs, "pub partial: bool");
  need("bridge/mod.rs", bridgeRs, "pub drives: Vec<recycle_bin::EmptyDrive>");
  need("main.rs", mainRs, "bridge::empty_recycle_bin,");
  if (!/recycle_bin::empty_drives(?:_with_progress)?\(&roots/.test(bridgeRs)) {
    problems.push("bridge 没把用户选的卷传下去：界面勾了 C、D 也会清全部（含 19.7 GB 的 E）");
  }
  need("tauri.ts", bridge, "export interface EmptyBinDrive");
  need("tauri.ts", bridge, "export interface EmptyBinResult");
  need("tauri.ts", bridge, "export function emptyRecycleBin(");
  need("tauri.ts", bridge, "roots?: string[]");

  // 调度器与清理计划：没清干净就不许记成功（否则台账会攒一堆假账）。
  if (!/Ok\(outcome\) if outcome\.partial => ActionResult::failed/.test(schedRs)) {
    problems.push("调度器把「有卷没清成」记成成功：台账里会攒出一堆零释放的成功记录");
  }
  if (!/Ok\(out\) if out\.partial =>/.test(planRs)) {
    problems.push("清理计划把「有卷没清成」记成成功：计划回执会报成已完成");
  }

  // 前端：按盘勾选 + 真实释放回执。
  need("Dashboard.tsx", dash, "const [binUnpicked");
  need("Dashboard.tsx", dash, "const binPicked =");
  need("Dashboard.tsx", dash, "data-bin-drive=");
  need("Dashboard.tsx", dash, "data-bin-drive-picked=");
  need("Dashboard.tsx", dash, 'data-bin-outcome={binOutcome.partial ? "partial" : "ok"}');
  if (!/emptyRecycleBin\(/.test(dash)) {
    problems.push("回收站卡片没接按卷清空命令：勾了盘还是清全部");
  }
  for (const key of [
    "binDrivePick",
    "binOutcomeOk",
    "binOutcomePartial",
    "binBlockedHint",
    "emptyPicked",
    "emptyPickedConfirm",
  ]) {
    need("zh-CN.ts", zh, key + ":");
    need("en-US.ts", en, key + ":");
  }

  // 批 CI（5.6.x）：清空回收站从没成功过以后定下的判据。每一条对应一次真机翻车，
  // 少了哪一条，界面/账上就会重新把「没清成」说成「清掉了」。
  //   CI0 逐卷串行 + 卡住后其余卷报「没轮到」；CI2 进程级互斥；
  //   CI1 只清一部分报「还剩 N 项」；CI3 非本机固定盘列名「没清」；
  //   CI5 预算按项数给；CI6 空卷不算失败；CI7 读数带统计时刻、force 透传。
  {
    const ciRecy = read("src-tauri/src/modules/recycle_bin/mod.rs");
    const serialBody = (ciRecy.match(/pub fn empty_drives_with_progress[\s\S]*?\n\}\n/) || [""])[0];
    if (!serialBody) {
      problems.push("找不到 empty_drives_with_progress：回收站清空的逐卷入口被改了名字，判据没处落");
    } else if (/thread::spawn/.test(serialBody)) {
      problems.push("回收站清空又开了并发线程：真机四条线程同时调 shell 接口只回一条，其余全卡死");
    }
    for (const sym of ["fn skipped_drive(", "fn drive_budget(", "fn split_roots(", "struct EmptyRun", "static EMPTY_RUNNING", "static EMPTY_PENDING"]) {
      need("recycle_bin/mod.rs", ciRecy, sym);
    }
    if (!/blocked_by = Some\(root\.clone\(\)\)/.test(ciRecy)) {
      problems.push("某卷卡住后没记住是谁卡的：后面那些卷会被当成自己的毛病去清");
    }
    for (const t of [
      "fn one_empty_at_a_time",
      "fn pending_blocks_new_run",
      "fn residue_when_only_part_cleared",
      "fn budget_grows_with_items_and_caps",
      "fn empty_bin_is_not_a_failure",
      "fn rejected_roots_are_named_not_dropped",
    ]) {
      need("recycle_bin/mod.rs", ciRecy, t);
    }
    need("recycle_bin/mod.rs", ciRecy, '"residue".into()');
    if (!/还剩 \{ai\} 项（多半有文件正被占用或没有权限）/.test(ciRecy)) {
      problems.push("只清掉一部分的判词不再说还剩几项、为什么：用户会以为清干净了");
    }
    if (!/这卷本来就是空的/.test(ciRecy)) {
      problems.push("空回收站又会被当成「灾难性故障」：再点一次清空就是一次假失败");
    }
    if (!/if matches!\(before, Some\(\(0, 0\)\)\) \{\s*return \("cleared"\.into\(\), "这卷本来就是空的"\.into\(\)\);/.test(ciRecy)) {
      problems.push("空卷那档不再直接判 cleared：空卷再清会被记成清空失败");
    }
    if (!/if rejected\.is_empty\(\)[\s\S]{0,260}?return Err\(RecycleBinError::NoDrive\)/.test(ciRecy)) {
      problems.push("全是非本机固定盘时又回 NoDrive：盘名丢了，界面只能说「没有可统计的固定卷」");
    }
    need("bridge/mod.rs", bridgeRs, "pub rejected_drives: Vec<String>");
    need("bridge/mod.rs", bridgeRs, "不是本机固定盘，没清");
    need("bridge/mod.rs", bridgeRs, '"residue" => format!(');
    if (!/"cleared" => format!\(/.test(bridgeRs)) {
      problems.push("空卷那档的记账文案没带原因：账上只剩「释放 0 B」像没干活");
    }
    need("Dashboard.tsx", dash, "data-bin-rejected=");
    need("Dashboard.tsx", dash, "drive.note");
    need("Dashboard.tsx", dash, "binBlockedDetail");
    need("Dashboard.tsx", dash, "queryRecycleBin(force)");
    need("Dashboard.tsx", dash, "binMeasuredAt");
    for (const key of ["binRejected", "binMeasuredAt"]) {
      need("zh-CN.ts", zh, key + ":");
      need("en-US.ts", en, key + ":");
    }
  }

  // ⑬ 两条固定动作路径必须读同一份规则快照，且目录级命中要先于递归。
  need("temp_files/mod.rs", tempRs, "skips: &SkipSet");
  need("temp_files/mod.rs", tempRs, "pub skipped_rule: usize");
  need("temp_files/mod.rs", tempRs, "pub skipped_rule_bytes: i64");
  need("system_junk/mod.rs", junkRs, "fn purge(path: &Path, skips: &SkipSet, tally: &mut SkipTally)");
  if (!/cleanup_skip::current\(\)/.test(tempRs)) {
    problems.push("临时文件清理没读排除规则：用户点名「这个子目录别动」，走清理照样删干净");
  }
  if (!/cleanup_skip::current\(\)/.test(junkRs)) {
    problems.push("系统占用清理没读排除规则：规则只对「目录目标」生效，固定目标不受约束");
  }
  // 一份快照贯穿整趟：中途改配置不该让同一趟里前后两半用不同规则。
  if ((tempRs.match(/cleanup_skip::current\(\)/g) || []).length > 1) {
    problems.push("临时文件清理取了两份规则快照：同一趟里前后两半可能用不同规则");
  }
  // 目录级必须先判：等递归进去再逐文件跳，空目录回收已经把它动了。
  if (!/is_dir\(\)[\s\S]{0,120}?skips\.hit\(path\)\.is_some\(\)[\s\S]{0,200}?tally\.files \+= 1/.test(junkRs)) {
    problems.push("系统占用没先判目录级规则：递归进去以后再跳过，目录本身已经被动过");
  }
  if (!/skips\.hit\(&path\)\.is_some\(\)/.test(tempRs)) {
    problems.push("临时文件清理没在文件级判规则：本来会删的项没被记成「按规则放过」");
  }
  need("tauri.ts", bridge, "skipped_rule: number");
  need("tauri.ts", bridge, "skipped_rule_bytes: number");
  // 界面必须说出「按规则放过了多少」，否则用户看到「清了 0 字节」以为没生效。
  need("SystemJunkView.tsx", read("src/components/SystemJunkView.tsx"), "data-junk-rule-skipped");
  need("Cleanup.tsx", read("src/pages/Cleanup.tsx"), 't("cleanup.ruleSkipped"');
  for (const key of ["ruleSkipped", "sysJunkRuleSkipped"]) {
    need("zh-CN.ts", zh, key + ":");
    need("en-US.ts", en, key + ":");
  }

  // ⑮ 更新后重启的「交接标记」必须落盘，不能只靠环境变量。
  // 环境变量只在同一进程自己 re-exec 时被继承；装完更新拉起新版本的是 NSIS 安装器，
  // 它继承的是自己的环境，标记传不过去——这一条漏了，启动台账会把更新记成手动打开。
  need("single_instance/mod.rs", inst, 'const UPDATE_HANDOFF_FILE: &str = "instance.update-handoff"');
  need("single_instance/mod.rs", inst, "const UPDATE_HANDOFF_KEEP_MS: u64");
  need("single_instance/mod.rs", inst, "pub fn mark_update_handoff()");
  need("single_instance/mod.rs", inst, "pub fn take_update_handoff() -> bool");
  if (!/remove_file\(dir\.join\(UPDATE_HANDOFF_FILE\)\)/.test(inst)) {
    problems.push("交接标记读完没删：一笔标记会被反复认领，用户之后每次双击都被记成更新重启");
  }
  if (!/now\.saturating_sub\(stamp\) <= UPDATE_HANDOFF_KEEP_MS/.test(inst)) {
    problems.push("交接标记没有有效期：盘上留一份旧标记，很久以后的手动启动也会记成更新");
  }
  // 顺序也要对：先落盘、再退出，退出后进程就没了。
  if (
    !/mark_update_handoff\(\);[\s\S]{0,600}?DOCKIO_HANDOFF/.test(updaterRs) &&
    !/DOCKIO_HANDOFF[\s\S]{0,600}?mark_update_handoff\(\);/.test(updaterRs)
  ) {
    problems.push("更新器没写交接标记：装完更新新版本起来只能记成「手动打开」，⑮ 永远判不过");
  }
  if (!/take_update_handoff\(\)[\s\S]{0,120}?restart_marker_set\(\)/.test(mainRs)) {
    problems.push("启动来源没同时认落盘标记与环境变量：安装器拉起的那一份认不出自己是更新交接");
  }
  // 证据读取器必须去 Local 那份 app data 找台账（Rust 侧 instance_dir 就是它）。
  const evidenceScript = read("scripts/check_instance_evidence.cjs");
  need("check_instance_evidence.cjs", evidenceScript, "LOCALAPPDATA");
  if (!/LOCALAPPDATA[\s\S]{0,200}?APPDATA/.test(evidenceScript)) {
    problems.push("证据脚本没落回 Roaming：老机器上台账文件在哪一份都判不出来");
  }

  // B6 ⑰：名字/时间/星期不算改动，清理行为才算——口径一处（Rust），界面照着说。
  need("cleanup_plan/mod.rs", planRs, "pub struct PlanChangeKeys");
  need("cleanup_plan/mod.rs", planRs, "pub cosmetic: Vec<String>");
  need("cleanup_plan/mod.rs", planRs, "pub fn change_keys_of(before: &CleanupPlan, after: &CleanupPlan) -> PlanChangeKeys");
  // 行为键那一段不许碰 name/time/days：碰了就会给「改个名字」建对照试验。
  const behaviorFn = (planRs.split("pub fn changed_keys_of")[1] || "").split("pub fn change_keys_of")[0];
  for (const field of ["before.name", "before.time", "before.days"]) {
    if (behaviorFn.includes(field)) {
      problems.push(`行为改动里混进了 ${field}：改名字/改时间也会建对照试验，改动账会攒满「无法判定」`);
    }
  }
  // 星期必须按集合比，不能按数组顺序：勾选先后不是配置语义。
  if (!/rows\.sort\(\);[\s\S]{0,80}?rows\.dedup\(\)/.test(planRs)) {
    problems.push("星期没按集合比较：把 mon+sun 换个勾选顺序保存，会被算成一次改动");
  }
  need("bridge/mod.rs", bridgeRs, "pub fn cleanup_plan_change_keys(");
  need("main.rs", mainRs, "bridge::cleanup_plan_change_keys,");
  need("tauri.ts", bridge, "export interface PlanChangeKeys");
  need("tauri.ts", bridge, "export function cleanupPlanChangeKeys(");
  // 界面三种回执各说各的，且带可核对标记。
  need("CleanupPlanView.tsx", read("src/components/CleanupPlanView.tsx"), "data-plan-save-note=");
  for (const key of ["cpSavedTrial", "cpSavedCosmetic", "cpTrialKey_name", "cpTrialKey_time", "cpTrialKey_days"]) {
    need("zh-CN.ts", zh, key + ":");
    need("en-US.ts", en, key + ":");
  }

  // B6 ⑲：test 通道是"最近一次发布"，不分阶段；正式版发出去测试版要跟着走。
  // 但补发历史版本不许把测试版推回去——所以覆盖前必须比版本号。
  const publishPs = read("scripts/publish.ps1");
  if (/if \(\$channel -ne "stable"\) \{[\s\S]{0,400}?\$testManifest/.test(publishPs)) {
    problems.push("test 镜像仍按通道判断：正式版发布后测试版停在旧预发布上，用户看不到新包");
  }
  need("publish.ps1", publishPs, "if ($mirror) {");
  need("publish.ps1", publishPs, "version.py cmp $Version $current");
  need("publish.ps1", publishPs, 'if ($rel -ne "gt")');
  need("version.py", read("scripts/version.py"), "def compare(a: Version, b: Version) -> int:");

  // ⑮ 真机踩到的那条：交接必须写在「下载完成→安装开始」之间。
  // `.await` 之后跑不到——插件会走 on_before_exit 并 spawn 安装器结束本进程。
  const updRs2 = read("src-tauri/src/core/updater.rs");
  const installFn = (updRs2.split("pub async fn update_install")[1] || "");
  // 注释里也会出现 `.await`（本轮就踩到：切在注释上，判据永远看不到真代码），
  // 先把注释行剔掉再切，否则判据测的是说明文字。
  const codeOnly = installFn
    .split("\n")
    .filter((l) => !/^\s*(\/\/|\/\*|\*)/.test(l))
    .join("\n");
  const installCall = (codeOnly.split("download_and_install")[1] || "");
  const beforeAwait = installCall.split(".await")[0];
  if (!beforeAwait.includes("mark_update_handoff")) {
    problems.push("交接标记不在安装回调里：安装器结束进程后这行跑不到，更新会被记成手动打开");
  }
  if (!beforeAwait.includes("ExitKind::Update")) {
    problems.push("旧进程的 update 退场记账不在安装回调里：runs 会留一块没收尾的 R");
  }
  if (/app\.restart\(\)[\s\S]{0,200}?mark_update_handoff/.test(installFn)) {
    problems.push("交接标记又放回 restart 之后了");
  }

  // 工具页「按分类」这件事要在三处同名：目录的分类定义、网格的分段、筛选标签。
  // 颜色只能回答一个问题，两套映射并存 = 又回到「颜色到底什么意思」。
  const catalog = read("src/lib/toolsCatalog.ts");
  need("toolsCatalog.ts", catalog, "export const GROUP_TONE");
  if (catalog.includes("TOOL_TONES") || catalog.includes("toneForTool")) {
    problems.push("工具色又有第二套映射（TOOL_TONES/toneForTool）：颜色同时表达分类和读写，等于什么都没表达");
  }
  const tones = ["cleanup: \"teal\"", "hardware: \"blue\"", "network: \"green\"", "interaction: \"orange\""];
  for (const t of tones) {
    if (!catalog.includes(t)) problems.push(`GROUP_TONE 少了 ${t}：四类必须一色一类，缺一类就会落回默认色`);
  }
  const toolsPage = read("src/pages/Tools.tsx");
  need("Tools.tsx", toolsPage, "toneForGroup(");
  // 默认网格必须仍按分组分段渲染。「最近用过」那一支本来就是一片连续流（按次数整体排序，
  // 分组在那里没有意义），所以判据不能只禁 flatMap——要看默认那一支有没有分段。
  need("Tools.tsx", toolsPage, "visibleGroups.map(");
  if (!/visibleGroups\.map\([\s\S]{0,600}?gridToolsInGroup\(group\)/.test(toolsPage)) {
    problems.push("网格又摊回一段连续流：分组会跨行断开，分类看不见");
  }
  need("Tools.tsx", toolsPage, "tools.group.${group}");
  need("Tools.tsx", toolsPage, "tools.filterAll");
  need("Tools.tsx", toolsPage, "chip-on");

  // 侧栏折叠：宽度只有两档、折叠态用产品图标而不是字标、状态进设置而不是 localStorage。
  const sidebar = read("src/components/Sidebar.tsx");
  need("Sidebar.tsx", sidebar, 'from "@/assets/app-icon.png"');
  need("Sidebar.tsx", sidebar, "sidebarCollapsed");
  need("Sidebar.tsx", sidebar, "sidebar_collapsed");
  if (/localStorage/.test(sidebar)) {
    problems.push("折叠状态写进了 localStorage：清缓存界面就变样，也不跟设置走");
  }
  const css = read("src/styles/main.css");
  need("main.css", css, ".side-rail");
  need("main.css", css, ".nav-tip");
  // 折叠态品牌位：装产品图标，但必须是 22px、56 高对齐标题栏中线、与导航之间有线。
  // 32px 彩色块顶在 64px 轨最上面时，它比 18px 的导航图标重一倍，中心还落在
  // 标题栏中线之上——第一眼就是「一块贴纸掉在图标列顶上」。
  need("Sidebar.tsx", sidebar, 'className="h-[22px] w-[22px]"');
  need("main.css", css, ".side-rail .brand");
  need("main.css", css, ".side-rail nav::before");
  // 折叠不该挪动图标列：展开态首行落在 56(品牌) + 20(间距) = 76，折叠态少一个
  // 外边距就只有 66 —— 收一次侧栏整列图标往上跳 10px。必须两侧各 10 补回 76。
  const railNavBlock = css.split("}").find((block) => /\.side-rail nav\s*\{/.test(block + "}"));
  if (
    !railNavBlock ||
    !/margin-top:\s*0\.625rem/.test(railNavBlock) ||
    !/padding-top:\s*0\.625rem/.test(railNavBlock)
  ) {
    problems.push("折叠态 nav 只用了单侧间距：切换侧栏时整列图标会跳 10px");
  }
  // 折叠态底部与顶部用同一种分隔语言（24px 短线），不许一处通栏一处短线。
  need("Sidebar.tsx", sidebar, "side-foot flex flex-col gap-0.5");
  need("main.css", css, ".side-rail .side-foot");
  // 分隔线不能回到 border-strong：浅色主题下它和侧栏底色只差 1.4:1，等于没画。
  if (
    !/\.side-rail nav::before[\s\S]{0,240}?background:\s*color-mix\(in srgb, var\(--color-text-tertiary\) 60%, transparent\)/.test(
      css,
    )
  ) {
    problems.push("折叠态分隔线回到 border-strong：浅色主题下看不见这条线");
  }
  // 选中态不能用导航那条渐变：这条渐变已经独占「当前页」的含义。
  // 按「整条规则」扫，不按某个选择器切片：切片只看得到紧跟其后的块，
  // 另起一条 .chip-on 规则就漏了（反例自检时就是这么漏的）。
  const chipRules = css
    .split("}")
    .filter((block) => /(^|\n)\s*\.chip[-\w]*,?\s*(\{|,)/.test(block + "}"));
  if (chipRules.some((block) => /linear-gradient/.test(block))) {
    problems.push("筛选标签选中态用了导航渐变：一个屏幕上出现两处「这就是当前页」");
  }
  const cfg = read("src-tauri/src/core/config.rs");
  need("config.rs", cfg, "pub sidebar_collapsed: bool,");

  // 详情页头部只有一处：28 个视图各自写一份 PageHeader + 卡内返回按钮时，
  // 同一个动作有 28 种位置和十几种说法。判据盯的是「结构只剩一处」，不是
  // 某个页面的像素：Tools.tsx 里不许再出现第二个返回箭头，每个视图都得走
  // DetailHeader，且分类必须从目录算出来（不许在页面里手写分类名）。
  need("Tools.tsx", toolsPage, '<DetailHeader');
  need("Tools.tsx", toolsPage, "group={groupOfView(view)}");
  if (/<ArrowLeft/.test(toolsPage)) {
    problems.push("Tools.tsx 里又长出第二个返回箭头：详情页头部不再只有一处");
  }
  const detailCount = (toolsPage.match(/<DetailHeader /g) || []).length;
  if (detailCount < 25) {
    problems.push(`走 DetailHeader 的视图只有 ${detailCount} 个：还有详情页留着旧头部`);
  }
  const detailHeader = read("src/components/DetailHeader.tsx");
  // 返回文案只说「实用工具」：它回的是工具页，落到哪一类由网格筛选决定，
  // 别在面包屑上替它承诺「全部」（2.2.0 写的 allTools 就是这么撒的谎）。
  need("DetailHeader.tsx", detailHeader, "nav.tools");
  need("DetailHeader.tsx", detailHeader, "tools.group.");
  need("DetailHeader.tsx", detailHeader, "toneForGroup(");
  need("main.css", css, ".detail-head");
  need("main.css", css, ".detail-crumb");
  need("main.css", css, ".detail-gbadge");
  // 分类徽标复用 tile 的色变量，别再自己开一套色值（否则分类会出现第二种颜色）。
  // 盯的是 `color: var(--tile-from)` 这一条：只查 `var(--tile-from)` 会被
  // background 里那处命中糊过去（反例自检时就这么漏过一次）。
  const badgeRules = css.split("}").filter((block) => /\.detail-gbadge/.test(block + "}"));
  if (!badgeRules.some((block) => /color:\s*var\(--tile-from\)/.test(block))) {
    problems.push(".detail-gbadge 没有复用 --tile-from：分类徽标会长出第二套颜色");
  }
  // 「有一处合规」不等于「只有一处」：再补一条 .detail-gbadge 把 color 写死，
  // 上面那条照样绿，第二套颜色也照样出现。所以同一个类只许定义一次。
  if ((css.match(/\.detail-gbadge\s*\{/g) || []).length !== 1) {
    problems.push(".detail-gbadge 被定义了不止一次：后一条会把分类色盖成写死色");
  }
  const toolCatalog = read("src/lib/toolsCatalog.ts");
  need("toolsCatalog.ts", toolCatalog, "export function groupOfView(");

  // 从 Tools.tsx 里拆出去的子视图（卸载 / 清理计划 / 清理日志 / 磁盘占用分析 / WSL）
  // 曾各自留着 PageHeader + action 里的「返回工具列表」，28 个视图统一了、这几个没统一。
  // 批 CJ 的 A8 就漏在名单外的那两个（DiskUsageView / WslView）：这里原先只列了「拆出去的
  // 三个」，名单要人手补，新拆出去的自写头部就没人盯。现在改成扫 src/components 下所有
  // 带 onBack 的 .tsx（除 DetailHeader 自己），拆出去一个就自动纳入。
  const componentsDir = path.join(root, "src/components");
  const subViews = fs
    .readdirSync(componentsDir)
    .filter((f) => f.endsWith(".tsx") && f !== "DetailHeader.tsx")
    .filter((f) => /\bonBack\b/.test(fs.readFileSync(path.join(componentsDir, f), "utf8")))
    .sort();
  if (subViews.length < 5) {
    problems.push(`带 onBack 的工具子视图只扫到 ${subViews.length} 个（应为 5 个）：扫描名单不该缩水`);
  }
  for (const name of subViews) {
    const body = read(`src/components/${name}`);
    need(`components/${name}`, body, "<DetailHeader");
    need(`components/${name}`, body, "groupOfView(");
    if (/<PageHeader/.test(body)) {
      problems.push(`${name} 又用回 PageHeader：拆出去的视图也得走同一处头部`);
    }
    if (/<ArrowLeft/.test(body)) {
      problems.push(`${name} 又长出第二个返回箭头：头部之外不许再有返回入口`);
    }
  }

  // 命令面板也得说清「这条属于哪一类」：分类来自目录，色来自同一套 tile 变量。
  const topBar = read("src/components/TopBar.tsx");
  need("TopBar.tsx", topBar, "toolsInGroup(group)");
  need("TopBar.tsx", topBar, "toneForGroup(hit.group)");
  need("TopBar.tsx", topBar, "state: { view: hit.view, group: hit.group }");
  need("main.css", css, ".hit-gdot");
  const hitDotRules = css.split("}").filter((block) => /\.hit-gdot/.test(block + "}"));
  if (!hitDotRules.some((block) => /background:\s*var\(--tile-from\)/.test(block))) {
    problems.push(".hit-gdot 没有复用 --tile-from：命令面板会长出第二套分类色");
  }
  if ((css.match(/\.hit-gdot\s*\{/g) || []).length !== 1) {
    problems.push(".hit-gdot 被定义了不止一次：后一条会把分类色盖成写死色");
  }

  // 一个动作一种说法：返回文案统一成导航名，别再有「返回 XX」的十几种写法。
  const zhLocale = read("src/i18n/locales/zh-CN.ts");
  const enLocale = read("src/i18n/locales/en-US.ts");
  // 允许保留的 Back 键只有两类，且两类都必须当场命中至少一个键（豁免不许空转）：
  //   unBack       「让它回来」——放回待办，不是返回导航
  //   *RolledBack  「已回滚」回执——是结果，不是导航
  // 批 CF 之前这里是 `key === "unBack" || /^un[A-Za-z]*BackDone$/`，两个毛病：
  //   ① 第二条分支永远走不到：语言包里确实有 `unBackDone`（「{name}」已回来），但被检集合
  //      只收「以 Back 结尾」的键，`unBackDone` 结尾是 Done，压根进不了这个集合，
  //      所以那条正则写下来就没被调用过一次；
  //   ② 扫描只认 `^ {4}` 顶层，而 `cpTrialRolledBack` / `skNarrowRolledBack` 在 2 空格的
  //      嵌套层里，根本没进视野——真正被比的只有 unBack 一个键，等于规则只认它自己。
  // 现在：被检集合按任意缩进收全，放行按语义分两类，且每类都必须当场命中至少一个键。
  const keepBack = [
    { name: "unBack", hit: (k) => k === "unBack" },
    { name: "*RolledBack", hit: (k) => /RolledBack$/.test(k) },
  ];
  for (const [name, body] of [
    ["zh-CN.ts", zhLocale],
    ["en-US.ts", enLocale],
  ]) {
    // 任意缩进：嵌套层里的 Back 键同样是用户能看到的词。
    const backKeys = [...body.matchAll(/^[ \t]+(\w*Back):\s/gm)].map((m) => m[1]);
    const navBack = backKeys.filter((key) => !keepBack.some((r) => r.hit(key)));
    if (navBack.length) {
      problems.push(`${name} 里又出现返回专用词条 ${navBack.join("/")}：返回文案只留导航名`);
    }
    if (!backKeys.includes("unBack")) {
      problems.push(`${name} 丢了 unBack：「让它回来」不是返回导航，别一起清掉`);
    }
    for (const rule of keepBack) {
      const hits = backKeys.filter(rule.hit).length;
      if (hits === 0) {
        problems.push(`${name} 里的放行规则 ${rule.name} 一条也没命中：空转的豁免要删掉`);
      }
    }
  }

  // 窄窗层：最窄窗口 1024（tauri.conf.json minWidth），248px 侧栏 + 56px 内距
  // 只剩 720，五列固定宽度的行网格会被列撑破、详情页标题行会压到操作上。
  // 判据只认「有没有落到代码里」这四件事：这几处一旦被 utility 层盖掉，整层就
  // 静默失效，而窗口拉到 1280 时肉眼看不出任何问题。
  const viewport = read("src/lib/useViewport.ts");
  need("useViewport.ts", viewport, "export const NARROW_WIDTH = 1120");
  need("useViewport.ts", viewport, "matchMedia");

  need("Sidebar.tsx", sidebar, "const rail = collapsed || narrow");
  need("Sidebar.tsx", sidebar, "data-sidebar={rail");
  if (/collapsed \? "side-rail/.test(sidebar)) {
    problems.push("侧栏还在直接按用户设置画折叠态：窄窗自动收轨接不上");
  }

  const layout = read("src/components/Layout.tsx");
  need("Layout.tsx", layout, "app-main");
  // 只看 className：注释里为了解释「为什么不能用 utility 写内距」会提到这个类名，
  // 按裸词匹配会把说明本身判成违规。
  if (/className="[^"]*\bpx-7\b/.test(layout)) {
    problems.push("内容区还写着 px-7：utility 层会盖掉 .app-main 的媒体查询，窄窗内距收不回来");
  }

  need("TopBar.tsx", topBar, "search-slot");
  if (/className="[^"]*\bw-72\b/.test(topBar)) {
    problems.push("搜索框还是 w-72：utility 层盖掉 .search-slot 的窄窗宽度");
  }

  const narrowAt = css.indexOf("@media (max-width: 1119px)");
  if (narrowAt === -1) {
    problems.push("main.css 没有窄窗媒体查询：1024 最窄窗口下这一层等于没做");
  } else {
    const narrowBlock = css.slice(narrowAt);
    for (const [marker, why] of [
      ["main .grid > *", "grid 子项没给 min-width:0，五列固定宽度会把行撑破"],
      [".detail-titlerow", "详情页标题行不换行，窄窗下会压到右侧操作"],
      [".app-main", "内容区内距没跟着收，窄窗白留了空间"],
      [".search-slot", "搜索框宽度没跟着收，顶栏在 1024 下先挤掉的是主题与通知"],
    ]) {
      if (!narrowBlock.includes(marker)) problems.push(`窄窗层缺 ${marker}：${why}`);
    }
  }
  need("zh-CN.ts", zhLocale, "railAuto");
  need("en-US.ts", enLocale, "railAuto");

  // 命令面板是产品里唯一的搜索入口：命中全量给出、分组带标题、结果自己滚。
  // 「有没有截断」只认一处——slice(0, N) 一旦回来，后面 20 多条就无声消失。
  if (/hits\.slice\(\s*0\s*,\s*\d+\s*\)/.test(topBar)) {
    problems.push("命令面板又只显示前 N 条：命中被静默截断，用户会以为没有别的结果");
  }
  need("TopBar.tsx", topBar, "sections.map");
  need("TopBar.tsx", topBar, "indexOfHit");
  need("TopBar.tsx", topBar, 't("common.searchTotal"');
  need("TopBar.tsx", topBar, 'e.key === "Home"');
  if (!/toLowerCase\(\)\.includes\(q\)/.test(topBar)) {
    problems.push("面板又不认原始键名了：搜 clip 找不到「剪贴板」");
  }

  // 设置页分段：六张卡必须落到四个段里，且段落写在 URL 上（能贴给人看）。
  const settings = read("src/pages/Settings.tsx");
  need("Settings.tsx", settings, "useSearchParams");
  need("Settings.tsx", settings, "data-settings-section");
  need("Settings.tsx", settings, "data-settings-tabs");
  need("Settings.tsx", settings, "settings-tab-on");
  // 滚动点亮必须拿吸顶页签的底边当阈值：写死一个数（原来 140）时，点「系统」跳过去，
  // 滚动事件会把高亮判回「外观」——亮着的那一段不是眼前那一段。
  // 认 `querySelector(".settings-tabs-wrap")` 而不是裸类名：类名在 JSX 里本来就写着，
  // 按裸类名断言等于什么都没验（本条第一版就是这么绿过去的）。
  need("Settings.tsx", settings, 'querySelector(".settings-tabs-wrap")');
  // 顶部页签替掉左侧纵栏之后，两套导航不许并存：留着旧类就是「改了但没改净」。
  for (const dead of ["settings-rail", "settings-split", "settings-select"]) {
    if (settings.includes(dead)) {
      problems.push(`Settings.tsx 里还留着 ${dead}：顶部页签与左侧纵栏两套导航并存`);
    }
  }
  for (const key of ["appearance", "system", "instance", "update"]) {
    // 判据认「段容器」而不是某种写法：四段常驻后不再有 `section === "x"` 的
    // 条件渲染，但只要每段有自己的容器，卡就不会掉到所有段外面。
    if (!settings.includes(`data-settings-block="${key}"`)) {
      problems.push(`设置页缺「${key}」段容器：这一段的卡会掉到所有段外面，等于没分段`);
    }
  }
  need("main.css", css, ".settings-tab-on");
  // 同一个类只许定义一次：后一条会把选中态盖成普通文字色（同 DT-2132 的坑）。
  // 数「行首选择器」而不是数裸词：`.settings-tab-on:hover` 属于同一个选择器列表，
  // 按 `类名 + {` 数会漏掉它（列表用逗号结尾），按裸词数又会把 hover 那条算成第二次。
  if ((css.match(/^\s*\.settings-tab-on[,\s{]/gm) || []).length !== 1) {
    problems.push(".settings-tab-on 被定义了不止一次：选中态会被后一条盖掉");
  }
  const tabOnRules = css.split("}").filter((block) => /\.settings-tab-on/.test(block + "}"));
  if (!tabOnRules.some((block) => /color:\s*var\(--color-accent\)/.test(block))) {
    problems.push("设置段选中态没落到 accent：亮着的段会与未选中段分不出来");
  }

  // 「最近用过」的计数：网格排序的依据必须真的落盘、真的加一，且不许借
  // save_settings 那条路（它会把 elevation_chosen 置 true，点开工具会被当成选定提权方式）。
  const configSrc = read("src-tauri/src/core/config.rs");
  const settingsSrc = read("src-tauri/src/core/settings.rs");
  need("config.rs", configSrc, "tool_use: BTreeMap<String, u32>");
  need("settings.rs", settingsSrc, "pub fn bump_tool_use");
  if (/fn bump_tool_use[\s\S]{0,1200}?save_settings\(/.test(settingsSrc)) {
    problems.push("bump_tool_use 走了 save_settings：点开一个工具会被记成「用户选定了提权方式」");
  }
  need("bridge/mod.rs", bridgeRs, "pub fn bump_tool_use");
  need("main.rs", mainRs, "bridge::bump_tool_use");
  need("tauri.ts", bridge, '"bump_tool_use"');

  // 网格排序：卡片必须一处渲染（两种排序同一张卡），次数徽标与开关要同一屏可见。
  need("Tools.tsx", tools, "function ToolGridCard");
  need("Tools.tsx", tools, 'sortMode === "recent"');
  need("Tools.tsx", tools, 't("tools.sortRecent"');
  need("Tools.tsx", tools, 't("tools.usedTimes"');
  if ((tools.match(/className="tool-card"/g) || []).length !== 1) {
    problems.push("网格卡片被画了两遍：分组视图与「最近用过」各写一套，迟早长成两个样子");
  }
  need("main.css", css, ".tool-card-count");
  // 次数徽标是 11px 小字：第三档在浅色下只有 3.13:1，读不动。必须用第二档。
  const countBlock = css.split("}").find((block) => /\.tool-card-count\s*\{/.test(block + "}"));
  if (!countBlock || !/color:\s*var\(--color-text-secondary\)/.test(countBlock)) {
    problems.push("次数徽标回到第三档：11px 小字在浅色下只有 3.13:1");
  }
  need("main.css", css, ".chip-sep");

  // 多宽度层（2.6.3）：窗口一窄就露出来的三类问题，代码层各留一条判据。
  // ① 按钮高度固定 36，内容一旦要两行就被切 —— 「取消」在 armed 态压成竖排两字。
  const btnRule = css.split("}").find((block) => /^\s*\.btn\s*\{/m.test(block + "}"));
  if (!btnRule || !/whitespace-nowrap|white-space:\s*nowrap/.test(btnRule)) {
    problems.push(".btn 没有 nowrap：h-9 只装得下一行，放不下的按钮会自己折行再把字切掉");
  }
  // ② 两段式确认按钮：布局类必须落在同一层容器上，两态才行高一致、取消才不被压。
  const confirmBtn = read("src/components/ConfirmButton.tsx");
  need("ConfirmButton.tsx", confirmBtn, "function splitLayout");
  need("ConfirmButton.tsx", confirmBtn, "LAYOUT_CLASS");
  if ((confirmBtn.match(/inline-flex items-center gap-1\.5 \$\{layout\}/g) || []).length !== 2) {
    problems.push("ConfirmButton 两态没共用同一层布局容器：armed 时 mt-6/w-full 留在按钮里，点一次整块会挪位置");
  }
  need("ConfirmButton.tsx", confirmBtn, 'className="btn-ghost shrink-0"');
  // ③ 顶部页签必须真的常驻：不吸顶的话滚过第一屏入口就没了，「用页签代理左栏」只做了一半。
  const tabsWrap = css.match(/\.settings-tabs-wrap\s*\{[^}]*\}/s);
  if (!tabsWrap || !/position:\s*sticky/.test(tabsWrap[0]) || !/top:\s*0/.test(tabsWrap[0])) {
    problems.push("顶部页签没吸顶（.settings-tabs-wrap 缺 position:sticky / top:0）：滚过第一屏入口就没了");
  }
  // 吸顶之后条底下会滚过内容：底色必须实、且与本页同色，否则卡会从条里透出来。
  if (!tabsWrap || !/background:\s*var\(--color-bg\)/.test(tabsWrap[0])) {
    problems.push("吸顶页签条没有实底（应为 var(--color-bg)）：滚动时下面的卡会从条里透出来");
  }
  // 4K 下条横贯整窗、卡片只到限宽：那一条读起来像页眉，不像「这几段的入口」。
  if (!tabsWrap || !/max-width:\s*\d+px/.test(tabsWrap[0])) {
    problems.push(".settings-tabs-wrap 没跟内容同宽（缺 max-width）：宽屏下条横贯整窗、卡片只到限宽");
  }
  // 5.4.7：条和内容各写一次上限，只改一处就会「条 1800、卡片 1400」，页签条与卡片的右边缘错开。
  const bodyRule = css.split("}").find((block) => /^\s*\.settings-body\s*\{/m.test(block + "}"));
  const tabsCap = tabsWrap && tabsWrap[0].match(/max-width:\s*(\d+)px/);
  const bodyCap = bodyRule && bodyRule.match(/max-width:\s*(\d+)px/);
  if (!tabsCap || !bodyCap || tabsCap[1] !== bodyCap[1]) {
    problems.push(
      `页签条与内容的上限不是同一个数（条 ${tabsCap ? tabsCap[1] : "缺"} / 内容 ${bodyCap ? bodyCap[1] : "缺"}）：宽屏下页签条与卡片的右边缘会错开`,
    );
  }
  // 段内列数跟着容器宽走、每列有下限：写死 2 列时 4K 下每列 892，字段名与控件之间空出一片没人读的空档。
  const gridRule = css.split("}").find((block) => /^\s*\.settings-grid\s*\{/m.test(block + "}"));
  const gridCols = gridRule && gridRule.match(/grid-template-columns:\s*repeat\(auto-fill,\s*minmax\((\d+)px/);
  if (!gridCols) {
    problems.push(".settings-grid 的列数没跟容器宽走（应为 repeat(auto-fill, minmax(Npx, 1fr))）：写死列数时宽屏只会把每卡拉宽");
  } else if (Number(gridCols[1]) < 420) {
    problems.push(`.settings-grid 每列下限 ${gridCols[1]}px 太小：设置项「字段名 + 控件」一行读不完，会自己折行`);
  }
  // 宽卡在三列下只占两列：整行 1800 会把「检查更新」这类按钮推到卡的最右端。
  if (!/@media\s*\(min-width:\s*\d+px\)\s*\{\s*\.settings-card-wide\s*\{[^}]*grid-column:\s*span\s+2/.test(css)) {
    problems.push(".settings-card-wide 没按列数收窄（缺 min-width 媒体里的 grid-column:span 2）：三列下宽卡整行，卡底按钮被推到最右");
  }
  // 英文段名比中文长一倍：横排允许滚、绝不换行，否则页签条自己摊成两行、吸顶时吃掉半个屏。
  const tabsRow = css.match(/\.settings-tabs\s*\{[^}]*\}/s);
  if (!tabsRow || !/overflow-x:\s*auto/.test(tabsRow[0])) {
    problems.push(".settings-tabs 没有 overflow-x:auto：英文段名在窄窗放不下，整条会溢出窗口");
  }
  const tabItem = css.split("}").find((block) => /^\s*\.settings-tab\s*\{/m.test(block + "}"));
  if (!tabItem || !/white-space:\s*nowrap/.test(tabItem)) {
    problems.push(".settings-tab 没有 nowrap：窄窗里段名折行，吸顶的页签条会吃掉半个屏");
  }
  // ④ 段首跳过去不能被吸顶页签盖住：43 = 8 上内衬 + 34 页签 + 1 分隔线。
  //    行首匹配，别撞上 `.settings-block + .settings-block`（那条只写 margin-top）。
  const blockRule = css.split("}").find((block) => /^\s*\.settings-block\s*\{/m.test(block + "}"));
  const scrollMargin = blockRule && blockRule.match(/scroll-margin-top:\s*(\d+)px/);
  if (!scrollMargin || Number(scrollMargin[1]) < 43) {
    problems.push(".settings-block 的 scroll-margin-top 小于吸顶页签高度：跳段后段标题被页签压住");
  }
  // ④ 取证手段本身也要在位：没有脚本就只能靠肉眼，多宽度问题下一轮还会漏。
  const widthAudit = read("scripts/width-audit.ps1");
  need("width-audit.ps1", widthAudit, "WIDTH_AUDIT=");
  if (!/-replace\s+"x",\s*","/.test(widthAudit)) {
    problems.push("宽度取证脚本没把 1440x900 换成 1440,900：Chrome 只认逗号，四档会全量在同一个默认窗口里");
  }
  if (!/chrome-profile-\s*"\s*\+\s*\$shot/.test(widthAudit)) {
    problems.push("宽度取证脚本复用同一个 chrome profile：第二次启动只把参数交给已运行实例，--window-size 被忽略");
  }
  need("width-audit\\mock.js", read("scripts/width-audit/mock.js"), "data-geom");

  // 空态出口：这两处以前只有一句话，用户看完不知道该干嘛。
  need("CleanupReconcile.tsx", read("src/components/CleanupReconcile.tsx"), 't("tools.crGoPlans"');
  need("Tools.tsx", tools, 't("tools.fwRuleClearFilter"');

  // ---- 2.7.0 长文案层 ----
  // ① 工具卡描述是拼 key（tools.desc.${entry.key}），i18n 引用扫描看不见它：
  //    2.6.3 机侧截图就撞到「系统占用」卡片把 tools.desc.systemJunk 原样打出来。
  const descGate = read("scripts/check_tools_desc.cjs");
  need("check_tools_desc.cjs", descGate, "tools.desc");
  if (!/process\.exit\(1\)/.test(descGate)) {
    problems.push("词条覆盖脚本不失败退出：缺词条也不会红");
  }
  const pkg = read("package.json");
  // 注意 package.json 里键名后面紧跟一个双引号，正则必须跨过去再匹配命令文本
  if (!/i18n:check":\s*"[^"\n]*check_tools_desc\.cjs/.test(pkg)) {
    problems.push("check_tools_desc.cjs 没接进 i18n:check：写了不跑等于没写");
  }
  if (!/tools: \{[\s\S]*?desc: \{[\s\S]*?systemJunk: "/.test(zh)) {
    problems.push("zh-CN 的 tools.desc 缺 systemJunk：工具卡会直接把 key 打在界面上");
  }
  if (!/tools: \{[\s\S]*?desc: \{[\s\S]*?systemJunk: "/.test(en)) {
    problems.push("en-US 的 tools.desc 缺 systemJunk");
  }

  // ② 长文案取证：判据与注入口径都要在位，且注入不能只污染读数字段（那量的是假缺陷）。
  const mockJs = read("scripts/width-audit/mock.js");
  need("width-audit\\mock.js", mockJs, 'params.get("long")');
  need("width-audit\\mock.js", mockJs, "HARDCLIP=");
  need("width-audit\\mock.js", mockJs, "nameish");
  if (!/children\.length === 0/.test(mockJs)) {
    problems.push("HARDCLIP 判据没限定叶子文本：容器的 scrollWidth 会被子元素溢出带起来，会指错对象");
  }
  if (!/\\d\{3,\}/.test(mockJs)) {
    problems.push("长文案注入没跳过读数字段（含三位以上数字）：量到的会是把 23.7 GB 拉长这种假缺陷");
  }
  if (!/nameish\(t\)/.test(mockJs)) {
    problems.push("长文案注入没走 nameish 过滤");
  }
  need("width-audit.ps1", widthAudit, "HARDCLIP");
  need("width-audit.ps1", widthAudit, "cleanup-long");
  if (!/Widths = "1920x1080/.test(widthAudit)) {
    problems.push("默认档位没加 1920：4K 屏上是常态宽度，不量等于不查");
  }

  // ③ 清理页的长名字承载：标题与「上次清理」账卡逐项都要省略而不是越出卡，title 给全文。
  const cleanup = read("src/pages/Cleanup.tsx");
  // 标题在运行态会改口（「清理进行中」/「清理概览」），判据只看「truncate + title 给全文」这件事还在。
  if (!/min-w-0 truncate text-callout font-medium text-primary"[^>]*title=\{[^}]*t\("cleanup\.summaryTitle"\)/.test(cleanup)) {
    problems.push("清理概览标题没有 truncate + title：长标题会越出卡片并压到视口外");
  }
  // 4.0.0 起这条判据落在账卡逐项上：概览卡那三行与左卡尺寸重复，已删；
  // 但「长名字省略 + title 给全文」这件事不能跟着没了。
  // 4.1.0 账卡改按 LEDGER_ITEMS 逐项列（项名不再来自 rows），锚点跟着抬到意图层：
  // 只认「哪个元素带了 truncate + title=t(...)」，不认变量名——认名字就又会被下一次改名钉死。
  if (!/min-w-0 truncate text-secondary"\s+title=\{t\(/.test(cleanup)) {
    problems.push("账卡逐项名没有 truncate + title：长项名会越出卡片且看不到全文");
  }
  if (!/className="shrink-0 text-caption text-tertiary"/.test(cleanup)) {
    problems.push("账卡读数没放 shrink-0：长名字一来读数就被挤走");
  }
  // 勾选框属卡片常驻段：shrink-0 与尺寸写死，选中态只改颜色不改结构。
  if (!/h-5 w-5 shrink-0 items-center justify-center rounded-sm border/.test(cleanup)) {
    problems.push("卡片勾选框的 shrink-0 落进条件里：选中态一改类，整格会被读数挤走");
  }

  // ④ 4.1.0 账卡两件事：账里的项要认得全，没做成的要有一条当场能走的路。
  // 项清单与后端 CLEAR_KEYS 必须同序同名——一边加项、一边漏项，就会重演
  // 「账在，页面上认不到」这条老账（只是换成了工具页那两项）。
  const clearKeys = (() => {
    const mod = read("src-tauri/src/modules/cleanup_log/mod.rs");
    const m = mod.match(/pub const CLEAR_KEYS: \[&str; \d+\] = \[([\s\S]*?)\];/);
    return m ? m[1].split(",").map((s) => s.trim().replace(/"/g, "")).filter(Boolean) : null;
  })();
  const ledgerKeys = (() => {
    const m = cleanup.match(/const LEDGER_ITEMS: LedgerItem\[\] = \[([\s\S]*?)\n\];/);
    return m
      ? Array.from(m[1].matchAll(/key: "([a-z_]+)"/g)).map((x) => x[1])
      : null;
  })();
  if (!clearKeys || !ledgerKeys) {
    problems.push("账项清单取不到：CLEAR_KEYS 或 LEDGER_ITEMS 结构变了，判据无从对账");
  } else if (clearKeys.join(",") !== ledgerKeys.join(",")) {
    problems.push(
      `账卡的项与后端 CLEAR_KEYS 不一致：后端 [${clearKeys.join(", ")}]，页面 [${ledgerKeys.join(", ")}]`,
    );
  }
  // 失败行才长出口：做成过、从没清过的行不该出现「再清一次」。
  // 4.2.0 起工具页两项的去处常驻在范围摘要那行，失败行只剩本页三项的重试。
  if (!/found && !found\.ok && item\.here/.test(cleanup)) {
    problems.push("账卡出口没有挂在「失败 + 本页可做」上：做成过的项也会长出重试按钮");
  }
  // 本页能做的走二段确认（回收站清空不可撤销），做不了的给去处、不给假按钮。
  need("Cleanup.tsx", cleanup, "confirmLabel={t(\"cleanup.retryConfirm\")}");
  need("Cleanup.tsx", cleanup, 'navigate("/tools", { state: { view: item.view } })');

  // ⑤ 4.2.0 账卡归位右栏 + 每项说清范围与去处。
  // (1) 位置：账卡必须落在「清理概览」那一列，也就是 col-span-2 内容列之外。
  //     4.1.0 它长在左列末尾，1024×700 里第五行要滚出来，而右栏空着半屏。
  {
    const left = cleanup.indexOf('className="col-span-2');
    const summary = cleanup.indexOf("cleanup-summary");
    const ledgerAt = cleanup.indexOf('data-cleanup-ledger="1"');
    if (left < 0 || summary < 0 || ledgerAt < 0) {
      problems.push("清理页版面锚点取不到：col-span-2 / cleanup-summary / data-cleanup-ledger 有一个不见了");
    } else if (!(left < ledgerAt && ledgerAt > summary)) {
      problems.push("账卡又回到左侧内容列了：它要跟「清理概览」同列，否则最小窗口里得滚动才看全五项");
    }
  }
  // (2) 回执优先：同一屏不许回执与账卡各说一遍同一次清理。
  if (!/\{!receipt && hasLedger && \(/.test(cleanup)) {
    problems.push("账卡没有让位给本进程回执：跑完一次清理后回执与账卡会同时列同一批项");
  }
  // (3) 每项都得有出口：here（本页重来）或 view（工具页去处），两者都没有就是死行。
  {
    const m = cleanup.match(/const LEDGER_ITEMS: LedgerItem\[\] = \[([\s\S]*?)\n\];/);
    const items = m ? m[1].match(/\{[^}]*key: "[a-z_]+"[\s\S]*?\},?/g) : null;
    if (!items) {
      problems.push("LEDGER_ITEMS 取不到：项清单结构变了，出口判据无从逐项核对");
    } else {
      const dead = items.filter((it) => !/here:/.test(it) && !/view:/.test(it));
      if (dead.length > 0) problems.push(`账卡有 ${dead.length} 项没有任何出口（here / view 都没写）`);
      const scoped = items.filter((it) => /scopeKey:/.test(it));
      if (scoped.length !== 2 || !scoped.every((it) => /view:/.test(it))) {
        problems.push("范围摘要应当只挂在工具页两项上：本页三项的名字自己就说完了，多挂就是重复");
      }
    }
  }
  // (4) 摘要与去处共用一个条件，且都要能装下长文案。
  need("Cleanup.tsx", cleanup, "{item.scopeKey && (");
  if (!/min-w-0 truncate text-caption text-tertiary"\s+title=\{t\(item\.scopeKey\)\}/.test(cleanup)) {
    problems.push("范围摘要没有 truncate + title：窄栏里长摘要会越出卡片且看不到全文");
  }
  need("width-audit\\mock.js", mockJs, "LEDGERFIT=");
  need("width-audit.ps1", widthAudit, "LEDGERFIT");

  // ---- 2.8.0 长字段承载页 ----
  // 「量不到」有两种假 PASS：页面根本没打开（工具详情没有 URL 深链）、
  // 数据没进来（缺一条命令整页就停在错误态）。这两种都会让判据全绿。
  need("width-audit\\mock.js", mockJs, 'params.get("view")');
  need("width-audit\\mock.js", mockJs, "data-tool=");
  need("width-audit\\mock.js", mockJs, "__viewOpened");
  for (const cmd of ["cleanup_plan_stats", "cleanup_skip_audit", "cleanup_plan_pending"]) {
    need("width-audit\\mock.js", mockJs, cmd);
  }
  need("width-audit\\mock.js", mockJs, 'parts.push("VIEW=');
  need("width-audit\\mock.js", mockJs, 'parts.push("LONG=');
  need("width-audit.ps1", widthAudit, "/miss$");
  if (!/VIEW=\$\(\$bits\['VIEW'\]\)/.test(widthAudit) && !/\$bits\["VIEW"\] -match "\/miss\$"/.test(widthAudit)) {
    problems.push("宽度审计没有把 VIEW=miss 判成 FAIL：视图没打开时布局照样「干净」，假 PASS 会被当成合格");
  }
  if (!/\$bits\["LONG"\] -eq "miss"/.test(widthAudit)) {
    problems.push("宽度审计没有把 LONG=miss 判成 FAIL：长字段没进 DOM 时等于没测");
  }
  for (const page of ["rules-long", "largefiles-long", "network-long", "cleanupplan-long"]) {
    need("width-audit.ps1", widthAudit, page);
  }
  need("width-audit.ps1", widthAudit, "[string]$Only");
  need("width-audit.ps1", widthAudit, "[string]$RowsOut");
  const mergeScript = read("scripts/width-audit-merge.ps1");
  need("width-audit-merge.ps1", mergeScript, "分批");
  if (!/Verdict -eq "PASS" -and \$r\.Verdict -eq "FAIL"/.test(mergeScript)) {
    problems.push("合并器没有 FAIL 优先：同组跑出两条相反结论时报告会自相矛盾");
  }
}

if (problems.length) {
  console.log("探针红：");
  for (const p of problems) console.log("  - " + p);
  process.exit(1);
}
console.log("探针绿：Rust 结构 / 桥接类型 / 界面标记 / 双语词 四层同名，「连着几轮被挡」可取证。");
