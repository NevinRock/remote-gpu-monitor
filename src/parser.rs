use std::collections::{HashMap, HashSet};
use std::fmt;

pub const PROCESS_MARKER: &str = "##processes";
const GPU_COLUMNS: usize = 9;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuDataError {
    pub code: &'static str,
    pub message: String,
}

impl GpuDataError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for GpuDataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GpuProcess {
    pub gpu_uuid: String,
    pub pid: u32,
    pub used_mib: Option<f64>,
    pub user: Option<String>,
    pub elapsed: Option<String>,
    pub cwd: Option<String>,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GpuInfo {
    pub index: u32,
    pub uuid: String,
    pub name: String,
    pub used_mib: f64,
    pub free_mib: f64,
    pub total_mib: f64,
    pub utilization_percent: Option<f64>,
    pub temperature_c: Option<f64>,
    pub power_w: Option<f64>,
    pub processes: Vec<GpuProcess>,
}

pub fn parse_csv(text: &str) -> Result<Vec<Vec<String>>, GpuDataError> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut after_quote = false;
    let mut i = 0usize;

    while i < n {
        let c = chars[i];
        if quoted {
            if c != '"' {
                field.push(c);
            } else if i + 1 < n && chars[i + 1] == '"' {
                field.push('"');
                i += 1;
            } else {
                quoted = false;
                after_quote = true;
            }
        } else if after_quote {
            if c == ',' {
                row.push(std::mem::take(&mut field));
                after_quote = false;
            } else if c == '\n' || c == '\r' {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                if c == '\r' && i + 1 < n && chars[i + 1] == '\n' {
                    i += 1;
                }
                after_quote = false;
            } else if c != ' ' && c != '\t' {
                return Err(GpuDataError::new("CSV_PARSE_FAILED", "Malformed quoted CSV"));
            }
        } else if c == '"' && field.trim().is_empty() {
            field.clear();
            quoted = true;
        } else if c == ',' {
            row.push(std::mem::take(&mut field));
        } else if c == '\n' || c == '\r' {
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            if c == '\r' && i + 1 < n && chars[i + 1] == '\n' {
                i += 1;
            }
        } else if c == '"' {
            return Err(GpuDataError::new("CSV_PARSE_FAILED", "Unexpected CSV quote"));
        } else {
            field.push(c);
        }
        i += 1;
    }

    if quoted {
        return Err(GpuDataError::new("CSV_PARSE_FAILED", "Unclosed CSV quote"));
    }
    if after_quote || !row.is_empty() || !field.is_empty() {
        row.push(field);
        rows.push(row);
    }

    Ok(rows
        .into_iter()
        .filter(|r| !(r.len() == 1 && r[0].trim().is_empty()))
        .collect())
}

fn is_unknown_sensor(s: &str) -> bool {
    s.eq_ignore_ascii_case("N/A")
        || s.eq_ignore_ascii_case("[N/A]")
        || s.eq_ignore_ascii_case("[Not Supported]")
        || s.eq_ignore_ascii_case("Not Supported")
}

fn is_unsigned_number(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let mut saw_digit = false;
    let mut saw_dot = false;
    for b in s.bytes() {
        if b.is_ascii_digit() {
            saw_digit = true;
        } else if b == b'.' && !saw_dot {
            saw_dot = true;
        } else {
            return false;
        }
    }
    saw_digit
}

fn parse_number(value: &str, name: &str, optional: bool) -> Result<Option<f64>, GpuDataError> {
    let s = value.trim();
    if optional && is_unknown_sensor(s) {
        return Ok(None);
    }
    if !is_unsigned_number(s) {
        return Err(GpuDataError::new("INVALID_GPU_DATA", format!("Invalid {name}: {s}")));
    }
    let num = s
        .parse::<f64>()
        .map_err(|_| GpuDataError::new("INVALID_GPU_DATA", format!("Invalid {name}: {s}")))?;
    if !num.is_finite() {
        return Err(GpuDataError::new("INVALID_GPU_DATA", format!("Invalid {name}: {s}")));
    }
    Ok(Some(num))
}

