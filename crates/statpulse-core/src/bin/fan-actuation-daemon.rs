use statpulse_core::fan_actuation::console_user::active_console_uid;
use statpulse_core::fan_actuation::lease::{lease_now, ActuationLease};
use statpulse_core::fan_actuation::migration::remove_legacy_helper;
use statpulse_core::fan_actuation::protocol::{FanCommand, FanHardware, FanResponse};
use statpulse_core::fan_actuation::smc_adapter::SmcFanHardware;
use statpulse_core::fan_actuation::socket::{try_accept_once, wait_for_connection, SOCKET_PATH};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_signal(_: libc::c_int) {
    SHUTDOWN.store(true, Ordering::Relaxed);
}

fn main() {
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("fan actuation daemon must run as root");
        std::process::exit(1);
    }

    if let Err(error) = run() {
        eprintln!("fan actuation daemon failed: {error}");
        std::process::exit(1);
    }
}

const LEASE_TIMEOUT: Duration = Duration::from_secs(5);
// How soon the loop notices lease expiry or a console-user change while
// something is held.
const HELD_POLL: Duration = Duration::from_millis(100);
// With nothing held there is no deadline to miss. A connection or a signal
// still ends the wait at once, and the console user is read again before any
// command is accepted.
const IDLE_POLL: Duration = Duration::from_secs(1);

struct Supervisor<H> {
    hardware: H,
    lease: ActuationLease,
    console: Option<u32>,
    restore_failed: bool,
}

impl<H: FanHardware> Supervisor<H> {
    fn new(hardware: H, lease_timeout: Duration) -> Self {
        Self {
            hardware,
            lease: ActuationLease::new(lease_timeout, lease_now()),
            console: None,
            restore_failed: false,
        }
    }

    fn restore_all(&mut self) -> bool {
        match self
            .lease
            .execute(FanCommand::RestoreAll, &mut self.hardware, lease_now)
        {
            FanResponse::Error { message } => {
                if !self.restore_failed {
                    eprintln!("fan actuation system auto recovery failed: {message}");
                }
                self.restore_failed = true;
                false
            }
            _ => {
                if self.restore_failed {
                    eprintln!("fan actuation system auto recovery restored");
                }
                self.restore_failed = false;
                true
            }
        }
    }

    fn step(&mut self, listener: &UnixListener, observed: Option<u32>) {
        if observed != self.console {
            // A console-user change invalidates both authorization and any
            // manual state written for the previous user; restore once per
            // transition instead of on every poll with no user.
            self.console = observed;
            self.restore_all();
        } else if self.lease.should_restore(lease_now()) {
            self.restore_all();
        }

        let Some(authorized_uid) = observed else {
            std::thread::sleep(Duration::from_millis(250));
            return;
        };

        match try_accept_once(
            listener,
            authorized_uid,
            &mut self.hardware,
            &mut self.lease,
        ) {
            Ok(true) => (),
            Ok(false) => {
                let timeout = if self.lease.is_idle() {
                    IDLE_POLL
                } else {
                    HELD_POLL
                };
                let _ = wait_for_connection(listener, timeout);
            }
            Err(error) => {
                self.restore_all();
                eprintln!("fan actuation request failed: {error}");
            }
        }
    }
}

