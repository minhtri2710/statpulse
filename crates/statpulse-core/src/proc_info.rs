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
#[cfg(target_os = "macos")]
static SHARED_UID_PROCS: Mutex<Option<(Instant, Arc<Vec<NativeUidProcessSample>>)>> =
    Mutex::new(None);
/// Resolved path plus the kernel `pbi_comm` it was resolved under; `exec` keeps
/// the PID and start time but changes `pbi_comm`.
#[cfg(target_os = "macos")]
type PidPathMap = HashMap<(u32, u64), ([libc::c_char; 16], Arc<str>)>;
pub(crate) type CpuPrevMap = HashMap<u32, (Instant, u64)>;
#[cfg(target_os = "macos")]
#[derive(Default)]
struct UidScanState {
    paths: PidPathMap,
    cpu_prev: CpuPrevMap,
}
#[cfg(target_os = "macos")]
static UID_SCAN_STATE: OnceLock<Mutex<UidScanState>> = OnceLock::new();
static UID_CPU_PREV: OnceLock<Mutex<CpuPrevMap>> = OnceLock::new();

#[cfg(any(test, target_os = "macos"))]
pub(crate) fn compute_cpu_percent_delta(
    prev_map: &CpuPrevMap,
    next_prev: &mut CpuPrevMap,
    pid: u32,
    total_cpu_ns: u64,
    now: Instant,
) -> f64 {
    let pcpu = match prev_map.get(&pid) {
        Some(&(prev_at, prev_ns)) => {
            let wall_ns = now.duration_since(prev_at).as_nanos() as f64;
            if wall_ns > 0.0 && total_cpu_ns >= prev_ns {
                ((total_cpu_ns - prev_ns) as f64 / wall_ns) * 100.0
            } else {
                0.0
            }
        }
        None => 0.0,
    };
    next_prev.insert(pid, (now, total_cpu_ns));
    pcpu
}

pub(crate) fn fresh_shared_ps_snapshot() -> Option<Arc<String>> {
    let guard = SHARED_PS.lock().unwrap_or_else(|e| e.into_inner());
    let (captured_at, table) = guard.as_ref()?;
    (captured_at.elapsed() < SHARED_PS_TTL).then(|| table.clone())
}

pub(crate) fn trim_caches() {
    if let Ok(mut guard) = SHARED_PS.try_lock() {
        *guard = None;
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(mut guard) = SHARED_UID_PROCS.try_lock() {
            *guard = None;
        }
        if let Some(state) = UID_SCAN_STATE.get() {
            if let Ok(mut guard) = state.try_lock() {
                if guard.paths.capacity() > 256 {
                    guard.paths.shrink_to(64);
                }
                if guard.cpu_prev.capacity() > 256 {
                    guard.cpu_prev.shrink_to(64);
                }
            }
        }
    }
    if let Some(prev) = UID_CPU_PREV.get() {
        if let Ok(mut guard) = prev.try_lock() {
            if guard.capacity() > 256 {
                guard.shrink_to(64);
            }
        }
    }
}

pub(crate) fn format_etime(elapsed_secs: u64) -> String {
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
        #[cfg(target_os = "macos")]
        let comm = if is_script_interpreter(&p.comm) {
            resolve_interpreter_agent_comm(p.pid, p.comm.clone()).0
        } else {
            p.comm.clone()
        };
        #[cfg(not(target_os = "macos"))]
        let comm = &p.comm;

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
            p.pid, p.ppid, state, etime, pcpu, p.rss_kb, comm
        );
    }
    *prev_guard = next_prev;
    Some(out)
}

#[cfg(target_os = "macos")]
pub(crate) struct NativeUidPsRow {
    pub pid: u32,
    pub ppid: u32,
    pub etime: String,
    pub pcpu: f64,
    pub rss_kb: u64,
    pub comm: String,
}

