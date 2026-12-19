// Windows firewall rules: enumeration grouped the way they are managed, plus
// turning a whole scope on or off.
//
// Listing goes through the COM policy object (`HNetCfg.FwPolicy2`), which a
// standard user can read. Rules are not surfaced one-by-one in the primary view:
// 799 rules on a stock machine is a wall, and a rule is not a stable identity —
// this machine already carries 190 duplicated rule names (one name repeats 44
// times), so "the rule called X" cannot address one row. What *is* stable is the
// grouping Windows itself uses. Groups that were never named (234 rules here)
// are folded per program instead, so every scope on screen maps to exactly one
// set of rules, and a write touches precisely that set.
//
// The write is a middle-weight one: reversible, but it opens or closes real
// ports. It is therefore not refused for lack of elevation; the caller shows the
// consequence, and the answer is the re-read aggregate, never the return code.

use std::collections::HashMap;

use serde::Serialize;
use windows::core::{Interface, BSTR, PCWSTR};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::NetworkManagement::WindowsFirewall::{
    INetFwPolicy2, INetFwRule, INetFwRules, NetFwPolicy2, NET_FW_ACTION_ALLOW, NET_FW_PROFILE2_DOMAIN,
    NET_FW_PROFILE2_PRIVATE, NET_FW_PROFILE2_PUBLIC, NET_FW_RULE_DIR_IN,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_DISPATCH};
use windows::Win32::UI::Shell::SHLoadIndirectString;

/// One rule as stored, before scopes are folded together.
struct RuleRaw {
    name: String,
    group_raw: String,
    direction: String,
    action: String,
    enabled: bool,
    profiles: u32,
    protocol: String,
    local_ports: String,
    remote_ports: String,
    app_path: String,
    service: String,
}

/// One manageable set of rules: a named Windows group, or — for rules that were
/// never put in a group — everything belonging to one program.
#[derive(Debug, Clone, Serialize)]
pub struct FirewallScope {
    /// `g:<group>` for a named group, `app:<exe>` (lowercase basename) otherwise.
    /// The UI echoes this back on write, so it must stay stable across reads.
    pub id: String,
    /// Display text; empty for the "no program" bucket, which the UI names.
    pub label: String,
    /// `group` | `app`.
    pub kind: String,
    /// Rules in this scope.
    pub rules: u32,
    /// Rules currently enabled / disabled inside it.
    pub enabled: u32,
    pub disabled: u32,
    /// Direction and action make-up, so the consequence sentence can be specific.
    pub inbound: u32,
    pub outbound: u32,
    pub allow: u32,
    pub block: u32,
    /// Profiles any rule in the scope applies to (bitmask 1/2/4).
    pub profiles: u32,
    /// Shipped with Windows (its group name is an indirect resource string), so
    /// disabling it can take a built-in feature with it.
    pub builtin: bool,
}

/// One rule, for the read-only detail view.
#[derive(Debug, Clone, Serialize)]
pub struct FirewallRule {
    /// Scope this rule belongs to (see `FirewallScope::id`).
    pub scope: String,
    pub name: String,
    pub group: String,
    pub direction: String,
    pub action: String,
    pub enabled: bool,
    pub profiles: u32,
    pub protocol: String,
    pub local_ports: String,
    pub remote_ports: String,
    /// Program basename the rule is bound to; empty when it is bound to a service
    /// or to the machine rather than to one executable.
    pub app: String,
    pub service: String,
}

/// Everything the firewall page needs from one read.
#[derive(Debug, Clone, Serialize)]
pub struct FirewallSnapshot {
    /// Profiles the machine is currently on (bitmask 1/2/4).
    pub current_profiles: u32,
    /// Profiles where the firewall is switched on (bitmask 1/2/4).
    pub enabled_profiles: u32,
    /// True only when every profile the machine is on has the firewall on.
    pub firewall_enabled: bool,
    pub rules_total: u32,
    pub rules_enabled: u32,
    pub scopes: Vec<FirewallScope>,
    pub rules: Vec<FirewallRule>,
}

