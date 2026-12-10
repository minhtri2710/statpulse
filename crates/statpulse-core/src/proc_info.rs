use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SHARED_PS_TTL: Duration = Duration::from_secs(2);

static SHARED_PS: Mutex<Option<(Instant, Arc<String>)>> = Mutex::new(None);
static UID_CPU_PREV: OnceLock<Mutex<HashMap<u32, (Instant, u64)>>> = OnceLock::new();

pub(crate) fn fresh_shared_ps_snapshot() -> Option<Arc<String>> {
    let guard = SHARED_PS.lock().unwrap_or_else(|e| e.into_inner());
    let (captured_at, table) = guard.as_ref()?;
    (captured_at.elapsed() < SHARED_PS_TTL).then(|| table.clone())
}

fn format_etime(elapsed_secs: u64) -> String {
    let days = elapsed_secs / 86_400;
    let hours = (elapsed_secs % 86_400) / 3600;
    let mins = (elapsed_secs % 3600) / 60;
    let secs = elapsed_secs % 60;
    if days > 0 {
        format!("{days}-{hours:02}:{mins:02}:{secs:02}")
    } else if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Samples processes owned by the current UID via `libproc` in `ps`-compatible
/// format (`pid ppid state etime pcpu rss comm`) without spawning `/bin/ps`.
pub(crate) fn user_ps_snapshot_native() -> Option<String> {
    let procs = crate::macos_bridge::list_uid_processes_native()?;
    let now = Instant::now();
    let now_epoch_sec = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let prev_lock = UID_CPU_PREV.get_or_init(|| Mutex::new(HashMap::new()));
    let mut prev_guard = prev_lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut next_prev = HashMap::with_capacity(procs.len());
    let mut out = String::with_capacity(procs.len() * 72);

    for p in &procs {
        let pcpu = match prev_guard.get(&p.pid) {
            Some(&(prev_at, prev_ns)) => {
                let wall_ns = now.duration_since(prev_at).as_nanos() as f64;
                if wall_ns > 0.0 && p.total_cpu_ns >= prev_ns {
                    ((p.total_cpu_ns - prev_ns) as f64 / wall_ns) * 100.0
                } else {
                    0.0
                }
            }
            None => 0.0,
        };
        next_prev.insert(p.pid, (now, p.total_cpu_ns));
        let state = if p.is_stopped { "T" } else { "S" };
        let etime = format_etime(now_epoch_sec.saturating_sub(p.start_sec));
        let _ = writeln!(
            out,
            "{} {} {} {} {:.1} {} {}",
            p.pid, p.ppid, state, etime, pcpu, p.rss_kb, p.comm
        );
    }
    *prev_guard = next_prev;
    Some(out)
}

/// One coalesced `ps` table (`pid ppid state etime pcpu rss comm`) shared by
/// the telemetry, extras, and privacy collectors. The mutex is held across the
/// spawn, so concurrent callers wait for one `ps` instead of running several.
pub(crate) fn shared_ps_snapshot() -> Option<Arc<String>> {
    let mut guard = SHARED_PS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((captured_at, table)) = guard.as_ref() {
        if captured_at.elapsed() < SHARED_PS_TTL {
            return Some(table.clone());
        }
    }
    let raw = cmd_stdout(
        "/bin/ps",
        &["-axo", "pid=,ppid=,state=,etime=,pcpu=,rss=,comm="],
    )?;
    let table = Arc::new(raw);
    *guard = Some((Instant::now(), table.clone()));
    Some(table)
}

pub(crate) fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub(crate) fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub(crate) fn cmd_stdout(prog: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(prog).args(args).output().ok()?;
    if out.stdout.is_empty() && !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(crate) fn find_cli_binary<'a>(candidates: &[&'a str]) -> Option<&'a str> {
    candidates.iter().copied().find(|p| Path::new(p).exists())
}

pub(crate) fn http_get_localhost(
    port: u16,
    path: &str,
    max_bytes: usize,
    timeout_ms: u64,
) -> Option<String> {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms)).ok()?;
    let timeout = Some(Duration::from_millis(timeout_ms));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    let req = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).ok()?;

    let mut response = Vec::with_capacity(max_bytes.min(8192));
    let mut chunk = [0_u8; 2048];
    while response.len() < max_bytes {
        let to_read = (max_bytes - response.len()).min(chunk.len());
        match stream.read(&mut chunk[..to_read]) {
            Ok(0) | Err(_) => break,
            Ok(n) => response.extend_from_slice(&chunk[..n]),
        }
    }
    if response.is_empty() {
        None
    } else {
        Some(String::from_utf8_lossy(&response).into_owned())
    }
}

