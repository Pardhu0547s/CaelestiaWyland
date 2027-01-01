//! Caelestia's lock screen on top of GNOME's.
//!
//! GNOME does the locking: its shield holds the input grab and hides the windows. The
//! shell's lock surfaces are only drawn above GNOME's unlock dialog, and the input that
//! reaches the shield is passed on from here. If the shell goes away, the dialog is left.

use {
    crate::{Ctx, Shared, proxy::Output, to_extension},
    serde::Deserialize,
    serde_json::json,
    std::{collections::BTreeMap, os::fd::OwnedFd, rc::Rc},
    wl_proxy::{
        fixed::Fixed,
        object::{Object, ObjectCoreApi, ObjectUtils},
        protocols::{
            ext_session_lock_v1::{
                ext_session_lock_manager_v1::{
                    ExtSessionLockManagerV1, ExtSessionLockManagerV1Handler,
                },
                ext_session_lock_surface_v1::{
                    ExtSessionLockSurfaceV1, ExtSessionLockSurfaceV1Handler,
                },
                ext_session_lock_v1::{ExtSessionLockV1, ExtSessionLockV1Handler},
            },
            wayland::{
                wl_keyboard::{
                    WlKeyboard, WlKeyboardHandler, WlKeyboardKeyState, WlKeyboardKeymapFormat,
                },
                wl_output::WlOutput,
                wl_pointer::{WlPointer, WlPointerAxis, WlPointerButtonState, WlPointerHandler},
                wl_seat::{WlSeat, WlSeatHandler},
                wl_surface::WlSurface,
            },
            xdg_shell::{
                xdg_surface::{XdgSurface, XdgSurfaceHandler},
                xdg_toplevel::{XdgToplevel, XdgToplevelHandler},
                xdg_wm_base::XdgWmBase,
            },
        },
    },
};

#[derive(Default)]
pub struct LockState {
    /// GNOME's shield is up.
    shielded: bool,
    lock: Option<Lock>,
    keyboards: Vec<Rc<WlKeyboard>>,
    pointers: Vec<Rc<WlPointer>>,
    next_serial: u32,
}

struct Lock {
    object: Rc<ExtSessionLockV1>,
    /// The shell has been told that the session is locked.
    secure: bool,
    surfaces: BTreeMap<u64, LockSurface>,
    focus: Option<Rc<WlSurface>>,
    hover: Option<Rc<WlSurface>>,
    mods: Option<(u32, u32, u32, u32)>,
}

struct LockSurface {
    output: Option<String>,
    surface: Rc<WlSurface>,
    object: Rc<ExtSessionLockSurfaceV1>,
    xdg_surface: Rc<XdgSurface>,
    toplevel: Rc<XdgToplevel>,
    ready: bool,
    sent: Option<(i32, i32)>,
}

/// Input that arrived at GNOME's shield. Deliberately not `Debug`: it holds passwords.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Input {
    Focus { id: u64 },
    Key { code: u32, pressed: bool, #[serde(default)] repeated: bool, time: u32, mods: (u32, u32, u32, u32) },
    Motion { id: u64, x: f64, y: f64, time: u32 },
    Button { code: u32, pressed: bool, time: u32 },
    Scroll { dx: f64, dy: f64, time: u32 },
}

impl Ctx {
    fn serial(&mut self) -> u32 {
        self.lock.next_serial = (self.lock.next_serial + 1) & 0x0fff_ffff;
        self.lock.next_serial
    }

    /// GNOME locked, for whatever reason.
    pub fn shield_up(&mut self) {
        self.lock.shielded = true;
        // Not there when the user turned Caelestia's lock screen off.
        let enabled = self.shortcuts.contains_key("lock");
        match &mut self.lock.lock {
            Some(lock) if !lock.secure => {
                lock.secure = true;
                lock.object.send_locked();
                self.arrange_locks();
            }
            Some(_) => {}
            None if enabled => crate::press(self, "lock"),
            None => {}
        }
    }

    /// GNOME unlocked, or refused to lock.
    pub fn shield_down(&mut self, refused: bool) {
        self.lock.shielded = false;
        if self.lock.lock.as_ref().is_some_and(|l| l.secure || refused) {
            self.leave();
            // The shell answers by destroying the lock.
            self.lock.lock.as_ref().unwrap().object.send_finished();
        }
    }

