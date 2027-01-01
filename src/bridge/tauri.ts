// Thin bridge over Tauri commands. Kept isolated so pages never call `invoke` directly.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface BinDrive {
  root: string;
  size_bytes: number;
  item_count: number;
  /** 这一行的统计时刻（Unix 秒）。慢盘沿用上次读数时，它比别的行旧。 */
  measured_at?: number;
}

export interface RecycleBinInfo {
  size_bytes: number;
  item_count: number;
  /** 每个固定卷的明细，含沿用上次读数的卷。 */
  drives: BinDrive[];
  /** 连历史读数都没有、本轮没答完的卷。 */
  skipped: string[];
  /** 合计里最旧那一行的统计时刻（Unix 秒）。 */
  measured_at: number;
}

/** 单卷清空的结局。`after_*` 只有 `measured` 为真时才有意义。 */
export interface EmptyBinDrive {
  root: string;
  before_bytes: number;
  before_items: number;
  after_bytes: number;
  after_items: number;
  measured: boolean;
  /** `cleared` / `blocked` / `timeout` / `error`。 */
  outcome: string;
  /** 失败时的一句人话。 */
  note: string;
}

export interface EmptyBinResult {
  /** 真实少掉的字节：清前清后两次量出来的差。 */
  freed_bytes: number;
  freed_items: number;
  /** 有卷没清成。 */
  partial: boolean;
  blocked_drives: string[];
  drives: EmptyBinDrive[];
  /** 点了名但不是本机固定盘的卷（拔掉的移动盘、网络盘、不存在的盘符）：没清。 */
  rejected_drives: string[];
}

/** 台账里最近一次清空回收站：失败的那次也在，`bytes` 是 0。 */
export interface RecycleBinLast {
  /** Unix 秒。 */
  at: number;
  bytes: number;
  ok: boolean;
  note: string;
}

export interface SearchIndexInfo {
  /** Windows.edb 的字节数；读不到（非提权被拒）时是 `null`，不是 0。 */
  edb_size_bytes: number | null;
  item_count: number;
  items_to_index: number;
  status: string;
}

export interface ThumbnailCacheEntry {
  name: string;
  size_bytes: number;
}

export interface ThumbnailCacheInfo {
  file_count: number;
  size_bytes: number;
  entries: ThumbnailCacheEntry[];
}

export interface ThumbnailCleanupResult {
  freed_bytes: number;
  removed_count: number;
  locked_names: string[];
}

/**
 * F-01 Query Recycle Bin total size and item count across all drives.
 *
 * 后端按卷并行统计并缓存五分钟；`force` 跳过缓存重算（界面上的「重新统计」）。
 */
export function queryRecycleBin(force = false): Promise<RecycleBinInfo> {
  return invoke<RecycleBinInfo>("query_recycle_bin", { force });
}

/**
 * F-01 Empty the Recycle Bin silently.
 *
 * `roots` 省略表示全部固定卷；传了就只清这几卷（例如只要 `C:\`、`D:\`，不动 19.7 GB 的 `E:\`）。
 */
export function emptyRecycleBin(roots?: string[]): Promise<EmptyBinResult> {
  return invoke<EmptyBinResult>("empty_recycle_bin", { roots: roots ?? null });
}

/** 上次清空回收站的结果（含失败），从台账里取最近一条。 */
export function recycleBinLast(): Promise<RecycleBinLast | null> {
  return invoke<RecycleBinLast | null>("recycle_bin_last");
}

/** 只报不删的档位要一个出口：打开对应的系统设置页。 */
export function openSystemSettings(target: "hibernate" | "pagefile"): Promise<void> {
  return invoke<void>("open_system_settings", { target });
}

/** F-02 Query Windows Search index size, counts and catalog status. */
export function querySearchIndex(): Promise<SearchIndexInfo> {
  return invoke<SearchIndexInfo>("query_search_index");
}

/** F-02 Rebuild the index. mode: "reindex" (re-crawl) or "reset" (database rebuild). */
export function rebuildSearchIndex(mode: "reindex" | "reset"): Promise<void> {
  return invoke("rebuild_search_index", { mode });
}

/** F-03 Scan thumbnail / icon cache databases and report size and counts. */
export function queryThumbnailCache(): Promise<ThumbnailCacheInfo> {
  return invoke<ThumbnailCacheInfo>("query_thumbnail_cache");
}

/** F-03 Delete unlocked thumbnail / icon cache databases. */
export function cleanupThumbnailCache(): Promise<ThumbnailCleanupResult> {
  return invoke<ThumbnailCleanupResult>("cleanup_thumbnail_cache");
}

/** A CLSID icon registered under This PC. */
export interface NamespaceIcon {
  clsid: string;
  /** Display name read from the CLSID registration, or a built-in fallback. */
  name: string;
  /** Owning application name inferred from the server EXE path; empty for system components. */
  app: string;
  /** Stable i18n kind key for built-in shell folders; empty otherwise. */
  kind: string;
  /** Base64 PNG data URL of the Shell icon; empty when extraction failed. */
  icon: string;
  /** Built-in Windows shell item, not added by third-party software. */
  is_system: boolean;
  /** hkcu | hklm | hklm_wow64 */
  scope: string;
  /** Only HKCU entries can be removed without elevation. */
  deletable: boolean;
  /** Whether this CLSID is on the persisted blocklist. */
  blocked: boolean;
}

/** Enumerate CLSID icons registered under This PC, annotated with blocklist state. */
export function queryNamespaceIcons(blocklist: string[]): Promise<NamespaceIcon[]> {
  return invoke<NamespaceIcon[]>("query_namespace_icons", { blocklist });
}

/** Guard pass: remove HKCU entries on the persisted blocklist. */
export function applyNamespaceBlocklist(): Promise<{ removed: number; skipped_machine: number }> {
  return invoke<{ removed: number; skipped_machine: number }>("apply_namespace_blocklist");
}

/** Remove a per-user (HKCU) This PC namespace entry immediately, without changing the blocklist. */
export function deleteNamespaceIcon(clsid: string, scope: string): Promise<void> {
  return invoke("delete_namespace_icon", { clsid, scope });
}

/** A curated everyday policy tweak surfaced under Tools. */
export interface PolicyTweak {
  id: string;
  /** hkcu | hklm */
  scope: string;
  /** Optimization currently applied. */
  enabled: boolean;
  /** Machine-wide tweak the current process cannot write without elevation. */
  locked: boolean;
}

/** List policy tweaks and whether each optimization is currently on. */
export function queryPolicyTweaks(): Promise<PolicyTweak[]> {
  return invoke<PolicyTweak[]>("query_policy_tweaks");
}

/** Apply or clear one policy tweak; turning off restores the system default. */
export function applyPolicyTweak(id: string, enabled: boolean): Promise<void> {
  return invoke("apply_policy_tweak", { id, enabled });
}

/** One autostart entry registered to run at logon. */
export interface StartupItem {
  /** Stable identifier: `<source>:<name>`. */
  id: string;
  /** Registry value name, or shortcut file stem for folder entries. */
  name: string;
  /** Command line (Run keys) or shortcut file name (folders). */
  command: string;
  /** hkcu_run | hklm_run | hklm_wow_run | hkcu_startup | hklm_startup */
  source: string;
  /** hkcu | hklm */
  scope: string;
  /** Whether the current process can remove this entry. */
  deletable: boolean;
  /** Whether the entry is disabled via StartupApproved (not deleted). */
  disabled: boolean;
}

/** What a startup write left behind, read back from the machine. */
export interface StartupOutcome {
  /** `<source>:<name>` of the row that was written. */
  id: string;
  name: string;
  /** Whether a fresh enumeration still lists the entry (remove only). */
  removed: boolean;
  /** StartupApproved state read back after the write (enable/disable only). */
  disabled: boolean;
  /** Whether the machine's state matches the request. */
  applied: boolean;
}

/** Why a startup write did not happen or did not land. */
export interface StartupFailure {
  /** denied | not_found | invalid_id | still_present | failed */
  code: string;
  /** Windows' own words; may be empty. */
  detail: string;
}

/** 一笔处置的回执。 */
export interface DeedReceipt {
  /** `<source>:<name>`。 */
  id: string;
  name: string;
  /** 处置时解析出的镜像名；解析不出是 null。 */
  image: string | null;
  /** startup | task | service */
  kind: string;
  /** disable | enable | remove | disable_start */
  action: string;
  /** 处置前的值（服务是启动类型档位，任务是启用位），恢复时按它回退。 */
  from: string;
  /** 处置后想要的值，同上。 */
  want: string;
  /** 处置时刻（epoch 秒）。 */
  at: number;
  /** pending | kept | still | undone | unknown */
  verdict: string;
  /** 这次开机里它实际花了多久（`still` 时有值）。 */
  seen_ms: number | null;
  /** 处置时它花的那段（`kept` 时说「省下」用的就是它）。 */
  saved_ms: number | null;
  /** 认账依据的那次开机时刻（UTC ISO）；空串表示还没有新的开机。 */
  boot_at: string;
}

/** 处置账的对账结果：同一 id 只算最新一笔。 */
export interface DeedLedger {
  receipts: DeedReceipt[];
  pending: number;
  kept: number;
  still: number;
  undone: number;
  unknown: number;
  /** 已认账那几笔当初合计省下的毫秒。 */
  saved_ms: number;
  /** 还没认账那几笔当初合计的毫秒。 */
  waiting_ms: number;
}

/** 三类来源，账按类取：三个页面各看自己那份。 */
export type DeedKind = "startup" | "task" | "service";

/**
 * 处置回执：把处置账与「当前世界」对账。
 *
 * 启动项对着上次开机耗时表 + 启动项清单；计划任务对着任务启用位；服务对着
 * 启动类型。现场全是现读的，所以结论会变，调用方按需重取。
 */
export function queryDeeds(kind: DeedKind): Promise<DeedLedger> {
  return invoke<DeedLedger>("disposal_deeds", { kind });
}

/** List all autostart entries (Run keys and Startup folders). */
export function queryStartupItems(): Promise<StartupItem[]> {
  return invoke<StartupItem[]>("query_startup_items");
}

/** 最近一次开机里某个应用花了多久（全量，不设下限）。 */
export interface StartupCost {
  /** 镜像名，小写（`msedge.exe`）。 */
  image: string;
  total_ms: number;
  /** 其中比预期多花的时间。 */
  extra_ms: number;
}

/** 启动项对账结果：`costs` 与传入的命令行逐位对应，对不上的位置是 null。 */
export interface StartupCosts {
  /** 那次开机的起始时刻（UTC ISO），读不到时为空串。 */
  at: string;
  costs: (StartupCost | null)[];
  /** 每条命令行解析出的镜像名，与 `costs` 同样逐位对应；解析不出来是 null。 */
  images: (string | null)[];
}

/**
 * 每个启动项在最近一次开机里花了多久。
 *
 * 读不到日志时 reject `elevation_required`——那批事件只开放给管理员，
 * 调用方要给提权出口，不能把它当 0 秒。
 */
export function queryStartupBootCosts(commands: string[]): Promise<StartupCosts> {
  return invoke<StartupCosts>("startup_boot_costs", { commands });
}

/** 一条体检结论。`kind` 决定文案，`params` 只是填进去的数。 */
export interface HealthIssue {
  id: string;
  /** disk_low | recycle_bin | temp_files | startup_dead | startup_crowd | port_owner_gone */
  kind: string;
  /** high | medium | low */
  severity: string;
  /** 已经量出来的占位值，前端按 kind 取词条再填。 */
  params: Record<string, string>;
  /** cleanup | tools-startup | tools-ports | tools-disk */
  action: string;
  /** 这条结论背后的读数时刻（Unix 秒）；沿用缓存时比体检时刻旧。 */
  measured_at?: number | null;
}

/** 没量过、这一轮报不出来的项。 */
export interface HealthUnmeasured {
  key: string;
  action: string;
}

/** 命令指向的文件已经不在了的自启项。 */
export interface HealthDeadStartup {
  id: string;
  name: string;
  command: string;
  /** 目前只有 missing_file。 */
  reason: string;
}

export interface HealthStartup {
  total: number;
  disabled: number;
  dead: HealthDeadStartup[];
}

/** 系统自己记的一次开机。全部是日志里的原始读数，没有推算。 */
export interface BootSample {
  /** 这次开机的起始时刻（UTC ISO）。显示时按本地时区格式化。 */
  at: string;
  boot_ms: number;
  main_path_ms: number;
  post_boot_ms: number;
  startup_apps: number;
  logon_wait_ms: number;
  devices_ms: number;
  explorer_ms: number;
  degraded: boolean;
}

/** 启动阶段拖后腿的一个应用。 */
export interface SlowApp {
  name: string;
  path: string;
  total_ms: number;
  /** 其中比预期多花的时间。 */
  extra_ms: number;
  at: string;
  /** 它在启动项清单里的 id；不是自启项（计划任务/服务拉起的）就是 null。 */
  startup_id?: string | null;
  /** 它的计划任务全路径；不是计划任务拉起、或有多个任务共用这个 exe 时是 null。 */
  task_path?: string | null;
  /** 拉起它的服务短名；不是服务拉起、或共享宿主（svchost）命中多条时是 null。 */
  service_name?: string | null;
  /** 命中多条时摊开的候选（只有计划任务与服务）。唯一命中不进这里。 */
  candidates: SlowCandidate[];
  /** 匹配到的候选总条数，含没列出来的。0 表示一个都没命中。 */
  candidate_total: number;
  /** 这一行背后的处置账；只有处置还在位（kept / pending）时才有值。 */
  deed?: SlowDeed | null;
}

/** 一个「可能是它」的候选。 */
export interface SlowCandidate {
  /** `task` / `service`。 */
  kind: string;
  /** 计划任务全路径，或服务短名。 */
  id: string;
  /** 给人看的名字。 */
  label: string;
}

/** 慢应用背后那笔处置账的当前结论。 */
export interface SlowDeed {
  kind: string;
  action: string;
  at: number;
  /** 只有 `kept` / `pending` 才会被后端放进来。 */
  verdict: string;
}

/** 开机耗时的参照线：近几次的中位数与本次的差。 */
export interface BootTrend {
  /** 参与统计的开机次数（含本次）。 */
  count: number;
  /** 历史样本数（不含本次）；小于 2 时 verdict 恒为 insufficient。 */
  history: number;
  boot_median_ms: number | null;
  /** 本次整机相对中位数的差，正数 = 更慢。 */
  boot_delta_ms: number | null;
  post_median_ms: number | null;
  post_delta_ms: number | null;
  /** `insufficient` / `faster` / `same` / `slower`。 */
  verdict: string;
}

/** 开机账。`null` 表示这一轮读不到（要管理员权限）。 */
export interface BootPerf {
  samples: BootSample[];
  trend: BootTrend;
  slow_apps: SlowApp[];
}

export interface HealthReport {
  checked_at: number;
  issues: HealthIssue[];
  unmeasured: HealthUnmeasured[];
  startup: HealthStartup;
  boot: BootPerf | null;
  /** 清单里空间项合计：清掉大概能回来多少字节。 */
  reclaimable_bytes: number;
}

/** 跑一次体检。只读、不阻断：单项失败只让那一项退化成「没量过」。 */
export function runHealthCheckup(): Promise<HealthReport> {
  return invoke<HealthReport>("run_health_checkup");
}

/** Remove one autostart entry by its id. Machine-wide entries need elevation. */
export function removeStartupItem(id: string): Promise<StartupOutcome> {
  return invoke<StartupOutcome>("remove_startup_item", { id });
}

/** Enable or disable an entry via StartupApproved; the entry is retained. */
export function setStartupEnabled(
  id: string,
  enabled: boolean,
): Promise<StartupOutcome> {
  return invoke<StartupOutcome>("set_startup_enabled", { id, enabled });
}

/** One running process, as enumerated from the Toolhelp32 snapshot. */
export interface ProcessInfo {
  pid: number;
  name: string;
  parent_pid: number;
  threads: number;
  /** Working set size in bytes; 0 when it could not be read. */
  memory_bytes: number;
  /** False for OS-critical processes, which get no end button. */
  terminable: boolean;
  /**
   * 结束它可能弄丢没保存的东西（浏览器、编辑器、Office）。判据在 Rust 的
   * `core::risky`，界面不自己维护名单。
   */
  risky: boolean;
  /** browser | editor | office | creative | media；空串表示不属于任何一类。 */
  risky_kind: string;
}

/** List all running processes, sorted by working-set size descending. */
export function queryProcesses(): Promise<ProcessInfo[]> {
  return invoke<ProcessInfo[]>("query_processes");
}

/** What actually happened after asking Windows to end a process. */
export interface ProcessTerminateOutcome {
  pid: number;
  process: string;
  /** `gone` 真退了 / `running` 请求发了但没退。三处入口同一套词。 */
  state: string;
  /** How long the backend waited before deciding; 0 when it never appeared. */
  waited_ms: number;
  /** 这次结束的是不是「可能还有没保存的东西」那一类进程。 */
  risky: boolean;
  /** 哪一类：browser | editor | office | creative | media。 */
  risky_kind: string;
}

/**
 * End a process picked from the list. `process` is checked against the live PID
 * first, so a PID that has been reused since the row was drawn is refused
 * instead of killing whatever took the slot.
 */
export function terminateProcess(
  pid: number,
  process: string,
): Promise<ProcessTerminateOutcome> {
  return invoke<ProcessTerminateOutcome>("terminate_process", { pid, process });
}

/** One registered Windows service, enumerated from the SCM (read-only). */
export interface ServiceInfo {
  name: string;
  display_name: string;
  /** running | stopped | pending | paused | unknown */
  state: string;
  /** boot | system | auto | demand | disabled | unknown */
  start_type: string;
  binary_path: string;
  /** Stop is refused for these rows; the badge and the guard share one list. */
  critical: boolean;
  /** 可执行文件名（小写，如 `winmgmt.exe`）；体检页按它把慢应用指到这一行。 */
  image?: string | null;
}

/** List registered Win32 services with state and config. Read-only. */
export function queryServices(): Promise<ServiceInfo[]> {
  return invoke<ServiceInfo[]>("query_services");
}

/** What a service start / stop left behind, read back from the SCM. */
export interface ServiceStateOutcome {
  name: string;
  display_name: string;
  /** start | stop */
  action: string;
  state_before: string;
  state_after: string;
  /** True only when the re-read shows the state that was asked for. */
  applied: boolean;
  /** How long the backend waited for the transition, in milliseconds. */
  waited_ms: number;
}

/**
 * A refusal with a stable code, so the UI can say why in the reader's language:
 * critical | disabled | denied | not_found | same_state | busy | failed.
 * `detail` is Windows' own wording and may be empty.
 */
export interface ServiceFailure {
  code: string;
  detail: string;
}

/** Start (`running = true`) or stop one service by its internal name. */
export function setServiceState(
  name: string,
  running: boolean,
): Promise<ServiceStateOutcome> {
  return invoke<ServiceStateOutcome>("set_service_state", { name, running });
}

/**
 * 一次启动类型改写的结果。
 *
 * `applied` 只认读回来的档位：组策略或 ACL 能让调用「返回成功」却把档位留在原处。
 */
export interface ServiceStartTypeOutcome {
  name: string;
  display_name: string;
  /** 改写前的档位：auto | demand | disabled（boot / system 只读）。 */
  before: string;
  after: string;
  applied: boolean;
  /** 账本口径的一行原委：`from=auto;to=disabled`。 */
  detail: string;
}

/**
 * 改一条服务的启动类型：`auto` 自动 / `demand` 手动 / `disabled` 禁用。
 *
 * 这一路管的是「下次开机还起不起」，管不了现在这一次——改成 disabled 不会把
 * 正在跑的停掉。想现在停是 `setServiceState`。
 */
export function setServiceStartType(
  name: string,
  kind: "auto" | "demand" | "disabled",
): Promise<ServiceStartTypeOutcome> {
  return invoke<ServiceStartTypeOutcome>("set_service_start_type", { name, kind });
}

