// 磁盘水位守卫：盘快满了，按用户点名的那条计划自己动手。
//
// 计划是按点跑的（「周一 03:30」），可硬盘见底不挑时间：周五下午写日志写到 C 盘
// 只剩 2 GB，等到下周一凌晨就晚了。这一层只做一件事——盯着一块盘的剩余量，
// 跌破用户给的线，就把那条计划当场跑一遍，并把它记成 `guard` 来源，让台账说得清
// 「昨晚那 12 GB 不是我点的，是守卫按线动的」。
//
// 三条边界，缺一条都不许动：
//   1. 用户显式打开，且点名了跑哪条计划（不猜「最合适」的那条）；
//   2. 那条计划自己是启用的（守卫不能绕开停用开关）；
//   3. 离上次尝试够久（冷却），否则见底那段时间会每分钟重跑一遍。
//
// 跑起来之后仍是原来的规矩：无人值守那一档谨慎项按着不动，目录目标先进复核窗口，
// 计划自己配的试运行/门槛照旧生效——守卫只决定「什么时候跑」，不扩大「跑什么」。

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

const STORE_PATH: &str = "disk-guard.json";
const STORE_KEY: &str = "guard";

/// 1 GiB。门槛按 GB 说，不用 GiB 这个说法：用户嘴里都是「剩 10 个 G」。
pub const GIB: i64 = 1024 * 1024 * 1024;
/// 门槛允许的范围：太小等于没设，太大等于见底前一直在跑。
const MIN_FREE_GB: u32 = 1;
const MAX_FREE_GB: u32 = 500;
/// 守卫自己的流水留几条。首屏只看一周，24 条足够覆盖反复见底的机器。
const FIRE_CAP: usize = 24;
/// 冷却允许的范围：5 分钟到 24 小时。
const MIN_COOLDOWN_MIN: u32 = 5;
const MAX_COOLDOWN_MIN: u32 = 1440;
/// 见底持续多久算「跨日」。到了这个点还清不出量，就换一条计划接手——
/// 同一条计划反复跑同一批目录，第二天还是那点量。
const SPELL_SWITCH_SECS: i64 = 24 * 60 * 60;
/// 两笔自动动手隔这么久以上，就当是「另一场见底」：中间盘回落过，或者守卫被关过。
///
/// 比退避封顶（24 小时）再宽 2 小时：退避到封顶之后实际间隔会略超一天，
/// 门限若正好压在 24 小时，每一笔都会被判成「新的一场」，换手就永远轮不到。
const SPELL_GAP_SECS: i64 = MAX_COOLDOWN_MIN as i64 * 60 + 2 * 60 * 60;
/// 接力队列最多给界面几条。
const HAND_CAP: usize = 4;

fn default_root() -> String {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    normalize_root(&drive)
}

fn default_free_gb() -> u32 {
    10
}

fn default_cooldown() -> u32 {
    180
}

/// 一次自动动手的流水。留在守卫自己的档案里，不另开一本账。
///
/// 台账（`cleanup_log`）记的是「清了什么」，这一份只记「为什么动」：哪块盘、
/// 当时剩多少、跑的是哪条计划。首屏那句「拦在最前面的是 C 盘剩 2 GB」只能从这里来
/// ——台账里的字节是清理结果，读不出触发条件。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GuardFire {
    pub at: i64,
    pub root: String,
    pub free_bytes: u64,
    /// 跑的是哪条计划。换手之后可能不是用户点名的那条，所以只认这份流水。
    #[serde(default)]
    pub plan_id: String,
    pub plan_name: String,
    pub freed_bytes: i64,
    /// 这一轮是不是被计划自己的门槛挡下了（挡下也是「动过手」，只是没清到）。
    #[serde(default)]
    pub gated: bool,
    /// 这一轮是换手跑的另一条计划（见底跨日之后的接力），不是点名的那条。
    #[serde(default)]
    pub escalated: bool,
}

/// 守卫的配置。字段都带缺省值：老版本升级上来、手改坏了其中一栏，
/// 剩下的照旧能用，不会因为一栏读不出来就整份回到「关」。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardConfig {
    /// 开关。缺字段当「关」——会自动删文件的东西，只能由用户显式打开。
    #[serde(default)]
    pub enabled: bool,
    /// 老版本的单盘字段，也是多选里的第一块。`roots` 为空时只认它。
    #[serde(default = "default_root")]
    pub root: String,
    /// 盯哪几块盘。一块盘一条线：D 盘写满一样会卡住整机，只盯 C 盘等于漏一半。
    #[serde(default)]
    pub roots: Vec<String>,
    /// 剩余量低于这么多 GB 就算见底。
    #[serde(default = "default_free_gb")]
    pub free_gb: u32,
    /// 见底时跑哪条计划。空 = 没点名，守卫不动。
    #[serde(default)]
    pub plan_id: String,
    /// 两次自动动手之间至少隔多少分钟。
    #[serde(default = "default_cooldown")]
    pub cooldown_min: u32,
    /// 上一次**真的**动了手的时刻（unix 秒）。
    #[serde(default)]
    pub last_at: Option<i64>,
    /// 上一次尝试的时刻——失败也算，否则「计划还在等确认」会每分钟重试一遍。
    #[serde(default)]
    pub last_try: Option<i64>,
    /// 上一次的结果句，直接给界面读。
    #[serde(default)]
    pub last_note: String,
    /// 最近几次自动动手（新的在后），上限 [`FIRE_CAP`]。
    #[serde(default)]
    pub fires: Vec<GuardFire>,
    /// 连着几次见底都空手（门槛挡下、或一个字节都没清掉）。
    ///
    /// 它不改「什么时候算见底」，只把间隔往后拉：一条在见底时清不出量的计划，
    /// 每 3 小时重试一遍也还是空手，只是多留几条一模一样的流水。
    #[serde(default)]
    pub empty_streak: u32,
}