    /// Lock surfaces cover their monitor. They are configured only once GNOME has locked,
    /// so that they never show up in the unlocked session.
    pub fn arrange_locks(&mut self) {
        let Some(lock) = self.lock.lock.as_mut().filter(|l| l.secure) else {
            return;
        };
        for (index, monitor) in self.layers.monitors.iter().enumerate() {
            let size = (monitor.rect.w, monitor.rect.h);
            for (id, s) in lock.surfaces.iter_mut().filter(|(_, s)| s.output.as_ref() == Some(&monitor.name)) {
                if s.ready && s.sent != Some(size) {
                    s.sent = Some(size);
                    s.toplevel.send_set_min_size(size.0, size.1);
                    s.toplevel.send_set_max_size(size.0, size.1);
                    self.lock.next_serial = (self.lock.next_serial + 1) & 0x0fff_ffff;
                    s.object.send_configure(self.lock.next_serial, size.0 as u32, size.1 as u32);
                }
                to_extension(&json!({"t": "layer", "id": id, "ns": "caelestia-lock", "monitor": index,
                    "lock": true, "layer": 0, "keyboard": 0, "x": monitor.rect.x, "y": monitor.rect.y,
                    "w": size.0, "h": size.1}));
            }
        }
    }

    fn leave(&mut self) {
        let serial = self.serial();
        let LockState { lock, keyboards, .. } = &mut self.lock;
        if let Some(s) = lock.as_mut().and_then(|l| l.focus.take()) {
            keyboards.iter().for_each(|k| k.send_leave(serial, &s));
        }
        self.leave_pointer();
    }

    fn leave_pointer(&mut self) {
        let serial = self.serial();
        let LockState { lock, pointers, .. } = &mut self.lock;
        if let Some(s) = lock.as_mut().and_then(|l| l.hover.take()) {
            for p in pointers {
                p.send_leave(serial, &s);
                frame(p);
            }
        }
    }

    pub fn lock_input(&mut self, input: Input) {
        let serial = self.serial();
        let LockState { lock, keyboards, pointers, shielded, .. } = &mut self.lock;
        let Some(lock) = lock.as_mut().filter(|l| l.secure && *shielded) else {
            return;
        };
        let surface = |id: u64| lock.surfaces.get(&id).map(|s| s.surface.clone());
        match input {
            Input::Focus { id } => {
                let new = surface(id);
                for k in keyboards.iter() {
                    if let Some(old) = &lock.focus {
                        k.send_leave(serial, old);
                    }
                    if let Some(new) = &new {
                        k.send_enter(serial, new, &[]);
                        k.send_modifiers(serial, 0, 0, 0, 0);
                    }
                }
                lock.focus = new;
                lock.mods = None;
            }
            Input::Key { code, pressed, repeated, time, mods } => {
                if lock.focus.is_none() {
                    return;
                }
                let state = match (pressed, repeated) {
                    (true, true) => WlKeyboardKeyState::REPEATED,
                    (true, false) => WlKeyboardKeyState::PRESSED,
                    (false, _) => WlKeyboardKeyState::RELEASED,
                };
                for k in keyboards {
                    // Older clients repeat keys by themselves.
                    if repeated && k.version() < WlKeyboard::ENM__KEY_STATE_REPEATED__SINCE {
                        continue;
                    }
                    if lock.mods != Some(mods) {
                        k.send_modifiers(serial, mods.0, mods.1, mods.2, mods.3);
                    }
                    k.send_key(serial, time, code, state);
                }
                lock.mods = Some(mods);
            }
            Input::Motion { id, x, y, time } => {
                let Some(new) = surface(id) else {
                    return;
                };
                let (x, y) = (Fixed::from_f64_lossy(x), Fixed::from_f64_lossy(y));
                let same = lock.hover.as_ref().is_some_and(|h| Rc::ptr_eq(h, &new));
                for p in pointers {
                    if same {
                        p.send_motion(time, x, y);
                    } else {
                        if let Some(old) = &lock.hover {
                            p.send_leave(serial, old);
                        }
                        p.send_enter(serial, &new, x, y);
                    }
                    frame(p);
                }
                lock.hover = Some(new);
            }
            Input::Button { code, pressed, time } if lock.hover.is_some() => {
                let state = match pressed {
                    true => WlPointerButtonState::PRESSED,
                    false => WlPointerButtonState::RELEASED,
                };
                for p in pointers {
                    p.send_button(serial, time, code, state);
                    frame(p);
                }
            }
            Input::Scroll { dx, dy, time } if lock.hover.is_some() => {
                for p in pointers {
                    for (axis, d) in
                        [(WlPointerAxis::VERTICAL_SCROLL, dy), (WlPointerAxis::HORIZONTAL_SCROLL, dx)]
                    {
                        if d != 0.0 {
                            p.send_axis(time, axis, Fixed::from_f64_lossy(d));
                        }
                    }
                    frame(p);
                }
            }
            Input::Button { .. } | Input::Scroll { .. } => {}
        }
    }
}

