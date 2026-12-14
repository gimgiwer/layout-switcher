use crate::{
    config::{self, Config},
    layout::LayoutRegistry,
    Error,
};
use std::{
    env,
    fs::{File, TryLockError},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    path::PathBuf,
};

pub fn lock_path() -> Result<PathBuf, Error> {
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .or_else(config::config_dir)
        .ok_or("no runtime or config directory")?;
    if env::var_os("XDG_RUNTIME_DIR").is_none() {
        std::fs::create_dir_all(&runtime)?;
    }
    let mut hash = DefaultHasher::new();
    runtime
        .join(env::var_os("WAYLAND_DISPLAY").ok_or("WAYLAND_DISPLAY is not set")?)
        .hash(&mut hash);
    Ok(runtime.join(format!("layout-switcher-{:x}.lock", hash.finish())))
}

pub fn lock() -> Result<File, Error> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path()?)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => {
            eprintln!("layout-switcher is already running on this display");
            std::process::exit(73)
        }
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

fn convert(from: &str, to: &str) -> Result<(), Error> {
    let limit = Config::parse(&Config::read(false)?)?
        .tuning
        .max_selection_bytes;
    let mut registry = LayoutRegistry::load();
    for id in [from, to] {
        if !registry.ensure(id) {
            return Err(format!("unknown layout {id:?}").into());
        }
    }
    let mut text = String::new();
    io::stdin()
        .lock()
        .take(limit.saturating_add(1) as u64)
        .read_to_string(&mut text)?;
    if text.len() > limit {
        return Err("input exceeds max_selection_bytes".into());
    }
    let result = registry
        .translate_between(&text, from, to)
        .ok_or("conversion failed")?;
    io::stdout().lock().write_all(result.as_bytes())?;
    Ok(())
}

pub enum Mode {
    Daemon,
    Once,
    Done,
}

pub fn run() -> Result<Mode, Error> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let args: Vec<_> = args.iter().map(|s| s.to_str().unwrap_or("")).collect();
    match args.as_slice() {
        [] => return Ok(Mode::Daemon),
        ["--once"] => return Ok(Mode::Once),
        ["--status"] => crate::control::send(b's')?,
        ["--selection"] => crate::control::send(b'x')?,
        ["--collapse"] => crate::control::send(b'f')?,
        ["--line"] => crate::control::send(b'l')?,
        ["--clipboard"] => crate::control::send(b'c')?,
        ["--word"] => crate::control::send(b'w')?,
        ["--undo"] => crate::control::send(b'u')?,
        ["--convert", from, to] => convert(from, to)?,
        ["--list-layouts"] => {
            let mut out = io::stdout().lock();
            for id in LayoutRegistry::load().available() {
                writeln!(out, "{id}")?;
            }
        }
        ["--check-config"] => {
            let raw = Config::read(false)?;
            let (config, _) = crate::settings(&raw, true)?;
            println!("OK {}", config.layouts.join(", "));
        }
        ["--doctor"] => crate::doctor()?,
        ["--version" | "-V"] => println!("layout-switcher {}", env!("CARGO_PKG_VERSION")),
        ["--help" | "-h"] => {
            println!("layout-switcher [--once | --selection | --collapse | --line | --clipboard | --status | --word | --undo | --convert FROM TO | --list-layouts | --check-config | --doctor | --version | --help]");
            println!("Daemon commands: --selection, --collapse (fold newlines), --word, --line, --clipboard (text only, no paste), --undo, --status.");
            println!(
                "USR1 converts the selection, USR2 also folds newlines, HUP reloads settings."
            );
        }
        _ => {
            eprintln!("Unknown arguments. Try --help");
            std::process::exit(2)
        }
    }
    Ok(Mode::Done)
}