impl Default for GuardConfig {
    fn default() -> Self {
        GuardConfig {
            enabled: false,
            root: default_root(),
            roots: Vec::new(),
            free_gb: default_free_gb(),
            plan_id: String::new(),
            cooldown_min: default_cooldown(),
            last_at: None,
            last_try: None,
            last_note: String::new(),
            fires: Vec::new(),
            empty_streak: 0,
        }
    }
}

/// 盘符归一：`c:\` / ` C: ` / `C:/` 都是同一块盘。
pub fn normalize_root(text: &str) -> String {
    let trimmed = text.trim().trim_end_matches(['\\', '/']);
    trimmed.to_uppercase()
}

pub fn threshold_bytes(free_gb: u32) -> i64 {
    free_gb as i64 * GIB
}

/// 见底了吗。读不到盘（`free_bytes` 为 0 且没有容量）由调用方先排除。
pub fn is_short(free_bytes: u64, free_gb: u32) -> bool {
    (free_bytes as i64) < threshold_bytes(free_gb)
}

/// 冷却过了吗。从没动过当然算过了。
pub fn cooled(last_try: Option<i64>, cooldown_min: u32, now: i64) -> bool {
    match last_try {
        Some(at) => now.saturating_sub(at) >= cooldown_min as i64 * 60,
        None => true,
    }
}

/// 这一轮算不算「空手」：被门槛挡下，或者真跑了却一个字节都没清掉。
///
/// 空手不是失败：门槛挡下是计划在正常工作（「量太少不值得动」），只是**见底的时候**
/// 这条计划帮不上忙——这层意思只有守卫知道，所以由它记账。
pub fn empty_of(gated: bool, freed_bytes: i64) -> bool {
    gated || freed_bytes <= 0
}

/// 有效冷却：连续空手就把间隔翻倍（1/2/4/8 倍），封在 24 小时。
///
/// 为什么不改 `cooldown_min`：那是用户写的数，界面得原样显示。拉长的是「实际间隔」，
/// 用户把空手的原因解决掉（放宽门槛、换计划）之后，streak 归零，间隔自己回到原值。
pub fn cooldown_of(cfg: &GuardConfig) -> u32 {
    let factor = 1u32 << cfg.empty_streak.min(3);
    cfg.cooldown_min
        .saturating_mul(factor)
        .min(MAX_COOLDOWN_MIN)
}

/// 现在该不该动手。四个条件全中才算：开着、点了计划名、盘见底、冷却过了。
///
/// 这条判据是纯函数，单测直接打它；`tick` 只负责把真读数喂进来。
pub fn should_fire(cfg: &GuardConfig, free_bytes: u64, now: i64) -> bool {
    cfg.enabled
        && !cfg.plan_id.trim().is_empty()
        && is_short(free_bytes, cfg.free_gb)
        && cooled(cfg.last_try, cooldown_of(cfg), now)
}

/// 冷却到什么时候结束（给界面说「X 之后才会再动」）。
pub fn next_at(cfg: &GuardConfig) -> Option<i64> {
    match (cfg.last_try, cfg.enabled) {
        (Some(at), true) => Some(at + cooldown_of(cfg) as i64 * 60),
        _ => None,
    }
}

/// 一块盘的读数。
pub struct Reading {
    pub free_bytes: u64,
    pub total_bytes: u64,
}

/// 按盘符读剩余量。读不到这块盘就是 `None`（拔掉的移动盘、U 盘换了盘符）。
pub fn reading_of(root: &str) -> Option<Reading> {
    let want = normalize_root(root);
    let volumes = crate::modules::disk_volumes::query().ok()?;
    let hit = volumes
        .iter()
        .find(|volume| normalize_root(&volume.root) == want)?;
    if hit.total_bytes == 0 {
        return None;
    }
    Some(Reading {
        free_bytes: hit.free_bytes,
        total_bytes: hit.total_bytes,
    })
}

/// 这块盘现在算哪一种：读不到 / 高于线 / 见底待动 / 见底冷却中。
///
/// 和 [`state_of`] 的差别只有一处：它只看一块盘。总状态由 [`overall_state`] 汇总，
/// 两块盘里一块见底就得说见底——报「高于线」是最坏的那种谎。
pub fn drive_state(cfg: &GuardConfig, free: Option<u64>, now: i64) -> &'static str {
    match free {
        None => "unknown",
        Some(free) if !is_short(free, cfg.free_gb) => "ok",
        Some(_) if cooled(cfg.last_try, cooldown_of(cfg), now) => "short",
        Some(_) => "cooling",
    }
}

/// 一块被盯着的盘此刻的样子。
#[derive(Debug, Clone, Serialize)]
pub struct DriveWatch {
    pub root: String,
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    /// `unknown` / `ok` / `short` / `cooling`（这一块盘自己的处境）。
    pub state: String,
}

/// 用户到底让我盯哪几块：多选优先，没多选就回落到单盘字段，都没有就是系统盘。
///
/// 顺序按用户勾的顺序给（界面照这个顺序列），重复与大小写差异在这里抹平。
pub fn watched_roots(cfg: &GuardConfig) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        let root = normalize_root(raw);
        if !root.is_empty() && !out.iter().any(|seen| seen == &root) {
            out.push(root);
        }
    };
    if cfg.roots.iter().any(|raw| !normalize_root(raw).is_empty()) {
        for raw in &cfg.roots {
            push(raw);
        }
    } else {
        push(&cfg.root);
    }
    if out.is_empty() {
        out.push(default_root());
    }
    out
}

/// 最该动手的那块盘：见底、读得到、余量最少。都高于线就是 `None`。
///
/// 先救余量最少的那块：两块盘同时见底时，剩 200 MB 的那块比剩 9 GB 的时间更紧。
pub fn most_urgent(cfg: &GuardConfig, drives: &[DriveWatch]) -> Option<DriveWatch> {
    drives
        .iter()
        .filter(|drive| match drive.free_bytes {
            Some(free) => is_short(free, cfg.free_gb),
            None => false,
        })
        .min_by_key(|drive| drive.free_bytes.unwrap_or(u64::MAX))
        .cloned()
}

