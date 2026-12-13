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
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_layout-switcher"));
        cmd.env_clear();
        let socket = config_dir.join("niri.sock");
        if socket.exists() {
            cmd.env("NIRI_SOCKET", socket);
        }
        let child = cmd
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

mod niri {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    fn setup(config: Option<&str>) -> (Daemon, UnixListener) {
        let mut listener = None;
        let daemon = Daemon::ready(|dir| {
            listener = Some(UnixListener::bind(dir.join("niri.sock")).unwrap());
            if let Some(text) = config {
                fs::write(dir.join("config.toml"), text).unwrap();
            }
        });
        let socket = listener.unwrap();
        socket.set_nonblocking(true).unwrap();
        (daemon, socket)
    }

    fn exchange(listener: &UnixListener, expected: &str, response: &str) {
        let mut connection = None;
        wait_for(expected, || {
            connection = listener.accept().ok();
            connection.is_some()
        });
        let (mut socket, _) = connection.unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut request = String::new();
        BufReader::new(&socket).read_line(&mut request).unwrap();
        assert_eq!(request.trim(), expected);
        writeln!(socket, "{response}").unwrap();
    }

    const QUERY: &str = r#""KeyboardLayouts""#;

    #[test]
    fn refreshes_layouts_keeps_indices_and_breaks_a_stale_cycle() {
        let (daemon, socket) = setup(None);
        daemon.signal("-USR1", "xyz");
        exchange(
            &socket,
            QUERY,
            r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","Unknown","Russian"],"current_idx":0}}}"#,
        );
        assert_eq!(daemon.read("typed"), "чня");
        exchange(
            &socket,
            r#"{"Action":{"SwitchLayout":{"layout":{"Index":2}}}}"#,
            r#"{"Ok":"Handled"}"#,
        );
        daemon.signal("-USR1", "xyz");
        exchange(
            &socket,
            QUERY,
            r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","German"],"current_idx":0}}}"#,
        );
        assert_eq!(daemon.read("typed"), "xzy");
        exchange(
            &socket,
            r#"{"Action":{"SwitchLayout":{"layout":{"Index":1}}}}"#,
            r#"{"Ok":"Handled"}"#,
        );
    }

    #[test]
    fn active_layout_only_breaks_ties_and_switch_can_be_disabled() {
        let (daemon, socket) = setup(Some(
            "primary='en'\nlayouts=['en','ru']\n[system]\nswitch_after_replace=false",
        ));
        let reply = r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","Russian","German"],"current_idx":2}}}"#;
        daemon.signal("-USR1", "xyz");
        exchange(&socket, QUERY, reply);
        assert_eq!(daemon.read("typed"), "xzy");
        daemon.signal("-USR1", "привет");
        exchange(&socket, QUERY, reply);
        assert_eq!(daemon.read("typed"), "ghbdtn");
    }

    #[test]
    fn old_default_and_explicit_sync_follow_the_compositor() {
        for cfg in [
            "primary='en'\nlayouts=['en','ru']",
            "primary='en'\nlayouts=['en','ru','de']\n[system]\nsync_layouts=true",
        ] {
            let (daemon, socket) = setup(Some(cfg));
            daemon.signal("-USR1", "xyz");
            exchange(
                &socket,
                QUERY,
                r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","German"],"current_idx":0}}}"#,
            );
            assert_eq!(daemon.read("typed"), "xzy");
            exchange(
                &socket,
                r#"{"Action":{"SwitchLayout":{"layout":{"Index":1}}}}"#,
                r#"{"Ok":"Handled"}"#,
            );
            daemon.signal("-USR1", "xzy");
            exchange(
                &socket,
                QUERY,
                r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","German"],"current_idx":0}}}"#,
            );
            assert_eq!(daemon.read("typed"), "xyz");
            assert_eq!(daemon.read("errors"), "");
        }
    }

    #[test]
    fn resolves_xkb_display_names_and_skips_compilation_when_sync_is_off() {
        for sync in [true, false] {
            let (daemon, socket) = setup(Some(&format!(
                "[system]\nsync_layouts={sync}\nswitch_after_replace=false"
            )));
            let path = daemon.dir.join("xkbcli");
            fs::write(
                &path,
                r#"#!/bin/sh
[ "$1 $2 $3" = "compile-keymap --layout fr" ] || exit 1
: > compiled
echo 'key <AD01> { [ a, A ] };'
"#,
            )
            .unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
            daemon.signal("-USR1", "qqq");
            exchange(
                &socket,
                QUERY,
                r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","French"],"current_idx":0}}}"#,
            );
            assert_eq!(daemon.read("typed"), if sync { "aaa" } else { "ййй" });
            assert_eq!(daemon.dir.join("compiled").exists(), sync);
        }
    }