#[allow(function_casts_as_integer)]
fn run() -> Result<(), String> {
    unsafe {
        libc::signal(libc::SIGTERM, handle_signal as libc::sighandler_t);
        libc::signal(libc::SIGINT, handle_signal as libc::sighandler_t);
    }

    // Restore before anything that can fail: a previous instance may have died
    // while holding the fans.
    let mut supervisor = Supervisor::new(SmcFanHardware, LEASE_TIMEOUT);
    supervisor.restore_all();
    remove_legacy_helper()?;

    let socket_dir = Path::new(SOCKET_PATH)
        .parent()
        .ok_or_else(|| format!("invalid socket path: {SOCKET_PATH}"))?;
    fs::create_dir_all(socket_dir).map_err(|error| error.to_string())?;
    fs::set_permissions(socket_dir, fs::Permissions::from_mode(0o755))
        .map_err(|error| error.to_string())?;

    let socket_path = Path::new(SOCKET_PATH);
    if socket_path.exists() {
        fs::remove_file(socket_path).map_err(|error| error.to_string())?;
    }

    let listener = UnixListener::bind(socket_path).map_err(|error| error.to_string())?;
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    // Console users can change without a daemon restart; peer UID authorization gates commands.
    fs::set_permissions(socket_path, fs::Permissions::from_mode(0o666))
        .map_err(|error| error.to_string())?;

    while !SHUTDOWN.load(Ordering::Relaxed) {
        supervisor.step(&listener, active_console_uid().ok());
    }

    if !supervisor.restore_all() {
        std::thread::sleep(Duration::from_millis(250));
        supervisor.restore_all();
    }
    let restored = !supervisor.restore_failed;
    let _ = fs::remove_file(socket_path);
    if !restored {
        return Err("final fan restore to system auto is unconfirmed".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Supervisor;
    use statpulse_core::fan_actuation::protocol::{FanCommand, FanEnvelope, FanHardware};
    use std::io::Write;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct FakeHardware {
        target: Option<i32>,
        restores: usize,
        failing_restores: usize,
    }

    impl FanHardware for FakeHardware {
        fn envelopes(&self) -> Result<Vec<FanEnvelope>, String> {
            Ok(vec![FanEnvelope {
                id: 0,
                min_rpm: 1200,
                max_rpm: 6000,
            }])
        }
        fn set_target(&mut self, _fan_id: usize, rpm: i32) -> Result<(), String> {
            self.target = Some(rpm);
            Ok(())
        }
        fn system_auto(&mut self, _fan_id: usize) -> Result<(), String> {
            self.restores += 1;
            if self.failing_restores > 0 {
                self.failing_restores -= 1;
                return Err("restore failed".into());
            }
            self.target = None;
            Ok(())
        }
    }

    struct Daemon {
        _dir: tempfile::TempDir,
        path: PathBuf,
        listener: UnixListener,
        uid: Option<u32>,
        supervisor: Supervisor<FakeHardware>,
    }

    // A running daemon with the console user seen and fan 0 held at 3200 RPM by
    // a client that has since disconnected.
    fn holding_daemon(lease_timeout: Duration) -> Daemon {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.sock");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let uid = Some(unsafe { libc::geteuid() });
        let mut supervisor = Supervisor::new(FakeHardware::default(), lease_timeout);
        let client = request(
            &path,
            &FanCommand::SetTarget {
                fan_id: 0,
                rpm: 3200,
            },
        );
        supervisor.step(&listener, uid);
        drop(client);
        assert_eq!(supervisor.hardware.target, Some(3200));
        supervisor.hardware.restores = 0;
        Daemon {
            _dir: dir,
            path,
            listener,
            uid,
            supervisor,
        }
    }

    fn request(path: &std::path::Path, command: &FanCommand) -> UnixStream {
        let mut client = UnixStream::connect(path).unwrap();
        let mut payload = serde_json::to_vec(command).unwrap();
        payload.push(b'\n');
        client.write_all(&payload).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        client
    }

    impl Daemon {
        fn step(&mut self) {
            self.supervisor.step(&self.listener, self.uid);
        }

        fn run_until_restored(&mut self, limit: Duration) {
            let started = Instant::now();
            while self.supervisor.hardware.target.is_some() {
                assert!(started.elapsed() < limit, "System Auto was not restored");
                self.step();
            }
        }
    }

    #[test]
    fn crashed_client_loses_its_fans_when_the_lease_expires() {
        let mut daemon = holding_daemon(Duration::from_millis(300));
        daemon.step();
        assert_eq!(daemon.supervisor.hardware.target, Some(3200));
        daemon.run_until_restored(Duration::from_secs(2));
        assert_eq!(daemon.supervisor.hardware.restores, 1);
    }

    #[test]
    fn stalled_clients_cannot_delay_the_restore_past_one_read_timeout() {
        let mut daemon = holding_daemon(Duration::from_secs(5));
        let _stalled: Vec<_> = (0..5)
            .map(|_| UnixStream::connect(&daemon.path).unwrap())
            .collect();
        daemon.run_until_restored(Duration::from_secs(3));
    }

    #[test]
    fn unauthorized_flood_neither_controls_fans_nor_delays_expiry() {
        let mut daemon = holding_daemon(Duration::from_millis(300));
        let started = Instant::now();
        // Make another uid the console user, so this process is unauthorized.
        let other = daemon.uid.map(|uid| uid ^ 1);
        daemon.supervisor.console = other;
        while daemon.supervisor.hardware.target.is_some() {
            assert!(started.elapsed() < Duration::from_secs(2));
            let _client = request(
                &daemon.path,
                &FanCommand::SetTarget {
                    fan_id: 0,
                    rpm: 5000,
                },
            );
            daemon.supervisor.step(&daemon.listener, other);
            assert_ne!(daemon.supervisor.hardware.target, Some(5000));
        }
        assert!(started.elapsed() >= Duration::from_millis(250));
    }

    #[test]
    fn console_user_change_restores_once_and_logout_accepts_nothing() {
        let mut daemon = holding_daemon(Duration::from_secs(60));
        daemon.supervisor.step(&daemon.listener, None);
        assert_eq!(daemon.supervisor.hardware.target, None);
        assert_eq!(daemon.supervisor.hardware.restores, 1);

        let _client = request(
            &daemon.path,
            &FanCommand::SetTarget {
                fan_id: 0,
                rpm: 5000,
            },
        );
        daemon.supervisor.step(&daemon.listener, None);
        assert_eq!(daemon.supervisor.hardware.target, None);
        assert_eq!(daemon.supervisor.hardware.restores, 1);
    }

    #[test]
    fn command_abandoned_by_its_client_ends_in_system_auto() {
        // What the app relies on when it stops waiting for a reply at sleep.
        let mut daemon = holding_daemon(Duration::from_secs(60));
        drop(request(
            &daemon.path,
            &FanCommand::SetTarget {
                fan_id: 0,
                rpm: 5000,
            },
        ));
        daemon.step();
        assert_eq!(daemon.supervisor.hardware.target, None);
        assert!(daemon.supervisor.lease.is_idle());
    }

    #[test]
    fn failed_restore_is_retried_until_confirmed() {
        let mut daemon = holding_daemon(Duration::from_millis(100));
        daemon.supervisor.hardware.failing_restores = 2;
        daemon.run_until_restored(Duration::from_secs(3));
        assert_eq!(daemon.supervisor.hardware.restores, 3);
        assert!(!daemon.supervisor.restore_failed);
    }

    #[test]
    fn idle_wait_still_answers_a_new_client_at_once() {
        let mut daemon = holding_daemon(Duration::from_millis(50));
        daemon.run_until_restored(Duration::from_secs(2));
        assert!(daemon.supervisor.lease.is_idle());
        let path = daemon.path.clone();
        let client = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            request(
                &path,
                &FanCommand::SetTarget {
                    fan_id: 0,
                    rpm: 4000,
                },
            )
        });
        let started = Instant::now();
        while daemon.supervisor.hardware.target.is_none() {
            daemon.step();
        }
        assert!(started.elapsed() < Duration::from_millis(500));
        client.join().unwrap();
    }
}
