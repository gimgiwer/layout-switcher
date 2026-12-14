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
        let config_dir = dir.join("config/wayfix");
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
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_wayfix"));
        cmd.env_clear();
        if config_dir.join("empty-xkb").exists() {
            cmd.env("XKB_CONFIG_ROOT", config_dir.join("empty-xkb"));
        }
        if config_dir.join("runtime").exists() {
            cmd.env("XDG_RUNTIME_DIR", config_dir.join("runtime"));
        }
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
    let file = fs::read_to_string(daemon.dir.join("config/wayfix/config.toml")).unwrap();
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
            fs::read(daemon.dir.join("config/wayfix/config.toml")).unwrap(),
            config
        );
    }
}

#[test]
fn bad_layout_directory_reports_path_and_keeps_builtins() {
    let daemon = Daemon::ready(|dir| fs::write(dir.join("layouts"), "not a directory").unwrap());
    assert!(daemon.read("errors").contains("wayfix/layouts"));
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

    #[test]
    fn excluded_apps_skip_selection_and_terminal_overrides_control_paste() {
        let mut listener = None;
        let daemon = Daemon::ready(|dir| {
            fs::create_dir(dir.join("runtime")).unwrap();
            listener = Some(UnixListener::bind(dir.join("niri.sock")).unwrap());
            fs::write(dir.join("config.toml"),"[system]\nexclude_apps=['vault']\nterminal_apps=['custom']\nswitch_after_replace=false\n[tuning]\npaste=true\nclipboard_delay_ms=2").unwrap();
        });
        let socket = listener.unwrap();
        socket.set_nonblocking(true).unwrap();
        let window = r#""FocusedWindow""#;
        daemon.signal("-USR1", "ghbdtn");
        exchange(
            &socket,
            window,
            r#"{"Ok":{"FocusedWindow":{"id":4,"app_id":"Vault"}}}"#,
        );
        wait_for("exclusion", || {
            fs::read_to_string(daemon.dir.join("errors"))
                .unwrap()
                .contains("excluded")
        });
        assert!(!daemon.dir.join("typed").exists());
        assert!(!daemon.dir.join("copied").exists());
        let cmd = daemon.dir.join("wtype");
        fs::write(
            cmd,
            "#!/bin/sh\nprintf '%s' \"$*\" > pending-keys\n/bin/mv pending-keys keys\n",
        )
        .unwrap();
        fs::write(daemon.dir.join("clipboard"), "original").unwrap();
        for (setting, keys) in [
            ("ctrl-shift-v", "-M ctrl -M shift -k v -m shift -m ctrl"),
            ("ctrl-v", "-M ctrl -k v -m ctrl"),
        ] {
            fs::write(daemon.dir.join("config/wayfix/config.toml"),format!("[system]\nterminal_apps=['custom']\nterminal_paste='{setting}'\nswitch_after_replace=false\n[tuning]\npaste=true\nclipboard_delay_ms=2")).unwrap();
            let app = r#"{"Ok":{"FocusedWindow":{"id":8,"app_id":"Custom"}}}"#;
            daemon.signal("-USR1", "ghbdtn");
            exchange(&socket, window, app);
            exchange(
                &socket,
                QUERY,
                r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","Russian"],"current_idx":0}}}"#,
            );
            exchange(&socket, window, app);
            exchange(&socket, window, app);
            assert_eq!(daemon.read("keys"), keys);
            wait_for("restore", || {
                fs::read_to_string(daemon.dir.join("clipboard")).unwrap() == "original"
            });
        }
    }

    #[test]
    fn focus_change_cancels_input_and_terminal_paste_uses_shift() {
        let mut listener = None;
        let daemon = Daemon::ready(|dir| {
            fs::create_dir(dir.join("runtime")).unwrap();
            listener = Some(UnixListener::bind(dir.join("niri.sock")).unwrap());
            fs::write(
                dir.join("config.toml"),
                "[system]\nswitch_after_replace=false\n[tuning]\npaste=true\nclipboard_delay_ms=2",
            )
            .unwrap();
        });
        let socket = listener.unwrap();
        socket.set_nonblocking(true).unwrap();
        let window = r#""FocusedWindow""#;
        let foot = r#"{"Ok":{"FocusedWindow":{"id":5,"app_id":"foot"}}}"#;
        let other = r#"{"Ok":{"FocusedWindow":{"id":7,"app_id":"foot"}}}"#;
        let layouts =
            r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","Russian"],"current_idx":0}}}"#;
        let cmd = daemon.dir.join("wtype");
        fs::write(
            &cmd,
            "#!/bin/sh\nprintf '%s' \"$*\" > keys\n/bin/cat clipboard > inserted\n",
        )
        .unwrap();
        fs::write(daemon.dir.join("clipboard"), "original").unwrap();
        for response in [other, foot] {
            daemon.signal("-USR1", "ghbdtn");
            exchange(&socket, window, foot);
            exchange(&socket, QUERY, layouts);
            exchange(&socket, window, foot);
            exchange(&socket, window, response);
            wait_for("clipboard restoration", || {
                fs::read_to_string(daemon.dir.join("clipboard")).unwrap() == "original"
            });
            if response == other {
                assert!(!daemon.dir.join("keys").exists());
                wait_for("focus change diagnostic", || {
                    fs::read_to_string(daemon.dir.join("errors"))
                        .unwrap()
                        .contains("focus changed")
                });
                assert!(daemon.read("errors").contains("focus changed"));
            } else {
                assert_eq!(
                    daemon.read("keys"),
                    "-M ctrl -M shift -k v -m shift -m ctrl"
                );
                assert_eq!(daemon.read("inserted"), "привет");
            }
        }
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
    fn resolves_xkb_display_names_without_a_helper() {
        for sync in [true, false] {
            let (daemon, socket) = setup(Some(&format!(
                "[system]\nsync_layouts={sync}\nswitch_after_replace=false"
            )));
            let helper = daemon.dir.join("xkbcli");
            fs::write(&helper, "#!/bin/sh\n: > helper-called\nexit 1\n").unwrap();
            fs::set_permissions(helper, fs::Permissions::from_mode(0o700)).unwrap();
            daemon.signal("-USR1", "qqq");
            exchange(
                &socket,
                QUERY,
                r#"{"Ok":{"KeyboardLayouts":{"names":["English (US)","French"],"current_idx":0}}}"#,
            );
            assert_eq!(daemon.read("typed"), if sync { "aaa" } else { "ййй" });
            assert!(!daemon.dir.join("helper-called").exists());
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

#[test]
fn xkb_preserves_altgr_and_shift_altgr_across_layouts() {
    let daemon = Daemon::with_config(Some("primary='fr'\nlayouts=['fr','de']"));
    daemon.signal("-USR1", "aaaæÆ");
    assert_eq!(daemon.read("typed"), "qqq@Ω");
}

#[test]
fn xkb_variant_uses_the_requested_keymap() {
    let daemon = Daemon::with_config(Some("layouts=['en','ru(phonetic)']"));
    daemon.signal("-USR1", "qwerty");
    assert_eq!(daemon.read("typed"), "яверты");
}

#[test]
fn missing_system_tables_still_allow_english_and_russian() {
    let daemon = Daemon::ready(|dir| fs::create_dir(dir.join("empty-xkb")).unwrap());
    daemon.signal("-USR1", "ghbdtn");
    assert_eq!(daemon.read("typed"), "привет");
}

#[test]
fn custom_table_beats_system_and_unmapped_levels_survive() {
    let daemon = Daemon::ready(|dir| {
        fs::write(dir.join("config.toml"), "primary='fr'\nlayouts=['fr','de']").unwrap();
        fs::create_dir(dir.join("layouts")).unwrap();
        fs::write(
            dir.join("layouts/de.toml"),
            include_str!("../layouts/ru.toml").replace("ru", "de"),
        )
        .unwrap();
    });
    daemon.signal("-USR1", "aaaæÆ");
    assert_eq!(daemon.read("typed"), "йййæÆ");
}

#[test]
fn reload_keeps_last_valid_config_and_resets_cycle() {
    let daemon = Daemon::start();
    let path = daemon.dir.join("config/wayfix/config.toml");
    daemon.signal("-USR1", "xyz");
    assert_eq!(daemon.read("typed"), "чня");
    fs::write(&path, "layouts=['en','de']").unwrap();
    daemon.signal("-USR1", "xyz");
    assert_eq!(daemon.read("typed"), "xzy");
    fs::write(&path, "layouts=[").unwrap();
    daemon.signal("-HUP", "abc");
    wait_for("reload error", || {
        fs::read_to_string(daemon.dir.join("errors"))
            .unwrap()
            .contains("reload")
    });
    daemon.signal("-USR1", "yzz");
    assert_eq!(daemon.read("typed"), "zyy");
    fs::write(path, "layouts=['en','ru']").unwrap();
    daemon.signal("-USR1", "ghbdtn");
    assert_eq!(daemon.read("typed"), "привет");
}

#[test]
fn cli_without_a_session() {
    let run = |arg| {
        Command::new(env!("CARGO_BIN_EXE_wayfix"))
            .env_clear()
            .arg(arg)
            .output()
            .unwrap()
    };
    let version = run("--version");
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim(),
        concat!("wayfix ", env!("CARGO_PKG_VERSION"))
    );
    let doctor = run("--doctor");
    assert!(!doctor.status.success());
    assert!(String::from_utf8(doctor.stdout)
        .unwrap()
        .contains("WAYLAND_DISPLAY"));
    assert_eq!(run("--typo").status.code(), Some(2));
}

#[test]
fn plasma_preserves_indices_and_gnome_only_reads_xkb_sources() {
    for (backend, cmd, body) in [
        (
            "kde",
            "busctl",
            r#"case "$*" in
"--user --json=short call org.kde.keyboard /Layouts org.kde.KeyboardLayouts getLayoutsList") echo '{"type":"a(sss)","data":[[["us","","English (US)"],["unknown","","Unknown"],["de","","German"]]]}' ;;
*getLayout) echo '{"type":"u","data":[0]}' ;;
*"setLayout u 2") echo '{"type":"b","data":[true]}'; : > switched ;;
*) exit 1 ;;
esac"#,
        ),
        (
            "gnome",
            "gsettings",
            r#"[ "$*" = "get org.gnome.desktop.input-sources sources" ] || exit 1
echo "[('xkb', 'us'), ('ibus', 'ru'), ('xkb', 'de'), ('xkb', 'us+dvorak')]" "#,
        ),
    ] {
        let daemon = Daemon::ready(|dir| {
            fs::write(
                dir.join("config.toml"),
                format!("[system]\nbackend='{backend}'"),
            )
            .unwrap();
            let path = dir.join("../..").join(cmd);
            fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        });
        daemon.signal("-USR1", "xyz");
        assert_eq!(daemon.read("typed"), "xzy");
        if backend == "kde" {
            daemon.read("switched");
        } else {
            daemon.signal("-USR1", "xyz");
            assert_eq!(daemon.read("typed"), "qf;");
        }
    }
}

