use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write as _;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{oneshot, Notify};

const APPROVAL_TIMEOUT_SECS: u64 = 115;
const STALE_SESSION_MS: u64 = 2 * 3_600 * 1_000;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
// Tool inputs and results can be large, but not unbounded.
const MAX_REQUEST_BYTES: u64 = 32 << 20;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentApprovalRequest {
    pub id: String,
    pub source: String,
    pub session_id: String,
    pub tool_name: String,
    pub summary: String,
    pub cwd: Option<String>,
    pub requested_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentHookSessionState {
    pub session_id: String,
    pub source: String,
    pub status: String,
    pub last_tool: Option<String>,
    pub last_event: String,
    pub cwd: Option<String>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentHookStatus {
    pub server_running: bool,
    pub socket_path: String,
    pub claude_hooks_installed: bool,
    pub pending_approvals: Vec<AgentApprovalRequest>,
    pub sessions: Vec<AgentHookSessionState>,
}

#[derive(Debug, Deserialize)]
struct HookSocketEnvelope {
    source: String,
    payload: serde_json::Value,
}

struct PendingWaiter {
    request: AgentApprovalRequest,
    responder: oneshot::Sender<String>,
}

pub struct AgentHooksState {
    socket_path: PathBuf,
    server_running: Mutex<bool>,
    pending: Mutex<Vec<PendingWaiter>>,
    sessions: Mutex<HashMap<String, AgentHookSessionState>>,
    notify: Notify,
}

static GLOBAL_SESSION_SNAPSHOT: OnceLock<Mutex<HashMap<String, AgentHookSessionState>>> =
    OnceLock::new();

fn global_sessions_lock() -> &'static Mutex<HashMap<String, AgentHookSessionState>> {
    GLOBAL_SESSION_SNAPSHOT.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn latest_session_states() -> Vec<AgentHookSessionState> {
    let now = now_ms();
    let mut guard = global_sessions_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard.retain(|_, s| now.saturating_sub(s.updated_at_ms) <= STALE_SESSION_MS);
    let mut list: Vec<AgentHookSessionState> = guard.values().cloned().collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.updated_at_ms));
    list
}

pub fn resolve_hook_socket_path(app_data_dir: Option<&Path>) -> PathBuf {
    if let Ok(explicit) = std::env::var("STATPULSE_HOOK_SOCKET") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(dir) = app_data_dir {
        let candidate = dir.join("agent-hooks.sock");
        // macOS sockaddr_un.sun_path limit is 104 bytes; keep a safety margin.
        if candidate.to_string_lossy().len() < 96 {
            return candidate;
        }
    }
    let uid = unsafe { libc::getuid() };
    std::env::temp_dir().join(format!("statpulse-agent-hooks-{uid}.sock"))
}

impl AgentHooksState {
    pub fn new(socket_path: PathBuf) -> Self {
        Self {
            socket_path,
            server_running: Mutex::new(false),
            pending: Mutex::new(Vec::new()),
            sessions: Mutex::new(HashMap::new()),
            notify: Notify::new(),
        }
    }

    pub fn notify_handle(&self) -> &Notify {
        &self.notify
    }

    pub fn status(&self) -> AgentHookStatus {
        let now = now_ms();
        let pending_approvals = {
            let guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            guard.iter().map(|w| w.request.clone()).collect()
        };
        let sessions = {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.retain(|_, s| now.saturating_sub(s.updated_at_ms) <= STALE_SESSION_MS);
            let mut list: Vec<AgentHookSessionState> = guard.values().cloned().collect();
            list.sort_by_key(|a| std::cmp::Reverse(a.updated_at_ms));
            list
        };
        let server_running = *self
            .server_running
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        AgentHookStatus {
            server_running,
            socket_path: self.socket_path.to_string_lossy().into_owned(),
            claude_hooks_installed: are_claude_hooks_installed(),
            pending_approvals,
            sessions,
        }
    }

