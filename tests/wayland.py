"""Exercise the built daemon against an isolated Cage and a nested compositor."""

import argparse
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


def nested(backend, binary, count):
    root = Path.home()
    parent = os.environ.copy()
    control = "SWAYSOCK" if backend == "sway" else "NIRI_SOCKET"
    client = dict(parent, WAYLAND_DISPLAY="wayland-1", **{control: str(root / "ipc")})
    daemon_env = dict(client, PATH=str(root / "tools"))
    (root / "tools").mkdir()
    if backend == "sway":
        import shutil

        (root / "tools/swaymsg").symlink_to(shutil.which("swaymsg"))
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
        for size in (count, 2):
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
    import gi

    gi.require_version("Gtk", "4.0")
    from gi.repository import GLib, Gtk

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
    window.destroy()


def main():
    if sys.argv[1:2] == ["--nested"]:
        nested(sys.argv[2], sys.argv[3], int(sys.argv[4]))
    elif sys.argv[1:2] == ["--entry"]:
        entry(sys.argv[2], int(sys.argv[3]), int(sys.argv[4]))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("binary", type=Path)
        parser.add_argument("backend", choices=["sway", "niri"])
        parser.add_argument("--count", type=int, default=12)
        args = parser.parse_args()
        if args.count < 2:
            parser.error("at least two conversions are required")
        session(args.binary.resolve(strict=True), args.backend, args.count)


if __name__ == "__main__":
    main()
