use crate::i18n::{tr, tr_gpu_count, tr_seconds, tr_updated};
use crate::monitor::MonitorState;
use crate::parser::{project_path, GpuProcess};
use crate::policy::now_epoch_ms;
use crate::win_util::{format_local_hms, format_local_ymd_hms};

pub fn gib(mib: f64) -> String {
    format!("{:.1} GiB", mib / 1024.0)
}

pub fn gib_value(mib: f64) -> String {
    format!("{:.1}", mib / 1024.0)
}

pub fn shown(value: Option<f64>, suffix: &str) -> String {
    match value {
        None => "—".into(),
        Some(v) if v.fract() == 0.0 => format!("{}{}", v as i64, suffix),
        Some(v) => format!("{v:.1}{suffix}"),
    }
}

pub fn state_text(lang: &str, state: &str) -> &'static str {
    let key = match state {
        "CONNECTING" => "connecting",
        "CONNECTED" => "connected",
        "REFRESHING" => "refreshing",
        "STALE" => "stale",
        "ERROR" => "error",
        "PAUSED" => "paused",
        _ => return "",
    };
    tr(lang, key)
}

pub fn route_text(lang: &str, route: &str) -> &'static str {
    tr(lang, if route == "fallback" { "fallbackRoute" } else { "primaryRoute" })
}

pub fn process_summary(proc: &GpuProcess, lang: &str) -> String {
    let mut parts = vec![
        proc.user.clone().unwrap_or_else(|| tr(lang, "unknownUser").into()),
        format!("PID {}", proc.pid),
    ];
    if let Some(m) = proc.used_mib {
        parts.push(gib(m));
    }
    if let Some(e) = &proc.elapsed {
        parts.push(e.clone());
    }
    parts.join(" · ")
}

pub fn format_updated(status: &MonitorState, lang: &str) -> String {
    let Some(snap) = &status.snapshot else {
        return String::new();
    };
    let age_sec = now_epoch_ms().saturating_sub(snap.last_success_at) / 1000;
    let time_str = format_local_hms(snap.last_success_at);
    tr_updated(lang, &time_str, age_sec, route_text(lang, snap.route))
}

pub fn format_copy_text(status: &MonitorState, lang: &str) -> String {
    let last_sample = status
        .snapshot
        .as_ref()
        .map(|s| format_local_ymd_hms(s.last_success_at))
        .unwrap_or_else(|| "—".into());
    let route = status
        .snapshot
        .as_ref()
        .map(|s| route_text(lang, s.route))
        .unwrap_or("—");

    let mut lines = vec![
        "Remote GPU Monitor".into(),
        format!("{}: {}", tr(lang, "server"), status.config.display_name()),
        format!("{}: {}", tr(lang, "status"), state_text(lang, status.state)),
        format!("{}: {}", tr(lang, "route"), route),
        format!("{}: {}", tr(lang, "lastSample"), last_sample),
        format!("{}: {}", tr(lang, "isStale"), tr(lang, if status.stale { "yes" } else { "no" })),
        format!("{}: {}", tr(lang, "refreshInterval"), tr_seconds(lang, status.interval)),
    ];

    if let Some(snap) = &status.snapshot {
        for gpu in &snap.gpus {
            lines.push(String::new());
            lines.push(format!("GPU {}", gpu.index));
            lines.push(format!("UUID: {}", gpu.uuid));
            lines.push(format!("Name: {}", gpu.name));
            lines.push(format!("{}: {}", tr(lang, "utilization"), shown(gpu.utilization_percent, "%")));
            lines.push(format!("{}: {} / {}", tr(lang, "vram"), gib(gpu.used_mib), gib(gpu.total_mib)));
            lines.push(format!("{} {}: {}", tr(lang, "free"), tr(lang, "vram"), gib(gpu.free_mib)));
            lines.push(format!("{}: {}", tr(lang, "temperature"), shown(gpu.temperature_c, "°C")));
            lines.push(format!("{}: {}", tr(lang, "power"), shown(gpu.power_w, "W")));
            for proc in &gpu.processes {
                lines.push(format!("  {}", process_summary(proc, lang)));
                if let Some(proj) = project_path(proc) {
                    lines.push(format!("    {proj}"));
                }
                if !proc.command.is_empty() {
                    lines.push(format!("    {}", proc.command));
                }
            }
        }
    }
    lines.join("\n")
}

pub fn format_tray_tooltip(status: &MonitorState, lang: &str) -> String {
    let name = status.config.display_name();
    let mut tip = if let Some(snap) = &status.snapshot {
        if snap.gpus.len() == 1 {
            let g = &snap.gpus[0];
            format!(
                "{name} · {} · {}/{} GiB",
                shown(g.utilization_percent, "%"),
                gib_value(g.used_mib),
                gib_value(g.total_mib)
            )
        } else if !snap.gpus.is_empty() {
            let utils: Vec<f64> = snap.gpus.iter().filter_map(|g| g.utilization_percent).collect();
            let avg = if utils.is_empty() {
                "—".into()
            } else {
                format!("{:.0}%", utils.iter().sum::<f64>() / utils.len() as f64)
            };
            format!("{name} · {} · avg {avg}", tr_gpu_count(lang, snap.gpus.len()))
        } else {
            format!("{name} · {}", state_text(lang, status.state))
        }
    } else {
        format!("{name} · {}", state_text(lang, status.state))
    };

    if status.snapshot.is_some() && (status.stale || status.paused) {
        tip.push_str(&format!(" ({})", state_text(lang, status.state)));
    }
    tip.chars().take(127).collect()
}
