use crate::config::Shortcut;
use rustix::event::{poll, PollFd, PollFlags};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::AsFd,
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
    cancelled: bool,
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
                        device::Event::Selection { id } => Offer::replace(&mut s.clipboard, id.map(Offer::$kind)),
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
            impl Dispatch<source::$source, String> for State {
                fn event(s: &mut Self, _: &source::$source, event: source::Event, text: &String, _: &Connection, _: &QueueHandle<Self>) {
                    match event {
                        source::Event::Send { fd, .. } => {
                            if let Err(e) = send(File::from(fd), text.as_bytes()) {
                                eprintln!("clipboard transfer failed: {e}");
                            }
                        }
                        source::Event::Cancelled => s.cancelled = true,
                        _ => (),
                    }
                }
            }
            pub fn own(s: &Session, manager: Control, seat: &WlSeat, text: String) {
                let q = s.queue.handle();
                let device = manager.get_data_device(seat, &q, ());
                let source = manager.create_data_source(&q, text);
                for ty in ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"] {
                    source.offer(ty.to_owned());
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

fn mime(p: &impl Proxy, primary: bool) -> io::Result<String> {
    let formats = p.data::<Formats>().unwrap().lock().unwrap();
    if !primary
        && formats.iter().any(|ty| {
            !matches!(
                ty.to_ascii_lowercase().as_str(),
                "text/plain" | "text/plain;charset=utf-8" | "utf8_string" | "text" | "string"
            )
        })
    {
        return Err(io::Error::other("clipboard contains non-text formats"));
    }
    ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"]
        .iter()
        .find_map(|t| formats.iter().find(|s| s.eq_ignore_ascii_case(t)))
        .cloned()
        .ok_or_else(|| io::Error::other("selection has no text"))
}

pub fn read(limit: usize, primary: bool) -> io::Result<String> {
    let mut s = Session::new()?;
    let seat = s.bind::<WlSeat>(1)?;
    let q = s.queue.handle();
    if let Ok(manager) = s.bind::<ext::Control>(1) {
        manager.get_data_device(&seat, &q, ());
    } else {
        s.bind::<wlr::Control>(2)?.get_data_device(&seat, &q, ());
    }
    s.sync()?;
    let (read, write) = rustix::pipe::pipe()?;
    let offer = if primary {
        s.state.primary
    } else {
        s.state.clipboard
    };
    match offer.ok_or_else(|| io::Error::other("no selection"))? {
        Offer::Ext(p) => p.receive(mime(&p, primary)?, write.as_fd()),
        Offer::Wlr(p) => p.receive(mime(&p, primary)?, write.as_fd()),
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
    String::from_utf8(data).map_err(io::Error::other)
}

fn keymap(chars: &[char]) -> String {
    let mut codes = String::new();
    let mut symbols = String::new();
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

pub fn type_text(text: &str, shortcut: Option<Shortcut>) -> io::Result<()> {
    let mut s = Session::new()?;
    let seat = s.bind::<WlSeat>(1)?;
    let keyboard = s
        .keyboard_manager()?
        .create_virtual_keyboard(&seat, &s.queue.handle(), ());
    s.end = Instant::now() + Duration::from_secs(10);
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
    let map = keymap(&chars);
    let mut file = File::from(rustix::fs::memfd_create(
        "layout-switcher",
        rustix::fs::MemfdFlags::CLOEXEC,
    )?);
    file.write_all(map.as_bytes())?;
    keyboard.keymap(1, file.as_fd(), map.len() as u32);
    s.sync()?;
    if let Some(shortcut) = shortcut {
        keyboard.modifiers(
            match shortcut {
                Shortcut::CtrlShiftV => 5,
                Shortcut::CtrlV => 4,
            },
            0,
            0,
            0,
        );
    }
    for batch in codes.chunks(128) {
        for &code in batch {
            keyboard.key(0, code, 1);
            keyboard.key(0, code, 0);
        }
        s.sync()?;
    }
    if shortcut.is_some() {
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
fn own(text: String) -> io::Result<std::thread::JoinHandle<()>> {
    let mut s = Session::new()?;
    let seat = s.bind::<WlSeat>(1)?;
    if let Ok(manager) = s.bind::<ext::Control>(1) {
        ext::own(&s, manager, &seat, text)
    } else {
        wlr::own(&s, s.bind::<wlr::Control>(2)?, &seat, text)
    }
    s.sync()?;
    std::thread::Builder::new().spawn(move || {
        while !s.state.cancelled && s.queue.blocking_dispatch(&mut s.state).is_ok() {}
    })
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
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let saved = read(limit, false)?;
    let owner = own(text.to_owned())?;
    std::thread::sleep(delay);
    let unchanged = || {
        !owner.is_finished()
            && read(limit.max(text.len()), false).is_ok_and(|data| data == text)
            && !owner.is_finished()
    };
    if !unchanged() {
        return Err(io::Error::other("clipboard changed before paste"));
    }
    let result = check().and_then(|_| type_text("v", Some(shortcut)));
    std::thread::sleep(delay);
    if unchanged() {
        own(saved)?;
    }
    result
}
