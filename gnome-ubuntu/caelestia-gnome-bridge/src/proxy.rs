//! Wayland protocol handlers.

use crate::layers::{self, Layer, SYNTHETIC};
use crate::lock::{LockManager, Seat};
use crate::{Shared, to_extension};
use serde_json::json;
use std::rc::Rc;
use wl_proxy::global_mapper::GlobalMapper;
use wl_proxy::object::{Object, ObjectCoreApi, ObjectRcUtils, ObjectUtils};
use wl_proxy::protocols::ObjectInterface;
use wl_proxy::protocols::ext_session_lock_v1::ext_session_lock_manager_v1::ExtSessionLockManagerV1;
use wl_proxy::protocols::hyprland_focus_grab_v1::{hyprland_focus_grab_manager_v1::*, hyprland_focus_grab_v1::*};
use wl_proxy::protocols::hyprland_global_shortcuts_v1::{
    hyprland_global_shortcut_v1::*, hyprland_global_shortcuts_manager_v1::*,
};
use wl_proxy::protocols::wayland::{
    wl_compositor::*, wl_display::*, wl_output::*, wl_registry::*, wl_seat::WlSeat, wl_surface::*,
};
use wl_proxy::protocols::wlr_layer_shell_unstable_v1::{zwlr_layer_shell_v1::*, zwlr_layer_surface_v1::*};
use wl_proxy::protocols::xdg_shell::{xdg_popup::*, xdg_surface::*, xdg_toplevel::*, xdg_wm_base::*};

pub struct Display(pub Shared);
impl WlDisplayHandler for Display {
    fn handle_get_registry(&mut self, slf: &Rc<WlDisplay>, registry: &Rc<WlRegistry>) {
        slf.send_get_registry(registry);
        let mut mapper = GlobalMapper::default();
        for (interface, version) in [
            (ObjectInterface::ZwlrLayerShellV1, 4),
            (ObjectInterface::ExtSessionLockManagerV1, 1),
            (ObjectInterface::HyprlandFocusGrabManagerV1, 1),
            (ObjectInterface::HyprlandGlobalShortcutsManagerV1, 1),
        ] {
            mapper.add_synthetic_global(registry, interface, version);
        }
        registry.set_handler(Registry { ctx: self.0.clone(), mapper, wm_base: None });
    }
}

struct Registry {
    ctx: Shared,
    mapper: GlobalMapper,
    /// mutter's global name and version
    wm_base: Option<(u32, u32)>,
}
impl WlRegistryHandler for Registry {
    fn handle_global(&mut self, slf: &Rc<WlRegistry>, name: u32, interface: ObjectInterface, version: u32) {
        if interface == ObjectInterface::XdgWmBase {
            self.wm_base = Some((name, version));
        }
        self.mapper.forward_global(slf, name, interface, version);
    }

    fn handle_global_remove(&mut self, slf: &Rc<WlRegistry>, name: u32) {
        self.mapper.forward_global_remove(slf, name);
    }

    fn handle_bind(&mut self, slf: &Rc<WlRegistry>, name: u32, id: Rc<dyn Object>) {
        let ctx = self.ctx.clone();
        match id.interface() {
            ObjectInterface::ZwlrLayerShellV1 | ObjectInterface::ExtSessionLockManagerV1 => {
                let Some((name, version)) = self.wm_base else {
                    eprintln!("mutter did not announce xdg_wm_base");
                    return;
                };
                let base = slf.state().create_object::<XdgWmBase>(version);
                base.set_handler(OwnWmBase);
                slf.send_bind(name, base.clone());
                if let Some(l) = id.try_downcast::<ExtSessionLockManagerV1>() {
                    l.set_handler(LockManager { ctx, base });
                } else {
                    id.downcast::<ZwlrLayerShellV1>().set_handler(LayerShell { ctx, base });
                }
            }
            ObjectInterface::HyprlandFocusGrabManagerV1 => {
                id.downcast::<HyprlandFocusGrabManagerV1>().set_handler(GrabManager(ctx));
            }
            ObjectInterface::HyprlandGlobalShortcutsManagerV1 => {
                id.downcast::<HyprlandGlobalShortcutsManagerV1>().set_handler(ShortcutManager(ctx));
            }
            _ => {
                self.mapper.forward_bind(slf, name, &id);
                if let Some(c) = id.try_downcast::<WlCompositor>() {
                    c.set_handler(Compositor(ctx));
                } else if let Some(o) = id.try_downcast::<WlOutput>() {
                    o.set_handler(Output { name: None });
                } else if let Some(s) = id.try_downcast::<WlSeat>() {
                    s.set_handler(Seat(ctx));
                }
            }
        }
    }
}