    pub fn resolve_approval(&self, id: &str, decision: &str) -> Result<bool, String> {
        let normalized = match decision.trim().to_ascii_lowercase().as_str() {
            "allow" | "approve" | "yes" => "allow",
            "deny" | "reject" | "no" => "deny",
            "defer" => "defer",
            other => return Err(format!("Invalid hook decision: {other}")),
        };
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = guard.iter().position(|w| w.request.id == id) {
            let waiter = guard.remove(pos);
            let session_id = waiter.request.session_id.clone();
            let _ = waiter.responder.send(normalized.to_string());
            drop(guard);
            self.update_session_status(&session_id, "working");
            self.notify.notify_waiters();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn update_session(&self, state: AgentHookSessionState) {
        {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.insert(state.session_id.clone(), state.clone());
        }
        {
            let mut global = global_sessions_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            global.insert(state.session_id.clone(), state);
        }
        self.notify.notify_waiters();
    }

    fn update_session_status(&self, session_id: &str, new_status: &str) {
        if let Some(mut s) = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(session_id)
            .map(|entry| {
                entry.status = new_status.to_string();
                entry.updated_at_ms = now_ms();
                entry.clone()
            })
        {
            s.status = new_status.to_string();
            let mut global = global_sessions_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            global.insert(s.session_id.clone(), s);
        }
    }
}

pub fn spawn_hook_server(state: Arc<AgentHooksState>, handle: &tokio::runtime::Handle) {
    handle.spawn(async move {
        let path = state.socket_path.clone();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::remove_file(&path);
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(err) => {
                eprintln!("[agent_hooks] failed to bind {}: {err}", path.display());
                return;
            }
        };
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        *state
            .server_running
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = true;

        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let st = Arc::clone(&state);
                    tokio::spawn(async move {
                        handle_hook_connection(st, stream).await;
                    });
                }
                Err(err) => {
                    eprintln!("[agent_hooks] accept error: {err}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        }
    });
}

async fn handle_hook_connection(state: Arc<AgentHooksState>, mut stream: UnixStream) {
    if !verify_same_user(&stream) {
        return;
    }

    let (reader, mut writer) = stream.split();
    let mut lines = BufReader::new(reader.take(MAX_REQUEST_BYTES));
    let mut line = String::new();
    let read = tokio::time::timeout(REQUEST_TIMEOUT, lines.read_line(&mut line)).await;
    if !matches!(read, Ok(Ok(1..))) {
        return;
    }

    let envelope: HookSocketEnvelope = match serde_json::from_str(line.trim()) {
        Ok(val) => val,
        Err(err) => {
            let _ = writer
                .write_all(format!("{{\"error\":\"{err}\"}}\n").as_bytes())
                .await;
            return;
        }
    };

    let mut rest = Vec::new();
    let response = tokio::select! {
        biased;
        response = process_hook_envelope(&state, envelope) => response,
        // The hook process is gone, so nobody can receive a decision.
        _ = lines.read_to_end(&mut rest) => return,
    };
    if let Ok(mut json) = serde_json::to_string(&response) {
        json.push('\n');
        let _ = writer.write_all(json.as_bytes()).await;
    }
}

// Withdraws an unanswered approval however its request ends: timeout or a
// vanished client.
struct PendingGuard<'a> {
    state: &'a AgentHooksState,
    req_id: String,
    session_id: String,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        let mut guard = self.state.pending.lock().unwrap_or_else(|e| e.into_inner());
        let before = guard.len();
        guard.retain(|w| w.request.id != self.req_id);
        let unanswered = guard.len() != before;
        drop(guard);
        if unanswered {
            self.state
                .update_session_status(&self.session_id, "working");
            self.state.notify.notify_waiters();
        }
    }
}

fn verify_same_user(stream: &UnixStream) -> bool {
    let mut euid: libc::uid_t = 0;
    let mut egid: libc::gid_t = 0;
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut euid, &mut egid) };
    if rc != 0 {
        return false;
    }
    euid == unsafe { libc::geteuid() }
}

