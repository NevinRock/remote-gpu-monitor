use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::collector::{collect_with_fallback, Collector, GpuCollector};
use crate::config::AppConfig;
use crate::parser::GpuInfo;
use crate::policy::{interval_for, is_stale, now_epoch_ms};
use crate::power::read_on_battery;
use crate::win_util::lock_or_recover;

const POWER_CHECK_INTERVAL: Duration = Duration::from_secs(15);
const POLL_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub gpus: Vec<GpuInfo>,
    pub route: &'static str, // "primary" | "fallback"
    pub server_id: String,
    pub last_success_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorState {
    pub state: &'static str,
    pub snapshot: Option<Snapshot>,
    pub error: Option<MonitorError>,
    pub failed: bool,
    pub paused: bool,
    pub interval: u32,
    pub stale: bool,
    pub on_battery: Option<bool>,
    pub config: AppConfig,
}

type CacheKey = (String, String, String);

struct Inner {
    config: AppConfig,
    snapshot: Option<Snapshot>,
    snapshots: HashMap<CacheKey, Snapshot>,
    error: Option<MonitorError>,
    state: &'static str,
    failed: bool,
    paused: bool,
    active: bool,
    in_flight: bool,
    pending_refresh: bool,
    generation: u64,
    on_battery: Option<bool>,
    next_poll_at: Option<Instant>,
}

pub struct Monitor {
    inner: Arc<(Mutex<Inner>, Condvar)>,
    collector: Arc<dyn GpuCollector>,
    power_reader: Arc<dyn Fn() -> Option<bool> + Send + Sync>,
    on_change: Arc<dyn Fn() + Send + Sync>,
}

impl Monitor {
    pub fn new(config: AppConfig, on_change: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_deps(
            config,
            Arc::new(on_change),
            Arc::new(Collector::new()),
            Arc::new(read_on_battery),
        )
    }

    pub fn with_deps(
        config: AppConfig,
        on_change: Arc<dyn Fn() + Send + Sync>,
        collector: Arc<dyn GpuCollector>,
        power_reader: Arc<dyn Fn() -> Option<bool> + Send + Sync>,
    ) -> Self {
        let inner = Inner {
            config: config.normalized(),
            snapshot: None,
            snapshots: HashMap::new(),
            error: None,
            state: "CONNECTING",
            failed: false,
            paused: false,
            active: false,
            in_flight: false,
            pending_refresh: false,
            generation: 0,
            on_battery: None,
            next_poll_at: None,
        };
        Self {
            inner: Arc::new((Mutex::new(inner), Condvar::new())),
            collector,
            power_reader,
            on_change,
        }
    }

    fn cache_key(cfg: &AppConfig) -> CacheKey {
        let s = cfg.active_server();
        (s.id.clone(), s.primary_host.clone(), s.fallback_host.clone())
    }

    pub fn status(&self) -> MonitorState {
        let g = lock_or_recover(&self.inner.0);
        let iv = interval_for(&g.config, g.on_battery);
        let last_ms = g.snapshot.as_ref().map(|s| s.last_success_at);
        MonitorState {
            state: g.state,
            snapshot: g.snapshot.clone(),
            error: g.error.clone(),
            failed: g.failed,
            paused: g.paused,
            interval: iv,
            stale: is_stale(last_ms, g.failed, iv, None),
            on_battery: g.on_battery,
            config: g.config.clone(),
        }
    }