pub struct Output {
    pub name: Option<String>,
}
impl WlOutputHandler for Output {
    fn handle_name(&mut self, slf: &Rc<WlOutput>, name: &str) {
        self.name = Some(name.into());
        slf.send_name(name);
    }
}

struct Compositor(Shared);
impl WlCompositorHandler for Compositor {
    fn handle_create_surface(&mut self, slf: &Rc<WlCompositor>, id: &Rc<WlSurface>) {
        slf.send_create_surface(id);
        id.set_handler(Surface { ctx: self.0.clone(), layer: None, entered: Vec::new() });
    }
}

struct Surface {
    ctx: Shared,
    layer: Option<u64>,
    entered: Vec<Rc<WlOutput>>,
}
impl WlSurfaceHandler for Surface {
    // mutter may move the windows between monitors for a moment, e.g. when the primary
    // monitor changes. A layer surface never leaves its output, and Qt would assign the
    // window to another screen, so only the output it was made for is reported.
    fn handle_enter(&mut self, slf: &Rc<WlSurface>, output: &Rc<WlOutput>) {
        if let Some(id) = self.layer {
            let bound = self.ctx.borrow_mut().layers.get(id).and_then(|l| l.output.clone());
            let name = output.try_get_handler_ref::<Output>().ok().and_then(|h| h.name.clone());
            if bound.is_some() {
                if bound != name || self.entered.iter().any(|o| Rc::ptr_eq(o, output)) {
                    return;
                }
                self.entered.push(output.clone());
            }
        }
        slf.send_enter(output);
    }
    fn handle_leave(&mut self, slf: &Rc<WlSurface>, output: &Rc<WlOutput>) {
        let bound = self.layer.is_some_and(|id| self.ctx.borrow_mut().layers.get(id).is_some_and(|l| l.output.is_some()));
        if !bound {
            slf.send_leave(output);
        }
    }
    fn handle_commit(&mut self, slf: &Rc<WlSurface>) {
        slf.send_commit();
        let Some(id) = self.layer else { return };
        let changed = match self.ctx.borrow_mut().layers.get(id) {
            Some(l) => {
                let changed = !l.committed || l.pending != l.current;
                l.current = l.pending.clone();
                l.committed = true;
                changed
            }
            None => false,
        };
        if changed {
            layers::relayout(&self.ctx);
        }
    }
}

/// The bridge's own xdg_wm_base, unknown to the client.
struct OwnWmBase;
impl XdgWmBaseHandler for OwnWmBase {
    fn handle_ping(&mut self, slf: &Rc<XdgWmBase>, serial: u32) {
        slf.send_pong(serial);
    }
}