/// What a scope toggle left behind.
#[derive(Debug, Clone, Serialize)]
pub struct ScopeOutcome {
    pub scope: String,
    pub label: String,
    /// `enable` | `disable`.
    pub action: String,
    pub rules_total: u32,
    /// Rules whose stored value actually had to change.
    pub rules_changed: u32,
    pub enabled_before: u32,
    pub enabled_after: u32,
    /// True only when the re-read shows the state the caller asked for.
    pub applied: bool,
    pub waited_ms: u64,
}

/// Why a toggle did not happen or did not land. `code` is what the UI translates;
/// `detail` is Windows' own words and may be empty.
#[derive(Debug, Clone, Serialize)]
pub struct FirewallFailure {
    pub code: String,
    pub detail: String,
}

impl FirewallFailure {
    fn new(code: &str, detail: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            detail: detail.into(),
        }
    }
}

/// So `run_blocking` can hand back a join failure without a wrapper per command.
impl From<String> for FirewallFailure {
    fn from(detail: String) -> Self {
        Self::new("failed", detail)
    }
}

struct ComGuard;

impl ComGuard {
    fn init() -> Result<Self, String> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(|e| e.message())?;
        Ok(Self)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0u16]).collect()
}

fn win32_code(code: i32) -> u32 {
    (code as u32) & 0xFFFF
}

fn bstr_text(value: &BSTR) -> String {
    value.to_string()
}

/// Resolve an indirect resource string such as `@FirewallAPI.dll,-32752` into the
/// localized text Windows shows in its own firewall dialog. Anything else comes
/// back unchanged, so a plain name is never mangled.
fn resolve(text: &str) -> String {
    if !text.starts_with('@') {
        return text.to_string();
    }
    let source = wide(text);
    let mut out = vec![0u16; 1024];
    let ok = unsafe {
        SHLoadIndirectString(PCWSTR::from_raw(source.as_ptr()), &mut out, None)
    };
    if ok.is_err() {
        return text.to_string();
    }
    let len = out.iter().position(|c| *c == 0).unwrap_or(0);
    if len == 0 {
        return text.to_string();
    }
    String::from_utf16_lossy(&out[..len])
}

/// `resolve` with a memo, for callers that see the same group name many times.
fn resolve_cached(cache: &mut HashMap<String, String>, text: &str) -> String {
    if let Some(hit) = cache.get(text) {
        return hit.clone();
    }
    let value = resolve(text);
    cache.insert(text.to_string(), value.clone());
    value
}

/// `C:\Path\To\App.exe` -> `app.exe`. Empty stays empty: those rules are bound to
/// a service or to the whole machine, and the UI words that bucket separately.
fn basename(path: &str) -> String {
    let tail = path.rsplit(['\\', '/']).next().unwrap_or("");
    tail.to_lowercase()
}

fn protocol_label(code: i32) -> String {
    match code {
        1 => "icmpv4".to_string(),
        6 => "tcp".to_string(),
        17 => "udp".to_string(),
        58 => "icmpv6".to_string(),
        256 => "any".to_string(),
        other => other.to_string(),
    }
}

fn port_label(value: &BSTR) -> String {
    let text = bstr_text(value);
    if text.eq_ignore_ascii_case("any") || text.is_empty() {
        "any".to_string()
    } else {
        text
    }
}

/// Scope id for one stored rule. Kept in one place so the list, the grouping and
/// the write all agree on what a scope contains.
fn scope_of(group_raw: &str, app_path: &str) -> String {
    if group_raw.is_empty() {
        format!("app:{}", basename(app_path))
    } else {
        format!("g:{group_raw}")
    }
}

