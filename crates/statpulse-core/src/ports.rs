use crate::proc_info::{classify_coding_agent, is_dev_server_binary};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const PORTS_CACHE_TTL: Duration = Duration::from_millis(2500);

#[derive(Clone)]
struct PidMetadata {
    process_name: String,
    cwd: Option<String>,
    launcher: Option<String>,
}

type PortsCache = OnceLock<Mutex<Option<(Instant, Vec<ListeningPort>)>>>;

static LISTENING_PORTS_CACHE: PortsCache = OnceLock::new();
static FAST_PORTS_CACHE: PortsCache = OnceLock::new();
static RAW_PORTS_CACHE: PortsCache = OnceLock::new();
static PID_METADATA_CACHE: OnceLock<Mutex<HashMap<u32, PidMetadata>>> = OnceLock::new();
static PID_CWD_CACHE: OnceLock<Mutex<HashMap<u32, Option<String>>>> = OnceLock::new();

fn clear_ports_caches_inner(shrink: bool) {
    for cache in [&LISTENING_PORTS_CACHE, &FAST_PORTS_CACHE, &RAW_PORTS_CACHE] {
        if let Some(cell) = cache.get() {
            if let Ok(mut guard) = cell.lock() {
                *guard = None;
            }
        }
    }
    if let Some(cache) = PID_METADATA_CACHE.get() {
        if let Ok(mut guard) = cache.lock() {
            guard.clear();
            if shrink {
                guard.shrink_to_fit();
            }
        }
    }
    if let Some(cache) = PID_CWD_CACHE.get() {
        if let Ok(mut guard) = cache.lock() {
            guard.clear();
            if shrink {
                guard.shrink_to_fit();
            }
        }
    }
}

pub fn invalidate_ports_cache() {
    clear_ports_caches_inner(false);
}