pub fn parse_gpu_snapshot(csv_text: &str) -> Result<Vec<GpuInfo>, GpuDataError> {
    let rows = parse_csv(csv_text)?;
    if rows.is_empty() {
        return Err(GpuDataError::new("CSV_PARSE_FAILED", "Empty GPU output"));
    }

    let mut seen_indices = HashSet::new();
    let mut seen_uuids = HashSet::new();
    let mut gpus = Vec::with_capacity(rows.len());

    for row in rows {
        if row.len() != GPU_COLUMNS {
            return Err(GpuDataError::new(
                "CSV_PARSE_FAILED",
                format!("Expected {GPU_COLUMNS} columns, got {}", row.len()),
            ));
        }
        let idx_num = parse_number(&row[0], "GPU index", false)?.unwrap();
        if idx_num.fract() != 0.0 || idx_num > u32::MAX as f64 {
            return Err(GpuDataError::new("INVALID_GPU_DATA", "Invalid GPU index"));
        }
        let index = idx_num as u32;
        let uuid = row[1].trim().to_string();
        let name = row[2].trim().to_string();
        if uuid.is_empty() || name.is_empty() || !seen_indices.insert(index) || !seen_uuids.insert(uuid.clone()) {
            return Err(GpuDataError::new("INVALID_GPU_DATA", "Missing or duplicate GPU identity"));
        }

        let used_mib = parse_number(&row[3], "used memory", false)?.unwrap();
        let free_mib = parse_number(&row[4], "free memory", false)?.unwrap();
        let total_mib = parse_number(&row[5], "total memory", false)?.unwrap();
        let util = parse_number(&row[6], "utilization", true)?;
        let temp = parse_number(&row[7], "temperature", true)?;
        let power = parse_number(&row[8], "power", true)?;

        if total_mib <= 0.0
            || used_mib > total_mib
            || free_mib > total_mib
            || util.is_some_and(|u| u > 100.0)
        {
            return Err(GpuDataError::new("INVALID_GPU_DATA", "GPU measurement out of range"));
        }

        gpus.push(GpuInfo {
            index,
            uuid,
            name,
            used_mib,
            free_mib,
            total_mib,
            utilization_percent: util,
            temperature_c: temp,
            power_w: power,
            processes: Vec::new(),
        });
    }

    gpus.sort_by_key(|g| g.index);
    Ok(gpus)
}

pub fn parse_processes(text: &str) -> Vec<GpuProcess> {
    let mut processes = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 7 {
            continue;
        }
        let pid_s = fields[1].trim();
        let Ok(pid) = pid_s.parse::<u32>() else {
            continue;
        };
        let gpu_uuid = fields[0].trim().to_string();
        let mem_s = fields[2].trim();
        let used_mib = if is_unsigned_number(mem_s) {
            mem_s.parse::<f64>().ok().filter(|v| v.is_finite())
        } else {
            None
        };
        let user = non_empty(fields[3].trim());
        let elapsed = non_empty(fields[4].trim());
        let cwd = non_empty(fields[5].trim());
        let command = fields[6..].join(" ").trim().to_string();
        processes.push(GpuProcess {
            gpu_uuid,
            pid,
            used_mib,
            user,
            elapsed,
            cwd,
            command,
        });
    }
    processes
}

fn non_empty(s: &str) -> Option<String> {
    if s.is_empty() { None } else { Some(s.to_string()) }
}

pub fn parse_remote_output(output: &str) -> Result<Vec<GpuInfo>, GpuDataError> {
    let mut marker_start: Option<usize> = None;
    let mut marker_end: Option<usize> = None;
    let mut offset = 0usize;
    for chunk in output.split_inclusive('\n') {
        let trimmed = chunk.trim_end_matches(['\r', '\n']);
        if trimmed == PROCESS_MARKER {
            marker_start = Some(offset);
            marker_end = Some(offset + chunk.len());
            break;
        }
        offset += chunk.len();
    }

    let Some(start) = marker_start else {
        return parse_gpu_snapshot(output);
    };
    let end = marker_end.unwrap_or(output.len());
    let mut gpus = parse_gpu_snapshot(&output[..start])?;
    let procs = parse_processes(&output[end..]);
    let mut by_uuid: HashMap<String, Vec<GpuProcess>> = HashMap::new();
    for p in procs {
        by_uuid.entry(p.gpu_uuid.clone()).or_default().push(p);
    }
    for gpu in &mut gpus {
        if let Some(list) = by_uuid.remove(&gpu.uuid) {
            gpu.processes = list;
        }
    }
    Ok(gpus)
}

