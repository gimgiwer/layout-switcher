#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Daemon {
    dir: PathBuf,
    child: Child,
}

fn wait_for(description: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "waiting for {description}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Daemon {
    fn start() -> Self {
        Self::with_config(Some(
            r#"primary = "en"
layouts = ["en", "ru", "de"]
[tuning]
max_selection_bytes = 12
clipboard_delay_ms = 1
"#,
        ))
    }

    fn spawn(setup: impl FnOnce(&Path)) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "switch-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        let config_dir = dir.join("config/layout-switcher");
        fs::create_dir_all(&config_dir).unwrap();
        setup(&config_dir);
        for (name, body) in [
            (
                "wl-paste",
                r#"
case "$1" in
    -p|--primary)
        if [ -f oversized ]; then
            : > started
            printf ghbdtnghbdtnX
            /usr/bin/head -c 2097152 /dev/zero && : > drained
        elif [ -f hang ]; then
            : > started
            exec /bin/sleep 6
        else
            /bin/cat selection
        fi ;;
    --list-types|-l)
        if [ -f single ] && [ ! -f copied ]; then
            echo text/plain
        elif [ -f clipboard ]; then
            printf 'text/plain\ntext/plain;charset=utf-8\nTEXT\nSTRING\nUTF8_STRING\n'
            if [ -f rich ]; then echo text/html; fi
        else
            echo image/png
        fi ;;
    *)
        if [ -f clipboard ]; then /bin/cat clipboard; else printf '\211PNG'; fi ;;
esac"#,
            ),
            (
                "wl-copy",
                r#"
[ -f clipboard ] || { : > overwritten; exit 1; }
: > copied
/bin/cat > clipboard"#,
            ),
            (
                "wtype",
                r#"
if [ "$*" = "-M ctrl -k v -m ctrl" ]; then
    /bin/cat clipboard > pending
    if [ -f change ]; then printf new > clipboard; fi
    exec /bin/mv pending pasted
fi
[ "$1" = - ] || exit 1
/bin/cat > pending
if [ -f fail ]; then
    /bin/mv pending failed
    exit 1
fi
if [ -f typed ]; then : > duplicate; fi
/bin/mv pending typed"#,
            ),
        ] {
            let path = dir.join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let child = Command::new(env!("CARGO_BIN_EXE_layout-switcher"))
            .env_clear()
            .current_dir(&dir)
            .env("PATH", &dir)
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .stderr(Stdio::from(fs::File::create(dir.join("errors")).unwrap()))
            .env("WAYLAND_DISPLAY", "test")
            .spawn()
            .unwrap();
        Self { dir, child }
    }

    fn with_config(config: Option<&str>) -> Self {
        Self::ready(|dir| {
            if let Some(config) = config {
                fs::write(dir.join("config.toml"), config).unwrap();
            }
        })
    }

    fn ready(setup: impl FnOnce(&Path)) -> Self {
        let daemon = Self::spawn(setup);
        let status = format!("/proc/{}/status", daemon.child.id());
        let mask =
            (1 << (signal_hook::consts::SIGUSR1 - 1)) | (1 << (signal_hook::consts::SIGUSR2 - 1));
        wait_for("signal handlers", || {
            fs::read_to_string(&status)
                .unwrap()
                .lines()
                .find_map(|line| line.strip_prefix("SigCgt:"))
                .and_then(|s| u64::from_str_radix(s.trim(), 16).ok())
                .is_some_and(|caught| caught & mask == mask)
        });
        daemon
    }

    fn signal(&self, signal: &str, selection: &str) {
        fs::write(self.dir.join("selection"), selection).unwrap();
        assert!(Command::new("/bin/kill")
            .args([signal, &self.child.id().to_string()])
            .status()
            .unwrap()
            .success());
    }

    fn read(&self, name: &str) -> String {
        let path = self.dir.join(name);
        wait_for(name, || path.exists());
        let text = fs::read_to_string(&path).unwrap();
        fs::remove_file(path).unwrap();
        text
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        self.child.wait().unwrap();
        fs::remove_dir_all(&self.dir).unwrap();
    }
}

#[test]
fn retry_after_failure_then_cycle_from_original() {
    let daemon = Daemon::start();
    let fail = daemon.dir.join("fail");
    fs::write(&fail, "").unwrap();
    daemon.signal("-USR1", "xyz");
    assert_eq!(daemon.read("failed"), "чня");
    fs::remove_file(fail).unwrap();
    daemon.signal("-USR1", "xyz");
    assert_eq!(daemon.read("typed"), "чня");
    daemon.signal("-USR1", "чня");
    assert_eq!(daemon.read("typed"), "xzy");
    daemon.signal("-USR1", "xzy");
    assert_eq!(daemon.read("typed"), "xyz");
}

#[test]
fn first_launch_creates_a_working_default_pair() {
    let daemon = Daemon::with_config(None);
    assert_eq!(daemon.read("errors"), "");
    let file = fs::read_to_string(daemon.dir.join("config/layout-switcher/config.toml")).unwrap();
    let config: toml::Value = toml::from_str(&file).unwrap();
    assert_eq!(config["primary"].as_str(), Some("en"));
    assert_eq!(config["layouts"].as_array().unwrap().len(), 2);
    daemon.signal("-USR1", "ghbdtn");
    assert_eq!(daemon.read("typed"), "привет");
    daemon.signal("-USR1", "привет");
    assert_eq!(daemon.read("typed"), "ghbdtn");
}