    pub fn start(&self) {
        let mut should_refresh = false;
        {
            let mut g = lock_or_recover(&self.inner.0);
            if g.active {
                return;
            }
            g.active = true;
            g.on_battery = (self.power_reader)();
            if !g.config.primary_host().is_empty() {
                should_refresh = true;
            } else {
                g.state = "ERROR";
                g.error = Some(MonitorError {
                    code: "CONFIGURATION_ERROR".into(),
                    message: "Set a primary SSH host in Connection Settings".into(),
                });
            }
        }

        // Single lightweight scheduler thread replaces multiple timer threads.
        let inner_clone = self.inner.clone();
        let collector = self.collector.clone();
        let power_reader = self.power_reader.clone();
        let on_change = self.on_change.clone();
        std::thread::Builder::new()
            .name("gpu-scheduler".into())
            .spawn(move || {
                scheduler_loop(inner_clone, collector, power_reader, on_change);
            })
            .ok();

        if should_refresh {
            self.refresh();
        } else {
            (self.on_change)();
        }
    }

    pub fn stop(&self) {
        {
            let mut g = lock_or_recover(&self.inner.0);
            g.active = false;
            g.generation = g.generation.wrapping_add(1);
            g.next_poll_at = None;
        }
        self.inner.1.notify_all();
        self.collector.cancel();
    }

    pub fn configure(&self, config: AppConfig) {
        let normalized = config.normalized();
        let mut should_refresh = false;
        {
            let mut g = lock_or_recover(&self.inner.0);
            let old_key = Self::cache_key(&g.config);
            let new_key = Self::cache_key(&normalized);
            let server_changed = old_key != new_key;
            let valid_keys: HashSet<CacheKey> = normalized
                .servers
                .iter()
                .map(|s| (s.id.clone(), s.primary_host.clone(), s.fallback_host.clone()))
                .collect();
            g.snapshots.retain(|k, _| valid_keys.contains(k));

            g.config = normalized;
            g.generation = g.generation.wrapping_add(1);
            g.next_poll_at = None;
            if server_changed {
                g.snapshot = g.snapshots.get(&new_key).cloned();
            }
            g.error = None;
            g.failed = false;
            if !g.active {
                return;
            }
            if g.paused {
                g.state = "PAUSED";
            } else if !g.config.primary_host().is_empty() {
                g.state = if g.snapshot.is_some() { "REFRESHING" } else { "CONNECTING" };
                if g.in_flight {
                    g.pending_refresh = true;
                } else {
                    should_refresh = true;
                }
            } else {
                g.state = "ERROR";
                g.error = Some(MonitorError {
                    code: "CONFIGURATION_ERROR".into(),
                    message: "Set a primary SSH host in Connection Settings".into(),
                });
            }
        }
        self.inner.1.notify_all();
        self.collector.cancel();
        (self.on_change)();
        if should_refresh {
            self.refresh();
        }
    }

    pub fn pause(&self) {
        {
            let mut g = lock_or_recover(&self.inner.0);
            g.paused = true;
            g.generation = g.generation.wrapping_add(1);
            g.next_poll_at = None;
            g.state = "PAUSED";
        }
        self.inner.1.notify_all();
        self.collector.cancel();
        (self.on_change)();
    }

    pub fn resume(&self) {
        let mut should_refresh = false;
        {
            let mut g = lock_or_recover(&self.inner.0);
            g.paused = false;
            if g.in_flight {
                g.pending_refresh = true;
            } else {
                should_refresh = true;
            }
        }
        self.inner.1.notify_all();
        if should_refresh {
            self.refresh();
        }
    }

    pub fn refresh(&self) {
        spawn_poll(
            self.inner.clone(),
            self.collector.clone(),
            self.on_change.clone(),
        );
    }
}

