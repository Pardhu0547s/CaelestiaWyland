//! Caelestia's lock screen on top of GNOME's.
//!
//! GNOME does the locking: its shield holds the input grab and hides the windows. The
//! shell's lock surfaces are only drawn above GNOME's unlock dialog, and the input that
//! reaches the shield is passed on from here. If the shell goes away, the dialog is left.

use {
    crate::{
        layout::Rect,
        wayland::{Ctx, LayerToplevel, Shared, TITLE_PREFIX, key},
    },
    serde::Deserialize,
    serde_json::{Value, json},
    std::{collections::BTreeMap, os::fd::OwnedFd, rc::Rc},
    wl_proxy::{
        fixed::Fixed,
        object::ObjectCoreApi,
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
                xdg_toplevel::XdgToplevel,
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
}

struct Lock {
    object: Rc<ExtSessionLockV1>,
    /// The shell has been told that the session is locked.
    secure: bool,
    surfaces: BTreeMap<u32, LockSurface>,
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
    Focus { id: u32 },
    Key { code: u32, pressed: bool, #[serde(default)] repeated: bool, time: u32, mods: (u32, u32, u32, u32) },
    Motion { id: u32, x: f64, y: f64, time: u32 },
    Button { code: u32, pressed: bool, time: u32 },
    Scroll { dx: f64, dy: f64, time: u32 },
}

impl Shared {
    fn serial(&mut self) -> u32 {
        self.next_serial += 1;
        self.next_serial
    }

    /// GNOME locked, for whatever reason.
    pub fn shield_up(&mut self) {
        self.lock.shielded = true;
        // Not there when the user turned Caelestia's lock screen off.
        let enabled = self.has_shortcut("caelestia:lock");
        match &mut self.lock.lock {
            Some(lock) if !lock.secure => {
                lock.secure = true;
                lock.object.send_locked();
                self.arrange();
            }
            Some(_) => {}
            None if enabled => {
                self.shortcut("caelestia:lock", true);
                self.shortcut("caelestia:lock", false);
            }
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

    /// The request to lock, for an extension that has just connected.
    pub fn pending_lock(&self) -> Option<Value> {
        self.lock.lock.as_ref().filter(|l| !l.secure).map(|_| json!({ "t": "lock" }))
    }

    /// Lock surfaces cover their monitor. They are configured only once GNOME has locked,
    /// so that they never show up in the unlocked session.
    pub fn arrange_lock(&mut self, monitor: i32, name: &str, rect: Rect) -> Vec<Value> {
        let serial = &mut self.next_serial;
        let Some(lock) = self.lock.lock.as_mut().filter(|l| l.secure) else {
            return vec![];
        };
        let size = (rect.w, rect.h);
        let mut out = vec![];
        for (id, s) in lock.surfaces.iter_mut().filter(|(_, s)| s.output.as_deref() == Some(name)) {
            if s.ready && s.sent != Some(size) {
                s.sent = Some(size);
                s.toplevel.send_set_min_size(size.0, size.1);
                s.toplevel.send_set_max_size(size.0, size.1);
                *serial += 1;
                s.object.send_configure(*serial, size.0 as u32, size.1 as u32);
            }
            out.push(json!({
                "id": id, "namespace": "caelestia-lock", "monitor": monitor,
                "lock": true, "layer": 0, "keyboard": 0,
                "x": rect.x, "y": rect.y, "w": rect.w, "h": rect.h,
            }));
        }
        out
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
        let LockState { lock, keyboards, pointers, shielded } = &mut self.lock;
        let Some(lock) = lock.as_mut().filter(|l| l.secure && *shielded) else {
            return;
        };
        let surface = |id: u32| lock.surfaces.get(&id).map(|s| s.surface.clone());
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

pub struct Seat(pub Ctx);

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
    ctx: Ctx,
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

struct Pointer(Ctx);

impl WlPointerHandler for Pointer {
    fn handle_release(&mut self, slf: &Rc<WlPointer>) {
        self.0.borrow_mut().lock.pointers.retain(|p| !Rc::ptr_eq(p, slf));
        slf.send_release();
    }
}

// --- Lock ---

pub struct LockManager(pub Ctx);

impl ExtSessionLockManagerV1Handler for LockManager {
    fn handle_lock(&mut self, _: &Rc<ExtSessionLockManagerV1>, id: &Rc<ExtSessionLockV1>) {
        id.set_handler(LockHandler(self.0.clone()));
        let ctx = &mut *self.0.borrow_mut();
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
            ctx.outbox.push(json!({ "t": "lock" }));
        }
    }

    fn handle_destroy(&mut self, slf: &Rc<ExtSessionLockManagerV1>) {
        slf.delete_id();
    }
}

struct LockHandler(Ctx);

impl LockHandler {
    /// Returns whether the object was the current lock.
    fn end(&self, slf: &Rc<ExtSessionLockV1>) -> bool {
        let ctx = &mut *self.0.borrow_mut();
        let current = ctx.lock.lock.as_ref().is_some_and(|l| Rc::ptr_eq(&l.object, slf));
        if current {
            ctx.leave();
            for (_, s) in ctx.lock.lock.take().unwrap().surfaces {
                s.unmap();
            }
            ctx.arrange();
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
        id.set_handler(LockSurfaceHandler(self.0.clone()));
        let ctx = &mut *self.0.borrow_mut();
        let output = ctx.output_name(output);
        let layer_id = ctx.next_layer_id();
        let (Some(base), Some(lock)) = (ctx.wm_base(), &mut ctx.lock.lock) else {
            return;
        };
        if !Rc::ptr_eq(&lock.object, slf) {
            return;
        }
        let xdg_surface = base.create_child::<XdgSurface>();
        xdg_surface.set_handler(LockXdgSurface { ctx: self.0.clone(), id: layer_id });
        base.send_get_xdg_surface(&xdg_surface, surface);
        let toplevel = xdg_surface.create_child::<XdgToplevel>();
        toplevel.set_handler(LayerToplevel);
        xdg_surface.send_get_toplevel(&toplevel);
        toplevel.send_set_title(&format!("{TITLE_PREFIX}{layer_id}"));
        toplevel.send_set_app_id("caelestia-shell");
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
        ctx.arrange();
    }

    /// The shell checked the password.
    fn handle_unlock_and_destroy(&mut self, slf: &Rc<ExtSessionLockV1>) {
        if self.end(slf) {
            let ctx = &mut *self.0.borrow_mut();
            if ctx.lock.shielded {
                ctx.outbox.push(json!({ "t": "unlock" }));
            }
        }
    }

    /// Destroying without unlocking leaves GNOME locked.
    fn handle_destroy(&mut self, slf: &Rc<ExtSessionLockV1>) {
        self.end(slf);
    }
}

impl LockSurface {
    fn unmap(&self) {
        // Mutter may have sent a configure already, and answering it now would be an error.
        self.xdg_surface.set_handler(Gone);
        self.toplevel.send_destroy();
        self.xdg_surface.send_destroy();
    }
}

struct Gone;

impl XdgSurfaceHandler for Gone {
    fn handle_configure(&mut self, _: &Rc<XdgSurface>, _: u32) {}
}

struct LockXdgSurface {
    ctx: Ctx,
    id: u32,
}

impl XdgSurfaceHandler for LockXdgSurface {
    fn handle_configure(&mut self, slf: &Rc<XdgSurface>, serial: u32) {
        slf.send_ack_configure(serial);
        let ctx = &mut *self.ctx.borrow_mut();
        if let Some(s) = ctx.lock.lock.as_mut().and_then(|l| l.surfaces.get_mut(&self.id))
            && !s.ready
        {
            s.ready = true;
            ctx.arrange();
        }
    }
}

struct LockSurfaceHandler(Ctx);

impl ExtSessionLockSurfaceV1Handler for LockSurfaceHandler {
    fn handle_ack_configure(&mut self, _: &Rc<ExtSessionLockSurfaceV1>, _: u32) {}

    fn handle_destroy(&mut self, slf: &Rc<ExtSessionLockSurfaceV1>) {
        let ctx = &mut *self.0.borrow_mut();
        if let Some(lock) = &mut ctx.lock.lock
            && let Some(id) =
                lock.surfaces.iter().find(|(_, s)| key(&s.object) == key(slf)).map(|(id, _)| *id)
        {
            let gone = lock.surfaces.remove(&id).unwrap();
            for held in [&mut lock.focus, &mut lock.hover] {
                held.take_if(|s| Rc::ptr_eq(s, &gone.surface));
            }
            gone.unmap();
            ctx.arrange();
        }
        slf.delete_id();
    }
}
