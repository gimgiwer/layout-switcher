use crate::config::Shortcut;
use rustix::event::{poll, PollFd, PollFlags};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read, Write},
    os::fd::AsFd,
    sync::mpsc::{self, SyncSender},
    time::{Duration, Instant},
};
use wayland_client::{
    delegate_noop, event_created_child,
    protocol::{wl_callback, wl_registry, wl_seat::WlSeat},
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Manager,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard,
};

#[derive(Default)]
struct State {
    globals: Vec<(u32, String, u32)>,
    done: bool,
    primary: Option<Offer>,
    clipboard: Option<Offer>,
    clipboard_changed: bool,
    cancelled: bool,
    completed: Option<SyncSender<(Instant, String)>>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        s: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            s.globals.push((name, interface, version))
        }
    }
}
impl Dispatch<wl_callback::WlCallback, ()> for State {
    fn event(
        s: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.done = true
    }
}
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ignore Manager);
delegate_noop!(State: ignore Keyboard);

fn wait(fd: impl AsFd, end: Instant, flags: PollFlags) -> io::Result<()> {
    loop {
        let left = end
            .checked_duration_since(Instant::now())
            .ok_or(io::ErrorKind::TimedOut)?;
        match poll(
            &mut [PollFd::new(&fd, flags)],
            Some(&left.try_into().unwrap()),
        ) {
            Ok(0) => return Err(io::ErrorKind::TimedOut.into()),
            Ok(_) => return Ok(()),
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
        }
    }
}

struct Session {
    conn: Connection,
    registry: wl_registry::WlRegistry,
    queue: EventQueue<State>,
    state: State,
    end: Instant,
}

impl Session {
    fn new() -> io::Result<Self> {
        let conn = Connection::connect_to_env()
            .map_err(|e| io::Error::new(io::ErrorKind::Unsupported, e))?;
        let queue = conn.new_event_queue();
        let registry = conn.display().get_registry(&queue.handle(), ());
        let mut session = Self {
            conn,
            registry,
            queue,
            state: State::default(),
            end: Instant::now() + Duration::from_secs(2),
        };
        session.sync()?;
        Ok(session)
    }
    fn sync(&mut self) -> io::Result<()> {
        self.state.done = false;
        self.conn.display().sync(&self.queue.handle(), ());
        self.conn.flush().map_err(io::Error::other)?;
        while !self.state.done {
            self.queue
                .dispatch_pending(&mut self.state)
                .map_err(io::Error::other)?;
            if self.state.done {
                break;
            }
            if let Some(guard) = self.conn.prepare_read() {
                wait(self.conn.as_fd(), self.end, PollFlags::IN)?;
                guard.read().map_err(io::Error::other)?;
            }
        }
        Ok(())
    }
    fn keyboard_manager(&self) -> io::Result<Manager> {
        // wtype needs this same protocol. Trying clipboard paste would overwrite the clipboard for nothing.
        self.bind(1).map_err(|_| {
            io::Error::other("compositor does not expose zwp_virtual_keyboard_manager_v1")
        })
    }

    fn bind<P: Proxy + 'static>(&self, version: u32) -> io::Result<P>
    where
        State: Dispatch<P, ()>,
    {
        let &(name, _, _) = self
            .state
            .globals
            .iter()
            .find(|(_, id, v)| id == P::interface().name && *v >= version)
            .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, P::interface().name))?;
        Ok(self.registry.bind(name, version, &self.queue.handle(), ()))
    }
}

enum Clip {
    Text(String),
    Png(Vec<u8>),
    Rich(BTreeMap<String, Vec<u8>>),
}

impl Clip {
    fn formats(&self) -> Vec<String> {
        match self {
            Self::Text(_) => ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"]
                .map(String::from)
                .to_vec(),
            Self::Png(_) => vec!["image/png".into()],
            Self::Rich(parts) => parts.keys().cloned().collect(),
        }
    }

    fn bytes(&self, mime: &str) -> Option<&[u8]> {
        match self {
            Self::Text(text) => Some(text.as_bytes()),
            Self::Png(bytes) => Some(bytes),
            Self::Rich(parts) => parts.get(mime).map(Vec::as_slice),
        }
    }
}

type Formats = std::sync::Mutex<Vec<String>>;
enum Offer {
    Ext(ext::DataOffer),
    Wlr(wlr::DataOffer),
}
impl Offer {
    fn replace(slot: &mut Option<Self>, new: Option<Self>) {
        match std::mem::replace(slot, new) {
            Some(Self::Ext(p)) => p.destroy(),
            Some(Self::Wlr(p)) => p.destroy(),
            None => (),
        }
    }
}

