use crate::core::config::RuleConfig;

/// Outcome of evaluating a rule against a current metric value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleVerdict {
    /// Metric is below threshold; nothing to do.
    Idle,
    /// Threshold exceeded; rule action should run.
    Triggered,
}

/// Evaluate a size-based rule. Time-based rules are evaluated by the scheduler.
pub fn evaluate_size_rule(rule: &RuleConfig, current_bytes: i64) -> RuleVerdict {
    let Some(threshold) = rule.threshold_bytes else {
        return RuleVerdict::Idle;
    };
    if current_bytes >= threshold {
        RuleVerdict::Triggered
    } else {
        RuleVerdict::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::RuleConfig;

    fn rule(threshold: i64) -> RuleConfig {
        RuleConfig {
            id: "test".into(),
            enabled: true,
            target: "recycle_bin".into(),
            threshold_bytes: Some(threshold),
            schedule: None,
            action: "auto_execute".into(),
            path: None,
            older_days: None,
            junk_scope: None,
            junk_exclude: None,
        }
    }

    #[test]
    fn triggers_when_over_threshold() {
        assert_eq!(evaluate_size_rule(&rule(2048), 4096), RuleVerdict::Triggered);
        assert_eq!(evaluate_size_rule(&rule(2048), 1024), RuleVerdict::Idle);
    }
}
