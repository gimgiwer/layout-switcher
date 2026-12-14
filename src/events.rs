use crate::control::{Action, Request};
use serde_json::Value;
use std::{
    env,
    io::{self, BufRead, BufReader, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
        Arc,
    },
    time::Duration,
};

pub struct Watch {
    socket: UnixStream,
    lost: Arc<AtomicBool>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.lost.store(true, Ordering::Release);
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

impl Watch {
    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    pub fn start(backend: &str, id: Value, tx: SyncSender<Request>) -> io::Result<Self> {
        let path = |key| {
            env::var_os(key)
                .map(PathBuf::from)
                .ok_or(io::ErrorKind::NotConnected)
        };
        let name = match backend {
            "niri" => path("NIRI_SOCKET")?,
            "sway" => path("SWAYSOCK")?,
            "hyprland" => path("XDG_RUNTIME_DIR")?
                .join("hypr")
                .join(path("HYPRLAND_INSTANCE_SIGNATURE")?)
                .join(".socket2.sock"),
            _ => return Err(io::ErrorKind::Unsupported.into()),
        };
        let mut socket = UnixStream::connect(name)?;
        let timeout = Some(Duration::from_millis(500));
        socket.set_read_timeout(timeout)?;
        socket.set_write_timeout(timeout)?;
        let mut reader = BufReader::new(socket.try_clone()?);
        match backend {
            "niri" => {
                writeln!(socket, "\"EventStream\"")?;
                let reply: Result<Value, String> = serde_json::from_slice(&line(&mut reader)?)?;
                reply.map_err(io::Error::other)?;
            }
            "sway" => {
                let topics = br#"["window","workspace"]"#;
                socket.write_all(b"i3-ipc")?;
                socket.write_all(&(topics.len() as u32).to_ne_bytes())?;
                socket.write_all(&2_u32.to_ne_bytes())?;
                socket.write_all(topics)?;
                let (kind, reply) = sway_frame(&mut reader)?;
                if kind != 2 || reply["success"] != true {
                    return Err(io::Error::other("Sway rejected focus subscription"));
                }
            }
            _ => (),
        }
        socket.set_read_timeout(None)?;
        let lost = Arc::new(AtomicBool::new(false));
        let watch = Self {
            socket,
            lost: lost.clone(),
        };
        let backend = backend.to_owned();
        std::thread::Builder::new().spawn(move || {
            while let Ok(false) = changed(&mut reader, &backend, &id) {}
            // A disconnected compositor invalidates the history too.
            if !lost.swap(true, Ordering::AcqRel) {
                let _ = tx.try_send(Request {
                    action: Action::FocusLost,
                    client: None,
                });
            }
        })?;
        Ok(watch)
    }
}

const MAX_FRAME: usize = 4 << 20;

fn line(reader: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_FRAME as u64)
        .read_until(b'\n', &mut bytes)?;
    if bytes.pop() != Some(b'\n') {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(bytes)
}

fn sway_frame(reader: &mut impl Read) -> io::Result<(u32, Value)> {
    let mut header = [0; 14];
    reader.read_exact(&mut header)?;
    let len = u32::from_ne_bytes(header[6..10].try_into().unwrap()) as usize;
    if &header[..6] != b"i3-ipc" || len > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut payload = vec![0; len];
    reader.read_exact(&mut payload)?;
    Ok((
        u32::from_ne_bytes(header[10..].try_into().unwrap()),
        serde_json::from_slice(&payload)?,
    ))
}

fn changed(reader: &mut impl BufRead, backend: &str, id: &Value) -> io::Result<bool> {
    match backend {
        "sway" => {
            let (kind, event) = sway_frame(reader)?;
            Ok(match kind {
                0x80000000 => event["change"] == "focus",
                0x80000003 => {
                    (event["change"] == "focus" && event["container"]["id"] != *id)
                        || (event["change"] == "close" && event["container"]["id"] == *id)
                }
                _ => false,
            })
        }
        "niri" => {
            let event: Value = serde_json::from_slice(&line(reader)?)?;
            if let Some(windows) = event["WindowsChanged"]["windows"].as_array() {
                return Ok(!windows
                    .iter()
                    .any(|w| w["is_focused"] == true && w["id"] == *id));
            }
            let window = &event["WindowOpenedOrChanged"]["window"];
            Ok(event
                .get("WindowFocusChanged")
                .is_some_and(|f| f["id"] != *id)
                || event["WindowClosed"]["id"] == *id
                || (window["is_focused"] == true && window["id"] != *id))
        }
        _ => {
            let bytes = line(reader)?;
            let expected = id.as_str().unwrap_or_default().trim_start_matches("0x");
            Ok(bytes.strip_prefix(b"activewindowv2>>").is_some_and(|addr| {
                addr.strip_prefix(b"0x").unwrap_or(addr) != expected.as_bytes()
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn niri_focus_changes_invalidate_even_if_the_window_immediately_returns() {
        let mut stream = &br#"{"WindowsChanged":{"windows":[{"id":7,"is_focused":true}]}}
{"WindowFocusChanged":{"id":7}}
{"WindowFocusChanged":{"id":8}}
{"WindowFocusChanged":{"id":7}}
"#[..];
        let id = json!(7);
        assert!(!changed(&mut stream, "niri", &id).unwrap());
        assert!(!changed(&mut stream, "niri", &id).unwrap());
        assert!(changed(&mut stream, "niri", &id).unwrap());
    }

    #[test]
    fn hyprland_accepts_the_same_address_but_invalidates_on_empty_focus() {
        let mut stream = &b"activewindowv2>>a3\nactivewindowv2>>\n"[..];
        let id = json!("0xa3");
        assert!(!changed(&mut stream, "hyprland", &id).unwrap());
        assert!(changed(&mut stream, "hyprland", &id).unwrap());
        assert!(changed(&mut stream, "hyprland", &id).is_err());
    }

    #[test]
    fn sway_ignores_title_updates_and_rejects_truncated_frames() {
        for (change, lost) in [("title", false), ("focus", true)] {
            let payload = json!({"change":change, "container":{"id":9}}).to_string();
            let mut frame = b"i3-ipc".to_vec();
            frame.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
            frame.extend_from_slice(&0x80000003_u32.to_ne_bytes());
            frame.extend_from_slice(payload.as_bytes());
            assert_eq!(
                changed(&mut frame.as_slice(), "sway", &json!(7)).unwrap(),
                lost
            );
            frame.pop();
            assert!(changed(&mut frame.as_slice(), "sway", &json!(7)).is_err());
        }
    }
}
