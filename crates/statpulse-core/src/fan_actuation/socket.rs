use super::lease::{lease_now, ActuationLease};
use super::protocol::{FanCommand, FanHardware, FanResponse};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::{Duration, Instant};

// Only helpers that confirm firmware restoration bind this socket; daemons
// from earlier builds answering other endpoints are never contacted.
pub const SOCKET_PATH: &str = "/var/run/statpulse/confirmed-actuation.sock";

const MAX_REQUEST_BYTES: usize = 4096;
const IO_TIMEOUT: Duration = Duration::from_secs(12);
const SERVER_IO_TIMEOUT: Duration = Duration::from_secs(1);

// Once the Mac is going to sleep, no command except SetTarget may hold up the
// sleep restore for longer than this. (Taking manual control of a fan can
// legitimately need about 11 seconds.) Giving up is safe: the daemon restores System Auto when the
// client of a command is gone, whether it has run that command yet or not.
const SLEEP_REPLY_TIMEOUT: Duration = Duration::from_secs(2);

/// Why a command has no reply. If `sent`, the daemon may have carried it out.
#[derive(Debug)]
pub struct SendError {
    pub message: String,
    pub sent: bool,
}

pub fn send_command(path: &Path, command: &FanCommand) -> Result<FanResponse, String> {
    try_send_command(path, command).map_err(|error| error.message)
}

pub fn try_send_command(path: &Path, command: &FanCommand) -> Result<FanResponse, SendError> {
    send_command_unless_sleeping(path, command, crate::power_management::is_sleeping)
}

fn send_command_unless_sleeping(
    path: &Path,
    command: &FanCommand,
    is_sleeping: impl Fn() -> bool,
) -> Result<FanResponse, SendError> {
    let stream = send_request(path, command).map_err(|message| SendError {
        message,
        sent: false,
    })?;
    let shorten = !matches!(command, FanCommand::SetTarget { .. });
    read_reply(&stream, || shorten && is_sleeping())
        .and_then(|reply| serde_json::from_slice(&reply).map_err(|error| error.to_string()))
        .map_err(|message| SendError {
            message,
            sent: true,
        })
}

fn send_request(path: &Path, command: &FanCommand) -> Result<UnixStream, String> {
    let mut stream = UnixStream::connect(path).map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(IO_TIMEOUT))
        .map_err(|error| error.to_string())?;
    let mut payload = serde_json::to_vec(command).map_err(|error| error.to_string())?;
    payload.push(b'\n');
    stream
        .write_all(&payload)
        .map_err(|error| error.to_string())?;
    stream
        .shutdown(std::net::Shutdown::Write)
        .map_err(|error| error.to_string())?;
    Ok(stream)
}

pub fn serve_connection(
    stream: UnixStream,
    authorized_uid: u32,
    hardware: &mut impl FanHardware,
    lease: &mut ActuationLease,
) -> Result<(), String> {
    serve_connection_with_timeout(stream, authorized_uid, hardware, lease, SERVER_IO_TIMEOUT)
}

