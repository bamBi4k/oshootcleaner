//! Pure analysis helpers. Platform APIs provide the raw snapshots.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnusedAppSnapshot {
    pub package_name: String,
    pub label: String,
    pub last_used_ms: u64,
    pub is_system_app: bool,
    pub is_updated_system_app: bool,
    pub has_launcher_activity: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnusedAppResult {
    pub package_name: String,
    pub label: String,
    pub last_used_ms: u64,
}

pub const MIN_VALID_USAGE_TIMESTAMP_MS: u64 = 1_262_304_000_000;
pub const FUTURE_TIMESTAMP_TOLERANCE_MS: u64 = 60_000;
pub const DAY_MS: u64 = 86_400_000;

/// Applies the same eligibility rules as the Kotlin usage-stats scanner.
/// Android remains responsible for querying the yearly UsageStats aggregate.
pub fn select_unused_apps(
    apps: &[UnusedAppSnapshot],
    own_package: &str,
    now_ms: u64,
    threshold_days: u32,
) -> Vec<UnusedAppResult> {
    let cutoff = now_ms.saturating_sub(u64::from(threshold_days).saturating_mul(DAY_MS));
    let mut output = Vec::with_capacity(apps.len());
    for app in apps {
        if app.package_name == own_package {
            continue;
        }
        if app.is_system_app && !app.is_updated_system_app {
            continue;
        }
        if !app.has_launcher_activity {
            continue;
        }
        if app.last_used_ms < MIN_VALID_USAGE_TIMESTAMP_MS {
            continue;
        }
        if app.last_used_ms > now_ms.saturating_add(FUTURE_TIMESTAMP_TOLERANCE_MS) {
            continue;
        }
        if app.last_used_ms >= cutoff {
            continue;
        }
        output.push(UnusedAppResult {
            package_name: app.package_name.clone(),
            label: app.label.clone(),
            last_used_ms: app.last_used_ms,
        });
    }
    output.sort_by(|a, b| {
        a.last_used_ms
            .cmp(&b.last_used_ms)
            .then_with(|| a.package_name.cmp(&b.package_name))
    });
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(package: &str, timestamp: u64) -> UnusedAppSnapshot {
        UnusedAppSnapshot {
            package_name: package.into(),
            label: package.into(),
            last_used_ms: timestamp,
            is_system_app: false,
            is_updated_system_app: false,
            has_launcher_activity: true,
        }
    }

    #[test]
    fn unused_apps_obey_history_and_launcher_rules() {
        let now = 1_800_000_000_000;
        let old = now - 100 * DAY_MS;
        let mut no_launcher = app("no.launcher", old);
        no_launcher.has_launcher_activity = false;
        let mut base_system = app("system.app", old);
        base_system.is_system_app = true;
        let mut updated_system = app("updated.system", old);
        updated_system.is_system_app = true;
        updated_system.is_updated_system_app = true;
        let result = select_unused_apps(
            &[
                app("old.app", old),
                app("recent.app", now - 2 * DAY_MS),
                app("own.app", old),
                no_launcher,
                base_system,
                updated_system,
                app("placeholder.app", 1_000),
                app("future.app", now + 90_000),
            ],
            "own.app",
            now,
            60,
        );
        assert_eq!(
            result
                .iter()
                .map(|a| a.package_name.as_str())
                .collect::<Vec<_>>(),
            vec!["old.app", "updated.system"]
        );
    }
}