fn frame(pointer: &WlPointer) {
    if pointer.version() >= WlPointer::MSG__FRAME__SINCE {
        pointer.send_frame();
    }
}

// --- Seat ---

pub struct Seat(pub Shared);

impl WlSeatHandler for Seat {
    fn handle_get_keyboard(&mut self, slf: &Rc<WlSeat>, id: &Rc<WlKeyboard>) {
        id.set_handler(Keyboard { ctx: self.0.clone(), ready: false });
        self.0.borrow_mut().lock.keyboards.push(id.clone());
        slf.send_get_keyboard(id);
    }

    fn handle_get_pointer(&mut self, slf: &Rc<WlSeat>, id: &Rc<WlPointer>) {
        id.set_handler(Pointer(self.0.clone()));
        let ctx = &mut *self.0.borrow_mut();
        // The next motion enters the surface again, on the new pointer too.
        ctx.leave_pointer();
        ctx.lock.pointers.push(id.clone());
        slf.send_get_pointer(id);
    }
}

struct Keyboard {
    ctx: Shared,
    ready: bool,
}

impl WlKeyboardHandler for Keyboard {
    fn handle_keymap(
        &mut self,
        slf: &Rc<WlKeyboard>,
        format: WlKeyboardKeymapFormat,
        fd: &Rc<OwnedFd>,
        size: u32,
    ) {
        slf.send_keymap(format, fd, size);
        if !self.ready {
            self.ready = true;
            // This one was plugged in while locked.
            let ctx = &mut *self.ctx.borrow_mut();
            let serial = ctx.serial();
            if let Some(s) = ctx.lock.lock.as_ref().and_then(|l| l.focus.as_ref()) {
                slf.send_enter(serial, s, &[]);
                slf.send_modifiers(serial, 0, 0, 0, 0);
            }
        }
    }

    fn handle_release(&mut self, slf: &Rc<WlKeyboard>) {
        self.ctx.borrow_mut().lock.keyboards.retain(|k| !Rc::ptr_eq(k, slf));
        slf.send_release();
    }
}

struct Pointer(Shared);

impl WlPointerHandler for Pointer {
    fn handle_release(&mut self, slf: &Rc<WlPointer>) {
        self.0.borrow_mut().lock.pointers.retain(|p| !Rc::ptr_eq(p, slf));
        slf.send_release();
    }
}

// --- Lock ---

pub struct LockManager {
    pub ctx: Shared,
    pub base: Rc<XdgWmBase>,
}

impl ExtSessionLockManagerV1Handler for LockManager {
    fn handle_lock(&mut self, _: &Rc<ExtSessionLockManagerV1>, id: &Rc<ExtSessionLockV1>) {
        id.set_handler(LockHandler { ctx: self.ctx.clone(), base: self.base.clone() });
        let ctx = &mut *self.ctx.borrow_mut();
        if ctx.lock.lock.is_some() {
            id.send_finished();
            return;
        }
        let secure = ctx.lock.shielded;
        ctx.lock.lock = Some(Lock {
            object: id.clone(),
            secure,
            surfaces: BTreeMap::new(),
            focus: None,
            hover: None,
            mods: None,
        });
        if secure {
            id.send_locked();
        } else {
            to_extension(&json!({"t": "lock"}));
        }
    }

    fn handle_destroy(&mut self, slf: &Rc<ExtSessionLockManagerV1>) {
        slf.delete_id();
    }
}

struct LockHandler {
    ctx: Shared,
    base: Rc<XdgWmBase>,
}

impl LockHandler {
    /// Returns whether the object was the current lock.
    fn end(&self, slf: &Rc<ExtSessionLockV1>) -> bool {
        let ctx = &mut *self.ctx.borrow_mut();
        let current = ctx.lock.lock.as_ref().is_some_and(|l| Rc::ptr_eq(&l.object, slf));
        if current {
            ctx.leave();
            for (id, s) in ctx.lock.lock.take().unwrap().surfaces {
                s.unmap(id);
            }
        }
        slf.delete_id();
        current
    }
}

