use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_SZ,
};

use crate::policy::INTERVALS;
use crate::win_util::{atomic_replace_file, to_wide};

const CONFIG_DIR_NAME: &str = "remote-gpu-monitor-windows";
const CONFIG_FILE_NAME: &str = "config.json";
const RUN_REG_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_REG_VALUE: &str = "RemoteGpuMonitorWindows";

pub fn default_config_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData").join("Roaming")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(CONFIG_DIR_NAME).join(CONFIG_FILE_NAME)
}

pub fn new_server_id(existing: &HashSet<String>) -> String {
    let mut idx = 1usize;
    loop {
        let candidate = format!("server-{idx}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        idx += 1;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConfig {
    pub id: String,
    pub display_name: String,
    pub primary_host: String,
    pub fallback_host: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            id: "server-1".into(),
            display_name: "Remote GPU".into(),
            primary_host: String::new(),
            fallback_host: String::new(),
        }
    }
}

impl ServerConfig {
    pub fn menu_label(&self) -> String {
        if !self.primary_host.is_empty() && self.primary_host != self.display_name {
            format!("{} ({})", self.display_name, self.primary_host)
        } else {
            self.display_name.clone()
        }
    }

    pub fn normalized(&self, fallback_id: &str) -> Self {
        let id = self.id.trim();
        let primary = self.primary_host.trim();
        let fallback = self.fallback_host.trim();
        let name = self.display_name.trim();
        let display_name = if !name.is_empty() {
            name
        } else if !primary.is_empty() {
            primary
        } else {
            "Remote GPU"
        };
        Self {
            id: if id.is_empty() { fallback_id } else { id }.to_string(),
            display_name: display_name.to_string(),
            primary_host: primary.to_string(),
            fallback_host: fallback.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub servers: Vec<ServerConfig>,
    pub active_server_id: String,
    pub ssh_config_path: String,
    pub ssh_executable: String,
    pub refresh_interval: u32,
    pub power_aware: bool,
    pub battery_interval: u32,
    pub ui_language: String,
    pub appearance: String,
    pub auto_start: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            servers: vec![ServerConfig::default()],
            active_server_id: "server-1".into(),
            ssh_config_path: String::new(),
            ssh_executable: String::new(),
            refresh_interval: 60,
            power_aware: true,
            battery_interval: 300,
            ui_language: "zh".into(),
            appearance: "dark".into(),
            auto_start: false,
        }
    }
}

impl AppConfig {
    #[cfg(test)]
    pub fn single(display_name: &str, primary_host: &str, fallback_host: &str) -> Self {
        Self {
            servers: vec![ServerConfig {
                id: "server-1".into(),
                display_name: display_name.into(),
                primary_host: primary_host.into(),
                fallback_host: fallback_host.into(),
            }],
            active_server_id: "server-1".into(),
            ..Self::default()
        }
        .normalized()
    }

    pub fn active_server(&self) -> &ServerConfig {
        static FALLBACK: std::sync::OnceLock<ServerConfig> = std::sync::OnceLock::new();
        self.servers
            .iter()
            .find(|s| s.id == self.active_server_id)
            .or_else(|| self.servers.first())
            .unwrap_or_else(|| FALLBACK.get_or_init(ServerConfig::default))
    }

    pub fn display_name(&self) -> &str {
        &self.active_server().display_name
    }

    pub fn primary_host(&self) -> &str {
        &self.active_server().primary_host
    }

    pub fn fallback_host(&self) -> &str {
        &self.active_server().fallback_host
    }

    pub fn with_active_server(&self, server_id: &str) -> Self {
        let mut next = self.clone();
        next.active_server_id = server_id.to_string();
        next.normalized()
    }

    pub fn normalized(&self) -> Self {
        let raw = if self.servers.is_empty() {
            vec![ServerConfig::default()]
        } else {
            self.servers.clone()
        };

        let mut seen = HashSet::new();
        let mut norm_servers = Vec::with_capacity(raw.len());
        for srv in raw {
            let fallback_id = new_server_id(&seen);
            let mut candidate = srv.normalized(&fallback_id);
            if seen.contains(&candidate.id) {
                candidate.id = new_server_id(&seen);
            }
            seen.insert(candidate.id.clone());
            norm_servers.push(candidate);
        }

        let active_id = self.active_server_id.trim().to_string();
        let active_server_id = if seen.contains(&active_id) {
            active_id
        } else {
            norm_servers[0].id.clone()
        };

        Self {
            servers: norm_servers,
            active_server_id,
            ssh_config_path: self.ssh_config_path.trim().to_string(),
            ssh_executable: self.ssh_executable.trim().to_string(),
            refresh_interval: if INTERVALS.contains(&self.refresh_interval) {
                self.refresh_interval
            } else {
                60
            },
            power_aware: self.power_aware,
            battery_interval: if INTERVALS.contains(&self.battery_interval) {
                self.battery_interval
            } else {
                300
            },
            ui_language: if self.ui_language == "en" { "en" } else { "zh" }.into(),
            appearance: if self.appearance == "light" { "light" } else { "dark" }.into(),
            auto_start: self.auto_start,
        }
    }

    pub fn from_json_str(raw: &str) -> Self {
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) else {
            return Self::default();
        };