#[cfg(target_os = "macos")]
pub(crate) fn native_uid_ps_rows() -> Option<Vec<NativeUidPsRow>> {
    let samples = shared_uid_process_samples()?;
    let now_epoch_sec = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let mut rows = Vec::with_capacity(samples.len());

    for s in samples.iter() {
        rows.push(NativeUidPsRow {
            pid: s.pid,
            ppid: s.ppid,
            etime: format_etime(now_epoch_sec.saturating_sub(s.start_sec)),
            pcpu: round1(s.pcpu),
            rss_kb: s.rss_kb,
            comm: s.comm.to_string(),
        });
    }
    Some(rows)
}

#[cfg(target_os = "macos")]
pub(crate) fn self_process_cost_native() -> Option<(f64, f64)> {
    let pid = std::process::id();
    let mut info: libc::proc_taskallinfo = unsafe { std::mem::zeroed() };
    let expected = std::mem::size_of::<libc::proc_taskallinfo>() as libc::c_int;
    let got = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTASKALLINFO,
            0,
            (&raw mut info).cast(),
            expected,
        )
    };
    if got != expected {
        return None;
    }
    let (numer, denom) = mach_timebase();
    let raw_ticks = info
        .ptinfo
        .pti_total_user
        .saturating_add(info.ptinfo.pti_total_system);
    let total_cpu_ns = (raw_ticks / denom)
        .saturating_mul(numer)
        .saturating_add(((raw_ticks % denom).saturating_mul(numer)) / denom);
    let now = Instant::now();
    let prev_lock = UID_CPU_PREV.get_or_init(|| Mutex::new(HashMap::new()));
    let mut prev_guard = prev_lock.lock().unwrap_or_else(|e| e.into_inner());
    let pcpu = match prev_guard.get(&pid) {
        Some(&(prev_at, prev_ns)) => {
            let wall_ns = now.duration_since(prev_at).as_nanos() as f64;
            if wall_ns > 0.0 && total_cpu_ns >= prev_ns {
                ((total_cpu_ns - prev_ns) as f64 / wall_ns) * 100.0
            } else {
                0.0
            }
        }
        None => 0.0,
    };
    prev_guard.insert(pid, (now, total_cpu_ns));
    let mem_mb = round1((info.ptinfo.pti_resident_size / 1024) as f64 / 1024.0);
    Some((round1(pcpu), mem_mb))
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
    if let Some(tool) = versioned_install_name(trimmed) {
        return tool;
    }
    let base = trimmed.rsplit('/').next().unwrap_or(trimmed);
    base.strip_prefix('-').unwrap_or(base)
}

/// `claude` for `…/claude/versions/2.1.357`: self-updating installs name the
/// executable after its version, so the tool name is two directories up.
fn versioned_install_name(path: &str) -> Option<&str> {
    let (dir, file) = path.rsplit_once('/')?;
    if !file.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let tool = dir.strip_suffix("/versions")?.rsplit('/').next()?;
    (!tool.is_empty()).then_some(tool)
}

pub(crate) fn canonical_process_name(comm: &str) -> String {
    canonical_process_name_str(comm).to_string()
}

pub(crate) fn classify_coding_agent(comm: &str) -> Option<&'static str> {
    let canonical = canonical_process_name_str(comm);
    if canonical.eq_ignore_ascii_case("claude") || canonical.eq_ignore_ascii_case("claude code") {
        Some("Claude Code")
    } else if canonical.eq_ignore_ascii_case("codex") {
        Some("Codex")
    } else if canonical.eq_ignore_ascii_case("cursor") {
        Some("Cursor")
    } else if canonical.eq_ignore_ascii_case("agy") || canonical.eq_ignore_ascii_case("antigravity")
    {
        Some("Antigravity")
    } else if canonical.eq_ignore_ascii_case("windsurf") {
        Some("Windsurf")
    } else if canonical.eq_ignore_ascii_case("aider") {
        Some("Aider")
    } else if canonical.eq_ignore_ascii_case("opencode") {
        Some("OpenCode")
    } else if canonical.eq_ignore_ascii_case("pi")
        || canonical.eq_ignore_ascii_case("pi-coding-agent")
    {
        Some("Pi")
    } else if canonical == "gemini" {
        // Exact case: `Gemini.app` is not the CLI.
        Some("Gemini CLI")
    } else {
        None
    }
}

