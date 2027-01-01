//! Runs Quickshell with the Caelestia configuration inside a GNOME Wayland session.
//!
//! Three connections meet here: the Wayland connection of the shell (proxied so that
//! layer-shell exists), the Hyprland IPC sockets the shell queries, and a socket served by
//! the companion GNOME Shell extension, which owns everything only the compositor can do.

mod hypr;
mod layout;
mod lock;
mod preview;
mod wayland;

use {
    hypr::{Action, Desktop},
    rustix::event::{PollFd, PollFlags, Timespec, poll},
    serde::Deserialize,
    std::{
        cell::RefCell,
        env, fs,
        io::{ErrorKind, Read, Write},
        os::{
            fd::{AsRawFd, OwnedFd},
            unix::{
                fs::DirBuilderExt,
                net::{UnixListener, UnixStream},
                process::{CommandExt, ExitStatusExt},
            },
        },
        path::{Path, PathBuf},
        process::{Child, Command, ExitCode},
        rc::Rc,
        time::{Duration, Instant},
    },
    wayland::{Ctx, Display, Shared},
    wl_proxy::{baseline::Baseline, state::State},
};

type Error = Box<dyn std::error::Error>;

const USAGE: &str = "usage: caelestia-gnome-bridge [--] COMMAND [ARGS...]";

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp(None)
        .init();
    let mut args: Vec<String> = env::args().collect();
    let name = args.remove(0);
    let res = if Path::new(&name).file_name().is_some_and(|n| n == "hyprctl") {
        hyprctl(&args)
    } else {
        if args.first().is_some_and(|a| a == "--") {
            args.remove(0);
        }
        if args.is_empty() || args[0].starts_with('-') {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
        run(&args)
    };
    res.unwrap_or_else(|e| {
        log::error!("{e}");
        ExitCode::FAILURE
    })
}

fn runtime_dir() -> Result<PathBuf, Error> {
    Ok(env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?.into())
}

/// Stand-in for the `hyprctl` commands the shell runs.
fn hyprctl(args: &[String]) -> Result<ExitCode, Error> {
    let his = env::var("HYPRLAND_INSTANCE_SIGNATURE")?;
    let json = args.iter().any(|a| a == "-j");
    let words: Vec<&str> = args.iter().map(|a| a.as_str()).filter(|a| *a != "-j").collect();
    let request = match words.split_first() {
        Some((&"--batch", rest)) => format!("[[BATCH]]{}", rest.join(" ")),
        _ => format!("{}{}", if json { "j/" } else { "" }, words.join(" ")),
    };
    let mut sock = UnixStream::connect(runtime_dir()?.join("hypr").join(his).join(".socket.sock"))?;
    sock.write_all(request.as_bytes())?;
    let mut reply = String::new();
    sock.read_to_string(&mut reply)?;
    println!("{reply}");
    Ok(ExitCode::SUCCESS)
}

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
enum FromExtension {
    State(Desktop),
    Shortcut { name: String, pressed: bool },
    GrabCleared,
    Captured(preview::Captured),
    /// Arguments for `caelestia`. The extension does not know where that is.
    Run { args: Vec<String> },
    Locked,
    Unlocked {
        #[serde(default)]
        refused: bool,
    },
    Input(lock::Input),
    /// The user turned the extension off, as opposed to GNOME locking the screen.
    Quit,
}

/// GNOME restarts extensions at once while it locks. One that stays away was turned off, but
/// its message about that got lost, for example because this program was just reconnecting.
const GONE_AFTER: Duration = Duration::from_secs(3);

/// Connection to the extension, re-established when GNOME restarts the extension.
struct Extension {
    path: PathBuf,
    stream: Option<UnixStream>,
    input: Vec<u8>,
    output: Vec<u8>,
    retry: Instant,
}

impl Extension {
    fn try_connect(&mut self) -> bool {
        if self.stream.is_some() || Instant::now() < self.retry {
            return false;
        }
        self.retry = Instant::now() + Duration::from_millis(100);
        let Ok(stream) = UnixStream::connect(&self.path) else {
            return false;
        };
        if stream.set_nonblocking(true).is_err() {
            return false;
        }
        self.input.clear();
        self.output.clear();
        self.stream = Some(stream);
        true
    }

