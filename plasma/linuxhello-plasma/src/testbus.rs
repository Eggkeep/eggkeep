//! A private message bus for the tests of this crate. Needs the `dbus-daemon` binary.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

/// A bus that knows no installed services. The default session configuration would start this
/// computer's own programs for a test, such as the desktop portal, which then opens a browser.
const CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

/// A private bus daemon that is stopped when the value is dropped.
pub(crate) struct Daemon {
    /// The `dbus-daemon` process.
    child: Child,
    /// Its address.
    pub(crate) address: String,
    /// Its configuration, which the daemon reads when it starts.
    _config: tempfile::NamedTempFile,
}

impl Daemon {
    /// Starts a bus on which only the test's own programs are.
    pub(crate) fn start() -> Self {
        let config = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(config.path(), CONFIG).unwrap();
        let mut child = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.path().display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon must be installed to run this test");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        Self {
            child,
            address: line.trim().to_string(),
            _config: config,
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