pub(crate) fn classify_ai_agent(comm: &str) -> Option<&'static str> {
    if let Some(coding) = classify_coding_agent(comm) {
        return Some(coding);
    }
    if canonical_process_name_str(comm).eq_ignore_ascii_case("ollama") {
        Some("Ollama")
    } else {
        None
    }
}

pub(crate) fn is_script_interpreter(comm: &str) -> bool {
    let base = canonical_process_name_str(comm);
    base.eq_ignore_ascii_case("node")
        || base.eq_ignore_ascii_case("nodejs")
        || base.eq_ignore_ascii_case("bun")
        || base.eq_ignore_ascii_case("deno")
        || base.eq_ignore_ascii_case("python")
        || base.eq_ignore_ascii_case("python3")
        || base.get(..8).is_some_and(|p| {
            p.eq_ignore_ascii_case("python3.") || p.eq_ignore_ascii_case("python2.")
        })
}

pub(crate) fn parse_procargs2_argv(raw: &[u8], max_args: usize) -> Vec<String> {
    let Some(argc_bytes) = raw.get(..std::mem::size_of::<i32>()) else {
        return Vec::new();
    };
    let argc = i32::from_ne_bytes(argc_bytes.try_into().unwrap_or([0; 4]));
    if argc <= 0 || max_args == 0 {
        return Vec::new();
    }

    let mut i = std::mem::size_of::<i32>();
    // Skip exec_path and NUL alignment padding before argv[0].
    while i < raw.len() && raw[i] != 0 {
        i += 1;
    }
    while i < raw.len() && raw[i] == 0 {
        i += 1;
    }

    let limit = (argc as usize).min(max_args);
    let mut argv = Vec::with_capacity(limit);
    while i < raw.len() && argv.len() < limit {
        let start = i;
        while i < raw.len() && raw[i] != 0 {
            i += 1;
        }
        // Stop on an empty slot (e.g. after uv_set_process_title zeroes remaining
        // argv slots) so we never bleed past the NUL padding into envp.
        if start == i {
            break;
        }
        argv.push(String::from_utf8_lossy(&raw[start..i]).into_owned());
        if i < raw.len() && raw[i] == 0 {
            i += 1;
        }
    }
    argv
}

fn classify_coding_agent_from_script_path(path: &str) -> Option<&'static str> {
    if let Some(agent) = classify_coding_agent(path) {
        return Some(agent);
    }
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    for (idx, &seg) in segments.iter().enumerate() {
        if !seg.eq_ignore_ascii_case("node_modules") {
            continue;
        }
        let Some(&next) = segments.get(idx + 1) else {
            continue;
        };
        let pkg = if next.starts_with('@') {
            segments.get(idx + 2).copied()
        } else {
            Some(next)
        };
        if let Some(pkg_name) = pkg {
            if pkg_name.eq_ignore_ascii_case("pi-coding-agent") {
                return Some("Pi");
            }
            if pkg_name.eq_ignore_ascii_case("claude-code") {
                return Some("Claude Code");
            }
            if pkg_name.eq_ignore_ascii_case("codex") {
                return Some("Codex");
            }
            if pkg_name.eq_ignore_ascii_case("gemini-cli") {
                return Some("Gemini CLI");
            }
        }
    }
    None
}

