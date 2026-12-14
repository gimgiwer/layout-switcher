"""Exercise the built daemon against an isolated Cage and a nested compositor."""

import argparse
import base64
import json
import os
import signal
import subprocess as sp
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

SCRIPT = Path(__file__).resolve()


@contextmanager
def running(args, env):
    process = sp.Popen(args, env=env)
    try:
        yield process
    finally:
        process.terminate()
        try:
            process.wait(timeout=3)
        except sp.TimeoutExpired:
            process.kill()
            process.wait()


def wait_for(test, timeout=5):
    deadline = time.monotonic() + timeout
    while not test():
        if time.monotonic() >= deadline:
            raise TimeoutError("compositor or daemon did not become ready")
        time.sleep(0.01)


def session(binary, backend, count):
    with tempfile.TemporaryDirectory(prefix="ls-") as tmp:
        root = Path(tmp)
        env = {
            "HOME": tmp,
            "XDG_CONFIG_HOME": tmp,
            "XDG_RUNTIME_DIR": tmp,
            "PATH": os.environ["PATH"],
            "WLR_BACKENDS": "headless",
            "WLR_RENDERER": "pixman",
            "WLR_LIBINPUT_NO_DEVICES": "1",
            "GDK_BACKEND": "wayland",
            "GSK_RENDERER": "cairo",
            "GTK_A11Y": "none",
            "LANG": "C.UTF-8",
        }
        (root / "sway.conf").write_text(
            "input type:keyboard xkb_layout us,ru,de\nseat seat0 fallback true\n"
        )
        (root / "niri.kdl").write_text(
            'input {\n keyboard {\n xkb {\n layout "us,ru,de"\n }\n }\n}\nanimations { off; }\n'
        )
        sp.run(
            [
                "dbus-run-session",
                "--",
                "cage",
                "--",
                sys.executable,
                SCRIPT,
                "--nested",
                backend,
                binary,
                str(count),
            ],
            env=env,
            check=True,
        )
        if not (root / "passed").exists():
            raise RuntimeError(f"{backend} did not complete both sessions")


def xwayland(client, pid):
    display = 100 + os.getpid() % 60000
    env = dict(client, DISPLAY=f":{display}")
    with running(["xwayland-satellite", env["DISPLAY"]], client) as bridge:
        wait_for(lambda: Path(f"/tmp/.X11-unix/X{display}").is_socket())
        if bridge.poll() is not None:
            raise RuntimeError("XWayland bridge exited")
        png = base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
        )
        for saved in (png, "saved", None):
            if isinstance(saved, bytes):
                sp.run(
                    ["wl-copy", "--type", "image/png"],
                    input=png,
                    env=env,
                    check=True,
                    timeout=3,
                )
            else:
                sp.run(["wl-copy", saved or "--clear"], env=env, check=True, timeout=3)
            sp.run(
                [
                    "electron",
                    "--disable-gpu",
                    "--ozone-platform=x11",
                    SCRIPT.parent / "fixtures/xwayland.cjs",
                    str(pid),
                ],
                env=env,
                check=True,
                timeout=10,
            )
            if isinstance(saved, bytes):
                restored = sp.check_output(
                    ["wl-paste", "--no-newline", "--type", "image/png"],
                    env=env,
                    timeout=3,
                )
                if restored != png:
                    raise AssertionError("clipboard image changed")
                continue
            result = sp.run(
                ["wl-paste", "-n"], env=env, check=False, capture_output=True, timeout=3
            )
            if saved is None:
                if result.returncode == 0 or result.stdout:
                    raise AssertionError("clipboard should be empty")
            elif result.returncode or result.stdout != saved.encode():
                raise AssertionError("clipboard was not restored")


