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
    pub plan_name: String,
    pub freed_bytes: i64,
}

/// 守卫的配置。字段都带缺省值：老版本升级上来、手改坏了其中一栏，
/// 剩下的照旧能用，不会因为一栏读不出来就整份回到「关」。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardConfig {
    /// 开关。缺字段当「关」——会自动删文件的东西，只能由用户显式打开。
    #[serde(default)]
    pub enabled: bool,
    /// 盯哪块盘，`C:` 这种形式（落盘时统一大写、不带反斜杠）。
    #[serde(default = "default_root")]
    pub root: String,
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
}

impl Default for GuardConfig {
    fn default() -> Self {
        GuardConfig {
            enabled: false,
            root: default_root(),
            free_gb: default_free_gb(),
            plan_id: String::new(),
            cooldown_min: default_cooldown(),
            last_at: None,
            last_try: None,
            last_note: String::new(),
            fires: Vec::new(),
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

/// 现在该不该动手。四个条件全中才算：开着、点了计划名、盘见底、冷却过了。
///
/// 这条判据是纯函数，单测直接打它；`tick` 只负责把真读数喂进来。
pub fn should_fire(cfg: &GuardConfig, free_bytes: u64, now: i64) -> bool {
    cfg.enabled
        && !cfg.plan_id.trim().is_empty()
        && is_short(free_bytes, cfg.free_gb)
        && cooled(cfg.last_try, cfg.cooldown_min, now)
}

/// 界面那句状态话取自这里，后端只出键。
pub fn state_of(cfg: &GuardConfig, free_bytes: Option<u64>, now: i64) -> &'static str {
    if !cfg.enabled {
        return "off";
    }
    if cfg.plan_id.trim().is_empty() {
        return "no_plan";
    }
    let Some(free) = free_bytes else {
        return "unknown";
    };
    if !is_short(free, cfg.free_gb) {
        return "ok";
    }
    if cooled(cfg.last_try, cfg.cooldown_min, now) {
        "short"
    } else {
        "cooling"
    }
}

/// 冷却到什么时候结束（给界面说「X 之后才会再动」）。
pub fn next_at(cfg: &GuardConfig) -> Option<i64> {
    match (cfg.last_try, cfg.enabled) {
        (Some(at), true) => Some(at + cfg.cooldown_min as i64 * 60),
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
}

/// 算这份报告。纯函数：只吃流水、此刻余量和窗口，不碰盘也不碰 store。
pub fn report_of(cfg: &GuardConfig, free_bytes: Option<u64>, now: i64, days: u32) -> GuardReport {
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
    GuardReport {
        fires: window.len(),
        freed_bytes: window.iter().map(|fire| fire.freed_bytes).sum(),
        tightest: if window.is_empty() { None } else { tightest },
        last,
        settled,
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
}

pub fn status(app: &AppHandle) -> GuardStatus {
    let cfg = load(app);
    let reading = reading_of(&cfg.root);
    let now = now_secs();
    let plans = crate::modules::cleanup_plan::list(app);
    let plan = plans.iter().find(|plan| plan.id == cfg.plan_id);
    GuardStatus {
        free_bytes: reading.as_ref().map(|reading| reading.free_bytes),
        total_bytes: reading.as_ref().map(|reading| reading.total_bytes),
        plan_exists: plan.is_some(),
        plan_name: plan.map(|plan| plan.name.clone()).unwrap_or_default(),
        plan_enabled: plan.map(|plan| plan.enabled).unwrap_or(false),
        state: state_of(&cfg, reading.as_ref().map(|reading| reading.free_bytes), now).to_string(),
        next_at: next_at(&cfg),
        report: report_of(
            &cfg,
            reading.as_ref().map(|reading| reading.free_bytes),
            now,
            7,
        ),
        config: cfg,
    }
}

/// 存配置。范围校验在这里做一次：界面给的下拉/数字框都能被绕过。
pub fn set_config(app: &AppHandle, mut incoming: GuardConfig) -> Result<GuardStatus, String> {
    incoming.root = normalize_root(&incoming.root);
    if incoming.root.is_empty() {
        return Err("要先选一块要盯的盘".into());
    }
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
    let Some(reading) = reading_of(&cfg.root) else {
        return 0;
    };
    let now = now_secs();
    if !should_fire(&cfg, reading.free_bytes, now) {
        return 0;
    }
    match crate::modules::cleanup_plan::run_guard(app, &cfg.plan_id) {
        Ok(run) => {
            let mut cfg = cfg;
            let plan_name = crate::modules::cleanup_plan::list(app)
                .iter()
                .find(|plan| plan.id == cfg.plan_id)
                .map(|plan| plan.name.clone())
                .unwrap_or_default();
            cfg.last_at = Some(now);
            cfg.last_try = Some(now);
            cfg.last_note = format!(
                "{} 剩 {}，自动跑了「{}」：清了 {}",
                cfg.root,
                crate::modules::cleanup_plan::human_bytes(reading.free_bytes as i64),
                plan_name,
                crate::modules::cleanup_plan::human_bytes(run.freed_bytes)
            );
            cfg.fires.push(GuardFire {
                at: now,
                root: cfg.root.clone(),
                free_bytes: reading.free_bytes,
                plan_name,
                freed_bytes: run.freed_bytes,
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
            plan_name: "夜间清理".into(),
            freed_bytes: freed,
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
        let report = report_of(&seen, Some(50 * GIB as u64), now, 7);
        assert_eq!(report.fires, 2, "只算最近 7 天");
        assert_eq!(report.freed_bytes, 500);
        assert_eq!(report.tightest.map(|f| f.free_bytes), Some(3 * GIB as u64));
        assert_eq!(report.last.map(|f| f.free_bytes), Some(3 * GIB as u64));
        assert!(report.settled, "盘已经回到线上，该说「已回落」");
        // 仍在线上之下：不许说回落。
        assert!(!report_of(&seen, Some(2 * GIB as u64), now, 7).settled);
    }

    #[test]
    fn a_quiet_week_has_no_record_even_if_older_ones_exist() {
        let now = 40 * 24 * 3600;
        let mut seen = cfg(10);
        seen.fires = vec![fire(now - 20 * 24 * 3600, 4, 100)];
        let report = report_of(&seen, Some(50 * GIB as u64), now, 7);
        assert_eq!(report.fires, 0);
        assert_eq!(report.freed_bytes, 0);
        assert!(report.tightest.is_none(), "窗口内没动过手就不报「拦在最前面」");
        assert_eq!(report.last.map(|f| f.at), Some(now - 20 * 24 * 3600));
    }

    #[test]
    fn every_state_has_a_reason_behind_it() {
        let now = 1_000_000;
        let mut off = cfg(10);
        off.enabled = false;
        assert_eq!(state_of(&off, Some(1), now), "off");
        let mut unnamed = cfg(10);
        unnamed.plan_id = String::new();
        assert_eq!(state_of(&unnamed, Some(1), now), "no_plan");
        assert_eq!(state_of(&cfg(10), None, now), "unknown");
        assert_eq!(state_of(&cfg(10), Some(50 * GIB as u64), now), "ok");
        assert_eq!(state_of(&cfg(10), Some(2 * GIB as u64), now), "short");
        let mut cooling = cfg(10);
        cooling.last_try = Some(now - 60);
        assert_eq!(state_of(&cooling, Some(2 * GIB as u64), now), "cooling");
    }
}