    fn flush(&mut self) {
        let Some(stream) = &mut self.stream else {
            return;
        };
        while !self.output.is_empty() {
            match stream.write(&self.output) {
                Ok(n) => drop(self.output.drain(..n)),
                Err(e) if e.kind() == ErrorKind::WouldBlock => return,
                // Closed, but its last message may still be waiting for `receive`.
                Err(_) => return self.output.clear(),
            }
        }
    }

    fn receive(&mut self) -> Vec<FromExtension> {
        let Some(stream) = &mut self.stream else {
            return vec![];
        };
        let mut buf = [0; 65536];
        loop {
            match stream.read(&mut buf) {
                Ok(0) => {
                    self.stream = None;
                    break;
                }
                Ok(n) => self.input.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    self.stream = None;
                    break;
                }
            }
        }
        let Some(end) = self.input.iter().rposition(|b| *b == b'\n') else {
            return vec![];
        };
        let lines: Vec<u8> = self.input.drain(..=end).collect();
        lines
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .filter_map(|l| {
                serde_json::from_slice(l)
                    .inspect_err(|e| log::warn!("bad message from extension: {e}"))
                    .ok()
            })
            .collect()
    }
}

fn stop(shell: &mut Child) -> Result<ExitCode, Error> {
    rustix::process::kill_process(
        rustix::process::Pid::from_child(shell),
        rustix::process::Signal::TERM,
    )?;
    shell.wait()?;
    Ok(ExitCode::SUCCESS)
}

/// The two sockets Hyprland clients expect in `$XDG_RUNTIME_DIR/hypr/<signature>`.
struct HyprSockets {
    dir: PathBuf,
    signature: String,
    requests: UnixListener,
    events: UnixListener,
    listeners: Vec<UnixStream>,
}