// Both versions of data-control have the same transfer and ownership events.
macro_rules! control {
    ($module:ident, $protocol:path, $mgr:ident, $manager:ident, $dev:ident, $device:ident,
     $off:ident, $offer:ident, $src:ident, $source:ident, $kind:ident) => {
        mod $module {
            use super::*;
            use $protocol as protocol;
            use protocol::{$dev as device, $off as offer, $src as source};
            pub type Control = protocol::$mgr::$manager;
            pub type DataOffer = offer::$offer;
            delegate_noop!(State: ignore Control);

            impl Dispatch<device::$device, ()> for State {
                fn event(s: &mut Self, _: &device::$device, event: device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                    match event {
                        device::Event::PrimarySelection { id } => Offer::replace(&mut s.primary, id.map(Offer::$kind)),
                        device::Event::Selection { id } => {
                            s.clipboard_changed = true;
                            Offer::replace(&mut s.clipboard, id.map(Offer::$kind));
                        }
                        _ => (),
                    }
                }
                event_created_child!(State, device::$device, [device::EVT_DATA_OFFER_OPCODE => (DataOffer, Formats::default())]);
            }
            impl Dispatch<DataOffer, Formats> for State {
                fn event(_: &mut Self, _: &DataOffer, event: offer::Event, data: &Formats, _: &Connection, _: &QueueHandle<Self>) {
                    if let offer::Event::Offer { mime_type } = event {
                        data.lock().unwrap().push(mime_type)
                    }
                }
            }
            impl Dispatch<source::$source, Clip> for State {
                fn event(s: &mut Self, _: &source::$source, event: source::Event, clip: &Clip, _: &Connection, _: &QueueHandle<Self>) {
                    match event {
                        source::Event::Send { fd, mime_type } => {
                            let started = Instant::now();
                            let Some(bytes) = clip.bytes(&mime_type) else {return};
                            if let Err(e) = send(File::from(fd), bytes) {
                                eprintln!("clipboard transfer failed: {e}");
                            } else if let Some(completed) = &s.completed {
                                let _ = completed.try_send((started, mime_type));
                            }
                        }
                        source::Event::Cancelled => s.cancelled = true,
                        _ => (),
                    }
                }
            }
            pub fn own(s: &Session, manager: Control, seat: &WlSeat, clip: Clip) {
                let q = s.queue.handle();
                let device = manager.get_data_device(seat, &q, ());
                let formats = clip.formats();
                let source = manager.create_data_source(&q, clip);
                for ty in formats {
                    source.offer(ty);
                }
                device.set_selection(Some(&source));
            }
        }
    };
}
control!(
    ext,
    wayland_protocols::ext::data_control::v1::client,
    ext_data_control_manager_v1,
    ExtDataControlManagerV1,
    ext_data_control_device_v1,
    ExtDataControlDeviceV1,
    ext_data_control_offer_v1,
    ExtDataControlOfferV1,
    ext_data_control_source_v1,
    ExtDataControlSourceV1,
    Ext
);
control!(
    wlr,
    wayland_protocols_wlr::data_control::v1::client,
    zwlr_data_control_manager_v1,
    ZwlrDataControlManagerV1,
    zwlr_data_control_device_v1,
    ZwlrDataControlDeviceV1,
    zwlr_data_control_offer_v1,
    ZwlrDataControlOfferV1,
    zwlr_data_control_source_v1,
    ZwlrDataControlSourceV1,
    Wlr
);

fn rich_type(ty: &str) -> bool {
    matches!(
        ty.split(';')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "text/html" | "text/rtf" | "application/rtf" | "text/richtext"
    )
}

fn plain_type(ty: &str) -> bool {
    matches!(
        ty.to_ascii_lowercase().as_str(),
        "text/plain" | "text/plain;charset=utf-8" | "utf8_string" | "text" | "string"
    )
}

fn mime(p: &impl Proxy, primary: bool) -> io::Result<String> {
    let formats = p.data::<Formats>().unwrap().lock().unwrap();
    if !primary
        && formats
            .iter()
            .any(|ty| !plain_type(ty) && ty != "SAVE_TARGETS")
    {
        return Err(io::Error::other("clipboard contains non-text formats"));
    }
    ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"]
        .iter()
        .find_map(|t| formats.iter().find(|s| s.eq_ignore_ascii_case(t)))
        .cloned()
        .ok_or_else(|| io::Error::other("selection has no text"))
}

