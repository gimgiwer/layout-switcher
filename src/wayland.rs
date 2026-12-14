use crate::config::{Shortcut, Tuning};
use std::io::{self, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const READ_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

// Pipes can block before wait(), so the deadline covers both I/O and exit.
fn run<T: Send + 'static, F: FnOnce() -> io::Result<T> + Send + 'static>(
    mut command: Command,
    timeout: Duration,
    transfer: impl FnOnce(&mut Child) -> F,
) -> io::Result<T> {
    let cmd = format!("{command:?}");
    let context = |e: io::Error| io::Error::new(e.kind(), format!("{cmd}: {e}"));
    let mut child = command.spawn().map_err(context)?;
    let deadline = Instant::now() + timeout;
    let job = transfer(&mut child);
    let (tx, rx) = mpsc::sync_channel(1);
    let result = (|| {
        thread::Builder::new().spawn(move || {
            let _ = tx.send(job());
        })?;
        let value = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|e| io::Error::new(io::ErrorKind::TimedOut, e))??;
        loop {
            if let Some(status) = child.try_wait()? {
                return if status.success() {
                    Ok(value)
                } else {
                    Err(io::Error::other(status.to_string()))
                };
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep(Duration::from_millis(2));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result.map_err(context)
}

fn read(args: &[&str], limit: usize) -> io::Result<String> {
    capture("wl-paste", args, limit)
}

pub fn capture(program: &str, args: &[&str], limit: usize) -> io::Result<String> {
    let mut command = Command::new(program);
    command.args(args).stdout(Stdio::piped());
    run(command, READ_TIMEOUT, |child| {
        let stdout = child.stdout.take().unwrap();
        move || {
            let mut bytes = Vec::new();
            stdout
                .take(limit.saturating_add(1) as u64)
                .read_to_end(&mut bytes)?;
            if bytes.len() > limit {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "command output too large",
                ));
            }
            String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }
    })
}

fn write(program: &str, args: &[&str], text: &str) -> io::Result<()> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::piped());
    let data = text.to_owned();
    run(command, WRITE_TIMEOUT, |child| {
        let mut stdin = child.stdin.take().unwrap();
        move || stdin.write_all(data.as_bytes())
    })
}

pub fn selection(limit: usize) -> io::Result<String> {
    match crate::native::read(limit, true) {
        Err(e) if e.kind() == io::ErrorKind::Unsupported => (),
        result => return result,
    }
    read(&["-p", "--no-newline"], limit)
}

fn clipboard(limit: usize) -> io::Result<(String, String)> {
    let types = read(&["--list-types"], 4096)?;
    // wl-copy advertises the same plain text under several Wayland and X11 names.
    let mut mime = None;
    for ty in types.lines() {
        match ty.to_ascii_lowercase().as_str() {
            "text/plain;charset=utf-8" => mime = Some(ty),
            "text/plain" => {
                mime.get_or_insert(ty);
            }
            "utf8_string" | "text" | "string" => {}
            _ => return Err(io::Error::other("clipboard contains non-text formats")),
        }
    }
    let mime = mime.ok_or_else(|| io::Error::other("no plain text in clipboard"))?;
    Ok((mime.into(), read(&["--no-newline", "--type", mime], limit)?))
}

fn paste(
    text: &str,
    tuning: &Tuning,
    focus: &crate::compositor::Focus,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let limit = tuning.max_selection_bytes;

    let delay = Duration::from_millis(tuning.clipboard_delay_ms);
    let shortcut = focus.terminal.unwrap_or(Shortcut::CtrlV);
    // The clipboard owner must outlive a one-shot process.
    let native_keys = match crate::native::check_paste_support() {
        Err(e) if e.kind() == io::ErrorKind::Unsupported => false,
        Err(e) => return Err(e),
        Ok(()) if !tuning.once => {
            match crate::native::paste(text, limit, delay, shortcut, focus.xwayland, &check) {
                Err(e) if e.kind() == io::ErrorKind::Unsupported => true,
                result => return result,
            }
        }
        Ok(()) => true,
    };
    let (mime, saved) = clipboard(limit)?;
    let copy = |s: &str| write("wl-copy", &["--type", &mime], s);
    copy(text)?;
    thread::sleep(delay);
    let unchanged = || clipboard(limit.max(text.len())).is_ok_and(|(_, data)| data == text);
    if !unchanged() {
        return Err(io::Error::other("clipboard changed before paste"));
    }
    let mut command = Command::new("wtype");
    if shortcut == Shortcut::CtrlShiftV {
        command.args([
            "-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl",
        ]);
    } else {
        command.args(["-M", "ctrl", "-k", "v", "-m", "ctrl"]);
    }
    let result = check().and_then(|_| {
        if native_keys {
            crate::native::paste_shortcut(shortcut)
        } else {
            run(command, READ_TIMEOUT, |_| || Ok(()))
        }
    });
    thread::sleep(delay);
    if unchanged() {
        if let Err(e) = copy(&saved) {
            eprintln!("failed to restore clipboard: {e}");
        }
    }
    result
}

pub fn type_text(
    text: &str,
    tuning: &Tuning,
    focus: &crate::compositor::Focus,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    check()?;
    let terminal = focus.terminal;
    if focus.xwayland || tuning.paste || (terminal.is_some() && text.contains(['\r', '\n', '\t'])) {
        return paste(text, tuning, focus, check);
    }
    match crate::native::type_text(text) {
        Err(e) if e.kind() == io::ErrorKind::Unsupported => (),
        result => return result,
    }
    match write("wtype", &["-"], text) {
        Ok(()) => Ok(()),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
            ) =>
        {
            Err(e)
        }
        Err(e) => {
            eprintln!("direct typing failed: {e}");
            paste(text, tuning, focus, check)
        }
    }
}