#[test]
fn doctor_detects_desktop_without_creating_configuration() {
    for (desktop, backend) in [("ubuntu:GNOME", "gnome"), ("KDE", "kde")] {
        let home =
            std::env::temp_dir().join(format!("layout-doctor-{}-{backend}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_wayfix"))
            .env_clear()
            .env("XDG_CONFIG_HOME", &home)
            .env("XDG_CURRENT_DESKTOP", desktop)
            .env("PATH", &home)
            .arg("--doctor")
            .output()
            .unwrap();
        assert!(!output.status.success());
        let report = String::from_utf8(output.stdout).unwrap();
        assert!(report.contains(&format!("Backend {backend}")), "{report}");
        assert!(report.contains("IPC error"));
        assert!(!home.join("wayfix").exists());
        fs::remove_dir(home).unwrap();
    }
}

#[test]
fn detect_words_typed_with_dead_keys() {
    let daemon = Daemon::with_config(Some("layouts=['en','de']"));
    daemon.signal("-USR1", "ééé");
    assert_eq!(daemon.read("typed"), "=e=e=e");
}

fn command_in(daemon: &Daemon) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_wayfix"));
    cmd.env_clear()
        .current_dir(&daemon.dir)
        .env("PATH", &daemon.dir)
        .env("XDG_CONFIG_HOME", daemon.dir.join("config"));
    cmd
}

