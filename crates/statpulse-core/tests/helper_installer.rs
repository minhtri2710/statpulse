#![cfg(target_os = "macos")]

// Runs a copy of the helper installer with every privileged path and tool
// redirected into a temporary directory. The real system is never touched.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const LABEL: &str = "com.statpulse.fan-actuation";

struct Sandbox {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Sandbox {
    // `launchctl` is the body of the stub that stands in for launchctl.
    fn new(launchctl: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let assets = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/macos/fan-actuation")
            .canonicalize()
            .unwrap();
        let library = format!("{}/Library/", root.display());
        fs::create_dir_all(root.join("Library/PrivilegedHelperTools")).unwrap();
        fs::create_dir_all(root.join("Library/LaunchDaemons")).unwrap();

        let stub = root.join("launchctl");
        write_executable(
            &stub,
            &format!(
                "#!/bin/bash\necho \"$*\" >> {}/launchctl.log\n{launchctl}\n",
                root.display()
            ),
        );

        let script = fs::read_to_string(assets.join("install-fan-actuation.sh"))
            .unwrap()
            .replace("/Library/", &library)
            .replace("/private/tmp/", &format!("{}/", root.display()))
            .replace("/bin/launchctl", stub.to_str().unwrap())
            .replace("-o root -g wheel ", "")
            .replace("[ \"$(id -u)\" -eq 0 ]", "true");
        assert!(!script.contains(" /Library/") && !script.contains("\"/Library/"));
        assert!(!script.contains(" /bin/launchctl") && !script.contains("/private/tmp"));
        write_executable(&root.join("install.sh"), &script);

        let plist = fs::read_to_string(assets.join(format!("{LABEL}.plist")))
            .unwrap()
            .replace("/Library/", &library);
        fs::write(root.join(format!("{LABEL}.plist")), plist).unwrap();
        write_executable(&root.join("fan-actuation-daemon"), "new helper");
        Self { _tmp: tmp, root }
    }

    fn helper(&self) -> PathBuf {
        self.root.join("Library/PrivilegedHelperTools").join(LABEL)
    }

    fn plist(&self) -> PathBuf {
        self.root
            .join("Library/LaunchDaemons")
            .join(format!("{LABEL}.plist"))
    }

    fn with_previous_install(self) -> Self {
        fs::write(self.helper(), "old helper").unwrap();
        fs::write(self.plist(), "old plist").unwrap();
        self
    }

    fn run(&self) -> Output {
        Command::new("/bin/bash")
            .arg(self.root.join("install.sh"))
            .output()
            .unwrap()
    }

    fn assert_previous_install_is_running(&self) {
        assert_eq!(fs::read_to_string(self.helper()).unwrap(), "old helper");
        assert_eq!(fs::read_to_string(self.plist()).unwrap(), "old plist");
        let log = fs::read_to_string(self.root.join("launchctl.log")).unwrap();
        let bootout = log.rfind("bootout").unwrap();
        assert!(log.rfind("bootstrap").unwrap() > bootout, "{log}");
    }
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn installs_and_replaces_the_helper() {
    let sandbox = Sandbox::new("[ \"$1\" != print ]").with_previous_install();
    let output = sandbox.run();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read_to_string(sandbox.helper()).unwrap(), "new helper");
    assert!(fs::read_to_string(sandbox.plist()).unwrap().contains(LABEL));
}

#[test]
fn failed_start_restores_the_previous_helper() {
    let sandbox = Sandbox::new("case \"$1\" in print|bootstrap|kickstart) exit 1 ;; esac")
        .with_previous_install();
    assert!(!sandbox.run().status.success());
    sandbox.assert_previous_install_is_running();
}

#[test]
fn failed_first_install_leaves_nothing_behind() {
    let sandbox = Sandbox::new("case \"$1\" in print|bootstrap|kickstart) exit 1 ;; esac");
    assert!(!sandbox.run().status.success());
    assert!(!sandbox.helper().exists());
    assert!(!sandbox.plist().exists());
}

#[test]
fn interruption_before_the_swap_keeps_the_previous_helper() {
    // Terminated while waiting for launchd, before anything was backed up.
    let sandbox =
        Sandbox::new("if [ \"$1\" = print ]; then kill -TERM $PPID; fi").with_previous_install();
    assert!(!sandbox.run().status.success());
    sandbox.assert_previous_install_is_running();
}