fn data_session() -> io::Result<Session> {
    let mut s = Session::new()?;
    let seat = s.bind::<WlSeat>(1)?;
    let q = s.queue.handle();
    if let Ok(manager) = s.bind::<ext::Control>(1) {
        manager.get_data_device(&seat, &q, ());
    } else {
        s.bind::<wlr::Control>(2)?.get_data_device(&seat, &q, ());
    }
    s.sync()?;
    Ok(s)
}

pub fn read(limit: usize, primary: bool) -> io::Result<String> {
    receive(data_session()?, limit, primary)
}

const LEFT: u32 = 105;
const RIGHT: u32 = 106;

pub fn collapse_selection() -> io::Result<()> {
    send_keys(keymap(&[]), &[RIGHT], None)
}

pub fn select_line(limit: usize, check: impl Fn() -> io::Result<()>) -> io::Result<String> {
    check()?;
    send_keys(keymap(&[]), &[102], None)?;
    let mut s = data_session()?;
    Offer::replace(&mut s.state.primary, None);
    check()?;
    send_keys(keymap(&[]), &[107], Some(1))?;
    fresh_selection(s, limit)
}

pub fn select_left(
    count: Option<usize>,
    limit: usize,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<String> {
    let modifiers = if count.is_some() { 1 } else { 5 };
    let select = |code| {
        let mut s = data_session()?;
        // Ignore PRIMARY from before the shortcut, even when its contents match.
        Offer::replace(&mut s.state.primary, None);
        check()?;
        send_keys(
            keymap(&[]),
            &vec![code; count.unwrap_or(1)],
            Some(modifiers),
        )?;
        fresh_selection(s, limit)
    };
    let text = select(LEFT)?;
    if !text.is_empty() {
        return Ok(text);
    }
    // GtkEntry can advertise empty text for a backwards selection.
    check()?;
    send_keys(keymap(&[]), &[LEFT], None)?;
    std::thread::sleep(Duration::from_millis(20));
    select(RIGHT)
}

fn fresh_selection(mut s: Session, limit: usize) -> io::Result<String> {
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(15));
        s.sync()?;
        if s.state.primary.is_some() {
            std::thread::sleep(Duration::from_millis(20));
            s.sync()?;
            return receive(s, limit, true);
        }
        if start.elapsed() > Duration::from_millis(400) {
            return Err(io::Error::other("editor did not publish a new selection"));
        }
    }
}

fn receive(s: Session, limit: usize, primary: bool) -> io::Result<String> {
    let offer = if primary {
        &s.state.primary
    } else {
        &s.state.clipboard
    };
    let offer = offer
        .as_ref()
        .ok_or_else(|| io::Error::other("no selection"))?;
    let ty = match offer {
        Offer::Ext(p) => mime(p, primary)?,
        Offer::Wlr(p) => mime(p, primary)?,
    };
    String::from_utf8(transfer(&s, offer, ty, limit)?).map_err(io::Error::other)
}

fn transfer(s: &Session, offer: &Offer, ty: String, limit: usize) -> io::Result<Vec<u8>> {
    let (read, write) = rustix::pipe::pipe()?;
    match offer {
        Offer::Ext(p) => p.receive(ty, write.as_fd()),
        Offer::Wlr(p) => p.receive(ty, write.as_fd()),
    }
    drop(write);
    s.conn.flush().map_err(io::Error::other)?;
    let mut file = File::from(read);
    let mut data = Vec::new();
    let mut buf = [0; 8192];
    loop {
        wait(&file, s.end, PollFlags::IN)?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if data.len() + n > limit {
            return Err(io::Error::other("selection too large"));
        }
        data.extend_from_slice(&buf[..n]);
    }
    Ok(data)
}

// Qt offers the same image in several encodings, including ICO aliases.
fn can_restore_as_png(formats: &[String]) -> bool {
    formats.iter().any(|ty| ty == "image/png")
        && formats.iter().all(|ty| {
            ty.starts_with("image/")
                || matches!(
                    ty.as_str(),
                    "application/x-qt-image" | "application/ico" | "text/ico" | "SAVE_TARGETS"
                )
        })
}

