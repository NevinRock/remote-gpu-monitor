use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::AppConfig;

pub const INTERVALS: [u32; 4] = [30, 60, 120, 300];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryLevel {
    Normal,
    Warning,
    Critical,
}

pub fn memory_level(percent: f64) -> MemoryLevel {
    if percent >= 90.0 {
        MemoryLevel::Critical
    } else if percent >= 80.0 {
        MemoryLevel::Warning
    } else {
        MemoryLevel::Normal
    }
}

pub fn interval_for(config: &AppConfig, on_battery: Option<bool>) -> u32 {
    let base = if INTERVALS.contains(&config.refresh_interval) {
        config.refresh_interval
    } else {
        60
    };
    let battery = if INTERVALS.contains(&config.battery_interval) {
        config.battery_interval
    } else {
        300
    };
    if config.power_aware && on_battery == Some(true) {
        battery
    } else {
        base
    }
}

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn is_stale(
    last_success_at: Option<u64>,
    failed: bool,
    interval_sec: u32,
    now_ms: Option<u64>,
) -> bool {
    let Some(last) = last_success_at else {
        return false;
    };
    let now = now_ms.unwrap_or_else(now_epoch_ms);
    let max_age_ms = 90_000u64.max((interval_sec as u64) * 2_500);
    failed || now.saturating_sub(last) > max_age_ms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_levels() {
        assert_eq!(memory_level(79.9), MemoryLevel::Normal);
        assert_eq!(memory_level(80.0), MemoryLevel::Warning);
        assert_eq!(memory_level(89.9), MemoryLevel::Warning);
        assert_eq!(memory_level(90.0), MemoryLevel::Critical);
    }

    #[test]
    fn intervals_and_staleness() {
        let cfg = AppConfig::single("Test", "box", "");
        assert_eq!(interval_for(&cfg, Some(false)), 60);
        assert_eq!(interval_for(&cfg, Some(true)), 300);
        assert_eq!(interval_for(&cfg, None), 60);

        let mut fixed = cfg.clone();
        fixed.power_aware = false;
        assert_eq!(interval_for(&fixed, Some(true)), 60);

        assert!(is_stale(Some(0), false, 60, Some(200_000)));
        assert!(is_stale(Some(199_000), true, 60, Some(200_000)));
        assert!(!is_stale(Some(199_000), false, 60, Some(200_000)));
        assert!(!is_stale(None, true, 60, Some(200_000)));
    }
}