impl ExtSessionLockV1Handler for LockHandler {
    fn handle_get_lock_surface(
        &mut self,
        slf: &Rc<ExtSessionLockV1>,
        id: &Rc<ExtSessionLockSurfaceV1>,
        surface: &Rc<WlSurface>,
        output: &Rc<WlOutput>,
    ) {
        id.set_handler(LockSurfaceHandler(self.ctx.clone()));
        let ctx = &mut *self.ctx.borrow_mut();
        let output = output.try_get_handler_ref::<Output>().ok().and_then(|o| o.name.clone());
        let layer_id = id.unique_id();
        let Some(lock) = &mut ctx.lock.lock else {
            return;
        };
        if !Rc::ptr_eq(&lock.object, slf) {
            return;
        }
        let xdg_surface = self.base.new_send_get_xdg_surface(surface);
        xdg_surface.set_handler(LockXdgSurface { ctx: self.ctx.clone(), id: layer_id });
        let toplevel = xdg_surface.new_send_get_toplevel();
        toplevel.set_handler(LockToplevel);
        toplevel.send_set_title(&format!("caelestia-layer:{layer_id}"));
        toplevel.send_set_app_id("caelestia-layer");
        // Unlike xdg_surface, lock surfaces need no commit before their first configure.
        surface.send_commit();
        lock.surfaces.insert(
            layer_id,
            LockSurface {
                output,
                surface: surface.clone(),
                object: id.clone(),
                xdg_surface,
                toplevel,
                ready: false,
                sent: None,
            },
        );
        ctx.arrange_locks();
    }

    /// The shell checked the password.
    fn handle_unlock_and_destroy(&mut self, slf: &Rc<ExtSessionLockV1>) {
        if self.end(slf) && self.ctx.borrow().lock.shielded {
            to_extension(&json!({"t": "unlock"}));
        }
    }

    /// Destroying without unlocking leaves GNOME locked.
    fn handle_destroy(&mut self, slf: &Rc<ExtSessionLockV1>) {
        self.end(slf);
    }
}

impl LockSurface {
    fn unmap(&self, id: u64) {
        self.toplevel.send_destroy();
        self.xdg_surface.send_destroy();
        self.toplevel.unset_handler();
        self.xdg_surface.unset_handler();
        to_extension(&json!({"t": "layer-gone", "id": id}));
    }
}

/// The size always follows the monitor, and Alt+F4 must not close the lock screen.
struct LockToplevel;
impl XdgToplevelHandler for LockToplevel {
    fn handle_configure(&mut self, _: &Rc<XdgToplevel>, _: i32, _: i32, _: &[u8]) {}
    fn handle_configure_bounds(&mut self, _: &Rc<XdgToplevel>, _: i32, _: i32) {}
    fn handle_wm_capabilities(&mut self, _: &Rc<XdgToplevel>, _: &[u8]) {}
    fn handle_close(&mut self, _: &Rc<XdgToplevel>) {}
}

struct LockXdgSurface {
    ctx: Shared,
    id: u64,
}

impl XdgSurfaceHandler for LockXdgSurface {
    fn handle_configure(&mut self, slf: &Rc<XdgSurface>, serial: u32) {
        slf.send_ack_configure(serial);
        let ctx = &mut *self.ctx.borrow_mut();
        if let Some(s) = ctx.lock.lock.as_mut().and_then(|l| l.surfaces.get_mut(&self.id))
            && !s.ready
        {
            s.ready = true;
            ctx.arrange_locks();
        }
    }
}

struct LockSurfaceHandler(Shared);

impl ExtSessionLockSurfaceV1Handler for LockSurfaceHandler {
    fn handle_ack_configure(&mut self, _: &Rc<ExtSessionLockSurfaceV1>, _: u32) {}

    fn handle_destroy(&mut self, slf: &Rc<ExtSessionLockSurfaceV1>) {
        let ctx = &mut *self.0.borrow_mut();
        if let Some(lock) = &mut ctx.lock.lock
            && let Some(id) =
                lock.surfaces.iter().find(|(_, s)| Rc::ptr_eq(&s.object, slf)).map(|(id, _)| *id)
        {
            let gone = lock.surfaces.remove(&id).unwrap();
            for held in [&mut lock.focus, &mut lock.hover] {
                held.take_if(|s| Rc::ptr_eq(s, &gone.surface));
            }
            gone.unmap(id);
        }
        slf.delete_id();
    }
}