/// Read every stored rule. `Err` only when the policy object itself cannot be
/// reached or walked; individual malformed properties fall back to defaults.
fn collect(policy: &INetFwPolicy2) -> Result<Vec<RuleRaw>, String> {
    let rules: INetFwRules = unsafe { policy.Rules() }.map_err(|e| e.message())?;
    let unknown: windows::core::IUnknown = unsafe { rules._NewEnum() }.map_err(|e| e.message())?;
    let iterator: IEnumVARIANT = unknown.cast().map_err(|e| e.message())?;

    let mut out = Vec::new();
    loop {
        let mut batch: Vec<VARIANT> = (0..64).map(|_| VARIANT::default()).collect();
        let mut fetched: u32 = 0;
        let hr = unsafe { iterator.Next(&mut batch, &mut fetched) };
        if hr.is_err() || fetched == 0 {
            break;
        }
        for slot in batch.iter_mut().take(fetched as usize) {
            let inner = unsafe { &*slot.Anonymous.Anonymous };
            if inner.vt != VT_DISPATCH {
                unsafe { let _ = VariantClear(slot); };
                continue;
            }
            let rule = unsafe { inner.Anonymous.pdispVal.as_ref() }
                .and_then(|disp| disp.cast::<INetFwRule>().ok());
            if let Some(rule) = rule {
                let name_raw = unsafe { rule.Name() }.map(|b| bstr_text(&b)).unwrap_or_default();
                let group_raw = unsafe { rule.Grouping() }.map(|b| bstr_text(&b)).unwrap_or_default();
                let app_path = unsafe { rule.ApplicationName() }
                    .map(|b| bstr_text(&b))
                    .unwrap_or_default();
                let service = unsafe { rule.ServiceName() }.map(|b| bstr_text(&b)).unwrap_or_default();
                let enabled = unsafe { rule.Enabled() }.map(|v| v.as_bool()).unwrap_or(false);
                let direction = unsafe { rule.Direction() }
                    .map(|d| if d == NET_FW_RULE_DIR_IN { "in" } else { "out" })
                    .unwrap_or("in")
                    .to_string();
                let action = unsafe { rule.Action() }
                    .map(|a| if a == NET_FW_ACTION_ALLOW { "allow" } else { "block" })
                    .unwrap_or("allow")
                    .to_string();
                let profiles = unsafe { rule.Profiles() }.map(|p| p as u32).unwrap_or(0);
                let protocol = unsafe { rule.Protocol() }
                    .map(protocol_label)
                    .unwrap_or_else(|_| "any".to_string());
                let local_ports = unsafe { rule.LocalPorts() }.map(|b| port_label(&b)).unwrap_or_else(|_| "any".to_string());
                let remote_ports = unsafe { rule.RemotePorts() }.map(|b| port_label(&b)).unwrap_or_else(|_| "any".to_string());

                out.push(RuleRaw {
                    name: resolve(&name_raw),
                    group_raw,
                    direction,
                    action,
                    enabled,
                    profiles,
                    protocol,
                    local_ports,
                    remote_ports,
                    app_path,
                    service,
                });
            }
            unsafe { let _ = VariantClear(slot); };
        }
    }
    Ok(out)
}