fn spawn_poll(
    inner: Arc<(Mutex<Inner>, Condvar)>,
    collector: Arc<dyn GpuCollector>,
    on_change: Arc<dyn Fn() + Send + Sync>,
) {
    let (generation, config) = {
        let mut g = lock_or_recover(&inner.0);
        if !g.active || g.paused || g.config.primary_host().is_empty() || g.in_flight {
            return;
        }
        g.next_poll_at = None;
        g.in_flight = true;
        g.state = if g.snapshot.is_some() { "REFRESHING" } else { "CONNECTING" };
        (g.generation, g.config.clone())
    };
    (on_change)();

    std::thread::Builder::new()
        .name("gpu-poll".into())
        .spawn(move || {
            let is_current = || {
                let g = lock_or_recover(&inner.0);
                g.active && g.generation == generation && !g.paused
            };
            let result = collect_with_fallback(collector.as_ref(), &config, POLL_TIMEOUT, is_current);

            let (notify_needed, rerun) = {
                let mut g = lock_or_recover(&inner.0);
                let mut notify_needed = false;
                if g.active && g.generation == generation && !g.paused {
                    match result {
                        Ok((route, host, gpus)) => {
                            let snap = Snapshot {
                                gpus,
                                route,
                                server_id: host,
                                last_success_at: now_epoch_ms(),
                            };
                            g.snapshots.insert(Monitor::cache_key(&config), snap.clone());
                            g.snapshot = Some(snap);
                            g.error = None;
                            g.failed = false;
                            g.state = "CONNECTED";
                        }
                        Err(err) => {
                            let msg: String = err.message.chars().take(400).collect();
                            g.error = Some(MonitorError {
                                code: err.code.into(),
                                message: msg,
                            });
                            g.failed = true;
                            g.state = if g.snapshot.is_some() { "STALE" } else { "ERROR" };
                        }
                    }
                    let iv = interval_for(&g.config, g.on_battery);
                    g.next_poll_at = Some(Instant::now() + Duration::from_secs(iv as u64));
                    notify_needed = true;
                }
                g.in_flight = false;
                let rerun = if g.pending_refresh && g.active && !g.paused {
                    g.pending_refresh = false;
                    true
                } else {
                    false
                };
                (notify_needed, rerun)
            };
            inner.1.notify_all();
            if notify_needed {
                (on_change)();
            }
            if rerun {
                spawn_poll(inner, collector, on_change);
            }
        })
        .ok();
}