impl HyprSockets {
    fn new() -> Result<Self, Error> {
        const PREFIX: &str = "caelestia-gnome-";
        let signature = format!("{PREFIX}{}", std::process::id());
        let parent = runtime_dir()?.join("hypr");
        // Remove what killed instances, possibly with our own pid, left behind.
        for entry in fs::read_dir(&parent).into_iter().flatten().flatten() {
            let name = entry.file_name();
            if let Some(pid) = name.to_str().and_then(|n| n.strip_prefix(PREFIX))
                && (name == *signature || !Path::new("/proc").join(pid).exists())
            {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let dir = parent.join(&signature);
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let bind = |name| -> Result<UnixListener, Error> {
            let l = UnixListener::bind(dir.join(name))?;
            l.set_nonblocking(true)?;
            Ok(l)
        };
        Ok(Self {
            requests: bind(".socket.sock")?,
            events: bind(".socket2.sock")?,
            listeners: vec![],
            signature,
            dir,
        })
    }

    fn accept_requests(&self, ctx: &Ctx) {
        while let Ok((mut sock, _)) = self.requests.accept() {
            if let Err(e) = answer(&mut sock, ctx) {
                log::debug!("ipc request failed: {e}");
            }
        }
    }

    /// The greeting tells a listener what may have changed after it asked, but before it
    /// connected: the shell does both while its bar appears, which hides GNOME's panel.
    fn accept_listeners(&mut self, greeting: &str) {
        while let Ok((mut sock, _)) = self.events.accept() {
            if sock.set_nonblocking(true).is_ok() && writeln!(sock, "{greeting}").is_ok() {
                self.listeners.push(sock);
            }
        }
    }

    fn broadcast(&mut self, events: &[String]) {
        if events.is_empty() {
            return;
        }
        log::debug!("events: {events:?}");
        let data = events.join("\n") + "\n";
        self.listeners.retain_mut(|l| l.write_all(data.as_bytes()).is_ok());
    }
}

impl Drop for HyprSockets {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Clients send their whole request right after connecting, so a short blocking read is
/// enough; the timeout keeps a stuck client from stalling the shell.
fn answer(sock: &mut UnixStream, ctx: &Ctx) -> std::io::Result<()> {
    sock.set_nonblocking(false)?;
    sock.set_read_timeout(Some(Duration::from_millis(100)))?;
    sock.set_write_timeout(Some(Duration::from_millis(100)))?;
    let mut buf = vec![0; 65536];
    let n = sock.read(&mut buf)?;
    let request = String::from_utf8_lossy(&buf[..n]);
    let (reply, actions) = ctx.borrow().desktop.request(&request);
    log::debug!("ipc: {request}");
    for action in actions {
        match action {
            Action::Extension(msg) => ctx.borrow_mut().outbox.push(msg),
            Action::Shortcut(name) => {
                let ctx = ctx.borrow();
                if ctx.shortcut(&name, true) {
                    ctx.shortcut(&name, false);
                }
            }
        }
    }
    sock.write_all(reply.as_bytes())
}

fn spawn(args: &[String], display: OwnedFd, signature: &str) -> Result<Child, Error> {
    let fd = display.as_raw_fd();
    let parent = rustix::process::getpid();
    let mut cmd = Command::new(&args[0]);
    // WAYLAND_SOCKET is consumed by the first connection. Quickshell is patched to keep it from
    // applications, which inherit WAYLAND_DISPLAY and talk to GNOME directly.
    cmd.args(&args[1..])
        .env("WAYLAND_SOCKET", fd.to_string())
        .env("HYPRLAND_INSTANCE_SIGNATURE", signature);
    unsafe {
        cmd.pre_exec(move || {
            use std::os::fd::BorrowedFd;
            rustix::io::fcntl_setfd(BorrowedFd::borrow_raw(fd), rustix::io::FdFlags::empty())?;
            rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM))?;
            if rustix::process::getppid() != Some(parent) {
                return Err(std::io::Error::other("bridge exited"));
            }
            Ok(())
        });
    }
    Ok(cmd.spawn().map_err(|e| format!("could not start {}: {e}", args[0]))?)
}

fn run(args: &[String]) -> Result<ExitCode, Error> {
    // A second instance would take the extension away from the first, and the other way
    // round, forever. The lock goes away with this process.
    let lock = fs::File::create(runtime_dir()?.join("caelestia-gnome.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Err("Caelestia is already running".into()),
        Err(fs::TryLockError::Error(e)) => return Err(e.into()),
    }
    let ctx: Ctx = Rc::new(RefCell::new(Shared::default()));
    let mut ipc = HyprSockets::new()?;
    let mut ext = Extension {
        path: runtime_dir()?.join("caelestia-gnome.sock"),
        stream: None,
        input: vec![],
        output: vec![],
        retry: Instant::now(),
    };
    let mut wl: Option<(Rc<State>, Child)> = None;
    let started = Instant::now();
    let mut warned = false;
    let mut last_connected = Instant::now();

    loop {
        if let Some((_, child)) = &mut wl
            && let Some(status) = child.try_wait()?
        {
            log::info!("shell exited: {status}");
            let code = status.code().or(status.signal().map(|s| 128 + s)).unwrap_or(1);
            return Ok(ExitCode::from(code as u8));
        }

        if ext.try_connect() {
            log::info!("connected to the GNOME extension");
            ctx.borrow_mut().resync();
        }
        if ext.stream.is_some() {
            last_connected = Instant::now();
        } else if let Some((_, child)) = &mut wl
            && last_connected.elapsed() >= GONE_AFTER
        {
            log::info!("the extension is gone, stopping the shell");
            return stop(child);
        }
        if ext.stream.is_none() && wl.is_none() && !warned && started.elapsed().as_secs() >= 3 {
            warned = true;
            log::warn!("waiting for the Caelestia GNOME extension; is it enabled?");
        }
        for msg in std::mem::take(&mut ctx.borrow_mut().outbox) {
            if ext.stream.is_some() {
                ext.output.extend_from_slice(msg.to_string().as_bytes());
                ext.output.push(b'\n');
            }
        }
        ext.flush();
        if let Some((state, _)) = &wl {
            state.before_poll()?;
        }

        // Fixed order: requests, events, extension, wayland.
        let mut fds = vec![
            PollFd::new(&ipc.requests, PollFlags::IN),
            PollFd::new(&ipc.events, PollFlags::IN),
        ];
        if let Some(s) = &ext.stream {
            let out = if ext.output.is_empty() { PollFlags::empty() } else { PollFlags::OUT };
            fds.push(PollFd::new(s, PollFlags::IN | out));
        }
        if let Some((state, _)) = &wl {
            fds.push(PollFd::new(state.poll_fd(), PollFlags::IN));
        }
        // The timeout covers child exit and reconnecting to the extension.
        // GNOME restarts extensions while it locks, so an existing shell reconnects fast.
        let wait = if wl.is_some() && ext.stream.is_none() { 100_000_000 } else { 500_000_000 };
        let timeout = Timespec { tv_sec: 0, tv_nsec: wait };
        match poll(&mut fds, Some(&timeout)) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
        drop(fds);

        for msg in ext.receive() {
            match msg {
                FromExtension::State(desktop) => {
                    let events = desktop.events_since(&ctx.borrow().desktop);
                    let relayout = {
                        let c = ctx.borrow();
                        c.desktop.monitors != desktop.monitors
                    };
                    {
                        let ctx = &mut *ctx.borrow_mut();
                        ctx.desktop = desktop;
                        ctx.previews.sync(&ctx.desktop.windows);
                    }
                    ipc.broadcast(&events);
                    if relayout {
                        ctx.borrow_mut().arrange();
                    }
                }
                FromExtension::Shortcut { name, pressed } => {
                    ctx.borrow().shortcut(&name, pressed);
                }
                FromExtension::Captured(reply) => {
                    ctx.borrow_mut().previews.captured(reply, &runtime_dir()?);
                }
                FromExtension::Run { args } => {
                    let started = Command::new("caelestia")
                        .args(&args)
                        .env("HYPRLAND_INSTANCE_SIGNATURE", &ipc.signature)
                        .stdin(std::process::Stdio::null())
                        .spawn();
                    match started {
                        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
                        Err(e) => log::warn!("could not run caelestia {args:?}: {e}"),
                    }
                }
                FromExtension::Locked => ctx.borrow_mut().shield_up(),
                FromExtension::Unlocked { refused } => ctx.borrow_mut().shield_down(refused),
                FromExtension::Input(input) => ctx.borrow_mut().lock_input(input),
                FromExtension::GrabCleared => ctx.borrow_mut().clear_grabs(),
                FromExtension::Quit => {
                    log::info!("extension disabled, stopping the shell");
                    if let Some((_, child)) = &mut wl {
                        return stop(child);
                    }
                    return Ok(ExitCode::SUCCESS);
                }
            }
        }
        // The shell reads monitors and workspaces on startup, so wait until they are known.
        if wl.is_none() && !ctx.borrow().desktop.monitors.is_empty() {
            let state = State::builder(Baseline::ALL_OF_THEM).build()?;
            let (client, fd) = state.connect()?;
            client.display().set_handler(Display(ctx.clone()));
            let child = spawn(args, fd, &ipc.signature)?;
            wl = Some((state, child));
        }
        ipc.accept_listeners(&ctx.borrow().desktop.panel_event());
        ipc.accept_requests(&ctx);
        if let Some((state, child)) = &mut wl
            && state.is_not_destroyed()
            && let Err(e) = state.dispatch_available()
        {
            let mut reason = e.to_string();
            let mut source = std::error::Error::source(&e);
            while let Some(e) = source {
                reason = format!("{reason}: {e}");
                source = e.source();
            }
            log::error!("wayland connection failed: {reason}");
            let _ = child.kill();
            child.wait()?;
            return Ok(ExitCode::FAILURE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quit_survives_a_failed_write() {
        let (stream, mut extension) = UnixStream::pair().unwrap();
        stream.set_nonblocking(true).unwrap();
        let mut ext = Extension {
            path: PathBuf::new(),
            stream: Some(stream),
            input: vec![],
            output: b"{}\n".to_vec(),
            retry: Instant::now(),
        };
        extension.write_all(b"{\"t\":\"quit\"}\n").unwrap();
        drop(extension);
        ext.flush();
        assert!(matches!(ext.receive()[..], [FromExtension::Quit]));
        assert!(ext.stream.is_none());
    }
}