/// 所有盯着的盘里最小的余量：一块见底这个数就见底，全都健康它就高于线。
pub fn tightest_free(drives: &[DriveWatch]) -> Option<u64> {
    drives.iter().filter_map(|drive| drive.free_bytes).min()
}

/// 总状态：几块盘合成一句话。
///
/// 优先级是「关着 > 没点名计划 > 有见底的 > 有冷却中的 > 全都读不到 > 全都高于线」。
/// 见底排在最前：哪怕另一块盘读不到，也不能因为读不到就把见底盖过去。
pub fn overall_state(cfg: &GuardConfig, drives: &[DriveWatch]) -> &'static str {
    if !cfg.enabled {
        return "off";
    }
    if cfg.plan_id.trim().is_empty() {
        return "no_plan";
    }
    if drives.iter().any(|drive| drive.state == "short") {
        return "short";
    }
    if drives.iter().any(|drive| drive.state == "cooling") {
        return "cooling";
    }
    if drives.iter().all(|drive| drive.state == "unknown") {
        return "unknown";
    }
    "ok"
}

/// 落盘的配置。读坏了就给缺省值：守卫的配置只有几栏，不像计划那样逐条抢救。
pub fn load(app: &AppHandle) -> GuardConfig {
    let Ok(store) = app.store(STORE_PATH) else {
        return GuardConfig::default();
    };
    let Some(value) = store.get(STORE_KEY) else {
        return GuardConfig::default();
    };
    serde_json::from_value(value).unwrap_or_default()
}

fn save(app: &AppHandle, cfg: &GuardConfig) -> Result<(), String> {
    let store = app.store(STORE_PATH).map_err(|err| err.to_string())?;
    store.set(
        STORE_KEY,
        serde_json::to_value(cfg).map_err(|err| err.to_string())?,
    );
    store.save().map_err(|err| err.to_string())
}

/// 一条可以接手的计划。换手时不看用户点没点它，只看它现在能清出多少。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Hand {
    pub id: String,
    pub name: String,
    /// 现在估算能清出多少；量不出来就是 0。
    pub bytes: i64,
    /// 量不准（有目录目标，只能走一遍才知道），排序时排在确知量之后。
    #[serde(default)]
    pub guess: bool,
}

/// 一场「见底」：从最后一段连续的自动动手算起，中间没有回落过。
#[derive(Debug, Clone, PartialEq)]
pub struct Spell {
    /// 这一场的第一笔自动动手发生在什么时候。
    pub since: i64,
    /// 到此刻已经持续多少秒。
    pub span_secs: i64,
    pub fires: usize,
    pub freed_bytes: i64,
    /// 这一场里已经试过哪几条计划（按出场顺序，去重）。
    pub tried: Vec<String>,
}

/// 这一场见底从什么时候开始。盘已经回到线上、或从没动过手，就没有「这一场」。
///
/// 判「连着」看的是两笔之间的间隔而不是绝对时刻：守卫一天最多动几笔，
/// 中间隔了 12 小时仍然算同一场——那 12 小时里盘一直没回到线上，只是没到点。
pub fn spell_of(fires: &[GuardFire], now: i64, settled: bool) -> Option<Spell> {
    if settled || fires.is_empty() {
        return None;
    }
    let mut picked: Vec<&GuardFire> = Vec::new();
    let mut cursor = now;
    for fire in fires.iter().rev() {
        if cursor.saturating_sub(fire.at) > SPELL_GAP_SECS {
            break;
        }
        picked.push(fire);
        cursor = fire.at;
    }
    if picked.is_empty() {
        return None;
    }
    picked.reverse();
    let since = picked[0].at;
    let mut tried: Vec<String> = Vec::new();
    for fire in &picked {
        if !fire.plan_id.is_empty() && !tried.iter().any(|id| id == &fire.plan_id) {
            tried.push(fire.plan_id.clone());
        }
    }
    Some(Spell {
        since,
        span_secs: now.saturating_sub(since),
        fires: picked.len(),
        freed_bytes: picked.iter().map(|fire| fire.freed_bytes).sum(),
        tried,
    })
}

/// 这一场见底里还排得上号的计划，按「能清出多少」从大到小。
///
/// 三条排除：用户点名的那条（它就是刚刚没清出量的那条）、这一场里试过的、
/// 量不出来又没有目录目标的（碰了也是白碰）。确知量排在「只能猜」的前面——
/// 猜的那条万一更小，换手等于把一轮动手换成一条空手流水。
pub fn queue_of(spell: Option<&Spell>, hands: &[Hand], exclude_id: &str) -> Vec<Hand> {
    let Some(spell) = spell else {
        return Vec::new();
    };
    if spell.span_secs < SPELL_SWITCH_SECS {
        return Vec::new();
    }
    let mut pool: Vec<Hand> = hands
        .iter()
        .filter(|hand| hand.id != exclude_id)
        .filter(|hand| !spell.tried.iter().any(|id| id == &hand.id))
        .filter(|hand| hand.bytes > 0 || hand.guess)
        .cloned()
        .collect();
    pool.sort_by(|a, b| {
        let rank = |hand: &Hand| if hand.guess { 0 } else { 1 };
        rank(b)
            .cmp(&rank(a))
            .then(b.bytes.cmp(&a.bytes))
            .then(a.name.cmp(&b.name))
    });
    pool
}

/// 下一个接手的计划；没人接手就是 `None`（该让用户改配置了）。
pub fn hand_over(spell: Option<&Spell>, hands: &[Hand], exclude_id: &str) -> Option<Hand> {
    queue_of(spell, hands, exclude_id).into_iter().next()
}