fn serve_connection_with_timeout(
    mut stream: UnixStream,
    authorized_uid: u32,
    hardware: &mut impl FanHardware,
    lease: &mut ActuationLease,
    io_timeout: Duration,
) -> Result<(), String> {
    // Callers restore System Auto on an error, so nothing a peer does before it
    // is authorized may produce one. macOS rejects socket options with EINVAL
    // once the peer has closed.
    if peer_uid(&stream).ok() != Some(authorized_uid) {
        let _ = stream.set_write_timeout(Some(io_timeout));
        let _ = write_response(
            &mut stream,
            &FanResponse::Error {
                message: "fan actuation is limited to the active console user".into(),
            },
        );
        return Ok(());
    }

    stream
        .set_write_timeout(Some(io_timeout))
        .map_err(|error| error.to_string())?;
    let command = match read_message_with_timeout(&stream, io_timeout).and_then(|payload| {
        serde_json::from_slice::<FanCommand>(&payload).map_err(|e| e.to_string())
    }) {
        Ok(command) => command,
        Err(message) => {
            let _ = lease.execute(FanCommand::RestoreAll, hardware, lease_now);
            write_response(&mut stream, &FanResponse::Error { message })?;
            return Ok(());
        }
    };

    // The lease may have run out while the request was being read, or the Mac
    // may have slept. A heartbeat arriving now must not revive that hold.
    if lease.should_restore(lease_now()) {
        let _ = lease.execute(FanCommand::RestoreAll, hardware, lease_now);
    }
    let response = lease.execute(command, hardware, lease_now);
    if let Err(error) = write_response(&mut stream, &response) {
        let _ = lease.execute(FanCommand::RestoreAll, hardware, lease_now);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
pub fn accept_once(
    listener: &UnixListener,
    authorized_uid: u32,
    hardware: &mut impl FanHardware,
    lease: &mut ActuationLease,
) -> Result<(), String> {
    let (stream, _) = listener.accept().map_err(|error| error.to_string())?;
    serve_connection(stream, authorized_uid, hardware, lease)
}

pub fn try_accept_once(
    listener: &UnixListener,
    authorized_uid: u32,
    hardware: &mut impl FanHardware,
    lease: &mut ActuationLease,
) -> Result<bool, String> {
    match listener.accept() {
        Ok((stream, _)) => {
            // macOS hands the listener's O_NONBLOCK to accepted sockets, which
            // would turn a client that has not written yet into a failed read.
            stream
                .set_nonblocking(false)
                .map_err(|error| error.to_string())?;
            serve_connection(stream, authorized_uid, hardware, lease)?;
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

/// Wait up to `timeout` for a pending connection on `listener` via `poll(2)`.
pub fn wait_for_connection(listener: &UnixListener, timeout: Duration) -> Result<bool, String> {
    wait_readable(listener, timeout)
}

fn wait_readable(socket: &impl AsRawFd, timeout: Duration) -> Result<bool, String> {
    let mut pollfd = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let timeout_ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
    let rc = unsafe { libc::poll(&mut pollfd, 1, timeout_ms) };
    if rc < 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(err.to_string());
    }
    Ok(rc > 0 && (pollfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0)
}

// Polls instead of using a read timeout: macOS rejects socket options once the
// daemon has replied and closed.
fn read_reply(stream: &UnixStream, is_sleeping: impl Fn() -> bool) -> Result<Vec<u8>, String> {
    let mut deadline = Instant::now() + IO_TIMEOUT;
    let mut sleep_seen = false;
    let mut message = Vec::new();
    let mut chunk = [0; 512];
    loop {
        if !sleep_seen && is_sleeping() {
            sleep_seen = true;
            deadline = deadline.min(Instant::now() + SLEEP_REPLY_TIMEOUT);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("fan actuation helper did not reply in time".into());
        }
        // Short waits, so that sleep beginning meanwhile is noticed.
        let wait = remaining.clamp(Duration::from_millis(1), Duration::from_millis(100));
        if !wait_readable(stream, wait)? {
            continue;
        }
        let count = (&*stream)
            .read(&mut chunk)
            .map_err(|error| error.to_string())?;
        if count == 0 {
            return finish_message(message);
        }
        message.extend_from_slice(&chunk[..count]);
        if message.len() > MAX_REQUEST_BYTES {
            return Err("fan actuation reply is too large".into());
        }
    }
}

fn finish_message(mut message: Vec<u8>) -> Result<Vec<u8>, String> {
    if message.last() != Some(&b'\n') {
        return Err("fan actuation request must end with a newline".into());
    }
    message.pop();
    Ok(message)
}

fn read_message_with_timeout(stream: &UnixStream, timeout: Duration) -> Result<Vec<u8>, String> {
    let deadline = Instant::now() + timeout;
    let mut message = Vec::new();
    let mut chunk = [0; 512];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("fan actuation request timed out".into());
        }
        stream
            .set_read_timeout(Some(remaining.max(Duration::from_millis(1))))
            .map_err(|error| error.to_string())?;
        let count = (&*stream)
            .read(&mut chunk)
            .map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        message.extend_from_slice(&chunk[..count]);
        if message.len() > MAX_REQUEST_BYTES {
            return Err("fan actuation request is too large".into());
        }
    }
    finish_message(message)
}

fn write_response(stream: &mut UnixStream, response: &FanResponse) -> Result<(), String> {
    let mut payload = serde_json::to_vec(response).map_err(|error| error.to_string())?;
    payload.push(b'\n');
    stream
        .write_all(&payload)
        .map_err(|error| error.to_string())
}

fn peer_uid(stream: &UnixStream) -> std::io::Result<u32> {
    let mut uid = 0;
    let mut gid = 0;
    // Apple documents getpeereid(3) as a reliable credential check for connected
    // SOCK_STREAM Unix-domain peers.
    // Source: https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man3/getpeereid.3.html
    let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    if result == 0 {
        Ok(uid)
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        accept_once, send_command, send_command_unless_sleeping, serve_connection_with_timeout,
        try_accept_once, try_send_command,
    };
    use crate::fan_actuation::lease::{lease_now, ActuationLease};
    use crate::fan_actuation::protocol::{FanCommand, FanEnvelope, FanHardware, FanResponse};
    use crate::power_management::PowerState;
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::thread;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct FixtureHardware {
        fans: BTreeMap<usize, (i32, i32)>,
        targets: BTreeMap<usize, i32>,
        restored: Vec<usize>,
    }

    impl FixtureHardware {
        fn with_fan(mut self, id: usize, min_rpm: i32, max_rpm: i32) -> Self {
            self.fans.insert(id, (min_rpm, max_rpm));
            self
        }
    }

    impl FanHardware for FixtureHardware {
        fn envelopes(&self) -> Result<Vec<FanEnvelope>, String> {
            Ok(self
                .fans
                .iter()
                .map(|(id, (min_rpm, max_rpm))| FanEnvelope {
                    id: *id,
                    min_rpm: *min_rpm,
                    max_rpm: *max_rpm,
                })
                .collect())
        }

        fn set_target(&mut self, fan_id: usize, rpm: i32) -> Result<(), String> {
            self.targets.insert(fan_id, rpm);
            Ok(())
        }

        fn system_auto(&mut self, fan_id: usize) -> Result<(), String> {
            self.restored.push(fan_id);
            Ok(())
        }
    }

    #[test]
    fn accepts_commands_from_authorized_peer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("authorized.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let uid = unsafe { libc::geteuid() };
        let server = thread::spawn(move || {
            let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
            let mut lease = ActuationLease::new(Duration::from_secs(5), Instant::now());
            accept_once(&listener, uid, &mut hardware, &mut lease).unwrap();
            hardware
        });

        let response = send_command(
            &path,
            &FanCommand::SetTarget {
                fan_id: 0,
                rpm: 3200,
            },
        )
        .unwrap();

        let hardware = server.join().unwrap();
        assert_eq!(response, FanResponse::Ok);
        assert_eq!(hardware.targets.get(&0), Some(&3200));
    }

    #[test]
    fn rejects_commands_from_other_users() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unauthorized.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let mut client = UnixStream::connect(&path).unwrap();
        let mut request = serde_json::to_vec(&FanCommand::SetTarget {
            fan_id: 0,
            rpm: 3200,
        })
        .unwrap();
        request.push(b'\n');
        client.write_all(&request).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
        let mut lease = ActuationLease::new(Duration::from_secs(5), Instant::now());
        let other_uid = unsafe { libc::geteuid() } ^ 1;
        accept_once(&listener, other_uid, &mut hardware, &mut lease).unwrap();
        let mut reply = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(client), &mut reply).unwrap();
        let response: FanResponse = serde_json::from_str(&reply).unwrap();
        assert!(matches!(response, FanResponse::Error { .. }));
        assert!(hardware.targets.is_empty());
        assert!(hardware.restored.is_empty());
    }

    #[test]
    fn idle_peer_releases_daemon_before_lease_expires() {
        let (server, client) = UnixStream::pair().unwrap();
        let uid = unsafe { libc::geteuid() };
        let started = Instant::now();
        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
        let mut lease = ActuationLease::new(Duration::from_secs(5), Instant::now());
        let _result = serve_connection_with_timeout(
            server,
            uid,
            &mut hardware,
            &mut lease,
            Duration::from_millis(60),
        );
        drop(client);
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(hardware.restored, vec![0]);
    }

    #[test]
    fn slow_peer_cannot_extend_request_deadline() {
        let (server, mut client) = UnixStream::pair().unwrap();
        let uid = unsafe { libc::geteuid() };
        let (completion, finished) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
            let mut lease = ActuationLease::new(Duration::from_secs(5), Instant::now());
            let result = serve_connection_with_timeout(
                server,
                uid,
                &mut hardware,
                &mut lease,
                Duration::from_millis(60),
            );
            completion.send((result, hardware)).unwrap();
        });

        for _ in 0..6 {
            if client.write_all(b" ").is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        let (_result, hardware) = finished.recv_timeout(Duration::from_secs(1)).unwrap();
        drop(client);
        worker.join().unwrap();
        assert_eq!(hardware.restored, vec![0]);
    }

    #[test]
    fn malformed_authorized_request_restores_system_auto() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("malformed.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let uid = unsafe { libc::geteuid() };
        let server = thread::spawn(move || {
            let mut hardware = FixtureHardware::default()
                .with_fan(0, 1200, 6000)
                .with_fan(1, 1200, 6000);
            let mut lease = ActuationLease::new(Duration::from_secs(5), Instant::now());
            accept_once(&listener, uid, &mut hardware, &mut lease).unwrap();
            hardware
        });

        let mut stream = UnixStream::connect(&path).unwrap();
        stream.write_all(b"{not-json}\n").unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();

        let hardware = server.join().unwrap();
        assert!(response.contains("error"));
        assert_eq!(hardware.restored, vec![0, 1]);
    }

    #[test]
    fn slow_first_write_on_a_nonblocking_listener_is_not_an_error() {
        // The daemon's listener is non-blocking and wakes on connect, so it can
        // reach the read before the client has written its request.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("race.sock");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut client = UnixStream::connect(&path).unwrap();
        let writer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            client
                .write_all(b"{\"command\":\"set_target\",\"fan_id\":0,\"rpm\":3200}\n")
                .unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            let mut reply = String::new();
            client.read_to_string(&mut reply).unwrap();
            reply
        });

        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
        let mut lease = ActuationLease::new(Duration::from_secs(5), Instant::now());
        let uid = unsafe { libc::geteuid() };
        assert!(try_accept_once(&listener, uid, &mut hardware, &mut lease).unwrap());

        let reply = writer.join().unwrap();
        assert_eq!(
            serde_json::from_str::<FanResponse>(&reply).unwrap(),
            FanResponse::Ok
        );
        assert_eq!(hardware.targets.get(&0), Some(&3200));
        assert!(hardware.restored.is_empty());
    }

    #[test]
    fn unauthorized_peer_that_vanishes_is_ignored() {
        // The daemon restores System Auto when this returns an error, so an
        // error here would let any local user cancel the console user's fans.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vanished.sock");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        drop(UnixStream::connect(&path).unwrap());

        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
        let mut lease = ActuationLease::new(Duration::from_secs(5), Instant::now());
        let other_uid = unsafe { libc::geteuid() } ^ 1;
        assert_eq!(
            try_accept_once(&listener, other_uid, &mut hardware, &mut lease),
            Ok(true)
        );
        assert!(hardware.restored.is_empty());
    }

    #[test]
    fn slow_heartbeat_cannot_revive_a_lease_that_expired_while_it_was_read() {
        let uid = unsafe { libc::geteuid() };
        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
        let mut lease = ActuationLease::new(Duration::from_millis(100), lease_now());
        let target = FanCommand::SetTarget {
            fan_id: 0,
            rpm: 3200,
        };
        assert_eq!(
            lease.execute(target, &mut hardware, lease_now),
            FanResponse::Ok
        );

        let (server, mut client) = UnixStream::pair().unwrap();
        let writer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            client.write_all(b"{\"command\":\"heartbeat\"}\n").unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            client
        });
        serve_connection_with_timeout(
            server,
            uid,
            &mut hardware,
            &mut lease,
            Duration::from_secs(1),
        )
        .unwrap();
        writer.join().unwrap();
        assert_eq!(hardware.restored, vec![0]);
        assert!(lease.is_idle());
    }

    #[test]
    fn stalled_helper_cannot_hold_up_the_sleep_restore() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stalled.sock");
        // Connections queue here and are never answered.
        let _listener = UnixListener::bind(&path).unwrap();
        let power = PowerState::new();
        let (writing, write_started) = std::sync::mpsc::channel();
        let (power, path) = (&power, &path);
        thread::scope(|scope| {
            scope.spawn(move || {
                power.while_awake(|| {
                    writing.send(()).unwrap();
                    let inhibit = FanCommand::SetChargingEnabled { enabled: false };
                    let lost = send_command_unless_sleeping(path, &inhibit, || power.is_sleeping())
                        .unwrap_err();
                    assert!(lost.sent);
                });
            });
            write_started.recv().unwrap();
            let started = Instant::now();
            let mut reached = None;
            power.on_will_sleep(|| {
                reached = Some(started.elapsed());
                send_command_unless_sleeping(path, &FanCommand::RestoreAll, || power.is_sleeping())
                    .unwrap_err();
            });
            assert!(reached.unwrap() < Duration::from_secs(3), "{reached:?}");
            assert!(started.elapsed() < Duration::from_secs(6));
        });
    }

    #[test]
    fn slow_replies_are_accepted_while_awake_and_for_fan_targets_even_at_sleep() {
        let target = FanCommand::SetTarget {
            fan_id: 0,
            rpm: 3200,
        };
        for (command, sleeping) in [(FanCommand::RestoreAll, false), (target, true)] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("slow.sock");
            let listener = UnixListener::bind(&path).unwrap();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                thread::sleep(Duration::from_millis(2500));
                stream.write_all(b"{\"status\":\"ok\"}\n").unwrap();
            });
            let reply = send_command_unless_sleeping(&path, &command, || sleeping);
            server.join().unwrap();
            assert_eq!(reply.unwrap(), FanResponse::Ok);
        }
    }

    #[test]
    fn unreachable_helper_is_reported_as_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.sock");
        let error = try_send_command(&missing, &FanCommand::RestoreAll).unwrap_err();
        assert!(!error.sent);
    }

    #[test]
    fn oversized_request_is_refused_and_restores_system_auto() {
        let (server, mut client) = UnixStream::pair().unwrap();
        let uid = unsafe { libc::geteuid() };
        client.write_all(&[b' '; 4097]).unwrap();
        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
        let mut lease = ActuationLease::new(Duration::from_secs(5), Instant::now());
        serve_connection_with_timeout(
            server,
            uid,
            &mut hardware,
            &mut lease,
            Duration::from_secs(1),
        )
        .unwrap();
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert!(reply.contains("too large"), "{reply}");
        assert_eq!(hardware.restored, vec![0]);
    }

    #[test]
    fn wait_for_connection_wakes_immediately_on_client_connect() {
        use super::wait_for_connection;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("poll-wake.sock");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();

        assert!(!wait_for_connection(&listener, Duration::from_millis(5)).unwrap());

        let client_path = path.clone();
        let connector = thread::spawn(move || {
            thread::sleep(Duration::from_millis(15));
            UnixStream::connect(&client_path).unwrap()
        });

        let started = Instant::now();
        let ready = wait_for_connection(&listener, Duration::from_secs(2)).unwrap();
        let elapsed = started.elapsed();
        let _client = connector.join().unwrap();

        assert!(ready);
        assert!(
            elapsed < Duration::from_millis(500),
            "poll took too long to wake: {elapsed:?}"
        );
    }
}
