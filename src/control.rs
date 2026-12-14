use crate::Error;
use std::{
    fs,
    io::{Read, Write},
    os::unix::{
        fs::FileTypeExt,
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::mpsc::SyncSender,
    thread,
    time::Duration,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Selection,
    Collapse,
    Reload,
    FocusLost,
    Status,
    Line,
    Clipboard,
    Word,
    Undo,
}

pub struct Request {
    pub action: Action,
    pub client: Option<UnixStream>,
}

fn socket() -> Result<PathBuf, Error> {
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        return Err("XDG_RUNTIME_DIR is required for daemon commands".into());
    }
    Ok(crate::commands::lock_path()?.with_extension("sock"))
}

pub fn send(command: u8) -> Result<(), Error> {
    let mut client = UnixStream::connect(socket()?)
        .map_err(|e| format!("cannot reach layout-switcher on this display: {e}"))?;
    client.set_read_timeout(Some(Duration::from_secs(15)))?;
    client.write_all(&[command])?;
    let mut reply = [0];
    client.read_exact(&mut reply).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            std::io::Error::other("daemon busy or command unsupported, check the running version")
        } else {
            e
        }
    })?;
    if command == b's' {
        let mut status = String::new();
        client.take(65536).read_to_string(&mut status)?;
        if status.is_empty() {
            return Err("daemon does not support --status".into());
        }
        print!("{status}");
        return Ok(());
    }
    if reply == [0] {
        return Err("no replacement made".into());
    }
    Ok(())
}

pub fn listen(commands: SyncSender<Request>) -> Result<(), Error> {
    if std::env::var_os("XDG_RUNTIME_DIR").is_some() {
        let path = socket()?;
        // The display lock is held. Only remove a socket left by the previous daemon.
        if path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_socket())
        {
            fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(path)?;
        thread::Builder::new().spawn(move || {
            for mut client in listener.incoming().flatten() {
                let mut byte = [0];
                if client
                    .set_read_timeout(Some(Duration::from_millis(250)))
                    .is_err()
                    || client.read_exact(&mut byte).is_err()
                {
                    continue;
                }
                let action = match byte[0] {
                    b's' => Action::Status,
                    b'l' => Action::Line,
                    b'c' => Action::Clipboard,
                    b'x' => Action::Selection,
                    b'f' => Action::Collapse,
                    b'w' => Action::Word,
                    b'u' => Action::Undo,
                    _ => continue,
                };
                if commands
                    .try_send(Request {
                        action,
                        client: Some(client),
                    })
                    .is_err()
                {
                    eprintln!("daemon busy");
                }
            }
        })?;
    }
    Ok(())
}