/// 一周里守卫动了什么：几次、最紧的那次是哪块盘、盘回没回到线上。
#[derive(Debug, Clone, Serialize, Default)]
pub struct GuardReport {
    /// 窗口内自动动手的次数。
    pub fires: usize,
    /// 窗口内一共清掉多少。
    pub freed_bytes: i64,
    /// 余量最低的那一次（「拦在最前面」的那次）。
    pub tightest: Option<GuardFire>,
    /// 最近一次。
    pub last: Option<GuardFire>,
    /// 最近那次之后盘已经回到线上：该说一句「已回落」，而不是一直挂着告警。
    pub settled: bool,
    /// 窗口内空手了几次。
    pub empty: usize,
    /// 连着空手几次（当前的退避档位）。
    pub empty_streak: u32,
    /// 这一场见底已经持续多少秒（盘回到线上就是 0）。
    pub spell_secs: i64,
    /// 这一场见底里一共清出多少。
    pub spell_freed: i64,
    /// 这一场里动过手的每一笔（新的在后），给界面列「试过谁、各清出多少」。
    pub tried: Vec<GuardFire>,
    /// 见底跨日、手上又没有能接手的计划了：该让用户改配置，而不是继续空跑。
    pub stuck: bool,
}

/// 算这份报告。纯函数：只吃流水、此刻余量和窗口，不碰盘也不碰 store。
pub fn report_of(
    cfg: &GuardConfig,
    free_bytes: Option<u64>,
    now: i64,
    days: u32,
    hands: &[Hand],
) -> GuardReport {
    let since = now - days as i64 * 24 * 60 * 60;
    let window: Vec<&GuardFire> = cfg
        .fires
        .iter()
        .filter(|fire| fire.at >= since)
        .collect();
    let tightest = window
        .iter()
        .min_by_key(|fire| fire.free_bytes)
        .map(|fire| (*fire).clone())
        .or_else(|| {
            // 窗口内没动过手：仍然是「最近一次」而不是空——首屏那句「上次是几号动的」
            // 不该因为跨过一周就消失。
            cfg.fires.last().cloned()
        });
    let last = cfg.fires.last().cloned();
    let settled = match (&last, free_bytes) {
        (Some(_), Some(free)) => !is_short(free, cfg.free_gb),
        _ => false,
    };
    let spell = spell_of(&cfg.fires, now, settled);
    let queue = queue_of(spell.as_ref(), hands, &cfg.plan_id);
    GuardReport {
        fires: window.len(),
        freed_bytes: window.iter().map(|fire| fire.freed_bytes).sum(),
        tightest: if window.is_empty() { None } else { tightest },
        last,
        settled,
        empty: window
            .iter()
            .filter(|fire| empty_of(fire.gated, fire.freed_bytes))
            .count(),
        empty_streak: cfg.empty_streak,
        spell_secs: spell.as_ref().map(|spell| spell.span_secs).unwrap_or(0),
        spell_freed: spell.as_ref().map(|spell| spell.freed_bytes).unwrap_or(0),
        tried: match &spell {
            Some(spell) => cfg
                .fires
                .iter()
                .filter(|fire| fire.at >= spell.since)
                .cloned()
                .collect(),
            None => Vec::new(),
        },
        stuck: spell
            .as_ref()
            .map(|spell| spell.span_secs >= SPELL_SWITCH_SECS && queue.is_empty())
            .unwrap_or(false),
    }
}

/// 界面读的一份：配置 + 此刻读数 + 派生状态。
#[derive(Debug, Clone, Serialize)]
pub struct GuardStatus {
    #[serde(flatten)]
    pub config: GuardConfig,
    /// 这块盘现在的剩余量；读不到为 `None`。
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    /// 绑定的计划还在不在（被删了要能一眼看出来）。
    pub plan_exists: bool,
    pub plan_name: String,
    /// 那条计划自己的启用状态。
    pub plan_enabled: bool,
    /// `off` / `no_plan` / `unknown` / `ok` / `short` / `cooling`。
    pub state: String,
    pub next_at: Option<i64>,
    /// 最近 7 天动了什么。
    pub report: GuardReport,
    /// 现在的实际间隔（连续空手会被拉长；用户写的 `cooldown_min` 不变）。
    pub cooldown_now: u32,
    /// 接力队列：见底跨日之后接下来会依次交给谁（最多 [`HAND_CAP`] 条）。
    pub hands: Vec<Hand>,
    /// 盯着的每一块盘此刻的样子（按用户勾的顺序）。
    pub drives: Vec<DriveWatch>,
}

pub fn status(app: &AppHandle) -> GuardStatus {
    let cfg = load(app);
    let now = now_secs();
    let drives: Vec<DriveWatch> = watched_roots(&cfg)
        .into_iter()
        .map(|root| {
            let reading = reading_of(&root);
            let free = reading.as_ref().map(|reading| reading.free_bytes);
            DriveWatch {
                root,
                free_bytes: free,
                total_bytes: reading.as_ref().map(|reading| reading.total_bytes),
                state: drive_state(&cfg, free, now).to_string(),
            }
        })
        .collect();
    // 顶层的三项是「此刻最该看的那块盘」：先看见底的，都健康就看余量最少的。
    let focus = most_urgent(&cfg, &drives).or_else(|| {
        drives
            .iter()
            .filter(|drive| drive.free_bytes.is_some())
            .min_by_key(|drive| drive.free_bytes.unwrap_or(u64::MAX))
            .cloned()
    });
    let plans = crate::modules::cleanup_plan::list(app);
    let plan = plans.iter().find(|plan| plan.id == cfg.plan_id);
    let hands = crate::modules::cleanup_plan::guard_hands(app);
    let mut listed = hands.clone();
    listed.truncate(HAND_CAP);
    GuardStatus {
        free_bytes: focus.as_ref().and_then(|drive| drive.free_bytes),
        total_bytes: focus.as_ref().and_then(|drive| drive.total_bytes),
        plan_exists: plan.is_some(),
        plan_name: plan.map(|plan| plan.name.clone()).unwrap_or_default(),
        plan_enabled: plan.map(|plan| plan.enabled).unwrap_or(false),
        state: overall_state(&cfg, &drives).to_string(),
        next_at: next_at(&cfg),
        report: report_of(&cfg, tightest_free(&drives), now, 7, &hands),
        cooldown_now: cooldown_of(&cfg),
        hands: listed,
        drives,
        config: cfg,
    }
}