export interface RuleConfig {
  id: string;
  enabled: boolean;
  /** recycle_bin | search_index | thumbnail_cache | temp_files | folder | system_junk */
  target: string;
  threshold_bytes: number | null;
  schedule: string | null;
  /** auto_execute | notify_only */
  action: string;
  /**
   * `target === "folder"` 时要量的目录。规则引擎只拿它当触发器：命中后按
   * `older_days` 备一批待确认，删什么由清理计划那套闸门决定。
   */
  path?: string | null;
  /** 目录规则的年龄线（天），只收这么久没动过的文件。 */
  older_days?: number | null;
  /**
   * `target === "system_junk"` 时的清理范围：`safe`（默认，只清安全档）或
   * `safe_careful`（连谨慎档一起清）。阈值的读数按同一个范围算，两处不能各算一套。
   */
  junk_scope?: string | null;
  /**
   * `target === "system_junk"` 时点名不动的项（按 id）。范围是「最多清到哪」，
   * 排除项是「这些别动」——两件事一起决定这一轮碰什么、阈值读多少。
   */
  junk_exclude?: string[] | null;
}

/** 一个目录现在占多大；`error` 非空表示没量成，不是 0 字节。 */
export interface FolderUsage {
  path: string;
  bytes: number;
  files: number;
  /** 撞到时间/文件数预算，读数只是下限。 */
  truncated: boolean;
  /** 读不了的子目录数：读数仍可用，只是有缺口。 */
  denied: number;
  error: string | null;
}

/** `refresh` 为真会跳过 30 分钟缓存，当场走一遍目录。 */
export function folderUsage(path: string, refresh = false): Promise<FolderUsage> {
  return invoke<FolderUsage>("folder_usage", { path, refresh });
}

/** One manageable set of firewall rules: a named group or a per-program bucket. */
export interface FirewallScope {
  /** `g:<group>` or `app:<exe>`; echoed back verbatim on write. */
  id: string;
  /** Display text; empty means "rules with no program", named by the UI. */
  label: string;
  /** group | app */
  kind: string;
  rules: number;
  enabled: number;
  disabled: number;
  inbound: number;
  outbound: number;
  allow: number;
  block: number;
  /** Bitmask of the profiles any rule here applies to (1 domain / 2 private / 4 public). */
  profiles: number;
  /** Shipped with Windows; disabling it can take a built-in feature with it. */
  builtin: boolean;
}

/** One stored rule, shown read-only in the detail tab. */
export interface FirewallRule {
  scope: string;
  name: string;
  group: string;
  /** in | out */
  direction: string;
  /** allow | block */
  action: string;
  enabled: boolean;
  profiles: number;
  /** tcp | udp | icmpv4 | icmpv6 | any | numeric code */
  protocol: string;
  local_ports: string;
  remote_ports: string;
  /** Program basename, lowercase; empty when the rule is not bound to one. */
  app: string;
  service: string;
}

export interface FirewallSnapshot {
  /** Profiles the machine is on right now (bitmask). */
  current_profiles: number;
  /** Profiles where the firewall is switched on (bitmask). */
  enabled_profiles: number;
  /** True only when every active profile has the firewall on. */
  firewall_enabled: boolean;
  rules_total: number;
  rules_enabled: number;
  scopes: FirewallScope[];
  rules: FirewallRule[];
}

/** Read every firewall rule, folded into scopes. Read-only. */
export function queryFirewall(): Promise<FirewallSnapshot> {
  return invoke<FirewallSnapshot>("query_firewall");
}

/** What a scope toggle left behind, read back from the store. */
export interface FirewallScopeOutcome {
  scope: string;
  label: string;
  /** enable | disable */
  action: string;
  rules_total: number;
  rules_changed: number;
  enabled_before: number;
  enabled_after: number;
  /** True only when the re-read shows the state that was asked for. */
  applied: boolean;
  waited_ms: number;
}

/**
 * A refusal with a stable code, so the UI can say why in the reader's language:
 * denied | not_found | same_state | failed. `detail` is Windows' own wording.
 */
export interface FirewallFailure {
  code: string;
  detail: string;
}

/** Turn every rule in one scope on (`enabled = true`) or off. */
export function setFirewallScopeEnabled(
  scope: string,
  enabled: boolean,
): Promise<FirewallScopeOutcome> {
  return invoke<FirewallScopeOutcome>("set_firewall_scope_enabled", { scope, enabled });
}

export interface AppSettings {
  theme: string;
  locale: string;
  elevation: string;
  /** Whether the user explicitly picked an elevation mode. */
  elevation_chosen?: boolean;
  autostart: boolean;
  rules: RuleConfig[];
  /** CLSIDs blocked from showing under This PC. */
  blocked_namespace: string[];
  /** 订阅的更新通道；空串表示跟随当前构建所在通道。 */
  update_channel?: string;
  /** 侧栏是否收成大图标栏（界面偏好）。 */
  sidebar_collapsed?: boolean;
  /** 每个工具被打开过几次（key = 视图名）。网格「最近用过」排序读它。 */
  tool_use?: Record<string, number>;
  /** 最近打开过的工具视图，按最近使用倒序；仪表盘顶部「最近使用」读它。 */
  tool_recent?: string[];
  /** 是否已用旧 `tool_use` 次数表补过最近列表（后端只迁移一次）。 */
  tool_recent_seeded?: boolean;
  /** 仪表盘右侧自定义固定工具，按用户排列顺序，最多 3 个。 */
  quick_tools?: string[];
}

/**
 * 记一次「打开过这个工具」，返回整张计数表。
 *
 * 单独一条写路径，不走 `save_settings`：那条会把 `elevation_chosen` 置 true，
 * 点开一个工具不该被理解成选定了提权方式。
 */
export function bumpToolUse(view: string): Promise<Record<string, number>> {
  return invoke<Record<string, number>>("bump_tool_use", { view });
}

/** 保存仪表盘右侧自定义固定工具，返回规范化后的顺序。 */
export function setQuickTools(views: string[]): Promise<string[]> {
  return invoke<string[]>("set_quick_tools", { views });
}

/** 从仪表盘「最近使用」里移除一个工具，返回新的最近列表。 */
export function forgetRecentTool(view: string): Promise<string[]> {
  return invoke<string[]>("forget_recent_tool", { view });
}

/**
 * How the running binary is deployed: `machine` = Program Files, `user` =
 * %LOCALAPPDATA%\Programs, `portable` = launched from anywhere else.
 */
export type InstallKind = "machine" | "user" | "portable";

/** Where the running binary lives, detected from its own path. */
export interface InstallScope {
  machine_wide: boolean;
  kind: InstallKind;
}

/** Query the install scope detected from the current executable path. */
export function getInstallScope(): Promise<InstallScope> {
  return invoke<InstallScope>("get_install_scope");
}

/** Whether this process actually has an elevated token right now. */
export function isElevated(): Promise<boolean> {
  return invoke<boolean>("is_elevated");
}

/** 单实例闸门的状态：这一份是不是唯一的那个、本次运行合并过几次重复启动。 */
export interface InstanceState {
  primary: boolean;
  merged: number;
  last_merge_ago_ms: number | null;
  handoff_waited_ms: number | null;
  /** 最近几次合并，按时间倒序。 */
  recent: MergeRecord[];
  /** 上一次运行的流水；第一次运行（盘上没记录）为 null。 */
  previous: PreviousRun | null;
  /** 最近 10 分钟内你自己点开的次数——连点与「开机自启一次」靠这个分开。 */
  burst: number;
  /** 这一份进程是谁拉起来的；问不到（非闸门持有者）为 null。 */
  origin: LaunchSourceName | null;
  /** 近 7 天各来源各几次，次数多的在前。 */
  origins: OriginCount[];
  /** 近 7 天一共起来几次。 */
  origins_total: number;
  /** 启动时从盘上接管的端点：`none` 没有旧文件 · `orphan` 残文件已清 · `live` 另有一份还在听。 */
  inherited_endpoint: InheritedEndpoint;
  /** 近 7 天「点了但没送进来」的次数——静默失败唯一的账。 */
  unreached_7d: number;
  /** 最近一次没送进来的时刻（墙钟毫秒，`null` = 没有）。 */
  unreached_last_ms: number | null;
}

/**
 * 启动时那个端点文件的下场。
 *
 * 三种结局必须分开：没有旧文件（第一次跑）、旧文件是残的（上一个进程被强杀）、
 * 端点还在听（真的另有一份在跑）。前两种都能正常起来，第三种才该让位。
 */
export type InheritedEndpoint =
  | { state: "none" }
  | { state: "orphan"; pid: number; port: number }
  | { state: "live"; pid: number; port: number };

/** 启动来源。与后端 `LaunchSource`、台账文件里的那一列同名。 */
export type LaunchSourceName = "boot" | "manual" | "update" | "elevated";

/** 近 7 天里某个来源起来了多少次。 */
export interface OriginCount {
  source: LaunchSourceName;
  count: number;
}

/** 上一次运行的流水：那次几点起来的、合并过几次、每次从哪来。 */
export interface PreviousRun {
  /** 上次运行起来的墙钟毫秒。 */
  started_ms: number;
  /** 按时间倒序，最多 10 条。 */
  records: PrevRecord[];
  /** 上次是怎么结束的；null 表示没来得及记——被强制结束、断电都长这样。 */
  ended: PrevEnd | null;
  /** 上次跑了多久；没有收尾（或墙钟被改过算不出正数）就是 null。 */
  duration_ms: number | null;
}

/** 上次运行的收尾方式。 */
export interface PrevEnd {
  kind: "normal" | "update" | "elevated" | "panic";
  at_ms: number;
}

/** 上次运行里的一条合并，口径与 `MergeRecord` 一致（只少了「多久以前」）。 */
export interface PrevRecord {
  source: "user" | "login";
  at_ms: number;
  raised: boolean;
}

/** 一次被合并掉的重复启动：第几次、从哪来、多久以前、有没有把窗口叫出来。 */
export interface MergeRecord {
  /** 本次运行的第几次（从 1 起），与日志里的序号一致。 */
  seq: number;
  source: "user" | "login";
  ago_ms: number;
  /** 墙钟毫秒，界面自己按本地格式成「几点几分」。 */
  at_ms: number;
  /** 有没有把窗口叫到前台：登录自启那一份没有。 */
  raised: boolean;
}

export function getInstanceState(): Promise<InstanceState> {
  return invoke<InstanceState>("get_instance_state");
}

/** 合并回执：又一份启动被并到本窗口时推一次。`source` 与 `recent[].source` 同源。 */
export interface MergedEvent {
  source: "user" | "login";
  total: number;
}

export const INSTANCE_MERGED_EVENT = "instance://merged";

export function onInstanceMerged(
  handler: (event: MergedEvent) => void,
): Promise<UnlistenFn> {
  return listen<MergedEvent>(INSTANCE_MERGED_EVENT, (ev) => handler(ev.payload));
}

/** Result of asking Windows to relaunch Dockio elevated. */
export interface ElevationResult {
  /** False when the UAC prompt was dismissed; this instance keeps running. */
  elevated: boolean;
}

/**
 * Relaunch this executable through the UAC prompt. On success the current
 * process exits, so callers must not rely on any code after the await.
 */
export function relaunchElevated(): Promise<ElevationResult> {
  return invoke<ElevationResult>("relaunch_elevated");
}

/**
 * 以管理员身份补清一条计划里「缺管理员」的那部分。
 *
 * 未提权时这会走一次 UAC，提权后的进程带着计划 id 起来自己补完；已提权则就地补。
 * 谨慎项一律不碰——它们必须有人看着确认，不会因为这次有管理员就被顺手删掉。
 */
export function cleanupPlanTopupAdmin(id: string): Promise<ElevationResult> {
  return invoke<ElevationResult>("cleanup_plan_topup_admin", { id });
}

/** Whether the OS currently has Dockio registered to run at logon. */
export interface AutostartState {
  enabled: boolean;
}

/** Read the real logon entry state (not the persisted preference). */
export function getAutostart(): Promise<AutostartState> {
  return invoke<AutostartState>("get_autostart");
}

/** Add or remove the logon entry. Launches with `--autostart` (tray only). */
export function setAutostart(enabled: boolean): Promise<void> {
  return invoke<void>("set_autostart", { enabled });
}

/** Live CPU / memory / system-disk snapshot. */
export interface SystemMetrics {
  /** CPU busy fraction 0..=100; -1 before the first baseline sample. */
  cpu_percent: number;
  mem_total_bytes: number;
  mem_available_bytes: number;
  disk_total_bytes: number;
  disk_free_bytes: number;
  /** Drive root the disk figures belong to, e.g. "C:". */
  disk_root: string;
}

/** Query live system metrics. */
export function querySystemMetrics(): Promise<SystemMetrics> {
  return invoke<SystemMetrics>("query_system_metrics");
}

/** One temperature / fan / voltage reading. */
export interface ThermalReading {
  /** Hardware path, e.g. "MSI MAG Z390 TOMAHAWK / Nuvoton NCT6797D". */
  hardware: string;
  /** Hardware class: Cpu / Motherboard / GpuAmd / Storage / ThermalZone. */
  kind: string;
  /** Sensor class: Temperature / Fan / Control / Load. */
  type: string;
  /** Sensor name, e.g. "CPU Package" / "Fan #1". */
  name: string;
  value: number;
  /** "°C" / "RPM" / "%" / "W" / "V" */
  unit: string;
}

/** One collection pass. `source` says which path the numbers came from. */
export interface ThermalSnapshot {
  /** At least one reading was produced. */
  ok: boolean;
  /** ISO 8601 or `unix:<secs>` when the sidecar could not fill it. */
  collected_at: string;
  /** "sidecar" (elevated, complete) or "acpi" (no elevation, thermal zones only). */
  source: string;
  /** Empty when complete; otherwise a reason code such as `acpi_only`. */
  reason: string;
  readings: ThermalReading[];
}

/**
 * Read temperatures and fan speeds.
 *
 * `full = false` stays on the unprivileged path (ACPI thermal zones only), so
 * opening the page never raises a UAC prompt. `full = true` launches the
 * elevated sidecar for the complete set.
 */
export function queryThermal(full: boolean): Promise<ThermalSnapshot> {
  return invoke<ThermalSnapshot>("query_thermal", { full });
}

/** Static system information snapshot. */
export interface SystemInfo {
  computer_name: string;
  os_name: string;
  os_version: string;
  os_build: string;
  architecture: string;
  cpu_name: string;
  cpu_cores: number;
  memory_total_bytes: number;
  disk_total_bytes: number;
  disk_free_bytes: number;
}

/** Query static system information (OS, CPU, memory, system disk). */
export function querySystemInfo(): Promise<SystemInfo> {
  return invoke<SystemInfo>("query_system_info");
}

/** One registered installed program (read-only enumeration). */
export interface InstalledProgram {
  id: string;
  name: string;
  version: string;
  publisher: string;
  install_date: string;
  install_location: string;
  scope: string;
  /** EstimatedSize from the registry, in bytes (0 when the vendor registered none). */
  size_bytes: number;
  uninstall_string: string;
  quiet_uninstall_string: string;
}

/** List installed programs registered under the Uninstall keys. */
export function queryInstalledPrograms(): Promise<InstalledProgram[]> {
  return invoke<InstalledProgram[]>("query_installed_programs");
}

/** What was launched after asking a program to uninstall itself. */
export interface ProgramUninstall {
  command: string;
  msi: boolean;
  /** 解析出来的卸载程序路径（已展开环境变量、已做 PATH 查找）。 */
  exe: string;
  /** 子进程 pid。 */
  pid: number | null;
  /** 观察窗口内就已退出 —— GUI 卸载器立刻退出基本等于失败。 */
  exited: boolean;
  exit_code: number | null;
  /** 卸载器自己打印的内容（尾部若干行）。 */
  output_tail: string;
  /** MSI 卸载且 Dockio 未提权：会弹 UAC 或静默失败。 */
  needs_admin: boolean;
  elevated: boolean;
}

/** Launch the program's own uninstaller (interactive; returns as soon as it starts). */
export function programUninstall(id: string): Promise<ProgramUninstall> {
  return invoke<ProgramUninstall>("program_uninstall", { id });
}

/** One leftover after an uninstall. */
export interface ResidueItem {
  /** dir | file | registry */
  kind: string;
  path: string;
  bytes: number;
  /** Which root it was found under. */
  reason: string;
}

export interface ResidueScan {
  program: string;
  install_location: string;
  items: ResidueItem[];
  scanned_entries: number;
}

export interface ResidueErase {
  path: string;
  freed_bytes: number;
}

/** Look for what a program left behind. Read-only. */
export function programResidueScan(
  name: string,
  installLocation: string,
  id: string,
): Promise<ResidueScan> {
  return invoke<ResidueScan>("program_residue_scan", { name, installLocation, id });
}

/** Delete one leftover for good (no recycle bin). */
export function programResidueErase(
  kind: string,
  path: string,
  program: string,
): Promise<ResidueErase> {
  return invoke<ResidueErase>("program_residue_erase", { kind, path, program });
}

/** Result of one TCP connect probe. */
export interface PortProbe {
  host: string;
  port: number;
  reachable: boolean;
  latency_ms: number | null;
  error: string;
}

/** Probe a TCP host:port for reachability and handshake latency. */
export function probeNetworkPort(host: string, port: number): Promise<PortProbe> {
  return invoke<PortProbe>("probe_network_port", { host, port });
}

/** One target in the connectivity diagnosis. */
export interface NetdiagProbe {
  name: string;
  /** "tcp" or "icmp": an ICMP row has no port, and `connect_ms` is the round trip. */
  kind: string;
  host: string;
  port: number;
  /** Domain resolution time; `null` when the host was an IP literal. */
  dns_ms: number | null;
  addresses: string[];
  /** TCP connect time; `null` when resolution failed first. */
  connect_ms: number | null;
  ok: boolean;
  /** Stable key for the failure class (`dns`/`empty`/`connect`/`icmp`); localized in the UI. */
  error_kind: string | null;
  /** Raw system error text only — never a translated sentence. */
  error: string | null;
}

/** Public egress address as seen from outside. */
export interface NetdiagEgress {
  ip: string | null;
  /** Which service answered, so the number can be traced back. */
  source: string;
  /** Services tried in order; the first success stops the chain. */
  attempts: string[];
  elapsed_ms: number;
  /** Stable key (`http`/`invalid`); localized in the UI. */
  error_kind: string | null;
  error: string | null;
}

/** Full diagnosis result: per-target latency, egress IP, default gateway. */
export interface DiagnosticsReport {
  probes: NetdiagProbe[];
  egress: NetdiagEgress;
  gateway: string | null;
  checked_at_ms: number;
}

/** This run plus the one before it, so the UI can say what changed. */
export interface DiagnosticsRun {
  report: DiagnosticsReport;
  /** `null` on the first run, or when the stored history could not be read. */
  previous: DiagnosticsReport | null;
}

/** Run the whole diagnosis serially. Read-only; only keeps its own history file. */
export function runNetworkDiagnostics(timeoutMs?: number): Promise<DiagnosticsRun> {
  return invoke<DiagnosticsRun>("run_network_diagnostics", {
    timeoutMs: timeoutMs ?? null,
  });
}

/**
 * Save an already-rendered diagnosis report wherever the user points the native
 * dialog. Resolves to the saved path, or `null` when the dialog was cancelled.
 */
export function exportNetdiagReport(input: {
  fileName: string;
  title: string;
  contents: string;
}): Promise<string | null> {
  return invoke<string | null>("export_netdiag_report", {
    fileName: input.fileName,
    title: input.title,
    contents: input.contents,
  });
}

/** Result of one repair action. `status` is a stable key, never a sentence. */
export interface RepairOutcome {
  id: string;
  /** `ok` | `failed` | `needs_admin` */
  status: string;
  exit_code: number | null;
  /** Console output, already decoded from the OEM code page and capped backend-side. */
  output: string;
  needs_reboot: boolean;
  /** 会不会打断现有连接（后端表里的口径，界面不用再猜）。 */
  destructive: boolean;
  elapsed_ms: number;
}

/**
 * Run one whitelisted repair action by id. The command line itself lives in the
 * backend table, so this call can never smuggle in an arbitrary command.
 */
export function runNetdiagRepair(actionId: string): Promise<RepairOutcome> {
  return invoke<RepairOutcome>("run_netdiag_repair", { actionId });
}

/** One local network adapter with its configuration (read-only). */
export interface AdapterInfo {
  name: string;
  description: string;
  /** NetCfg instance GUID; the write unit for enable/disable. */
  guid: string;
  if_index: number;
  mac: string;
  /** admin state: up | down | testing | unknown. Independent of `status`. */
  admin: string;
  /** up | down | unknown */
  status: string;
  addresses: string[];
  gateways: string[];
  dns: string[];
  mtu: number;
}