    #[test]
    fn manual_mode_does_not_contact_niri() {
        let (daemon, socket) = setup(Some("[system]\nbackend='manual'"));
        daemon.signal("-USR1", "ghbdtn");
        assert_eq!(daemon.read("typed"), "привет");
        assert_eq!(
            socket.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn legacy_custom_order_and_explicit_sync_opt_out_are_preserved() {
        for system in ["", "\n[system]\nsync_layouts=false"] {
            let (daemon, socket) = setup(Some(&format!(
                "primary='en'\nlayouts=['en','de','ru']{system}"
            )));
            daemon.signal("-USR1", "xyz");
            exchange(
                &socket,
                QUERY,
                r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","Russian","German"],"current_idx":0}}}"#,
            );
            assert_eq!(daemon.read("typed"), "xzy");
            exchange(
                &socket,
                r#"{"Action":{"SwitchLayout":{"layout":{"Index":2}}}}"#,
                r#"{"Ok":"Handled"}"#,
            );
        }
    }

    #[test]
    fn custom_display_names_take_priority_over_xkb() {
        let mut listener = None;
        let daemon = Daemon::ready(|dir| {
            listener = Some(UnixListener::bind(dir.join("niri.sock")).unwrap());
            fs::create_dir(dir.join("layouts")).unwrap();
            fs::write(
                dir.join("layouts/test.toml"),
                include_str!("../layouts/de.toml").replace("de", "Example"),
            )
            .unwrap();
        });
        let socket = listener.unwrap();
        socket.set_nonblocking(true).unwrap();
        daemon.signal("-USR1", "xyz");
        exchange(
            &socket,
            QUERY,
            r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","Example"],"current_idx":0}}}"#,
        );
        assert_eq!(daemon.read("typed"), "xzy");
        exchange(
            &socket,
            r#"{"Action":{"SwitchLayout":{"layout":{"Index":1}}}}"#,
            r#"{"Ok":"Handled"}"#,
        );
    }

    #[test]
    fn failed_input_never_switches_and_broken_ipc_falls_back() {
        let (daemon, socket) = setup(None);
        fs::write(daemon.dir.join("fail"), "").unwrap();
        daemon.signal("-USR1", "xyz");
        exchange(
            &socket,
            QUERY,
            r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","German"],"current_idx":0}}}"#,
        );
        assert_eq!(daemon.read("failed"), "xzy");
        fs::remove_file(daemon.dir.join("fail")).unwrap();
        daemon.signal("-USR1", "ghbdtn");
        exchange(&socket, QUERY, r#"{"Err":"not available"}"#);
        assert_eq!(daemon.read("typed"), "привет");
    }
}

#[test]
fn xkb_layout_uses_physical_keys_and_shift() {
    let daemon = Daemon::ready(|dir| {
        fs::write(dir.join("config.toml"), "layouts=['en','fr']").unwrap();
        let path = dir.parent().unwrap().parent().unwrap().join("xkbcli");
        fs::write(
            &path,
            r#"#!/bin/sh
[ "$1 $2 $3" = "compile-keymap --layout fr" ] || exit 1
echo 'key <AD01> { [ a, A, ae, AE ] };'
echo 'key <AD02> { [ z, Z ] };'
echo 'key <AC01> { [ q, Q ] };'
echo 'key <AD11> { [ dead_circumflex, dead_diaeresis ] };'
"#,
        )
        .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    });
    daemon.signal("-USR1", "qwA[");
    assert_eq!(daemon.read("typed"), "azQ[");
}

#[test]
fn sway_and_hyprland_switch_the_selected_keyboard() {
    for (backend, cli, query, reply, switch, result) in [
        (
            "sway",
            "swaymsg",
            "-r -t get_inputs",
            r#"[{"type":"keyboard","identifier":"1:1:kbd","xkb_layout_names":["English (US)","German"],"xkb_active_layout_index":0}]"#,
            "-r input 1:1:kbd xkb_switch_layout 1",
            r#"[{"success":true}]"#,
        ),
        (
            "hyprland",
            "hyprctl",
            "-j devices",
            r#"{"keyboards":[{"name":"at-keyboard","main":true,"layout":"us,de","variant":"","active_keymap":"English (US)"}]}"#,
            "switchxkblayout at-keyboard 1",
            "ok",
        ),
    ] {
        let daemon = Daemon::ready(|dir| {
            fs::write(
                dir.join("config.toml"),
                format!("[system]\nbackend='{backend}'"),
            )
            .unwrap();
            let path = dir.parent().unwrap().parent().unwrap().join(cli);
            fs::write(
                &path,
                format!(
                    r#"#!/bin/sh
if [ "$*" = "{query}" ]; then
    echo '{reply}'
else
    printf '%s' "$*" > pending-switch
    /bin/mv pending-switch switched
    echo '{result}'
fi"#
                ),
            )
            .unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        });
        daemon.signal("-USR1", "xyz");
        assert_eq!(daemon.read("typed"), "xzy");
        assert_eq!(daemon.read("switched"), switch);
    }
}