async fn process_hook_envelope(
    state: &AgentHooksState,
    envelope: HookSocketEnvelope,
) -> serde_json::Value {
    let payload = &envelope.payload;
    let event = payload
        .get("hook_event_name")
        .and_then(|v| v.as_str())
        .or_else(|| payload.get("event").and_then(|v| v.as_str()))
        .unwrap_or("Notification")
        .to_string();
    let session_id = payload
        .get("session_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_string();
    let tool_name = payload
        .get("tool_name")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let cwd = payload
        .get("cwd")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let mapped_status = match event.as_str() {
        "PermissionRequest" => "waiting_approval",
        "Notification" => {
            let notif_type = payload
                .get("notification_type")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if notif_type.contains("permission") || notif_type.contains("elicitation") {
                "needs_input"
            } else {
                "working"
            }
        }
        "Stop" | "SubagentStop" | "SessionEnd" => "idle",
        _ => "working",
    };

    state.update_session(AgentHookSessionState {
        session_id: session_id.clone(),
        source: envelope.source.clone(),
        status: mapped_status.to_string(),
        last_tool: tool_name.clone(),
        last_event: event.clone(),
        cwd: cwd.clone(),
        updated_at_ms: now_ms(),
    });

    if event == "PermissionRequest" {
        let req_id = format!("req-{}-{}", now_ms(), rand_suffix());
        let tool = tool_name.unwrap_or_else(|| "Tool".to_string());
        let summary = summarize_tool_input(&tool, payload.get("tool_input"));
        let (tx, rx) = oneshot::channel();
        {
            let mut guard = state.pending.lock().unwrap_or_else(|e| e.into_inner());
            guard.push(PendingWaiter {
                request: AgentApprovalRequest {
                    id: req_id.clone(),
                    source: envelope.source,
                    session_id: session_id.clone(),
                    tool_name: tool,
                    summary,
                    cwd,
                    requested_at_ms: now_ms(),
                },
                responder: tx,
            });
        }
        state.notify.notify_waiters();

        let _pending = PendingGuard {
            state,
            req_id,
            session_id,
        };
        let decision =
            match tokio::time::timeout(Duration::from_secs(APPROVAL_TIMEOUT_SECS), rx).await {
                Ok(Ok(dec)) => dec,
                _ => "defer".to_string(),
            };

        if decision == "allow" || decision == "deny" {
            let decision_obj = if decision == "deny" {
                serde_json::json!({
                    "behavior": "deny",
                    "message": "Denied from StatPulse"
                })
            } else {
                serde_json::json!({
                    "behavior": "allow"
                })
            };
            return serde_json::json!({
                "decision": decision,
                "hookSpecificOutput": {
                    "hookEventName": "PermissionRequest",
                    "decision": decision_obj
                }
            });
        }
        return serde_json::json!({ "decision": "defer" });
    }

    serde_json::json!({ "ok": true })
}

fn summarize_tool_input(tool_name: &str, input: Option<&serde_json::Value>) -> String {
    let Some(obj) = input.and_then(|v| v.as_object()) else {
        return tool_name.to_string();
    };
    for key in ["command", "file_path", "path", "pattern", "url", "query"] {
        if let Some(val) = obj.get(key).and_then(|v| v.as_str()) {
            let compact: String = val.split_whitespace().collect::<Vec<_>>().join(" ");
            return truncate_chars(&compact, 88);
        }
    }
    tool_name.to_string()
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let clipped: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{clipped}...")
    } else {
        clipped
    }
}

fn rand_suffix() -> u64 {
    static NEXT_REQ_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_REQ_ID.fetch_add(1, Ordering::Relaxed)
}

pub fn handle_hook_cli(source: &str) -> Result<i32, String> {
    use std::io::{BufRead, Read};
    use std::os::unix::net::UnixStream as StdUnixStream;

    let mut stdin_buf = String::new();
    std::io::stdin()
        .read_to_string(&mut stdin_buf)
        .map_err(|e| e.to_string())?;
    let payload: serde_json::Value = if stdin_buf.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(stdin_buf.trim()).map_err(|e| format!("Invalid hook JSON: {e}"))?
    };

    let app_data = crate::profile_files::default_macos_app_data_dir().ok();
    let sock_path = resolve_hook_socket_path(app_data.as_deref());
    let Ok(mut stream) = StdUnixStream::connect(&sock_path) else {
        // Fail-open when StatPulse UI is not running so CLI hooks never block the user.
        return Ok(0);
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(APPROVAL_TIMEOUT_SECS + 5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));

    let envelope = serde_json::json!({
        "source": source,
        "payload": payload,
    });
    let mut line = serde_json::to_string(&envelope).map_err(|e| e.to_string())?;
    line.push('\n');
    if stream.write_all(line.as_bytes()).is_err() {
        return Ok(0);
    }

    let mut reader = std::io::BufReader::new(stream);
    let mut resp_line = String::new();
    if reader.read_line(&mut resp_line).unwrap_or(0) == 0 {
        return Ok(0);
    }

    if let Ok(resp_json) = serde_json::from_str::<serde_json::Value>(resp_line.trim()) {
        if let Some(hook_out) = resp_json.get("hookSpecificOutput") {
            let out = serde_json::json!({ "hookSpecificOutput": hook_out });
            println!("{}", out);
        }
    }
    Ok(0)
}

fn claude_settings_path() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or_else(|| "HOME not set".to_string())?;
    Ok(PathBuf::from(home).join(".claude").join("settings.json"))
}

fn hook_command_string() -> String {
    if let Ok(exe) = std::env::current_exe() {
        let s = exe.to_string_lossy();
        if s.contains(' ') {
            return format!("\"{s}\" hook claude-code");
        }
        return format!("{s} hook claude-code");
    }
    "statpulse hook claude-code".to_string()
}