pub fn clear_caches() {
    clear_ports_caches_inner(true);
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ListeningPort {
    pub port: u16,
    pub pid: u32,
    pub process_name: String,
    pub bind_address: String,
    pub is_exposed: bool,
    #[serde(default)]
    pub is_system: bool,
    #[serde(default)]
    pub project_path: Option<String>,
    #[serde(default)]
    pub launcher: Option<String>,
    #[serde(default)]
    pub container_name: Option<String>,
    /// Identifies the process behind pid; 0 when it is unknown.
    #[serde(skip)]
    pub start_sec: u64,
}

/// Returns `true` when `process_name` matches a built-in macOS daemon or system
/// helper (including 16-byte `lsof`/`proc_name` prefixes such as `ControlCe`).
pub fn is_known_macos_system_daemon(process_name: &str) -> bool {
    matches!(
        process_name,
        "ControlCenter"
            | "ControlCe"
            | "rapportd"
            | "sharingd"
            | "AirPlayXPCHelper"
            | "AirPlayXP"
            | "mDNSResponder"
            | "mDNSRespo"
            | "cupsd"
            | "remoted"
            | "screensharingd"
            | "screensha"
            | "ARDAgent"
            | "identityservicesd"
            | "identitys"
            | "imagent"
            | "apsd"
            | "netbiosd"
            | "smbd"
            | "WiFiAgent"
            | "UserEventAgent"
            | "UserEvent"
    )
}

fn read_cached_ports(cache: &PortsCache) -> Option<Vec<ListeningPort>> {
    let lock = cache.get_or_init(|| Mutex::new(None));
    let guard = lock.lock().ok()?;
    let (captured_at, cached) = guard.as_ref()?;
    (captured_at.elapsed() < PORTS_CACHE_TTL).then(|| cached.clone())
}

fn spawn_lsof_listening_ports() -> Result<Vec<ListeningPort>, String> {
    let output = Command::new("/usr/sbin/lsof")
        .args(["-iTCP", "-sTCP:LISTEN", "-n", "-P"])
        .output()
        .map_err(|e| format!("Failed to run lsof: {e}"))?;

    if !output.status.success() && output.stdout.is_empty() {
        return Ok(Vec::new());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_lsof_listening_ports(&stdout))
}

#[cfg(target_os = "macos")]
mod native_ports {
    use super::{insert_listening_port, sort_listening_ports, ListeningPort};
    use std::collections::BTreeMap;
    use std::net::{Ipv4Addr, Ipv6Addr};

    const PROX_FDTYPE_SOCKET: u32 = 2;
    const PROC_PIDFDSOCKETINFO: libc::c_int = 3;
    const SOCKINFO_TCP: libc::c_int = 2;
    const TSI_S_LISTEN: libc::c_int = 1;
    const INI_IPV4: u8 = 0x1;

    #[repr(C)]
    #[derive(Copy, Clone)]
    pub(super) struct InSockInfo {
        pub insi_fport: libc::c_int,
        pub insi_lport: libc::c_int,
        pub insi_gencnt: u64,
        pub insi_flags: u32,
        pub insi_flow: u32,
        pub insi_vflag: u8,
        pub insi_ip_ttl: u8,
        pub _pad0: u16,
        pub rfu_1: u32,
        pub insi_faddr: [u8; 16],
        pub insi_laddr: [u8; 16],
        pub _tail: [u8; 16],
    }

    #[repr(C)]
    #[derive(Copy, Clone)]
    pub(super) struct TcpSockInfo {
        pub tcpsi_ini: InSockInfo,
        pub tcpsi_state: libc::c_int,
        pub tcpsi_timer: [libc::c_int; 4],
        pub tcpsi_mss: libc::c_int,
        pub tcpsi_flags: u32,
        pub rfu_1: u32,
        pub tcpsi_tp: u64,
    }

    #[repr(C)]
    #[derive(Copy, Clone)]
    pub(super) struct SocketInfo {
        pub _head: [u8; 160],
        pub soi_family: libc::c_int,
        pub _mid: [u8; 68],
        pub soi_kind: libc::c_int,
        pub rfu_1: u32,
        pub pri_tcp: TcpSockInfo,
        // `soi_proto` is a union whose largest member (`un_sockinfo`) is 528 bytes;
        // `socket_info` is 768 bytes total (`240 + 528`).
        pub _proto_tail: [u8; 528 - std::mem::size_of::<TcpSockInfo>()],
    }

    #[repr(C)]
    #[derive(Copy, Clone)]
    pub(super) struct SocketFdInfo {
        pub _pfi: [u8; 24],
        pub psi: SocketInfo,
    }

    pub(super) fn format_socket_bind_address(
        family: libc::c_int,
        vflag: u8,
        laddr: [u8; 16],
    ) -> Option<(String, bool)> {
        if family == libc::AF_INET {
            let ip4 = Ipv4Addr::new(laddr[12], laddr[13], laddr[14], laddr[15]);
            if ip4.is_unspecified() {
                Some(("*".to_string(), true))
            } else {
                Some((ip4.to_string(), false))
            }
        } else if family == libc::AF_INET6 {
            let ip6 = Ipv6Addr::from(laddr);
            if ip6.is_unspecified() {
                let addr = if (vflag & INI_IPV4) != 0 { "*" } else { "[::]" };
                Some((addr.to_string(), true))
            } else if let Some(ip4) = ip6.to_ipv4_mapped() {
                if ip4.is_unspecified() {
                    Some(("*".to_string(), true))
                } else {
                    Some((ip4.to_string(), false))
                }
            } else {
                Some((format!("[{ip6}]"), false))
            }
        } else {
            None
        }
    }

    fn list_pid_fds(pid: libc::pid_t, buf: &mut Vec<libc::proc_fdinfo>) -> usize {
        if buf.len() < 512 {
            buf.resize(512, unsafe { std::mem::zeroed() });
        }
        loop {
            let cap_bytes = buf
                .len()
                .saturating_mul(std::mem::size_of::<libc::proc_fdinfo>());
            let got = unsafe {
                libc::proc_pidinfo(
                    pid,
                    libc::PROC_PIDLISTFDS,
                    0,
                    buf.as_mut_ptr().cast(),
                    cap_bytes as libc::c_int,
                )
            };
            if got <= 0 {
                return 0;
            }
            let got_usize = got as usize;
            if got_usize < cap_bytes || buf.len() >= 65_536 {
                return got_usize / std::mem::size_of::<libc::proc_fdinfo>();
            }
            let new_len = buf.len().saturating_mul(2);
            buf.resize(new_len, unsafe { std::mem::zeroed() });
        }
    }

    pub(super) fn list_listening_ports_native() -> Option<Vec<ListeningPort>> {
        let pids = if unsafe { libc::geteuid() } == 0 {
            crate::proc_info::list_all_pids()?
        } else {
            crate::proc_info::list_uid_pids()?
        };
        let mut ports: BTreeMap<(u16, u32), ListeningPort> = BTreeMap::new();
        let mut fd_buf: Vec<libc::proc_fdinfo> = Vec::with_capacity(512);
        let sfi_size = std::mem::size_of::<SocketFdInfo>() as libc::c_int;

        for pid in pids {
            if pid <= 0 {
                continue;
            }
            let nfds = list_pid_fds(pid, &mut fd_buf);
            if nfds == 0 {
                continue;
            }
            let mut proc_info: Option<(String, bool)> = None;

            for fd in &fd_buf[..nfds] {
                if fd.proc_fdtype != PROX_FDTYPE_SOCKET {
                    continue;
                }
                let mut sfi: SocketFdInfo = unsafe { std::mem::zeroed() };
                let got = unsafe {
                    libc::proc_pidfdinfo(
                        pid,
                        fd.proc_fd,
                        PROC_PIDFDSOCKETINFO,
                        (&raw mut sfi).cast(),
                        sfi_size,
                    )
                };
                if got != sfi_size || sfi.psi.soi_kind != SOCKINFO_TCP {
                    continue;
                }
                let tcp = sfi.psi.pri_tcp;
                if tcp.tcpsi_state != TSI_S_LISTEN {
                    continue;
                }
                let port = u16::from_be((tcp.tcpsi_ini.insi_lport & 0xffff) as u16);
                if port == 0 {
                    continue;
                }
                let Some((bind_address, is_exposed)) = format_socket_bind_address(
                    sfi.psi.soi_family,
                    tcp.tcpsi_ini.insi_vflag,
                    tcp.tcpsi_ini.insi_laddr,
                ) else {
                    continue;
                };
                let (name, is_system) = proc_info.get_or_insert_with(|| {
                    let (resolved, is_sys_path) =
                        crate::proc_info::pid_short_name_and_system(pid as u32);
                    let name = resolved.unwrap_or_else(|| format!("pid-{pid}"));
                    let is_sys = is_sys_path || super::is_known_macos_system_daemon(&name);
                    (name, is_sys)
                });
                insert_listening_port(
                    &mut ports,
                    port,
                    pid as u32,
                    name.clone(),
                    bind_address,
                    is_exposed,
                    *is_system,
                );
            }
        }

        Some(sort_listening_ports(ports))
    }
}

fn collect_raw_listening_ports() -> Result<Vec<ListeningPort>, String> {
    #[cfg(target_os = "macos")]
    {
        if let Some(native) = native_ports::list_listening_ports_native() {
            return Ok(native);
        }
    }
    spawn_lsof_listening_ports()
}

fn apply_container_attribution(
    list: &mut [ListeningPort],
    containers: &[crate::system_extras::ContainerItem],
) {
    let container_map = crate::system_extras::parse_container_port_map(containers);
    if !container_map.is_empty() {
        for port in list.iter_mut() {
            if let Some(ctr) = container_map.get(&port.port) {
                port.container_name = Some(ctr.clone());
            }
        }
    }
}

fn list_raw_listening_ports_cached() -> Result<Vec<ListeningPort>, String> {
    let lock = RAW_PORTS_CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((captured_at, cached)) = guard.as_ref() {
        if captured_at.elapsed() < PORTS_CACHE_TTL {
            return Ok(cached.clone());
        }
    }
    let mut list = collect_raw_listening_ports()?;
    for port in list.iter_mut() {
        port.start_sec = crate::system_extras::process_start_sec(port.pid);
    }
    *guard = Some((Instant::now(), list.clone()));
    Ok(list)
}

pub fn list_listening_ports_fast() -> Result<Vec<ListeningPort>, String> {
    if let Some(cached) = read_cached_ports(&LISTENING_PORTS_CACHE) {
        return Ok(cached);
    }
    if let Some(cached) = read_cached_ports(&FAST_PORTS_CACHE) {
        return Ok(cached);
    }

    let mut list = list_raw_listening_ports_cached()?;
    if let Some(pid_cache) = PID_METADATA_CACHE.get() {
        if let Ok(guard) = pid_cache.lock() {
            for port in list.iter_mut() {
                if let Some(meta) = guard.get(&port.pid) {
                    if meta.process_name == port.process_name {
                        port.project_path = meta.cwd.clone();
                        port.launcher = meta.launcher.clone();
                    }
                }
            }
        }
    }
    apply_container_attribution(
        &mut list,
        &crate::system_extras::cached_containers_snapshot(),
    );
    if let Ok(mut guard) = FAST_PORTS_CACHE.get_or_init(|| Mutex::new(None)).lock() {
        *guard = Some((Instant::now(), list.clone()));
    }
    Ok(list)
}

pub fn cached_listening_ports_snapshot() -> Vec<ListeningPort> {
    newest_cached_ports([&LISTENING_PORTS_CACHE, &FAST_PORTS_CACHE])
}

fn newest_cached_ports(caches: [&PortsCache; 2]) -> Vec<ListeningPort> {
    let mut newest: Option<(Instant, Vec<ListeningPort>)> = None;
    for lock in caches.into_iter().filter_map(OnceLock::get) {
        if let Ok(guard) = lock.lock() {
            if let Some((captured_at, cached)) = guard.as_ref() {
                if newest.as_ref().is_none_or(|(at, _)| captured_at > at) {
                    newest = Some((*captured_at, cached.clone()));
                }
            }
        }
    }
    newest.map(|(_, list)| list).unwrap_or_default()
}

pub fn list_listening_ports() -> Result<Vec<ListeningPort>, String> {
    if let Some(cached) = read_cached_ports(&LISTENING_PORTS_CACHE) {
        return Ok(cached);
    }

    let mut list = list_raw_listening_ports_cached()?;
    enrich_listening_ports(&mut list);

    if let Ok(mut guard) = LISTENING_PORTS_CACHE
        .get_or_init(|| Mutex::new(None))
        .lock()
    {
        *guard = Some((Instant::now(), list.clone()));
    }
    Ok(list)
}

pub fn kill_listening_port(port: u16) -> Result<String, String> {
    stop_listeners(port, list_listening_ports()?)
}

fn stop_listeners(port: u16, list: Vec<ListeningPort>) -> Result<String, String> {
    let targets: Vec<_> = list.into_iter().filter(|p| p.port == port).collect();
    if targets.is_empty() {
        return Err(format!("No listening TCP process found on port {port}."));
    }
    let mut terminated = Vec::new();
    for item in targets {
        crate::system_extras::ProcessTarget::listed(item.pid, item.start_sec)?.terminate()?;
        terminated.push(format!("{} (PID {})", item.process_name, item.pid));
    }
    Ok(format!(
        "Sent SIGTERM to {} on port {port}.",
        terminated.join(", ")
    ))
}

pub fn resolve_pid_cwds(pids: &[u32]) -> HashMap<u32, Option<String>> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let cache = PID_CWD_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let active: HashSet<u32> = pids.iter().copied().collect();
    let mut missing = Vec::new();
    if let Ok(mut guard) = cache.lock() {
        guard.retain(|pid, _| active.contains(pid));
        for &pid in pids {
            if !guard.contains_key(&pid) {
                missing.push(pid);
            }
        }
    }
    if !missing.is_empty() {
        #[cfg(target_os = "macos")]
        let parsed: HashMap<u32, String> = missing
            .iter()
            .filter_map(|&pid| crate::proc_info::pid_cwd(pid).map(|cwd| (pid, cwd)))
            .collect();
        #[cfg(not(target_os = "macos"))]
        let parsed = {
            let pid_arg = missing
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(",");
            Command::new("/usr/sbin/lsof")
                .args(["-a", "-d", "cwd", "-Fn", "-p", &pid_arg])
                .output()
                .ok()
                .map(|o| parse_lsof_cwd_output(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default()
        };
        if let Ok(mut guard) = cache.lock() {
            for pid in missing {
                guard.insert(pid, parsed.get(&pid).cloned());
            }
        }
    }
    cache.lock().map(|g| g.clone()).unwrap_or_default()
}

pub fn cached_pid_cwds() -> HashMap<u32, Option<String>> {
    PID_CWD_CACHE
        .get()
        .and_then(|m| m.lock().ok())
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub fn enrich_listening_ports(list: &mut [ListeningPort]) {
    if list.is_empty() {
        if let Some(pid_cache) = PID_METADATA_CACHE.get() {
            if let Ok(mut guard) = pid_cache.lock() {
                guard.clear();
            }
        }
        return;
    }

    let active_pids: HashSet<u32> = list.iter().map(|p| p.pid).collect();
    let pid_cache = PID_METADATA_CACHE.get_or_init(|| Mutex::new(HashMap::new()));

    let mut missing_pids: Vec<u32> = Vec::new();
    {
        if let Ok(mut guard) = pid_cache.lock() {
            guard.retain(|pid, _| active_pids.contains(pid));
            for port in list.iter() {
                let needs_fetch = match guard.get(&port.pid) {
                    Some(meta) => meta.process_name != port.process_name,
                    None => true,
                };
                if needs_fetch {
                    missing_pids.push(port.pid);
                }
            }
        } else {
            missing_pids = active_pids.iter().copied().collect();
        }
    }
    missing_pids.sort_unstable();
    missing_pids.dedup();

    if !missing_pids.is_empty() {
        #[cfg(target_os = "macos")]
        let (cwd_map, ppid_map) = {
            let mut cwds = HashMap::with_capacity(missing_pids.len());
            let mut ppids = HashMap::with_capacity(missing_pids.len() * 4);
            for &pid in &missing_pids {
                if let Some(cwd) = crate::proc_info::pid_cwd(pid) {
                    cwds.insert(pid, cwd);
                }
                let mut curr = pid;
                for _ in 0..10 {
                    if let Some(&(ppid, _)) = ppids.get(&curr) {
                        if ppid <= 1 || ppid == curr {
                            break;
                        }
                        curr = ppid;
                        continue;
                    }
                    let Some((ppid, comm)) = crate::proc_info::pid_ppid_and_comm(curr) else {
                        break;
                    };
                    ppids.insert(curr, (ppid, comm));
                    if ppid <= 1 || ppid == curr {
                        break;
                    }
                    curr = ppid;
                }
            }
            (cwds, ppids)
        };
        #[cfg(not(target_os = "macos"))]
        let (cwd_map, ppid_map) = {
            let pid_arg = missing_pids
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(",");

            std::thread::scope(|s| {
                let cwd_handle = s.spawn(|| {
                    Command::new("/usr/sbin/lsof")
                        .args(["-a", "-d", "cwd", "-Fn", "-p", &pid_arg])
                        .output()
                        .ok()
                        .map(|o| parse_lsof_cwd_output(&String::from_utf8_lossy(&o.stdout)))
                        .unwrap_or_default()
                });
                let ps_handle = s.spawn(|| {
                    crate::proc_info::shared_ps_snapshot()
                        .map(|raw| parse_shared_ps_parent_map(&raw))
                        .unwrap_or_default()
                });
                (
                    cwd_handle.join().unwrap_or_default(),
                    ps_handle.join().unwrap_or_default(),
                )
            })
        };

        if let Ok(mut guard) = pid_cache.lock() {
            for &pid in &missing_pids {
                let proc_name = list
                    .iter()
                    .find(|p| p.pid == pid)
                    .map(|p| p.process_name.clone())
                    .unwrap_or_default();
                let cwd = cwd_map.get(&pid).cloned();
                let launcher = resolve_port_launcher(pid, &proc_name, &ppid_map);
                guard.insert(
                    pid,
                    PidMetadata {
                        process_name: proc_name,
                        cwd,
                        launcher,
                    },
                );
            }
        }
    }

    if let Ok(guard) = pid_cache.lock() {
        for port in list.iter_mut() {
            if let Some(meta) = guard.get(&port.pid) {
                port.project_path = meta.cwd.clone();
                port.launcher = meta.launcher.clone();
            }
        }
    }

    apply_container_attribution(list, &crate::system_extras::collect_containers());
}

pub fn parse_lsof_cwd_output(raw: &str) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let mut current_pid: Option<u32> = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(pid_str) = trimmed.strip_prefix('p') {
            current_pid = pid_str.parse::<u32>().ok();
        } else if let Some(path) = trimmed.strip_prefix('n') {
            if let Some(pid) = current_pid {
                if !path.is_empty() && path != "/" {
                    map.insert(pid, path.to_string());
                }
            }
        }
    }
    map
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn next_ws_token(s: &str) -> Option<(&str, &str)> {
    let trimmed = s.trim_start();
    let idx = trimmed.find(char::is_whitespace)?;
    Some((&trimmed[..idx], trimmed[idx..].trim_start()))
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn parse_shared_ps_parent_map(raw: &str) -> HashMap<u32, (u32, String)> {
    let mut map = HashMap::new();
    for line in raw.lines() {
        let Some((pid_s, rest)) = next_ws_token(line) else {
            continue;
        };
        let Some((ppid_s, rest)) = next_ws_token(rest) else {
            continue;
        };
        let Some((_, rest)) = next_ws_token(rest) else {
            continue;
        };
        let Some((_, rest)) = next_ws_token(rest) else {
            continue;
        };
        let Some((_, rest)) = next_ws_token(rest) else {
            continue;
        };
        let Some((_, rest)) = next_ws_token(rest) else {
            continue;
        };
        let comm = rest.trim();
        if comm.is_empty() {
            continue;
        }
        if let (Ok(pid), Ok(ppid)) = (pid_s.parse::<u32>(), ppid_s.parse::<u32>()) {
            map.insert(pid, (ppid, comm.to_string()));
        }
    }
    map
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn parse_ps_parent_map(raw: &str) -> HashMap<u32, (u32, String)> {
    let mut map = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(3, char::is_whitespace);
        let Some(pid_s) = parts.next().filter(|s| !s.is_empty()) else {
            continue;
        };
        let rest = trimmed[pid_s.len()..].trim_start();
        let Some(space_idx) = rest.find(char::is_whitespace) else {
            continue;
        };
        let ppid_s = &rest[..space_idx];
        let comm = rest[space_idx..].trim();
        if let (Ok(pid), Ok(ppid)) = (pid_s.parse::<u32>(), ppid_s.parse::<u32>()) {
            map.insert(pid, (ppid, comm.to_string()));
        }
    }
    map
}

pub fn resolve_port_launcher(
    pid: u32,
    process_name: &str,
    ppid_map: &HashMap<u32, (u32, String)>,
) -> Option<String> {
    let mut direct_ppid = None;
    let mut curr = pid;
    for hop in 0..10 {
        let Some((ppid, comm)) = ppid_map.get(&curr) else {
            break;
        };
        if hop == 0 {
            direct_ppid = Some(*ppid);
        } else {
            if let Some(agent) = classify_coding_agent(comm) {
                return Some(agent.into());
            }
            let lower = comm.to_ascii_lowercase();
            if lower.contains("visual studio code") || lower.contains("/code.app/") {
                return Some("VS Code".into());
            }
            if lower.contains("iterm2")
                || lower.contains("terminal.app")
                || lower.contains("warp")
                || lower.contains("ghostty")
                || lower.contains("alacritty")
                || lower.contains("kitty")
            {
                return Some("Terminal".into());
            }
            if lower.contains("docker") || lower.contains("orbstack") || lower.contains("vpnkit") {
                return Some("Docker".into());
            }
        }
        if *ppid <= 1 || *ppid == curr {
            break;
        }
        curr = *ppid;
    }

    if direct_ppid == Some(1) {
        let pname = process_name.to_ascii_lowercase();
        if is_dev_server_binary(&pname) {
            return Some("Orphaned (launchd)".into());
        }
    }
    None
}

fn insert_listening_port(
    ports: &mut BTreeMap<(u16, u32), ListeningPort>,
    port: u16,
    pid: u32,
    process_name: String,
    bind_address: String,
    is_exposed: bool,
    is_system: bool,
) {
    let key = (port, pid);
    match ports.get_mut(&key) {
        Some(existing) => {
            if is_exposed && !existing.is_exposed {
                existing.is_exposed = true;
                existing.bind_address = bind_address;
            }
            existing.is_system |= is_system;
        }
        None => {
            ports.insert(
                key,
                ListeningPort {
                    port,
                    pid,
                    process_name,
                    bind_address,
                    is_exposed,
                    is_system,
                    project_path: None,
                    launcher: None,
                    container_name: None,
                    start_sec: 0,
                },
            );
        }
    }
}

fn sort_listening_ports(ports: BTreeMap<(u16, u32), ListeningPort>) -> Vec<ListeningPort> {
    let mut list: Vec<ListeningPort> = ports.into_values().collect();
    list.sort_by_key(|p| (!(1024..=49151).contains(&p.port), p.port, p.pid));
    list
}

pub fn parse_lsof_listening_ports(raw: &str) -> Vec<ListeningPort> {
    let mut ports: BTreeMap<(u16, u32), ListeningPort> = BTreeMap::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("COMMAND") {
            continue;
        }
        let Some(before_listen) = trimmed.strip_suffix("(LISTEN)") else {
            continue;
        };
        let parts: Vec<&str> = before_listen.split_whitespace().collect();
        if parts.len() < 9 {
            continue;
        }

        let raw_cmd = parts[0].replace("\\x20", " ");
        let Ok(pid) = parts[1].parse::<u32>() else {
            continue;
        };
        let endpoint = parts[parts.len() - 1];
        let Some((bind_address, port_str)) = endpoint.rsplit_once(':') else {
            continue;
        };
        let Ok(port) = port_str.parse::<u16>() else {
            continue;
        };

        let is_exposed = bind_address == "*" || bind_address == "0.0.0.0" || bind_address == "[::]";
        let is_system = is_known_macos_system_daemon(&raw_cmd);
        insert_listening_port(
            &mut ports,
            port,
            pid,
            raw_cmd,
            bind_address.to_string(),
            is_exposed,
            is_system,
        );
    }

    sort_listening_ports(ports)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn a_port_listed_for_an_exited_process_does_not_stop_its_successor() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = child.id();
        let listed = |start_sec| ListeningPort {
            port: 5173,
            pid,
            start_sec,
            process_name: "node".into(),
            bind_address: "127.0.0.1".into(),
            is_exposed: false,
            is_system: false,
            project_path: None,
            launcher: None,
            container_name: None,
        };
        let start = crate::system_extras::process_start_sec(pid);
        let refused = stop_listeners(5173, vec![listed(start - 1)]);
        std::thread::sleep(Duration::from_millis(100));
        let alive = child.try_wait().unwrap().is_none();
        let stopped = stop_listeners(5173, vec![listed(start)]);
        if stopped.is_err() {
            let _ = child.kill();
        }
        child.wait().unwrap();
        assert!(alive, "another process was stopped");
        assert!(refused.unwrap_err().contains("changed or exited"));
        assert!(stopped.is_ok());
    }

    #[test]
    fn parses_and_deduplicates_listening_ports_flagging_exposed_binds() {
        let sample = "\
COMMAND     PID    USER   FD   TYPE             DEVICE SIZE/OFF NODE NAME
ControlCe  1129 beowulf    9u  IPv4 0x111      0t0  TCP *:7000 (LISTEN)
ControlCe  1129 beowulf   10u  IPv6 0x222      0t0  TCP *:7000 (LISTEN)
node      46409 beowulf  142u  IPv4 0x333      0t0  TCP 127.0.0.1:3000 (LISTEN)
vite      48211 beowulf   18u  IPv6 0x444      0t0  TCP [::]:5173 (LISTEN)
Google\\x20Chrome 500 beowulf 12u IPv4 0x555  0t0  TCP 127.0.0.1:59000 (LISTEN)
";
        let parsed = parse_lsof_listening_ports(sample);
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].port, 3000);
        assert!(!parsed[0].is_exposed);
        assert!(!parsed[0].is_system);
        assert_eq!(parsed[0].bind_address, "127.0.0.1");

        assert_eq!(parsed[1].port, 5173);
        assert!(parsed[1].is_exposed);
        assert!(!parsed[1].is_system);

        assert_eq!(parsed[2].port, 7000);
        assert!(parsed[2].is_exposed);
        assert!(parsed[2].is_system);

        assert_eq!(parsed[3].port, 59000);
        assert_eq!(parsed[3].process_name, "Google Chrome");
        assert!(!parsed[3].is_system);
    }

    #[test]
    fn cached_snapshot_prefers_the_most_recent_scan() {
        let list = |port: u16| {
            parse_lsof_listening_ports(&format!(
                "node 46409 dev 1u IPv4 0x1 0t0 TCP 127.0.0.1:{port} (LISTEN)"
            ))
        };
        let earlier = Instant::now();
        let later = earlier + Duration::from_secs(60);
        let enriched: PortsCache = OnceLock::from(Mutex::new(Some((earlier, list(3000)))));
        let fast: PortsCache = OnceLock::from(Mutex::new(Some((later, list(4000)))));
        assert_eq!(newest_cached_ports([&enriched, &fast])[0].port, 4000);
        assert_eq!(newest_cached_ports([&fast, &enriched])[0].port, 4000);
        assert!(newest_cached_ports([&OnceLock::new(), &OnceLock::new()]).is_empty());
    }

    #[test]
    fn classifies_macos_system_daemons_without_touching_user_runtimes() {
        assert!(crate::proc_info::is_macos_system_executable(
            "/System/Library/CoreServices/ControlCenter.app/Contents/MacOS/ControlCenter"
        ));
        assert!(crate::proc_info::is_macos_system_executable(
            "/usr/libexec/rapportd"
        ));
        assert!(!crate::proc_info::is_macos_system_executable(
            "/usr/bin/python3"
        ));
        assert!(!crate::proc_info::is_macos_system_executable(
            "/opt/homebrew/bin/node"
        ));
        assert!(is_known_macos_system_daemon("ControlCenter"));
        assert!(is_known_macos_system_daemon("ControlCe"));
        assert!(is_known_macos_system_daemon("rapportd"));
        assert!(!is_known_macos_system_daemon("node"));
        assert!(!is_known_macos_system_daemon("python3"));
    }

    #[test]
    fn parses_lsof_cwd_and_classifies_parent_launcher() {
        let cwd_raw = "\
p46409
fcwd
n/Users/dev/Work/example-project
p1
fcwd
n/
";
        let cwds = parse_lsof_cwd_output(cwd_raw);
        assert_eq!(
            cwds.get(&46409).map(String::as_str),
            Some("/Users/dev/Work/example-project")
        );
        assert!(!cwds.contains_key(&1));

        let ps_raw = "\
  46409   46000 /usr/local/bin/node
  46000   45000 /bin/zsh
  45000       1 /Applications/Cursor.app/Contents/MacOS/Cursor
  99999       1 /usr/local/bin/node
";
        let ppid_map = parse_ps_parent_map(ps_raw);
        assert_eq!(
            resolve_port_launcher(46409, "node", &ppid_map).as_deref(),
            Some("Cursor")
        );
        assert_eq!(
            resolve_port_launcher(99999, "node", &ppid_map).as_deref(),
            Some("Orphaned (launchd)")
        );

        let shared_raw = "\
  46409   46000 S    01:23:45   2.5  65536 /usr/local/bin/node
  46000   45000 S+      12:34   0.0  12345 /bin/zsh
  45000       1 S       45:00   1.2 102400 /Applications/Cursor.app/Contents/MacOS/Cursor Helper (Renderer)
";
        let shared_map = parse_shared_ps_parent_map(shared_raw);
        assert_eq!(
            resolve_port_launcher(46409, "node", &shared_map).as_deref(),
            Some("Cursor")
        );

        let pi_ps_raw = "\
  52000   51000 /usr/local/bin/vite
  51000       1 /Users/dev/.pi/agent/bin/pi
";
        let pi_map = parse_ps_parent_map(pi_ps_raw);
        assert_eq!(
            resolve_port_launcher(52000, "vite", &pi_map).as_deref(),
            Some("Pi")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_socket_fdinfo_layout_matches_macos_sdk() {
        use super::native_ports::{InSockInfo, SocketFdInfo, SocketInfo, TcpSockInfo};
        use std::mem::{offset_of, size_of};

        assert_eq!(size_of::<SocketFdInfo>(), 792);
        assert_eq!(offset_of!(SocketFdInfo, psi), 24);
        assert_eq!(offset_of!(SocketInfo, soi_family), 160);
        assert_eq!(offset_of!(SocketInfo, soi_kind), 232);
        assert_eq!(offset_of!(SocketInfo, pri_tcp), 240);
        assert_eq!(offset_of!(TcpSockInfo, tcpsi_state), 80);
        assert_eq!(offset_of!(InSockInfo, insi_lport), 4);
        assert_eq!(offset_of!(InSockInfo, insi_vflag), 24);
        assert_eq!(offset_of!(InSockInfo, insi_laddr), 48);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn formats_ipv4_and_ipv6_bind_addresses_consistently() {
        use super::native_ports::format_socket_bind_address;

        let mut v4_any = [0_u8; 16];
        v4_any[12..16].copy_from_slice(&[0, 0, 0, 0]);
        assert_eq!(
            format_socket_bind_address(libc::AF_INET, 0x1, v4_any),
            Some(("*".into(), true))
        );

        let mut v4_local = [0_u8; 16];
        v4_local[12..16].copy_from_slice(&[127, 0, 0, 1]);
        assert_eq!(
            format_socket_bind_address(libc::AF_INET, 0x1, v4_local),
            Some(("127.0.0.1".into(), false))
        );

        let v6_any = [0_u8; 16];
        assert_eq!(
            format_socket_bind_address(libc::AF_INET6, 0x2, v6_any),
            Some(("[::]".into(), true))
        );
        assert_eq!(
            format_socket_bind_address(libc::AF_INET6, 0x3, v6_any),
            Some(("*".into(), true))
        );

        let mut v6_local = [0_u8; 16];
        v6_local[15] = 1;
        assert_eq!(
            format_socket_bind_address(libc::AF_INET6, 0x2, v6_local),
            Some(("[::1]".into(), false))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_libproc_detects_bound_tcp_listeners_and_cwd() {
        let v4_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ipv4 loopback");
        let v4_port = v4_listener.local_addr().unwrap().port();
        let v6_listener = std::net::TcpListener::bind("[::1]:0").ok();
        let v6_port = v6_listener
            .as_ref()
            .and_then(|l| l.local_addr().ok())
            .map(|a| a.port());

        let ports = super::native_ports::list_listening_ports_native()
            .expect("native listening ports scan");
        let self_pid = std::process::id();

        let v4_entry = ports
            .iter()
            .find(|p| p.pid == self_pid && p.port == v4_port)
            .expect("ipv4 listener present");
        assert_eq!(v4_entry.bind_address, "127.0.0.1");
        assert!(!v4_entry.is_exposed);

        if let Some(port6) = v6_port {
            let v6_entry = ports
                .iter()
                .find(|p| p.pid == self_pid && p.port == port6)
                .expect("ipv6 listener present");
            assert_eq!(v6_entry.bind_address, "[::1]");
            assert!(!v6_entry.is_exposed);
        }

        let cwds = resolve_pid_cwds(&[self_pid]);
        assert!(cwds.get(&self_pid).and_then(|o| o.as_ref()).is_some());
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "live host port parity and timing diagnostic"]
    fn live_host_native_ports_parity_and_timing() {
        let native = super::native_ports::list_listening_ports_native().expect("native");
        let lsof = spawn_lsof_listening_ports().expect("lsof");
        let native_keys: Vec<(u16, u32, bool)> = native
            .iter()
            .map(|p| (p.port, p.pid, p.is_exposed))
            .collect();
        let lsof_keys: Vec<(u16, u32, bool)> =
            lsof.iter().map(|p| (p.port, p.pid, p.is_exposed)).collect();
        assert_eq!(native_keys, lsof_keys, "port/pid/exposed parity");

        let mut native_ms = Vec::new();
        for _ in 0..20 {
            let t = Instant::now();
            let _ = super::native_ports::list_listening_ports_native();
            native_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let mut lsof_ms = Vec::new();
        for _ in 0..5 {
            let t = Instant::now();
            let _ = spawn_lsof_listening_ports();
            lsof_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        native_ms.sort_by(f64::total_cmp);
        lsof_ms.sort_by(f64::total_cmp);
        println!(
            "native p50={:.2}ms (n=20) vs lsof p50={:.2}ms (n=5)",
            native_ms[native_ms.len() / 2],
            lsof_ms[lsof_ms.len() / 2]
        );
    }
}
