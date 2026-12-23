use std::fmt;
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects,
};

use crate::config::AppConfig;
use crate::parser::{parse_remote_output, GpuInfo};
use crate::win_util::lock_or_recover;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const MAX_OUTPUT_LENGTH: usize = 262_144;

const REMOTE_COMMAND: &str = concat!(
    "sh -c 'export LC_ALL=C; ",
    "nvidia-smi --query-gpu=index,uuid,name,memory.used,memory.free,memory.total,utilization.gpu,temperature.gpu,power.draw --format=csv,noheader,nounits || exit; ",
    "echo \"##processes\"; ",
    "nvidia-smi --query-compute-apps=gpu_uuid,pid,used_memory --format=csv,noheader,nounits 2>/dev/null ",
    "| while IFS=\", \" read -r uuid pid mem rest; do ",
    "case \"$pid\" in \"\"|*[!0-9]*) continue;; esac; ",
    "user=$(stat -c %U /proc/$pid 2>/dev/null); ",
    "etime=$(ps -o etime= -p $pid 2>/dev/null); ",
    "cwd=$(readlink /proc/$pid/cwd 2>/dev/null); ",
    "args=$(tr \"\\0\\t\\n\" \"   \" < /proc/$pid/cmdline 2>/dev/null | head -c 400); ",
    "printf \"%s\\t%s\\t%s\\t%s\\t%s\\t%s\\t%s\\n\" \"$uuid\" \"$pid\" \"$mem\" \"$user\" \"$etime\" \"$cwd\" \"$args\"; ",
    "done; true'"
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionError {
    pub code: &'static str,
    pub message: String,
}

impl CollectionError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for CollectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

fn find_ssh(configured: &str) -> Result<PathBuf, CollectionError> {
    let trimmed = configured.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        return if p.is_file() {
            Ok(p)
        } else {
            Err(CollectionError::new("SSH_NOT_FOUND", "SSH executable not found"))
        };
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join("ssh.exe");
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }

    let sys_root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let fallback = PathBuf::from(sys_root).join("System32").join("OpenSSH").join("ssh.exe");
    if fallback.is_file() {
        return Ok(fallback);
    }

    Err(CollectionError::new("SSH_NOT_FOUND", "SSH executable not found"))
}

pub fn ssh_argv(config: &AppConfig, host: &str) -> Result<(PathBuf, Vec<String>), CollectionError> {
    let ssh = find_ssh(&config.ssh_executable)?;
    if host.is_empty() || host.starts_with('-') || host.contains(['\r', '\n', '\0']) {
        return Err(CollectionError::new("CONFIGURATION_ERROR", "Invalid SSH host alias"));
    }

    let cfg_path = config.ssh_config_path.trim();
    if !cfg_path.is_empty() && !Path::new(cfg_path).is_file() {
        return Err(CollectionError::new(
            "CONFIGURATION_ERROR",
            "SSH config path must name a regular file",
        ));
    }

    let mut args = vec![
        "-T".into(),
        "-o".into(), "BatchMode=yes".into(),
        "-o".into(), "NumberOfPasswordPrompts=0".into(),
        "-o".into(), "ConnectTimeout=8".into(),
        "-o".into(), "ConnectionAttempts=1".into(),
        "-o".into(), "RequestTTY=no".into(),
        "-o".into(), "ClearAllForwardings=yes".into(),
        "-o".into(), "StrictHostKeyChecking=yes".into(),
        "-o".into(), "ControlMaster=no".into(),
        "-o".into(), "ControlPath=none".into(),
        "-o".into(), "ControlPersist=no".into(),
    ];
    if !cfg_path.is_empty() {
        args.push("-F".into());
        args.push(cfg_path.into());
    }
    args.push("--".into());
    args.push(host.into());
    args.push(REMOTE_COMMAND.into());
    Ok((ssh, args))
}

pub fn classify_failure(stderr: &str, status: i32) -> CollectionError {
    let s = stderr.to_ascii_lowercase();
    if s.contains("host key verification failed")
        || s.contains("remote host identification has changed")
        || (s.contains("no ") && s.contains(" host key is known"))
    {
        return CollectionError::new("HOST_KEY_ERROR", "Verify the host key in a terminal first");
    }
    if s.contains("permission denied") || s.contains("authentication failed") {
        return CollectionError::new("AUTHENTICATION_FAILED", "SSH authentication failed");
    }
    if s.contains("nvidia-smi: command not found") || s.contains("nvidia-smi: not found") {
        return CollectionError::new("NVIDIA_SMI_NOT_FOUND", "Remote nvidia-smi not found");
    }
    if s.contains("could not resolve")
        || s.contains("connection refused")
        || s.contains("network is unreachable")
        || s.contains("timed out")
    {
        return CollectionError::new("CONNECTION_FAILED", "SSH connection failed");
    }
    let snippet: String = stderr.chars().take(400).collect();
    CollectionError::new(
        "REMOTE_COMMAND_FAILED",
        format!("Remote command failed (exit {status}): {snippet}"),
    )
}

