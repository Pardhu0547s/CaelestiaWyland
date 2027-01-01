//! Runs the Caelestia shell (Quickshell) on GNOME Wayland.
//!
//! GNOME has neither wlr-layer-shell nor Hyprland's IPC. This program
//! - sits between Quickshell and mutter as a Wayland proxy, turning layer surfaces
//!   into ordinary toplevels that the companion GNOME extension positions,
//! - answers Hyprland's IPC protocol from state reported by the extension.
//!
//! It is started by the extension and talks to it with JSON lines on stdin/stdout.
//! Invoked under the name `hyprctl`, it is a minimal IPC client instead.

mod hypr;
mod layers;
mod lock;
mod proxy;

use hypr::Hypr;
use layers::Layers;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::rc::Rc;
use std::time::{Duration, Instant};
use wl_proxy::baseline::Baseline;
use wl_proxy::client::ClientHandler;
use wl_proxy::protocols::hyprland_focus_grab_v1::hyprland_focus_grab_v1::HyprlandFocusGrabV1;
use wl_proxy::protocols::hyprland_global_shortcuts_v1::hyprland_global_shortcut_v1::HyprlandGlobalShortcutV1;
use wl_proxy::state::State;

/// State shared by the Wayland handlers and the main loop.
#[derive(Default)]
pub struct Ctx {
    pub layers: Layers,
    pub grabs: Vec<Rc<HyprlandFocusGrabV1>>,
    pub shortcuts: HashMap<String, Rc<HyprlandGlobalShortcutV1>>,
    pub lock: lock::LockState,
    pub client_gone: bool,
}
pub type Shared = Rc<RefCell<Ctx>>;

/// Sends one message to the extension.
pub fn to_extension(msg: &Value) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{msg}").and_then(|_| out.flush()).is_err() {
        // The extension is gone, and so is our reason to run.
        std::process::exit(0);
    }
}

/// Set for the shell itself, not for the apps started from it.
const PRIVATE_ENV: &str = "WAYLAND_SOCKET,HYPRLAND_INSTANCE_SIGNATURE,QT_QPA_PLATFORM,\
                           QS_DISABLE_CRASH_HANDLER,QML_IMPORT_PATH,QS_PRIVATE_ENV";

struct Gone(Shared);
impl ClientHandler for Gone {
    fn disconnected(self: Box<Self>) {
        self.0.borrow_mut().client_gone = true;
    }
}

