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

pub(crate) fn canonical_process_name(comm: &str) -> String {
    let trimmed = comm.trim();
    if let Some(app_idx) = trimmed.find(".app/") {
        let app_prefix = &trimmed[..app_idx];
        let app_name = app_prefix.rsplit('/').next().unwrap_or(app_prefix);
        if !app_name.is_empty() {
            return app_name.to_string();
        }
    }
    let base = trimmed.rsplit('/').next().unwrap_or(trimmed);
    base.strip_prefix('-').unwrap_or(base).to_string()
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

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::user_ps_snapshot_native;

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
}