struct LayerShell {
    ctx: Shared,
    base: Rc<XdgWmBase>,
}
impl ZwlrLayerShellV1Handler for LayerShell {
    fn handle_get_layer_surface(
        &mut self,
        _slf: &Rc<ZwlrLayerShellV1>,
        id: &Rc<ZwlrLayerSurfaceV1>,
        surface: &Rc<WlSurface>,
        output: Option<&Rc<WlOutput>>,
        layer: ZwlrLayerShellV1Layer,
        namespace: &str,
    ) {
        let key = id.unique_id();
        let output = output
            .and_then(|o| o.try_get_handler_ref::<Output>().ok().and_then(|h| h.name.clone()));

        let xdg = self.base.new_send_get_xdg_surface(surface);
        xdg.set_handler(LayerXdgSurface { ctx: self.ctx.clone(), layer: key });
        let top = xdg.new_send_get_toplevel();
        top.set_handler(LayerToplevel(id.clone()));
        // The extension finds the window by these
        top.send_set_title(&format!("caelestia-layer:{key}"));
        top.send_set_app_id("caelestia-layer");

        if let Ok(mut s) = surface.try_get_handler_mut::<Surface>() {
            s.layer = Some(key);
        }
        self.ctx.borrow_mut().layers.list.push(Layer::new(key, id.clone(), output, namespace, layer.0));
        id.set_handler(LayerSurface { ctx: self.ctx.clone(), key, xdg, top, surface: surface.clone() });
    }

    fn handle_destroy(&mut self, slf: &Rc<ZwlrLayerShellV1>) {
        slf.delete_id();
    }
}

struct LayerXdgSurface {
    ctx: Shared,
    layer: u64,
}
impl XdgSurfaceHandler for LayerXdgSurface {
    fn handle_configure(&mut self, _slf: &Rc<XdgSurface>, serial: u32) {
        layers::relayout_with(&self.ctx, Some((self.layer, serial)));
    }
}

/// Size hints from mutter are ignored: layer surfaces have their own geometry rules.
struct LayerToplevel(Rc<ZwlrLayerSurfaceV1>);
impl XdgToplevelHandler for LayerToplevel {
    fn handle_configure(&mut self, _: &Rc<XdgToplevel>, _: i32, _: i32, _: &[u8]) {}
    fn handle_configure_bounds(&mut self, _: &Rc<XdgToplevel>, _: i32, _: i32) {}
    fn handle_wm_capabilities(&mut self, _: &Rc<XdgToplevel>, _: &[u8]) {}
    fn handle_close(&mut self, _: &Rc<XdgToplevel>) {
        // E.g. Alt+F4 on a focused panel. The shell must not lose its windows to that.
        let _ = &self.0;
    }
}

struct LayerSurface {
    ctx: Shared,
    key: u64,
    xdg: Rc<XdgSurface>,
    top: Rc<XdgToplevel>,
    surface: Rc<WlSurface>,
}
impl LayerSurface {
    fn edit(&self, f: impl FnOnce(&mut layers::Props)) {
        if let Some(l) = self.ctx.borrow_mut().layers.get(self.key) {
            f(&mut l.pending);
        }
    }
}
impl ZwlrLayerSurfaceV1Handler for LayerSurface {
    fn handle_set_size(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, width: u32, height: u32) {
        self.edit(|p| p.size = (width as i32, height as i32));
    }
    fn handle_set_anchor(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, anchor: ZwlrLayerSurfaceV1Anchor) {
        self.edit(|p| p.anchor = anchor.0);
    }
    fn handle_set_exclusive_zone(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, zone: i32) {
        self.edit(|p| p.zone = zone);
    }
    fn handle_set_margin(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, top: i32, right: i32, bottom: i32, left: i32) {
        self.edit(|p| p.margin = [top, right, bottom, left]);
    }
    fn handle_set_keyboard_interactivity(
        &mut self,
        _: &Rc<ZwlrLayerSurfaceV1>,
        k: ZwlrLayerSurfaceV1KeyboardInteractivity,
    ) {
        self.edit(|p| p.keyboard = k.0);
    }
    fn handle_set_layer(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, layer: ZwlrLayerShellV1Layer) {
        self.edit(|p| p.layer = layer.0);
    }
    fn handle_set_exclusive_edge(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, _: ZwlrLayerSurfaceV1Anchor) {}
    fn handle_get_popup(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, _: &Rc<XdgPopup>) {
        // Caelestia draws its menus inside its own windows, so nothing needs this.
        eprintln!("popups on layer surfaces are not supported");
    }
    fn handle_ack_configure(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, serial: u32) {
        if serial < SYNTHETIC {
            self.xdg.send_ack_configure(serial);
        }
    }
    fn handle_destroy(&mut self, slf: &Rc<ZwlrLayerSurfaceV1>) {
        self.top.send_destroy();
        self.xdg.send_destroy();
        self.top.unset_handler();
        self.xdg.unset_handler();
        if let Ok(mut s) = self.surface.try_get_handler_mut::<Surface>() {
            s.layer = None;
            s.entered.clear();
        }
        self.ctx.borrow_mut().layers.list.retain(|l| l.id != self.key);
        to_extension(&json!({"t": "layer-gone", "id": self.key}));
        layers::relayout(&self.ctx);
        slf.delete_id();
        slf.unset_handler();
    }
}