pub(crate) fn resolve_agent_comm_from_argv(argv: &[String]) -> Option<String> {
    let first = argv.first()?.trim();
    if !first.is_empty() {
        if classify_coding_agent(first).is_some() {
            return Some(first.to_string());
        }
        if let Some(tok) = first.split_whitespace().next() {
            if classify_coding_agent(tok).is_some() {
                return Some(tok.to_string());
            }
        }
    }

    let mut idx = 1;
    while idx < argv.len() {
        let arg = argv[idx].trim();
        if arg.is_empty() || matches!(arg, "-e" | "--eval" | "-p" | "--print" | "-c" | "--") {
            break;
        }
        if arg == "-m" {
            if let Some(next) = argv.get(idx + 1).map(|s| s.trim()) {
                if classify_coding_agent(next).is_some() {
                    return Some(next.to_string());
                }
            }
            break;
        }
        if matches!(
            arg,
            "-r" | "--require"
                | "--import"
                | "--loader"
                | "--conditions"
                | "-C"
                | "--cwd"
                | "--env-file"
                | "-W"
                | "-X"
        ) {
            idx += 2;
            continue;
        }
        if arg.starts_with('-') {
            idx += 1;
            continue;
        }
        if classify_coding_agent(arg).is_some() {
            return Some(arg.to_string());
        }
        if let Some(agent_name) = classify_coding_agent_from_script_path(arg) {
            return match agent_name {
                "Pi" => Some("pi-coding-agent".to_string()),
                "Claude Code" => Some("claude".to_string()),
                "Codex" => Some("codex".to_string()),
                "Gemini CLI" => Some("gemini".to_string()),
                _ => Some(arg.to_string()),
            };
        }
        break;
    }
    None
}

#[cfg(target_os = "macos")]
fn read_pid_procargs2_argv(pid: u32, max_args: usize) -> Option<Vec<String>> {
    if pid == 0 {
        return None;
    }
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    let mut len: libc::size_t = 0;
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            std::ptr::null_mut(),
            &raw mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || len < std::mem::size_of::<libc::c_int>() + 2 || len > 1_048_576 {
        return None;
    }
    let mut buf = vec![0_u8; len];
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            buf.as_mut_ptr().cast(),
            &raw mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || len < std::mem::size_of::<libc::c_int>() + 2 {
        return None;
    }
    let actual_len = len.min(buf.len());
    Some(parse_procargs2_argv(&buf[..actual_len], max_args))
}