def nested(backend, binary, count):
    root = Path.home()
    parent = os.environ.copy()
    control = "SWAYSOCK" if backend == "sway" else "NIRI_SOCKET"
    client = dict(parent, WAYLAND_DISPLAY="wayland-1", **{control: str(root / "ipc")})
    daemon_env = dict(client, PATH=str(root / "tools"))
    (root / "tools").mkdir()
    if backend == "sway":
        import shutil

        swaymsg = shutil.which("swaymsg")
        if swaymsg is None:
            raise FileNotFoundError("swaymsg is required for the Sway test")
        (root / "tools/swaymsg").symlink_to(swaymsg)
    command = (
        ["sway", "-c", root / "sway.conf"]
        if backend == "sway"
        else ["niri", "-c", root / "niri.kdl"]
    )
    with (
        running(["wtype", "-k", "Shift_L", "-s", "600000"], parent),
        running([binary], daemon_env) as daemon,
    ):
        time.sleep(0.25)
        for size in (count,) if backend == "xwayland" else (count, 2):
            with running(command, dict(parent, WLR_BACKENDS="wayland")) as compositor:
                sock = (
                    root / f"sway-ipc.{os.getuid()}.{compositor.pid}.sock"
                    if backend == "sway"
                    else root / f"niri.wayland-1.{compositor.pid}.sock"
                )
                wait_for(
                    lambda sock=sock: (
                        sock.is_socket() and (root / "wayland-1").is_socket()
                    )
                )
                (root / "ipc").symlink_to(sock)
                if backend == "xwayland":
                    xwayland(client, daemon.pid)
                    break
                sp.run(
                    [
                        sys.executable,
                        SCRIPT,
                        "--entry",
                        backend,
                        str(daemon.pid),
                        str(size),
                    ],
                    env=client,
                    check=True,
                )
                (root / "ipc").unlink()
            if daemon.poll() is not None:
                raise RuntimeError("daemon stopped with compositor")
        (root / "passed").touch()