fn scheduler_loop(
    inner: Arc<(Mutex<Inner>, Condvar)>,
    collector: Arc<dyn GpuCollector>,
    power_reader: Arc<dyn Fn() -> Option<bool> + Send + Sync>,
    on_change: Arc<dyn Fn() + Send + Sync>,
) {
    let mut next_power = Instant::now() + POWER_CHECK_INTERVAL;
    loop {
        let (do_poll, do_power) = {
            let g = lock_or_recover(&inner.0);
            if !g.active {
                break;
            }
            let now = Instant::now();
            let poll_due = g.next_poll_at.is_some_and(|t| now >= t);
            let power_due = now >= next_power;
            if !poll_due && !power_due {
                let target = match g.next_poll_at {
                    Some(p) if p < next_power => p,
                    _ => next_power,
                };
                let wait = target.saturating_duration_since(now);
                let _ = inner.1.wait_timeout(g, wait).unwrap_or_else(std::sync::PoisonError::into_inner);
                continue;
            }
            (poll_due, power_due)
        };

        if do_power {
            next_power = Instant::now() + POWER_CHECK_INTERVAL;
            let new_bat = (power_reader)();
            let changed = {
                let mut g = lock_or_recover(&inner.0);
                if !g.active {
                    break;
                }
                if g.on_battery != new_bat {
                    g.on_battery = new_bat;
                    if !g.in_flight && !g.paused && !g.config.primary_host().is_empty() {
                        let iv = interval_for(&g.config, g.on_battery);
                        g.next_poll_at = Some(Instant::now() + Duration::from_secs(iv as u64));
                    }
                    true
                } else {
                    false
                }
            };
            if changed {
                (on_change)();
            }
        }

        if do_poll {
            spawn_poll(inner.clone(), collector.clone(), on_change.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collector::CollectionError;
    use crate::config::ServerConfig;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type RespFn = Box<dyn FnOnce() -> Result<Vec<GpuInfo>, CollectionError> + Send>;

    struct FakeCollector {
        calls: Mutex<Vec<String>>,
        responses: Mutex<VecDeque<RespFn>>,
        cancelled: AtomicUsize,
    }

    impl FakeCollector {
        fn new() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                responses: Mutex::new(VecDeque::new()),
                cancelled: AtomicUsize::new(0),
            }
        }
        fn push(&self, f: impl FnOnce() -> Result<Vec<GpuInfo>, CollectionError> + Send + 'static) {
            self.responses.lock().unwrap().push_back(Box::new(f));
        }
    }

    impl GpuCollector for FakeCollector {
        fn collect(&self, _c: &AppConfig, host: &str, _t: Duration) -> Result<Vec<GpuInfo>, CollectionError> {
            self.calls.lock().unwrap().push(host.to_string());
            let f = self.responses.lock().unwrap().pop_front().expect("response queued");
            f()
        }
        fn cancel(&self) {
            self.cancelled.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn sample_gpu(uuid: &str, name: &str) -> Vec<GpuInfo> {
        vec![GpuInfo {
            index: 0,
            uuid: uuid.into(),
            name: name.into(),
            used_mib: 100.0,
            free_mib: 900.0,
            total_mib: 1000.0,
            utilization_percent: Some(50.0),
            temperature_c: Some(40.0),
            power_w: Some(100.0),
            processes: Vec::new(),
        }]
    }

    fn wait_until(pred: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn fallback_stale_pause_resume_and_server_cache() {
        let cfg = AppConfig {
            servers: vec![
                ServerConfig { id: "a".into(), display_name: "a800".into(), primary_host: "first".into(), fallback_host: "second".into() },
                ServerConfig { id: "b".into(), display_name: "h100".into(), primary_host: "host-b".into(), fallback_host: String::new() },
            ],
            active_server_id: "a".into(),
            ..AppConfig::default()
        };
        let fake = Arc::new(FakeCollector::new());
        fake.push(|| Ok(sample_gpu("GPU-A", "A800")));
        let m = Monitor::with_deps(cfg.clone(), Arc::new(|| {}), fake.clone(), Arc::new(|| Some(true)));
        m.start();
        assert!(wait_until(|| m.status().state == "CONNECTED"));
        assert_eq!(m.status().interval, 300);

        // Primary fails -> fallback succeeds
        fake.push(|| Err(CollectionError::new("CONNECTION_FAILED", "offline")));
        fake.push(|| Ok(sample_gpu("GPU-A", "A800")));
        m.refresh();
        assert!(wait_until(|| fake.calls.lock().unwrap().len() == 3 && m.status().state == "CONNECTED"));
        assert_eq!(m.status().snapshot.as_ref().unwrap().route, "fallback");

        // Both fail -> stale
        fake.push(|| Err(CollectionError::new("CONNECTION_FAILED", "offline")));
        fake.push(|| Err(CollectionError::new("CONNECTION_FAILED", "offline")));
        m.refresh();
        assert!(wait_until(|| m.status().state == "STALE"));
        assert!(m.status().stale);

        // Switch to server B
        fake.push(|| Ok(sample_gpu("GPU-B", "H100")));
        m.configure(cfg.with_active_server("b"));
        assert!(wait_until(|| m.status().state == "CONNECTED" && m.status().snapshot.as_ref().unwrap().server_id == "host-b"));

        // Switch back to A restores cached A800 immediately while refreshing
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let g2 = gate.clone();
        fake.push(move || {
            let mut ready = g2.0.lock().unwrap();
            while !*ready {
                ready = g2.1.wait(ready).unwrap();
            }
            Ok(sample_gpu("GPU-A", "A800"))
        });
        m.configure(cfg.with_active_server("a"));
        assert_eq!(m.status().snapshot.as_ref().unwrap().gpus[0].name, "A800");
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        assert!(wait_until(|| m.status().state == "CONNECTED"));
        m.stop();
        assert!(fake.cancelled.load(Ordering::SeqCst) > 0);
    }
}