fn save_clipboard(mut session: Session, limit: usize) -> io::Result<Option<Clip>> {
    let Some(offer) = session.state.clipboard.as_ref() else {
        return Ok(None);
    };
    let formats = match offer {
        Offer::Ext(p) => p.data::<Formats>(),
        Offer::Wlr(p) => p.data::<Formats>(),
    }
    .expect("data offer has formats");
    let formats = formats.lock().unwrap().clone();
    let saved = if can_restore_as_png(&formats) {
        let data = transfer(&session, offer, "image/png".into(), 64 << 20)?;
        if !data.starts_with(b"\x89PNG\r\n\x1a\n") || !data.ends_with(b"IEND\xae\x42\x60\x82") {
            return Err(io::Error::other("incomplete clipboard PNG"));
        }
        Clip::Png(data)
    } else if formats.iter().any(|ty| rich_type(ty)) {
        let mut parts = BTreeMap::new();
        let mut remaining = limit;
        for ty in formats {
            if ty == "SAVE_TARGETS" || parts.contains_key(&ty) {
                continue;
            }
            if !rich_type(&ty) && !plain_type(&ty) {
                return Err(io::Error::other("unsupported mixed clipboard formats"));
            }
            let bytes = transfer(&session, offer, ty.clone(), remaining)?;
            if bytes.is_empty() {
                return Err(io::Error::other("empty clipboard representation"));
            }
            remaining -= bytes.len();
            parts.insert(ty, bytes);
        }
        Clip::Rich(parts)
    } else {
        return receive(session, limit, false).map(Clip::Text).map(Some);
    };
    session.state.clipboard_changed = false;
    session.sync()?;
    if session.state.clipboard_changed {
        return Err(io::Error::other("clipboard changed while saving"));
    }
    Ok(Some(saved))
}

fn keymap(chars: &[char]) -> String {
    let mut codes = String::new();
    let mut symbols = String::new();
    if chars.is_empty() {
        codes.push_str("<HOME>=110;<END>=115;<LEFT>=113;<RGHT>=114;<AB04>=55;");
        symbols.push_str("key <HOME> { [ Home ] };key <END> { [ End ] };key <LEFT> { [ Left ] };key <RGHT> { [ Right ] };key <AB04> { [ v ] };");
    }
    for (i, c) in chars.iter().enumerate() {
        let sym = match c {
            '\n' | '\r' => "Return".into(),
            '\t' => "Tab".into(),
            _ => format!("U{:04X}", *c as u32),
        };
        codes.push_str(&format!("<K{i}>={};", i + 8));
        symbols.push_str(&format!("key <K{i}> {{ [ {sym} ] }};"));
    }
    format!("xkb_keymap {{ xkb_keycodes \"keys\" {{ minimum=8; maximum=255; {codes} }}; xkb_types \"types\" {{ type \"ONE_LEVEL\" {{ modifiers=None; map[None]=Level1; }}; }}; xkb_compatibility \"compat\" {{}}; xkb_symbols \"symbols\" {{ {symbols} }}; }};\0")
}

pub fn type_text(text: &str) -> io::Result<()> {
    let mut chars = Vec::new();
    let mut codes = Vec::new();
    let mut keys = std::collections::HashMap::new();
    for c in text.chars() {
        let code = *keys.entry(c).or_insert_with(|| {
            chars.push(c);
            chars.len() as u32 - 1
        });
        if code > 247 {
            return Err(io::ErrorKind::Unsupported.into());
        }
        codes.push(code);
    }
    send_keys(keymap(&chars), &codes, None)
}

pub fn paste_shortcut(shortcut: Shortcut) -> io::Result<()> {
    // XWayland uses the physical V key even when the virtual keymap assigns it elsewhere.
    let modifiers = match shortcut {
        Shortcut::CtrlShiftV => 5,
        Shortcut::CtrlV => 4,
    };
    send_keys(keymap(&[]), &[47], Some(modifiers))
}

fn send_keys(map: String, codes: &[u32], modifiers: Option<u32>) -> io::Result<()> {
    let mut s = Session::new()?;
    let seat = s.bind::<WlSeat>(1)?;
    let keyboard = s
        .keyboard_manager()?
        .create_virtual_keyboard(&seat, &s.queue.handle(), ());
    s.end = Instant::now() + Duration::from_secs(10);
    let mut file = File::from(rustix::fs::memfd_create(
        "layout-switcher",
        rustix::fs::MemfdFlags::CLOEXEC,
    )?);
    file.write_all(map.as_bytes())?;
    keyboard.keymap(1, file.as_fd(), map.len() as u32);
    s.sync()?;
    if let Some(mask) = modifiers {
        keyboard.modifiers(mask, 0, 0, 0);
    }
    for batch in codes.chunks(128) {
        for &code in batch {
            keyboard.key(0, code, 1);
            keyboard.key(0, code, 0);
        }
        s.sync()?;
    }
    if modifiers.is_some() {
        keyboard.modifiers(0, 0, 0, 0);
    }
    keyboard.destroy();
    s.sync()
}

