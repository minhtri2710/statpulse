use super::model_pricing::{cost_usd, Tokens};
use super::{cmd_stdout, parse_ps_rows, split_token, PsRow, SwrCache};
use crate::application_preferences::contract::QuickSwitchId;
use crate::ports::{self, ListeningPort};
use crate::proc_info::{
    canonical_process_name, classify_ai_agent, find_cli_binary, http_get_localhost,
    is_dev_server_binary, round1, round2,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AgentSessionItem {
    pub agent_name: String,
    pub primary_pid: u32,
    pub process_count: u32,
    pub cpu_percent: f64,
    pub memory_mb: f64,
    pub uptime: String,
    pub ports: Vec<u16>,
    pub children: Vec<String>,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub project_path: Option<String>,
    #[serde(default)]
    pub git_branch: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub last_tool: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LaunchAgentItem {
    pub label: String,
    pub plist_path: String,
    pub program: String,
    pub scope: String,
    pub signed: bool,
    pub authority: Option<String>,
    pub binary_exists: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuickSwitchState {
    pub dark_mode: bool,
    pub show_hidden_files: bool,
    pub show_desktop_icons: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OrphanedProcessItem {
    pub pid: u32,
    pub name: String,
    pub command: String,
    pub cpu_percent: f64,
    pub memory_mb: f64,
    pub port: Option<u16>,
    /// Identifies the process behind a listed PID; 0 when it is unknown.
    #[serde(skip)]
    pub start_sec: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessInspection {
    pub pid: u32,
    pub name: String,
    pub executable_path: String,
    pub cwd: Option<String>,
    pub arch: String,
    pub parent_pid: u32,
    pub parent_name: String,
    pub user: String,
    pub cpu_time: String,
    pub elapsed_time: String,
    pub team_id: Option<String>,
    pub authority: Option<String>,
    pub notarized: bool,
    pub hardened_runtime: bool,
    pub sandboxed: bool,
    pub open_files: Vec<String>,
}

fn default_ollama_runtime() -> String {
    "Ollama".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OllamaModelItem {
    pub name: String,
    pub id: String,
    pub size_gb: f64,
    pub processor: String,
    pub until: String,
    #[serde(default = "default_ollama_runtime")]
    pub runtime: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AiModelUsageBreakdown {
    pub model: String,
    pub tokens_24h: u64,
    /// `None` when no part of the cost is known.
    pub cost_usd_24h: Option<f64>,
    /// Tokens the cost leaves out because their price is not known.
    #[serde(default)]
    pub unpriced_tokens_24h: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AiProjectUsageBreakdown {
    pub project: String,
    pub tokens_24h: u64,
    pub cost_usd_24h: Option<f64>,
    #[serde(default)]
    pub unpriced_tokens_24h: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AiTokenUsageSummary {
    #[serde(default)]
    pub window_1h_tokens: u64,
    pub window_5h_tokens: u64,
    pub window_24h_tokens: u64,
    #[serde(default)]
    pub window_7d_tokens: u64,
    pub input_tokens_24h: u64,
    pub output_tokens_24h: u64,
    pub cache_read_tokens_24h: u64,
    #[serde(default)]
    pub cache_write_tokens_24h: u64,
    /// Each cost is `None` when no part of it is known, and leaves out the
    /// unpriced tokens of its window.
    #[serde(default)]
    pub estimated_cost_usd_1h: Option<f64>,
    #[serde(default)]
    pub estimated_cost_usd_24h: Option<f64>,
    #[serde(default)]
    pub estimated_cost_usd_7d: Option<f64>,
    #[serde(default)]
    pub unpriced_tokens_1h: u64,
    #[serde(default)]
    pub unpriced_tokens_24h: u64,
    #[serde(default)]
    pub unpriced_tokens_7d: u64,
    #[serde(default)]
    pub window_5h_reset_in_secs: Option<u64>,
    pub active_sessions_24h: u32,
    pub latest_model: Option<String>,
    #[serde(default)]
    pub by_model: Vec<AiModelUsageBreakdown>,
    #[serde(default)]
    pub by_project: Vec<AiProjectUsageBreakdown>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LlmBenchmarkResult {
    pub model: String,
    pub runtime: String,
    pub tokens: u32,
    pub elapsed_ms: u64,
    pub tokens_per_sec: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitWorktreeItem {
    pub path: String,
    pub branch: String,
    pub repo_name: String,
    pub head_short: String,
    pub dirty: bool,
    pub active_agent: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ContainerItem {
    pub id: String,
    pub name: String,
    pub image: String,
    pub status: String,
    pub ports: String,
    pub runtime: String,
}

static OLLAMA_CACHE: SwrCache<Vec<OllamaModelItem>> = SwrCache::new();

static CONTAINER_CACHE: SwrCache<Vec<ContainerItem>> = SwrCache::new();

static LAUNCH_AGENTS_CACHE: SwrCache<Vec<LaunchAgentItem>> = SwrCache::new();

static QUICK_SWITCH_CACHE: SwrCache<QuickSwitchState> = SwrCache::new();

static AI_TOKENS_CACHE: SwrCache<AiTokenUsageSummary> = SwrCache::new();

static WORKTREES_CACHE: SwrCache<Vec<GitWorktreeItem>> = SwrCache::new();

pub(super) fn clear_expanded_caches(keep_ai_tokens: bool) {
    OLLAMA_CACHE.clear();
    CONTAINER_CACHE.clear();
    // Launch agents and worktrees stay: a few KB that cost many processes to rebuild.
    if !keep_ai_tokens {
        AI_TOKENS_CACHE.clear();
        if let Ok(mut guard) = ai_file_usage_cache().lock() {
            guard.clear();
            guard.shrink_to_fit();
        }
    }
}

pub fn resolve_git_branch(project_path: &str) -> Option<String> {
    let dot_git = Path::new(project_path).join(".git");
    let head_path = if dot_git.is_dir() {
        dot_git.join("HEAD")
    } else if dot_git.is_file() {
        let content = std::fs::read_to_string(&dot_git).ok()?;
        let gitdir = content.trim().strip_prefix("gitdir:")?.trim();
        let resolved = if Path::new(gitdir).is_absolute() {
            PathBuf::from(gitdir)
        } else {
            Path::new(project_path).join(gitdir)
        };
        resolved.join("HEAD")
    } else {
        return None;
    };
    let head = std::fs::read_to_string(head_path).ok()?;
    let trimmed = head.trim();
    if let Some(branch) = trimmed.strip_prefix("ref: refs/heads/") {
        Some(branch.to_string())
    } else if trimmed.len() >= 7 {
        Some(trimmed.chars().take(7).collect())
    } else {
        None
    }
}

// Cheap yes/no probe for the keep-awake rule: same command classifier as the
// session list, but no ports, SSD, or network collection.
pub fn ai_agent_active() -> bool {
    // The shared sample already answers most calls without a `ps`; `ps` still
    // decides a "no" because it also lists the processes of other users.
    #[cfg(target_os = "macos")]
    if crate::proc_info::shared_uid_process_samples()
        .is_some_and(|rows| rows.iter().any(|p| classify_ai_agent(&p.comm).is_some()))
    {
        return true;
    }
    cmd_stdout("/bin/ps", &["-axo", "comm="]).is_some_and(|raw| {
        raw.lines()
            .any(|comm| classify_ai_agent(comm.trim()).is_some())
    })
}

fn is_same_agent_descendant(
    pid: u32,
    agent_name: &str,
    ppid_map: &HashMap<u32, u32>,
    agent_by_pid: &HashMap<u32, &'static str>,
) -> bool {
    let mut curr = pid;
    for _ in 0..2 {
        let Some(&ppid) = ppid_map.get(&curr) else {
            break;
        };
        if ppid <= 1 || ppid == curr {
            break;
        }
        if agent_by_pid.get(&ppid) == Some(&agent_name) {
            return true;
        }
        curr = ppid;
    }
    false
}

type SessionRoots<'a> = (HashMap<u32, Vec<&'a PsRow>>, Vec<(&'a PsRow, &'static str)>);

fn collect_session_roots(rows: &[PsRow]) -> SessionRoots<'_> {
    let mut children_by_ppid: HashMap<u32, Vec<&PsRow>> = HashMap::new();
    let mut ppid_map: HashMap<u32, u32> = HashMap::new();
    let mut agent_by_pid: HashMap<u32, &'static str> = HashMap::new();
    for row in rows {
        children_by_ppid.entry(row.ppid).or_default().push(row);
        ppid_map.insert(row.pid, row.ppid);
        if let Some(agent_name) = classify_ai_agent(&row.comm) {
            agent_by_pid.insert(row.pid, agent_name);
        }
    }
    let roots = rows
        .iter()
        .filter_map(|row| {
            let agent_name = agent_by_pid.get(&row.pid).copied()?;
            if is_same_agent_descendant(row.pid, agent_name, &ppid_map, &agent_by_pid) {
                None
            } else {
                Some((row, agent_name))
            }
        })
        .collect();
    (children_by_ppid, roots)
}

pub(super) fn detect_ai_agents_from_rows(
    rows: &[PsRow],
    ports: &[ListeningPort],
) -> Vec<AgentSessionItem> {
    let (children_by_ppid, roots) = collect_session_roots(rows);
    let root_pids: Vec<u32> = roots.iter().map(|(r, _)| r.pid).collect();
    let cwds = ports::resolve_pid_cwds(&root_pids);
    detect_ai_agents_inner(rows, &children_by_ppid, &roots, ports, &cwds)
}

pub fn detect_ai_agents(ps_raw: &str, ports: &[ListeningPort]) -> Vec<AgentSessionItem> {
    let rows = parse_ps_rows(ps_raw);
    detect_ai_agents_from_rows(&rows, ports)
}

pub(super) fn detect_ai_agents_fast_from_rows(
    rows: &[PsRow],
    ports: &[ListeningPort],
) -> Vec<AgentSessionItem> {
    let cwds = ports::cached_pid_cwds();
    let (children_by_ppid, roots) = collect_session_roots(rows);
    detect_ai_agents_inner(rows, &children_by_ppid, &roots, ports, &cwds)
}

pub fn detect_ai_agents_fast(ps_raw: &str, ports: &[ListeningPort]) -> Vec<AgentSessionItem> {
    let rows = parse_ps_rows(ps_raw);
    detect_ai_agents_fast_from_rows(&rows, ports)
}

#[cfg(test)]
pub fn detect_ai_agents_with_cwds(
    ps_raw: &str,
    ports: &[ListeningPort],
    cwds: &HashMap<u32, Option<String>>,
) -> Vec<AgentSessionItem> {
    let rows = parse_ps_rows(ps_raw);
    let (children_by_ppid, roots) = collect_session_roots(&rows);
    detect_ai_agents_inner(&rows, &children_by_ppid, &roots, ports, cwds)
}

fn detect_ai_agents_inner(
    rows: &[PsRow],
    children_by_ppid: &HashMap<u32, Vec<&PsRow>>,
    root_rows: &[(&PsRow, &'static str)],
    ports: &[ListeningPort],
    cwds: &HashMap<u32, Option<String>>,
) -> Vec<AgentSessionItem> {
    let mut ports_by_pid: HashMap<u32, Vec<u16>> = HashMap::new();
    for p in ports {
        ports_by_pid.entry(p.pid).or_default().push(p.port);
    }

    let mut grouped: BTreeMap<(String, Option<String>), Vec<&PsRow>> = BTreeMap::new();
    for &(row, agent_name) in root_rows {
        let cwd = cwds.get(&row.pid).and_then(|c| c.clone());
        grouped
            .entry((agent_name.to_string(), cwd))
            .or_default()
            .push(row);
    }

    let hook_states = crate::agent_hooks::latest_session_states();
    let mut sessions = Vec::new();
    for ((agent_name, project_path), roots) in grouped {
        let mut root_pids: HashSet<u32> = roots.iter().map(|r| r.pid).collect();
        let mut all_pids: HashSet<u32> = root_pids.clone();

        for _ in 0..2 {
            let mut next_pids = Vec::new();
            for pid in &root_pids {
                if let Some(children) = children_by_ppid.get(pid) {
                    for child in children {
                        if all_pids.insert(child.pid) {
                            next_pids.push(child.pid);
                        }
                    }
                }
            }
            root_pids = next_pids.into_iter().collect();
        }

        let mut cpu_sum = 0.0;
        let mut rss_sum = 0_u64;
        let mut primary_pid = 0_u32;
        let mut best_cpu = -1.0_f64;
        let mut uptime = String::from("0m");
        let mut child_names: Vec<String> = Vec::new();
        let mut seen_children = HashSet::new();
        let mut agent_ports = Vec::new();
        let mut seen_ports = HashSet::new();

        for row in rows {
            if !all_pids.contains(&row.pid) {
                continue;
            }
            cpu_sum += row.pcpu;
            rss_sum = rss_sum.saturating_add(row.rss_kb);
            if classify_ai_agent(&row.comm).is_some() && row.pcpu >= best_cpu {
                best_cpu = row.pcpu;
                primary_pid = row.pid;
                uptime = row.etime.clone();
            } else {
                let cname = canonical_process_name(&row.comm);
                if cname != agent_name && seen_children.insert(cname.clone()) {
                    child_names.push(cname);
                }
            }
            if let Some(ps) = ports_by_pid.get(&row.pid) {
                for &port in ps {
                    if seen_ports.insert(port) {
                        agent_ports.push(port);
                    }
                }
            }
        }

        agent_ports.sort_unstable();
        child_names.truncate(4);
        let git_branch = project_path.as_deref().and_then(resolve_git_branch);
        let matched_hook = hook_states.iter().find(|h| {
            let cwd_matches = project_path
                .as_deref()
                .zip(h.cwd.as_deref())
                .map(|(a, b)| a == b)
                .unwrap_or(false);
            let name_matches = match h.source.as_str() {
                "claude-code" => agent_name == "Claude Code",
                "codex" => agent_name == "Codex",
                _ => false,
            };
            cwd_matches || (h.cwd.is_none() && name_matches)
        });
        let status = if let Some(hook) = matched_hook {
            if hook.status == "waiting_approval" || hook.status == "needs_input" {
                hook.status.clone()
            } else if cpu_sum >= 2.5 || hook.status == "working" {
                "working".to_string()
            } else {
                "idle".to_string()
            }
        } else if cpu_sum >= 2.5 {
            "working".to_string()
        } else {
            "idle".to_string()
        };
        let last_tool = matched_hook.and_then(|h| h.last_tool.clone());
        let session_id = format!("{agent_name}:{primary_pid}");
        sessions.push(AgentSessionItem {
            agent_name,
            primary_pid,
            process_count: all_pids.len() as u32,
            cpu_percent: round1(cpu_sum),
            memory_mb: round1(rss_sum as f64 / 1024.0),
            uptime,
            ports: agent_ports,
            children: child_names,
            session_id,
            project_path,
            git_branch,
            status,
            last_tool,
        });
    }

    sessions.sort_by(|a, b| b.cpu_percent.total_cmp(&a.cpu_percent));
    sessions
}

pub(super) fn detect_orphaned_dev_servers_from_rows(
    rows: &[PsRow],
    ports: &[ListeningPort],
) -> Vec<OrphanedProcessItem> {
    let mut port_by_pid = HashMap::new();
    for p in ports {
        port_by_pid.entry(p.pid).or_insert(p.port);
    }

    let mut items = Vec::new();
    for row in rows {
        if row.ppid != 1 || row.pid <= 1 {
            continue;
        }
        if row.comm.contains(".app/Contents/") {
            continue;
        }
        if is_dev_server_binary(&row.comm) {
            items.push(OrphanedProcessItem {
                pid: row.pid,
                name: canonical_process_name(&row.comm),
                command: row.comm.clone(),
                cpu_percent: round1(row.pcpu),
                memory_mb: round1(row.rss_kb as f64 / 1024.0),
                port: port_by_pid.get(&row.pid).copied(),
                start_sec: process_start_sec(row.pid),
            });
        }
    }
    items.sort_by(|a, b| b.memory_mb.total_cmp(&a.memory_mb));
    items
}

pub fn detect_orphaned_dev_servers(
    ps_raw: &str,
    ports: &[ListeningPort],
) -> Vec<OrphanedProcessItem> {
    let rows = parse_ps_rows(ps_raw);
    detect_orphaned_dev_servers_from_rows(&rows, ports)
}

fn verify_user_owned_target_pid(pid: u32) -> Result<(), String> {
    if pid <= 1 || pid == std::process::id() {
        return Err("Refusing to signal system or self process.".into());
    }
    let output = Command::new("/bin/ps")
        .args(["-o", "uid=,comm=", "-p", &pid.to_string()])
        .output()
        .map_err(|e| format!("Failed to inspect target PID {pid}: {e}"))?;
    if !output.status.success() {
        return Err(format!("Process {pid} was not found."));
    }
    let line = String::from_utf8_lossy(&output.stdout);
    let trimmed = line.trim();
    let Some((uid_str, comm_str)) = split_token(trimmed) else {
        return Err(format!("Process {pid} has unreadable owner UID."));
    };
    let uid: u32 = uid_str
        .parse()
        .map_err(|_| format!("Process {pid} has unreadable owner UID."))?;
    let current_uid = unsafe { libc::geteuid() };
    if uid != current_uid {
        return Err(format!(
            "Process {pid} is owned by UID {uid}, not current user ({current_uid})."
        ));
    }
    let proc_name = canonical_process_name(comm_str);
    if matches!(
        proc_name.as_str(),
        "WindowServer" | "Dock" | "Finder" | "SystemUIServer" | "loginwindow"
    ) {
        return Err(format!(
            "Refusing to signal critical session process {proc_name}."
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessTarget {
    pid: u32,
    start: (u64, u64),
}

impl ProcessTarget {
    pub fn capture(pid: u32) -> Result<Self, String> {
        Self::read(pid).ok_or_else(|| format!("Could not verify the identity of process {pid}."))
    }

    /// Captures the process a row was listed for, refusing a PID that has been reused since.
    pub fn listed(pid: u32, start_sec: u64) -> Result<Self, String> {
        let target = Self::capture(pid)?;
        if target.start.0 != start_sec {
            return Err(format!("Process {pid} changed or exited."));
        }
        Ok(target)
    }

    pub fn pid(self) -> u32 {
        self.pid
    }

    #[cfg(target_os = "macos")]
    fn read(pid: u32) -> Option<Self> {
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of_val(&info) as libc::c_int;
        let got = unsafe {
            libc::proc_pidinfo(
                pid.try_into().ok()?,
                libc::PROC_PIDTBSDINFO,
                0,
                (&raw mut info).cast(),
                size,
            )
        };
        (got == size && info.pbi_pid == pid && info.pbi_start_tvsec != 0).then_some(Self {
            pid,
            start: (info.pbi_start_tvsec, info.pbi_start_tvusec),
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn read(_pid: u32) -> Option<Self> {
        None
    }

    fn started_before(self, time: std::time::SystemTime) -> bool {
        let (secs, micros) = self.start;
        std::time::UNIX_EPOCH + Duration::from_secs(secs) + Duration::from_micros(micros) < time
    }

    /// Runs `check` on the PID and confirms that it still names this process.
    fn verify_with<T>(self, check: impl FnOnce(u32) -> Result<T, String>) -> Result<T, String> {
        let result = check(self.pid);
        if Self::read(self.pid) != Some(self) {
            return Err(format!(
                "Process {} changed or exited. Refresh before trying again.",
                self.pid
            ));
        }
        result
    }

    pub fn terminate(self) -> Result<(), String> {
        self.verify_with(verify_user_owned_target_pid)?;
        send_termination_signal(self.pid)
    }

    pub fn set_paused(self, paused: bool) -> Result<(), String> {
        self.verify_with(verify_user_owned_target_pid)?;
        send_pause_signal(self.pid, paused)
    }

    pub fn inspect(self) -> Result<ProcessInspection, String> {
        self.verify_with(read_process_details)
    }
}

/// Start time of a PID, or 0 when it cannot be read.
pub(crate) fn process_start_sec(pid: u32) -> u64 {
    ProcessTarget::read(pid).map_or(0, |target| target.start.0)
}

fn verify_signal_target(pid: u32) -> Result<(), String> {
    match ProcessTarget::capture(pid) {
        Ok(target) => target.verify_with(verify_user_owned_target_pid),
        // The ownership check gives the clearer reason when it fails too.
        Err(e) => verify_user_owned_target_pid(pid).and(Err(e)),
    }
}

/// Terminates a PID taken from a listing that began at `listed_at`. A process
/// that started later only reuses the listed PID.
fn terminate_listed_process(pid: u32, listed_at: std::time::SystemTime) -> Result<(), String> {
    let target = ProcessTarget::capture(pid)?;
    if !target.started_before(listed_at) {
        return Err(format!(
            "Process {pid} changed or exited. Refresh before trying again."
        ));
    }
    target.terminate()
}

fn send_termination_signal(pid: u32) -> Result<(), String> {
    let rc = unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    if rc != 0 {
        return Err(format!(
            "Failed to send SIGTERM to process {pid}: {}",
            std::io::Error::last_os_error()
        ));
    }
    ports::invalidate_ports_cache();
    super::EXTRAS_CACHE.invalidate();
    Ok(())
}

pub fn set_process_paused(pid: u32, paused: bool) -> Result<(), String> {
    verify_signal_target(pid)?;
    send_pause_signal(pid, paused)
}

fn send_pause_signal(pid: u32, paused: bool) -> Result<(), String> {
    let sig = if paused { libc::SIGSTOP } else { libc::SIGCONT };
    let sig_name = if paused { "SIGSTOP" } else { "SIGCONT" };
    let rc = unsafe { libc::kill(pid as libc::pid_t, sig) };
    if rc != 0 {
        return Err(format!(
            "Failed to send {sig_name} to process {pid}: {}",
            std::io::Error::last_os_error()
        ));
    }
    super::EXTRAS_CACHE.invalidate();
    Ok(())
}

fn orphans_to_clean() -> Vec<OrphanedProcessItem> {
    let ps_raw =
        cmd_stdout("/bin/ps", &["-axo", "pid=,ppid=,etime=,pcpu=,rss=,comm="]).unwrap_or_default();
    let mut orphans = detect_orphaned_dev_servers(&ps_raw, &[]);
    // `ps` names a coding agent only by its interpreter; the app's list does not.
    #[cfg(target_os = "macos")]
    orphans.retain(|item| {
        crate::proc_info::pid_ppid_and_comm(item.pid)
            .is_some_and(|(_, comm)| is_dev_server_binary(&comm))
    });
    orphans
}

pub fn cleanup_orphaned_dev_servers() -> Result<u32, String> {
    let listed_at = std::time::SystemTime::now();
    let mut terminated = 0_u32;
    for item in orphans_to_clean() {
        if terminate_listed_process(item.pid, listed_at).is_ok() {
            terminated += 1;
        }
    }
    ports::invalidate_ports_cache();
    Ok(terminated)
}

#[derive(Debug, PartialEq, Eq)]
pub struct ParsedCodeSign {
    pub team_id: Option<String>,
    pub authority: Option<String>,
    pub notarized: bool,
    pub hardened_runtime: bool,
    pub sandboxed: bool,
}

pub fn parse_codesign_output(raw: &str) -> ParsedCodeSign {
    let mut team_id = None;
    let mut authority = None;
    let mut notarized = false;
    let mut hardened_runtime = false;
    let mut sandboxed = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("TeamIdentifier=") {
            if val != "not set" && !val.is_empty() {
                team_id = Some(val.to_string());
            }
        } else if let Some(val) = trimmed.strip_prefix("Authority=") {
            if authority.is_none() {
                authority = Some(val.to_string());
            }
            if val.contains("Developer ID")
                || val.contains("Apple Mac OS")
                || val.contains("Apple Root CA")
            {
                notarized = true;
            }
        } else if trimmed.starts_with("CodeDirectory ") && trimmed.contains("runtime") {
            hardened_runtime = true;
        } else if trimmed.contains("com.apple.security.app-sandbox") {
            sandboxed = true;
        }
    }

    ParsedCodeSign {
        team_id,
        authority,
        notarized,
        hardened_runtime,
        sandboxed,
    }
}

pub fn inspect_process_details(pid: u32) -> Result<ProcessInspection, String> {
    match ProcessTarget::capture(pid) {
        Ok(target) => target.inspect(),
        // macOS hides the start time of other users' processes.
        Err(_) => read_process_details(pid),
    }
}

/// Reads the details with several commands, each of which only knows the PID.
fn read_process_details(pid: u32) -> Result<ProcessInspection, String> {
    if pid == 0 {
        return Err("Invalid PID 0".into());
    }
    let ps_out = cmd_stdout(
        "/bin/ps",
        &[
            "-p",
            &pid.to_string(),
            "-o",
            "ppid=,user=,etime=,time=,flags=,comm=",
        ],
    )
    .ok_or_else(|| format!("Process {pid} is no longer running."))?;

    let line = ps_out
        .lines()
        .find(|l| !l.trim().is_empty())
        .ok_or_else(|| format!("Process {pid} was not found."))?
        .trim();

    let Some((ppid_s, r1)) = split_token(line) else {
        return Err("Failed to parse process info".into());
    };
    let Some((user_s, r2)) = split_token(r1) else {
        return Err("Failed to parse process info".into());
    };
    let Some((etime_s, r3)) = split_token(r2) else {
        return Err("Failed to parse process info".into());
    };
    let Some((time_s, r4)) = split_token(r3) else {
        return Err("Failed to parse process info".into());
    };
    let Some((flags_s, comm_s)) = split_token(r4) else {
        return Err("Failed to parse process info".into());
    };

    let parent_pid = ppid_s.parse::<u32>().unwrap_or(0);
    let flags = u32::from_str_radix(flags_s.trim(), 16).unwrap_or(0);
    let translated = (flags & 0x0002_0000) != 0;
    let arch = if translated {
        "x86_64 (Rosetta)".to_string()
    } else if cfg!(target_arch = "aarch64") {
        "arm64 (Apple Silicon)".to_string()
    } else {
        "x86_64".to_string()
    };

    let executable_path = comm_s.trim().to_string();
    let name = canonical_process_name(&executable_path);
    let parent_name = if parent_pid > 0 {
        cmd_stdout("/bin/ps", &["-p", &parent_pid.to_string(), "-o", "comm="])
            .map(|s| canonical_process_name(s.trim()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("PID {parent_pid}"))
    } else {
        "kernel_task".into()
    };

    let sign_target = if let Some(pos) = executable_path.find(".app/Contents/") {
        &executable_path[..pos + 4]
    } else {
        executable_path.as_str()
    };
    let codesign_raw = Command::new("/usr/bin/codesign")
        .args(["-dvv", "--entitlements", "-", sign_target])
        .output()
        .map(|o| {
            format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stderr),
                String::from_utf8_lossy(&o.stdout)
            )
        })
        .unwrap_or_default();
    let parsed_sign = parse_codesign_output(&codesign_raw);

    let cwd = cmd_stdout(
        "/usr/sbin/lsof",
        &["-a", "-d", "cwd", "-Fn", "-p", &pid.to_string()],
    )
    .and_then(|raw| ports::parse_lsof_cwd_output(&raw).get(&pid).cloned());

    let lsof_raw =
        cmd_stdout("/usr/sbin/lsof", &["-n", "-P", "-p", &pid.to_string()]).unwrap_or_default();
    let mut open_files = Vec::new();
    let mut seen_files = HashSet::new();
    for lline in lsof_raw.lines().skip(1) {
        let cols: Vec<&str> = lline.split_whitespace().collect();
        if cols.len() < 9 {
            continue;
        }
        let kind = cols[4];
        let name_col = cols[8..].join(" ");
        let interesting = matches!(kind, "IPv4" | "IPv6" | "unix")
            || (kind == "REG"
                && !name_col.starts_with("/System/")
                && !name_col.starts_with("/usr/lib")
                && !name_col.ends_with(".dylib")
                && !name_col.ends_with(".ttf")
                && !name_col.ends_with(".car"));
        if interesting && seen_files.insert(name_col.clone()) {
            open_files.push(format!("{kind} · {name_col}"));
            if open_files.len() >= 8 {
                break;
            }
        }
    }

    Ok(ProcessInspection {
        pid,
        name,
        executable_path,
        cwd,
        arch,
        parent_pid,
        parent_name,
        user: user_s.to_string(),
        cpu_time: time_s.to_string(),
        elapsed_time: etime_s.to_string(),
        team_id: parsed_sign.team_id,
        authority: parsed_sign.authority,
        notarized: parsed_sign.notarized,
        hardened_runtime: parsed_sign.hardened_runtime,
        sandboxed: parsed_sign.sandboxed,
        open_files,
    })
}

pub fn parse_ollama_ps(raw: &str) -> Vec<OllamaModelItem> {
    let mut items = Vec::new();
    for line in raw.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let name = cols[0].to_string();
        let id = cols[1].to_string();
        let size_val = cols[2].parse::<f64>().unwrap_or(0.0);
        let unit = cols[3];
        let size_gb = if unit.eq_ignore_ascii_case("MB") {
            round1(size_val / 1024.0)
        } else {
            round1(size_val)
        };
        let processor = cols
            .get(4..6)
            .map(|s| s.join(" "))
            .unwrap_or_else(|| "GPU".into());
        let until = if cols.len() > 6 {
            cols[6..].join(" ")
        } else {
            "Active".into()
        };
        items.push(OllamaModelItem {
            name,
            id,
            size_gb,
            processor,
            until,
            runtime: "Ollama".into(),
        });
    }
    items
}

pub fn parse_openai_models_json(raw: &str) -> Vec<String> {
    let body = raw.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or(raw);
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    val["data"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m["id"].as_str().map(str::trim).filter(|s| !s.is_empty()))
                .map(str::to_string)
                .take(4)
                .collect()
        })
        .unwrap_or_default()
}

fn probe_openai_runtime_models(port: u16, runtime: &str) -> Vec<OllamaModelItem> {
    let Some(text) = http_get_localhost(port, "/v1/models", 8192, 120) else {
        return Vec::new();
    };
    parse_openai_models_json(&text)
        .into_iter()
        .map(|model_id| OllamaModelItem {
            name: model_id.clone(),
            id: format!("{runtime}-{port}-{model_id}"),
            size_gb: 0.0,
            processor: "Unified Mem".into(),
            until: format!(":{port}"),
            runtime: runtime.into(),
        })
        .collect()
}

fn find_ollama_bin() -> Option<&'static str> {
    find_cli_binary(&["/opt/homebrew/bin/ollama", "/usr/local/bin/ollama"])
        .or_else(|| cmd_stdout("/usr/bin/which", &["ollama"]).map(|_| "ollama"))
}

fn local_llm_runtime(p: &ListeningPort) -> Option<&'static str> {
    let lower_proc = p.process_name.to_ascii_lowercase();
    if p.port == 1234 || lower_proc.contains("lmstudio") || lower_proc == "lms" {
        Some("LM Studio")
    } else if lower_proc.contains("llama-server") || lower_proc.contains("mlx") {
        Some("llama.cpp / MLX")
    } else if p.port == 8000 && lower_proc.contains("python") {
        Some("vLLM / MLX")
    } else {
        None
    }
}

/// The process that serves `runtime` on `port` in this port list.
fn find_llm_server<'a>(
    ports: &'a [ListeningPort],
    port: u16,
    runtime: &str,
) -> Option<&'a ListeningPort> {
    ports
        .iter()
        .find(|p| p.port == port && local_llm_runtime(p) == Some(runtime))
}

fn collect_ollama_models_uncached() -> Vec<OllamaModelItem> {
    let mut models = Vec::new();
    let addr = "127.0.0.1:11434".parse().unwrap();
    if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(35)).is_ok() {
        if let Some(items) = find_ollama_bin()
            .and_then(|bin| cmd_stdout(bin, &["ps"]))
            .map(|raw| parse_ollama_ps(&raw))
        {
            models.extend(items);
        }
    }
    let open_ports = ports::cached_listening_ports_snapshot();
    for p in open_ports {
        if let Some(rt) = local_llm_runtime(&p) {
            models.extend(probe_openai_runtime_models(p.port, rt));
        }
    }
    models
}

pub(super) fn collect_ollama_models() -> Vec<OllamaModelItem> {
    OLLAMA_CACHE.get_or_refresh(Duration::from_secs(6), collect_ollama_models_uncached)
}

pub fn unload_ollama_model(name: &str) -> Result<Vec<OllamaModelItem>, String> {
    if name.trim().is_empty() || name.contains(char::is_whitespace) {
        return Err("Invalid model name".into());
    }
    let bin = find_ollama_bin().ok_or_else(|| "ollama CLI not found".to_string())?;
    let out = Command::new(bin)
        .args(["stop", name.trim()])
        .output()
        .map_err(|e| format!("Failed to stop model {name}: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let fresh = collect_ollama_models_uncached();
    OLLAMA_CACHE.store(fresh.clone());
    super::EXTRAS_CACHE.invalidate();
    Ok(fresh)
}

pub fn stop_local_llm(id: &str, name: &str, runtime: &str) -> Result<Vec<OllamaModelItem>, String> {
    if runtime.eq_ignore_ascii_case("Ollama") {
        return unload_ollama_model(name);
    }
    if let Some(port) = id.split('-').find_map(|seg| seg.parse::<u16>().ok()) {
        // The cached list can be old: its PID may belong to another process now.
        ports::invalidate_ports_cache();
        let listed_at = std::time::SystemTime::now();
        let open_ports = ports::list_listening_ports_fast()?;
        if let Some(p) = find_llm_server(&open_ports, port, runtime) {
            if runtime.contains("LM Studio") {
                if let Some(lms) = find_cli_binary(&["/opt/homebrew/bin/lms", "/usr/local/bin/lms"])
                {
                    let _ = Command::new(lms).args(["unload", "--all"]).output();
                } else {
                    return Err("Use LM Studio UI or `lms` CLI to unload models.".into());
                }
            } else {
                terminate_listed_process(p.pid, listed_at)?;
            }
            let fresh = collect_ollama_models_uncached();
            OLLAMA_CACHE.store(fresh.clone());
            super::EXTRAS_CACHE.invalidate();
            return Ok(fresh);
        }
    }
    Err(format!("Unable to locate running server for {name}"))
}

pub fn benchmark_local_llm(
    id: &str,
    model: &str,
    runtime: &str,
) -> Result<LlmBenchmarkResult, String> {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    let port = if runtime.eq_ignore_ascii_case("Ollama") {
        11434
    } else {
        id.split('-')
            .find_map(|seg| seg.parse::<u16>().ok())
            .unwrap_or(1234)
    };

    let (path, payload) = if runtime.eq_ignore_ascii_case("Ollama") {
        (
            "/api/generate",
            serde_json::json!({
                "model": model,
                "prompt": "Count one to twelve in words.",
                "stream": false,
                "options": { "num_predict": 32, "temperature": 0 }
            }),
        )
    } else {
        (
            "/v1/chat/completions",
            serde_json::json!({
                "model": model,
                "messages": [{ "role": "user", "content": "Count one to twelve in words." }],
                "max_tokens": 32,
                "temperature": 0
            }),
        )
    };

    let body_str = payload.to_string();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body_str.len(),
        body_str
    );

    let start = std::time::Instant::now();
    let addr: std::net::SocketAddr = format!("127.0.0.1:{port}")
        .parse()
        .map_err(|e: std::net::AddrParseError| e.to_string())?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|e| format!("Failed to connect to {runtime} on :{port}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut raw = String::new();
    stream.read_to_string(&mut raw).map_err(|e| e.to_string())?;
    let wall_ms = start.elapsed().as_millis().max(1) as u64;

    let json_body = raw.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or(&raw);
    let val: serde_json::Value =
        serde_json::from_str(json_body).map_err(|e| format!("Invalid runtime response: {e}"))?;

    if let Some(eval_count) = val.get("eval_count").and_then(|v| v.as_u64()) {
        let eval_ns = val
            .get("eval_duration")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let elapsed_ms = if eval_ns > 0 {
            (eval_ns / 1_000_000).max(1)
        } else {
            wall_ms
        };
        let tps = round1((eval_count as f64) / (elapsed_ms as f64 / 1000.0));
        return Ok(LlmBenchmarkResult {
            model: model.to_string(),
            runtime: runtime.to_string(),
            tokens: eval_count as u32,
            elapsed_ms,
            tokens_per_sec: tps,
        });
    }

    let tokens = val
        .pointer("/usage/completion_tokens")
        .and_then(|v| v.as_u64())
        .or_else(|| {
            val.pointer("/choices/0/message/content")
                .and_then(|v| v.as_str())
                .map(|s| s.split_whitespace().count() as u64)
        })
        .unwrap_or(16);
    let tps = round1((tokens as f64) / (wall_ms as f64 / 1000.0));
    Ok(LlmBenchmarkResult {
        model: model.to_string(),
        runtime: runtime.to_string(),
        tokens: tokens as u32,
        elapsed_ms: wall_ms,
        tokens_per_sec: tps,
    })
}

pub fn parse_docker_ps(raw: &str, runtime: &str) -> Vec<ContainerItem> {
    let mut items = Vec::new();
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 4 {
            continue;
        }
        items.push(ContainerItem {
            id: cols[0].trim().to_string(),
            name: cols[1].trim().to_string(),
            image: cols[2].trim().to_string(),
            status: cols[3].trim().to_string(),
            ports: cols.get(4).map(|s| s.trim()).unwrap_or("").to_string(),
            runtime: runtime.to_string(),
        });
    }
    items
}

pub fn parse_docker_containers_json(raw: &str, runtime: &str) -> Option<Vec<ContainerItem>> {
    let arr: Vec<serde_json::Value> = serde_json::from_str(raw).ok()?;
    let mut items = Vec::with_capacity(arr.len());
    for entry in arr {
        let id: String = entry["Id"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(12)
            .collect();
        let name = entry["Names"]
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(|n| n.as_str())
                    .map(|n| n.trim_start_matches('/'))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let image = entry["Image"].as_str().unwrap_or("").to_string();
        let status = entry["Status"].as_str().unwrap_or("").to_string();
        let ports = entry["Ports"]
            .as_array()
            .map(|plist| {
                plist
                    .iter()
                    .filter_map(|p| {
                        let priv_port = p["PrivatePort"].as_u64()?;
                        let kind = p["Type"].as_str().unwrap_or("tcp");
                        if let Some(pub_port) = p["PublicPort"].as_u64() {
                            let ip = p["IP"].as_str().unwrap_or("0.0.0.0");
                            Some(format!("{ip}:{pub_port}->{priv_port}/{kind}"))
                        } else {
                            Some(format!("{priv_port}/{kind}"))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        if !id.is_empty() || !name.is_empty() {
            items.push(ContainerItem {
                id,
                name,
                image,
                status,
                ports,
                runtime: runtime.to_string(),
            });
        }
    }
    Some(items)
}

fn docker_socket_path() -> Option<(&'static str, PathBuf)> {
    if let Ok(home) = super::cache_cleanup::account_home() {
        let orb = home.join(".orbstack/run/docker.sock");
        if orb.exists() {
            return Some(("OrbStack", orb));
        }
        let docker = home.join(".docker/run/docker.sock");
        if docker.exists() {
            return Some(("Docker", docker));
        }
    }
    let sys_sock = PathBuf::from("/var/run/docker.sock");
    if sys_sock.exists() {
        return Some(("Docker", sys_sock));
    }
    None
}

fn query_docker_containers_socket(sock_path: &Path, runtime: &str) -> Option<Vec<ContainerItem>> {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;

    let mut stream = UnixStream::connect(sock_path).ok()?;
    let timeout = Some(Duration::from_millis(250));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    stream
        .write_all(b"GET /containers/json HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .ok()?;
    let mut raw = Vec::with_capacity(8192);
    let mut chunk = [0_u8; 4096];
    let max_bytes = 512 * 1024;
    while raw.len() < max_bytes {
        let to_read = (max_bytes - raw.len()).min(chunk.len());
        match stream.read(&mut chunk[..to_read]) {
            Ok(0) | Err(_) => break,
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let (headers, body) = text.split_once("\r\n\r\n")?;
    let status_ok = headers.lines().next().is_some_and(|l| l.contains(" 200 "));
    if !status_ok {
        return None;
    }
    parse_docker_containers_json(body.trim(), runtime)
}

fn find_docker_bin() -> Option<&'static str> {
    find_cli_binary(&["/opt/homebrew/bin/docker", "/usr/local/bin/docker"])
}

fn collect_containers_uncached() -> Vec<ContainerItem> {
    let Some((runtime, sock_path)) = docker_socket_path() else {
        return Vec::new();
    };
    if let Some(items) = query_docker_containers_socket(&sock_path, runtime) {
        return items;
    }
    if let Some(bin) = find_docker_bin() {
        cmd_stdout(
            bin,
            &[
                "ps",
                "--format",
                "{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.Status}}\t{{.Ports}}",
            ],
        )
        .map(|raw| parse_docker_ps(&raw, runtime))
        .unwrap_or_default()
    } else {
        Vec::new()
    }
}

pub fn collect_containers() -> Vec<ContainerItem> {
    CONTAINER_CACHE.get_or_refresh(Duration::from_secs(6), collect_containers_uncached)
}

pub fn cached_containers_snapshot() -> Vec<ContainerItem> {
    CONTAINER_CACHE.peek()
}

pub fn parse_container_port_map(containers: &[ContainerItem]) -> HashMap<u16, String> {
    let mut map = HashMap::new();
    for ctr in containers {
        for segment in ctr.ports.split(',') {
            let trimmed = segment.trim();
            let Some((host_side, _)) = trimmed.split_once("->") else {
                continue;
            };
            let Some((_, port_part)) = host_side.rsplit_once(':') else {
                continue;
            };
            if let Ok(port) = port_part.trim().parse::<u16>() {
                map.entry(port).or_insert_with(|| ctr.name.clone());
            }
        }
    }
    map
}

pub fn control_container(id: &str, action: &str) -> Result<Vec<ContainerItem>, String> {
    if !matches!(action, "stop" | "restart") {
        return Err("Container action must be 'stop' or 'restart'".into());
    }
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Invalid container identifier".into());
    }
    let bin = find_docker_bin().ok_or_else(|| "docker CLI not found".to_string())?;
    let out = Command::new(bin)
        .args([action, id])
        .output()
        .map_err(|e| format!("Failed to {action} container {id}: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let fresh = collect_containers_uncached();
    CONTAINER_CACHE.store(fresh.clone());
    super::EXTRAS_CACHE.invalidate();
    Ok(fresh)
}

pub fn fetch_container_logs(id: &str, tail: u32) -> Result<String, String> {
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Invalid container identifier".into());
    }
    let bin = find_docker_bin().ok_or_else(|| "docker CLI not found".to_string())?;
    let clamped_tail = tail.clamp(10, 500).to_string();
    let out = Command::new(bin)
        .args(["logs", "--tail", &clamped_tail, id])
        .output()
        .map_err(|e| format!("Failed to read logs for {id}: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("docker logs exited with status {}", out.status)
        } else {
            stderr
        });
    }
    let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !stderr.trim().is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(&stderr);
    }
    Ok(combined)
}

pub fn run_maintenance_action(action: &str) -> Result<String, String> {
    match action {
        "flush_dns" => {
            let status = Command::new("/usr/bin/dscacheutil")
                .arg("-flushcache")
                .status()
                .map_err(|e| format!("Failed to flush DNS cache: {e}"))?;
            if status.success() {
                Ok("Flushed macOS user DNS directory cache (dscacheutil).".into())
            } else {
                Err("dscacheutil exited with non-zero status.".into())
            }
        }
        "purge_ram" => {
            if crate::fan_actuation::client::purge_ram().is_ok() {
                return Ok("Purged inactive disk & memory caches via privileged helper.".into());
            }
            let out = Command::new("/usr/sbin/purge")
                .output()
                .map_err(|e| format!("Failed to invoke purge: {e}"))?;
            if out.status.success() {
                Ok("Purged inactive disk & memory caches.".into())
            } else {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                Err(if err.is_empty() {
                    "Reclaiming kernel purge memory requires the privileged helper or `sudo purge`."
                        .into()
                } else {
                    err
                })
            }
        }
        _ => Err(format!("Unsupported maintenance action: {action}")),
    }
}

pub(super) fn collect_launch_agents() -> Vec<LaunchAgentItem> {
    LAUNCH_AGENTS_CACHE.get_or_refresh(Duration::from_secs(120), collect_launch_agents_uncached)
}

pub(super) fn parse_launch_agent_plist(plist_path: &Path) -> (String, String) {
    let fallback_label = plist_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string();
    let Ok(val) = plist::Value::from_file(plist_path) else {
        return (fallback_label, String::new());
    };
    let Some(dict) = val.as_dictionary() else {
        return (fallback_label, String::new());
    };
    let label = dict
        .get("Label")
        .and_then(|v| v.as_string())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(fallback_label);
    let program = dict
        .get("ProgramArguments")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|v| v.as_string())
        .or_else(|| dict.get("Program").and_then(|v| v.as_string()))
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    (label, program)
}

type FileStamp = (u64, u64, i64, i64);

/// First signing authority of `program`. `codesign` runs again only when the
/// file changed. Authorities are printed from verbosity 2 on.
fn signing_authority(program: &str) -> Option<String> {
    use std::os::unix::fs::MetadataExt;

    static CACHE: Mutex<BTreeMap<String, (FileStamp, Option<String>)>> =
        Mutex::new(BTreeMap::new());
    let meta = std::fs::metadata(program).ok()?;
    let stamp = (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec());
    if let Ok(guard) = CACHE.lock() {
        if let Some((saved, authority)) = guard.get(program) {
            if *saved == stamp {
                return authority.clone();
            }
        }
    }
    let output = Command::new("/usr/bin/codesign")
        .args(["-dvv", program])
        .output()
        .ok()?;
    let authority = parse_codesign_output(&String::from_utf8_lossy(&output.stderr)).authority;
    if let Ok(mut guard) = CACHE.lock() {
        guard.insert(program.to_string(), (stamp, authority.clone()));
    }
    authority
}

fn collect_launch_agents_uncached() -> Vec<LaunchAgentItem> {
    let mut dirs = vec![("/Library/LaunchAgents".to_string(), "System")];
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        dirs.insert(
            0,
            (
                home.join("Library/LaunchAgents")
                    .to_string_lossy()
                    .into_owned(),
                "User",
            ),
        );
    }

    let mut found: Vec<(String, String, String, &'static str)> = Vec::new();
    for (dir, scope) in dirs {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) != Some("plist") {
                continue;
            }
            let plist_path = p.to_string_lossy().into_owned();
            let (label, program) = parse_launch_agent_plist(&p);
            found.push((plist_path, label, program, scope));
        }
    }

    let loaded_labels: Option<HashSet<String>> =
        cmd_stdout("/bin/launchctl", &["list"]).map(|raw| {
            raw.lines()
                .skip(1)
                .filter_map(|line| line.split_whitespace().nth(2).map(str::to_string))
                .collect()
        });

    // `codesign` per agent dominates this collector; the checks are independent.
    let signatures: Vec<(bool, Option<String>, bool)> = std::thread::scope(|s| {
        let handles: Vec<_> = found
            .iter()
            .map(|(_, _, program, _)| {
                s.spawn(move || {
                    let binary_exists = !program.is_empty() && Path::new(program).exists();
                    if !binary_exists {
                        return (false, None, false);
                    }
                    let authority = signing_authority(program);
                    (authority.is_some(), authority, true)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or((false, None, false)))
            .collect()
    });

    let mut items = Vec::new();
    for ((plist_path, label, program, scope), (signed, authority, binary_exists)) in
        found.into_iter().zip(signatures)
    {
        let enabled = loaded_labels
            .as_ref()
            .map(|set| set.contains(&label))
            .unwrap_or(true);
        items.push(LaunchAgentItem {
            label,
            plist_path,
            program,
            scope: scope.to_string(),
            signed,
            authority,
            binary_exists,
            enabled,
        });
    }

    items.sort_by(|a, b| {
        a.binary_exists
            .cmp(&b.binary_exists)
            .then(a.signed.cmp(&b.signed))
            .then(a.label.cmp(&b.label))
    });
    items.truncate(64);
    items
}

pub fn toggle_launch_agent(plist_path: &str, enable: bool) -> Result<Vec<LaunchAgentItem>, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME not set".to_string())?;
    let user_agents_dir = std::fs::canonicalize(home.join("Library/LaunchAgents"))
        .map_err(|e| format!("User LaunchAgents directory unavailable: {e}"))?;
    let canonical = std::fs::canonicalize(plist_path)
        .map_err(|e| format!("LaunchAgent plist not found: {e}"))?;
    if !canonical.starts_with(&user_agents_dir)
        || canonical.extension().and_then(|s| s.to_str()) != Some("plist")
    {
        return Err("Only user LaunchAgents in ~/Library/LaunchAgents can be toggled.".into());
    }

    let uid = unsafe { libc::getuid() };
    let domain = format!("gui/{uid}");
    let subcmd = if enable { "bootstrap" } else { "bootout" };
    let path_str = canonical.to_string_lossy().into_owned();
    let out = Command::new("/bin/launchctl")
        .args([subcmd, &domain, &path_str])
        .output()
        .map_err(|e| format!("Failed to invoke launchctl: {e}"))?;
    if !out.status.success() {
        let fallback_flag = if enable { "load" } else { "unload" };
        let fb = Command::new("/bin/launchctl")
            .args([fallback_flag, "-w", &path_str])
            .output()
            .map_err(|e| format!("Failed to invoke launchctl: {e}"))?;
        if !fb.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() {
                String::from_utf8_lossy(&fb.stderr).trim().to_string()
            } else {
                err
            });
        }
    }
    let fresh = collect_launch_agents_uncached();
    LAUNCH_AGENTS_CACHE.store(fresh.clone());
    super::EXTRAS_CACHE.invalidate();
    Ok(fresh)
}

pub(super) fn collect_git_worktrees(agents: &[AgentSessionItem]) -> Vec<GitWorktreeItem> {
    let mut items =
        WORKTREES_CACHE.get_or_refresh(Duration::from_secs(45), collect_git_worktrees_uncached);
    for wt in &mut items {
        wt.active_agent = agents
            .iter()
            .find(|a| a.project_path.as_deref() == Some(wt.path.as_str()))
            .map(|a| a.agent_name.clone());
    }
    items
}

fn resolve_git_ref_short(git_common_dir: &Path, ref_name: &str) -> Option<String> {
    let loose = git_common_dir.join(ref_name);
    if let Ok(raw) = std::fs::read_to_string(&loose) {
        let sha = raw.trim();
        if sha.len() >= 7 {
            return Some(sha.chars().take(7).collect());
        }
    }
    let packed = std::fs::read_to_string(git_common_dir.join("packed-refs")).ok()?;
    for line in packed.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('^') {
            continue;
        }
        if let Some((sha, name)) = trimmed.split_once(' ') {
            if name.trim() == ref_name && sha.len() >= 7 {
                return Some(sha.chars().take(7).collect());
            }
        }
    }
    None
}

fn read_git_head_branch_and_sha(
    head_path: &Path,
    git_common_dir: &Path,
) -> Option<(String, String)> {
    let head_raw = std::fs::read_to_string(head_path).ok()?;
    let trimmed = head_raw.trim();
    if let Some(ref_path) = trimmed.strip_prefix("ref: ") {
        let ref_path = ref_path.trim();
        let branch = ref_path
            .strip_prefix("refs/heads/")
            .unwrap_or(ref_path)
            .to_string();
        let head_short = resolve_git_ref_short(git_common_dir, ref_path).unwrap_or_default();
        Some((branch, head_short))
    } else if !trimmed.is_empty() {
        Some(("detached".to_string(), trimmed.chars().take(7).collect()))
    } else {
        None
    }
}

pub(super) fn list_git_worktrees_native(
    repo: &Path,
    repo_name: &str,
) -> Option<Vec<GitWorktreeItem>> {
    let dot_git = repo.join(".git");
    if !dot_git.is_dir() {
        return None;
    }
    // Reftable repos store refs outside loose files / packed-refs; let git handle them.
    if dot_git.join("refs/heads").is_file() || dot_git.join("reftable").is_dir() {
        return None;
    }
    let (main_branch, main_sha) = read_git_head_branch_and_sha(&dot_git.join("HEAD"), &dot_git)?;
    let mut items = vec![GitWorktreeItem {
        path: repo.to_string_lossy().into_owned(),
        branch: main_branch,
        repo_name: repo_name.to_string(),
        head_short: main_sha,
        dirty: false,
        active_agent: None,
    }];

    let worktrees_dir = dot_git.join("worktrees");
    if let Ok(entries) = std::fs::read_dir(&worktrees_dir) {
        for entry in entries.flatten() {
            let wt_admin = entry.path();
            if !wt_admin.is_dir() {
                continue;
            }
            let Ok(gitdir_raw) = std::fs::read_to_string(wt_admin.join("gitdir")) else {
                continue;
            };
            let gitdir_path = PathBuf::from(gitdir_raw.trim());
            let wt_path = if gitdir_path.file_name().and_then(|s| s.to_str()) == Some(".git") {
                match gitdir_path.parent() {
                    Some(p) => p.to_path_buf(),
                    None => continue,
                }
            } else {
                continue;
            };
            if !wt_path.is_dir() {
                continue;
            }
            let Some((branch, head_short)) =
                read_git_head_branch_and_sha(&wt_admin.join("HEAD"), &dot_git)
            else {
                continue;
            };
            items.push(GitWorktreeItem {
                path: wt_path.to_string_lossy().into_owned(),
                branch,
                repo_name: repo_name.to_string(),
                head_short,
                dirty: false,
                active_agent: None,
            });
        }
    }
    Some(items)
}

fn collect_git_worktrees_uncached() -> Vec<GitWorktreeItem> {
    let Ok(home) = super::cache_cleanup::account_home() else {
        return Vec::new();
    };
    let mut repo_roots: Vec<PathBuf> = Vec::new();
    let mut seen_repos: HashSet<PathBuf> = HashSet::new();
    for root_rel in super::storage::current_workspace_roots() {
        let root_path = home.join(root_rel);
        let Ok(entries) = std::fs::read_dir(&root_path) else {
            continue;
        };
        for entry in entries.flatten().take(48) {
            let candidate = entry.path();
            if candidate.is_dir()
                && candidate.join(".git").exists()
                && seen_repos.insert(candidate.clone())
            {
                repo_roots.push(candidate);
            }
        }
    }

    let mut out = Vec::new();
    for repo in repo_roots.into_iter().take(24) {
        let repo_name = repo
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("repo")
            .to_string();
        if let Some(native_wts) = list_git_worktrees_native(&repo, &repo_name) {
            out.extend(native_wts);
            continue;
        }
        let Some(raw) = cmd_stdout(
            "/usr/bin/git",
            &[
                "-C",
                &repo.to_string_lossy(),
                "worktree",
                "list",
                "--porcelain",
            ],
        ) else {
            continue;
        };
        for wt in parse_git_worktree_porcelain(&raw, &repo_name) {
            out.push(wt);
        }
    }

    out.truncate(40);
    if !out.is_empty() {
        let workers = out.len().min(4);
        let chunk_size = out.len().div_ceil(workers);
        std::thread::scope(|s| {
            for chunk in out.chunks_mut(chunk_size) {
                s.spawn(move || {
                    for wt in chunk {
                        wt.dirty = worktree_is_dirty(&wt.path).unwrap_or(false);
                    }
                });
            }
        });
    }
    out
}

/// Runs git status without running programs that the scanned repository's own config names.
fn worktree_is_dirty(path: &str) -> Option<bool> {
    const LIMIT: Duration = Duration::from_secs(30);
    let mut list = Command::new("/usr/bin/git");
    list.args(["-C", path, "config", "--show-scope", "--name-only", "-z"])
        .args(["--get-regexp", r"^filter\..*\.(clean|process)$"])
        .stderr(std::process::Stdio::null());
    let (status, raw) = super::run_within(&mut list, LIMIT)?;
    // Exit code 1 means that no key matched.
    if !matches!(status.code(), Some(0 | 1)) {
        return None;
    }
    let mut overrides = vec![("core.fsmonitor".to_string(), "false")];
    let raw = String::from_utf8(raw).ok()?;
    let mut fields = raw.split('\0');
    while let (Some(scope), Some(key)) = (fields.next(), fields.next()) {
        if matches!(scope, "system" | "global") {
            continue;
        }
        let (filter, _) = key.rsplit_once('.')?;
        overrides.push((format!("{filter}.clean"), ""));
        overrides.push((format!("{filter}.process"), ""));
        overrides.push((format!("{filter}.required"), "false"));
    }

    let mut command = Command::new("/usr/bin/git");
    // Submodules have their own config, so their contents are not inspected.
    command
        .args(["--no-optional-locks", "-C", path, "status", "--porcelain"])
        .arg("--ignore-submodules=dirty")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_CONFIG_COUNT", overrides.len().to_string())
        .stderr(std::process::Stdio::null());
    // Unlike -c, the environment form accepts filter names that contain '='.
    for (i, (key, value)) in overrides.iter().enumerate() {
        command
            .env(format!("GIT_CONFIG_KEY_{i}"), key)
            .env(format!("GIT_CONFIG_VALUE_{i}"), value);
    }
    let (status, raw) = super::run_within(&mut command, LIMIT)?;
    status.success().then_some(!raw.is_empty())
}

pub fn parse_git_worktree_porcelain(raw: &str, repo_name: &str) -> Vec<GitWorktreeItem> {
    let mut items = Vec::new();
    let mut path: Option<String> = None;
    let mut head_short = String::new();
    let mut branch = String::from("detached");

    for line in raw.lines().chain(std::iter::once("")) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if let Some(wt_path) = path.take() {
                items.push(GitWorktreeItem {
                    path: wt_path,
                    branch: std::mem::replace(&mut branch, String::from("detached")),
                    repo_name: repo_name.to_string(),
                    head_short: std::mem::take(&mut head_short),
                    dirty: false,
                    active_agent: None,
                });
            }
        } else if let Some(rest) = trimmed.strip_prefix("worktree ") {
            path = Some(rest.trim().to_string());
        } else if let Some(rest) = trimmed.strip_prefix("HEAD ") {
            head_short = rest.trim().chars().take(7).collect();
        } else if let Some(rest) = trimmed.strip_prefix("branch ") {
            branch = rest
                .trim()
                .strip_prefix("refs/heads/")
                .unwrap_or(rest.trim())
                .to_string();
        }
    }
    items
}

pub fn read_quick_switch_state() -> QuickSwitchState {
    QUICK_SWITCH_CACHE.get_or_refresh(Duration::from_secs(15), read_quick_switch_state_uncached)
}

fn read_quick_switch_state_uncached() -> QuickSwitchState {
    if let Some(native) = crate::macos_bridge::read_quick_switch_state_native() {
        return QuickSwitchState {
            dark_mode: native.dark_mode,
            show_hidden_files: native.show_hidden_files,
            show_desktop_icons: native.show_desktop_icons,
        };
    }
    let dark_mode = cmd_stdout("/usr/bin/defaults", &["read", "-g", "AppleInterfaceStyle"])
        .map(|s| s.trim().eq_ignore_ascii_case("Dark"))
        .unwrap_or(false);
    let show_hidden_files = cmd_stdout(
        "/usr/bin/defaults",
        &["read", "com.apple.finder", "AppleShowAllFiles"],
    )
    .map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
    .unwrap_or(false);
    let show_desktop_icons = cmd_stdout(
        "/usr/bin/defaults",
        &["read", "com.apple.finder", "CreateDesktop"],
    )
    .map(|s| !matches!(s.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no"))
    .unwrap_or(true);
    QuickSwitchState {
        dark_mode,
        show_hidden_files,
        show_desktop_icons,
    }
}

pub fn run_quick_switch(switch_id: QuickSwitchId) -> Result<(QuickSwitchState, String), String> {
    let curr = read_quick_switch_state_uncached();
    let msg = match switch_id {
        QuickSwitchId::ToggleDarkMode => {
            let next = if curr.dark_mode { "false" } else { "true" };
            let script = format!("tell application \"System Events\" to tell appearance preferences to set dark mode to {next}");
            let st = Command::new("/usr/bin/osascript")
                .args(["-e", &script])
                .status()
                .map_err(|e| e.to_string())?;
            if !st.success() {
                return Err("Failed to toggle macOS appearance mode.".into());
            }
            format!(
                "Switched appearance to {} Mode.",
                if curr.dark_mode { "Light" } else { "Dark" }
            )
        }
        QuickSwitchId::ToggleHiddenFiles => {
            let next = if curr.show_hidden_files {
                "FALSE"
            } else {
                "TRUE"
            };
            let st = Command::new("/usr/bin/defaults")
                .args([
                    "write",
                    "com.apple.finder",
                    "AppleShowAllFiles",
                    "-bool",
                    next,
                ])
                .status()
                .map_err(|e| e.to_string())?;
            if !st.success() {
                return Err("Failed to update Finder hidden-files preference.".into());
            }
            let _ = Command::new("/usr/bin/killall").arg("Finder").status();
            format!(
                "{} hidden Finder dotfiles.",
                if curr.show_hidden_files {
                    "Hid"
                } else {
                    "Revealed"
                }
            )
        }
        QuickSwitchId::ToggleDesktopIcons => {
            let next = if curr.show_desktop_icons {
                "FALSE"
            } else {
                "TRUE"
            };
            let st = Command::new("/usr/bin/defaults")
                .args(["write", "com.apple.finder", "CreateDesktop", "-bool", next])
                .status()
                .map_err(|e| e.to_string())?;
            if !st.success() {
                return Err("Failed to update Finder desktop-icons preference.".into());
            }
            let _ = Command::new("/usr/bin/killall").arg("Finder").status();
            format!(
                "{} Desktop icons.",
                if curr.show_desktop_icons {
                    "Hid"
                } else {
                    "Restored"
                }
            )
        }
        QuickSwitchId::ClearClipboard => {
            let mut child = Command::new("/usr/bin/pbcopy")
                .stdin(std::process::Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            let _ = child.wait();
            "Cleared sensitive clipboard contents.".to_string()
        }
        QuickSwitchId::EmptyTrash => {
            let st = Command::new("/usr/bin/osascript")
                .args(["-e", "tell application \"Finder\" to empty trash"])
                .status()
                .map_err(|e| e.to_string())?;
            if !st.success() {
                return Err("Failed to empty Trash.".into());
            }
            "Emptied macOS Trash.".to_string()
        }
    };
    let fresh = read_quick_switch_state_uncached();
    QUICK_SWITCH_CACHE.store(fresh.clone());
    super::EXTRAS_CACHE.invalidate();
    Ok((fresh, msg))
}

pub fn reveal_in_finder(path: &str) -> Result<(), String> {
    let target = Path::new(path);
    if !target.exists() {
        return Err(format!("Path does not exist: {path}"));
    }
    let mut cmd = Command::new("/usr/bin/open");
    if target.is_file() {
        cmd.arg("-R").arg(path);
    } else {
        cmd.arg(path);
    }
    let status = cmd
        .status()
        .map_err(|e| format!("Failed to reveal in Finder: {e}"))?;
    if !status.success() {
        return Err("Finder failed to open path.".into());
    }
    Ok(())
}

pub fn open_in_editor(path: &str, editor: Option<&str>) -> Result<String, String> {
    let target = Path::new(path);
    if !target.exists() {
        return Err(format!("Path does not exist: {path}"));
    }
    let candidates: &[(&str, &str)] = &[
        ("cursor", "/Applications/Cursor.app"),
        ("vscode", "/Applications/Visual Studio Code.app"),
        ("zed", "/Applications/Zed.app"),
        ("windsurf", "/Applications/Windsurf.app"),
        ("ghostty", "/Applications/Ghostty.app"),
        ("terminal", "/System/Applications/Utilities/Terminal.app"),
    ];
    let chosen = if let Some(req) = editor {
        let lower = req.trim().to_ascii_lowercase();
        candidates
            .iter()
            .find(|(id, app_path)| *id == lower && Path::new(app_path).exists())
            .ok_or_else(|| format!("Requested editor '{req}' is not installed."))?
    } else {
        candidates
            .iter()
            .find(|(_, app_path)| Path::new(app_path).exists())
            .ok_or_else(|| "No supported editor or terminal found.".to_string())?
    };
    let app_name = Path::new(chosen.1)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(chosen.0);
    let status = Command::new("/usr/bin/open")
        .args(["-a", chosen.1, path])
        .status()
        .map_err(|e| format!("Failed to open in {app_name}: {e}"))?;
    if !status.success() {
        return Err(format!("{app_name} failed to open path."));
    }
    Ok(format!("Opened in {app_name}"))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserScriptCommand {
    pub id: String,
    pub title: String,
    pub path: String,
}

fn user_scripts_dir() -> Option<PathBuf> {
    super::cache_cleanup::account_home()
        .ok()
        .map(|h| h.join(".config/statpulse/scripts"))
}

fn is_valid_user_script(path: &Path) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return false;
    }
    let euid = unsafe { libc::geteuid() };
    let mode = meta.permissions().mode();
    meta.uid() == euid && (mode & 0o022) == 0 && (mode & 0o111) != 0
}

pub fn list_user_scripts() -> Vec<UserScriptCommand> {
    let Some(dir) = user_scripts_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut scripts = Vec::new();
    for entry in entries.flatten().take(24) {
        let path = entry.path();
        if !is_valid_user_script(&path) {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let fallback_title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(file_name)
            .to_string();
        let title = std::fs::read_to_string(&path)
            .ok()
            .and_then(|txt| {
                txt.lines().take(10).find_map(|line| {
                    let trimmed = line.trim();
                    trimmed
                        .strip_prefix("# @statpulse.title ")
                        .or_else(|| trimmed.strip_prefix("# @raycast.title "))
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                })
            })
            .unwrap_or(fallback_title);
        scripts.push(UserScriptCommand {
            id: file_name.to_string(),
            title,
            path: path.to_string_lossy().into_owned(),
        });
    }
    scripts.sort_by(|a, b| a.title.cmp(&b.title));
    scripts
}

pub fn run_user_script(script_id: &str) -> Result<String, String> {
    if script_id.is_empty()
        || script_id.contains('/')
        || script_id.contains('\\')
        || script_id == "."
        || script_id == ".."
    {
        return Err("Invalid script identifier.".into());
    }
    let dir = user_scripts_dir().ok_or("HOME is unavailable")?;
    let path = dir.join(script_id);
    if !is_valid_user_script(&path) {
        return Err("Script missing, not executable, or untrusted permissions.".into());
    }
    let out = Command::new(&path)
        .output()
        .map_err(|e| format!("Failed to run script {script_id}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("Script {script_id} exited with error.")
        } else {
            err
        });
    }
    let first_line = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    Ok(if first_line.is_empty() {
        format!("Ran {script_id}")
    } else {
        first_line
    })
}

pub fn parse_iso8601_utc_ms(s: &str) -> Option<u64> {
    let trimmed = s.trim();
    if trimmed.len() < 19 {
        return None;
    }
    let bytes = trimmed.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' || (bytes[10] != b'T' && bytes[10] != b' ') {
        return None;
    }
    let year: i64 = trimmed[0..4].parse().ok()?;
    let month: u32 = trimmed[5..7].parse().ok()?;
    let day: u32 = trimmed[8..10].parse().ok()?;
    let hour: u64 = trimmed[11..13].parse().ok()?;
    let min: u64 = trimmed[14..16].parse().ok()?;
    let sec: u64 = trimmed[17..19].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    if days < 0 {
        return None;
    }
    let total_secs = (days as u64) * 86_400 + hour * 3_600 + min * 60 + sec;
    Some(total_secs * 1_000)
}

pub type JsonlLineUsage = (Option<u64>, u64, u64, u64, Option<String>);

struct ParsedJsonlLine {
    /// Hash of the message and request ids. Claude Code writes one line per
    /// content block and repeats the message's usage on each of them.
    message_key: Option<u64>,
    ts_ms: Option<u64>,
    inp: u64,
    out: u64,
    cache_read: u64,
    cache_write: u64,
    model: Option<String>,
    /// What the agent reports, or else the published price.
    cost: Option<f64>,
}

/// What a line's billing options multiply the standard price by, or `None` when
/// that is not known.
fn billing_factor(usage: &serde_json::Value) -> Option<f64> {
    // OpenAI counts cached tokens as input too, and their price differs.
    let cached_within_input = [
        "prompt_tokens",
        "cached_tokens",
        "cached_input_tokens",
        "input_tokens_details",
    ];
    if cached_within_input
        .iter()
        .any(|key| usage.get(key).is_some())
    {
        return None;
    }
    let standard = |key: &str| matches!(usage[key].as_str(), None | Some("" | "standard"));
    if !standard("speed") || !standard("service_tier") {
        return None;
    }
    // https://platform.claude.com/docs/en/about-claude/pricing#data-residency-pricing
    match usage["inference_geo"].as_str() {
        None | Some("" | "global" | "not_available") => Some(1.0),
        Some("us") => Some(1.1),
        Some(_) => None,
    }
}

fn parse_agent_jsonl_usage_full(line: &str) -> Option<ParsedJsonlLine> {
    let val: serde_json::Value = serde_json::from_str(line).ok()?;
    let ts_ms = val["timestamp"]
        .as_str()
        .and_then(parse_iso8601_utc_ms)
        .or_else(|| val["timestamp"].as_u64())
        .or_else(|| val["created_at"].as_str().and_then(parse_iso8601_utc_ms));
    let msg = val.get("message").filter(|m| m.is_object());
    let explicit_usage = msg
        .and_then(|m| m.get("usage"))
        .or_else(|| val.get("usage"))
        .or_else(|| {
            val.get("payload")
                .and_then(|p| p.get("info"))
                .and_then(|i| i.get("last_token_usage"))
        });
    let has_explicit_usage = explicit_usage.is_some();
    let usage = explicit_usage.unwrap_or(&val);
    if !usage.is_object() {
        return None;
    }
    let inp = usage["input_tokens"]
        .as_u64()
        .or_else(|| usage["prompt_tokens"].as_u64())
        .or_else(|| {
            has_explicit_usage
                .then(|| usage["input"].as_u64())
                .flatten()
        })
        .unwrap_or(0);
    let out = usage["output_tokens"]
        .as_u64()
        .or_else(|| usage["completion_tokens"].as_u64())
        .or_else(|| {
            has_explicit_usage
                .then(|| usage["output"].as_u64())
                .flatten()
        })
        .unwrap_or(0);
    let cache_read = usage["cache_read_input_tokens"]
        .as_u64()
        .or_else(|| usage["cached_tokens"].as_u64())
        .or_else(|| usage["cache_read_tokens"].as_u64())
        .or_else(|| {
            has_explicit_usage
                .then(|| usage["cacheRead"].as_u64())
                .flatten()
        })
        .unwrap_or(0);
    let cache_write = usage["cache_creation_input_tokens"]
        .as_u64()
        .or_else(|| usage["cache_write_tokens"].as_u64())
        .or_else(|| {
            has_explicit_usage
                .then(|| usage["cacheWrite"].as_u64())
                .flatten()
        })
        .unwrap_or(0);
    if inp == 0 && out == 0 && cache_read == 0 && cache_write == 0 {
        return None;
    }
    let model = msg
        .and_then(|m| m["model"].as_str())
        .or_else(|| val["model"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let message_key = msg.and_then(|m| m["id"].as_str()).map(|id| {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        (id, val["requestId"].as_str()).hash(&mut hasher);
        hasher.finish()
    });
    let reported_cost = has_explicit_usage
        .then(|| usage.get("cost").and_then(|c| c["total"].as_f64()))
        .flatten()
        .filter(|c| c.is_finite() && *c > 0.0);
    let cost = reported_cost.or_else(|| {
        let written = &usage["cache_creation"];
        let cache_write_1h = written["ephemeral_1h_input_tokens"]
            .as_u64()
            .filter(|hour| {
                written["ephemeral_5m_input_tokens"]
                    .as_u64()
                    .and_then(|short| short.checked_add(*hour))
                    == Some(cache_write)
            });
        let tokens = Tokens {
            input: inp,
            output: out,
            cache_read,
            cache_write,
            cache_write_1h,
        };
        let searches = usage["server_tool_use"]["web_search_requests"]
            .as_u64()
            .unwrap_or(0);
        // https://platform.claude.com/docs/en/about-claude/pricing#web-search-tool
        let search_cost = searches as f64 * 0.01;
        Some(cost_usd(model.as_deref()?, &tokens, ts_ms)? * billing_factor(usage)? + search_cost)
    });
    Some(ParsedJsonlLine {
        message_key,
        ts_ms,
        inp,
        out,
        cache_read,
        cache_write,
        model,
        cost,
    })
}

fn parse_agent_jsonl_usage_line_with_cost(line: &str) -> Option<(JsonlLineUsage, Option<f64>)> {
    let parsed = parse_agent_jsonl_usage_full(line)?;
    Some((
        (
            parsed.ts_ms,
            parsed.inp,
            parsed.out,
            parsed.cache_read,
            parsed.model,
        ),
        parsed.cost,
    ))
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn parse_agent_jsonl_usage_line(line: &str) -> Option<JsonlLineUsage> {
    parse_agent_jsonl_usage_line_with_cost(line).map(|(usage, _)| usage)
}

/// Identifies one state of a log file. A replaced file can keep its length and
/// its mtime.
#[derive(Clone, Copy, PartialEq, Eq)]
struct LogStamp {
    mtime_ns: u64,
    len: u64,
    dev: u64,
    ino: u64,
}

impl LogStamp {
    fn of(meta: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;

        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as u64);
        Self {
            mtime_ns,
            len: meta.len(),
            dev: meta.dev(),
            ino: meta.ino(),
        }
    }

    fn mtime_ms(self) -> u64 {
        self.mtime_ns / 1_000_000
    }
}

struct UsageLog {
    stamp: LogStamp,
    path: PathBuf,
}

fn collect_recent_jsonl_files_with_len(
    root: &Path,
    depth: u8,
    cutoff_ms: u64,
    out: &mut Vec<UsageLog>,
) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let p = entry.path();
        if ft.is_dir() {
            collect_recent_jsonl_files_with_len(&p, depth - 1, cutoff_ms, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("jsonl") {
            if p.file_name().and_then(|s| s.to_str()) == Some("transcript_full.jsonl") {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                let stamp = LogStamp::of(&meta);
                if stamp.mtime_ms() >= cutoff_ms {
                    out.push(UsageLog { stamp, path: p });
                }
            }
        }
    }
}

#[cfg(test)]
fn collect_recent_jsonl_files(
    root: &Path,
    depth: u8,
    cutoff_ms: u64,
    out: &mut Vec<(u64, PathBuf)>,
) {
    let mut with_len = Vec::new();
    collect_recent_jsonl_files_with_len(root, depth, cutoff_ms, &mut with_len);
    out.extend(with_len.into_iter().map(|f| (f.stamp.mtime_ms(), f.path)));
}

fn collect_antigravity_transcripts_with_len(
    brain_root: &Path,
    cutoff_ms: u64,
    out: &mut Vec<UsageLog>,
) {
    let Ok(entries) = std::fs::read_dir(brain_root) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let transcript = entry.path().join(".system_generated/logs/transcript.jsonl");
        let Ok(meta) = std::fs::metadata(&transcript) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let stamp = LogStamp::of(&meta);
        if stamp.mtime_ms() >= cutoff_ms {
            out.push(UsageLog {
                stamp,
                path: transcript,
            });
        }
    }
}

#[cfg(test)]
fn collect_antigravity_transcripts(
    brain_root: &Path,
    cutoff_ms: u64,
    out: &mut Vec<(u64, PathBuf)>,
) {
    let mut with_len = Vec::new();
    collect_antigravity_transcripts_with_len(brain_root, cutoff_ms, &mut with_len);
    out.extend(with_len.into_iter().map(|f| (f.stamp.mtime_ms(), f.path)));
}

struct CachedUsageLine {
    offset: u64,
    message_key: Option<u64>,
    /// `None` when the line has no timestamp; the file's mtime stands in.
    ts_ms: Option<u64>,
    inp: u64,
    out: u64,
    cache_read: u64,
    cache_write: u64,
    cost: Option<f64>,
    model: Option<String>,
}

struct CachedJsonlFileUsage {
    stamp: LogStamp,
    /// End of the last complete line read; an append resumes here.
    parsed_to: u64,
    /// The bytes just before `parsed_to`, to tell an append from a rewrite.
    tail: Vec<u8>,
    lines: Vec<CachedUsageLine>,
}

const JSONL_WINDOW_BYTES: u64 = 8 * 1024 * 1024;
const JSONL_TAIL_BYTES: u64 = 256;

fn ai_file_usage_cache() -> &'static Mutex<HashMap<PathBuf, CachedJsonlFileUsage>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedJsonlFileUsage>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn read_jsonl_tail(file: &std::fs::File, end: u64) -> Option<Vec<u8>> {
    use std::os::unix::fs::FileExt;

    let len = end.min(JSONL_TAIL_BYTES);
    let mut tail = vec![0_u8; len as usize];
    file.read_exact_at(&mut tail, end - len).ok()?;
    Some(tail)
}

/// Usage lines in the last 8 MiB of `path`. When `prior` shows the file only
/// grew, just the appended bytes are read. This assumes that agents only append:
/// a longer in-place rewrite that keeps the tail bytes is not detected.
fn parse_jsonl_file_usage(
    path: &Path,
    listed: LogStamp,
    prior: Option<CachedJsonlFileUsage>,
) -> Option<CachedJsonlFileUsage> {
    use std::io::{BufRead, BufReader, Seek, SeekFrom};

    let Ok(mut file) = std::fs::File::open(path) else {
        return prior;
    };
    // The listed mtime is kept, so a write since the listing forces a new read.
    let stamp = LogStamp {
        mtime_ns: listed.mtime_ns,
        ..LogStamp::of(&file.metadata().ok()?)
    };
    let window_start = stamp.len.saturating_sub(JSONL_WINDOW_BYTES);
    let resumed = prior.filter(|p| {
        (p.stamp.dev, p.stamp.ino) == (stamp.dev, stamp.ino)
            && stamp.len > p.stamp.len
            && p.parsed_to >= window_start
            && read_jsonl_tail(&file, p.parsed_to).as_ref() == Some(&p.tail)
    });
    let (mut offset, mut lines) = match resumed {
        Some(mut p) => {
            // An unterminated last line is read again from its start.
            p.lines
                .retain(|l| l.offset >= window_start && l.offset < p.parsed_to);
            (p.parsed_to, p.lines)
        }
        None => (window_start, Vec::new()),
    };
    let mut line_by_key: HashMap<u64, usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| Some((l.message_key?, i)))
        .collect();
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut parsed_to = offset;
    let mut reader = BufReader::new(&file);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        let Ok(read @ 1..) = reader.read_until(b'\n', &mut raw) else {
            break;
        };
        let line_start = offset;
        offset += read as u64;
        if raw.ends_with(b"\n") {
            parsed_to = offset;
        }
        let Ok(line) = std::str::from_utf8(&raw) else {
            continue;
        };
        if !line.contains("usage") && !line.contains("input_tokens") {
            continue;
        }
        let Some(parsed) = parse_agent_jsonl_usage_full(line) else {
            continue;
        };
        let entry = CachedUsageLine {
            offset: line_start,
            message_key: parsed.message_key,
            ts_ms: parsed.ts_ms,
            inp: parsed.inp,
            out: parsed.out,
            cache_read: parsed.cache_read,
            cache_write: parsed.cache_write,
            cost: parsed.cost,
            model: parsed.model,
        };
        match entry.message_key.and_then(|key| line_by_key.get(&key)) {
            Some(&i) => lines[i] = entry,
            None => {
                if let Some(key) = entry.message_key {
                    line_by_key.insert(key, lines.len());
                }
                lines.push(entry);
            }
        }
    }
    let tail = read_jsonl_tail(&file, parsed_to)?;
    Some(CachedJsonlFileUsage {
        stamp,
        parsed_to,
        tail,
        lines,
    })
}

fn extract_project_label(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(parent_name) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        let trimmed = parent_name.trim_matches('-');
        if let Some(last) = trimmed.rsplit('-').next() {
            if !last.is_empty() && parent_name.contains('-') && !s.contains("sessions") {
                return last.to_string();
            }
        }
        if !trimmed.is_empty() && trimmed != "logs" && !trimmed.chars().all(|c| c.is_ascii_digit())
        {
            if let Some(last) = trimmed.rsplit('-').next() {
                if !last.is_empty() {
                    return last.to_string();
                }
            }
            return trimmed.to_string();
        }
    }
    if s.contains(".codex") {
        "Codex".into()
    } else if s.contains("antigravity") {
        "Antigravity".into()
    } else {
        "General".into()
    }
}

/// Adds up requests, some of which have no known cost.
#[derive(Default)]
struct UsageSum {
    tokens: u64,
    unpriced_tokens: u64,
    usd: Option<f64>,
}

impl UsageSum {
    fn add(&mut self, tokens: u64, cost: Option<f64>) {
        self.tokens = self.tokens.saturating_add(tokens);
        match cost {
            Some(cost) => *self.usd.get_or_insert(0.0) += cost,
            None => self.unpriced_tokens = self.unpriced_tokens.saturating_add(tokens),
        }
    }

    /// Nothing used costs nothing; something used at no known price is unknown.
    fn usd(&self) -> Option<f64> {
        self.usd.or((self.tokens == 0).then_some(0.0)).map(round2)
    }
}

fn aggregate_ai_token_usage_with_lens(
    cache: &Mutex<HashMap<PathBuf, CachedJsonlFileUsage>>,
    files: &[UsageLog],
    now_ms: u64,
) -> AiTokenUsageSummary {
    let cutoff_7d = now_ms.saturating_sub(7 * 24 * 3_600 * 1_000);
    let cutoff_24h = now_ms.saturating_sub(24 * 3_600 * 1_000);
    let cutoff_5h = now_ms.saturating_sub(5 * 3_600 * 1_000);
    let cutoff_1h = now_ms.saturating_sub(3_600 * 1_000);

    let active_sessions_24h = files
        .iter()
        .filter(|f| f.stamp.mtime_ms() >= cutoff_24h)
        .count() as u32;
    let mut summary = AiTokenUsageSummary {
        active_sessions_24h,
        ..Default::default()
    };
    let mut sum_1h = UsageSum::default();
    let mut sum_24h = UsageSum::default();
    let mut sum_7d = UsageSum::default();
    let mut latest_model_ts = 0_u64;
    let mut latest_model: Option<String> = None;
    let mut earliest_5h_ts: Option<u64> = None;
    let mut model_map: HashMap<String, UsageSum> = HashMap::new();
    let mut project_map: HashMap<String, UsageSum> = HashMap::new();

    let active_paths: HashSet<&PathBuf> = files.iter().map(|f| &f.path).collect();
    let misses: Vec<(&UsageLog, Option<CachedJsonlFileUsage>)> = if let Ok(mut guard) = cache.lock()
    {
        guard.retain(|path, _| active_paths.contains(path));
        files
            .iter()
            .filter_map(|f| {
                let hit = guard
                    .get(&f.path)
                    .is_some_and(|entry| entry.stamp == f.stamp);
                (!hit).then(|| (f, guard.remove(&f.path)))
            })
            .collect()
    } else {
        files.iter().map(|f| (f, None)).collect()
    };

    let parsed_misses: Vec<(PathBuf, CachedJsonlFileUsage)> = misses
        .into_iter()
        .filter_map(|(f, prior)| {
            Some((
                f.path.clone(),
                parse_jsonl_file_usage(&f.path, f.stamp, prior)?,
            ))
        })
        .collect();

    if let Ok(mut guard) = cache.lock() {
        for (path, entry) in parsed_misses {
            guard.insert(path, entry);
        }

        for UsageLog { path, .. } in files {
            let Some(cached_file) = guard.get(path) else {
                continue;
            };
            let project_label = extract_project_label(path);

            for entry in &cached_file.lines {
                let ts_ms = entry.ts_ms.unwrap_or(cached_file.stamp.mtime_ms());
                if ts_ms < cutoff_7d {
                    continue;
                }
                let total = entry
                    .inp
                    .saturating_add(entry.out)
                    .saturating_add(entry.cache_read)
                    .saturating_add(entry.cache_write);
                sum_7d.add(total, entry.cost);

                if ts_ms >= cutoff_24h {
                    sum_24h.add(total, entry.cost);
                    summary.input_tokens_24h = summary.input_tokens_24h.saturating_add(entry.inp);
                    summary.output_tokens_24h = summary.output_tokens_24h.saturating_add(entry.out);
                    summary.cache_read_tokens_24h = summary
                        .cache_read_tokens_24h
                        .saturating_add(entry.cache_read);
                    summary.cache_write_tokens_24h = summary
                        .cache_write_tokens_24h
                        .saturating_add(entry.cache_write);

                    let model_key = entry.model.as_deref().unwrap_or("unknown");
                    for (map, key) in [
                        (&mut model_map, model_key),
                        (&mut project_map, project_label.as_str()),
                    ] {
                        match map.get_mut(key) {
                            Some(sum) => sum.add(total, entry.cost),
                            None => map
                                .entry(key.to_string())
                                .or_default()
                                .add(total, entry.cost),
                        }
                    }
                }
                if ts_ms >= cutoff_5h {
                    summary.window_5h_tokens = summary.window_5h_tokens.saturating_add(total);
                    earliest_5h_ts = Some(earliest_5h_ts.map_or(ts_ms, |e| e.min(ts_ms)));
                }
                if ts_ms >= cutoff_1h {
                    sum_1h.add(total, entry.cost);
                }
                if ts_ms >= latest_model_ts && entry.model.is_some() {
                    latest_model_ts = ts_ms;
                    latest_model = entry.model.clone();
                }
            }
        }
    }
    summary.latest_model = latest_model;

    summary.window_1h_tokens = sum_1h.tokens;
    summary.window_24h_tokens = sum_24h.tokens;
    summary.window_7d_tokens = sum_7d.tokens;
    summary.estimated_cost_usd_1h = sum_1h.usd();
    summary.estimated_cost_usd_24h = sum_24h.usd();
    summary.estimated_cost_usd_7d = sum_7d.usd();
    summary.unpriced_tokens_1h = sum_1h.unpriced_tokens;
    summary.unpriced_tokens_24h = sum_24h.unpriced_tokens;
    summary.unpriced_tokens_7d = sum_7d.unpriced_tokens;
    summary.window_5h_reset_in_secs = earliest_5h_ts
        .filter(|_| summary.window_5h_tokens > 0)
        .map(|ts| ts.saturating_add(5 * 3_600 * 1_000).saturating_sub(now_ms) / 1_000);

    let mut by_model: Vec<AiModelUsageBreakdown> = model_map
        .into_iter()
        .map(|(model, sum)| AiModelUsageBreakdown {
            model,
            tokens_24h: sum.tokens,
            cost_usd_24h: sum.usd(),
            unpriced_tokens_24h: sum.unpriced_tokens,
        })
        .collect();
    // Map order is random; ties need a fixed order or rows swap on refresh.
    by_model.sort_by(|a, b| {
        b.cost_usd_24h
            .unwrap_or(0.0)
            .total_cmp(&a.cost_usd_24h.unwrap_or(0.0))
            .then(b.tokens_24h.cmp(&a.tokens_24h))
            .then_with(|| a.model.cmp(&b.model))
    });
    by_model.truncate(5);
    summary.by_model = by_model;

    let mut by_project: Vec<AiProjectUsageBreakdown> = project_map
        .into_iter()
        .map(|(project, sum)| AiProjectUsageBreakdown {
            project,
            tokens_24h: sum.tokens,
            cost_usd_24h: sum.usd(),
            unpriced_tokens_24h: sum.unpriced_tokens,
        })
        .collect();
    by_project.sort_by(|a, b| {
        b.cost_usd_24h
            .unwrap_or(0.0)
            .total_cmp(&a.cost_usd_24h.unwrap_or(0.0))
            .then(b.tokens_24h.cmp(&a.tokens_24h))
            .then_with(|| a.project.cmp(&b.project))
    });
    by_project.truncate(5);
    summary.by_project = by_project;

    summary
}

#[cfg(test)]
fn aggregate_ai_token_usage(
    cache: &Mutex<HashMap<PathBuf, CachedJsonlFileUsage>>,
    files: &[(u64, PathBuf)],
    now_ms: u64,
) -> AiTokenUsageSummary {
    let with_lens: Vec<UsageLog> = files
        .iter()
        .filter_map(|(mt, path)| {
            let stamp = LogStamp {
                mtime_ns: mt * 1_000_000,
                ..LogStamp::of(&std::fs::metadata(path).ok()?)
            };
            Some(UsageLog {
                stamp,
                path: path.clone(),
            })
        })
        .collect();
    aggregate_ai_token_usage_with_lens(cache, &with_lens, now_ms)
}

fn collect_ai_token_usage_uncached() -> AiTokenUsageSummary {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return AiTokenUsageSummary::default();
    };
    let now_ms = crate::clock::now_unix_ms();
    let cutoff_7d = now_ms.saturating_sub(7 * 24 * 3_600 * 1_000);

    let mut files = Vec::new();
    collect_recent_jsonl_files_with_len(&home.join(".claude/projects"), 3, cutoff_7d, &mut files);
    collect_recent_jsonl_files_with_len(&home.join(".codex/sessions"), 5, cutoff_7d, &mut files);
    collect_recent_jsonl_files_with_len(&home.join(".pi/agent/sessions"), 3, cutoff_7d, &mut files);
    collect_antigravity_transcripts_with_len(
        &home.join(".gemini/antigravity-cli/brain"),
        cutoff_7d,
        &mut files,
    );
    files.sort_by_key(|f| std::cmp::Reverse(f.stamp.mtime_ns));
    files.truncate(96);

    aggregate_ai_token_usage_with_lens(ai_file_usage_cache(), &files, now_ms)
}

pub(super) fn collect_ai_token_usage() -> AiTokenUsageSummary {
    AI_TOKENS_CACHE.get_or_refresh(Duration::from_secs(20), collect_ai_token_usage_uncached)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn process_target_refuses_a_reused_pid() {
        let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let outcome = ProcessTarget::capture(child.id()).map(|mut target| {
            target.start.1 ^= 1;
            (target.terminate(), child.try_wait())
        });
        let _ = child.kill();
        child.wait().unwrap();
        let (result, observed_exit) = outcome.unwrap();
        assert!(result.unwrap_err().contains("changed or exited"));
        assert!(observed_exit.unwrap().is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn inspect_reports_only_the_process_it_was_asked_about() {
        let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let outcome = ProcessTarget::capture(child.id()).map(|target| {
            let mut reused = target;
            reused.start.1 ^= 1;
            (target.inspect(), reused.inspect())
        });
        let _ = child.kill();
        child.wait().unwrap();
        let (same, reused) = outcome.unwrap();
        assert_eq!(same.unwrap().name, "sleep");
        assert!(reused.unwrap_err().contains("changed or exited"));
    }
    use crate::ports::ListeningPort;

    #[cfg(target_os = "macos")]
    #[test]
    fn dirty_check_runs_no_program_named_by_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let marker = dir.path().join("ran");
        let git = |args: &[&str]| {
            let ok = Command::new("/usr/bin/git")
                .arg("-C")
                .arg(&repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        std::fs::create_dir(&repo).unwrap();
        git(&["init", "-q"]);
        std::fs::write(repo.join("a"), "one\n").unwrap();
        std::fs::write(repo.join("b"), "one\n").unwrap();
        std::fs::write(repo.join(".gitattributes"), "a filter=x\nb filter=p=q\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "x"]);
        let path = repo.to_str().unwrap();
        assert_eq!(worktree_is_dirty(path), Some(false));

        let program = format!("touch '{}'; cat", marker.display());
        git(&["config", "core.fsmonitor", &program]);
        git(&["config", "filter.x.clean", &program]);
        git(&["config", "filter.x.required", "true"]);
        git(&["config", "filter.p=q.process", &program]);
        std::fs::write(repo.join("a"), "two\n").unwrap();
        std::fs::write(repo.join("b"), "two\n").unwrap();
        assert_eq!(worktree_is_dirty(path), Some(true));
        assert!(!marker.exists());

        git(&["status"]);
        assert!(
            marker.exists(),
            "the fixture must run programs in plain git"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_listed_row_only_targets_the_process_it_was_listed_for() {
        let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        let start = process_start_sec(pid);
        let same = ProcessTarget::listed(pid, start);
        let reused = ProcessTarget::listed(pid, start.wrapping_sub(1));
        let unknown = ProcessTarget::listed(pid, 0);
        let _ = child.kill();
        child.wait().unwrap();
        assert_ne!(start, 0);
        assert_eq!(same.unwrap().pid(), pid);
        assert!(reused.unwrap_err().contains("changed or exited"));
        assert!(unknown.is_err());
        assert_eq!(process_start_sec(pid), 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn process_target_knows_whether_it_predates_a_listing() {
        let before = std::time::SystemTime::now();
        let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let after = std::time::SystemTime::now();
        let target = ProcessTarget::capture(child.id());
        let _ = child.kill();
        child.wait().unwrap();
        let target = target.unwrap();
        assert!(!target.started_before(before));
        assert!(target.started_before(after));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_process_that_started_after_the_listing_is_not_terminated() {
        let listed_at = std::time::SystemTime::now();
        let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let refused = terminate_listed_process(child.id(), listed_at);
        let alive = child.try_wait().unwrap().is_none();
        let stopped = terminate_listed_process(child.id(), std::time::SystemTime::now());
        if stopped.is_err() {
            let _ = child.kill();
        }
        child.wait().unwrap();
        assert!(refused.is_err());
        assert!(alive);
        assert_eq!(stopped, Ok(()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_process_that_exits_during_the_ownership_check_fails_it() {
        let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let target = ProcessTarget::capture(child.id());
        let verified = target.map(|t| {
            t.verify_with(|_| {
                child.kill().unwrap();
                child.wait().unwrap();
                Ok(())
            })
        });
        assert!(verified.unwrap().is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn signing_authority_is_read_for_a_signed_binary() {
        let authority = signing_authority("/bin/ls");
        assert!(authority.is_some());
        assert_eq!(signing_authority("/bin/ls"), authority);
        assert_eq!(signing_authority("/nonexistent"), None);
    }

    #[test]
    fn stopping_a_model_never_targets_another_process_on_its_port() {
        let port = |process_name: &str| ListeningPort {
            port: 8080,
            pid: 42,
            process_name: process_name.into(),
            bind_address: "127.0.0.1".into(),
            is_exposed: false,
            is_system: false,
            project_path: None,
            launcher: None,
            container_name: None,
            start_sec: 0,
        };
        let runtime = "llama.cpp / MLX";
        assert!(find_llm_server(&[port("llama-server")], 8080, runtime).is_some());
        assert!(find_llm_server(&[port("nginx")], 8080, runtime).is_none());
        assert!(find_llm_server(&[port("llama-server")], 8081, runtime).is_none());
    }

    #[test]
    fn detects_ai_agents_and_orphaned_servers() {
        let ps = "\
  500     1   14:22   4.5  204800 /usr/local/bin/claude
  501   500   10:00   1.2   65536 /usr/local/bin/node
";
        let ports = vec![ListeningPort {
            port: 3000,
            pid: 501,
            process_name: "node".into(),
            bind_address: "127.0.0.1".into(),
            is_exposed: false,
            is_system: false,
            project_path: None,
            launcher: None,
            container_name: None,
            start_sec: 0,
        }];
        let agents = detect_ai_agents(ps, &ports);
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].agent_name, "Claude Code");
        assert_eq!(agents[0].process_count, 2);
        assert_eq!(agents[0].ports, vec![3000]);
        assert_eq!(agents[0].children, vec!["node"]);
        assert_eq!(agents[0].status, "working");

        let ps_orphans = "\
  9001     1   12:10   1.4   92160 /usr/local/bin/vite
  9002   500   04:00   0.5   40960 /usr/local/bin/node
  9003     1   08:00   2.0  150000 /Applications/Cursor.app/Contents/MacOS/Cursor
";
        let orphans = detect_orphaned_dev_servers(
            ps_orphans,
            &[ListeningPort {
                port: 5173,
                pid: 9001,
                process_name: "vite".into(),
                bind_address: "127.0.0.1".into(),
                is_exposed: false,
                is_system: false,
                project_path: None,
                launcher: None,
                container_name: None,
                start_sec: 0,
            }],
        );
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].pid, 9001);
        assert_eq!(orphans[0].port, Some(5173));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cleanup_spares_detached_agents_run_by_an_interpreter() {
        use std::io::BufRead;

        // Orphans that run until this test closes their stdin: detached coding
        // agents and another node process. Their executable is deleted only
        // once all exited, so not after a failure.
        let dir = tempfile::tempdir().unwrap().keep();
        let node = dir.join("node");
        std::fs::copy(std::env::current_exe().unwrap(), &node).unwrap();
        let mut shell = Command::new("/bin/bash")
            .arg("-c")
            .arg(
                r#"flags="--ignored --exact --nocapture --show-output --quiet --test-threads=1 --color=never"
                body="proc_info::tests::versioned_install_child"
                exec 3<&0
                "$0" $flags /x/node_modules/@openai/codex/bin/codex.js $body <&3 >&2 &
                echo $!
                "$0" $flags /x/node_modules/@google/gemini-cli/bundle/gemini.js $body <&3 >&2 &
                echo $!
                "$0" $flags $body <&3 >&2 &
                echo $!"#,
            )
            .arg(&node)
            .env("STATPULSE_VERSIONED_CHILD", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = shell.stdin.take();
        let pids: Vec<u32> = std::io::BufReader::new(shell.stdout.take().unwrap())
            .lines()
            .take(3)
            .map(|line| line.unwrap().parse().unwrap())
            .collect();
        shell.wait().unwrap();
        crate::proc_info::tests::wait_for_versioned_children(shell.stderr.take().unwrap(), 3);

        let running = |pid: u32| {
            crate::proc_info::pid_ppid_and_comm(pid)
                .is_some_and(|(ppid, comm)| ppid == 1 && !comm.ends_with("bash"))
        };
        let started = pids.iter().all(|pid| running(*pid));
        let targets: Vec<u32> = orphans_to_clean().iter().map(|item| item.pid).collect();
        drop(stdin);
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while pids.iter().any(|pid| running(*pid)) {
            assert!(std::time::Instant::now() < deadline, "children still run");
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(dir);

        assert!(started);
        let cleaned: Vec<bool> = pids.iter().map(|pid| targets.contains(pid)).collect();
        assert_eq!(
            cleaned,
            [false, false, true],
            "Codex, Gemini CLI, server would be stopped"
        );
    }

    #[test]
    fn splits_parallel_worktree_agents_and_resolves_git_branch() {
        let wt1 = tempfile::tempdir().unwrap();
        let wt2 = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(wt1.path().join(".git")).unwrap();
        std::fs::write(wt1.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();

        let real_git = tempfile::tempdir().unwrap();
        std::fs::write(
            real_git.path().join("HEAD"),
            "ref: refs/heads/feat/worktree\n",
        )
        .unwrap();
        std::fs::write(
            wt2.path().join(".git"),
            format!("gitdir: {}\n", real_git.path().display()),
        )
        .unwrap();

        let ps = "\
  500     1   14:22   4.5  204800 /usr/local/bin/claude
  502     1   03:10   0.2  150000 /usr/local/bin/claude
";
        let mut cwds = HashMap::new();
        cwds.insert(500, Some(wt1.path().to_string_lossy().into_owned()));
        cwds.insert(502, Some(wt2.path().to_string_lossy().into_owned()));
        let agents = detect_ai_agents_with_cwds(ps, &[], &cwds);
        assert_eq!(agents.len(), 2);
        assert_eq!(agents[0].git_branch.as_deref(), Some("main"));
        assert_eq!(agents[0].status, "working");
        assert_eq!(agents[1].git_branch.as_deref(), Some("feat/worktree"));
        assert_eq!(agents[1].status, "idle");

        // Multi-process bundle child (Cursor Helper under Cursor) must not split or double-count
        let cursor_ps = "\
  600     1   10:00   3.0  102400 /Applications/Cursor.app/Contents/MacOS/Cursor
  601   600   09:50   2.0  204800 /Applications/Cursor.app/Contents/Frameworks/Cursor Helper (Renderer).app/Contents/MacOS/Cursor Helper (Renderer)
";
        let mut cursor_cwds = HashMap::new();
        cursor_cwds.insert(601, Some(wt1.path().to_string_lossy().into_owned()));
        let cursor_agents = detect_ai_agents_with_cwds(cursor_ps, &[], &cursor_cwds);
        assert_eq!(cursor_agents.len(), 1);
        assert_eq!(cursor_agents[0].agent_name, "Cursor");
        assert_eq!(cursor_agents[0].process_count, 2);
        assert_eq!(cursor_agents[0].cpu_percent, 5.0);
        assert_eq!(cursor_agents[0].memory_mb, 300.0);
    }

    #[test]
    fn parses_antigravity_transcripts() {
        let agy_line = r#"{"type":"PLANNER_RESPONSE","created_at":"2026-11-26T11:09:51Z","model":"gemini-4-carbon-low","input_tokens":11850,"cache_read_tokens":2000,"output_tokens":167}"#;
        let parsed = parse_agent_jsonl_usage_line(agy_line).unwrap();
        assert!(parsed.0.is_some());
        assert_eq!(parsed.1, 11850);
        assert_eq!(parsed.2, 167);
        assert_eq!(parsed.3, 2000);
        assert_eq!(parsed.4.as_deref(), Some("gemini-4-carbon-low"));

        let agy_dir = tempfile::tempdir().unwrap();
        let logs_dir = agy_dir.path().join("conv-1/.system_generated/logs");
        std::fs::create_dir_all(&logs_dir).unwrap();
        // Nested noise under artifacts should not even be touched by direct lookup.
        std::fs::create_dir_all(agy_dir.path().join("conv-1/scratch/sub")).unwrap();
        let transcript_path = logs_dir.join("transcript.jsonl");
        std::fs::write(&transcript_path, format!("{agy_line}\n")).unwrap();
        std::fs::write(
            logs_dir.join("transcript_full.jsonl"),
            format!("{agy_line}\n"),
        )
        .unwrap();
        std::fs::write(
            agy_dir.path().join("conv-1/scratch/sub/other.jsonl"),
            format!("{agy_line}\n"),
        )
        .unwrap();

        let mut found = Vec::new();
        collect_antigravity_transcripts(agy_dir.path(), 0, &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].1.file_name().and_then(|s| s.to_str()),
            Some("transcript.jsonl")
        );

        let now_ms = parse_iso8601_utc_ms("2026-11-26T11:10:00Z").unwrap();
        let cache = Mutex::new(HashMap::new());
        let first = aggregate_ai_token_usage(&cache, &found, now_ms);
        assert_eq!(first.input_tokens_24h, 11850);
        assert_eq!(first.output_tokens_24h, 167);
        assert_eq!(first.cache_read_tokens_24h, 2000);
        assert_eq!(cache.lock().unwrap().len(), 1);

        // Cache hit reuses parsed usage even if contents are replaced with same byte len.
        let cached_len = cache
            .lock()
            .unwrap()
            .get(&transcript_path)
            .unwrap()
            .stamp
            .len;
        let same_len_garbage = "x".repeat(cached_len as usize);
        std::fs::write(&transcript_path, same_len_garbage).unwrap();
        let mtime_unchanged = vec![(found[0].0, transcript_path.clone())];
        let hit = aggregate_ai_token_usage(&cache, &mtime_unchanged, now_ms);
        assert_eq!(hit.input_tokens_24h, 11850);

        // Length change invalidates cached entry and active-set pruning drops missing paths.
        std::fs::write(&transcript_path, format!("{agy_line}\n{agy_line}\n")).unwrap();
        let updated = aggregate_ai_token_usage(&cache, &mtime_unchanged, now_ms);
        assert_eq!(updated.input_tokens_24h, 23700);

        let empty = aggregate_ai_token_usage(&cache, &[], now_ms);
        assert_eq!(empty.active_sessions_24h, 0);
        assert!(cache.lock().unwrap().is_empty());
    }

    #[test]
    fn usage_without_a_known_price_is_counted_apart_from_the_cost() {
        let line = |model: &str, usage: &str| {
            format!(
                r#"{{"timestamp":"2026-11-27T08:00:00Z","message":{{"model":"{model}","usage":{{"input_tokens":1000000{usage}}}}}}}"#
            )
        };
        let now_ms = parse_iso8601_utc_ms("2026-11-27T08:05:00Z").unwrap();
        let summarize = |lines: &[String]| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("session.jsonl");
            std::fs::write(&path, lines.join("\n")).unwrap();
            aggregate_ai_token_usage(&Mutex::new(HashMap::new()), &[(1, path)], now_ms)
        };

        let mixed = summarize(&[
            line("claude-opus-5-6", ""),
            line("jev-latest", ""),
            line("claude-opus-9", ""),
        ]);
        for (usd, unpriced) in [
            (mixed.estimated_cost_usd_1h, mixed.unpriced_tokens_1h),
            (mixed.estimated_cost_usd_24h, mixed.unpriced_tokens_24h),
            (mixed.estimated_cost_usd_7d, mixed.unpriced_tokens_7d),
            (
                mixed.by_project[0].cost_usd_24h,
                mixed.by_project[0].unpriced_tokens_24h,
            ),
        ] {
            assert_eq!((usd, unpriced), (Some(4.0), 2_000_000));
        }
        let models: Vec<_> = mixed
            .by_model
            .iter()
            .map(|m| (m.model.as_str(), m.cost_usd_24h, m.unpriced_tokens_24h))
            .collect();
        assert_eq!(
            models,
            [
                ("claude-opus-5-6", Some(4.0), 0),
                ("claude-opus-9", None, 1_000_000),
                ("jev-latest", None, 1_000_000),
            ]
        );

        assert_eq!(
            summarize(&[line("jev-latest", "")]).estimated_cost_usd_24h,
            None
        );
        assert_eq!(summarize(&[]).estimated_cost_usd_24h, Some(0.0));

        for (usage, usd) in [
            (r#","inference_geo":"us""#, Some(4.4)),
            (r#","inference_geo":"global","speed":"standard""#, Some(4.0)),
            (
                r#","server_tool_use":{"web_search_requests":50}"#,
                Some(4.5),
            ),
            (r#","speed":"fast""#, None),
            (r#","service_tier":"batch""#, None),
            (r#","cached_tokens":5"#, None),
            (r#","cache_creation_input_tokens":1000000"#, None),
            (
                r#","cache_creation_input_tokens":1000000,"cache_creation":{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":1000000}"#,
                Some(12.0),
            ),
        ] {
            let summary = summarize(&[line("claude-opus-5-6", usage)]);
            assert_eq!(summary.estimated_cost_usd_24h, usd, "{usage}");
        }
    }

    #[test]
    fn repeated_lines_of_one_message_count_once() {
        let line = |id: &str, out: u64| {
            format!(
                r#"{{"timestamp":"2026-11-27T08:00:00Z","requestId":"req_{id}","message":{{"id":"msg_{id}","model":"claude-opus-5","usage":{{"input_tokens":10,"output_tokens":{out},"cache_read_input_tokens":1000}}}}}}"#
            )
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let now_ms = parse_iso8601_utc_ms("2026-11-27T08:05:00Z").unwrap();
        let cache = Mutex::new(HashMap::new());
        std::fs::write(&path, format!("{}\n{}\n", line("a", 1), line("a", 40))).unwrap();
        let first = aggregate_ai_token_usage(&cache, &[(1, path.clone())], now_ms);
        assert_eq!((first.input_tokens_24h, first.output_tokens_24h), (10, 40));

        let more = format!("{}\n{}\n", line("a", 50), line("b", 5));
        std::io::Write::write_all(
            &mut std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap(),
            more.as_bytes(),
        )
        .unwrap();
        let second = aggregate_ai_token_usage(&cache, &[(2, path)], now_ms);
        assert_eq!(
            (second.input_tokens_24h, second.output_tokens_24h),
            (20, 55)
        );
    }

    #[test]
    fn reading_an_appended_log_matches_a_full_read() {
        let mut log = String::new();
        for i in 0..40 {
            let ts = match i % 3 {
                0 => String::new(),
                _ => format!(r#""timestamp":"2026-11-27T08:{i:02}:00Z","#),
            };
            log.push_str(&format!(
                "{{{ts}\"message\":{{\"id\":\"m{}\",\"model\":\"claude-ế{}\",\"usage\":{{\"input_tokens\":{i},\"output_tokens\":3}}}}}}\n",
                i / 2,
                i % 4,
            ));
        }
        let now_ms = parse_iso8601_utc_ms("2026-11-27T09:00:00Z").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let cache = Mutex::new(HashMap::new());
        let raw = log.as_bytes();
        // 97 does not divide the line length, so appends end inside lines.
        for (step, end) in (0..raw.len()).step_by(97).chain([raw.len()]).enumerate() {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .unwrap();
            let have = file.metadata().unwrap().len() as usize;
            std::io::Write::write_all(&mut file, &raw[have..end]).unwrap();
            let files = [(now_ms - 1_000 + step as u64, path.clone())];
            assert_eq!(
                aggregate_ai_token_usage(&cache, &files, now_ms),
                aggregate_ai_token_usage(&Mutex::new(HashMap::new()), &files, now_ms),
            );
        }
        // A longer rewrite is not an append.
        std::fs::write(&path, format!("{{}}\n{log}{}", log.replace("m1", "n1"))).unwrap();
        let files = [(now_ms, path)];
        assert_eq!(
            aggregate_ai_token_usage(&cache, &files, now_ms),
            aggregate_ai_token_usage(&Mutex::new(HashMap::new()), &files, now_ms),
        );
    }

    #[test]
    fn a_replaced_log_with_the_same_length_is_read_again() {
        let usage = |tokens: u64| {
            format!(
                r#"{{"timestamp":"2026-11-27T08:00:00Z","usage":{{"input_tokens":{tokens},"output_tokens":2}}}}"#
            )
        };
        let now_ms = parse_iso8601_utc_ms("2026-11-27T08:05:00Z").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let cache = Mutex::new(HashMap::new());
        let input_tokens = |mtime_ns: u64| {
            let stamp = LogStamp {
                mtime_ns,
                ..LogStamp::of(&std::fs::metadata(&path).unwrap())
            };
            let files = [UsageLog {
                stamp,
                path: path.clone(),
            }];
            aggregate_ai_token_usage_with_lens(&cache, &files, now_ms).input_tokens_24h
        };
        std::fs::write(&path, usage(10)).unwrap();
        assert_eq!(input_tokens(1_000_000), 10);

        // Another file with the same length and mtime takes the path.
        let next = dir.path().join("next");
        std::fs::write(&next, usage(20)).unwrap();
        std::fs::rename(&next, &path).unwrap();
        assert_eq!(input_tokens(1_000_000), 20);

        // The same file changes again within one millisecond.
        std::fs::write(&path, usage(30)).unwrap();
        assert_eq!(input_tokens(1_000_001), 30);
    }

    #[test]
    fn a_line_cut_inside_a_character_does_not_drop_the_rest_of_the_file() {
        let usage =
            r#"{"timestamp":"2026-11-27T08:00:00Z","usage":{"input_tokens":10,"output_tokens":2}}"#;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        // The 8 MiB window of a large log can start in the middle of a character.
        let mut raw = vec![0xA9];
        raw.extend_from_slice(format!(" usage\n{usage}\n").as_bytes());
        std::fs::write(&path, raw).unwrap();
        let now_ms = parse_iso8601_utc_ms("2026-11-27T08:05:00Z").unwrap();
        let cache = Mutex::new(HashMap::new());
        let summary = aggregate_ai_token_usage(&cache, &[(1, path)], now_ms);
        assert_eq!(summary.input_tokens_24h, 10);
    }

    #[test]
    fn parses_codesign_ollama_and_docker() {
        let sign_raw = "\
Executable=/Applications/Example.app/Contents/MacOS/Example
CodeDirectory v=20500 size=1000 flags=0x10000(runtime) hashes=10+3 location=embedded
Authority=Developer ID Application: Example Inc (ABC123XYZ)
TeamIdentifier=ABC123XYZ
com.apple.security.app-sandbox
";
        let parsed = parse_codesign_output(sign_raw);
        assert_eq!(parsed.team_id.as_deref(), Some("ABC123XYZ"));
        assert!(parsed.notarized);
        assert!(parsed.hardened_runtime);
        assert!(parsed.sandboxed);

        let ollama_raw = "\
NAME                    ID              SIZE      PROCESSOR          CONTEXT    UNTIL
qwen2.5-coder:14b       abc123def       9.0 GB    100% GPU           8192       4 minutes from now
";
        let models = parse_ollama_ps(ollama_raw);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name, "qwen2.5-coder:14b");
        assert_eq!(models[0].size_gb, 9.0);
        assert_eq!(models[0].processor, "100% GPU");

        let docker_raw = "1a2b3c\tpostgres-dev\tpostgres:16\tUp 2 hours\t0.0.0.0:5432->5432/tcp\n";
        let ctrs = parse_docker_ps(docker_raw, "OrbStack");
        assert_eq!(ctrs.len(), 1);
        assert_eq!(ctrs[0].name, "postgres-dev");
        assert_eq!(ctrs[0].runtime, "OrbStack");

        let docker_json = r#"[{
            "Id": "1a2b3c4d5e6f7890",
            "Names": ["/postgres-dev"],
            "Image": "postgres:16",
            "Status": "Up 2 hours",
            "Ports": [{ "IP": "0.0.0.0", "PrivatePort": 5432, "PublicPort": 5432, "Type": "tcp" }]
        }]"#;
        let json_ctrs = parse_docker_containers_json(docker_json, "OrbStack").unwrap();
        assert_eq!(json_ctrs.len(), 1);
        assert_eq!(json_ctrs[0].id, "1a2b3c4d5e6f");
        assert_eq!(json_ctrs[0].name, "postgres-dev");
        assert_eq!(json_ctrs[0].ports, "0.0.0.0:5432->5432/tcp");
        assert_eq!(
            parse_container_port_map(&json_ctrs)
                .get(&5432)
                .map(String::as_str),
            Some("postgres-dev")
        );
    }

    #[test]
    fn parses_launch_agent_plist_natively() {
        let dir = tempfile::tempdir().unwrap();
        let plist_path = dir.path().join("com.example.agent.plist");
        let mut dict = plist::Dictionary::new();
        dict.insert(
            "Label".into(),
            plist::Value::String("com.example.demo".into()),
        );
        dict.insert(
            "ProgramArguments".into(),
            plist::Value::Array(vec![
                plist::Value::String("/usr/local/bin/demo-agent".into()),
                plist::Value::String("--serve".into()),
            ]),
        );
        plist::Value::Dictionary(dict)
            .to_file_xml(&plist_path)
            .unwrap();
        let (label, program) = parse_launch_agent_plist(&plist_path);
        assert_eq!(label, "com.example.demo");
        assert_eq!(program, "/usr/local/bin/demo-agent");
    }

    #[test]
    fn parses_agent_jsonl_usage_and_openai_models() {
        let ts = parse_iso8601_utc_ms("2026-11-24T10:15:30.123Z").unwrap();
        assert_eq!(ts, 1_795_515_330_000);

        let line = r#"{"timestamp":"2026-11-24T10:15:30.123Z","message":{"model":"claude-sonnet-4-5","usage":{"input_tokens":1200,"output_tokens":340,"cache_read_input_tokens":8000}}}"#;
        let parsed = parse_agent_jsonl_usage_line(line).unwrap();
        assert_eq!(parsed.0, Some(ts));
        assert_eq!(parsed.1, 1200);
        assert_eq!(parsed.2, 340);
        assert_eq!(parsed.3, 8000);
        assert_eq!(parsed.4.as_deref(), Some("claude-sonnet-4-5"));

        let http_raw = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"data\":[{\"id\":\"qwen2.5-coder-32b\"}]}";
        assert_eq!(
            parse_openai_models_json(http_raw),
            vec!["qwen2.5-coder-32b"]
        );
    }

    #[test]
    fn parses_pi_agent_process_and_session_usage() {
        let ps = "\
  700     1   12:00   3.4  184320 /Users/dev/.pi/agent/bin/pi
  701     1   01:00   0.1   10240 /sbin/ping
  702     1   01:00   0.1   10240 /opt/homebrew/bin/pigz
";
        let agents = detect_ai_agents_with_cwds(ps, &[], &HashMap::new());
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].agent_name, "Pi");
        assert_eq!(agents[0].primary_pid, 700);

        let pi_with_cost = r#"{"type":"message","timestamp":"2026-11-27T08:00:00Z","message":{"role":"assistant","model":"glm-5.3","usage":{"input":11719,"output":100,"cacheRead":64,"cost":{"total":0.042}}}}"#;
        let (usage, cost) = parse_agent_jsonl_usage_line_with_cost(pi_with_cost).unwrap();
        assert_eq!(usage.1, 11719);
        assert_eq!(usage.2, 100);
        assert_eq!(usage.3, 64);
        assert_eq!(usage.4.as_deref(), Some("glm-5.3"));
        assert_eq!(cost, Some(0.042));

        let pi_zero_cost = r#"{"type":"message","timestamp":"2026-11-27T08:01:00Z","message":{"role":"assistant","model":"glm-5.4","usage":{"input":1000,"output":200,"cacheRead":0,"cost":{"total":0}}}}"#;
        let (usage2, cost2) = parse_agent_jsonl_usage_line_with_cost(pi_zero_cost).unwrap();
        assert_eq!(usage2.1, 1000);
        assert_eq!(cost2, Some(0.00228));

        // Top-level `input` without an explicit `usage` object must be ignored.
        let false_positive = r#"{"input":100,"output":20,"note":"usage"}"#;
        assert!(parse_agent_jsonl_usage_line_with_cost(false_positive).is_none());

        let pi_dir = tempfile::tempdir().unwrap();
        let sess_dir = pi_dir.path().join("--Users-dev-Work-demo--");
        std::fs::create_dir_all(&sess_dir).unwrap();
        let sess_file = sess_dir.join("session.jsonl");
        std::fs::write(&sess_file, format!("{pi_with_cost}\n{pi_zero_cost}\n")).unwrap();

        let mut found = Vec::new();
        collect_recent_jsonl_files(pi_dir.path(), 3, 0, &mut found);
        assert_eq!(found.len(), 1);
        let now_ms = parse_iso8601_utc_ms("2026-11-27T08:05:00Z").unwrap();
        let cache = Mutex::new(HashMap::new());
        let summary = aggregate_ai_token_usage(&cache, &found, now_ms);
        assert_eq!(summary.input_tokens_24h, 12719);
        assert_eq!(summary.output_tokens_24h, 300);
        assert_eq!(summary.cache_read_tokens_24h, 64);
        // glm-5.4 reports no cost: 1,000 in and 200 out at its published price.
        assert_eq!(summary.estimated_cost_usd_24h, Some(0.04));
        assert_eq!(summary.unpriced_tokens_24h, 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires live macOS host"]
    fn native_quick_switch_matches_defaults_cli() {
        let native = crate::macos_bridge::read_quick_switch_state_native()
            .expect("native CFPreferences quick switch state");
        let dark_mode = cmd_stdout("/usr/bin/defaults", &["read", "-g", "AppleInterfaceStyle"])
            .map(|s| s.trim().eq_ignore_ascii_case("Dark"))
            .unwrap_or(false);
        let show_hidden_files = cmd_stdout(
            "/usr/bin/defaults",
            &["read", "com.apple.finder", "AppleShowAllFiles"],
        )
        .map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);
        let show_desktop_icons = cmd_stdout(
            "/usr/bin/defaults",
            &["read", "com.apple.finder", "CreateDesktop"],
        )
        .map(|s| !matches!(s.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no"))
        .unwrap_or(true);
        assert_eq!(native.dark_mode, dark_mode);
        assert_eq!(native.show_hidden_files, show_hidden_files);
        assert_eq!(native.show_desktop_icons, show_desktop_icons);
    }

    #[test]
    fn lists_git_worktrees_natively_including_linked_and_packed_refs() {
        let root = tempfile::tempdir().unwrap();
        let main_repo = root.path().join("demo");
        let linked_wt = root.path().join("demo-feat");
        std::fs::create_dir_all(main_repo.join(".git/refs/heads")).unwrap();
        std::fs::create_dir_all(main_repo.join(".git/worktrees/feat")).unwrap();
        std::fs::create_dir_all(&linked_wt).unwrap();

        std::fs::write(main_repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            main_repo.join(".git/refs/heads/main"),
            "1234567890abcdef1234567890abcdef12345678\n",
        )
        .unwrap();
        std::fs::write(
            main_repo.join(".git/packed-refs"),
            "# pack-refs\nabcdef1234567890abcdef1234567890abcdef12 refs/heads/feat/native\n",
        )
        .unwrap();
        std::fs::write(
            main_repo.join(".git/worktrees/feat/gitdir"),
            format!("{}\n", linked_wt.join(".git").display()),
        )
        .unwrap();
        std::fs::write(
            main_repo.join(".git/worktrees/feat/HEAD"),
            "ref: refs/heads/feat/native\n",
        )
        .unwrap();

        let items = list_git_worktrees_native(&main_repo, "demo").unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].branch, "main");
        assert_eq!(items[0].head_short, "1234567");
        assert_eq!(items[1].branch, "feat/native");
        assert_eq!(items[1].head_short, "abcdef1");
        assert_eq!(items[1].path, linked_wt.to_string_lossy());
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires live macOS host"]
    fn native_git_worktrees_matches_git_cli() {
        let home = super::super::cache_cleanup::account_home().unwrap();
        let mut tested = 0;
        for root_rel in super::super::storage::current_workspace_roots() {
            let Ok(entries) = std::fs::read_dir(home.join(root_rel)) else {
                continue;
            };
            for entry in entries.flatten().take(24) {
                let repo = entry.path();
                if !repo.is_dir() || !repo.join(".git").is_dir() {
                    continue;
                }
                let name = repo.file_name().and_then(|s| s.to_str()).unwrap_or("repo");
                let native = list_git_worktrees_native(&repo, name).expect("native wt");
                let cli_raw = cmd_stdout(
                    "/usr/bin/git",
                    &[
                        "-C",
                        &repo.to_string_lossy(),
                        "worktree",
                        "list",
                        "--porcelain",
                    ],
                )
                .unwrap();
                let cli = parse_git_worktree_porcelain(&cli_raw, name);
                assert_eq!(native.len(), cli.len(), "repo {name} count mismatch");
                for n in &native {
                    let match_cli = cli
                        .iter()
                        .find(|c| c.branch == n.branch && c.head_short == n.head_short);
                    assert!(match_cli.is_some(), "missing {n:?} in {cli:?}");
                }
                tested += 1;
            }
        }
        assert!(tested > 0);
    }
}