#[test]
fn offline_cli_preserves_unicode_and_honours_limits() {
    use std::io::Write;
    let daemon = Daemon::start();
    let convert = |text: &str| {
        let mut child = command_in(&daemon)
            .args(["--convert", "en", "ru"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let output = convert("ghbdtn🦀\r\n");
    assert!(output.status.success());
    assert_eq!(output.stdout, "привет🦀\r\n".as_bytes());
    let long = convert("ghbdtn🦀\r\n!");
    assert!(!long.status.success());
    assert!(long.stdout.is_empty());
    let list = command_in(&daemon).arg("--list-layouts").output().unwrap();
    assert!(list.status.success());
    let lines = String::from_utf8(list.stdout).unwrap();
    for id in ["en", "ru", "fr", "us(dvorak)"] {
        assert!(lines.lines().any(|l| l == id), "{id}");
    }
    let check = || command_in(&daemon).arg("--check-config").output().unwrap();
    assert!(check().status.success());
    for bad in [
        "layouts=['en','ru','no-such-layout']",
        "[system]\nterminal_paste='invalid'",
        "[tuning]\npatse=true",
    ] {
        fs::write(daemon.dir.join("config/wayfix/config.toml"), bad).unwrap();
        assert!(!check().status.success(), "{bad}");
    }
}

#[test]
fn once_writes_once_and_returns_failure_for_empty_selection() {
    let daemon = Daemon::start();
    let once = |text: &str| {
        fs::write(daemon.dir.join("selection"), text).unwrap();
        command_in(&daemon)
            .env("WAYLAND_DISPLAY", "test")
            .arg("--once")
            .output()
            .unwrap()
    };
    assert!(once("ghbdtn").status.success());
    assert_eq!(daemon.read("typed"), "привет");
    assert!(!once("").status.success());
    assert!(!daemon.dir.join("typed").exists());
}

#[test]
fn second_daemon_refuses_same_display_and_releases_lock_on_exit() {
    let mut daemon = Daemon::start();
    let launch = || {
        command_in(&daemon)
            .env("WAYLAND_DISPLAY", "test")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let mut second = launch();
    wait_for("duplicate exit", || second.try_wait().unwrap().is_some());
    let result = second.wait_with_output().unwrap();
    assert!(!result.status.success());
    assert_eq!(result.status.code(), Some(73));
    assert!(String::from_utf8_lossy(&result.stderr).contains("already running"));
    daemon.child.kill().unwrap();
    daemon.child.wait().unwrap();
    let replacement = command_in(&daemon)
        .env("WAYLAND_DISPLAY", "test")
        .spawn()
        .unwrap();
    let status = format!("/proc/{}/status", replacement.id());
    wait_for("replacement signal handler", || {
        fs::read_to_string(&status)
            .unwrap()
            .lines()
            .find_map(|s| s.strip_prefix("SigCgt:"))
            .and_then(|s| u64::from_str_radix(s.trim(), 16).ok())
            .is_some_and(|mask| mask & 512 != 0)
    });
    daemon.child = replacement;
    daemon.signal("-USR1", "xyz");
    assert_eq!(daemon.read("typed"), "чня");
}

#[test]
fn megabyte_mixed_selection_is_bounded_without_losing_bytes() {
    let daemon = Daemon::with_config(None);
    let raw = "ghbdtn Привет 中文 🧑‍💻 e\u{301}\n";
    let expected = "привет Привет 中文 🧑‍💻 у\u{301}\n";
    let input = format!("{raw}{}", "a".repeat(1048576 - raw.len()));
    daemon.signal("-USR1", &input);
    assert_eq!(
        daemon.read("typed"),
        format!("{expected}{}", "ф".repeat(1048576 - raw.len()))
    );
}

#[test]
fn legacy_configs_are_used_without_rewriting() {
    for raw in [
        include_str!("fixtures/1.0.toml"),
        include_str!("fixtures/1.1.toml"),
    ] {
        let daemon = Daemon::with_config(Some(raw));
        assert!(command_in(&daemon)
            .arg("--check-config")
            .output()
            .unwrap()
            .status
            .success());
        daemon.signal("-USR1", "ghbdtn");
        assert_eq!(daemon.read("typed"), "привет");
        assert_eq!(
            fs::read_to_string(daemon.dir.join("config/wayfix/config.toml")).unwrap(),
            raw
        );
    }
}

#[test]
fn focus_exclusions_need_a_known_app_and_allow_unlisted_windows() {
    for (backend, tool, query, reply) in [
        (
            "sway",
            "swaymsg",
            "-r -t get_tree",
            r#"{"nodes":[{"id":1,"focused":false,"app_id":"safe"}],"floating_nodes":[{"id":2,"focused":true,"app_id":"APP"}]}"#,
        ),
        (
            "hyprland",
            "hyprctl",
            "-j activewindow",
            r#"{"address":"0x33","class":"APP"}"#,
        ),
    ] {
        let daemon = Daemon::start();
        let cmd = daemon.dir.join(tool);
        fs::write(
            &cmd,
            format!("#!/bin/sh\n[ \"$*\" = '{query}' ] || exit 1\n/bin/cat window\n"),
        )
        .unwrap();
        fs::set_permissions(cmd, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(daemon.dir.join("selection"), "ghbdtn").unwrap();
        fs::write(
            daemon.dir.join("config/wayfix/config.toml"),
            format!("[system]\nbackend='{backend}'\nexclude_apps=['secret']"),
        )
        .unwrap();
        for (app, runtime, allowed) in [
            ("secret", true, false),
            ("", true, false),
            ("editor", false, false),
            ("editor", true, true),
        ] {
            fs::write(daemon.dir.join("window"), reply.replace("APP", app)).unwrap();
            let mut cmd = command_in(&daemon);
            if runtime {
                cmd.env("XDG_RUNTIME_DIR", &daemon.dir);
            }
            let output = cmd
                .env("WAYLAND_DISPLAY", "test")
                .arg("--once")
                .output()
                .unwrap();
            assert_eq!(
                output.status.success(),
                allowed,
                "{backend} {app} {:?}",
                output.stderr
            );
            if allowed {
                assert_eq!(daemon.read("typed"), "привет");
            } else {
                assert!(!daemon.dir.join("typed").exists());
            }
        }
    }
}

#[test]
fn help_describes_offline_commands() {
    let out = Command::new(env!("CARGO_BIN_EXE_wayfix"))
        .env_clear()
        .arg("--help")
        .output()
        .unwrap();
    assert!(out.status.success());
    let help = String::from_utf8(out.stdout).unwrap();
    for option in [
        "--convert FROM TO",
        "--once",
        "--check-config",
        "--list-layouts",
    ] {
        assert!(help.contains(option));
    }
}

#[test]
fn word_and_undo_refuse_terminal_input() {
    let daemon = Daemon::ready(|dir| {
        fs::create_dir(dir.join("runtime")).unwrap();
        fs::write(dir.join("config.toml"), "[system]\nbackend='sway'").unwrap();
    });
    let tool = daemon.dir.join("swaymsg");
    fs::write(
        &tool,
        "#!/bin/sh\necho '{\"focused\":true,\"id\":2,\"app_id\":\"foot\"}'\n",
    )
    .unwrap();
    fs::set_permissions(tool, fs::Permissions::from_mode(0o700)).unwrap();
    let runtime = daemon.dir.join("config/wayfix/runtime");
    wait_for("daemon socket", || {
        fs::read_dir(&runtime)
            .unwrap()
            .flatten()
            .any(|entry| entry.path().extension().is_some_and(|ext| ext == "sock"))
    });
    for command in ["--word", "--undo"] {
        let output = Command::new(env!("CARGO_BIN_EXE_wayfix"))
            .env_clear()
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("WAYLAND_DISPLAY", "test")
            .arg(command)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8(output.stderr)
            .unwrap()
            .contains("no replacement made"));
    }
    let errors = daemon.read("errors");
    assert!(errors.contains("non-terminal window"));
    assert!(errors.contains("no correction"));
    assert!(!daemon.dir.join("typed").exists());
}

#[test]
fn daemon_commands_share_the_signal_path_and_notifications_are_opt_in() {
    let daemon = Daemon::ready(|dir| fs::create_dir(dir.join("runtime")).unwrap());
    let config = daemon.dir.join("config/wayfix");
    let tool = daemon.dir.join("notify-send");
    fs::write(&tool, "#!/bin/sh\nprintf '%s' \"$*\" > notice\n").unwrap();
    fs::set_permissions(tool, fs::Permissions::from_mode(0o700)).unwrap();
    let run = |action: &str| {
        Command::new(env!("CARGO_BIN_EXE_wayfix"))
            .env_clear()
            .env("XDG_RUNTIME_DIR", config.join("runtime"))
            .env("WAYLAND_DISPLAY", "test")
            .arg(action)
            .output()
            .unwrap()
    };
    let status = run("--status");
    assert!(status.status.success());
    let report = String::from_utf8(status.stdout).unwrap();
    assert!(report.contains(&format!("PID {}", daemon.child.id())));
    assert!(report.contains("Backend: manual"));
    assert!(report.contains("Undo: no"));
    fs::write(daemon.dir.join("selection"), "ghbdtn\n\nrjn").unwrap();
    assert!(run("--selection").status.success());
    assert_eq!(daemon.read("typed"), "привет\n\nкот");
    assert!(run("--collapse").status.success());
    assert_eq!(daemon.read("typed"), "привет\nкот");
    assert!(!run("--line").status.success());
    assert!(!daemon.dir.join("notice").exists());
    fs::write(config.join("config.toml"), "[system]\nnotify_errors=true").unwrap();
    assert!(!run("--undo").status.success());
    let notice = daemon.read("notice");
    assert!(notice.contains("Cannot undo"));
    assert!(!notice.contains("ghbdtn"));
    assert!(!notice.contains("привет"));
}

#[test]
fn wayfix_prefers_new_settings_and_falls_back_to_layout_switcher() {
    let daemon = Daemon::start();
    let root = daemon.dir.join("migration");
    let old = root.join("layout-switcher");
    let new = root.join("wayfix");
    fs::create_dir_all(&old).unwrap();
    let check = || {
        command_in(&daemon)
            .env("XDG_CONFIG_HOME", &root)
            .arg("--check-config")
            .output()
            .unwrap()
    };
    fs::write(old.join("config.toml"), "invalid = [").unwrap();
    let result = check();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("layout-switcher/config.toml"));
    assert!(!new.exists());
    fs::create_dir(&new).unwrap();
    fs::write(new.join("config.toml"), include_str!("fixtures/1.1.toml")).unwrap();
    assert!(check().status.success());
    assert_eq!(
        fs::read_to_string(old.join("config.toml")).unwrap(),
        "invalid = ["
    );
}