pub(crate) fn canonical_process_name_str(comm: &str) -> &str {
    let trimmed = comm.trim();
    if let Some(app_idx) = trimmed.find(".app/") {
        let app_prefix = &trimmed[..app_idx];
        let app_name = app_prefix.rsplit('/').next().unwrap_or(app_prefix);
        if !app_name.is_empty() {
            return app_name;
        }
    }
    let base = trimmed.rsplit('/').next().unwrap_or(trimmed);
    base.strip_prefix('-').unwrap_or(base)
}

pub(crate) fn canonical_process_name(comm: &str) -> String {
    canonical_process_name_str(comm).to_string()
}

pub(crate) fn classify_coding_agent(comm: &str) -> Option<&'static str> {
    let canonical = canonical_process_name(comm);
    let lower = canonical.to_ascii_lowercase();
    if lower == "claude" || lower == "claude code" {
        Some("Claude Code")
    } else if lower == "codex" {
        Some("Codex")
    } else if lower == "cursor" {
        Some("Cursor")
    } else if lower == "agy" || lower == "antigravity" {
        Some("Antigravity")
    } else if lower == "windsurf" {
        Some("Windsurf")
    } else if lower == "aider" {
        Some("Aider")
    } else if lower == "opencode" {
        Some("OpenCode")
    } else if lower == "pi" || lower == "pi-coding-agent" {
        Some("Pi")
    } else {
        None
    }
}

pub(crate) fn classify_ai_agent(comm: &str) -> Option<&'static str> {
    if let Some(coding) = classify_coding_agent(comm) {
        return Some(coding);
    }
    if canonical_process_name(comm).eq_ignore_ascii_case("ollama") {
        Some("Ollama")
    } else {
        None
    }
}