/** List local network adapters with addresses, gateway and DNS. Read-only. */
export function queryNetworkAdapters(): Promise<AdapterInfo[]> {
  return invoke<AdapterInfo[]>("query_network_adapters");
}

export interface AdapterOutcome {
  guid: string;
  name: string;
  /** enable | disable */
  action: string;
  admin_before: string;
  admin_after: string;
  /** True only when the re-read shows the state that was asked for. */
  applied: boolean;
  waited_ms: number;
}

/** Turn one network connection on or off; refusals carry a code and a detail. */
export function setNetworkAdapterEnabled(
  guid: string,
  enabled: boolean,
): Promise<AdapterOutcome> {
  return invoke<AdapterOutcome>("set_network_adapter_enabled", { guid, enabled });
}

/** One local TCP/UDP endpoint and the process that owns it (read-only). */
export interface PortEntry {
  /** TCP | UDP */
  protocol: string;
  /** IPv4 | IPv6 */
  family: string;
  local_addr: string;
  local_port: number;
  /** Empty for listeners and UDP sockets. */
  remote_addr: string;
  remote_port: number;
  /** listen | established | syn_sent | syn_received | fin_wait | close_wait | closing | last_ack */
  state: string;
  pid: number;
  /** Empty when the owner could not be resolved. */
  process: string;
  /** Whether the UI may offer to end this owner (the backend owns the rule). */
  terminable: boolean;
  /** 结束它可能弄丢没保存的东西（浏览器、编辑器、Office）。判据在 `core::risky`。 */
  risky: boolean;
  /** browser | editor | office | creative | media；空串表示不属于任何一类。 */
  risky_kind: string;
  /** 持有者已经不在进程表里：这行的端口是它留下的，没有可结束的对象。 */
  owner_gone: boolean;
  /** 这一行已经卡在「持有者已结束」多久（毫秒）；持有者还在时恒为 0。 */
  gone_for_ms: number;
  /** 留下这个端口的程序名（它退出前最后一次看到的名字）；空串表示没见过它活着。 */
  gone_owner_name: string;
}

/** List local TCP/UDP endpoints with their owning process. Read-only. */
export function queryPortUsage(): Promise<PortEntry[]> {
  return invoke<PortEntry[]>("query_port_usage");
}

/** Result of ending the process behind a port. */
export interface TerminateOutcome {
  pid: number;
  process: string;
  /** Endpoints owned by that PID before the kill. */
  ports_before: number;
  /** Endpoints still owned by that PID right after the kill (usually 0). */
  ports_after: number;
  /** `gone` 真退了 / `running` 请求发了但没退。 */
  state: string;
  /** 为了确认这件事等了多少毫秒。 */
  waited_ms: number;
  /** 端口在预算内是否全部放掉：true 表示 ports_after 是实测的 0。 */
  settled: boolean;
  /** 从进程退掉到端口归零用了多少毫秒（没归零时是实际等到的预算）。 */
  release_waited_ms: number;
  /** 这次结束的是不是「可能还有没保存的东西」那一类进程。 */
  risky: boolean;
  /** 哪一类：browser | editor | office | creative | media。 */
  risky_kind: string;
}

/**
 * End the process that owns a port. `process` is checked against the live PID
 * name, so a reused PID is refused instead of killing a stranger.
 */
export function terminatePortOwner(pid: number, process: string): Promise<TerminateOutcome> {
  return invoke<TerminateOutcome>("terminate_port_owner", { pid, process });
}

/** One logical drive / volume (read-only). */
export interface VolumeInfo {
  root: string;
  label: string;
  filesystem: string;
  /** fixed | removable | remote | cdrom | ramdisk | unknown */
  drive_type: string;
  total_bytes: number;
  free_bytes: number;
}

/** List logical volumes with capacity, file system and drive type. Read-only. */
export function queryDiskVolumes(): Promise<VolumeInfo[]> {
  return invoke<VolumeInfo[]>("query_disk_volumes");
}

/** One persistent environment variable (read-only). */
export interface EnvVar {
  name: string;
  value: string;
  /** user | system */
  scope: string;
}

/** List persistent user and system environment variables. Read-only. */
export function queryEnvVars(): Promise<EnvVar[]> {
  return invoke<EnvVar[]>("query_env_vars");
}

/** One registered font (read-only). */
export interface FontEntry {
  name: string;
  file: string;
  /** system | user */
  scope: string;
}

/** List registered system and user fonts. Read-only. */
export function queryFonts(): Promise<FontEntry[]> {
  return invoke<FontEntry[]>("query_fonts");
}

/** One registered scheduled task (read-only). */
export interface ScheduledTask {
  name: string;
  path: string;
  /** Disabled | Queued | Ready | Running | Unknown */
  state: string;
  enabled: boolean;
  /** Owner read off the task's security descriptor: SYSTEM, Administrators, a SID… */
  owner: string;
  /** Owner is a machine account and this session is not elevated. */
  needs_admin: boolean;
  /** 这条任务实际拉起的可执行文件名（小写），如 `msedge.exe`；只有 COM/邮件动作时为 null。 */
  exec_image?: string | null;
}

/** List scheduled tasks across the Task Scheduler folder tree. Read-only. */
export function queryScheduledTasks(): Promise<ScheduledTask[]> {
  return invoke<ScheduledTask[]>("query_scheduled_tasks");
}

/** Why a task write did not happen: a code plus the scheduler's own words. */
export interface ScheduledTaskWriteFailure {
  /** denied | not_found | invalid_path | disabled | failed */
  code: string;
  detail: string;
}

/** Enable/disable result, with the state read back from the Task Scheduler. */
export interface ScheduledTaskStateOutcome {
  path: string;
  enabled_before: boolean;
  enabled_after: boolean;
  /** Disabled | Queued | Ready | Running, re-read after the write. */
  state_after: string;
  /** True only when the read-back matches the requested value. */
  applied: boolean;
}

/** Start-now result, with the state read back from the Task Scheduler. */
export interface ScheduledTaskRunOutcome {
  path: string;
  state_after: string;
}

/** Enable or disable one task by its full registered path. */
export function setScheduledTaskEnabled(
  path: string,
  enabled: boolean,
): Promise<ScheduledTaskStateOutcome> {
  return invoke<ScheduledTaskStateOutcome>("set_scheduled_task_enabled", { path, enabled });
}

/** Ask the Task Scheduler to start one task now. */
export function runScheduledTask(path: string): Promise<ScheduledTaskRunOutcome> {
  return invoke<ScheduledTaskRunOutcome>("run_scheduled_task", { path });
}


/** One registered power plan (read-only). */
export interface PowerScheme {
  guid: string;
  name: string;
  active: boolean;
}

/** List registered power plans and mark the active one. Read-only. */
export function queryPowerSchemes(): Promise<PowerScheme[]> {
  return invoke<PowerScheme[]>("query_power_schemes");
}

/** Power-plan switch result, with the active plan read back from Windows. */
export interface ActivatePowerOutcome {
  guid: string;
  name: string;
  active_before: string;
  active_after: string;
  /** False when Windows kept another plan active (for example a locked policy). */
  applied: boolean;
}

/** Make one registered power plan the active plan. */
export function activatePowerScheme(guid: string): Promise<ActivatePowerOutcome> {
  return invoke<ActivatePowerOutcome>("activate_power_scheme", { guid });
}

/** One registered user profile (read-only). */
export interface UserProfile {
  account: string;
  sid: string;
  image_path: string;
  builtin: boolean;
}

/** List registered user profiles with resolved account names. Read-only. */
export function queryUserProfiles(): Promise<UserProfile[]> {
  return invoke<UserProfile[]>("query_user_profiles");
}

/** One installed hotfix / quick-fix engineering entry (read-only). */
export interface InstalledUpdate {
  /** Hotfix identifier, e.g. `KB5127694`. */
  hotfix_id: string;
  /** Update category, e.g. `Update`, `Security Update`. */
  description: string;
  /** Install date formatted `yyyy-MM-dd`; empty when unavailable. */
  installed_on: string;
  /** Installing account; empty when unavailable. */
  installed_by: string;
}

/** List installed hotfixes via WMI. Read-only. */
export function queryInstalledUpdates(): Promise<InstalledUpdate[]> {
  return invoke<InstalledUpdate[]>("query_installed_updates");
}

/** One display adapter (read-only). */
export interface GraphicsAdapter {
  /** Adapter / product name. */
  name: string;
  /** Driver version string; empty when unavailable. */
  driver_version: string;
  /** GPU processor description; empty when unavailable. */
  processor: string;
  /** Video mode description (resolution / color depth); empty when inactive. */
  mode: string;
  /** Adapter status, e.g. `OK`; empty when unavailable. */
  status: string;
}

/** List display adapters via WMI. Read-only. */
export function queryGraphicsAdapters(): Promise<GraphicsAdapter[]> {
  return invoke<GraphicsAdapter[]>("query_graphics_adapters");
}

/** One physical disk drive (read-only). */
export interface DiskDrive {
  /** Drive model / product name. */
  model: string;
  /** Bus / interface type, e.g. `IDE`, `SCSI`; empty when unavailable. */
  interface: string;
  /** Drive serial number; empty when unavailable. */
  serial: string;
  /** Drive status, e.g. `OK`; empty when unavailable. */
  status: string;
}

/** List physical disk drives via WMI. Read-only. */
export function queryDiskDrives(): Promise<DiskDrive[]> {
  return invoke<DiskDrive[]>("query_disk_drives");
}

/** One installed memory stick (read-only). */
export interface MemoryModule {
  /** Module manufacturer code; empty when unavailable. */
  manufacturer: string;
  /** Part number / model; empty when unavailable. */
  part_number: string;
  /** Module serial number; empty when unavailable. */
  serial: string;
  /** Slot locator, e.g. `ChannelA-DIMM0`; empty when unavailable. */
  slot: string;
}

/** List installed memory sticks via WMI. Read-only. */
export function queryMemoryModules(): Promise<MemoryModule[]> {
  return invoke<MemoryModule[]>("query_memory_modules");
}

/** One network share (read-only). */
export interface NetworkShare {
  /** Share name, e.g. `C$` or `Data1`. */
  name: string;
  /** Local path the share maps to; empty for IPC shares. */
  path: string;
  /** Share description / comment; empty when unavailable. */
  description: string;
  /** Share status, e.g. `OK`; empty when unavailable. */
  status: string;
}

/** List network shares via WMI. Read-only. */
export function queryNetworkShares(): Promise<NetworkShare[]> {
  return invoke<NetworkShare[]>("query_network_shares");
}

/** One attached monitor (read-only). */
export interface MonitorInfo {
  /** Monitor name / description. */
  name: string;
  /** Manufacturer label; empty or a generic placeholder when unavailable. */
  manufacturer: string;
  /** Monitor type description; empty when unavailable. */
  kind: string;
}

/** List attached monitors via WMI. Read-only. */
export function queryMonitors(): Promise<MonitorInfo[]> {
  return invoke<MonitorInfo[]>("query_monitors");
}

/** One registered Explorer context menu verb (read-only). */
export interface ContextMenuEntry {
  id: string;
  name: string;
  command: string;
  mount: string;
  scope: string;
}

/** List registered Explorer context menu verbs. */
export function queryContextMenu(): Promise<ContextMenuEntry[]> {
  return invoke<ContextMenuEntry[]>("query_context_menu");
}

/** Outcome of hashing one file. */
export interface FileHashResult {
  path: string;
  algorithm: string;
  /** Lowercase hex digest; empty when `ok` is false. */
  hash: string;
  size_bytes: number;
  ok: boolean;
  /** Human-readable error when not ok; empty on success. */
  error: string;
}

/** Stream-hash one file (SHA-256). Read-only; the file is not modified. */
export function computeFileHash(path: string, algorithm: string): Promise<FileHashResult> {
  return invoke<FileHashResult>("compute_file_hash", { path, algorithm });
}

/**
 * Large-file scan v2. One hit: the file itself plus which subfolder of the
 * scanned root it lives in (`""` = directly in the root).
 */
export interface LargeFileHit {
  name: string;
  path: string;
  size_bytes: number;
  modified_ms: number;
  age_days: number;
  group: string;
}

/** One subfolder's share of the hits. */
export interface LargeFilesGroup {
  label: string;
  bytes: number;
  count: number;
}

/** One folder in the volume tree. `bytes`/`files` count everything below it, hit or not. */
export interface LargeFilesDirNode {
  path: string;
  label: string;
  depth: number;
  bytes: number;
  files: number;
  /** Bytes sitting directly in this folder rather than in a kept child. */
  direct_bytes: number;
  direct_files: number;
  /** How much of `bytes` is above the threshold — what can be acted on here. */
  hit_bytes: number;
  hit_count: number;
  children: LargeFilesDirNode[];
}

export type LargeFilesStop = "none" | "cancelled" | "files" | "time";

/** Result of a large-file scan. Read-only; nothing is deleted. */
export interface LargeFilesResult {
  roots: string[];
  threshold_bytes: number;
  /** 0 means "any age". */
  older_days: number;
  scanned_files: number;
  matched: number;
  bytes: number;
  denied: number;
  stop_reason: LargeFilesStop;
  elapsed_ms: number;
  /** Hits exist beyond what `entries` carries. */
  truncated: boolean;
  groups: LargeFilesGroup[];
  entries: LargeFileHit[];
  /** Volume tree: every scanned file by folder, not only the hits. */
  tree: LargeFilesDirNode[];
}

export interface LargeFilesProgress {
  scanned: number;
  matched: number;
  bytes: number;
  current: string;
  elapsed_ms: number;
}

export interface LargeFilesStatus {
  running: boolean;
  roots: string[];
  progress: LargeFilesProgress;
  finished: boolean;
  stop_reason: LargeFilesStop;
  /** Last finished answer, kept by the backend so a remounted view can restore it. */
  result: LargeFilesResult | null;
}

/** A pickable scan root: a drive or one of the user's folders. */
export interface LargeFilesRoot {
  path: string;
  label: string;
  kind: "drive" | "folder";
}

export function largeFilesRoots(): Promise<LargeFilesRoot[]> {
  return invoke<LargeFilesRoot[]>("large_files_roots");
}

/** Start a scan; results arrive as `large-files:done` / `large-files:progress`. */
export function largeFilesScan(
  roots: string[],
  minBytes: number,
  olderDays: number,
): Promise<void> {
  return invoke<void>("large_files_scan", {
    roots,
    minBytes,
    olderDays,
  });
}

export function largeFilesStatus(): Promise<LargeFilesStatus> {
  return invoke<LargeFilesStatus>("large_files_status");
}

export function largeFilesCancel(): Promise<void> {
  return invoke<void>("large_files_cancel");
}

/** One file that survived the purge, with the reason. */
export interface PurgeFailure {
  path: string;
  reason: string;
}

export interface PurgeReport {
  deleted: number;
  freed_bytes: number;
  failed: PurgeFailure[];
}

/** Irreversible: files go away, nothing goes to the recycle bin. */
export function largeFilesPurge(paths: string[]): Promise<PurgeReport> {
  return invoke<PurgeReport>("large_files_purge", { paths });
}

/** Open Explorer with the file selected. */
export function largeFilesReveal(path: string): Promise<void> {
  return invoke<void>("large_files_reveal", { path });
}

/** Open a folder in Explorer — the exit the folder tree needs. */
export function largeFilesOpenDir(path: string): Promise<void> {
  return invoke<void>("large_files_open_dir", { path });
}

export function onLargeFilesProgress(
  handler: (event: LargeFilesProgress) => void,
): Promise<UnlistenFn> {
  return listen<LargeFilesProgress>("large-files:progress", (ev) => handler(ev.payload));
}

export function onLargeFilesDone(
  handler: (event: LargeFilesResult) => void,
): Promise<UnlistenFn> {
  return listen<LargeFilesResult>("large-files:done", (ev) => handler(ev.payload));
}

/**
 * 清理进度（三项共用一条事件，靠 `target` 区分）。
 *
 * `total` 只有「此刻知道总量」的项才非 0：临时文件用缓存快照的件数、回收站用
 * 卷数、缩略图缓存是 0/1。拿不到总量时界面只报件数，不编百分比。
 */
export interface CleanupProgress {
  target: "recycleBin" | "thumbnail" | "temp";
  done: number;
  total: number;
  label: string;
  freed_bytes: number;
}

export function onCleanupProgress(
  handler: (event: CleanupProgress) => void,
): Promise<UnlistenFn> {
  return listen<CleanupProgress>("cleanup:progress", (ev) => handler(ev.payload));
}

/** One file inside a duplicate group. */
export interface DuplicateEntry {
  name: string;
  path: string;
  size_bytes: number;
}

/** A group of files with identical content (same size and SHA-256). */
export interface DuplicateGroup {
  hash: string;
  size_bytes: number;
  entries: DuplicateEntry[];
}

/** Result of a duplicate-file scan. */
export interface DuplicatesResult {
  threshold_bytes: number;
  scanned_files: number;
  groups: DuplicateGroup[];
}

/** Find duplicate files above a size threshold, matched by size then SHA-256. Read-only. */
export function findDuplicates(thresholdBytes: number): Promise<DuplicatesResult> {
  return invoke<DuplicatesResult>("find_duplicates", { thresholdBytes });
}

/** Current Unicode text on the system clipboard. */
export interface ClipboardText {
  text: string;
  has_text: boolean;
  /** 失败码：`no_text` / `cannot_open` / `cannot_lock`；读到了是空串。界面按码查词条。 */
  code: string;
}

/** Read the current Unicode text on the system clipboard. */
export function readClipboardText(): Promise<ClipboardText> {
  return invoke<ClipboardText>("read_clipboard_text");
}

/** Replace the clipboard Unicode text. */
export function writeClipboardText(text: string): Promise<void> {
  return invoke("write_clipboard_text", { text });
}

/** One direct child of a directory, for the rename preview (read-only). */
export interface RenameEntry {
  name: string;
  path: string;
  is_dir: boolean;
  size_bytes: number;
}

/** List the direct children of a directory for the rename preview. Read-only. */
export function listDirectory(dir: string): Promise<RenameEntry[]> {
  return invoke<RenameEntry[]>("list_directory", { dir });
}

/** One planned rename, sent to the backend only for preview `ok` items. */
export interface RenamePlan {
  old_path: string;
  new_name: string;
}

export interface RenameFailure {
  old_name: string;
  reason: string;
}

export interface RenameOutcome {
  renamed: number;
  skipped: number;
  failures: RenameFailure[];
}

/** Apply the safe subset of planned renames. The backend re-validates each item. */
export function applyRename(plans: RenamePlan[]): Promise<RenameOutcome> {
  return invoke<RenameOutcome>("apply_rename", { plans });
}

/** One recorded notification-area (tray) icon and its visibility state. */
export interface TrayItem {
  id: string;
  name: string;
  executable: string;
  promoted: boolean;
  packaged: boolean;
}

/** Enumerate recorded tray icons with their current visibility. Read-only. */
export function queryTrayToggles(): Promise<TrayItem[]> {
  return invoke<TrayItem[]>("query_tray_toggles");
}

/** Toggle one tray icon's corner visibility (per-user HKCU write). */
export function setTrayToggle(id: string, promoted: boolean): Promise<void> {
  return invoke<void>("set_tray_toggle", { id, promoted });
}

export type TrayMenuSnapshot = {
  status?: string;
  detail?: string;
  error?: string | null;
  generatedAt?: string;
  source?: string;
  items?: { id: string; label: string; checked: boolean }[];
};

export function trayMenuSnapshot(): Promise<TrayMenuSnapshot> {
  return invoke<TrayMenuSnapshot>("tray_menu_snapshot");
}

/** Scanned reclaimable entries under the temp directories. */
export interface TempFilesInfo {
  size_bytes: number;
  file_count: number;
  entries: { name: string; size_bytes: number }[];
  /** 扫描时刻（Unix 秒）；0 表示来源不明的旧快照。 */
  measured_at?: number;
}

/** Read the cached temp-size snapshot without walking the disk. Null until the
 *  first background scan completes. */
export function queryTempFiles(): Promise<TempFilesInfo | null> {
  return invoke<TempFilesInfo | null>("query_temp_files");
}

/** Refresh the temp-size snapshot. A full %TEMP% walk is minutes of disk I/O on
 *  a real machine, so the backend is TTL-gated: `force` false returns the
 *  snapshot on hand and only walks when it is stale; `force` true is the user's
 *  "recount". Returns null when there has never been a completed scan. */