#[test]
fn custom_layout_after_missing_target_is_used() {
    let daemon = Daemon::ready(|dir| {
        fs::write(
            dir.join("config.toml"),
            "primary='en'\nlayouts=['en','missing','custom']",
        )
        .unwrap();
        fs::create_dir(dir.join("layouts")).unwrap();
        fs::write(
            dir.join("layouts/custom.toml"),
            include_str!("../layouts/de.toml").replace("de", "custom"),
        )
        .unwrap();
    });
    daemon.signal("-USR1", "xyz");
    assert_eq!(daemon.read("typed"), "xzy");
}

#[test]
fn failed_typing_preserves_binary_clipboard() {
    let daemon = Daemon::start();
    let fail = daemon.dir.join("fail");
    fs::write(&fail, "").unwrap();
    daemon.signal("-USR1", "ghbdtn");
    assert_eq!(daemon.read("failed"), "привет");
    fs::remove_file(fail).unwrap();
    // A second completed signal means the fallback has finished.
    daemon.signal("-USR2", "ghb\n\ndtn");
    assert_eq!(daemon.read("typed"), "при\nвет");
    assert!(!daemon.dir.join("overwritten").exists());
}

#[test]
fn formatted_text_is_not_replaced_with_plain_text() {
    let daemon = Daemon::start();
    for file in ["fail", "rich", "clipboard"] {
        fs::write(daemon.dir.join(file), "old").unwrap();
    }
    daemon.signal("-USR1", "xyz");
    assert_eq!(daemon.read("failed"), "чня");
    fs::remove_file(daemon.dir.join("fail")).unwrap();
    daemon.signal("-USR1", "ghbdtn");
    assert_eq!(daemon.read("typed"), "привет");
    assert!(!daemon.dir.join("pasted").exists());
    assert!(!daemon.dir.join("copied").exists());
    assert_eq!(daemon.read("clipboard"), "old");
}

fn paste_after_direct_failure(change: bool) -> String {
    let daemon = Daemon::start();
    let fail = daemon.dir.join("fail");
    fs::write(&fail, "").unwrap();
    fs::write(daemon.dir.join("clipboard"), "old\n").unwrap();
    if !change {
        fs::write(daemon.dir.join("single"), "").unwrap();
    }
    if change {
        fs::write(daemon.dir.join("change"), "").unwrap();
    }
    daemon.signal("-USR1", "xyz");
    assert_eq!(daemon.read("pasted"), "чня");
    fs::remove_file(fail).unwrap();
    daemon.signal("-USR1", "чня");
    assert_eq!(daemon.read("typed"), "xzy");
    daemon.read("clipboard")
}

#[test]
fn successful_paste_restores_plain_text_and_advances_cycle() {
    assert_eq!(paste_after_direct_failure(false), "old\n");
}

#[test]
fn paste_preserves_a_new_copy_made_during_the_shortcut() {
    assert_eq!(paste_after_direct_failure(true), "new");
}

fn interrupted_read(mode: &str) {
    let daemon = Daemon::start();
    let flag = daemon.dir.join(mode);
    fs::write(&flag, "").unwrap();
    daemon.signal("-USR1", "");
    daemon.read("started");
    fs::remove_file(flag).unwrap();
    daemon.signal("-USR1", "привет");
    assert_eq!(daemon.read("typed"), "ghbdtn");
    assert!(!daemon.dir.join("drained").exists());
    assert!(!daemon.dir.join("duplicate").exists());
}

#[test]
fn oversized_selection_stops_producer_and_accepts_exact_limit_next() {
    interrupted_read("oversized");
}

#[test]
fn stalled_selection_does_not_block_next_signal() {
    interrupted_read("hang");
}

#[test]
fn invalid_configuration_stops_startup_and_preserves_the_file() {
    for (config, reason) in [
        (b"\xff".as_slice(), "config.toml"),
        (b"primary =", "config.toml"),
        (b"primary='zz'\nlayouts=['en','ru']", "primary"),
        (b"primary='en'\nlayouts=['en','en']", "distinct"),
    ] {
        let mut daemon = Daemon::spawn(|dir| fs::write(dir.join("config.toml"), config).unwrap());
        wait_for("startup error", || {
            daemon.child.try_wait().unwrap().is_some()
        });
        assert!(!daemon.child.wait().unwrap().success());
        let errors = daemon.read("errors");
        assert!(errors.contains(reason), "{errors}");
        assert_eq!(
            fs::read(daemon.dir.join("config/layout-switcher/config.toml")).unwrap(),
            config
        );
    }
}

#[test]
fn bad_layout_directory_reports_path_and_keeps_builtins() {
    let daemon = Daemon::ready(|dir| fs::write(dir.join("layouts"), "not a directory").unwrap());
    assert!(daemon.read("errors").contains("layout-switcher/layouts"));
    daemon.signal("-USR1", "ghbdtn");
    assert_eq!(daemon.read("typed"), "привет");
}

#[test]
fn missing_wtype_never_touches_the_clipboard() {
    let daemon = Daemon::start();
    fs::rename(daemon.dir.join("wtype"), daemon.dir.join("disabled")).unwrap();
    fs::write(daemon.dir.join("clipboard"), "old").unwrap();
    daemon.signal("-USR1", "ghbdtn");
    wait_for("typing error", || {
        fs::read_to_string(daemon.dir.join("errors"))
            .unwrap()
            .contains("could not type translation")
    });
    assert!(!daemon.dir.join("copied").exists());
    assert_eq!(daemon.read("clipboard"), "old");
}