struct OwnedHandle(HANDLE);
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

struct JobGuard(OwnedHandle);

impl JobGuard {
    fn create_for_process(proc_handle: HANDLE) -> Option<Self> {
        unsafe {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return None;
            }
            let guard = OwnedHandle(job);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let info_size = u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).ok()?;
            let ok = SetInformationJobObject(
                guard.0,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                info_size,
            );
            if ok == 0 || AssignProcessToJobObject(guard.0, proc_handle) == 0 {
                return None;
            }
            Some(Self(guard))
        }
    }

    fn terminate(&self) {
        unsafe { TerminateJobObject(self.0 .0, 1) };
    }
}

struct CancelSignal {
    flag: AtomicBool,
    event: Option<OwnedHandle>,
}

impl CancelSignal {
    fn new() -> Self {
        let h = unsafe { CreateEventW(null(), 1, 0, null()) };
        Self {
            flag: AtomicBool::new(false),
            event: if h.is_null() { None } else { Some(OwnedHandle(h)) },
        }
    }

    fn trigger(&self) {
        self.flag.store(true, Ordering::SeqCst);
        if let Some(ev) = &self.event {
            unsafe { SetEvent(ev.0) };
        }
    }

    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    fn event_handle(&self) -> Option<HANDLE> {
        self.event.as_ref().map(|e| e.0)
    }
}

struct ActiveRun {
    cancel: Arc<CancelSignal>,
    job: Option<Arc<JobGuard>>,
    pid: u32,
}

pub trait GpuCollector: Send + Sync {
    fn collect(&self, config: &AppConfig, host: &str, timeout: Duration) -> Result<Vec<GpuInfo>, CollectionError>;
    fn cancel(&self);
}

#[derive(Default)]
pub struct Collector {
    active: Mutex<Option<ActiveRun>>,
}

impl Collector {
    pub fn new() -> Self {
        Self::default()
    }
}

impl GpuCollector for Collector {
    fn cancel(&self) {
        let snapshot = {
            let guard = lock_or_recover(&self.active);
            guard.as_ref().map(|r| (r.cancel.clone(), r.job.clone(), r.pid))
        };
        if let Some((cancel, job, pid)) = snapshot {
            cancel.trigger();
            if let Some(j) = job {
                j.terminate();
            } else {
                taskkill_tree(pid);
            }
        }
    }