export function scanTempFiles(force = false): Promise<TempFilesInfo | null> {
  return invoke<TempFilesInfo | null>("scan_temp_files", { force });
}

/** Whether the main window is really on screen (visible and not minimized).
 *  The DOM cannot answer this: a hidden WebView2 still reports
 *  `visibilityState === "visible"` and `hasFocus() === true`. */
export function windowOnScreen(): Promise<boolean> {
  return invoke<boolean>("window_on_screen");
}

/** Outcome of a temp cleanup pass. */
export interface TempCleanupResult {
  freed_bytes: number;
  removed_count: number;
  /** Files held open or otherwise not deletable; left in place. */
  locked_count: number;
  /** Files skipped because they were modified recently. */
  skipped_age: number;
  /** Other entries skipped: symlinks, directories, unreadable metadata. */
  skipped_other: number;
  /** 被排除规则放过的条目数（本来会删、规则说别动）。 */
  skipped_rule: number;
  /** 那部分占多少字节：不在 freed_bytes 里。 */
  skipped_rule_bytes: number;
}

/** Safely clear eligible temp files, then refresh the cached snapshot. */
export function cleanupTempFiles(): Promise<TempCleanupResult> {
  return invoke<TempCleanupResult>("cleanup_temp_files");
}

/** One WSL distribution, as read from the registry plus `wsl -l -v`. */
export interface WslDistro {
  name: string;
  /** 1 = WSL1, 2 = WSL2. */
  version: number;
  /** Running / Stopped / …; empty when the CLI could not be asked. */
  state: string;
  is_default: boolean;
  base_path: string;
  vhdx_path: string | null;
  /** File length of ext4.vhdx. */
  size_bytes: number;
  /** Bytes actually allocated on disk (sparse files report the real footprint). */
  disk_bytes: number;
  sparse: boolean;
  /** Bytes in use inside ext4; null when the distro is not running (we never wake it). */
  used_bytes: number | null;
  /** disk_bytes - used_bytes: what compaction can hand back. Null when unknown. */
  reclaimable_bytes: number | null;
}

export interface WslSnapshot {
  available: boolean;
  elevated: boolean;
  wsl_version: string;
  distros: WslDistro[];
  /** Why the CLI could not be asked, when it could not. */
  note: string;
}

export interface WslExport {
  path: string;
  bytes: number;
  seconds: number;
}

export interface WslCompact {
  before_bytes: number;
  after_bytes: number;
  freed_bytes: number;
  log: string;
}

/** Inventory of installed distributions. Read-only; `skipCli` skips wsl.exe. */
export function wslList(skipCli = false): Promise<WslSnapshot> {
  return invoke<WslSnapshot>("wsl_list", { skipCli });
}

/** Ask for a target file, then export the distro to it. Null = user cancelled. */
export function wslExport(name: string): Promise<WslExport | null> {
  return invoke<WslExport | null>("wsl_export", { name });
}

/** Stop WSL and compact the distro's vhdx. Rejects with "NEED_ADMIN" without it. */
export function wslCompact(name: string): Promise<WslCompact> {
  return invoke<WslCompact>("wsl_compact", { name });
}

/** Turn sparse mode on/off (`wsl --manage <d> --set-sparse`). */
export function wslSetSparse(name: string, sparse: boolean): Promise<WslDistro> {
  return invoke<WslDistro>("wsl_set_sparse", { name, sparse });
}

/** Raw output of the last failed wsl.exe / diskpart call. */
export function wslLastError(): Promise<string> {
  return invoke<string>("wsl_last_error");
}

/** Read persisted settings and rules. */
export function getSettings(): Promise<AppSettings> {
  return invoke<AppSettings>("get_settings");
}

/** Persist settings and rules. */
export function saveSettings(settings: AppSettings): Promise<void> {
  return invoke("save_settings", { settings });
}

/** One retained metric snapshot, in bytes. -1 means collection failed. */
export interface MetricSample {
  timestamp: number;
  recycle_bin: number;
  search_index: number;
  thumbnail_cache: number;
  /** CPU busy fraction 0..=100; -1 when unavailable. */
  cpu_percent: number;
  /** Memory used fraction 0..=100; -1 when unavailable. */
  mem_percent: number;
}

/** Return retained metric samples for the trend charts. */
export function getMetricHistory(): Promise<MetricSample[]> {
  return invoke<MetricSample[]>("get_metric_history");
}

/** Payload pushed by the scheduler when a rule crosses its threshold. */
export interface RuleFiredEvent {
  rule_id: string;
  target: string;
  action: string;
  metric_bytes: number;
  threshold_bytes: number;
  /// Whether the background action actually ran.
  executed: boolean;
  message: string;
}

/** Scheduler event name. Must match `core::scheduler::RULE_FIRED_EVENT`. */
export const RULE_FIRED_EVENT = "dockio://rule-fired";

/** Maps a rule target to its i18n message key under the `rules` namespace. */
export const RULE_TARGET_KEYS: Record<string, string> = {
  recycle_bin: "ruleBin",
  search_index: "ruleIndex",
  thumbnail_cache: "ruleThumb",
  temp_files: "ruleTemp",
};

/**
 * Targets the scheduler can act on in the background. Kept in sync with
 * `core::scheduler::execute_action`; anything else is notify-only.
 */
/**
 * Rules whose `auto_execute` really does something in the background.
 * `folder` 也在内：它的动作是按年龄线备一批待确认，不是当场删。
 * `system_junk` 也在内：只清安全档，谨慎档永远留手动。
 */
export const AUTO_EXEC_RULE_TARGETS = ["recycle_bin", "thumbnail_cache", "folder", "system_junk"] as const;

/** Subscribe to rule-fired events. Returns the unlisten function. */
export function onRuleFired(
  handler: (event: RuleFiredEvent) => void,
): Promise<UnlistenFn> {
  return listen<RuleFiredEvent>(RULE_FIRED_EVENT, (ev) => handler(ev.payload));
}

// ---- Disk usage (treemap) ----

export interface DuDrive {
  root: string;
  label: string;
}

export interface DuChild {
  id: number;
  name: string;
  size: number;
  files: number;
  dirs: number;
  has_children: boolean;
}

export interface DuCrumb {
  id: number;
  name: string;
}

/** Why a walk ended. Only `none` means the picture is complete. */
export type DuStopReason = "none" | "cancelled" | "files" | "nodes" | "depth";

export interface DuLevel {
  id: number;
  name: string;
  path: string;
  size: number;
  files: number;
  dirs: number;
  /** Bytes and files directly in this folder; the map gives them their own block. */
  own_size: number;
  own_files: number;
  children: DuChild[];
  other_count: number;
  other_size: number;
  crumbs: DuCrumb[];
  /** True while the walk is still growing this tree. */
  scanning: boolean;
  stop_reason: DuStopReason;
}

export interface DuProgress {
  scanned: number;
  bytes: number;
  current: string;
  elapsed_ms: number;
}

export interface DuDone {
  root: string;
  total_bytes: number;
  files: number;
  dirs: number;
  denied: number;
  stop_reason: DuStopReason;
  elapsed_ms: number;
}

/** Backend snapshot of the current (or last) walk — used to re-attach on mount. */
export interface DuStatus {
  running: boolean;
  root: string;
  scanned: number;
  bytes: number;
  finished: boolean;
  stop_reason: DuStopReason;
  elapsed_ms: number;
  denied: number;
  dirs: number;
}

/** Drives that can be scanned. */
export function diskUsageDrives(): Promise<DuDrive[]> {
  return invoke<DuDrive[]>("disk_usage_drives");
}

/** Start a scan; resolves as soon as the walk is queued, not when it ends. */
export function diskUsageScan(root: string): Promise<void> {
  return invoke("disk_usage_scan", { root });
}

/** One directory level of the last scan, children capped at `top`. */
export function diskUsageLevel(id: number, top: number): Promise<DuLevel> {
  return invoke<DuLevel>("disk_usage_level", { id, top });
}

/** Ask the running scan to stop; whatever was walked so far is kept. */
export function diskUsageCancel(): Promise<void> {
  return invoke("disk_usage_cancel");
}

/** What the backend is doing now, so a remounted view can pick a scan back up. */
export function diskUsageStatus(): Promise<DuStatus> {
  return invoke<DuStatus>("disk_usage_status");
}

export function onDiskUsageProgress(
  handler: (event: DuProgress) => void,
): Promise<UnlistenFn> {
  return listen<DuProgress>("disk-usage:progress", (ev) => handler(ev.payload));
}

export function onDiskUsageDone(handler: (event: DuDone) => void): Promise<UnlistenFn> {
  return listen<DuDone>("disk-usage:done", (ev) => handler(ev.payload));
}

// ---- 更新通道 / Update channels ----

/** 客户端订阅线。发布侧仍按 alpha/beta/rc/stable 归档，预发布镜像到 test。 */
export type UpdateChannel = "test" | "stable";

/** UI 顺序：测试版在前。 */
export const UPDATE_CHANNELS: UpdateChannel[] = ["test", "stable"];

/** 当前这份二进制的版本与所属通道（后端 `app_build_info`）。 */
export interface BuildInfo {
  version: string;
  channel: UpdateChannel;
}

export interface UpdateInfo {
  /** 清单里的目标版本，例如 `1.0.8-Alpha9`。 */
  version: string;
  current_version: string;
  notes: string | null;
  /** ISO-8601；清单没写时为 null。 */
  date: string | null;
  channel: UpdateChannel;
}

export interface UpdateProgress {
  phase: "downloading" | "installing";
  downloaded: number;
  /** 服务端没给 Content-Length 时为 null。 */
  total: number | null;
}

/** 检查更新的心跳：connecting（还早）→ slow（超过 8 s）→ done（本轮收口）。 */
export interface UpdateCheckProgress {
  phase: "connecting" | "slow" | "done";
  elapsed_ms: number;
}

export function getBuildInfo(): Promise<BuildInfo> {
  return invoke<BuildInfo>("app_build_info");
}

/** 目标通道有更新的包则返回它，已是最新返回 null。 */
export function checkUpdate(channel: UpdateChannel): Promise<UpdateInfo | null> {
  return invoke<UpdateInfo | null>("update_check", { channel });
}

/**
 * 下载并安装。成功时安装器接管进程并重启，所以这条 Promise 正常返回只存在于
 * 失败或"已是最新"的情形。
 */
export function installUpdate(channel: UpdateChannel): Promise<void> {
  return invoke<void>("update_install", { channel });
}

export function onUpdateProgress(
  handler: (event: UpdateProgress) => void,
): Promise<UnlistenFn> {
  return listen<UpdateProgress>("update://progress", (ev) => handler(ev.payload));
}

/** 检查更新的阶段心跳：界面据此显示耗时，而不是只有一个转圈。 */
export function onUpdateCheckProgress(
  handler: (event: UpdateCheckProgress) => void,
): Promise<UnlistenFn> {
  return listen<UpdateCheckProgress>("update://check", (ev) => handler(ev.payload));
}