pub fn project_path(process: &GpuProcess) -> Option<String> {
    let script = process
        .command
        .split_whitespace()
        .skip(1)
        .find(|tok| tok.ends_with(".py") || tok.ends_with(".sh"));
    let path = process.cwd.as_deref().or(script)?;
    if path.is_empty() {
        return None;
    }
    if let Some(user) = &process.user {
        let home = format!("/home/{user}");
        if path == home {
            return Some("~".into());
        }
        if let Some(rest) = path.strip_prefix(&format!("{home}/")) {
            return Some(format!("~/{rest}"));
        }
    }
    Some(path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_row(index: u32, uuid: Option<&str>, name: &str, util: &str, temp: &str, power: &str) -> String {
        let u = uuid.map(String::from).unwrap_or_else(|| format!("GPU-{index}"));
        format!("{index}, {u}, \"{name}\", 800, 80000, 81920, {util}, {temp}, {power}")
    }

    #[test]
    fn single_multi_sorting_and_csv() {
        let r0 = make_row(0, None, "NVIDIA A800", "79", "42", "64");
        assert_eq!(parse_gpu_snapshot(&r0).unwrap().len(), 1);
        let many = (0..13)
            .map(|i| make_row(i, None, "NVIDIA A800", "50", "40", "100"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(parse_gpu_snapshot(&many).unwrap().len(), 13);

        let unsorted = format!(
            "{}\n{}",
            make_row(3, None, "A800", "10", "30", "50"),
            make_row(1, None, "A800, SXM", "10", "30", "50")
        );
        let parsed = parse_gpu_snapshot(&unsorted).unwrap();
        assert_eq!(parsed.iter().map(|g| g.index).collect::<Vec<_>>(), vec![1, 3]);
        assert_eq!(parsed[0].name, "A800, SXM");
        assert_eq!(parse_csv("\"a\"\"b\",x").unwrap()[0][0], "a\"b");
    }

    #[test]
    fn unknown_sensors_and_invalid_rejected() {
        let row = make_row(0, None, "A800", "N/A", "[N/A]", "Not Supported");
        let gpu = &parse_gpu_snapshot(&row).unwrap()[0];
        assert!(gpu.utilization_percent.is_none());
        assert!(gpu.temperature_c.is_none());
        assert!(gpu.power_w.is_none());

        for bad in [
            "",
            "0, id, name",
            "\"unfinished",
            &make_row(0, None, "A800", "101", "40", "50"),
            &make_row(0, None, "A800", "50", "40", "-1"),
        ] {
            assert!(parse_gpu_snapshot(bad).is_err(), "expected error for {bad}");
        }
    }

    #[test]
    fn processes_and_project_path_tilde() {
        let out = format!(
            "{}\n{}\n##processes\nGPU-0\t42\t2048\talice\t 01:02:03\t/home/alice/llm-ft\tpython train.py --lr 1e-4\nGPU-0\t43\t[N/A]\tbob\t05:00\t\t/usr/bin/python3 /home/bob/proj/run.py\ngarbage\n",
            make_row(0, None, "A800", "79", "42", "64"),
            make_row(1, None, "A800", "10", "35", "50")
        );
        let gpus = parse_remote_output(&out).unwrap();
        assert_eq!(gpus[0].processes.len(), 2);
        assert_eq!(gpus[1].processes.len(), 0);
        assert_eq!(project_path(&gpus[0].processes[0]).as_deref(), Some("~/llm-ft"));
        assert_eq!(project_path(&gpus[0].processes[1]).as_deref(), Some("~/proj/run.py"));
    }
}