// Ours is the command this build writes, or a StatPulse executable in the form
// every release has written: `<exe> hook claude-code`, quoted if it has spaces.
fn is_statpulse_command(item: &serde_json::Value) -> bool {
    let Some(cmd) = item.get("command").and_then(|c| c.as_str()) else {
        return false;
    };
    if cmd == hook_command_string() {
        return true;
    }
    let Some(exe) = cmd.strip_suffix(" hook claude-code") else {
        return false;
    };
    let exe = match exe.strip_prefix('"').and_then(|e| e.strip_suffix('"')) {
        Some(quoted) => quoted,
        None if exe.contains(char::is_whitespace) => return false,
        None => exe,
    };
    Path::new(exe)
        .file_name()
        .is_some_and(|name| name == "statpulse" || name == "statpulse-rune")
}

fn is_statpulse_hook_entry(entry: &serde_json::Value) -> bool {
    entry
        .get("hooks")
        .and_then(|h| h.as_array())
        .is_some_and(|arr| arr.iter().any(is_statpulse_command))
}

// Removes only StatPulse's commands; an entry goes away when nothing is left.
fn remove_statpulse_commands(entry: &mut serde_json::Value) -> bool {
    if !is_statpulse_hook_entry(entry) {
        return true;
    }
    let Some(items) = entry.get_mut("hooks").and_then(|h| h.as_array_mut()) else {
        return true;
    };
    items.retain(|item| !is_statpulse_command(item));
    !items.is_empty()
}

pub fn are_claude_hooks_installed() -> bool {
    let Ok(path) = claude_settings_path() else {
        return false;
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return false;
    };
    let Some(hooks) = json.get("hooks").and_then(|v| v.as_object()) else {
        return false;
    };
    ["PermissionRequest", "PostToolUse", "Notification", "Stop"]
        .iter()
        .all(|ev| {
            hooks
                .get(*ev)
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().any(is_statpulse_hook_entry))
                .unwrap_or(false)
        })
}

pub fn install_claude_code_hooks(
    enable: bool,
    settings_override: Option<&Path>,
) -> Result<bool, String> {
    let path = match settings_override {
        Some(p) => p.to_path_buf(),
        None => claude_settings_path()?,
    };
    let mut root: serde_json::Value = if path.exists() {
        let raw = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        if raw.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(&raw).map_err(|e| format!("Invalid Claude settings.json: {e}"))?
        }
    } else {
        serde_json::json!({})
    };

    let obj = root
        .as_object_mut()
        .ok_or_else(|| "Claude settings.json root must be a JSON object".to_string())?;

    let events = [
        "PermissionRequest",
        "PreToolUse",
        "PostToolUse",
        "Notification",
        "Stop",
    ];
    let cmd = hook_command_string();

    let hooks_val = obj
        .entry("hooks")
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    let hooks_obj = hooks_val
        .as_object_mut()
        .ok_or_else(|| "Claude settings.json `hooks` must be an object".to_string())?;

    for ev in events {
        let entry = hooks_obj
            .entry(ev)
            .or_insert_with(|| serde_json::Value::Array(Vec::new()));
        let arr = entry
            .as_array_mut()
            .ok_or_else(|| format!("hooks.{ev} must be an array"))?;
        arr.retain_mut(remove_statpulse_commands);
        if enable {
            arr.push(serde_json::json!({
                "hooks": [{
                    "type": "command",
                    "command": cmd,
                }]
            }));
        }
        if arr.is_empty() && !enable {
            hooks_obj.remove(ev);
        }
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let formatted = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    write_settings(&path, &format!("{formatted}\n")).map_err(|e| e.to_string())?;

    Ok(enable)
}