/** Utility: format bytes to human readable string. */
export function formatBytes(bytes: number): string {
  if (bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const i = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / Math.pow(1024, i);
  return `${value.toFixed(value >= 100 || i === 0 ? 0 : 1)} ${units[i]}`;
}
/* ------------------------------------------------------------------ 清理计划 */

export interface CleanupActions {
  temp_files: boolean;
  recycle_bin: boolean;
  thumbnail_cache: boolean;
  /** 压缩 WSL2 的 ext4.vhdx；有发行版在跑时整条跳过。 */
  wsl_compact: boolean;
  /** 系统占用的「安全」档（错误报告、传递优化缓存）；谨慎档永远要手动点。 */
  system_junk: boolean;
}

export interface CleanupActionOutcome {
  key:
    | "temp_files"
    | "recycle_bin"
    | "thumbnail_cache"
    | "wsl_compact"
    | "system_junk"
    | "folder"
    | string;
  bytes: number;
  ok: boolean;
  note: string;
  /** 有意没做（低于门槛、或有发行版在跑），不是失败。 */
  skipped?: boolean;
}

/** 计划里被点名的目录：只清其中「N 天以上没动过」的文件，目录本身保留。 */
export interface CleanupPlanTarget {
  path: string;
  /** 年龄门槛（天）；0 按 1 天算。 */
  older_days: number;
}

/** 这一轮没清到、换个条件就能清的项：两类出口不同，不能混成一个数字。 */
export interface JunkLeftover {
  /** 未提权而整项跳过：以管理员身份再跑一次就能清。 */
  skipped_admin: string[];
  /** 无人值守按下来没动：谨慎档，要有人看着、点名确认才清。 */
  withheld: string[];
}

export interface CleanupRun {
  at: number;
  dry_run: boolean;
  freed_bytes: number;
  outcomes: CleanupActionOutcome[];
  /** 整轮被门槛挡掉，一个文件都没删。 */
  gated?: boolean;
  reason?: string;
  /** 这一轮没清到的项。老记录里没有这个字段，按「都清到了」处理。 */
  leftover?: JunkLeftover;
  /**
   * 开跑前量到的固定动作可回收量（与门槛同源）。
   *
   * `forecast_ok` 为假时这个数是 0 且没有意义——那是「这一轮没做预演」，
   * 不是「预演是 0」。
   */
  forecast_bytes?: number;
  /** 预演里有几项量不准（读数只是下限）。 */
  forecast_blind?: number;
  /** 这一轮做没做预演：要有可测的固定动作、且没有目录目标（目录不在预演内）。 */
  forecast_ok?: boolean;
  /** 这一轮被排除规则放过了什么（按规则聚好，老记录里没有）。 */
  skips?: SkipHit[];
}

export interface CleanupPlan {
  id: string;
  name: string;
  /** `mon`..`sun`；空数组表示每天。 */
  days: string[];
  /** `HH:MM`，24 小时制。 */
  time: string;
  actions: CleanupActions;
  enabled: boolean;
  last_run: CleanupRun | null;
  last_key: number;
  /** 回收量门槛（字节）；0 = 不设门槛。 */
  min_bytes: number;
  /** 执行完成后发系统通知。 */
  notify: boolean;
  /**
   * 计划到点只测算、不删除。缺字段时后端按 `true` 兜底：宁可少删，
   * 也不能因为一份手工改过的配置就把临时目录清空。
   */
  dry_run: boolean;
  /** 用户点名的目录；空数组 = 只跑四个固定动作。带目录目标的计划不参与回收量门槛。 */
  targets?: CleanupPlanTarget[];
  /**
   * 真跑前的复核窗口（分钟）。带目录目标的计划到点时不直接删，先摊开「要删什么」，
   * 留这么久可以撤销；超时自动执行。0 = 关掉复核，到点就删。缺字段按 10 分钟。
   */
  review_minutes?: number;
  /**
   * 到点**实际会怎么动**：`off` / `dry` / `gated` / `live`，由后端一处判定。
   * 只读派生字段，不落盘；缺字段（老数据）时界面不显示这一行，不自己再算一遍。
   */
  runs_as?: "off" | "dry" | "gated" | "live";
  /**
   * 系统占用这一动作清到哪：`safe`（缺省，只清安全档）/ `safe_careful`。
   * 与规则上的同名字段一个口径；缺字段按安全档，老计划升级不会突然去删系统目录。
   */
  junk_scope?: string | null;
  /** 系统占用里点名不动的项（按 id）。 */
  junk_exclude?: string[];
}

/** 一条备好、等着被确认的目录清理。 */
export interface CleanupPendingBatch {
  id: string;
  plan_id: string;
  plan_name: string;
  /** 建立时刻（unix 秒）。 */
  at: number;
  /** 到这个时刻还没处理就自动执行（unix 秒）。 */
  due_at: number;
  /** 建立时的那一瞬（unix ms）；年龄切点由它算，确认得再晚阈值也不滑。 */
  staged_ms: number;
  targets: CleanupPlanTarget[];
  files: number;
  bytes: number;
}

/** 目录比较键：与后端的 `folder_key` 同一口径（大小写、斜杠、尾分隔符）。 */
export function folderKey(path: string): string {
  return path.trim().replace(/[\\/]+$/, "").replace(/\//g, "\\").toLowerCase();
}

/** 这条批次是不是规则命中备出来的（plan_id 形如 `rule:<id>`）。 */
export function isRuleBatch(batch: CleanupPendingBatch): boolean {
  return batch.plan_id.startsWith("rule:");
}

/** 等确认的批次，按建立时间正序。 */
export function cleanupPlanPending(): Promise<CleanupPendingBatch[]> {
  return invoke<CleanupPendingBatch[]>("cleanup_plan_pending");
}

/** 撤销一批：一个文件都不会删。 */
export function cleanupPlanPendingCancel(id: string): Promise<void> {
  return invoke<void>("cleanup_plan_pending_cancel", { id });
}

/** 立即执行一批，不必等窗口走完。 */
export function cleanupPlanPendingRun(id: string): Promise<CleanupRun> {
  return invoke<CleanupRun>("cleanup_plan_pending_run", { id });
}

export function cleanupPlanList(): Promise<CleanupPlan[]> {
  return invoke<CleanupPlan[]>("cleanup_plan_list");
}

export function cleanupPlanHistory(): Promise<CleanupRun[]> {
  return invoke<CleanupRun[]>("cleanup_plan_history");
}

export function cleanupPlanSave(plan: CleanupPlan): Promise<CleanupPlan> {
  return invoke<CleanupPlan>("cleanup_plan_save", { plan });
}

/** 一次保存改了什么，分「会改清理行为」与「只换说法」两组。口径只在 Rust 里。 */
export interface PlanChangeKeys {
  behavior: string[];
  cosmetic: string[];
}

export function cleanupPlanChangeKeys(
  before: CleanupPlan,
  after: CleanupPlan,
): Promise<PlanChangeKeys> {
  return invoke<PlanChangeKeys>("cleanup_plan_change_keys", { before, after });
}

export function cleanupPlanDelete(id: string): Promise<void> {
  return invoke<void>("cleanup_plan_delete", { id });
}

export function cleanupPlanSetEnabled(id: string, enabled: boolean): Promise<CleanupPlan> {
  return invoke<CleanupPlan>("cleanup_plan_set_enabled", { id, enabled });
}

/** 立即执行；`dryRun` 只统计不删除。 */
export function cleanupPlanRun(
  id: string,
  dryRun: boolean,
  scope?: string,
  exclude?: string[],
): Promise<CleanupRun> {
  return invoke<CleanupRun>("cleanup_plan_run", { id, dryRun, scope, exclude });
}

/**
 * 计划手动执行的预览：只有「勾了系统占用且范围含谨慎档」才会有值。
 *
 * 无人值守时谨慎项一律不动（调度线程只清安全档），所以在场按下「立即执行」
 * 才需要把会删的项点名一次。
 */
/** 一条排除规则在这一趟里挡下了什么。 */
export interface SkipHit {
  rule_id: string;
  /** `folder` / `ext` / `name`。 */
  kind: string;
  value: string;
  files: number;
  bytes: number;
  /** 前几条具体路径（后端最多给 3 条）。 */
  samples: string[];
}

/** 预演单里的一行：这一轮会动的一项。 */
export interface PreflightLine {
  /** `temp_files` / `recycle_bin` / `thumbnail_cache` / `wsl_compact` / `junk:<id>` / `folder:<path>`。 */
  key: string;
  bytes: number;
  /** 只有目录目标有确数。 */
  files: number | null;
  /** `ready` 会动 / `unknown` 量不准 / `held` 要管理员会跳过 / `review` 先等确认。 */
  state: "ready" | "unknown" | "held" | "review";
  note: string;
  /** 这一项最近 30 天一次都没成功过：单子上标出来，别让「会动」骗人。 */
  stuck: boolean;
  /** 这段窗口里这一项失败了几次。 */
  stuck_runs: number;
  /** 这一项被排除规则挡住的东西（只有目录目标会有）。 */
  skips: SkipHit[];
}

/**
 * 一条排除规则在窗口里实际放过了多少：规则自己不会说话，得从流水里捞。
 *
 * `verdict` 由后端按量线算好（`stale` / `active` / `idle`），界面不要自己再判一次——
 * 判漏一处就会出现「卡片说没事、流水里放掉几十 G」的矛盾。
 */
export interface SkipAuditRow {
  rule_id: string;
  /** `folder` / `ext` / `name`。 */
  kind: string;
  value: string;
  files: number;
  bytes: number;
  /** 窗口里命中过它的轮数。 */
  runs: number;
  /** 最后一次命中的时刻（unix 秒）；没命中为 0。 */
  last_at: number;
  verdict: "stale" | "active" | "idle";
  /** 窗口里捞到的几条具体路径（去重、最多 5 条）。 */
  samples: string[];
  /** 能说出「收窄成哪一条」时给一条具体建议；后端说不出来就是 null。 */
  narrow: SkipNarrow | null;
}

/**
 * 一条更窄的规则：`kind` / `value` 直接喂给 `cleanupSkipAdd` 就行。
 *
 * `why` 是理由键（`ext` 样例多数是同一个扩展名 / `parent` 样例都在同一个子目录），
 * 界面按语言包翻，别自己拼中文句子。
 */
export interface SkipNarrow {
  kind: string;
  value: string;
  why: string;
}

/**
 * 换规则之后的回执：新规则在接下来的轮次里放过了多少、这几轮一共清掉多少。
 *
 * `verdict` 由后端算（`pending` / `better` / `steady` / `worse`），界面不要自己再判一次；
 * 「有没有变好」的刻度在一条线上，判漏一处就会出现「卡片说变好、流水里放得更多」。
 */
export interface NarrowOutcome {
  trial_id: string;
  new_rule_id: string;
  old_kind: string;
  old_value: string;
  new_kind: string;
  new_value: string;
  old_files: number;
  old_bytes: number;
  new_files: number;
  new_bytes: number;
  /** 换过之后新规则实际命中过的轮数。 */
  runs: number;
  /** 这几轮执行一共回收了多少（整轮的数，不是单条规则的）。 */
  freed_bytes: number;
  verdict: "pending" | "better" | "steady" | "worse";
  /** 新规则是否还在：被删掉的试验不给回滚。 */
  active: boolean;
}

/**
 * 自动退回的回执：换窄之后连跑几轮都更糟的，后端已经自己退回去了。
 *
 * `why` 不在这里：退回的原因只有一种（连宽 N 轮），写在文案里，别让界面自己判；
 * `handover` 有值表示旧规则已经被同一条现行规则盖住，没有再重复添加。
 */
export interface NarrowReceipt {
  trial_id: string;
  /** 退回时刻（unix 秒）。 */
  at: number;
  old_kind: string;
  old_value: string;
  new_kind: string;
  new_value: string;
  old_bytes: number;
  new_bytes: number;
  runs: number;
  handover: string | null;
}

/**
 * 排除规则的整体结论：`stale` 是「放过这么多还没清过，该问一句」的条数。
 *
 * `limit_bytes` 也由后端给，界面别自己写一个 1 GB 出来。
 */
export interface SkipAudit {
  days: number;
  rows: SkipAuditRow[];
  files: number;
  bytes: number;
  stale: number;
  limit_bytes: number;
}

/**
 * 这一轮的账单：动手之前先核对。
 *
 * `verdict` 是后端算好的结论键（`run` / `gated` / `dry` / `blind`），界面不要
 * 自己按门槛再判一次——门槛只对固定动作生效，判漏一处就会把「会被挡」写成「能动」。
 */
export interface Preflight {
  plan_id: string;
  plan_name: string;
  at: number;
  dry_run: boolean;
  lines: PreflightLine[];
  total_bytes: number;
  gate_bytes: number;
  gated: boolean;
  verdict: "run" | "gated" | "dry" | "blind";
}

export function cleanupPlanPreflight(id: string): Promise<Preflight> {
  return invoke<Preflight>("cleanup_plan_preflight", { id });
}

export function cleanupPlanRunPreview(id: string): Promise<RunNowPreview | null> {
  return invoke<RunNowPreview | null>("cleanup_plan_run_preview", { id });
}

/** 单个动作在统计窗口里的成效。 */
export interface CleanupActionStat {
  key: string;
  freed_bytes: number;
  runs: number;
  failed: number;
}

/** 下一次触发：`in_minutes` 是距现在的分钟数，前端自己加当前时间格式化。 */
export interface CleanupNextRun {
  plan_id: string;
  name: string;
  in_minutes: number;
  hour: number;
  minute: number;
}

/** 清理成效：真实执行才计入回收量，试运行与门槛跳过分开计。 */
export interface CleanupStats {
  days: number;
  runs: number;
  dry_runs: number;
  gated: number;
  freed_bytes: number;
  by_action: CleanupActionStat[];
  last_at: number | null;
  last_freed: number;
  last_failed: number;
  next_run: CleanupNextRun | null;
  plans_enabled: number;
}

/** 清理成效读数，默认近 7 天。 */
export function cleanupPlanStats(days = 7): Promise<CleanupStats> {
  return invoke<CleanupStats>("cleanup_plan_stats", { days });
}

/** 一条清理流水：计划到点跑的、工具页手动点的，都记在这本账上。 */
export interface CleanupLogEntry {
  /** 整轮的占位标记：`running` / `interrupted`；动作行没有这个字段。 */
  run_state?: string;
  at: number;
  /** 原始来源值，只用来筛选；界面上该显示什么看 `source_key`。 */
  source: string;
  /**
   * 来源的闭集键：`plan` / `topup` / `rule` / `manual` / `unknown`。
   * 由后端 `core::entry_word::Source` 定，认不出的来源是 `unknown`，不是 `manual`。
   */
  source_key?: string;
  /** 状态的闭集键：`done` / `dry` / `skipped` / `failed`，优先级由后端定。 */
  state_key?: string;
  plan_id: string;
  plan_name: string;
  /** `temp_files` / `recycle_bin` / `thumbnail_cache` / `wsl_compact`。 */
  key: string;
  bytes: number;
  ok: boolean;
  skipped: boolean;
  dry_run: boolean;
  note: string;
  /** 那一轮开跑前量到的固定动作可回收量；`forecast_ok` 为假表示没预演。 */
  forecast_bytes?: number;
  forecast_blind?: number;
  forecast_ok?: boolean;
}

/**
 * 一轮的对账：预演 vs 实收。
 *
 * 只收做过预演的轮次（到点那些）。`verdict` 由后端定：`gated` / `dry` 先判，
 * 剩下才算差额——被门槛挡的那一轮本来就打算不动，短了不是异常。
 */
export interface RoundReconcile {
  at: number;
  plan_id: string;
  plan_name: string;
  source_key?: string;
  forecast_bytes: number;
  forecast_blind: number;
  freed_bytes: number;
  gated: boolean;
  dry_run: boolean;
  verdict: "even" | "short" | "over" | "gated" | "dry";
  /** 预演 − 实收（正数 = 短了）。 */
  delta: number;
  skipped: string[];
  failed: string[];
  /** 短了、实收 0、账上又没有跳过/失败的项：这一轮要人看。 */
  ask: boolean;
}

/** 一整份对账：能并排比的轮次 + 对不上的轮次数。 */
export interface ReconcileDeck {
  rounds: RoundReconcile[];
  /**
   * 同一个窗口里没有预演的轮次数（手动、规则、含目录的待确认轮、老记录）。
   *
   * 不摆出来会造成错觉：卡片上几轮全绿，人会以为这段时间都在对账。
   */
  uncovered: number;
}

export function cleanupLogReconcile(days = 30): Promise<ReconcileDeck> {
  return invoke<ReconcileDeck>("cleanup_log_reconcile", { days });
}

/** 一项「删不掉」：同一动作或同一目录在窗口里失败了几次。 */
export interface FailureRow {
  /** 动作键，或 `folder:<路径>`。 */
  key: string;
  count: number;
  /** 最近一次失败的时刻（unix 秒）。 */
  last_at: number;
  /** 最近一次失败的原因，一句话。 */
  note: string;
  source_key: string;
  /** 窗口内这一项最近一次成功的时刻；0 = 窗口里从来没成功过。 */
  last_ok_at: number;
  /** 最近一次失败的病根：`locked` 被占用 / `denied` 没权限 / `missing` 路径没了 / `other`。 */
  cause: string;
}

/** 最近这些天最常删不掉的那几项。 */
export interface FailureTally {
  /** 按次数从多到少，后端最多给 8 条。 */
  rows: FailureRow[];
  /** 窗口内失败总次数。 */
  total: number;
  /** 失败过的不同项数（`rows` 是截断过的）。 */
  items: number;
}

export function cleanupLogFailures(days = 30): Promise<FailureTally> {
  return invoke<FailureTally>("cleanup_log_failures", { days });
}

/** 一个占着目标的进程（Restart Manager 登记）。 */
export interface Holder {
  pid: number;
  name: string;
  /** 系统关键进程、Dockio 自己都不能就地结束。 */
  may_end: boolean;
}

/** 现在谁占着这一项。空数组有两种含义：没人占着，或这一项没有可查的路径。 */
export function cleanupLogFailureHolders(key: string): Promise<Holder[]> {
  return invoke<Holder[]>("cleanup_log_failure_holders", { key });
}

/** 只重做台账里的这一项：不动计划、不改配置，结果作为一次正常记录落账。 */
export interface RetryOutcome {
  key: string;
  freed_bytes: number;
  ok: boolean;
  note: string;
}

export function cleanupPlanRetryKey(key: string): Promise<RetryOutcome> {
  return invoke<RetryOutcome>("cleanup_plan_retry_key", { key });
}

/** 一条排除规则：`folder` 整目录不碰 / `ext` 这类扩展名不动 / `name` 名字含这段的不动。 */
export interface SkipRule {
  id: string;
  kind: string;
  value: string;
  note: string;
  at: number;
}

/** 把一条规则换成更窄的一条：加新的、删旧的、记一笔账，后端一次做完。 */
export function cleanupSkipNarrow(ruleId: string, kind: string, value: string) {
  return invoke<NarrowOutcome>("cleanup_skip_narrow", { ruleId, kind, value });
}

/** 换规则之后的回执：新规则接下去放过了多少。 */
export function cleanupSkipNarrowState() {
  return invoke<NarrowOutcome[]>("cleanup_skip_narrow_state");
}

/** 换窄之后反而更糟时的回滚：撤新规则、把旧规则加回来。 */
export function cleanupSkipNarrowRollback(trialId: string) {
  return invoke<boolean>("cleanup_skip_narrow_rollback", { trialId });
}

/** 自动退回的回执：新的在前。 */
export function cleanupSkipNarrowReceipts() {
  return invoke<NarrowReceipt[]>("cleanup_skip_narrow_receipts");
}

/** 立刻核对一次「有没有该退回去的」：不必等到下一个到点。 */
export function cleanupSkipNarrowSweep() {
  return invoke<NarrowReceipt[]>("cleanup_skip_narrow_sweep");
}

/** 每条排除规则最近实际放过了多少；`days` 缺省 7 天。 */
export function cleanupSkipAudit(days?: number) {
  return invoke<SkipAudit>("cleanup_skip_audit", { days });
}

export function cleanupSkipList(): Promise<SkipRule[]> {
  return invoke<SkipRule[]>("cleanup_skip_list");
}

export function cleanupSkipAdd(kind: string, value: string, note = ""): Promise<SkipRule> {
  return invoke<SkipRule>("cleanup_skip_add", { kind, value, note });
}

export function cleanupSkipRemove(id: string): Promise<boolean> {
  return invoke<boolean>("cleanup_skip_remove", { id });
}

/** 台账里的目录项转成排除规则（固定动作没有「这一块」的边界，会报错）。 */
export function cleanupSkipFromKey(key: string): Promise<SkipRule> {
  return invoke<SkipRule>("cleanup_skip_from_key", { key });
}

/** 先结束占着这一项的进程再重试：「结束了谁」与结果在同一条流水里。 */
export interface ReleaseOutcome {
  key: string;
  freed_bytes: number;
  ok: boolean;
  note: string;
  ended: string[];
  /** 请求发出去了、预算内没退的：既不是「结束了」，也不是「没动」。 */
  stuck: string[];
  left: string[];
}

/**
 * 「结束占用并再试一次」之前先摊开：会结束谁、谁结束不掉、哪些要人点头。
 *
 * 只读，不动手。`risky` 非空时界面要先问一句——那里面是浏览器、编辑器、Office，
 * 结束它们可能丢掉用户没保存的东西。
 */
export interface ManualReleasePlan {
  key: string;
  path: string;
  endable: string[];
  kept: string[];
  risky: string[];
}

export function cleanupPlanManualReleasePlan(key: string): Promise<ManualReleasePlan> {
  return invoke<ManualReleasePlan>("cleanup_plan_manual_release_plan", { key });
}

/**
 * 人看清单上的「结束占用并再试一次」。
 *
 * 与 `cleanupPlanReleaseAndRetry` 同一件事，区别在次数账：真结束掉占用者才算换了
 * 办法，失败史作废、重新给两次机会；一个没结束掉就还是老办法，次数照加。
 */
export function cleanupPlanManualRelease(key: string): Promise<ReleaseOutcome> {
  return invoke<ReleaseOutcome>("cleanup_plan_manual_release", { key });
}

export function cleanupPlanReleaseAndRetry(key: string): Promise<ReleaseOutcome> {
  return invoke<ReleaseOutcome>("cleanup_plan_release_and_retry", { key });
}

/** 以管理员身份重试这一项；UAC 被否时 `elevated` 为 false，本进程不动。 */
export function cleanupPlanRetryKeyAdmin(key: string): Promise<ElevationResult> {
  return invoke<ElevationResult>("cleanup_plan_retry_key_admin", { key });
}

/** 台账汇总：只算真实删除，试运行与跳过单列。 */
export interface CleanupLogSummary {
  days: number;
  bytes: number;
  entries: number;
  dry: number;
  skipped: number;
  failed: number;
  /** 四档互斥且合计等于 `bytes`。 */
  plan_bytes: number;
  rule_bytes: number;
  manual_bytes: number;
  unknown_bytes: number;
  plan_entries: number;
  rule_entries: number;
  manual_entries: number;
  unknown_entries: number;
  /** 开始过、但没等到收尾的轮次（进程被结束、断电）。不算失败也不算跳过。 */
  interrupted_runs: number;
  /** 其中续跑（补做断掉那轮的余量）的条数与字节，已含在 `plan_*` 里。 */
  topup_entries: number;
  topup_bytes: number;
}

/** 台账流水，按时间倒序；`source`/`key` 传 undefined 表示不筛。 */
export function cleanupLogList(
  days = 30,
  source?: string,
  key?: string,
): Promise<CleanupLogEntry[]> {
  return invoke<CleanupLogEntry[]>("cleanup_log_list", { days, source, key });
}

export function cleanupLogSummary(days = 30): Promise<CleanupLogSummary> {
  return invoke<CleanupLogSummary>("cleanup_log_summary", { days });
}

/**
 * 清理页各项「上次清理」：按项取最近一次真删过的记录。
 *
 * 清理页的回执只活在本进程里，重启就没了；这本账落在磁盘上，重启之后
 * 页面上仍要说得出「回收站上次是什么时候清的、腾了多少」。
 */
export interface CleanupLastClear {
  /** `recycle_bin` / `thumbnail_cache` / `temp_files`。 */
  key: string;
  /** Unix 秒。 */
  at: number;
  bytes: number;
  /** 做成没做成；失败的那次也要报，那正是用户最该知道的一次。 */
  ok: boolean;
  /** `manual` / `plan` / `rule`。 */
  source: string;
}

/** 没清过的项不出现在结果里——由界面写「从未清理」，不在这里造假 0。 */
export function cleanupLogLastClears(): Promise<CleanupLastClear[]> {
  return invoke<CleanupLastClear[]>("cleanup_log_last_clears");
}

/** 每条规则最近一次真动手的结果。规则页用它回答「这条规则到底跑过没有」。 */
export interface RuleReceipt {
  rule_id: string;
  /** Unix 秒。 */
  at: number;
  key: string;
  bytes: number;
  ok: boolean;
  /** 被按下的谨慎项条数：>0 说明还有东西要用户自己到系统占用页清。 */
  withheld: number;
  note: string;
}

export function cleanupLogRuleReceipts(): Promise<RuleReceipt[]> {
  return invoke<RuleReceipt[]>("cleanup_log_rule_receipts");
}

/**
 * 一条规则被处置之后，后台到底看没看它。和 `RuleFireState` 的分工是：
 * 那个说「此刻会怎样」，这个说「刚刚那一下生效了没有」——处置完两小时
 * 没人评估，跟「评估了但没越线」在数据上必须分得开，否则用户只能干等。
 */
/**
 * 一行里的一句话：键 + 原始参数，外加它在回执刻度上属于哪一档。
 * 顺序与去重由后端定（`core::receipt_trail`），界面只按 `·` 摆成一行。
 */
export interface ReceiptStep {
  key: string;
  params?: Record<string, number>;
  tone?: string;
}

/**
 * 一句话：键 + 原始参数。参数名决定格式化方式（`at`/`when` 时刻、`size`/`now`/
 * `threshold`/`used`/`gap`/`held` 字节、`wait` 秒、`age` 天），翻译见 `lib/say`。
 */
export interface Say {
  key: string;
  params?: Record<string, number>;
}

export interface RuleWatch {
  rule_id: string;
  /** 处置时刻（Unix 秒；0 = 没处置过）。 */
  since: number;
  /** `tune`（按建议改门槛）/ `save`（手动改）/ `enable`（刚启用）。 */
  action: string;
  /** `fired_ok` / `fired_fail` / `waiting` / `blind` / `pending` / `expired`，空 = 不显示。 */
  outcome: string;
  /** 处置后第一次真动手的时刻（0 = 还没动过）。 */
  at: number;
  /** 真删掉的字节数（只统计真动手的那次）。 */
  freed_bytes: number;
  /** 处置后最近一次评估的时刻（0 = 还没被评估过）。 */
  eval_at: number;
  /** 那次评估判的档位与读数。 */
  verdict: string;
  metric: number;
  threshold: number;
  /** 这一行能给哪些出口，后端判断。 */
  actions: string[];
  /** 回执语气：`ok` / `wait` / `warn` / `bad` / `mute`，三页共用一档，颜色见 `lib/receiptTone`。 */
  tone?: string;
  /** 这一行要说的话，后端选句、界面只翻译（`lib/say`）。 */
  say?: Say | null;
}

export function ruleWatches(): Promise<RuleWatch[]> {
  return invoke<RuleWatch[]>("rule_watches");
}

/**
 * 一条规则此刻「到点到底会不会动」。结论由后端一处判定，界面只负责说人话——
 * 门槛、平静期、批次闸、量不量得到，这些事各算一遍必然各说一套。
 */
export interface RuleFireState {
  id: string;
  /** off / blind / under / cooling / waiting / notify / live */
  fires_as: "off" | "blind" | "under" | "cooling" | "waiting" | "notify" | "live";
  /** 这一轮量到的占用；-1 = 量不到。 */
  metric: number;
  threshold: number | null;
  /** 量不到的原因键：no_path / guarded / missing / unreadable。 */
  why: string;
  /** 平静期还剩多少秒；不在平静期里就是 0。 */
  cooling_secs: number;
  /** 上次真的触发过的时刻（unix 秒）；进程内记忆，重启后重新计。 */
  last_fire_at: number | null;
  /** 越线记录从什么时候开始（unix 秒）；从没盯着看过是 null。 */
  trail_since: number | null;
  /** 近 30 天被观察到的越线次数。 */
  crossings_30d: number;
  /** 记录是否真的覆盖满 30 天。为假时不能说「近 30 天」，只能说「自 X 起」。 */
  covered_30d: boolean;
  /** 这一条要说的话，后端选句、界面只翻译。 */
  say?: Say | null;
}

export function ruleFireStates(): Promise<RuleFireState[]> {
  return invoke<RuleFireState[]>("rule_fire_states");
}

/** 一个目录这一段时间被清了几次、回收多少、最后一次是什么时候。 */
export interface CleanupFolderHistory {
  path: string;
  days: number;
  runs: number;
  files: number;
  bytes: number;
  /** 最后一次真删成功的时刻（unix 秒）；0 表示这段时间没清过。 */
  last_at: number;
}

export function cleanupFolderHistory(
  path: string,
  days = 90,
): Promise<CleanupFolderHistory> {
  return invoke<CleanupFolderHistory>("cleanup_log_folder_history", { path, days });
}

/** 台账里清过的每个目录各一行，回收多的在前。 */
export function cleanupFolderRollup(days = 90): Promise<CleanupFolderHistory[]> {
  return invoke<CleanupFolderHistory[]>("cleanup_log_folder_rollup", { days });
}

/** 体检结论：`ok` 在干活 / `thin` 删得太少 / `silent` 跑了但没删到 / `unused` 配了没跑过。 */
export type FolderVerdict =
  | "ok"
  | "thin"
  | "silent"
  | "unused"
  | "pending"
  /** 盯着它的计划开了头却每回都没跑完：它跑过，只是没跑到底。 */
  | "broken";

/** 一个配过的目录的体检结果；有一条记录都没有的目录也会出现。 */
export interface CleanupFolderCheckup {
  path: string;
  days: number;
  /** `rule` / `plan`，同一个目录可能两处都在配。 */
  sources: string[];
  attempts: number;
  runs: number;
  bytes: number;
  skipped: number;
  failed: number;
  dry: number;
  last_at: number;
  verdict: FolderVerdict;
  /** 命中这处目录的规则 id（后端按目录键算好，界面不用自己比字符串）。 */
  rule_ids?: string[];
  /** 命中这处目录的计划目标路径（原样）。 */
  plan_paths?: string[];
  /** 盯这处目录、最近连着两轮跑到一半被中断的计划（空 = 没有）。 */
  broken_plans?: BrokenPlan[];
  /** 规则和计划都启用着盯这处目录：谁先到点谁备批，另一处会被挡下来。 */
  conflict?: boolean;
  /** 处置过的时刻（0 = 没处置过）；`verdict = pending` 时用它说「从哪天起在等」。 */
  since?: number;
  /** 处置动作：`enable` / `auto` / `tune` / `handoff`。 */
  watch?: string;
  /** 处置回执：`waiting` / `fired_ok` / `fired_fail` / `expired`，空 = 不显示。 */
  outcome?: ReceiptOutcome;
  /** 处置后第一次动手的时刻（0 = 还没动过）。 */
  first_after?: number;
  /** 那一次真删到的字节数（没删到就是 0）。 */
  first_bytes?: number;
  /** 盯着这处目录的配置与它们各自的处置回执（规则在前、计划在后）。 */
  docks?: CleanupDock[];
  /** 与固定目标同一刻度的严重度（1 正常 → 5 没开）。 */
  severity?: number;
  /** 这一处要不要动手（只提醒/待观察不算）。 */
  todo?: boolean;
  /** 回执语气：`ok` / `wait` / `warn` / `bad` / `mute`，三页共用一档，颜色见 `lib/receiptTone`。 */
  tone?: string;
  /** 回执那句话，后端选句、界面只翻译。 */
  receipt_say?: Say | null;
  /** 这一行要说的话，与固定目标行同形状（目录没有门槛，只有回执一段）。 */
  trail?: ReceiptStep[];
  /**
   * 「为什么是这个结论」：键 + 原始参数，后端选句（`core::why`）、界面只翻译。
   *
   * 这句话曾在渲染层拼两份、参数口径还不一样（没门槛一处说「—」、一处说「0 B」）。
   * 参数缺席就是不显示数——界面渲染成「—」，绝不拿 0 冒充「没配」。
   */
  why?: Say;
}

/**
 * 一条挂在某处下面的配置回执（归口下沉）。
 *
 * `owner` 是归属：`folder:<目录键>` / `target:<目标>`，与行身份同口径；目录键由后端
 * 归一（8.3 短名与长名要落到同一行），界面只拿它当字符串传回去。
 */
export interface CleanupDock {
  kind: UnionKind;
  id: string;
  label: string;
  owner: string;
  /** 这一类处置回执：`waiting` / `fired_ok` / `fired_fail` / `expired` / `blind` / `pending`。 */
  outcome: ReceiptOutcome;
  actions: string[];
  enabled: boolean;
  snoozed: boolean;
  snooze_until: number;
  /** 这条回执该不该先看（0 不用看 → 4 承诺动手却失败）。 */
  severity?: number;
  /** 回执语气：`ok` / `wait` / `warn` / `bad` / `mute`，三页共用一档，颜色见 `lib/receiptTone`。 */
  tone?: string;
}

/** 「目录归口」的结果：这处目录只留一种配置，另一种被收走。 */
export interface FolderHandoff {
  /** 被停用的规则条数（keep = "plan"）。 */
  rules_disabled: number;
  /** 被摘掉的计划目标处数（keep = "rule"）。 */
  plans_tuned: number;
}

/** 归口：keep = "rule" 把目录从计划里摘掉，keep = "plan" 停掉盯它的规则。 */
export function cleanupFolderHandoff(
  path: string,
  keep: "rule" | "plan",
): Promise<FolderHandoff> {
  return invoke<FolderHandoff>("cleanup_folder_handoff", { path, keep });
}

/** 目录体检：规则与计划里配过的目录各一行，有问题的排在前面。 */
export function cleanupFolderCheckup(days = 90): Promise<CleanupFolderCheckup[]> {
  return invoke<CleanupFolderCheckup[]>("cleanup_log_folder_checkup", { days });
}

/**
 * 固定目标的体检结论。比目录多一档 `notify_only`：临时文件与搜索索引在后台
 * 根本不动手，没有记录是必然的，不能报成「配了没跑」。
 */
/** 处置回执：等待 / 已生效 / 跑过没删到 / 到期没动手。 */
export type ReceiptOutcome =
  | ""
  | "waiting"
  | "fired_ok"
  | "fired_fail"
  /** 开了头没跑完（动手期间被结束、断电）：不是失败，也不是还在等。 */
  | "fired_broken"
  | "expired"
  // 这两个来自规则侧：同一次处置，规则页 2 小时就敢说「没人看它」「量不到」，
  // 体检行不能只报「还在等」。
  | "blind"
  | "pending";

/**
 * `gated`：跑过，但每一回都被回收量门槛挡下；`watching`：规则一直在看，
 * 只是读数还没到门槛。两档都不是「没在干活」，别让用户照着「没删到东西」去查。
 */
export type TargetVerdict =
  | FolderVerdict
  | "notify_only"
  | "unreachable"
  | "gated"
  | "watching"
  | "blind";

/** 回收站 / 缩略图缓存 / 临时文件 / 搜索索引各一行；只出有规则盯着的那几个。 */
export interface CleanupTargetCheckup {
  /** `recycle_bin` / `thumbnail_cache` / `temp_files` / `search_index`。 */
  target: string;
  days: number;
  /** 盯着它的规则数（含停用）与其中启用数。 */
  rules: number;
  enabled: number;
  /** 后台会不会真的动手；false = 只提醒。 */
  auto_exec: boolean;
  /** 这个目标**有没有**自动动作可用，与规则怎么配无关（临时文件、搜索索引没有）。 */
  supports_auto: boolean;
  /** 能不能手动清一次（有对应命令）。搜索索引要重建，没有。 */
  can_run_now: boolean;
  attempts: number;
  runs: number;
  bytes: number;
  skipped: number;
  /** 其中被回收量门槛挡掉的条数（`skipped` 的子集）。 */
  gated: number;
  failed: number;
  dry: number;
  last_at: number;
  verdict: TargetVerdict;
  rule_ids?: string[];
  /**
   * 这一行该给哪些处置按钮，按该点的顺序。判断在后端做，界面只负责翻译与派发：
   * `enable` 全部启用 / `auto` 改成自动执行 / `run_now` 现在清一次 / `go_log` 看流水。
   */
  actions: TargetAction[];
  /** 处置过的时刻（0 = 没处置过）；`verdict = pending` 时用它说「从哪天起在等」。 */
  since?: number;
  /** 处置动作：`enable` / `auto`。 */
  watch?: string;
  /** 处置回执：`waiting` / `fired_ok` / `fired_fail` / `expired`，空 = 不显示。 */
  outcome?: ReceiptOutcome;
  /** 处置后第一次动手的时刻（0 = 还没动过）。 */
  first_after?: number;
  /** 那一次真删到的字节数（没删到就是 0）。 */
  first_bytes?: number;
  /**
   * 回执之后还能做什么，按该点的顺序。后端一张表（`core::receipt_exit`）判，界面只派发：
   * `run_now` 现在跑一次 / `tune` 把门槛压到占用之下 / `go_log` 看流水 / `off` 关掉这条配置。
   */
  receipt_actions?: ReceiptAction[];
  /** 此刻占用里自动轮真正会清的那一份；-1 = 量不到。门槛拿它判。 */
  used_bytes?: number;
  /**
   * 其中自动轮**不会**清的那部分（系统占用的谨慎档）；0 = 没有分档。
   *
   * `used_bytes` 回答「这一轮会清多少」，`used_bytes + held_bytes` 回答「占多少」。
   * 只报前者，用户会把「有 460 MB 却只自动清 13 MB」看成规则偷懒。
   */
  held_bytes?: number;
  /** 上一次真清掉谨慎档的时刻（0 = 从没手动清过）。出口给了就得认账。 */
  held_cleared_at?: number;
  /** 那一次清掉的谨慎档字节数。 */
  held_cleared_bytes?: number;
  /** 那一次清掉的谨慎档项数。 */
  held_cleared_items?: number;
  /** 该目标现有门槛（多条取最小）。 */
  threshold?: number;
  /** 按本机实际水位算出的建议门槛（0 = 没有建议）。 */
  suggested_bytes?: number;
  /** 盯着这个目标的启用规则里，后台已经有评估证据的条数。 */
  eval_seen?: number;
  /** 其中最近一次判为「量不到占用」的条数。 */
  eval_blind?: number;
  /** 最近一次评估的时刻（0 = 还没轮到评估）。 */
  eval_last?: number;
  /** 盯着这个目标的配置与它们各自的处置回执（规则在前、计划在后）。 */
  docks?: CleanupDock[];
  /** 「这一轮会清多少 / 占到多少 / 差多少才越线」压成的一句结论。 */
  say?: ThresholdSay;
  /** 与目录同一刻度的严重度（1 正常 → 5 没开）。 */
  severity?: number;
  /** 这一处要不要动手（只提醒/待观察不算）。 */
  todo?: boolean;
  /** 回执语气：`ok` / `wait` / `warn` / `bad` / `mute`，三页共用一档，颜色见 `lib/receiptTone`。 */
  tone?: string;
  /** 回执那句话，后端选句、界面只翻译（`say` 已是门槛结论，故另起名）。 */
  receipt_say?: Say | null;
  /** 这一行按顺序要说的几句话：门槛结论 → 谨慎档 → 回执，同事实只说一次。 */
  trail?: ReceiptStep[];
  /** 「为什么是这个结论」，与目录行同一处定稿（`core::why`）。 */
  why?: Say;
}

/**
 * 门槛结论：`over` 越线 / `under` 差着门槛 / `empty` 手里没东西 /
 * `no_threshold` 没配门槛 / `unknown` 量不到。
 */
export interface ThresholdSay {
  state: "over" | "under" | "empty" | "no_threshold" | "unknown";
  /** 自动轮这一轮真会清的那份；-1 = 量不到。 */
  used: number;
  /** 其中自动轮不碰的谨慎档。 */
  held: number;
  /** 现有门槛；0 = 没配。 */
  threshold: number;
  /** 还差多少才越线（`over` 时是越出多少）。 */
  gap: number;
}

export type ReceiptAction = "run_now" | "tune" | "off" | "go_log";

export type TargetAction =
  | "enable"
  | "auto"
  | "run_now"
  | "tune"
  | "edit"
  | "go_log"
  | "off";

export function cleanupTargetCheckup(days = 90): Promise<CleanupTargetCheckup[]> {
  return invoke<CleanupTargetCheckup[]>("cleanup_target_checkup", { days });
}

/**
 * 把一个固定目标下所有停用的规则一次打开，返回真变了的条数。
 * 体检表里一个目标往往是一组规则，让用户去规则页一条条点没必要。
 */
export function cleanupTargetEnable(target: string): Promise<number> {
  return invoke<number>("cleanup_target_enable", { target });
}

/**
 * 改一个固定目标下所有规则的动作（`auto_execute` / `notify_only`）。
 * 目标本身没有后台动作时后端会拒——存成自动执行只会留一条永远不动的配置。
 */
export function cleanupTargetActionSet(
  target: string,
  action: "auto_execute" | "notify_only",
): Promise<number> {
  return invoke<number>("cleanup_target_action_set", { target, action });
}

/**
 * 回执「跑过没删到」的出口：把门槛压到当前占用之下。返回 null 是**结论**——
 * 占用本来就是空的，或门槛早就在占用之下，问题不在门槛，别报成失败。
 */
export interface ThresholdRelaxResult {
  rules: number;
  used: number;
  from: number;
  to: number;
}

export function cleanupTargetThresholdRelax(
  target: string,
): Promise<ThresholdRelaxResult | null> {
  return invoke<ThresholdRelaxResult | null>("cleanup_target_threshold_relax", { target });
}

/**
 * 采纳「建议门槛」：按这台机器当前水位（占用 + 20%）把门槛定下来。
 * 返回 null 是结论——这点量本来就不值得清，或门槛早就在占用之下。
 */
export function cleanupTargetThresholdApply(
  target: string,
): Promise<ThresholdRelaxResult | null> {
  return invoke<ThresholdRelaxResult | null>("cleanup_target_threshold_apply", { target });
}

/**
 * 后台心跳：调度线程还活着吗。
 *
 * `running` 在跑 · `starting` 刚起动还没跑完第一轮 · `stopped` 后台早停了 ·
 * `unknown` 从来没留下过心跳（刚装，或还没升级到有这一块的版本）。
 */
/** 系统侧的一项占地。`report` 档只报不删（休眠文件、页面文件）。 */
export interface JunkRow {
  id: string;
  path: string;
  bytes: number;
  files: number;
  /** `safe` 删了不影响功能 · `careful` 系统会重建或失去一点便利 · `report` 只报。 */
  risk: "safe" | "careful" | "report";
  needs_admin: boolean;
  deletable: boolean;
  /** 路径到底在不在。`false` + `error` 为空 = 本机真没有。 */
  present: boolean;
  /** 读不了的子目录数：有缺口，读数是下限。 */
  denied: number;
  truncated: boolean;
  error: string | null;
}

export interface JunkScan {
  rows: JunkRow[];
  /** 可代删项目的合计；只报的不算进来。 */
  cleanable: number;
  report_only: number;
  elevated: boolean;
}

export interface JunkPurgeOutcome {
  id: string;
  bytes: number;
  removed: number;
  failed: number;
  /** 这一项里被排除规则挡下的条目数与字节数。 */
  skipped_rule: number;
  skipped_rule_bytes: number;
}

/** 系统占用的清理回执。与 `PurgeReport`（大文件）同名不同事，所以叫 Junk*。 */
export interface JunkPurgeReport {
  outcomes: JunkPurgeOutcome[];
  freed: number;
  removed: number;
  failed: number;
  /** 没提权而整项跳过的 id：前提不满足，不是删不掉。 */
  skipped_admin: string[];
  /** 被排除规则挡下的总量（本来会删、规则说别动）。 */
  skipped_rule: number;
  skipped_rule_bytes: number;
  scan: JunkScan;
}

/** 只读扫描系统侧占用。 */
export function systemJunkScan(): Promise<JunkScan> {
  return invoke<JunkScan>("system_junk_scan");
}

/** 清单里的一项（不含读数），给「清理范围 / 排除项」编辑器画选项用。 */
export interface JunkItem {
  id: string;
  /** safe | careful | report */
  risk: string;
  needs_admin: boolean;
  deletable: boolean;
}

/** 清单不扫盘，只报 id 与档位；名字与后果的措辞由界面负责。 */
export function systemJunkItems(): Promise<JunkItem[]> {
  return invoke<JunkItem[]>("system_junk_items");
}

/** 按 id 清理。**不可逆**，不进回收站；只收 id，不收路径。 */
export function systemJunkDelete(ids: string[]): Promise<JunkPurgeReport> {
  return invoke<JunkPurgeReport>("system_junk_delete", { ids });
}

/** 「一次清掉谨慎项」要删的那一批，以及往下要付的前提。 */
export interface CarefulBatch {
  /** 会被删的谨慎项（本机真实存在、体积不为 0）。 */
  ids: string[];
  /** 这一批合计能腾出来多少字节。 */
  bytes: number;
  /** 需管理员才删得掉的项：未提权时点了也是白点，界面得先说。 */
  needs_admin: string[];
  /** 本机没有这一项，不进待删清单。 */
  absent: string[];
  /** 这一份进程是不是管理员。全都要管理员时点「删除」只会跳过，得改走提权。 */
  elevated: boolean;
  /** 谨慎档里被这份范围的排除项挡掉的项：和「本机没有」是两回事。 */
  excluded: string[];
}

/** 只读：算出「一次清掉谨慎项」会删哪些、能腾多少。不传 target 就是系统占用。 */
export function cleanupCarefulBatch(target: string, planId?: string): Promise<CarefulBatch> {
  return invoke<CarefulBatch>("cleanup_careful_batch", { target, planId: planId ?? null });
}

/**
 * 以管理员清掉这一批谨慎项：UAC 一次，提权后的进程带着 `--careful-batch` 起来删。
 * 提权真起来了，这个窗口会退出（返回 elevated: true）。
 */
export function cleanupCarefulBatchAdmin(): Promise<ElevationResult> {
  return invoke<ElevationResult>("cleanup_careful_batch_admin");
}

export interface SchedulerHealth {  state: "running" | "starting" | "stopped" | "unknown";
  /** 本次进程里调度线程起来的时刻。 */
  started: number;
  /** 最近一次跑完采集的时刻（跨进程保留 = 上次后台活动）。 */
  last_pass: number;
  /** 累计跑完多少轮。 */
  passes: number;
  interval_secs: number;
  /** 停摆多少秒；在跑时为 0。 */
  down_secs: number;
}

export function cleanupSchedulerHealth(): Promise<SchedulerHealth> {
  return invoke<SchedulerHealth>("cleanup_scheduler_health");
}

/**
 * 回执「这一下没生效」的出口：停用这个目标下所有规则并撤掉守候。
 * 只停用不撤守候，那行会继续挂着旧回执，而配置已经关掉了。
 */
export function cleanupTargetRulesOff(target: string): Promise<number> {
  return invoke<number>("cleanup_target_rules_off", { target });
}

/** 回执「现在跑一次」的结果。 */
export interface RunNowResult {
  freed: number;
  removed: number;
  /** 被占用删不掉的项数。 */
  locked: number;
  note: string;
}

/**
 * 「现在清一次」的预览：只有系统占用会返回，别的目标是一个动作对一个目录。
 *
 * `cautious` 非空说明这一档里有谨慎项（CBS 日志、Windows.old、预读取）——
 * 这些删了不可逆，界面要先摆清单再让人点头。
 */
export interface RunNowPreview {
  target: string;
  /** `safe` / `safe_careful`。 */
  scope: string;
  excluded: string[];
  ids: string[];
  cautious: string[];
  bytes: number;
  /** 需管理员而当前没提权、读不出来的项数。 */
  unknown: number;
  /** 未提权时会被整项跳过的条数。 */
  needs_admin: number;
}

export function cleanupTargetRunPreview(target: string): Promise<RunNowPreview | null> {
  return invoke<RunNowPreview | null>("cleanup_target_run_preview", { target });
}

/**
 * 不等调度周期，当场真清一次并记账；回执会立刻结案。
 *
 * `scope` / `exclude` 传预览里看过的范围：后端验一遍「不比规则授权更宽」再执行，
 * 这样用户点确认时看到的那份清单就是真正动手的那份。
 */
export function cleanupTargetRunNow(
  target: string,
  scope?: string,
  exclude?: string[],
): Promise<RunNowResult> {
  return invoke<RunNowResult>("cleanup_target_run_now", { target, scope, exclude });
}

/**
 * 按目录调整计划：`olderDays` 给天数就改年龄线，传 null 就把这处目录从计划里摘掉。
 * 返回改动了几个目标（0 表示计划里本来就没有这处目录）。
 */
export function cleanupPlanFolderTune(
  path: string,
  olderDays: number | null,
): Promise<number> {
  return invoke<number>("cleanup_plan_folder_tune", { path, olderDays });
}

/**
 * 只翻一条规则的开关，别的规则与其它设置原样不动。返回是否真的变了。
 * 体检里「规则·停用」的目录要能就地打开，不必先跳到规则页再找那条。
 */
export function cleanupRuleSetEnabled(id: string, enabled: boolean): Promise<boolean> {
  return invoke<boolean>("cleanup_rule_set_enabled", { id, enabled });
}

/** 按年龄线预演一个目录能收到什么。只读：不写盘、不建批次、不删文件。 */
export interface FolderPreview {
  path: string;
  older_days: number;
  files: number;
  bytes: number;
  /** 后端给的一句完整说明，含目录尾名与天龄口径。 */
  note: string;
  /** 目录能不能读；不能读时 note 里写原因。 */
  ok: boolean;
}

export function cleanupPlanFolderPreview(
  path: string,
  olderDays: number,
): Promise<FolderPreview> {
  return invoke<FolderPreview>("cleanup_plan_folder_preview", { path, olderDays });
}

/** 导出 CSV，返回写入路径；用户取消返回 null。 */
export function cleanupLogExport(days = 30): Promise<string | null> {
  return invoke<string | null>("cleanup_log_export", { days });
}

/** 单个动作的长期表现：命中率比总量更能说明它有没有用。 */
export interface CleanupActionStat {
  key: string;
  runs: number;
  hits: number;
  /** 0–100。 */
  hit_rate: number;
  bytes: number;
  /** 只按命中次数平均。 */
  avg_bytes: number;
  skipped: number;
  failed: number;
  last_at: number;
  /** 连续多少次没有任何回收（跳过也算空转）。 */
  idle_streak: number;
}

/** 一周的回收构成，周从本地周一起算。 */
export interface CleanupWeekBucket {
  start: string;
  end: string;
  start_at: number;
  bytes: number;
  /** 四档互斥且合计等于 `bytes`：计划（含补清）/ 规则 / 手动 / 来源不明。 */
  plan_bytes: number;
  rule_bytes: number;
  manual_bytes: number;
  unknown_bytes: number;
  runs: number;
  skipped: number;
  failed: number;
}

/** 门槛试算：门槛设成这个值，过去这些周有几轮会被挡掉。 */
export interface CleanupGateTrial {
  min_bytes: number;
  rounds: number;
  blocked: number;
  blocked_ratio: number;
  blocked_bytes: number;
}

export interface CleanupTrend {
  weeks: number;
  buckets: CleanupWeekBucket[];
  actions: CleanupActionStat[];
  gates: CleanupGateTrial[];
}

/** 成效趋势：按周汇总 + 逐动作命中率 + 计划门槛试算。 */
export function cleanupLogTrend(weeks = 8): Promise<CleanupTrend> {
  return invoke<CleanupTrend>("cleanup_log_trend", { weeks });
}

/** 计划里某个动作在台账里的表现。 */
export interface CleanupAdvisedAction {
  key: string;
  runs: number;
  hits: number;
  bytes: number;
  idle_streak: number;
  /** 跑过 3 次以上、一次没删到：建议从计划里去掉。 */
  drop: boolean;
}

/** 一个候选门槛：设成它，窗口内会挡掉几轮。 */
export interface CleanupThresholdOption {
  min_bytes: number;
  blocks: number;
  rounds: number;
}

/** 一条计划的调整建议，全部来自台账实测。 */
export interface CleanupPlanAdvice {
  plan_id: string;
  plan_name: string;
  enabled: boolean;
  dry_run: boolean;
  min_bytes: number;
  rounds: number;
  median_bytes: number;
  options: CleanupThresholdOption[];
  actions: CleanupAdvisedAction[];
  /** 跑过 3 轮以上、轮轮 0 回收。 */
  silent: boolean;
}

export function cleanupPlanAdvice(weeks = 8): Promise<CleanupPlanAdvice[]> {
  return invoke<CleanupPlanAdvice[]>("cleanup_plan_advice", { weeks });
}

/** 一条计划过去这些天到点跑成了什么。数据来自清理台账，不另建仓储。 */
/**
 * 这一轮没清到的一项：差什么、谁占着。
 *
 * `cause` 只有六档，界面按它给出口：被占用才值得去查占着的人，没权限的只能提权。
 */
export interface BlockedItem {
  key: string;
  /** `admin`（差一次提权）或 `held`（谨慎档，得有人看着）。 */
  side: string;
  /** `locked` / `denied` / `missing` / `other` / `held` / `unknown`。 */
  cause: string;
  note: string;
  holders: string[];
  has_path: boolean;
  /** 之后有没有真被清掉（Unix 秒，0 = 还卡着）。 */
  cleared_at: number;
}

/** 跨计划的一句话：现在一共还有多少项没清掉、各卡在哪、哪些已补清。 */
export interface BlockedSummary {
  /** 还有没清掉的项的计划数。 */
  plans: number;
  /** 现在还卡着的项数（已补清的不算）。 */
  total: number;
  /** 之前被挡、之后清掉的项数：不催。 */
  settled: number;
  /** 逐档计数，固定六档顺序，零也照出。 */
  counts: BlockedCount[];
  rows: BlockedRow[];
}

export interface BlockedCount {
  /** `locked` / `denied` / `missing` / `other` / `held` / `unknown`。 */
  cause: string;
  n: number;
}

export interface BlockedRow {
  plan_id: string;
  plan_name: string;
  key: string;
  cause: string;
}

/**
 * 管理员那一份处理完留下的回执。
 *
 * 提权那一份是另一个进程，原来那份已经退了，结果只能靠这份回执回话：
 * 成几项、没成几项、回收多少，都在这。
 */
export interface ElevateReceipt {
  /** 处理完的时刻（毫秒）。 */
  at: number;
  tried: number;
  ok: number;
  failed: number;
  freed_bytes: number;
  rows: ElevateReceiptRow[];
  /** 已经试满次数、该由人看一眼的项：这些不再给「再试」。 */
  manual: ManualItem[];
}

export interface ElevateReceiptRow {
  key: string;
  ok: boolean;
  freed_bytes: number;
  note: string;
  /** 到这一次为止一共试过几次（管理员那一份也算）。 */
  attempts: number;
}

/**
 * 反复失败以后摊给用户看的一条：哪一件、在哪、谁占着、试过几次。
 *
 * 只报「失败」不够用：用户按了两次都失败，下一步要么关掉占着它的进程，要么把这
 * 个目录移出计划——得先看见路径与占用者才能决定。
 */
export interface ManualItem {
  key: string;
  path: string;
  /** 占着它的进程（去重），`chrome.exe(1234)`；空数组表示没有进程占着。 */
  holders: string[];
  note: string;
  attempts: number;
  /** 有没有能结束的占用者：一个都不能结束时，不给「结束占用」按钮。 */
  can_release: boolean;
}

/**
 * 同一病根的一批项处置完的结果。
 *
 * 只有「被占用」一档能批量：提权一次只能带一项（UAC 一个进程一次），
 * 硬凑成批量就是十次弹窗。逐项结果照旧各自入账，成没成由账说话。
 */
export interface BlockedBatch {
  /** `locked`（结束占用）/ `denied`（一次提权带多项，就地为空时交给管理员那份）。 */
  cause: string;
  /** 已经交给管理员那一份去办：这里的数字不代表结果。 */
  elevating: boolean;
  /** 真动了手的项数。 */
  tried: number;
  ok: number;
  failed: number;
  freed_bytes: number;
  /** 因超限留到下一次的项数。 */
  more: number;
  /** 这一档里没法进批量的项数（占用项没有可查路径）。 */
  skipped: number;
  /** 先结束掉的进程（去重）。 */
  ended: string[];
  /** 逐项结果：成没成、没成的原话。 */
  rows: BlockedBatchRow[];
  /** 试满次数、这一轮没动、该由人看一眼的项。 */
  manual: ManualItem[];
}

export interface BlockedBatchPlan {
  cause: string;
  /** 这次要动的项：与真正执行时同一份取法。 */
  keys: string[];
  /** 这次会动几项。 */
  items: number;
  /** 会被结束的进程（去重），`chrome.exe(1234)`。 */
  holders: string[];
  /** 不许结束、会继续挡路的。 */
  kept: string[];
  /** 没有可查路径、进不了批量的项数。 */
  skipped: number;
  /** 超过单次上限、留到下一次的项数。 */
  more: number;
}

export interface BlockedBatchRow {
  key: string;
  ok: boolean;
  note: string;
}

export interface PlanReceipt {
  plan_id: string;
  /** 计划名：仪表盘这类没有计划列表可查的地方，光有 id 等于没说。 */
  plan_name?: string;
  days: number;
  /** 窗口内到点跑过的轮数（含被闸挡住、试运行）。 */
  rounds: number;
  /** 真动了手的轮数。 */
  live: number;
  /** 被门槛挡住的轮数。 */
  gated: number;
  /** 试运行的轮数。 */
  dry: number;
  /** 有动作失败的轮数。 */
  failed: number;
  /** 开始过、没等到收尾的轮数（进程被结束、断电）。不并进失败，也不并进运行轮数。 */
  interrupted: number;
  /** 最近**连着**断了几轮；中间跑成过一次就归零。 */
  interrupt_streak: number;
  /** 连续中断的结论档：`""` / `"once"` / `"repeat"`。 */
  interrupt_verdict: string;
  /** 最近一次中断断在哪儿（没有中断轮、或老记录没记范围时为空）。 */
  last_break?: BreakScope | null;
  /** 真实回收字节。只算到点那几轮，补做的那笔在 `topup_bytes`。 */
  freed_bytes: number;
  /** 窗口内补做（续跑）的轮数与字节。补做不算「到点跑成」，但成效要认。 */
  topup_runs: number;
  topup_bytes: number;
  last_at: number | null;
  /** 最近一轮没动手的原话；成功那轮为空。 */
  last_note: string;
  /** 台账里这条计划最早的一条记录。 */
  since: number | null;
  /** 记录是否覆盖满整个窗口。为假时不能说「过去 30 天 0 轮」。 */
  covered: boolean;
  /** 连着几轮「到点跑了、但有项没清到」：谁在挡、从哪天起。 */
  blocked: LeftoverStreak;
  /** 上一次「以管理员补清」认的账：补清前欠的、这次清掉的、还欠的。没有就为空。 */
  topup_answer?: TopupAnswer | null;
}

/**
 * 「上次提权补清」到底补上了没有。
 *
 * 补清不是新的一轮：它并回上一轮，`at` 换成补清时刻、`outcomes` 保留上一轮那几项。
 * 所以只能拿补清前欠的项，和补清后仍欠的项对差。
 */
export interface TopupAnswer {
  /** 补清发生在什么时候（Unix 秒）。 */
  at: number;
  /** 补清前那一轮因为没提权整项跳过的项数。 */
  planned: number;
  /** 这次真清掉的项。 */
  cleared: string[];
  /** 补清之后仍然要管理员的项。 */
  still: string[];
  /** 补清之后仍被谨慎档按住的项：提权管不了这些。 */
  held: string[];
  /** 补清那一轮系统占用那条的原话，给悬停看：界面不解析它。 */
  note: string;
}

/**
 * 连着几轮「有项没清到」：这些项是被权限挡的，还是谨慎档按下的。
 *
 * 只认真跑的轮次：试运行不动手、被门槛挡的一轮一个文件都没碰，
 * 它们留着 leftover 不说明权限有问题。
 */
export interface LeftoverStreak {
  /** 末尾连续几轮有没清到的项。中间有一轮全清到了就归零。 */
  rounds: number;
  /** 这几轮里「提一次权就能清」的动作名（并集）。 */
  admin: string[];
  /** 这几轮里被谨慎档按下的动作名（并集）。 */
  withheld: string[];
  /** 这一段连着的头一轮 / 最近一轮（Unix 秒；没挡过都是 0）。 */
  since: number;
  at: number;
}

/** 连着断、还欠着余量的一条计划，挂在它盯的那处目录那一行上。 */
export interface BrokenPlan {
  plan_id: string;
  plan_name: string;
  /** 还欠几项（已经补上的不算）。 */
  left: number;
  /** 最近那次断点的余量已经补齐。 */
  settled: boolean;
}

/** 一轮断在哪儿：打算动哪几项、断之前动了哪些、还剩哪些没动。 */
export interface BreakScope {
  /** 断了的那一轮发生在什么时候。 */
  at: number;
  /** 打算动的项数（老记录没记范围时是 0）。 */
  planned: number;
  /** 断之前已经落账的项（动作 key / `folder:<路径>`）。 */
  done: string[];
  /** 打算动、却没来得及动的项。 */
  left: string[];
  /**
   * 这些没来得及动的项里，后来续跑真正补做完的。
   *
   * 中断是历史事实，补做是还账：两件事分开记，才说得清「断了」和「还欠着」不是一回事。
   */
  settled: string[];
  /** 续跑那次落账的时刻（null = 还没补过）。 */
  settled_at: number | null;
  /** 断之前已经清掉的字节。 */
  bytes: number;
}

/** 只补做断掉那一轮剩下的固定动作。范围在后端按台账重算，界面不传。 */
/**
 * 磁盘水位守卫的落盘配置。`last_*` 三栏由后端记账，界面保存时原样带回去。
 */
export interface DiskGuardConfig {
  enabled: boolean;
  /** 多选里的第一块（老版本只有这一个字段）。 */
  root: string;
  /** 盯哪几块盘：一块盘一条线，谁先见底谁先动。 */
  roots: string[];
  free_gb: number;
  plan_id: string;
  cooldown_min: number;
  last_at: number | null;
  last_try: number | null;
  last_note: string;
}

/** 被盯着的一块盘此刻的样子。 */
export interface GuardDrive {
  root: string;
  free_bytes: number | null;
  total_bytes: number | null;
  /** `unknown` / `ok` / `short` / `cooling`（这一块盘自己的处境）。 */
  state: "unknown" | "ok" | "short" | "cooling";
}

/** 守卫此刻的处境，由后端一处判定。 */
export type DiskGuardState = "off" | "no_plan" | "unknown" | "ok" | "short" | "cooling";

/** 一次自动动手：为什么动、动完清了多少��。 */
export interface GuardFire {
  at: number;
  root: string;
  free_bytes: number;
  /** 跑的是哪条计划：换手之后可能不是用户点名的那条。 */
  plan_id: string;
  plan_name: string;
  freed_bytes: number;
  /** 这一轮被计划自己的门槛挡下了（算动过手，只是没清到）。 */
  gated: boolean;
  /** 这一轮是见底跨日之后换手跑的，不是点名的那条。 */
  escalated: boolean;
}

/** 换手时的候选：这条计划现在能清出多少。 */
export interface GuardHand {
  id: string;
  name: string;
  /** 估算能清出多少；量不出来是 0。 */
  bytes: number;
  /** 量不准（有目录目标），排在确知量之后。 */
  guess: boolean;
}

/** 最近 7 天守卫的战绩，后端算好再给。 */
export interface GuardReport {
  fires: number;
  freed_bytes: number;
  tightest: GuardFire | null;
  last: GuardFire | null;
  settled: boolean;
  /** 窗口内空手了几次（门槛挡下或清出 0 字节）。 */
  empty: number;
  /** 连着空手几次：它决定间隔翻几倍。 */
  empty_streak: number;
  /** 这一场见底已经持续多少秒（盘回到线上就是 0）。 */
  spell_secs: number;
  /** 这一场见底里一共清出多少。 */
  spell_freed: number;
  /** 这一场里动过手的每一笔（新的在后）。 */
  tried: GuardFire[];
  /** 跨日了、手上的计划都试过了，还见底：该改配置而不是继续空跑。 */
  stuck: boolean;
}

export interface DiskGuardStatus extends DiskGuardConfig {
  free_bytes: number | null;
  total_bytes: number | null;
  plan_exists: boolean;
  plan_name: string;
  plan_enabled: boolean;
  state: DiskGuardState;
  next_at: number | null;
  report: GuardReport;
  /** 现在的实际间隔（连续空手会被拉长，用户填的值不变）。 */
  cooldown_now: number;
  /** 接力队列：跨日之后接下来会依次交给谁。 */
  hands: GuardHand[];
  /** 盯着的每一块盘此刻的样子（按勾选顺序）。 */
  drives: GuardDrive[];
}

export function diskGuardStatus(): Promise<DiskGuardStatus> {
  return invoke<DiskGuardStatus>("disk_guard_status");
}

export function diskGuardSave(config: DiskGuardConfig): Promise<DiskGuardStatus> {
  return invoke<DiskGuardStatus>("disk_guard_save", { config });
}

/** 「现在查一次」走的是后台同一个判据，不是另一条手动清一遍的捷径。 */
export function diskGuardCheck(): Promise<DiskGuardStatus> {
  return invoke<DiskGuardStatus>("disk_guard_check");
}

export function cleanupPlanRunLeft(id: string): Promise<CleanupRun> {
  return invoke<CleanupRun>("cleanup_plan_run_left", { id });
}

export function cleanupPlanBlockedItems(id: string): Promise<BlockedItem[]> {
  return invoke<BlockedItem[]>("cleanup_plan_blocked_items", { id });
}

export function cleanupPlanBlockedSummary(): Promise<BlockedSummary> {
  return invoke<BlockedSummary>("cleanup_plan_blocked_summary");
}

/** 同一病根的一批项一次处置完；只有 `locked` 有批量出口，其余档后端会拒。 */
export function cleanupPlanBlockedBatch(cause: string): Promise<BlockedBatch> {
  return invoke<BlockedBatch>("cleanup_plan_blocked_batch", { cause });
}

/** 批量处置之前摊开「要结束谁」：只读，不动手。 */
export function cleanupPlanBlockedBatchPlan(cause: string): Promise<BlockedBatchPlan> {
  return invoke<BlockedBatchPlan>("cleanup_plan_blocked_batch_plan", { cause });
}

/** 上一次由管理员那份处理完的结果：读到即消费，没有就是 null。 */
export function cleanupPlanElevateReceipt(): Promise<ElevateReceipt | null> {
  return invoke<ElevateReceipt | null>("cleanup_plan_elevate_receipt");
}

/**
 * 回执上「再试这 N 项」：只重做回执里没成的那几条。
 *
 * 没权限时这里会提权把这几项带进去（`elevating=true`，本窗口随即退出）；
 * 已经是管理员就当场做完并返回结果。
 */
export function cleanupPlanElevateRetry(keys: string[]): Promise<BlockedBatch> {
  return invoke<BlockedBatch>("cleanup_plan_elevate_retry", { keys });
}

export function cleanupPlanReceipts(days = 30): Promise<PlanReceipt[]> {
  return invoke<PlanReceipt[]>("cleanup_plan_receipts", { days });
}

/** 一条处置过的计划：从哪天起在等、第一轮到点跑成了什么。 */
export interface PlanWatch {
  plan_id: string;
  /** 处置时刻（Unix 秒；0 = 没处置过）。 */
  since: number;
  /** `tune`（按建议改）/ `save`（手动改）/ `enable`（刚启用）。 */
  action: string;
  /** `waiting` / `fired_ok` / `fired_fail` / `expired`，空 = 不显示。 */
  outcome: string;
  /** 第一轮的结论原话（被门槛挡住的原因），空 = 没有。 */
  note: string;
  /** 第一轮的到点时刻（0 = 还没跑过）。 */
  at: number;
  freed_bytes: number;
  /** 这一行能给哪些出口，后端判断。 */
  actions: string[];
  /** 回执语气：`ok` / `wait` / `warn` / `bad` / `mute`，三页共用一档，颜色见 `lib/receiptTone`。 */
  tone?: string;
  /** 这一行要说的话，后端选句、界面只翻译。 */
  say?: Say | null;
}

export function cleanupPlanWatches(): Promise<PlanWatch[]> {
  return invoke<PlanWatch[]>("cleanup_plan_watches");
}

/** 一次计划配置改动：改前每轮清多少、改后跑成什么样。 */
export interface PlanTrialOutcome {
  trial_id: string;
  plan_id: string;
  plan_name: string;
  /** 改动时刻（Unix 秒）。 */
  at: number;
  /** 改了哪几项（键：`min_bytes` / `dry_run` / `review` / `notify` / `junk` / `actions` / `targets`）。 */
  changed: string[];
  before_runs: number;
  before_bytes: number;
  /** 改前每轮平均（没有基线时为 0）。 */
  before_avg: number;
  new_runs: number;
  new_bytes: number;
  new_avg: number;
  /** `pending` / `nobaseline` / `better` / `steady` / `worse`。 */
  verdict: string;
  /** 退回时刻（0 = 没退过）。 */
  rolled_back_at: number;
  rollback_runs: number;
  rollback_bytes: number;
  /** 计划还在不在：删掉的计划不再对账。 */
  active: boolean;
}

export function cleanupPlanTrials(): Promise<PlanTrialOutcome[]> {
  return invoke<PlanTrialOutcome[]>("cleanup_plan_trials");
}

/** 立刻核对一次：连弱三轮的改动当场退回改前配置。 */
export function cleanupPlanTrialSweep(): Promise<PlanTrialOutcome[]> {
  return invoke<PlanTrialOutcome[]>("cleanup_plan_trial_sweep");
}

/** 手动退回一次改动：用户自己看出来了，不必等三轮。 */
export function cleanupPlanTrialRevert(trialId: string): Promise<boolean> {
  return invoke<boolean>("cleanup_plan_trial_revert", { trialId });
}

/** 统一改动账上的一行：规则换窄与计划改配置压成同一种。 */
export interface ChangeRow {
  /** `skip`（规则换窄）/ `plan`（计划改配置）。 */
  scope: string;
  id: string;
  /** 改的是谁：规则的新值 / 计划名。 */
  subject: string;
  at: number;
  /** 改了哪几项（只有计划用；规则固定一个 `narrow`）。 */
  changed: string[];
  /** 改前是什么（只有规则用）。 */
  before_text: string;
  /** `pending` / `nobaseline` / `better` / `steady` / `worse`。 */
  verdict: string;
  runs: number;
  bytes: number;
  /** 改前那一档的量：规则是旧规则放过量，计划是改前每轮平均。 */
  before_bytes: number;
  before_runs: number;
  rolled_back_at: number;
  rollback_runs: number;
  rollback_bytes: number;
  /** 被改的那个东西还在不在。 */
  live: boolean;
  /** 能不能手动退回：只有「不如改前」才给。 */
  can_revert: boolean;
  /** 改完之后最近几轮（最多 8 轮），时间轴用。 */
  rounds: ChangeRound[];
  /** 改完之后一共跑了多少轮：比 `rounds` 多的部分只说数。 */
  rounds_total: number;
  /** 时间轴末尾连弱几轮——退回的依据。 */
  weak_streak: number;
  /** 改完之后有几轮没算数（没活 / 没提权 / 失败）：结论悬着时说明在等什么。 */
  unvoted: number;
  /** 退回到谁手上：`auto`（连弱到门槛）/ `manual`（用户按的）/ 空串（没退过）。 */
  rollback_by: string;
}

/** 改动之后的一轮：什么时候、这一轮多少、算不算弱，以及为什么不算。 */
export interface ChangeRound {
  at: number;
  bytes: number;
  weak: boolean;
  /** 这一轮开跑前就没多少可清：是日子没东西给，不是配置坏了。 */
  idle: boolean;
  /** 开跑前预演到的可回收量；没做预演时是 0。 */
  planned: number;
  /** 这一轮有几项因为没提权 / 谨慎档没动。 */
  blocked: number;
  /** 这一轮有几项动作真失败了。 */
  failed: number;
}

export function cleanupChangeRows(): Promise<ChangeRow[]> {
  return invoke<ChangeRow[]>("cleanup_change_rows");
}

/** 全部核对一次：两套连弱退回都跑，只回报这次真退掉的。 */
export function cleanupChangeSweep(): Promise<ChangeRow[]> {
  return invoke<ChangeRow[]>("cleanup_change_sweep");
}

/** 退回一次改动（`scope` = `skip` / `plan`）。 */
export function cleanupChangeRevert(scope: string, id: string): Promise<boolean> {
  return invoke<boolean>("cleanup_change_revert", { scope, id });
}

/** 归口表里一行属于哪一族。 */
export type UnionKind = "rule" | "plan";

/**
 * 把归口表上一行「先放着」，返回到期时刻。
 *
 * 认领的是这一刻的结论，不是这个对象：结论一变（没删到 → 成了）自动放回来。
 */
export function cleanupCheckupSnooze(
  kind: UnionKind,
  id: string,
  days?: number,
): Promise<number> {
  return invoke<number>("cleanup_checkup_snooze", { kind, id, days });
}

/** 把这一处下面所有配置一起「先放着」，返回新认下的条数。 */
export function cleanupCheckupSnoozeAt(
  owner: string,
  days?: number,
): Promise<number> {
  return invoke<number>("cleanup_checkup_snooze_at", { owner, days });
}

/** 让这一处下面被放着的配置全部回来。 */
export function cleanupCheckupUnsnoozeAt(owner: string): Promise<number> {
  return invoke<number>("cleanup_checkup_unsnooze_at", { owner });
}

/** 让单独一行回来，返回这一行原本是否真被放着。 */
export function cleanupCheckupUnsnooze(
  kind: UnionKind,
  id: string,
): Promise<boolean> {
  return invoke<boolean>("cleanup_checkup_unsnooze", { kind, id });
}

/** 按建议写回计划：去掉若干动作、设一个新门槛。 */
export function cleanupPlanTune(
  id: string,
  dropActions: string[],
  minBytes?: number,
): Promise<CleanupPlan> {
  return invoke<CleanupPlan>("cleanup_plan_tune", {
    id,
    dropActions,
    minBytes: minBytes ?? null,
  });
}

// —— 风扇控制（批 X）：全部走已安装的 Dockio.Sensors 服务，界面不提权 ——
export interface FanChannel {
  id: string;
  kind: string;
  hardware: string;
  name: string;
  index: number | null;
  mode: string;
  percent: number | null;
  fanName: string | null;
  fanRpm: number | null;
  /** 这一路到底有没有配到转速传感器：false 表示硬件没回报该项，不是读到 0。 */
  fanRpmKnown?: boolean;
  /** 这块硬件上一共有几个转速传感器（0 就是压根没有这一项）。 */
  fanSensorCount?: number;
  fanSensors?: Array<{ name: string; value: number | null }>;
  /** yes / no / unknown；unknown 表示还没做写探。 */
  writable: string;
  note: string | null;
  /** 用户给这一路起的别名（批 AA，存服务侧）。没有就是 null。 */
  alias?: string | null;
  /** 这一路现在归谁：`static:<id>` / `curve:<id>` / null（=BIOS 控制）。 */
  heldBy?: string | null;
}

export interface FanChannelSnapshot {
  ok: boolean;
  elevated?: boolean;
  probed?: boolean;
  collectedAt?: string;
  channels?: FanChannel[];
  reason?: string;
}

export interface FanServiceStatus {
  installed: boolean;
  state: string;
  reason?: string;
}

export interface FanServiceAction {
  ok: boolean;
  installed?: string;
  pipe?: string;
  reason?: string;
  step?: string;
  exit?: number;
}

export interface FanReceipt {
  ok: boolean;
  id?: string;
  requested?: number;
  readback?: number | null;
  fanRpm?: number | null;
  applied?: boolean;
  mode?: string;
  released?: number;
  reason?: string;
}

export interface FanPreview {
  ok: boolean;
  id?: string;
  wrote?: boolean;
  willWrite?: boolean;
  needsElevation?: boolean;
  current?: number | null;
  requested?: number;
  delta?: number | null;
  fanRpm?: number | null;
  mode?: string;
  guards?: { heartbeatSec: number; guardSec: number; cpuC: number; gpuC: number; boardC: number };
  reason?: string;
}

export function fanServiceStatus(): Promise<FanServiceStatus> {
  return invoke<FanServiceStatus>("fan_service_status");
}

export function fanServiceInstall(): Promise<FanServiceAction> {
  return invoke<FanServiceAction>("fan_service_install");
}

export function fanServiceUninstall(): Promise<FanServiceAction> {
  return invoke<FanServiceAction>("fan_service_uninstall");
}

export function fanChannels(probe = false): Promise<FanChannelSnapshot> {
  return invoke<FanChannelSnapshot>("fan_channels", { probe });
}

export function fanPreview(id: string, percent: number): Promise<FanPreview> {
  return invoke<FanPreview>("fan_preview", { id, percent });
}

export function fanSet(id: string, percent: number): Promise<FanReceipt> {
  return invoke<FanReceipt>("fan_set", { id, percent });
}

export function fanRelease(id: string): Promise<FanReceipt> {
  return invoke<FanReceipt>("fan_release", { id });
}

export function fanTouch(): Promise<void> {
  return invoke<void>("fan_touch");
}
// —— 风扇方案（批 AA）：定速与曲线都是「方案」，一个通道同时只归一个启用方案 ——

export interface FanProfile {
  id: string;
  name?: string;
  /** static（定速）/ curve（曲线） */
  type: "static" | "curve";
  targets: string[];
  enabled?: boolean;
  seq?: number;
  /** 定速方案的目标百分比 */
  percent?: number | null;
  /** 曲线方案的温度源 */
  source?: string | null;
  points?: [number, number][];
  hysteresisPercent?: number | null;
  startDelaySec?: number | null;
  /** 一轮最多改多少个百分点（FanControl 的 step，默认 8）。 */
  stepPercent?: number | null;
  /** 起转阈值：从 0 起步时至少抬到这里，0 = 不启用。 */
  startPercent?: number | null;
  /** 停转阈值：目标低于它就归 0，0 = 不启用。 */
  stopPercent?: number | null;
  /** 加载期没通过校验：方案还在盘上、但不参与控制，这里给原因。 */
  rejected?: string | null;
}

export interface FanProfileSource {
  id: string;
  name: string;
  value: number;
}

/** 一路通道被两个启用方案同时指定时的归属：owner 每轮写，others 让位。 */
export interface FanProfileConflict {
  channel: string;
  owner: string;
  others?: string[];
}

export interface FanProfileTick {
  id: string;
  type?: string;
  sourceTemp?: number | null;
  percent?: number | null;
  reason?: string | null;
  /** 本轮有几路因为被更新的方案接管而没写。 */
  shadowed?: number;
  yieldedTo?: string | null;
  /** 本轮真正写下去的每一路，以及写完立刻读回来的值。 */
  written?: FanProfileTickChannel[];
}

export interface FanProfileTickChannel {
  channel: string;
  target?: number | null;
  readback?: number | null;
  applied?: boolean;
}

export interface FanProfileState {
  ok: boolean;
  version?: number;
  path?: string;
  loadReason?: string | null;
  sources: FanProfileSource[];
  profiles: FanProfile[];
  /** 通道 id → 别名，服务侧档案，托盘与界面共用 */
  aliases?: Record<string, string>;
  tick?: FanProfileTick[];
  conflicts?: FanProfileConflict[];
}

/** 启用即抢占：被停用的那一个方案，以及它让出的通道。 */
export interface FanProfileDisplaced {
  id: string;
  name?: string;
  channels: string[];
}

export interface FanProfileAction {
  ok: boolean;
  id?: string;
  alias?: string | null;
  saved?: boolean;
  enabled?: boolean;
  released?: number;
  stopped?: number;
  profile?: FanProfile;
  displaced?: FanProfileDisplaced[];
  reason?: string;
}

export function fanProfiles(): Promise<FanProfileState> {
  return invoke<FanProfileState>("fan_profiles");
}

export function fanProfileSave(profile: FanProfile): Promise<FanProfileAction> {
  return invoke<FanProfileAction>("fan_profile_save", { profile });
}

export function fanProfileDelete(id: string): Promise<FanProfileAction> {
  return invoke<FanProfileAction>("fan_profile_delete", { id });
}

/** 启停一个方案。启用即抢占：回执的 displaced 说明停用了谁、让出哪几路。 */
export function fanProfileToggle(id: string, enabled: boolean): Promise<FanProfileAction> {
  return invoke<FanProfileAction>("fan_profile_toggle", { id, enabled });
}

export function fanProfileRefreshTray(): Promise<void> {
  return invoke<void>("fan_profile_refresh_tray");
}

export function fanProfileClear(): Promise<FanProfileAction> {
  return invoke<FanProfileAction>("fan_profile_clear");
}

/** 给一路通道起别名（空串 = 清除，回落到硬件原名）。 */
export function fanSetAlias(id: string, alias: string): Promise<FanProfileAction> {
  return invoke<FanProfileAction>("fan_set_alias", { id, alias });
}

// ---------------------------------------------------------------------------
// 流量监控（Sniffnet 集成，CK5 起）
// ---------------------------------------------------------------------------

export interface TrafficAdapter {
  device: string;
  guid: string;
  name: string;
  description: string;
  mac: string;
  addresses: string[];
  isLoopback: boolean;
  isUp: boolean;
}

export interface TrafficStatus {
  npcapReady: boolean;
  version: string;
  dllPath: string;
  error: string;
  adapters: TrafficAdapter[];
}

export interface TrafficRatePoint {
  tMs: number;
  inBps: number;
  outBps: number;
  /** 每秒入站数据包数；旧版后端未返回时按 0 处理 */
  inPps?: number;
  /** 每秒出站数据包数 */
  outPps?: number;
}

export interface TrafficConnection {
  id: string;
  direction: "in" | "out";
  localIp: string;
  localPort: number;
  remoteIp: string;
  remotePort: number;
  protocol: string;
  service: string;
  program: string;
  programPath: string;
  pid: number;
  bytesIn: number;
  bytesOut: number;
  packets: number;
  rateBps: number;
  ratePps: number;
  avgBps: number;
  firstSeenMs: number;
  lastSeenMs: number;
  messages: string[];
  countryCode: string;
  countryName: string;
  asn: number;
  asnOrg: string;
  blacklisted: boolean;
}

export interface TrafficConnectionDetail extends TrafficConnection {
  history: TrafficRatePoint[];
  peakInBps: number;
  peakOutBps: number;
}

export interface TrafficPingResult {
  host: string;
  ip: string;
  rttMs: number;
  timeoutMs: number;
}

export interface TrafficReportResult {
  path: string;
  format: "csv" | "json" | "html" | string;
  bytes: number;
  rows: number;
}

export type TrafficRankSort = "rate" | "packetRate" | "total" | "packets";

export interface TrafficRankRow {
  name: string;
  rateBps: number;
  ratePps: number;
  totalBytes: number;
  packets: number;
  connections: number;
  rateShare: number;
  packetRateShare: number;
  byteShare: number;
  packetShare: number;
}

export interface TrafficSnapshot {
  running: boolean;
  paused: boolean;
  error: string;
  device: string;
  adapterName: string;
  adapterDesc: string;
  localAddresses: string[];
  linkType: string;
  bpf: string;
  pcapPath: string;
  startedAtMs: number;
  elapsedMs: number;
  totalBytes: number;
  inboundBytes: number;
  outboundBytes: number;
  totalPackets: number;
  inboundPackets: number;
  outboundPackets: number;
  droppedPackets: number;
  currentInBps: number;
  currentOutBps: number;
  history: TrafficRatePoint[];
  connections: TrafficConnection[];
  topHosts: TrafficRankRow[];
  topServices: TrafficRankRow[];
  topPrograms: TrafficRankRow[];
  rankBy: TrafficRankSort | string;
  programSupported: boolean;
  source: "device" | "file" | string;
  filePath: string;
  fileSize: number;
}

export interface TrafficGeoDbStatus {
  path: string;
  loaded: boolean;
  error: string;
  updatedDate: string;
  count: number;
}

export interface TrafficNotifySettings {
  volume: number;
  thresholdEnabled: boolean;
  thresholdUnit: "bits" | "bytes" | "packets" | string;
  thresholdValue: number;
  favoritesEnabled: boolean;
  blacklistEnabled: boolean;
  soundThreshold: string;
  soundFavorites: string;
  soundBlacklist: string;
  channelSystem: boolean;
  channelTrayBadge: boolean;
  channelCenter: boolean;
  channelSound: boolean;
  webhookEnabled: boolean;
  webhookUrl: string;
}

export interface TrafficFavorites {
  hosts: string[];
  services: string[];
  programs: string[];
}

export interface TrafficSettingsView {
  countryMmdb: string;
  asnMmdb: string;
  blacklistPath: string;
  notify: TrafficNotifySettings;
  favorites: TrafficFavorites;
  readOnly: boolean;
  countryStatus: TrafficGeoDbStatus;
  asnStatus: TrafficGeoDbStatus;
  blacklistStatus: TrafficGeoDbStatus;
}

export interface TrafficDistributionRow {
  name: string;
  bytes: number;
  share: number;
}

export interface TrafficNotifyEvent {
  id: string;
  seq: number;
  kind: "threshold" | "nearThreshold" | "blacklist" | "favorite" | "newProtocol" | string;
  enhanced: boolean;
  timestampMs: number;
  read: boolean;
  thresholdValue: number;
  observedValue: number;
  thresholdUnit: string;
  direction: "in" | "out" | string;
  hosts: TrafficDistributionRow[];
  services: TrafficDistributionRow[];
  favoriteKind: "host" | "service" | "program" | string;
  favoriteName: string;
  connectionId: string;
  bytes: number;
  remoteIp: string;
  remotePort: number;
  service: string;
  program: string;
}

export function trafficStatus(): Promise<TrafficStatus> {
  return invoke<TrafficStatus>("traffic_status");
}

export function trafficStart(
  device: string,
  bpf?: string,
  pcapDir?: string,
  pcapFile?: string
): Promise<TrafficSnapshot> {
  return invoke<TrafficSnapshot>("traffic_start", {
    device,
    bpf: bpf ?? "",
    pcapDir: pcapDir ?? "",
    pcapFile: pcapFile ?? "",
  });
}

export function trafficPause(paused: boolean): Promise<TrafficSnapshot> {
  return invoke<TrafficSnapshot>("traffic_pause", { paused });
}

export function trafficStop(): Promise<TrafficSnapshot> {
  return invoke<TrafficSnapshot>("traffic_stop");
}

export function trafficSnapshot(rankBy: TrafficRankSort = "rate"): Promise<TrafficSnapshot> {
  return invoke<TrafficSnapshot>("traffic_snapshot", { rankBy });
}

export function trafficConnectionDetail(connectionId: string): Promise<TrafficConnectionDetail> {
  return invoke<TrafficConnectionDetail>("traffic_connection_detail", { connectionId });
}

export function trafficPing(host: string, timeoutMs?: number): Promise<TrafficPingResult> {
  return invoke<TrafficPingResult>("traffic_ping", { host, timeoutMs: timeoutMs ?? 1000 });
}

export function trafficExportReport(
  format: "csv" | "json" | "html",
  path: string,
  connectionIds?: string[]
): Promise<TrafficReportResult> {
  return invoke<TrafficReportResult>("traffic_export_report", {
    format,
    path,
    connectionIds: connectionIds ?? null,
  });
}

export function trafficStartPcap(path: string, bpf?: string): Promise<TrafficSnapshot> {
  return invoke<TrafficSnapshot>("traffic_start_pcap", { path, bpf: bpf ?? null });
}

export function trafficSettingsGet(): Promise<TrafficSettingsView> {
  return invoke<TrafficSettingsView>("traffic_settings_get");
}

export function trafficSettingsSetGeneral(
  countryMmdb: string,
  asnMmdb: string,
  blacklistPath: string
): Promise<TrafficSettingsView> {
  return invoke<TrafficSettingsView>("traffic_settings_set_general", {
    countryMmdb,
    asnMmdb,
    blacklistPath,
  });
}

export function trafficNotifySettingsSet(
  settings: TrafficNotifySettings
): Promise<TrafficNotifySettings> {
  return invoke<TrafficNotifySettings>("traffic_notify_settings_set", { settings });
}

export function trafficFavoritesSet(favorites: TrafficFavorites): Promise<TrafficFavorites> {
  return invoke<TrafficFavorites>("traffic_favorites_set", { favorites });
}

export function trafficNotifyList(): Promise<TrafficNotifyEvent[]> {
  return invoke<TrafficNotifyEvent[]>("traffic_notify_list");
}

export function trafficNotifyMarkRead(id?: string): Promise<TrafficNotifyEvent[]> {
  return invoke<TrafficNotifyEvent[]>("traffic_notify_mark_read", { id: id ?? null });
}

export function trafficNotifyClear(): Promise<TrafficNotifyEvent[]> {
  return invoke<TrafficNotifyEvent[]>("traffic_notify_clear");
}

export function trafficPickPcapFile(): Promise<string | null> {
  return invoke<string | null>("traffic_pick_pcap_file");
}

export function trafficPickDataFile(
  kind: "country" | "asn" | "blacklist"
): Promise<string | null> {
  return invoke<string | null>("traffic_pick_data_file", { kind });
}

export function trafficPickDirectory(): Promise<string | null> {
  return invoke<string | null>("traffic_pick_directory");
}

export function trafficOpenNpcapDownload(): Promise<void> {
  return invoke<void>("traffic_open_npcap_download");
}

export interface TrafficPcapInfo {
  fileSize: number;
  linkType: string;
}

export function trafficProbePcap(path: string): Promise<TrafficPcapInfo> {
  return invoke<TrafficPcapInfo>("traffic_probe_pcap", { path });
}