#[cfg(target_os = "macos")]
fn resolve_interpreter_agent_comm(pid: u32, comm: String) -> (String, bool) {
    if !is_script_interpreter(&comm) {
        return (comm, false);
    }
    if let Some(argv) = read_pid_procargs2_argv(pid, 64) {
        if let Some(agent_comm) = resolve_agent_comm_from_argv(&argv) {
            return (agent_comm, true);
        }
    }
    (comm, false)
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
pub(crate) fn list_uid_pids() -> Option<Vec<libc::pid_t>> {
    list_pids_by(PROC_UID_ONLY, unsafe { libc::getuid() })
}

#[cfg(target_os = "macos")]
pub(crate) struct NativeUidProcessSample {
    pub pid: u32,
    pub ppid: u32,
    pub is_stopped: bool,
    pub start_sec: u64,
    /// CPU use since the previous scan; 0 for a PID first seen in this scan.
    pub pcpu: f64,
    pub rss_kb: u64,
    pub comm: Arc<str>,
}

#[cfg(target_os = "macos")]
pub(crate) fn shared_uid_process_samples() -> Option<Arc<Vec<NativeUidProcessSample>>> {
    let mut guard = SHARED_UID_PROCS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((captured_at, cached)) = guard.as_ref() {
        if captured_at.elapsed() < SHARED_PS_TTL {
            return Some(cached.clone());
        }
    }
    let samples = list_uid_process_samples()?;
    let arc = Arc::new(samples);
    *guard = Some((Instant::now(), arc.clone()));
    Some(arc)
}

#[cfg(target_os = "macos")]
pub(crate) fn list_uid_process_samples() -> Option<Vec<NativeUidProcessSample>> {
    let uid = unsafe { libc::getuid() };
    let pids = list_pids_by(PROC_UID_ONLY, uid)?;
    let (numer, denom) = mach_timebase();
    let expected = std::mem::size_of::<libc::proc_taskallinfo>() as libc::c_int;
    let mut path_buf = [0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // Held for the whole scan so a concurrent caller never sees it half-built.
    let mut state = UID_SCAN_STATE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut next_paths = HashMap::with_capacity(pids.len());
    let mut next_cpu = HashMap::with_capacity(pids.len());
    let now = Instant::now();
    let mut out = Vec::with_capacity(pids.len());
    let now_epoch_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
        .unwrap_or(0);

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

        let pid_u32 = pid as u32;
        let start_sec = info.pbsd.pbi_start_tvsec;
        let kernel_comm = info.pbsd.pbi_comm;
        let cached = state
            .paths
            .remove(&(pid_u32, start_sec))
            .filter(|(seen_comm, _)| *seen_comm == kernel_comm);
        let comm: Arc<str> = if let Some((_, cached)) = cached {
            next_paths.insert((pid_u32, start_sec), (kernel_comm, Arc::clone(&cached)));
            cached
        } else {
            let plen = unsafe {
                libc::proc_pidpath(pid, path_buf.as_mut_ptr().cast(), path_buf.len() as u32)
            };
            let resolved = if plen > 0 {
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
            let Some(resolved) = resolved else {
                continue;
            };
            let is_interp = is_script_interpreter(&resolved);
            let (resolved, matched_agent) = if is_interp {
                resolve_interpreter_agent_comm(pid_u32, resolved)
            } else {
                (resolved, false)
            };
            let arc: Arc<str> = Arc::from(resolved);
            let should_cache =
                !is_interp || matched_agent || now_epoch_sec.saturating_sub(start_sec) > 3;
            if should_cache {
                next_paths.insert((pid_u32, start_sec), (kernel_comm, Arc::clone(&arc)));
            }
            arc
        };

        out.push(NativeUidProcessSample {
            pid: pid_u32,
            ppid: info.pbsd.pbi_ppid,
            is_stopped: info.pbsd.pbi_status == SSTOP_STATUS,
            start_sec,
            pcpu: compute_cpu_percent_delta(
                &state.cpu_prev,
                &mut next_cpu,
                pid_u32,
                total_cpu_ns,
                now,
            ),
            rss_kb: info.ptinfo.pti_resident_size / 1024,
            comm,
        });
    }

    *state = UidScanState {
        paths: next_paths,
        cpu_prev: next_cpu,
    };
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
    if let Some(tool) = versioned_install_name(path) {
        return Some(tool.to_string());
    }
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
            if name.starts_with(|c: char| c.is_ascii_digit()) {
                if let Some(tool) = pid_path(pid).as_deref().and_then(versioned_install_name) {
                    return Some(tool.to_string());
                }
            }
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
    let (comm, _) = resolve_interpreter_agent_comm(pid, comm);
    Some((short.pbsi_ppid, comm))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{
        classify_ai_agent, is_script_interpreter, parse_procargs2_argv,
        resolve_agent_comm_from_argv,
    };
    #[cfg(target_os = "macos")]
    use super::{
        list_all_pids, list_uid_process_samples, pid_cwd, pid_ppid_and_comm, pid_short_name,
        user_ps_snapshot_native,
    };

    #[cfg(target_os = "macos")]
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

    #[cfg(target_os = "macos")]
    #[test]
    fn uid_samples_follow_exec_within_the_same_pid() {
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "read _; exec /bin/sleep 30"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("spawn sh");
        let pid = child.id();
        let comm_of = || {
            list_uid_process_samples()
                .expect("uid samples")
                .into_iter()
                .find(|s| s.pid == pid)
                .map(|s| s.comm.to_string())
        };
        let before = comm_of();
        drop(child.stdin.take());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while super::pid_path(pid).as_deref() != Some("/bin/sleep")
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let after = comm_of();
        let _ = child.kill();
        let _ = child.wait();
        assert_ne!(before.as_deref(), Some("/bin/sleep"));
        assert_eq!(after.as_deref(), Some("/bin/sleep"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn consumers_of_one_shared_sample_see_the_same_cpu_percent() {
        let self_cpu = || {
            super::native_uid_ps_rows()
                .expect("rows")
                .into_iter()
                .find(|r| r.pid == std::process::id())
                .expect("current pid")
                .pcpu
        };
        let _ = self_cpu();
        let busy_until = std::time::Instant::now() + std::time::Duration::from_millis(2200);
        while std::time::Instant::now() < busy_until {
            std::hint::spin_loop();
        }
        let first = self_cpu();
        let second = self_cpu();
        assert!(first > 0.0, "first consumer got {first}");
        assert!(second > 0.0, "second consumer got {second}");
    }

    #[cfg(target_os = "macos")]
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

    #[test]
    fn parse_procargs2_argv_handles_process_title_and_startup_layouts() {
        // After uv_set_process_title("pi"): argc=2, exec_path, alignment NULs, "pi",
        // trailing NULs over old argv[1], then envp. Must stop before envp.
        let mut raw_title = Vec::new();
        raw_title.extend_from_slice(&2_i32.to_ne_bytes());
        raw_title.extend_from_slice(b"/Users/dev/.local/share/mise/installs/node/lts/bin/node");
        raw_title.extend_from_slice(&[0; 5]);
        raw_title.extend_from_slice(b"pi");
        raw_title.extend_from_slice(&[0; 24]);
        raw_title.extend_from_slice(b"STARSHIP_SHELL=fish\0PATH=/usr/bin\0");
        assert_eq!(parse_procargs2_argv(&raw_title, 8), vec!["pi"]);

        // Startup / wrapper layout before uv_set_process_title:
        let mut raw_startup = Vec::new();
        raw_startup.extend_from_slice(&2_i32.to_ne_bytes());
        raw_startup.extend_from_slice(b"/opt/homebrew/bin/node\0\0\0");
        raw_startup.extend_from_slice(
            b"node\0/Users/dev/.pi/agent/install/releases/1.8.0/node_modules/.bin/pi\0",
        );
        assert_eq!(
            parse_procargs2_argv(&raw_startup, 8),
            vec![
                "node",
                "/Users/dev/.pi/agent/install/releases/1.8.0/node_modules/.bin/pi"
            ]
        );

        // Standard multi-arg native binary:
        let mut raw_agy = Vec::new();
        raw_agy.extend_from_slice(&2_i32.to_ne_bytes());
        raw_agy.extend_from_slice(b"/opt/homebrew/bin/agy\0\0\0");
        raw_agy.extend_from_slice(b"agy\0--dangerously-skip-permissions\0TMPDIR=/tmp\0");
        assert_eq!(
            parse_procargs2_argv(&raw_agy, 8),
            vec!["agy", "--dangerously-skip-permissions"]
        );
    }

    #[test]
    fn resolve_agent_comm_from_argv_classifies_agents_without_false_positives() {
        let cases = [
            (vec!["pi"], Some("Pi")),
            (vec!["pi --model glm-5"], Some("Pi")),
            (
                vec![
                    "node",
                    "/Users/dev/.pi/agent/install/releases/1.8.0/node_modules/.bin/pi",
                ],
                Some("Pi"),
            ),
            (
                vec![
                    "node",
                    "--no-warnings",
                    "/Users/dev/.pi/agent/install/releases/1.8.0/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js",
                ],
                Some("Pi"),
            ),
            (vec!["python3", "-m", "aider"], Some("Aider")),
            (
                vec!["node", "--no-warnings=DEP0040", "/opt/homebrew/bin/gemini"],
                Some("Gemini CLI"),
            ),
            (
                vec![
                    "/opt/homebrew/bin/node",
                    "--max-old-space-size=8192",
                    "/opt/homebrew/lib/node_modules/@google/gemini-cli/bundle/gemini.js",
                ],
                Some("Gemini CLI"),
            ),
        ];
        for (argv, expected) in cases {
            let owned: Vec<String> = argv.iter().map(|s| (*s).to_string()).collect();
            let resolved = resolve_agent_comm_from_argv(&owned);
            let classified = resolved.as_deref().and_then(classify_ai_agent);
            assert_eq!(classified, expected, "argv={argv:?}, resolved={resolved:?}");
        }

        let negatives = [
            vec!["node", "server.js", "pi"],
            vec!["node", "-e", "pi"],
            vec!["node", "/Users/dev/claude-code/server.js"],
            vec!["python3", "-c", "print('aider')"],
            vec!["node", "/Users/dev/gemini-cli/server.js"],
        ];
        for argv in negatives {
            let owned: Vec<String> = argv.iter().map(|s| (*s).to_string()).collect();
            assert_eq!(
                resolve_agent_comm_from_argv(&owned),
                None,
                "unexpected match for {argv:?}"
            );
        }
    }

    #[test]
    fn versioned_installs_are_named_after_the_tool() {
        let claude = "/Users/dev/.local/share/claude/versions/2.1.357";
        assert_eq!(super::canonical_process_name_str(claude), "claude");
        assert_eq!(classify_ai_agent(claude), Some("Claude Code"));
        for (path, name) in [
            ("/Users/dev/.nvm/versions/node/v20.1.0/bin/node", "node"),
            ("/opt/tool/versions/run", "run"),
            ("/versions/2.1.357", "2.1.357"),
            ("2.1.357", "2.1.357"),
        ] {
            assert_eq!(super::canonical_process_name_str(path), name, "{path}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn libproc_names_resolve_versioned_installs() {
        // Deleted only once the child exited, so not after a failure.
        let root = tempfile::tempdir().expect("tempdir").keep();
        let dir = root.join("claude/versions");
        std::fs::create_dir_all(&dir).expect("create versions dir");
        let exe = dir.join("2.1.357");
        std::fs::copy(std::env::current_exe().expect("test exe"), &exe).expect("copy test exe");
        let mut child = std::process::Command::new(&exe)
            .args([
                "--ignored",
                "--exact",
                "--nocapture",
                "proc_info::tests::versioned_install_child",
            ])
            .env("STATPULSE_VERSIONED_CHILD", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("spawn versioned binary");
        wait_for_versioned_children(child.stdout.take().expect("child stdout"), 1);
        let pid = child.id();
        let short = pid_short_name(pid);
        let port_name = super::pid_short_name_and_system(pid).0;
        let sampled = list_uid_process_samples()
            .expect("uid samples")
            .into_iter()
            .find(|s| s.pid == pid)
            .and_then(|s| classify_ai_agent(&s.comm));
        let parent = pid_ppid_and_comm(pid).and_then(|(_, comm)| classify_ai_agent(&comm));
        drop(child.stdin.take());
        let _ = child.kill();
        child.wait().expect("child exit");
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(short.as_deref(), Some("claude"));
        assert_eq!(port_name.as_deref(), Some("claude"));
        assert_eq!(sampled, Some("Claude Code"));
        assert_eq!(parent, Some("Claude Code"));
    }

    /// Waits until that many `versioned_install_child` processes run. macOS
    /// still checks a new executable while it starts, and its syspolicyd crashed
    /// when the file was deleted right after the start.
    pub(crate) fn wait_for_versioned_children(
        output: impl std::io::Read + Send + 'static,
        count: usize,
    ) {
        let (started, starts) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufRead::lines(std::io::BufReader::new(output)) {
                if line.is_ok_and(|line| line.contains("versioned child runs")) {
                    let _ = started.send(());
                }
            }
        });
        for _ in 0..count {
            starts
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("child started");
        }
    }

    #[test]
    #[ignore = "child process body for libproc_names_resolve_versioned_installs"]
    fn versioned_install_child() {
        if std::env::var_os("STATPULSE_VERSIONED_CHILD").is_none() {
            return;
        }
        println!("versioned child runs");
        let _ = std::io::Read::read(&mut std::io::stdin(), &mut [0_u8; 1]);
    }

    #[test]
    fn is_script_interpreter_matches_runtimes_only() {
        assert!(is_script_interpreter("/Users/dev/.local/bin/node"));
        assert!(is_script_interpreter("/opt/homebrew/bin/bun"));
        assert!(is_script_interpreter("/opt/homebrew/bin/python3.12"));
        assert!(is_script_interpreter(
            "/Library/Frameworks/Python.framework/Versions/3.12/Resources/Python.app/Contents/MacOS/Python"
        ));

        assert!(!is_script_interpreter("/opt/homebrew/bin/agy"));
        assert!(!is_script_interpreter(
            "/Applications/Cursor.app/Contents/MacOS/Cursor"
        ));
        assert!(!is_script_interpreter("/sbin/ping"));
    }
}