pub fn doctor() -> io::Result<()> {
    let s = Session::new()?;
    s.bind::<WlSeat>(1)?;
    let read = s.bind::<ext::Control>(1).is_ok() || s.bind::<wlr::Control>(2).is_ok();
    let input = s.bind::<Manager>(1).is_ok();
    println!("Native primary selection = {read}, virtual keyboard = {input}");
    if !read || !input {
        return Err(io::Error::other("missing Wayland protocols"));
    }
    Ok(())
}

fn send(mut file: File, mut bytes: &[u8]) -> io::Result<()> {
    use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
    fcntl_setfl(&file, fcntl_getfl(&file)? | OFlags::NONBLOCK)?;
    let end = Instant::now() + Duration::from_secs(2);
    while !bytes.is_empty() {
        wait(&file, end, PollFlags::OUT)?;
        match file.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

// A Wayland clipboard owner must serve requests until another client replaces it.
fn own(
    clip: Clip,
    completed: Option<SyncSender<(Instant, String)>>,
) -> io::Result<std::thread::JoinHandle<()>> {
    let mut s = Session::new()?;
    s.state.completed = completed;
    let seat = s.bind::<WlSeat>(1)?;
    if let Ok(manager) = s.bind::<ext::Control>(1) {
        ext::own(&s, manager, &seat, clip)
    } else {
        wlr::own(&s, s.bind::<wlr::Control>(2)?, &seat, clip)
    }
    s.sync()?;
    std::thread::Builder::new().spawn(move || {
        while !s.state.cancelled && s.queue.blocking_dispatch(&mut s.state).is_ok() {}
    })
}

pub fn replace_clipboard(expected: &str, text: String, limit: usize) -> io::Result<()> {
    if text.len() > limit || read(limit, false)? != expected {
        return Err(io::Error::other(
            "converted text too large or clipboard changed",
        ));
    }
    own(Clip::Text(text), None)?;
    Ok(())
}

pub fn check_paste_support() -> io::Result<()> {
    Session::new()?.keyboard_manager()?;
    Ok(())
}

pub fn paste(
    text: &str,
    limit: usize,
    delay: Duration,
    shortcut: Shortcut,
    xwayland: bool,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let saved = save_clipboard(data_session()?, limit)?;
    if matches!(saved, Some(Clip::Png(_) | Clip::Rich(_))) {
        check()?;
    }
    let (tx, completed) = mpsc::sync_channel(16);
    let owner = own(Clip::Text(text.to_owned()), Some(tx))?;
    std::thread::sleep(delay);
    let unchanged = || {
        !owner.is_finished()
            && read(limit.max(text.len()), false).is_ok_and(|data| data == text)
            && !owner.is_finished()
    };
    if !unchanged() {
        return Err(io::Error::other("clipboard changed before paste"));
    }
    let result = check().and_then(|_| {
        let start = Instant::now();
        paste_shortcut(shortcut)?;
        // Ignore our own read and clipboard managers fetching plain text before the X11 bridge.
        let deadline = start + Duration::from_secs(3);
        while let Ok((when, mime)) =
            completed.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            if when >= start && (!xwayland || mime == "UTF8_STRING") {
                break;
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        let grace = if xwayland {
            Duration::from_millis(45)
        } else {
            delay.saturating_sub(start.elapsed())
        };
        std::thread::sleep(grace);
        Ok(())
    });
    if unchanged() {
        if let Some(saved) = saved {
            own(saved, None)?;
        } else {
            let mut s = Session::new()?;
            let seat = s.bind::<WlSeat>(1)?;
            let q = s.queue.handle();
            if !owner.is_finished() {
                if let Ok(manager) = s.bind::<ext::Control>(1) {
                    manager.get_data_device(&seat, &q, ()).set_selection(None);
                } else {
                    s.bind::<wlr::Control>(2)?
                        .get_data_device(&seat, &q, ())
                        .set_selection(None);
                }
                s.sync()?;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::can_restore_as_png;

    #[test]
    fn png_can_replace_image_aliases_but_not_other_clipboard_data() {
        let mut types = [
            "image/png",
            "image/x-MS-bmp",
            "application/x-qt-image",
            "image/jpeg",
            "application/ico",
            "text/ico",
            "SAVE_TARGETS",
        ]
        .map(String::from)
        .to_vec();
        assert!(can_restore_as_png(&types));
        types.push("text/html".into());
        assert!(!can_restore_as_png(&types));
        types.pop();
        types.remove(0);
        assert!(!can_restore_as_png(&types));
    }
}