        let mut servers = Vec::new();
        if let Some(Value::Array(arr)) = map.get("servers") {
            for (idx, item) in arr.iter().enumerate() {
                if let Value::Object(obj) = item {
                    let fallback_id = format!("server-{}", idx + 1);
                    servers.push(
                        ServerConfig {
                            id: json_str(obj.get("id")).unwrap_or_else(|| fallback_id.clone()),
                            display_name: json_str(obj.get("display_name")).unwrap_or_default(),
                            primary_host: json_str(obj.get("primary_host")).unwrap_or_default(),
                            fallback_host: json_str(obj.get("fallback_host")).unwrap_or_default(),
                        }
                        .normalized(&fallback_id),
                    );
                }
            }
        }
        if servers.is_empty() {
            // Backward-compatible migration from legacy single-server config.json.
            servers.push(
                ServerConfig {
                    id: "server-1".into(),
                    display_name: json_str(map.get("display_name")).unwrap_or_else(|| "Remote GPU".into()),
                    primary_host: json_str(map.get("primary_host")).unwrap_or_default(),
                    fallback_host: json_str(map.get("fallback_host")).unwrap_or_default(),
                }
                .normalized("server-1"),
            );
        }

        let active_server_id = json_str(map.get("active_server_id")).unwrap_or_else(|| servers[0].id.clone());
        let mut cfg = Self {
            servers,
            active_server_id,
            ..Self::default()
        };
        if let Some(v) = json_str(map.get("ssh_config_path")) {
            cfg.ssh_config_path = v;
        }
        if let Some(v) = json_str(map.get("ssh_executable")) {
            cfg.ssh_executable = v;
        }
        if let Some(v) = json_u32(map.get("refresh_interval")) {
            cfg.refresh_interval = v;
        }
        if let Some(v) = json_u32(map.get("battery_interval")) {
            cfg.battery_interval = v;
        }
        if let Some(Value::Bool(b)) = map.get("power_aware") {
            cfg.power_aware = *b;
        }
        if let Some(Value::Bool(b)) = map.get("auto_start") {
            cfg.auto_start = *b;
        }
        if let Some(v) = json_str(map.get("ui_language")) {
            cfg.ui_language = v;
        }
        if let Some(v) = json_str(map.get("appearance")) {
            cfg.appearance = v;
        }
        cfg.normalized()
    }
}

fn json_str(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn json_u32(v: Option<&Value>) -> Option<u32> {
    match v? {
        Value::Number(n) => n.as_u64().and_then(|u| u32::try_from(u).ok()),
        Value::String(s) => s.trim().parse::<u32>().ok(),
        _ => None,
    }
}

pub struct ConfigStore {
    path: PathBuf,
}

impl ConfigStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn default_store() -> Self {
        Self::new(default_config_path())
    }

    pub fn load(&self) -> AppConfig {
        match fs::read_to_string(&self.path) {
            Ok(raw) => AppConfig::from_json_str(&raw),
            Err(_) => AppConfig::default(),
        }
    }

    pub fn save(&self, config: &AppConfig) -> AppConfig {
        let normalized = config.normalized();
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&normalized) {
            let tmp = self.path.with_extension("json.tmp");
            if fs::write(&tmp, json).is_ok() && !atomic_replace_file(&tmp, &self.path) {
                let _ = fs::remove_file(&tmp);
            }
        }
        normalized
    }
}

pub fn set_windows_autostart(enabled: bool) -> bool {
    let subkey = to_wide(RUN_REG_PATH);
    let value_name = to_wide(RUN_REG_VALUE);
    let mut hkey: HKEY = null_mut();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_SET_VALUE, &raw mut hkey) != 0 {
            return false;
        }
        let ok = if enabled {
            let exe = std::env::current_exe().unwrap_or_else(|_| Path::new("remote-gpu-monitor.exe").to_path_buf());
            let cmd = format!("\"{}\"", exe.display());
            let cmd_w = to_wide(&cmd);
            let Ok(byte_len) = u32::try_from(cmd_w.len().saturating_mul(std::mem::size_of::<u16>())) else {
                RegCloseKey(hkey);
                return false;
            };
            RegSetValueExW(
                hkey,
                value_name.as_ptr(),
                0,
                REG_SZ,
                cmd_w.as_ptr().cast::<u8>(),
                byte_len,
            ) == 0
        } else {
            let rc = RegDeleteValueW(hkey, value_name.as_ptr());
            rc == 0 || rc == 2 // ERROR_FILE_NOT_FOUND
        };
        RegCloseKey(hkey);
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_migration_and_multi_server_roundtrip() {
        let legacy = r#"{"display_name":"a800","primary_host":"a800-ssh","fallback_host":"a800-jump","refresh_interval":30}"#;
        let migrated = AppConfig::from_json_str(legacy);
        assert_eq!(migrated.servers.len(), 1);
        assert_eq!(migrated.display_name(), "a800");
        assert_eq!(migrated.primary_host(), "a800-ssh");
        assert_eq!(migrated.fallback_host(), "a800-jump");
        assert_eq!(migrated.refresh_interval, 30);

        let dir = std::env::temp_dir().join(format!("rgm_cfg_test_{}", std::process::id()));
        let store = ConfigStore::new(dir.join("config.json"));
        let multi = AppConfig {
            servers: vec![
                ServerConfig {
                    id: "s1".into(),
                    display_name: "a800".into(),
                    primary_host: "a800-ssh".into(),
                    fallback_host: String::new(),
                },
                ServerConfig {
                    id: "s2".into(),
                    display_name: "h100".into(),
                    primary_host: "h100-ssh".into(),
                    fallback_host: "h100-bak".into(),
                },
            ],
            active_server_id: "s2".into(),
            ..AppConfig::default()
        };
        let saved = store.save(&multi);
        let reloaded = store.load();
        assert_eq!(saved, reloaded);
        assert_eq!(reloaded.display_name(), "h100");
        assert_eq!(reloaded.with_active_server("s1").display_name(), "a800");
        let _ = fs::remove_dir_all(&dir);
    }
}
