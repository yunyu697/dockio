// Notification rule engine for the traffic monitor. Evaluates real capture
// rates and flow facts; no synthetic numbers are produced.

use super::settings::{Favorites, NotifySettings, NOTIFY_LOG_LIMIT};
use serde::Serialize;
use std::collections::{HashSet, VecDeque};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DistributionRow {
    pub name: String,
    pub bytes: u64,
    pub share: f64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifyEvent {
    pub id: String,
    pub seq: u64,
    /// "threshold" | "nearThreshold" | "blacklist" | "favorite" | "newProtocol"
    pub kind: String,
    pub enhanced: bool,
    pub timestamp_ms: u64,
    pub read: bool,
    // threshold / nearThreshold payload
    pub threshold_value: f64,
    pub observed_value: f64,
    pub threshold_unit: String,
    /// "in" / "out" for nearThreshold, empty otherwise.
    pub direction: String,
    pub hosts: Vec<DistributionRow>,
    pub services: Vec<DistributionRow>,
    // favorite
    /// "host" | "service" | "program"
    pub favorite_kind: String,
    pub favorite_name: String,
    // shared connection facts
    pub connection_id: String,
    pub bytes: u64,
    pub remote_ip: String,
    pub remote_port: u16,
    pub service: String,
    pub program: String,
}

#[derive(Debug, Clone, Default)]
pub struct NotifyFlow {
    pub id: String,
    pub host: String,
    pub service: String,
    pub program: String,
    pub remote_ip: String,
    pub remote_port: u16,
    pub bytes: u64,
    pub blacklisted: bool,
}

#[derive(Debug, Clone, Default)]
pub struct NotifyInput {
    pub timestamp_ms: u64,
    /// Interval covered by the byte / packet counters below.
    pub elapsed_ms: u64,
    pub in_bytes: u64,
    pub out_bytes: u64,
    pub in_packets: u64,
    pub out_packets: u64,
    /// All flows seen so far in this session (accumulated bytes).
    pub flows: Vec<NotifyFlow>,
    /// Distribution at trigger time, by total bytes.
    pub hosts: Vec<DistributionRow>,
    pub services: Vec<DistributionRow>,
}

#[derive(Debug, Default)]
pub struct NotifyState {
    events: VecDeque<NotifyEvent>,
    seq: u64,
    threshold_above: bool,
    near_in: bool,
    near_out: bool,
    seen_favorites: HashSet<String>,
    seen_blacklist: HashSet<String>,
    seen_services: HashSet<String>,
    last_rule: Option<(bool, String, f64)>,
}

impl NotifyState {
    /// Called when a new capture / offline analysis session starts: the log
    /// and all per-session dedup state belong to that session.
    pub fn reset_session(&mut self) {
        *self = NotifyState::default();
    }

    pub fn events(&self) -> Vec<NotifyEvent> {
        self.events.iter().cloned().collect()
    }

    pub fn clear_log(&mut self) {
        self.events.clear();
    }

    pub fn mark_read(&mut self, id: Option<&str>) {
        match id {
            Some(id) => {
                for ev in &mut self.events {
                    if ev.id == id {
                        ev.read = true;
                    }
                }
            }
            None => {
                for ev in &mut self.events {
                    ev.read = true;
                }
            }
        }
    }

    fn push_event(&mut self, mut ev: NotifyEvent, timestamp_ms: u64) {
        self.seq = self.seq.saturating_add(1);
        ev.seq = self.seq;
        ev.id = format!("n{}", self.seq);
        ev.timestamp_ms = timestamp_ms;
        ev.read = false;
        self.events.push_front(ev);
        while self.events.len() > NOTIFY_LOG_LIMIT {
            self.events.pop_back();
        }
    }

    /// Evaluates all rules for one capture tick / offline second bucket.
    pub fn evaluate(
        &mut self,
        settings: &NotifySettings,
        favorites: &Favorites,
        input: &NotifyInput,
    ) -> bool {
        let before = self.seq;
        let now = input.timestamp_ms;
        let sig = (
            settings.threshold_enabled,
            settings.threshold_unit.clone(),
            settings.threshold_value,
        );
        if self.last_rule.as_ref() != Some(&sig) {
            self.last_rule = Some(sig);
            self.threshold_above = false;
            self.near_in = false;
            self.near_out = false;
        }

        // 1. Data threshold (total rate) + near-threshold (inbound/outbound).
        if settings.threshold_enabled && settings.threshold_value > 0.0 && input.elapsed_ms > 0 {
            let ms = input.elapsed_ms as f64;
            let bytes_per_sec = |bytes: u64| -> f64 { bytes as f64 * 1000.0 / ms };
            let bits_per_sec = |bytes: u64| -> f64 { bytes as f64 * 8000.0 / ms };
            let packets_per_sec = |packets: u64| -> f64 { packets as f64 * 1000.0 / ms };
            let (total, in_v, out_v) = match settings.threshold_unit.as_str() {
                "bits" => (
                    bits_per_sec(input.in_bytes.saturating_add(input.out_bytes)),
                    bits_per_sec(input.in_bytes),
                    bits_per_sec(input.out_bytes),
                ),
                "bytes" => (
                    bytes_per_sec(input.in_bytes.saturating_add(input.out_bytes)),
                    bytes_per_sec(input.in_bytes),
                    bytes_per_sec(input.out_bytes),
                ),
                _ => (
                    packets_per_sec(input.in_packets.saturating_add(input.out_packets)),
                    packets_per_sec(input.in_packets),
                    packets_per_sec(input.out_packets),
                ),
            };
            let thr = settings.threshold_value;
            if total > thr {
                if !self.threshold_above {
                    self.push_event(
                        NotifyEvent {
                            kind: "threshold".to_string(),
                            enhanced: true,
                            threshold_value: thr,
                            observed_value: total,
                            threshold_unit: settings.threshold_unit.clone(),
                            hosts: input.hosts.clone(),
                            services: input.services.clone(),
                            ..Default::default()
                        },
                        now,
                    );
                }
                self.threshold_above = true;
            } else {
                self.threshold_above = false;
            }
            let near = thr * 0.8;
            if in_v >= near && in_v < thr {
                if !self.near_in {
                    self.push_event(
                        NotifyEvent {
                            kind: "nearThreshold".to_string(),
                            enhanced: true,
                            threshold_value: thr,
                            observed_value: in_v,
                            threshold_unit: settings.threshold_unit.clone(),
                            direction: "in".to_string(),
                            ..Default::default()
                        },
                        now,
                    );
                }
                self.near_in = true;
            } else {
                self.near_in = false;
            }
            if out_v >= near && out_v < thr {
                if !self.near_out {
                    self.push_event(
                        NotifyEvent {
                            kind: "nearThreshold".to_string(),
                            enhanced: true,
                            threshold_value: thr,
                            observed_value: out_v,
                            threshold_unit: settings.threshold_unit.clone(),
                            direction: "out".to_string(),
                            ..Default::default()
                        },
                        now,
                    );
                }
                self.near_out = true;
            } else {
                self.near_out = false;
            }
        }

        // 2. Favorites with traffic.
        if settings.favorites_enabled {
            for f in &input.flows {
                if f.bytes == 0 {
                    continue;
                }
                if favorites.hosts.iter().any(|h| h.eq_ignore_ascii_case(&f.host))
                    && self.seen_favorites.insert(format!("host:{}", f.host.to_ascii_lowercase()))
                {
                    self.push_event(
                        NotifyEvent {
                            kind: "favorite".to_string(),
                            favorite_kind: "host".to_string(),
                            favorite_name: f.host.clone(),
                            connection_id: f.id.clone(),
                            bytes: f.bytes,
                            remote_ip: f.remote_ip.clone(),
                            remote_port: f.remote_port,
                            service: f.service.clone(),
                            program: f.program.clone(),
                            ..Default::default()
                        },
                        now,
                    );
                }
                if f.service != "-"
                    && !f.service.is_empty()
                    && favorites
                        .services
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(&f.service))
                    && self
                        .seen_favorites
                        .insert(format!("service:{}", f.service.to_ascii_lowercase()))
                {
                    self.push_event(
                        NotifyEvent {
                            kind: "favorite".to_string(),
                            favorite_kind: "service".to_string(),
                            favorite_name: f.service.clone(),
                            connection_id: f.id.clone(),
                            bytes: f.bytes,
                            remote_ip: f.remote_ip.clone(),
                            remote_port: f.remote_port,
                            service: f.service.clone(),
                            program: f.program.clone(),
                            ..Default::default()
                        },
                        now,
                    );
                }
                if f.program != "-"
                    && f.program != "?"
                    && !f.program.is_empty()
                    && favorites
                        .programs
                        .iter()
                        .any(|p| p.eq_ignore_ascii_case(&f.program))
                    && self
                        .seen_favorites
                        .insert(format!("program:{}", f.program.to_ascii_lowercase()))
                {
                    self.push_event(
                        NotifyEvent {
                            kind: "favorite".to_string(),
                            favorite_kind: "program".to_string(),
                            favorite_name: f.program.clone(),
                            connection_id: f.id.clone(),
                            bytes: f.bytes,
                            remote_ip: f.remote_ip.clone(),
                            remote_port: f.remote_port,
                            service: f.service.clone(),
                            program: f.program.clone(),
                            ..Default::default()
                        },
                        now,
                    );
                }
            }
        }

        // 3. Blacklisted IP with traffic (dedup per remote address per session).
        if settings.blacklist_enabled {
            for f in &input.flows {
                if f.bytes == 0 || !f.blacklisted {
                    continue;
                }
                if self.seen_blacklist.insert(f.remote_ip.clone()) {
                    self.push_event(
                        NotifyEvent {
                            kind: "blacklist".to_string(),
                            connection_id: f.id.clone(),
                            bytes: f.bytes,
                            remote_ip: f.remote_ip.clone(),
                            remote_port: f.remote_port,
                            service: f.service.clone(),
                            program: f.program.clone(),
                            ..Default::default()
                        },
                        now,
                    );
                }
            }
        }

        // 4. New application protocol observed in this session (enhanced).
        for f in &input.flows {
            if f.service.is_empty() || f.service == "-" {
                continue;
            }
            if self.seen_services.insert(f.service.clone()) {
                self.push_event(
                    NotifyEvent {
                        kind: "newProtocol".to_string(),
                        enhanced: true,
                        connection_id: f.id.clone(),
                        bytes: f.bytes,
                        remote_ip: f.remote_ip.clone(),
                        remote_port: f.remote_port,
                        service: f.service.clone(),
                        program: f.program.clone(),
                        ..Default::default()
                    },
                    now,
                );
            }
        }

        self.seq != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(elapsed_ms: u64, in_b: u64, out_b: u64) -> NotifyInput {
        NotifyInput {
            timestamp_ms: 1_000,
            elapsed_ms,
            in_bytes: in_b,
            out_bytes: out_b,
            ..Default::default()
        }
    }

    fn flow(id: &str, host: &str, service: &str, program: &str, bytes: u64) -> NotifyFlow {
        NotifyFlow {
            id: id.to_string(),
            host: host.to_string(),
            service: service.to_string(),
            program: program.to_string(),
            remote_ip: host.to_string(),
            remote_port: 443,
            bytes,
            blacklisted: false,
        }
    }

    #[test]
    fn threshold_triggers_on_crossing_once_and_expands_distributions() {
        let mut settings = NotifySettings::default();
        settings.threshold_enabled = true;
        settings.threshold_unit = "bytes".to_string();
        settings.threshold_value = 1000.0;
        let mut state = NotifyState::default();
        let mut i = input(1000, 600, 600); // 1200 B/s > 1000
        i.hosts = vec![DistributionRow {
            name: "example.com".into(),
            bytes: 1200,
            share: 100.0,
        }];
        i.services = vec![DistributionRow {
            name: "HTTPS".into(),
            bytes: 1200,
            share: 100.0,
        }];
        assert!(state.evaluate(&settings, &Favorites::default(), &i));
        let events = state.events();
        assert_eq!(events.len(), 1);
        let ev = &events[0];
        assert_eq!(ev.kind, "threshold");
        assert!(ev.enhanced);
        assert_eq!(ev.threshold_value, 1000.0);
        assert_eq!(ev.observed_value, 1200.0);
        assert_eq!(ev.threshold_unit, "bytes");
        assert_eq!(ev.hosts.len(), 1);
        assert_eq!(ev.services[0].name, "HTTPS");
        assert!(!ev.read);

        // Still above: no duplicate.
        assert!(!state.evaluate(&settings, &Favorites::default(), &i));
        assert_eq!(state.events().len(), 1);
        // Drop below, then cross again: fires again.
        let low = input(1000, 100, 100);
        assert!(!state.evaluate(&settings, &Favorites::default(), &low));
        assert!(state.evaluate(&settings, &Favorites::default(), &i));
        assert_eq!(state.events().len(), 2);
        assert!(state.events()[0].seq > state.events()[1].seq);
    }

    #[test]
    fn threshold_unit_conversion_covers_bits_and_packets() {
        let mut settings = NotifySettings::default();
        settings.threshold_enabled = true;
        settings.threshold_unit = "bits".to_string();
        settings.threshold_value = 8000.0; // 8000 bits/s
        let mut state = NotifyState::default();
        // 2000 bytes in 1s = 16000 bits/s
        let i = input(1000, 2000, 0);
        assert!(state.evaluate(&settings, &Favorites::default(), &i));
        assert_eq!(state.events()[0].observed_value, 16000.0);
        assert_eq!(state.events()[0].threshold_unit, "bits");

        let mut settings = NotifySettings::default();
        settings.threshold_enabled = true;
        settings.threshold_unit = "packets".to_string();
        settings.threshold_value = 100.0;
        let mut state = NotifyState::default();
        let mut i = input(1000, 0, 0);
        i.in_packets = 80;
        i.out_packets = 30;
        assert!(state.evaluate(&settings, &Favorites::default(), &i));
        let thr = state
            .events()
            .into_iter()
            .find(|e| e.kind == "threshold")
            .expect("threshold event");
        assert_eq!(thr.observed_value, 110.0);
        assert_eq!(thr.threshold_unit, "packets");
        // 80 packets/s in is 80% of the 100 packets/s threshold: near-threshold fires.
        let near = state
            .events()
            .into_iter()
            .find(|e| e.kind == "nearThreshold")
            .expect("near threshold event");
        assert_eq!(near.observed_value, 80.0);
        assert_eq!(near.direction, "in");
        assert!(near.enhanced);
        // Under threshold does not fire.
        let mut settings = NotifySettings::default();
        settings.threshold_enabled = false;
        let mut state = NotifyState::default();
        assert!(!state.evaluate(&settings, &Favorites::default(), &i));
    }

    #[test]
    fn near_threshold_fires_for_direction_below_full_threshold() {
        let mut settings = NotifySettings::default();
        settings.threshold_enabled = true;
        settings.threshold_unit = "bytes".to_string();
        settings.threshold_value = 1000.0;
        let mut state = NotifyState::default();
        // outbound 900 B/s (>=80%, <100%), inbound 50 B/s, total 950 <= 1000
        let i = input(1000, 50, 900);
        assert!(state.evaluate(&settings, &Favorites::default(), &i));
        let events = state.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "nearThreshold");
        assert!(events[0].enhanced);
        assert_eq!(events[0].direction, "out");
        assert_eq!(events[0].observed_value, 900.0);
        assert!(!state.evaluate(&settings, &Favorites::default(), &i));
        assert_eq!(state.events().len(), 1);
    }

    #[test]
    fn changing_threshold_settings_resets_latches() {
        let mut settings = NotifySettings::default();
        settings.threshold_enabled = true;
        settings.threshold_unit = "bytes".to_string();
        settings.threshold_value = 1000.0;
        let mut state = NotifyState::default();
        let i = input(1000, 600, 600); // 1200 B/s
        assert!(state.evaluate(&settings, &Favorites::default(), &i));
        assert!(!state.evaluate(&settings, &Favorites::default(), &i));
        // Raise threshold above current: latch resets, no event.
        settings.threshold_value = 2000.0;
        assert!(!state.evaluate(&settings, &Favorites::default(), &i));
        // Lower back below current: crossing again must produce a new event.
        settings.threshold_value = 1000.0;
        assert!(state.evaluate(&settings, &Favorites::default(), &i));
        assert_eq!(state.events().len(), 2);
    }

    #[test]
    fn favorites_fire_once_per_favorite_key_and_respect_switch() {
        let settings = NotifySettings {
            favorites_enabled: true,
            ..Default::default()
        };
        let favorites = Favorites {
            hosts: vec!["example.com".into()],
            services: vec!["HTTPS".into()],
            programs: vec!["chrome.exe".into()],
        };
        let mut state = NotifyState::default();
        let mut i = input(1000, 10, 10);
        i.flows = vec![flow(
            "c1",
            "example.com",
            "HTTPS",
            "chrome.exe",
            2048,
        )];
        assert!(state.evaluate(&settings, &favorites, &i));
        let favs: Vec<_> = state
            .events()
            .into_iter()
            .filter(|e| e.kind == "favorite")
            .collect();
        assert_eq!(favs.len(), 3);
        let kinds: Vec<_> = favs.iter().map(|e| e.favorite_kind.as_str()).collect();
        assert!(kinds.contains(&"host"));
        assert!(kinds.contains(&"service"));
        assert!(kinds.contains(&"program"));
        assert!(favs.iter().all(|e| e.bytes == 2048 && e.connection_id == "c1"));
        // Second tick with same flows: nothing new.
        assert!(!state.evaluate(&settings, &favorites, &i));
        // Rule off: no favorite events at all (newProtocol may still fire).
        let off = NotifySettings::default();
        let mut state = NotifyState::default();
        state.evaluate(&off, &favorites, &i);
        assert!(!state.events().iter().any(|e| e.kind == "favorite"));
        // Unknown program "?" is never matched as a favorite.
        let mut i2 = input(1000, 1, 1);
        i2.flows = vec![flow("c2", "other.test", "DNS", "?", 12)];
        let mut s2 = NotifyState::default();
        s2.evaluate(&off, &favorites, &i2);
        assert!(!s2.events().iter().any(|e| e.kind == "favorite"));
    }

    #[test]
    fn blacklist_fires_once_per_remote_ip_with_real_connection() {
        let settings = NotifySettings {
            blacklist_enabled: true,
            ..Default::default()
        };
        let mut state = NotifyState::default();
        let mut i = input(1000, 1000, 500);
        let mut f1 = flow("c1", "185.220.101.4", "HTTPS", "-", 1500);
        f1.blacklisted = true;
        let mut f2 = flow("c2", "185.220.101.4", "HTTP", "-", 500);
        f2.blacklisted = true;
        let mut f3 = flow("c3", "93.184.216.34", "HTTPS", "-", 999);
        f3.blacklisted = false;
        i.flows = vec![f1, f2, f3];
        assert!(state.evaluate(&settings, &Favorites::default(), &i));
        let events: Vec<_> = state
            .events()
            .into_iter()
            .filter(|e| e.kind == "blacklist")
            .collect();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].remote_ip, "185.220.101.4");
        assert_eq!(events[0].connection_id, "c1");
        assert_eq!(events[0].bytes, 1500);
        assert!(!events[0].enhanced);
        assert!(!state.evaluate(&settings, &Favorites::default(), &i));
    }

    #[test]
    fn new_protocol_fires_once_per_service_and_marks_enhanced() {
        let settings = NotifySettings::default();
        let mut state = NotifyState::default();
        let mut i = input(1000, 100, 100);
        i.flows = vec![
            flow("c1", "a.test", "HTTPS", "chrome.exe", 100),
            flow("c2", "b.test", "SSH", "code.exe", 50),
            flow("c3", "c.test", "-", "-", 10),
        ];
        assert!(state.evaluate(&settings, &Favorites::default(), &i));
        let evs: Vec<_> = state
            .events()
            .into_iter()
            .filter(|e| e.kind == "newProtocol")
            .collect();
        let names: Vec<_> = evs.iter().map(|e| e.service.as_str()).collect();
        assert!(names.contains(&"HTTPS"));
        assert!(names.contains(&"SSH"));
        assert_eq!(evs.len(), 2);
        assert!(evs.iter().all(|e| e.enhanced));
        assert!(!state.evaluate(&settings, &Favorites::default(), &i));
    }

    #[test]
    fn notification_log_keeps_latest_30_newest_first_and_marks_read_or_clears() {
        let settings = NotifySettings::default();
        let mut state = NotifyState::default();
        let mut i = input(1000, 100, 100);
        i.flows = (0..35)
            .map(|n| flow(&format!("c{n}"), "h.test", &format!("SVC{n}"), "-", 1))
            .collect();
        assert!(state.evaluate(&settings, &Favorites::default(), &i));
        let events = state.events();
        assert_eq!(events.len(), 30);
        assert_eq!(events[0].seq, 35, "newest first");
        assert_eq!(events[29].seq, 6, "oldest kept is #6");
        assert!(events.iter().all(|e| !e.read));

        let target = events[2].id.clone();
        state.mark_read(Some(&target));
        let events = state.events();
        assert!(events[2].read);
        assert!(!events[0].read);
        state.mark_read(None);
        assert!(state.events().iter().all(|e| e.read));
        state.clear_log();
        assert!(state.events().is_empty());

        // Same session after clear_log: dedup state still suppresses repeats.
        assert!(!state.evaluate(&settings, &Favorites::default(), &i));
        assert!(state.events().is_empty());

        // New session resets log and dedup state.
        state.reset_session();
        assert!(state.events().is_empty());
        assert!(state.evaluate(&settings, &Favorites::default(), &i));
        assert_eq!(state.events().len(), 30);
    }
}