struct GrabManager(Shared);
impl HyprlandFocusGrabManagerV1Handler for GrabManager {
    fn handle_create_grab(&mut self, _: &Rc<HyprlandFocusGrabManagerV1>, grab: &Rc<HyprlandFocusGrabV1>) {
        grab.set_handler(Grab { ctx: self.0.clone(), surfaces: Vec::new() });
    }
    fn handle_destroy(&mut self, slf: &Rc<HyprlandFocusGrabManagerV1>) {
        slf.delete_id();
    }
}

struct Grab {
    ctx: Shared,
    surfaces: Vec<Rc<WlSurface>>,
}
impl HyprlandFocusGrabV1Handler for Grab {
    fn handle_add_surface(&mut self, _: &Rc<HyprlandFocusGrabV1>, surface: &Rc<WlSurface>) {
        self.surfaces.push(surface.clone());
    }
    fn handle_remove_surface(&mut self, _: &Rc<HyprlandFocusGrabV1>, surface: &Rc<WlSurface>) {
        self.surfaces.retain(|s| !Rc::ptr_eq(s, surface));
    }
    fn handle_commit(&mut self, slf: &Rc<HyprlandFocusGrabV1>) {
        let layers: Vec<u64> = self
            .surfaces
            .iter()
            .filter_map(|s| s.try_get_handler_ref::<Surface>().ok().and_then(|h| h.layer))
            .collect();
        let grabs = &mut self.ctx.borrow_mut().grabs;
        grabs.retain(|g| !Rc::ptr_eq(g, slf));
        if !layers.is_empty() {
            grabs.push(slf.clone());
        }
        to_extension(&json!({"t": "grab", "layers": layers}));
    }
    fn handle_destroy(&mut self, slf: &Rc<HyprlandFocusGrabV1>) {
        let grabs = &mut self.ctx.borrow_mut().grabs;
        grabs.retain(|g| !Rc::ptr_eq(g, slf));
        if grabs.is_empty() {
            to_extension(&json!({"t": "grab", "layers": []}));
        }
        slf.delete_id();
    }
}

struct ShortcutManager(Shared);
impl HyprlandGlobalShortcutsManagerV1Handler for ShortcutManager {
    fn handle_register_shortcut(
        &mut self,
        _: &Rc<HyprlandGlobalShortcutsManagerV1>,
        shortcut: &Rc<HyprlandGlobalShortcutV1>,
        id: &str,
        _app_id: &str,
        _description: &str,
        _trigger: &str,
    ) {
        shortcut.set_handler(Shortcut { ctx: self.0.clone(), name: id.into() });
        self.0.borrow_mut().shortcuts.insert(id.into(), shortcut.clone());
    }
    fn handle_destroy(&mut self, slf: &Rc<HyprlandGlobalShortcutsManagerV1>) {
        slf.delete_id();
    }
}

struct Shortcut {
    ctx: Shared,
    name: String,
}
impl HyprlandGlobalShortcutV1Handler for Shortcut {
    fn handle_destroy(&mut self, slf: &Rc<HyprlandGlobalShortcutV1>) {
        self.ctx.borrow_mut().shortcuts.remove(&self.name);
        slf.delete_id();
    }
}