pub(crate) fn is_dev_server_binary(comm: &str) -> bool {
    let exe = std::path::Path::new(comm.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(comm)
        .to_ascii_lowercase();
    matches!(
        exe.as_str(),
        "node"
            | "vite"
            | "next-server"
            | "next"
            | "tsc"
            | "tsserver"
            | "vitest"
            | "jest"
            | "esbuild"
            | "webpack"
            | "turbopack"
            | "prisma"
            | "bun"
            | "deno"
            | "python"
            | "python3"
            | "ruby"
            | "uvicorn"
            | "gunicorn"
            | "flask"
            | "rails"
            | "cargo"
            | "rust-analyzer"
    )
}

#[cfg(target_os = "macos")]
fn cstr_from_bytes(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let s = std::str::from_utf8(&bytes[..end]).ok()?.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

#[cfg(target_os = "macos")]
const PROC_ALL_PIDS: u32 = 1;
#[cfg(target_os = "macos")]
const PROC_UID_ONLY: u32 = 4;
#[cfg(target_os = "macos")]
const SSTOP_STATUS: u32 = 4;

#[cfg(target_os = "macos")]
static MACH_TIMEBASE: OnceLock<(u64, u64)> = OnceLock::new();

#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn mach_timebase() -> (u64, u64) {
    *MACH_TIMEBASE.get_or_init(|| {
        let mut tb = libc::mach_timebase_info { numer: 1, denom: 1 };
        let rc = unsafe { libc::mach_timebase_info(&raw mut tb) };
        if rc == 0 && tb.denom != 0 {
            (u64::from(tb.numer), u64::from(tb.denom))
        } else {
            (1, 1)
        }
    })
}

#[cfg(target_os = "macos")]
fn list_pids_by(flavor: u32, typeinfo: u32) -> Option<Vec<libc::pid_t>> {
    let needed = unsafe { libc::proc_listpids(flavor, typeinfo, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return None;
    }
    let mut cap = (needed as usize / std::mem::size_of::<libc::pid_t>()).saturating_add(64);
    for _ in 0..3 {
        let mut pids = vec![0 as libc::pid_t; cap];
        let cap_bytes = cap.saturating_mul(std::mem::size_of::<libc::pid_t>());
        let actual = unsafe {
            libc::proc_listpids(
                flavor,
                typeinfo,
                pids.as_mut_ptr().cast(),
                cap_bytes as libc::c_int,
            )
        };
        if actual <= 0 {
            return None;
        }
        let actual_usize = actual as usize;
        if actual_usize < cap_bytes || cap >= 65_536 {
            let count = actual_usize / std::mem::size_of::<libc::pid_t>();
            pids.truncate(count);
            pids.retain(|&p| p > 0);
            return Some(pids);
        }
        cap = cap.saturating_mul(2);
    }
    None
}

#[cfg(target_os = "macos")]
pub(crate) fn list_all_pids() -> Option<Vec<libc::pid_t>> {
    list_pids_by(PROC_ALL_PIDS, 0)
}

#[cfg(target_os = "macos")]
pub(crate) struct NativeUidProcessSample {
    pub pid: u32,
    pub is_stopped: bool,
    pub total_cpu_ns: u64,
    pub rss_kb: u64,
    pub comm: String,
}

#[cfg(target_os = "macos")]
pub(crate) fn list_uid_process_samples() -> Option<Vec<NativeUidProcessSample>> {
    let uid = unsafe { libc::getuid() };
    let pids = list_pids_by(PROC_UID_ONLY, uid)?;
    let (numer, denom) = mach_timebase();
    let expected = std::mem::size_of::<libc::proc_taskallinfo>() as libc::c_int;
    let mut path_buf = [0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let mut out = Vec::with_capacity(pids.len());

    for pid in pids {
        let mut info: libc::proc_taskallinfo = unsafe { std::mem::zeroed() };
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTASKALLINFO,
                0,
                (&raw mut info).cast(),
                expected,
            )
        };
        if got != expected {
            continue;
        }
        let raw_ticks = info
            .ptinfo
            .pti_total_user
            .saturating_add(info.ptinfo.pti_total_system);
        let total_cpu_ns = (raw_ticks / denom)
            .saturating_mul(numer)
            .saturating_add(((raw_ticks % denom).saturating_mul(numer)) / denom);

        let plen =
            unsafe { libc::proc_pidpath(pid, path_buf.as_mut_ptr().cast(), path_buf.len() as u32) };
        let comm = if plen > 0 {
            let end = (plen as usize).min(path_buf.len());
            cstr_from_bytes(&path_buf[..end])
        } else {
            None
        }
        .or_else(|| {
            let raw_bytes: &[u8] = unsafe {
                std::slice::from_raw_parts(
                    info.pbsd.pbi_comm.as_ptr().cast::<u8>(),
                    info.pbsd.pbi_comm.len(),
                )
            };
            cstr_from_bytes(raw_bytes)
        });
        let Some(comm) = comm else {
            continue;
        };

        out.push(NativeUidProcessSample {
            pid: pid as u32,
            is_stopped: info.pbsd.pbi_status == SSTOP_STATUS,
            total_cpu_ns,
            rss_kb: info.ptinfo.pti_resident_size / 1024,
            comm,
        });
    }

    Some(out)
}

#[cfg(target_os = "macos")]
pub(crate) fn pid_cwd(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let expected = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    let got = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&raw mut info).cast(),
            expected,
        )
    };
    if got != expected {
        return None;
    }
    let raw_bytes: &[u8] = unsafe {
        std::slice::from_raw_parts(
            info.pvi_cdir.vip_path.as_ptr().cast::<u8>(),
            std::mem::size_of_val(&info.pvi_cdir.vip_path),
        )
    };
    cstr_from_bytes(raw_bytes).filter(|p| p != "/")
}

#[cfg(target_os = "macos")]
pub(crate) fn pid_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let mut buf = [0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let len = unsafe {
        libc::proc_pidpath(
            pid as libc::c_int,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
        )
    };
    if len <= 0 {
        return None;
    }
    let end = (len as usize).min(buf.len());
    cstr_from_bytes(&buf[..end])
}