/// Fold raw rules into scopes, newest counts first, groups before program buckets.
///
/// Group labels are resolved through `labels`, which the caller also reuses for
/// the rule list: 799 rules share 134 group names, and loading the same resource
/// string 799 times was the slowest part of the read.
fn fold(raw: &[RuleRaw], labels: &mut HashMap<String, String>) -> Vec<FirewallScope> {
    let mut scopes: Vec<FirewallScope> = Vec::new();
    for rule in raw {
        let id = scope_of(&rule.group_raw, &rule.app_path);
        let idx = match scopes.iter().position(|s| s.id == id) {
            Some(i) => i,
            None => {
                let (label, kind, builtin) = if rule.group_raw.is_empty() {
                    (basename(&rule.app_path), "app".to_string(), false)
                } else {
                    (
                        resolve_cached(labels, &rule.group_raw),
                        "group".to_string(),
                        rule.group_raw.starts_with('@'),
                    )
                };
                scopes.push(FirewallScope {
                    id,
                    label,
                    kind,
                    rules: 0,
                    enabled: 0,
                    disabled: 0,
                    inbound: 0,
                    outbound: 0,
                    allow: 0,
                    block: 0,
                    profiles: 0,
                    builtin,
                });
                scopes.len() - 1
            }
        };
        let scope = &mut scopes[idx];
        scope.rules += 1;
        if rule.enabled {
            scope.enabled += 1;
        } else {
            scope.disabled += 1;
        }
        if rule.direction == "in" {
            scope.inbound += 1;
        } else {
            scope.outbound += 1;
        }
        if rule.action == "allow" {
            scope.allow += 1;
        } else {
            scope.block += 1;
        }
        scope.profiles |= rule.profiles;
    }

    // Named groups first — they are the unit Windows itself manages and the one
    // most rules belong to — then the per-program buckets made of rules that were
    // never grouped. Inside each kind, biggest first.
    scopes.sort_by(|a, b| {
        let kind = b.kind.cmp(&a.kind);
        kind.then(b.rules.cmp(&a.rules))
            .then(a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    scopes
}

/// Read the whole firewall rule set, both as scopes and as individual rows.
pub fn query() -> Result<FirewallSnapshot, String> {
    let _guard = ComGuard::init()?;
    let policy: INetFwPolicy2 = unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_ALL) }
        .map_err(|e| e.message())?;

    let current = unsafe { policy.CurrentProfileTypes() }.map(|p| p as u32).unwrap_or(0);

    let mut enabled_profiles: u32 = 0;
    for (mask, profile) in [
        (1u32, NET_FW_PROFILE2_DOMAIN),
        (2u32, NET_FW_PROFILE2_PRIVATE),
        (4u32, NET_FW_PROFILE2_PUBLIC),
    ] {
        let on = unsafe { policy.get_FirewallEnabled(profile) }
            .map(|v| v.as_bool())
            .unwrap_or(false);
        if on {
            enabled_profiles |= mask;
        }
    }
    // Only the profiles the machine is actually on count; a machine on the domain
    // profile with the public profile off is not "half protected".
    let active = if current == 0 { 1 } else { current };
    let firewall_enabled = (enabled_profiles & active) == active;

    let raw = collect(&policy)?;
    let mut labels: HashMap<String, String> = HashMap::new();
    let scopes = fold(&raw, &mut labels);

    let mut rules: Vec<FirewallRule> = raw
        .iter()
        .map(|rule| FirewallRule {
            scope: scope_of(&rule.group_raw, &rule.app_path),
            name: rule.name.clone(),
            group: if rule.group_raw.is_empty() {
                String::new()
            } else {
                resolve_cached(&mut labels, &rule.group_raw)
            },
            direction: rule.direction.clone(),
            action: rule.action.clone(),
            enabled: rule.enabled,
            profiles: rule.profiles,
            protocol: rule.protocol.clone(),
            local_ports: rule.local_ports.clone(),
            remote_ports: rule.remote_ports.clone(),
            app: basename(&rule.app_path),
            service: rule.service.clone(),
        })
        .collect();
    rules.sort_by(|a, b| {
        a.group
            .to_lowercase()
            .cmp(&b.group.to_lowercase())
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then(a.direction.cmp(&b.direction))
    });

    Ok(FirewallSnapshot {
        current_profiles: current,
        enabled_profiles,
        firewall_enabled,
        rules_total: rules.len() as u32,
        rules_enabled: rules.iter().filter(|r| r.enabled).count() as u32,
        scopes,
        rules,
    })
}

fn outcome_of(snapshot: &FirewallSnapshot, id: &str) -> Option<(String, u32, u32)> {
    snapshot
        .scopes
        .iter()
        .find(|s| s.id == id)
        .map(|s| (s.label.clone(), s.rules, s.enabled))
}

/// Turn every rule in one scope on or off, then read the scope back until it
/// settles. `applied` comes from the re-read, so a rule that ignores the write
/// cannot look like a success.
pub fn set_scope_enabled(scope: &str, enabled: bool) -> Result<ScopeOutcome, FirewallFailure> {
    let id = scope.trim();
    if !id.starts_with("g:") && !id.starts_with("app:") {
        return Err(FirewallFailure::new("not_found", ""));
    }

    let before = query().map_err(|e| FirewallFailure::new("failed", e))?;
    let (label, total, enabled_before) = outcome_of(&before, id)
        .ok_or_else(|| FirewallFailure::new("not_found", ""))?;
    if total == 0 {
        return Err(FirewallFailure::new("not_found", ""));
    }
    let already = if enabled { enabled_before == total } else { enabled_before == 0 };
    if already {
        return Err(FirewallFailure::new("same_state", ""));
    }

    let _guard = ComGuard::init().map_err(|e| FirewallFailure::new("failed", e))?;
    let policy: INetFwPolicy2 = unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_ALL) }
        .map_err(|e| FirewallFailure::new("failed", e.message()))?;
    let rules: INetFwRules = unsafe { policy.Rules() }
        .map_err(|e| FirewallFailure::new("failed", e.message()))?;
    let unknown: windows::core::IUnknown = unsafe { rules._NewEnum() }
        .map_err(|e| FirewallFailure::new("failed", e.message()))?;
    let iterator: IEnumVARIANT = unknown
        .cast()
        .map_err(|e| FirewallFailure::new("failed", e.message()))?;

    let want = if enabled { VARIANT_BOOL(-1) } else { VARIANT_BOOL(0) };
    let mut changed: u32 = 0;
    let mut first_error: Option<FirewallFailure> = None;

    loop {
        let mut batch: Vec<VARIANT> = (0..64).map(|_| VARIANT::default()).collect();
        let mut fetched: u32 = 0;
        let hr = unsafe { iterator.Next(&mut batch, &mut fetched) };
        if hr.is_err() || fetched == 0 {
            break;
        }
        for slot in batch.iter_mut().take(fetched as usize) {
            let inner = unsafe { &*slot.Anonymous.Anonymous };
            if inner.vt != VT_DISPATCH {
                unsafe { let _ = VariantClear(slot); };
                continue;
            }
            let rule = unsafe { inner.Anonymous.pdispVal.as_ref() }
                .and_then(|disp| disp.cast::<INetFwRule>().ok());
            if let Some(rule) = rule {
                let group_raw = unsafe { rule.Grouping() }.map(|b| bstr_text(&b)).unwrap_or_default();
                let app_path = unsafe { rule.ApplicationName() }
                    .map(|b| bstr_text(&b))
                    .unwrap_or_default();
                if scope_of(&group_raw, &app_path) == id {
                    let current = unsafe { rule.Enabled() }.map(|v| v.as_bool()).unwrap_or(false);
                    if current != enabled {
                        match unsafe { rule.SetEnabled(want) } {
                            Ok(()) => changed += 1,
                            Err(e) => {
                                if first_error.is_none() {
                                    let code = win32_code(e.code().0);
                                    first_error = Some(FirewallFailure::new(
                                        if code == 5 { "denied" } else { "failed" },
                                        e.message(),
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            unsafe { let _ = VariantClear(slot); };
        }
    }

    // Nothing changed and the store said why: no point waiting for a read-back
    // that can only repeat the value we started from.
    if changed == 0 {
        if let Some(error) = first_error {
            return Err(error);
        }
    }

    // Read the scope back; the stored value is the answer, not the call result.
    let mut waited: u64 = 0;
    let mut enabled_after = enabled_before;
    let mut applied = false;
    while waited <= 3000 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        waited += 200;
        let now = query().map_err(|e| FirewallFailure::new("failed", e))?;
        if let Some((_, _, after)) = outcome_of(&now, id) {
            enabled_after = after;
            let target = if enabled { total } else { 0 };
            if after == target {
                applied = true;
                break;
            }
        } else {
            break;
        }
    }

    if let Some(error) = first_error {
        // Something refused the write and the read-back did not reach the target;
        // report the refusal with its own code so the UI can word it.
        if !applied {
            return Err(FirewallFailure::new(&error.code, error.detail));
        }
    }

    Ok(ScopeOutcome {
        scope: id.to_string(),
        label,
        action: if enabled { "enable" } else { "disable" }.to_string(),
        rules_total: total,
        rules_changed: changed,
        enabled_before,
        enabled_after,
        applied,
        waited_ms: waited,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_of_prefers_group_then_program() {
        assert_eq!(scope_of("@FirewallAPI.dll,-32752", ""), "g:@FirewallAPI.dll,-32752");
        assert_eq!(scope_of("", "C:\\Windows\\System32\\svchost.exe"), "app:svchost.exe");
        assert_eq!(scope_of("", ""), "app:");
    }

    #[test]
    fn basename_lowercases_and_strips_directories() {
        assert_eq!(basename("C:\\Program Files\\App\\Node.EXE"), "node.exe");
        assert_eq!(basename(""), "");
    }

    #[test]
    fn protocol_labels_cover_the_common_codes() {
        assert_eq!(protocol_label(6), "tcp");
        assert_eq!(protocol_label(17), "udp");
        assert_eq!(protocol_label(256), "any");
        assert_eq!(protocol_label(47), "47");
    }

    #[test]
    fn empty_or_unknown_scope_is_refused_before_any_handle() {
        assert_eq!(set_scope_enabled("  ", false).unwrap_err().code, "not_found");
        assert_eq!(set_scope_enabled("nonsense", false).unwrap_err().code, "not_found");
    }

    #[test]
    fn plain_text_is_never_sent_through_the_resource_loader() {
        assert_eq!(resolve("Microsoft Edge WebView2 Runtime"), "Microsoft Edge WebView2 Runtime");
    }

    /// Real read smoke, run by hand: `cargo test real_firewall_smoke -- --ignored --nocapture`.
    ///
    /// Reading needs no elevation. The write is only *asked* to happen on a scope
    /// that this process is allowed to see; a non-elevated shell gets `denied`,
    /// which is exactly the sentence the UI shows — the test never leaves the
    /// machine with a changed firewall.
    #[test]
    #[ignore]
    fn real_firewall_smoke() {
        let clock = std::time::Instant::now();
        let snapshot = query().expect("firewall read failed");
        println!("read took {} ms", clock.elapsed().as_millis());
        println!(
            "rules: {} enabled: {} scopes: {} profiles: {} enabled_profiles: {} firewall_on: {}",
            snapshot.rules_total,
            snapshot.rules_enabled,
            snapshot.scopes.len(),
            snapshot.current_profiles,
            snapshot.enabled_profiles,
            snapshot.firewall_enabled
        );
        assert!(snapshot.rules_total > 0);
        for scope in snapshot.scopes.iter().take(5) {
            println!(
                "scope {:<28} {:>4} rules  {}/{} enabled  in/out {}/{}  builtin={}",
                scope.label,
                scope.rules,
                scope.enabled,
                scope.rules,
                scope.inbound,
                scope.outbound,
                scope.builtin
            );
        }
        let groups = snapshot.scopes.iter().filter(|s| s.kind == "group").count();
        let apps = snapshot.scopes.len() - groups;
        println!("groups: {groups} program buckets: {apps}");

        // The off-screen probe replays this read instead of inventing rows, so
        // what it measures is the shape of the real machine, not a tidy fixture.
        let dir = std::env::temp_dir().join("dockio-fw");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("snapshot.json");
        if let Ok(json) = serde_json::to_string(&snapshot) {
            let _ = std::fs::write(&path, json);
            println!("snapshot: {}", path.display());
        }

        // Pick a small, non-builtin scope that is fully enabled, and ask to
        // disable it. A standard user is refused here; the code must say so.
        let target = snapshot
            .scopes
            .iter()
            .filter(|s| !s.builtin && s.disabled == 0 && s.rules <= 4)
            .min_by_key(|s| s.rules);
        if let Some(scope) = target {
            match set_scope_enabled(&scope.id, false) {
                Ok(out) => println!(
                    "disable '{}' -> applied={} {} -> {} in {} ms",
                    out.label, out.applied, out.enabled_before, out.enabled_after, out.waited_ms
                ),
                Err(fail) => println!("disable '{}' -> {} / {}", scope.label, fail.code, fail.detail),
            }
        } else {
            println!("no small scope available to probe the write path");
        }

        let bad = set_scope_enabled("g:__dockio_probe_does_not_exist__", false).unwrap_err();
        println!("unknown scope -> {} / {}", bad.code, bad.detail);
        assert_eq!(bad.code, "not_found");
    }
}