/// 存配置。范围校验在这里做一次：界面给的下拉/数字框都能被绕过。
pub fn set_config(app: &AppHandle, mut incoming: GuardConfig) -> Result<GuardStatus, String> {
    // `roots` 是多选，`root` 是单盘时代留下的第一块：两边合起来归一，重复的抹掉。
    let mut picked: Vec<String> = Vec::new();
    for raw in incoming.roots.iter() {
        let root = normalize_root(raw);
        if !root.is_empty() && !picked.iter().any(|seen| seen == &root) {
            picked.push(root);
        }
    }
    if picked.is_empty() {
        let root = normalize_root(&incoming.root);
        if !root.is_empty() {
            picked.push(root);
        }
    }
    if picked.is_empty() {
        return Err("至少要盯一块盘".into());
    }
    incoming.root = picked[0].clone();
    incoming.roots = picked;
    if !incoming.plan_id.trim().is_empty()
        && !crate::modules::cleanup_plan::list(app)
            .iter()
            .any(|plan| plan.id == incoming.plan_id)
    {
        return Err(format!("没有这个计划：{}", incoming.plan_id));
    }
    incoming.free_gb = incoming.free_gb.clamp(MIN_FREE_GB, MAX_FREE_GB);
    incoming.cooldown_min = incoming.cooldown_min.clamp(MIN_COOLDOWN_MIN, MAX_COOLDOWN_MIN);
    // 关掉守卫不是「忘掉它动过手」：last_at / last_note 留着，重新打开时界面还能说
    // 「上次自动动手是 12-22 04:10，清了 12 GB」。
    let previous = load(app);
    incoming.last_at = previous.last_at;
    incoming.last_try = previous.last_try;
    incoming.last_note = previous.last_note;
    // 流水同样不许被界面的一次保存清掉：首屏那份战绩只活在后端。
    incoming.fires = previous.fires;
    incoming.empty_streak = previous.empty_streak;
    save(app, &incoming)?;
    Ok(status(app))
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|span| span.as_secs() as i64)
        .unwrap_or(0)
}

/// 后台每分钟看一眼。返回这次有没有真动手（0/1）。
///
/// 失败也要记 `last_try`：计划还有一批在等确认、计划刚好被停用——这些情况会
/// 一直成立，不记就会在见底的那几个小时里每 20 秒重试一次。
pub fn tick(app: &AppHandle) -> usize {
    let cfg = load(app);
    if !cfg.enabled || cfg.plan_id.trim().is_empty() {
        return 0;
    }
    let now = now_secs();
    // 一块盘一条线：见底的不止一块时先救余量最少的那块，其余下一拍再说。
    let drives: Vec<DriveWatch> = watched_roots(&cfg)
        .into_iter()
        .filter_map(|root| {
            let reading = reading_of(&root)?;
            Some(DriveWatch {
                root,
                free_bytes: Some(reading.free_bytes),
                total_bytes: Some(reading.total_bytes),
                state: String::new(),
            })
        })
        .collect();
    let Some(short) = most_urgent(&cfg, &drives) else {
        return 0;
    };
    let short_root = short.root;
    let free_bytes = short.free_bytes.unwrap_or(0);
    if !should_fire(&cfg, free_bytes, now) {
        return 0;
    }
    // 见底跨日就别再拿同一条计划反复跑同一批目录：这一场里试过谁、还有谁能接。
    let spell = spell_of(&cfg.fires, now, false);
    let crossed = spell
        .as_ref()
        .map(|spell| spell.span_secs >= SPELL_SWITCH_SECS)
        .unwrap_or(false);
    let hands = crate::modules::cleanup_plan::guard_hands(app);
    let queue = queue_of(spell.as_ref(), &hands, &cfg.plan_id);
    if crossed && queue.is_empty() {
        // 手上没有能接手的计划：再跑一遍只会多一条一模一样的空手流水。
        // 记下 last_try 把间隔推走，状态句里说清「等改配置」。
        let mut gave_up = cfg;
        gave_up.last_try = Some(now);
        gave_up.last_note = format!(
            "{} 只剩 {}，见底已 {} 小时：手上的计划都试过了，等改配置",
            short_root,
            crate::modules::cleanup_plan::human_bytes(free_bytes as i64),
            spell.as_ref().map(|spell| spell.span_secs).unwrap_or(0) / 3600
        );
        let _ = save(app, &gave_up);
        return 0;
    }
    // 队列非空就换手：交给排第一的那条，原来的计划留着不动（它没被改过任何配置）。
    let (plan_id, escalated) = match hand_over(spell.as_ref(), &hands, &cfg.plan_id) {
        Some(hand) => (hand.id, true),
        None => (cfg.plan_id.clone(), false),
    };
    match crate::modules::cleanup_plan::run_guard(app, &plan_id) {
        Ok(run) => {
            let mut cfg = cfg;
            let plan_name = crate::modules::cleanup_plan::list(app)
                .iter()
                .find(|plan| plan.id == plan_id)
                .map(|plan| plan.name.clone())
                .unwrap_or_default();
            cfg.last_at = Some(now);
            cfg.last_try = Some(now);
            let head = if crossed {
                format!(
                    "见底已 {} 小时，换「{}」接手",
                    spell.as_ref().map(|spell| spell.span_secs).unwrap_or(0) / 3600,
                    plan_name
                )
            } else {
                format!(
                    "{} 剩 {}，自动跑了「{}」",
                    short_root,
                    crate::modules::cleanup_plan::human_bytes(free_bytes as i64),
                    plan_name
                )
            };
            let tail = if empty_of(run.gated, run.freed_bytes) {
                let why = if run.gated {
                    run.reason.clone()
                } else {
                    "清出 0 字节".to_string()
                };
                format!("但空手：{why}")
            } else {
                format!(
                    "清了 {}",
                    crate::modules::cleanup_plan::human_bytes(run.freed_bytes)
                )
            };
            cfg.last_note = format!("{head}，{tail}");
            let empty = empty_of(run.gated, run.freed_bytes);
            cfg.empty_streak = if empty {
                cfg.empty_streak.saturating_add(1)
            } else {
                0
            };
            cfg.fires.push(GuardFire {
                at: now,
                root: short_root,
                free_bytes,
                plan_id,
                plan_name,
                freed_bytes: run.freed_bytes,
                gated: run.gated,
                escalated,
            });
            if cfg.fires.len() > FIRE_CAP {
                let drop = cfg.fires.len() - FIRE_CAP;
                cfg.fires.drain(0..drop);
            }
            let _ = save(app, &cfg);
            1
        }
        Err(err) => {
            crate::core::scheduler::trace_step(
                &format!("disk-guard-skip\tplan={}\terr={err}", cfg.plan_id),
                std::time::Duration::ZERO,
            );
            let mut cfg = cfg;
            cfg.last_try = Some(now);
            cfg.last_note = format!("没动：{err}");
            let _ = save(app, &cfg);
            0
        }
    }
}