#[cfg(target_os = "macos")]
fn path_file_name(path: &str) -> Option<String> {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Returns `true` when an executable path lives inside macOS's own system or
/// daemon directories (`/System/Library/`, `/usr/libexec/`, `/usr/sbin/`).
/// `/usr/bin/` is excluded so user servers such as `python3 -m http.server`
/// are not classified as system daemons.
pub(crate) fn is_macos_system_executable(path: &str) -> bool {
    path.starts_with("/System/Library/")
        || path.starts_with("/usr/libexec/")
        || path.starts_with("/usr/sbin/")
}

#[cfg(target_os = "macos")]
pub(crate) fn pid_short_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let mut buf = [0_u8; 64];
    let len = unsafe {
        libc::proc_name(
            pid as libc::c_int,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
        )
    };
    if len > 0 {
        let end = (len as usize).min(buf.len());
        if let Some(name) = cstr_from_bytes(&buf[..end]) {
            return Some(name);
        }
    }
    let mut short: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    let expected = std::mem::size_of::<libc::proc_bsdshortinfo>() as libc::c_int;
    let got = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDT_SHORTBSDINFO,
            0,
            (&raw mut short).cast(),
            expected,
        )
    };
    if got == expected {
        let raw_bytes: &[u8] = unsafe {
            std::slice::from_raw_parts(short.pbsi_comm.as_ptr().cast::<u8>(), short.pbsi_comm.len())
        };
        if let Some(name) = cstr_from_bytes(raw_bytes) {
            return Some(name);
        }
    }
    pid_path(pid).and_then(|p| path_file_name(&p))
}

#[cfg(target_os = "macos")]
pub(crate) fn pid_short_name_and_system(pid: u32) -> (Option<String>, bool) {
    if let Some(path) = pid_path(pid) {
        let is_system = is_macos_system_executable(&path);
        let name = path_file_name(&path).or_else(|| pid_short_name(pid));
        (name, is_system)
    } else {
        (pid_short_name(pid), false)
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn pid_ppid_and_comm(pid: u32) -> Option<(u32, String)> {
    if pid == 0 {
        return None;
    }
    let mut short: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    let expected = std::mem::size_of::<libc::proc_bsdshortinfo>() as libc::c_int;
    let got = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDT_SHORTBSDINFO,
            0,
            (&raw mut short).cast(),
            expected,
        )
    };
    if got != expected {
        return None;
    }
    let comm = pid_path(pid).or_else(|| {
        let raw_bytes: &[u8] = unsafe {
            std::slice::from_raw_parts(short.pbsi_comm.as_ptr().cast::<u8>(), short.pbsi_comm.len())
        };
        cstr_from_bytes(raw_bytes)
    })?;
    Some((short.pbsi_ppid, comm))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::{
        list_all_pids, pid_cwd, pid_ppid_and_comm, pid_short_name, user_ps_snapshot_native,
    };

    #[test]
    fn user_ps_snapshot_native_includes_current_process() {
        let raw = user_ps_snapshot_native().expect("libproc user snapshot");
        let self_pid = std::process::id().to_string();
        let line = raw
            .lines()
            .find(|l| l.split_whitespace().next() == Some(self_pid.as_str()))
            .expect("current pid present in user_ps_snapshot_native");
        let parts: Vec<&str> = line.split_whitespace().collect();
        assert!(parts.len() >= 7, "expected 7+ columns, got: {line}");
        assert!(parts[1].parse::<u32>().is_ok());
        assert!(parts[3].contains(':'));
        assert!(parts[4].parse::<f64>().is_ok());
        assert!(parts[5].parse::<u64>().is_ok());
    }

    #[test]
    fn libproc_helpers_inspect_current_process() {
        let self_pid = std::process::id();
        let pids = list_all_pids().expect("list_all_pids");
        assert!(pids.contains(&(self_pid as libc::pid_t)));

        let expected_cwd = std::env::current_dir()
            .ok()
            .and_then(|p| p.canonicalize().ok())
            .map(|p| p.to_string_lossy().into_owned());
        let actual_cwd = pid_cwd(self_pid).and_then(|p| {
            std::path::Path::new(&p)
                .canonicalize()
                .ok()
                .map(|c| c.to_string_lossy().into_owned())
        });
        assert_eq!(actual_cwd, expected_cwd);

        assert!(pid_short_name(self_pid).is_some());
        let (ppid, comm) = pid_ppid_and_comm(self_pid).expect("pid_ppid_and_comm");
        assert!(ppid > 0);
        assert!(!comm.is_empty());
    }
}