    fn collect(&self, config: &AppConfig, host: &str, timeout: Duration) -> Result<Vec<GpuInfo>, CollectionError> {
        let (exe, args) = ssh_argv(config, host)?;
        let mut child = Command::new(&exe)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    CollectionError::new("SSH_NOT_FOUND", format!("SSH executable not found: {e}"))
                } else {
                    CollectionError::new("CONFIGURATION_ERROR", format!("Failed to launch SSH: {e}"))
                }
            })?;

        let pid = child.id();
        let proc_handle = child.as_raw_handle() as HANDLE;
        let job = JobGuard::create_for_process(proc_handle).map(Arc::new);
        let cancel = Arc::new(CancelSignal::new());
        {
            let mut guard = lock_or_recover(&self.active);
            if let Some(prev) = guard.take() {
                prev.cancel.trigger();
                if let Some(j) = prev.job {
                    j.terminate();
                } else {
                    taskkill_tree(prev.pid);
                }
            }
            *guard = Some(ActiveRun {
                cancel: cancel.clone(),
                job: job.clone(),
                pid,
            });
        }

        let Some(mut stdout_pipe) = child.stdout.take() else {
            return Err(CollectionError::new("REMOTE_COMMAND_FAILED", "Missing stdout pipe"));
        };
        let Some(mut stderr_pipe) = child.stderr.take() else {
            return Err(CollectionError::new("REMOTE_COMMAND_FAILED", "Missing stderr pipe"));
        };

        let out_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = (&mut stdout_pipe).take((MAX_OUTPUT_LENGTH + 1) as u64).read_to_end(&mut buf);
            buf
        });
        let err_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = (&mut stderr_pipe).take(16_384).read_to_end(&mut buf);
            buf
        });

        // Kernel-level event wait: zero polling while SSH runs, 0ms wakeup on exit or cancel.
        let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(15_000);
        let mut timed_out = false;
        let finished_normally = if let Some(ev_handle) = cancel.event_handle() {
            let handles = [proc_handle, ev_handle];
            let wait_rc = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout_ms) };
            if wait_rc == WAIT_OBJECT_0 {
                true
            } else {
                if wait_rc == WAIT_TIMEOUT {
                    timed_out = true;
                }
                false
            }
        } else {
            let wait_rc = unsafe { WaitForMultipleObjects(1, &raw const proc_handle, 0, timeout_ms) };
            if wait_rc == WAIT_OBJECT_0 {
                true
            } else {
                timed_out = wait_rc == WAIT_TIMEOUT;
                false
            }
        };

        let exit_status = if finished_normally {
            child.try_wait().ok().flatten().or_else(|| child.wait().ok())
        } else {
            if let Some(j) = &job {
                j.terminate();
            } else {
                taskkill_tree(pid);
            }
            let _ = child.kill();
            let _ = child.wait();
            None
        };

        {
            let mut guard = lock_or_recover(&self.active);
            if guard.as_ref().is_some_and(|r| r.pid == pid) {
                *guard = None;
            }
        }

        // Dropping job guarantees every descendant holding pipe handles is terminated before join.
        drop(job);
        let stdout_bytes = out_thread.join().unwrap_or_default();
        let stderr_bytes = err_thread.join().unwrap_or_default();

        if timed_out {
            return Err(CollectionError::new(
                "TIMEOUT",
                format!("SSH query exceeded {} seconds", timeout.as_secs()),
            ));
        }
        if cancel.is_cancelled() {
            return Err(CollectionError::new("CANCELLED", "SSH query cancelled"));
        }

        let code = exit_status.and_then(|s| s.code()).unwrap_or(-1);
        let stderr = String::from_utf8_lossy(&stderr_bytes);
        if code != 0 {
            return Err(classify_failure(&stderr, code));
        }
        if stdout_bytes.len() > MAX_OUTPUT_LENGTH {
            return Err(CollectionError::new("INVALID_GPU_DATA", "GPU output too large"));
        }
        let stdout = String::from_utf8_lossy(&stdout_bytes);
        parse_remote_output(&stdout).map_err(|e| CollectionError::new(e.code, e.message))
    }
}

fn taskkill_tree(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

pub fn collect_with_fallback<C: GpuCollector + ?Sized>(
    collector: &C,
    config: &AppConfig,
    timeout: Duration,
    should_continue: impl Fn() -> bool,
) -> Result<(&'static str, String, Vec<GpuInfo>), CollectionError> {
    let routes = [
        ("primary", config.primary_host()),
        ("fallback", config.fallback_host()),
    ];
    let mut last_err: Option<CollectionError> = None;
    for (route, host) in routes {
        if host.is_empty() {
            continue;
        }
        if !should_continue() {
            return Err(CollectionError::new("CANCELLED", "SSH query cancelled"));
        }
        match collector.collect(config, host, timeout) {
            Ok(gpus) => return Ok((route, host.to_string(), gpus)),
            Err(err) => {
                last_err = Some(err);
                if !should_continue() {
                    return Err(CollectionError::new("CANCELLED", "SSH query cancelled"));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| {
        CollectionError::new("CONFIGURATION_ERROR", "Set a primary SSH host in Connection Settings")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argv_validation_and_classification() {
        let mut cfg = AppConfig {
            ssh_executable: std::env::current_exe().unwrap().to_string_lossy().into_owned(),
            ..AppConfig::default()
        };
        let (_, args) = ssh_argv(&cfg, "gpu-host").unwrap();
        assert!(args.iter().any(|a| a == "BatchMode=yes"));
        assert!(args.iter().any(|a| a == "StrictHostKeyChecking=yes"));
        assert!(args.iter().any(|a| a == "gpu-host"));

        assert_eq!(ssh_argv(&cfg, "-oProxyCommand=evil").unwrap_err().code, "CONFIGURATION_ERROR");
        cfg.ssh_executable = r"C:\definitely\missing\ssh.exe".into();
        assert_eq!(ssh_argv(&cfg, "host").unwrap_err().code, "SSH_NOT_FOUND");

        assert_eq!(classify_failure("Permission denied (publickey)", 255).code, "AUTHENTICATION_FAILED");
        assert_eq!(classify_failure("Host key verification failed", 255).code, "HOST_KEY_ERROR");
        assert_eq!(classify_failure("nvidia-smi: command not found", 127).code, "NVIDIA_SMI_NOT_FOUND");
        assert_eq!(classify_failure("Connection refused", 255).code, "CONNECTION_FAILED");
        assert_eq!(classify_failure("boom", 2).code, "REMOTE_COMMAND_FAILED");
    }
}