/// 界面上的「现在查一次」：不等后台那一拍，立刻按同一套判据走一遍。
pub fn check_now(app: &AppHandle) -> GuardStatus {
    tick(app);
    status(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(free_gb: u32) -> GuardConfig {
        GuardConfig {
            enabled: true,
            root: "C:".into(),
            free_gb,
            plan_id: "p1".into(),
            cooldown_min: 60,
            ..GuardConfig::default()
        }
    }

    #[test]
    fn the_same_drive_written_four_ways_is_one_drive() {
        for raw in ["c:", "C:\\", " C:/ ", "c:\\\\"] {
            assert_eq!(normalize_root(raw), "C:", "{raw:?} 应归一成 C:");
        }
    }

    #[test]
    fn the_line_is_read_in_gigabytes() {
        assert_eq!(threshold_bytes(10), 10 * GIB);
        // 刚好等于门槛不算见底：用户写 10，就是「掉到 10 以下才动」。
        assert!(!is_short(10 * GIB as u64, 10));
        assert!(is_short(10 * GIB as u64 - 1, 10));
    }

    #[test]
    fn a_fresh_guard_fires_the_moment_the_line_is_crossed() {
        let now = 1_000_000;
        assert!(should_fire(&cfg(10), 2 * GIB as u64, now));
        assert!(!should_fire(&cfg(10), 60 * GIB as u64, now));
    }

    #[test]
    fn it_never_fires_before_the_user_names_a_plan() {
        let mut quiet = cfg(10);
        quiet.plan_id = "  ".into();
        assert!(!should_fire(&quiet, 1, 1_000_000));
        // 关着的守卫也一个字节都不许动。
        let mut off = cfg(10);
        off.enabled = false;
        assert!(!should_fire(&off, 1, 1_000_000));
    }

    #[test]
    fn the_cooldown_counts_from_the_last_attempt_not_the_last_success() {
        let now = 5_000_000;
        let mut seen = cfg(10);
        // 上一次尝试失败（last_at 空、last_try 有值）也算数：否则失败会每分钟重来。
        seen.last_try = Some(now - 60);
        assert!(!should_fire(&seen, 1, now), "一分钟内不许再动");
        seen.last_try = Some(now - 60 * 60);
        assert!(should_fire(&seen, 1, now), "满一小时该再试一次");
    }

    fn fire(at: i64, free_gb: u32, freed: i64) -> GuardFire {
        GuardFire {
            at,
            root: "C:".into(),
            free_bytes: free_gb as u64 * GIB as u64,
            plan_id: "p1".into(),
            plan_name: "夜间清理".into(),
            freed_bytes: freed,
            gated: false,
            escalated: false,
        }
    }

    fn hand(id: &str, name: &str, gb: i64) -> Hand {
        Hand {
            id: id.into(),
            name: name.into(),
            bytes: gb * GIB,
            guess: false,
        }
    }

    #[test]
    fn the_report_only_counts_the_window_but_still_remembers_the_last_one() {
        let now = 10 * 24 * 3600;
        let mut seen = cfg(10);
        seen.fires = vec![
            fire(now - 9 * 24 * 3600, 4, 100), // 窗口外
            fire(now - 2 * 24 * 3600, 6, 200),
            fire(now - 3600, 3, 300),
        ];
        let report = report_of(&seen, Some(50 * GIB as u64), now, 7, &[]);
        assert_eq!(report.fires, 2, "只算最近 7 天");
        assert_eq!(report.freed_bytes, 500);
        assert_eq!(report.tightest.map(|f| f.free_bytes), Some(3 * GIB as u64));
        assert_eq!(report.last.map(|f| f.free_bytes), Some(3 * GIB as u64));
        assert!(report.settled, "盘已经回到线上，该说「已回落」");
        // 仍在线上之下：不许说回落。
        assert!(!report_of(&seen, Some(2 * GIB as u64), now, 7, &[]).settled);
    }

    #[test]
    fn a_quiet_week_has_no_record_even_if_older_ones_exist() {
        let now = 40 * 24 * 3600;
        let mut seen = cfg(10);
        seen.fires = vec![fire(now - 20 * 24 * 3600, 4, 100)];
        let report = report_of(&seen, Some(50 * GIB as u64), now, 7, &[]);
        assert_eq!(report.fires, 0);
        assert_eq!(report.freed_bytes, 0);
        assert!(report.tightest.is_none(), "窗口内没动过手就不报「拦在最前面」");
        assert_eq!(report.last.map(|f| f.at), Some(now - 20 * 24 * 3600));
    }

    #[test]
    fn a_gated_round_and_a_zero_byte_round_both_count_as_empty() {
        assert!(empty_of(true, 0), "门槛挡下：没人清到东西");
        assert!(empty_of(false, 0), "真跑了但一个字节都没有");
        assert!(!empty_of(false, 1));
        // 空手也要拉长间隔：1x → 2x → 4x → 8x，封在 24 小时。
        let mut seen = cfg(10);
        seen.cooldown_min = 60;
        assert_eq!(cooldown_of(&seen), 60);
        seen.empty_streak = 1;
        assert_eq!(cooldown_of(&seen), 120);
        seen.empty_streak = 2;
        assert_eq!(cooldown_of(&seen), 240);
        seen.empty_streak = 3;
        assert_eq!(cooldown_of(&seen), 480);
        // 再空手也不再翻：8 倍封顶，且不超过一天。
        seen.empty_streak = 9;
        assert_eq!(cooldown_of(&seen), 480);
        seen.cooldown_min = 600;
        assert_eq!(cooldown_of(&seen), MAX_COOLDOWN_MIN);
    }

    #[test]
    fn empty_handed_runs_are_counted_apart_from_the_ones_that_cleared_something() {
        let now = 5 * 24 * 3600;
        let mut seen = cfg(10);
        let mut gated = fire(now - 7200, 3, 0);
        gated.gated = true;
        seen.fires = vec![fire(now - 3 * 24 * 3600, 6, 900), gated, fire(now - 60, 2, 0)];
        seen.empty_streak = 2;
        let report = report_of(&seen, Some(2 * GIB as u64), now, 7, &[]);
        assert_eq!(report.fires, 3);
        assert_eq!(report.empty, 2, "被门槛挡下与 0 字节都算空手");
        assert_eq!(report.empty_streak, 2);
        assert_eq!(report.freed_bytes, 900);
        // 只剩 2 GB、门槛 10 GB：仍在线上之下，不许说回落。
        assert!(!report.settled);
    }

    fn watch(root: &str, free_gb: Option<u32>, state: &str) -> DriveWatch {
        DriveWatch {
            root: root.into(),
            free_bytes: free_gb.map(|gb| gb as u64 * GIB as u64),
            total_bytes: None,
            state: state.into(),
        }
    }

    #[test]
    fn one_drive_below_its_line_makes_the_whole_guard_say_short() {
        let mut off = cfg(10);
        off.enabled = false;
        assert_eq!(
            overall_state(&off, &[watch("C:", Some(1), "short")]),
            "off",
            "关着就是关着，见底也不许说在动"
        );
        let mut unnamed = cfg(10);
        unnamed.plan_id = String::new();
        assert_eq!(overall_state(&unnamed, &[watch("C:", Some(1), "short")]), "no_plan");
        assert_eq!(overall_state(&cfg(10), &[]), "unknown");
        assert_eq!(
            overall_state(&cfg(10), &[watch("C:", None, "unknown"), watch("D:", None, "unknown")]),
            "unknown"
        );
        // 一块见底、一块健康：必须说见底——报「高于线」是最坏的那种谎。
        assert_eq!(
            overall_state(&cfg(10), &[watch("C:", Some(80), "ok"), watch("D:", Some(2), "short")]),
            "short"
        );
        assert_eq!(
            overall_state(&cfg(10), &[watch("C:", Some(80), "ok"), watch("D:", Some(2), "cooling")]),
            "cooling"
        );
        // 读不到的那块不许盖掉见底的那块。
        assert_eq!(
            overall_state(&cfg(10), &[watch("C:", None, "unknown"), watch("D:", Some(2), "short")]),
            "short"
        );
        assert_eq!(
            overall_state(&cfg(10), &[watch("C:", Some(80), "ok"), watch("D:", Some(60), "ok")]),
            "ok"
        );
    }

    #[test]
    fn a_drive_has_its_own_verdict_apart_from_the_others() {
        let now = 1_000_000;
        assert_eq!(drive_state(&cfg(10), None, now), "unknown");
        assert_eq!(drive_state(&cfg(10), Some(50 * GIB as u64), now), "ok");
        assert_eq!(drive_state(&cfg(10), Some(2 * GIB as u64), now), "short");
        let mut cooling = cfg(10);
        cooling.last_try = Some(now - 60);
        assert_eq!(drive_state(&cooling, Some(2 * GIB as u64), now), "cooling");
        // 刚好等于线不算见底（写 10 就是掉到 10 以下才动）。
        assert_eq!(drive_state(&cfg(10), Some(10 * GIB as u64), now), "ok");
    }

    #[test]
    fn the_guard_watches_every_drive_the_user_ticked_and_nothing_else() {
        let mut single = cfg(10);
        assert_eq!(watched_roots(&single), vec!["C:".to_string()], "老配置只有单盘");
        single.roots = vec!["d:/".into(), "C:".into(), "D:".into(), "  ".into()];
        assert_eq!(
            watched_roots(&single),
            vec!["D:".to_string(), "C:".to_string()],
            "多选优先、归一、去重，空串丢掉"
        );
        // 多选全空时回到单盘字段，不许变成「一块都不盯」。
        let mut empty = cfg(10);
        empty.roots = vec!["".into()];
        assert_eq!(watched_roots(&empty), vec!["C:".to_string()]);
    }

    #[test]
    fn the_tightest_drive_is_the_one_that_gets_the_round() {
        let seen = cfg(10);
        let drives = [
            watch("C:", Some(60), "ok"),
            watch("D:", Some(9), "short"),
            watch("E:", Some(2), "short"),
        ];
        let urgent = most_urgent(&seen, &drives).expect("两块都见底");
        assert_eq!(urgent.root, "E:", "先救余量最少的那块");
        assert_eq!(tightest_free(&drives), Some(2 * GIB as u64));
        // 全都高于线：没有该动的盘，也没有「最紧的余量」之外的结论。
        let healthy = [watch("C:", Some(60), "ok"), watch("D:", Some(60), "ok")];
        assert!(most_urgent(&seen, &healthy).is_none());
        assert_eq!(tightest_free(&healthy), Some(60 * GIB as u64));
        // 读不到的那块不参与「最紧」。
        let blind = [watch("C:", None, "unknown"), watch("D:", Some(4), "short")];
        assert_eq!(most_urgent(&seen, &blind).map(|drive| drive.root), Some("D:".to_string()));
        assert_eq!(tightest_free(&blind), Some(4 * GIB as u64));
    }

    #[test]
    fn within_the_first_day_the_same_plan_keeps_the_job() {
        let now = 10 * 24 * 3600;
        let mut seen = cfg(10);
        // 这一场才过了 3 小时：还没跨日，不许换手。
        seen.fires = vec![fire(now - 3 * 3600, 3, 0), fire(now - 3600, 3, 0)];
        let spell = spell_of(&seen.fires, now, false).expect("还在见底");
        assert_eq!(spell.span_secs, 3 * 3600);
        assert_eq!(spell.tried, vec!["p1".to_string()]);
        assert!(
            queue_of(Some(&spell), &[hand("p2", "大扫除", 20)], "p1").is_empty(),
            "头一天不换手：还是那条计划自己的事"
        );
        let report = report_of(
            &seen,
            Some(2 * GIB as u64),
            now,
            7,
            &[hand("p2", "大扫除", 20)],
        );
        assert_eq!(report.spell_secs, 3 * 3600);
        assert!(!report.stuck, "没跨日，谈不上卡住");
    }

    #[test]
    fn a_spell_that_outlives_a_day_hands_over_to_the_biggest_untried_plan() {
        let now = 10 * 24 * 3600;
        let mut seen = cfg(10);
        seen.fires = vec![
            fire(now - 30 * 3600, 2, 0),
            fire(now - 20 * 3600, 2, 0),
            fire(now - 2 * 3600, 2, 0),
        ];
        let spell = spell_of(&seen.fires, now, false).expect("横跨一天的见底");
        assert!(spell.span_secs >= SPELL_SWITCH_SECS);
        assert_eq!(spell.fires, 3);
        let hands = [
            hand("p1", "夜间清理", 1),
            hand("p2", "大扫除", 20),
            hand("p3", "小清理", 5),
        ];
        let pick = hand_over(Some(&spell), &hands, "p1").expect("该换手了");
        assert_eq!(pick.id, "p2", "换给能清出最多的那条");
        // 这一场里已经试过的 p2 不再排队，下一个是 p3。
        let mut tried = fire(now - 2 * 3600, 2, 0);
        tried.plan_id = "p2".into();
        tried.escalated = true;
        let mut again = seen.clone();
        again.fires.push(tried);
        let spell = spell_of(&again.fires, now, false).unwrap();
        assert_eq!(
            hand_over(Some(&spell), &hands, "p1").map(|hand| hand.id),
            Some("p3".to_string())
        );
    }

    #[test]
    fn when_every_hand_is_spent_the_report_says_stuck() {
        let now = 10 * 24 * 3600;
        let mut seen = cfg(10);
        let mut second = fire(now - 8 * 3600, 2, 0);
        second.plan_id = "p2".into();
        second.escalated = true;
        seen.fires = vec![fire(now - 30 * 3600, 2, 0), second];
        let report = report_of(
            &seen,
            Some(2 * GIB as u64),
            now,
            7,
            &[hand("p1", "夜间清理", 1), hand("p2", "大扫除", 20)],
        );
        assert!(report.stuck, "跨日了、都试过了、还见底：该说卡住");
        assert_eq!(report.tried.len(), 2, "这一场每一笔都要列出来");
        assert_eq!(report.spell_freed, 0);
        // 还有一条没试过的大扫除时时不许说卡住。
        let report = report_of(
            &seen,
            Some(2 * GIB as u64),
            now,
            7,
            &[
                hand("p1", "夜间清理", 1),
                hand("p2", "大扫除", 20),
                hand("p3", "小清理", 5),
            ],
        );
        assert!(!report.stuck);
    }

    #[test]
    fn an_unmeasured_hand_waits_behind_the_ones_we_can_size() {
        let now = 10 * 24 * 3600;
        let mut seen = cfg(10);
        seen.fires = vec![fire(now - 30 * 3600, 2, 0), fire(now - 8 * 3600, 2, 0)];
        let spell = spell_of(&seen.fires, now, false).unwrap();
        assert!(spell.span_secs >= SPELL_SWITCH_SECS);
        let hands = [
            Hand {
                id: "p2".into(),
                name: "目录大扫除".into(),
                bytes: 0,
                guess: true,
            },
            hand("p3", "回收站", 2),
        ];
        assert_eq!(
            hand_over(Some(&spell), &hands, "p1").map(|hand| hand.id),
            Some("p3".to_string()),
            "量不准的排在有数的后面"
        );
        // 一条量的都没有时，也允许猜着试一次——总比干等着强。
        let only_guess = [Hand {
            id: "p2".into(),
            name: "目录大扫除".into(),
            bytes: 0,
            guess: true,
        }];
        assert_eq!(
            hand_over(Some(&spell), &only_guess, "p1").map(|hand| hand.id),
            Some("p2".to_string())
        );
        // 既量不出来、也没有目录目标的，碰了也是白碰。
        let nothing = [Hand {
            id: "p4".into(),
            name: "空计划".into(),
            bytes: 0,
            guess: false,
        }];
        assert!(hand_over(Some(&spell), &nothing, "p1").is_none());
    }

    #[test]
    fn a_settled_drive_ends_the_spell_and_no_longer_hands_over() {
        let now = 10 * 24 * 3600;
        let mut seen = cfg(10);
        seen.fires = vec![fire(now - 30 * 3600, 2, 100), fire(now - 8 * 3600, 2, 100)];
        assert!(
            spell_of(&seen.fires, now, true).is_none(),
            "盘回落了，这一场就结束了"
        );
        let report = report_of(
            &seen,
            Some(80 * GIB as u64),
            now,
            7,
            &[hand("p2", "大扫除", 20)],
        );
        assert_eq!(report.spell_secs, 0);
        assert!(report.tried.is_empty());
        assert!(!report.stuck);
    }
}