// Atomic replace that writes through a symlinked settings file and keeps its
// permissions: it can hold API keys.
fn write_settings(path: &Path, contents: &str) -> std::io::Result<()> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(contents.as_bytes())?;
    if let Ok(existing) = std::fs::metadata(&path) {
        file.as_file().set_permissions(existing.permissions())?;
    }
    file.as_file().sync_all()?;
    file.persist(&path)?;
    Ok(())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn permission_request_resolves_with_decision() {
        let state = Arc::new(AgentHooksState::new(PathBuf::from("/tmp/unused-test.sock")));
        let st_clone = Arc::clone(&state);
        let fut = tokio::spawn(async move {
            process_hook_envelope(
                &st_clone,
                HookSocketEnvelope {
                    source: "claude-code".to_string(),
                    payload: serde_json::json!({
                        "hook_event_name": "PermissionRequest",
                        "session_id": "sess-1",
                        "tool_name": "Bash",
                        "tool_input": { "command": "rm -rf /tmp/build" },
                        "cwd": "/Users/dev/project"
                    }),
                },
            )
            .await
        });

        for _ in 0..20 {
            let st = state.status();
            if let Some(req) = st.pending_approvals.first() {
                assert_eq!(req.tool_name, "Bash");
                assert!(req.summary.contains("rm -rf /tmp/build"));
                assert!(state.resolve_approval(&req.id, "allow").unwrap());
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let resp = fut.await.unwrap();
        assert_eq!(resp["decision"], "allow");
        assert_eq!(resp["hookSpecificOutput"]["decision"]["behavior"], "allow");
    }

    #[tokio::test]
    async fn approval_is_withdrawn_when_the_hook_client_disconnects() {
        let state = Arc::new(AgentHooksState::new(PathBuf::from("/tmp/unused-test.sock")));
        let (mut client, server) = UnixStream::pair().unwrap();
        let connection = tokio::spawn(handle_hook_connection(Arc::clone(&state), server));
        client
            .write_all(b"{\"source\":\"claude-code\",\"payload\":{\"hook_event_name\":\"PermissionRequest\",\"session_id\":\"gone\",\"cwd\":\"/Users/dev/project\"}}\n")
            .await
            .unwrap();
        for _ in 0..100 {
            if !state.status().pending_approvals.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(state.status().pending_approvals.len(), 1);

        drop(client);
        tokio::time::timeout(Duration::from_secs(2), connection)
            .await
            .expect("the request must end with its client")
            .unwrap();
        let status = state.status();
        assert!(status.pending_approvals.is_empty());
        assert_eq!(status.sessions[0].status, "working");
    }

    #[test]
    fn install_keeps_the_settings_symlink_mode_and_other_commands() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("dotfiles.json");
        let settings = dir.path().join("settings.json");
        // The user merged StatPulse's command into an entry of their own.
        std::fs::write(
            &target,
            serde_json::json!({
                "hooks": { "Stop": [{ "hooks": [
                    { "type": "command", "command": "user-notify" },
                    { "type": "command", "command": "/Applications/StatPulse.app/Contents/MacOS/statpulse hook claude-code" },
                    { "type": "command", "command": "other-tool hook claude-code" },
                    { "type": "command", "command": "/Users/me/dev/statpulse/bin/user-notify hook claude-code" },
                    { "type": "command", "command": "\"/Users/me/My Apps/StatPulse.app/Contents/MacOS/statpulse\" hook claude-code" }
                ] }] }
            })
            .to_string(),
        )
        .unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&target, &settings).unwrap();

        install_claude_code_hooks(false, Some(&settings)).unwrap();

        assert!(std::fs::symlink_metadata(&settings)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
        let commands: Vec<_> = json["hooks"]["Stop"][0]["hooks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["command"].as_str().unwrap())
            .collect();
        assert_eq!(
            commands,
            [
                "user-notify",
                "other-tool hook claude-code",
                "/Users/me/dev/statpulse/bin/user-notify hook claude-code"
            ]
        );
    }

    #[test]
    fn install_leaves_neighbouring_files_alone() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("settings.json");
        let backup = dir.path().join("settings.json.tmp");
        std::fs::write(&backup, b"user backup").unwrap();

        install_claude_code_hooks(true, Some(&settings)).unwrap();

        assert_eq!(std::fs::read(&backup).unwrap(), b"user backup");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn install_and_remove_claude_hooks_preserves_existing_keys() {
        let dir = std::env::temp_dir().join(format!("statpulse-hooks-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.json");
        std::fs::write(
            &settings,
            serde_json::json!({
                "theme": "dark",
                "hooks": {
                    "PreToolUse": [{
                        "matcher": "Write",
                        "hooks": [{ "type": "command", "command": "user-lint" }]
                    }]
                }
            })
            .to_string(),
        )
        .unwrap();

        install_claude_code_hooks(true, Some(&settings)).unwrap();
        let enabled_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(enabled_json["theme"], "dark");
        assert_eq!(
            enabled_json["hooks"]["PreToolUse"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        install_claude_code_hooks(false, Some(&settings)).unwrap();
        let disabled_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(disabled_json["theme"], "dark");
        let pre = disabled_json["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(pre.len(), 1);
        assert_eq!(pre[0]["hooks"][0]["command"], "user-lint");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