def entry(backend, pid, count):
    from importlib import import_module

    import gi

    gi.require_version("Gtk", "4.0")
    gi.require_version("Gdk", "4.0")
    Gdk = import_module("gi.repository.Gdk")
    GLib = import_module("gi.repository.GLib")
    Gtk = import_module("gi.repository.Gtk")

    window = Gtk.Window()
    field = Gtk.Entry()
    window.set_child(field)
    window.present()
    field.grab_focus()

    def tick(seconds, expected=None):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            while GLib.MainContext.default().iteration(False):
                pass
            if field.get_text() == expected:
                break
            time.sleep(0.001)

    tick(0.6)
    sp.run(["wtype", "-k", "Left"], check=True)
    tick(0.2)

    def current():
        if backend == "sway":
            devices = json.loads(
                sp.check_output(["swaymsg", "-r", "-t", "get_inputs"], timeout=2)
            )
            return next(
                item["xkb_active_layout_index"]
                for item in devices
                if len(item.get("xkb_layout_names", [])) == 3
            )
        return json.loads(
            sp.check_output(["niri", "msg", "-j", "keyboard-layouts"], timeout=2)
        )["current_idx"]

    proc = Path(f"/proc/{pid}")

    def resources():
        rss = int((proc / "status").read_text().split("VmRSS:")[1].split()[0])
        return len(list((proc / "fd").iterdir())), rss

    baseline = None
    for i in range(count):
        raw, expected, index = (
            ("ghbdtn🦀", "привет🦀", 1) if i % 2 == 0 else ("руддщ", "hello", 0)
        )
        field.set_text(raw)
        field.select_region(0, -1)
        tick(0.012)
        os.kill(pid, signal.SIGUSR1)
        tick(2, expected)
        if field.get_text() != expected:
            raise AssertionError((i, field.get_text(), expected))
        wait_for(lambda index=index: current() == index)
        if i in (0, 19, count - 1) or (i + 1) % 250 == 0:
            tick(0.1)
            fds, rss = resources()
            print(backend, pid, i + 1, "fds", fds, "rss_kib", rss, flush=True)
            if i == 19:
                baseline = (fds, rss)
            if baseline and (fds > baseline[0] or rss > baseline[1] + 4096):
                raise AssertionError("resource growth after warm-up")

    def request(action, success=True):
        with sp.Popen([proc / "exe", action]) as client:
            deadline = time.monotonic() + 4
            while client.poll() is None and time.monotonic() < deadline:
                tick(0.01)
            if client.poll() is None:
                client.kill()
                raise TimeoutError(action)
            if client.returncode != (0 if success else 1):
                raise AssertionError(
                    (
                        action,
                        client.returncode,
                        field.get_text(),
                        field.get_selection_bounds(),
                    )
                )
        tick(0.08)

    def expect(text):
        if field.get_text() != text:
            raise AssertionError((field.get_text(), text))

    def status(undo):
        output = sp.check_output([proc / "exe", "--status"], timeout=3, text=True)
        for key in (
            "Daemon: running",
            f"Backend: {backend}",
            "Layouts: en, ru, de",
            f"Undo: {undo}",
        ):
            if key not in output:
                raise AssertionError(output)
        if "ghbdtn" in output or "привет" in output:
            raise AssertionError("status leaked selected text")

    field.set_text("ghbdtn rjn")
    field.set_position(3)
    tick(0.08)
    request("--line")
    expect("привет кот")
    status("yes")
    request("--undo")
    expect("ghbdtn rjn")
    status("no")

    for action in ("--selection", "--collapse"):
        field.set_text("ghbdtn")
        field.select_region(0, -1)
        tick(0.08)
        request(action)
        expect("привет")
        request("--undo")
        expect("ghbdtn")

    sp.run(["wl-copy", "ghbdtn"], check=True, timeout=3)
    field.set_text("untouched")
    tick(0.08)
    before = current()
    request("--clipboard")
    expect("untouched")
    if (
        current() != before
        or sp.check_output(["wl-paste", "-n"], timeout=3).decode() != "привет"
    ):
        raise AssertionError(
            "clipboard conversion changed layout or produced wrong text"
        )

    for suffix in ("", " ", "! "):
        original = "prefix ghbdtn" + suffix
        field.set_text(original)
        field.set_position(-1)
        tick(0.08)
        before = current()
        request("--word")
        expect("prefix привет" + suffix)
        wait_for(lambda: current() == 1)
        request("--undo")
        expect(original)
        wait_for(lambda before=before: current() == before)
        request("--undo", False)
        expect(original)

    field.set_text("ghbdtn rjn")
    field.select_region(0, -1)
    tick(0.08)
    os.kill(pid, signal.SIGUSR1)
    tick(2, "привет кот")
    expect("привет кот")
    request("--undo")
    expect("ghbdtn rjn")

    field.set_text("ghbdtn")
    field.set_position(-1)
    tick(0.08)
    request("--word")
    expect("привет")
    field.set_text("changed")
    field.set_position(-1)
    tick(0.08)
    request("--undo", False)
    expect("changed")
    if field.get_selection_bounds():
        raise AssertionError("failed undo left text selected")

    field.set_text("ghbdtn")
    field.set_position(-1)
    tick(0.08)
    request("--word")
    expect("привет")
    other = Gtk.Window()
    other.present()
    tick(0.11)
    if window.is_active():
        raise AssertionError("second window did not take focus")
    other.destroy()
    window.present()
    tick(0.11)
    if not window.is_active():
        raise AssertionError("original window did not regain focus")
    status("no")
    request("--undo", False)
    expect("привет")
    config = Path(os.environ["XDG_CONFIG_HOME"]) / "layout-switcher/config.toml"
    original = config.read_text()
    config.write_text("[tuning]\npaste=true\n")
    try:
        formats = {
            "text/plain;charset=utf-8": b"saved",
            "text/html": b"<b>saved</b>",
            "text/rtf": rb"{\rtf1 saved}",
        }
        providers = [
            Gdk.ContentProvider.new_for_bytes(ty, GLib.Bytes.new(data))
            for ty, data in formats.items()
        ]
        field.get_clipboard().set_content(Gdk.ContentProvider.new_union(providers))
        field.set_text("ghbdtn")
        field.select_region(0, -1)
        tick(0.1)
        request("--clipboard", False)
        request("--selection")
        expect("привет")
        for ty, data in formats.items():
            restored = sp.check_output(["wl-paste", "-n", "-t", ty], timeout=3)
            if restored != data:
                raise AssertionError((ty, restored))
    finally:
        config.write_text(original)
    window.destroy()


def main():
    if sys.argv[1:2] == ["--nested"]:
        nested(sys.argv[2], sys.argv[3], int(sys.argv[4]))
    elif sys.argv[1:2] == ["--entry"]:
        entry(sys.argv[2], int(sys.argv[3]), int(sys.argv[4]))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("binary", type=Path)
        parser.add_argument("backend", choices=["sway", "niri", "xwayland"])
        parser.add_argument("--count", type=int, default=12)
        args = parser.parse_args()
        if args.count < 2:
            parser.error("at least two conversions are required")
        session(args.binary.resolve(strict=True), args.backend, args.count)


if __name__ == "__main__":
    main()