pub fn press(ctx: &Ctx, name: &str) {
    let Some(s) = ctx.shortcuts.get(name) else {
        eprintln!("shortcut {name} is not registered");
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let (hi, lo, ns) = ((now.as_secs() >> 32) as u32, now.as_secs() as u32, now.subsec_nanos());
    s.send_pressed(hi, lo, ns);
    s.send_released(hi, lo, ns);
}

/// Shortcuts waiting until the shell knows which monitor is focused. Events and shortcuts
/// use different sockets, so a shortcut could otherwise act on the previous monitor.
type Presses = Vec<(String, Instant)>;
const MAX_PRESS_DELAY: Duration = Duration::from_millis(100);

fn deliver_presses(waiting: &mut Presses, ctx: &Shared, hypr: &Hypr) {
    if waiting.first().is_some_and(|(_, since)| !hypr.focus_unseen() || since.elapsed() >= MAX_PRESS_DELAY) {
        waiting.drain(..).for_each(|(name, _)| press(&ctx.borrow(), &name));
    }
}

fn handle_message(msg: &Value, ctx: &Shared, hypr: &mut Hypr, waiting: &mut Presses) {
    match msg["t"].as_str() {
        Some("state") => {
            ctx.borrow_mut().layers.set_monitors(&msg["monitors"]);
            layers::relayout(ctx);
            ctx.borrow_mut().arrange_locks();
            hypr.update(msg);
        }
        Some("press") => waiting.push((msg["name"].as_str().unwrap_or_default().into(), Instant::now())),
        Some("keyboard") => {
            // Caps/num lock and layout changes
            hypr.set_keyboard(&msg["kb"]);
        }
        Some("locked") => ctx.borrow_mut().shield_up(),
        Some("unlocked") => ctx.borrow_mut().shield_down(msg["refused"] == true),
        Some("input") => match serde_json::from_value(msg.clone()) {
            Ok(input) => ctx.borrow_mut().lock_input(input),
            // Without the message, which holds what was typed
            Err(_) => eprintln!("bad input message"),
        },
        Some("answer") => hypr.answer(msg),
        Some("cleared") => {
            let grabs = ctx.borrow().grabs.clone();
            grabs.iter().for_each(|g| g.send_cleared());
        }
        other => eprintln!("unknown message {other:?}"),
    }
}

fn spawn_shell(socket: RawFd) -> std::io::Result<Child> {
    let cmd: Vec<String> = std::env::args().skip(1).collect();
    let (prog, args) = cmd.split_first().expect("usage: caelestia-gnome-bridge COMMAND [ARGS..]");
    let mut c = Command::new(prog);
    // Quickshell hides the variables in QS_PRIVATE_ENV from the apps it starts, so those
    // talk to GNOME directly through the unchanged WAYLAND_DISPLAY.
    c.args(args)
        .env("WAYLAND_SOCKET", socket.to_string())
        .env("HYPRLAND_INSTANCE_SIGNATURE", hypr::INSTANCE)
        .env("QT_QPA_PLATFORM", "wayland")
        // The settings have a close button of their own
        .env("QT_WAYLAND_DISABLE_WINDOWDECORATION", "1")
        .env("QS_DISABLE_CRASH_HANDLER", "1")
        .env("QS_PRIVATE_ENV", PRIVATE_ENV)
        .stdin(std::process::Stdio::null())
        // stdout is the channel to the extension
        .stdout(std::io::stderr());
    unsafe {
        c.pre_exec(move || {
            libc::fcntl(socket, libc::F_SETFD, 0);
            // Never outlive the bridge
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    c.spawn()
}

fn main() {
    let mut args = std::env::args();
    if args.next().is_some_and(|a| a.ends_with("hyprctl")) {
        std::process::exit(hypr::hyprctl(args.collect()));
    }

    let ctx = Shared::default();
    let mut hypr = Hypr::new().expect("could not create the IPC sockets");
    let state = State::builder(Baseline::ALL_OF_THEM).build().expect("no Wayland compositor");
    let mut child: Option<Child> = None;
    let mut inbuf: Vec<u8> = Vec::new();
    let mut waiting = Presses::new();

    loop {
        if let Err(e) = state.before_poll() {
            eprintln!("Wayland connection failed: {e:?}");
            break;
        }
        let mut fds = vec![state.poll_fd().as_raw_fd(), 0];
        fds.extend(hypr.fds());
        let mut pfds: Vec<libc::pollfd> = fds
            .iter()
            .map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 })
            .collect();
        if unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as _, if waiting.is_empty() { 1000 } else { 10 }) } < 0 {
            continue; // EINTR
        }

        if let Err(e) = state.dispatch_available() {
            eprintln!("Wayland dispatch failed: {e:?}");
            break;
        }
        if pfds[1].revents != 0 {
            let mut buf = [0u8; 65536];
            match std::io::stdin().lock().read(&mut buf) {
                Ok(0) | Err(_) => break, // extension went away
                Ok(n) => inbuf.extend_from_slice(&buf[..n]),
            }
            while let Some(i) = inbuf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = inbuf.drain(..=i).collect();
                match serde_json::from_slice(&line) {
                    Ok(msg) => handle_message(&msg, &ctx, &mut hypr, &mut waiting),
                    Err(e) => eprintln!("bad message: {e}"),
                }
            }
            // Start the shell only once monitors and workspaces are known
            if child.is_none() && hypr.ready() {
                let (client, fd) = state.connect().expect("could not create the shell's connection");
                client.set_handler(Gone(ctx.clone()));
                client.display().set_handler(proxy::Display(ctx.clone()));
                child = Some(spawn_shell(fd.as_raw_fd()).expect("could not start the shell"));
            }
        }
        hypr.serve(&pfds[2..]);
        deliver_presses(&mut waiting, &ctx, &hypr);

        if let Some(c) = &mut child {
            if let Ok(Some(status)) = c.try_wait() {
                eprintln!("shell exited: {status}");
                child = None;
                break;
            }
            if ctx.borrow().client_gone {
                eprintln!("shell closed its Wayland connection");
                break;
            }
        }
    }

    if let Some(mut c) = child {
        unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
        for _ in 0..30 {
            if matches!(c.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = c.kill();
        let _ = c.wait();
    }
    hypr.cleanup();
    to_extension(&json!({"t": "bye"}));
}
