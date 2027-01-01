//! Wayland side: offers layer-shell and Hyprland protocols and maps layer surfaces to
//! xdg_toplevels that the GNOME extension recognises by title and places.

use {
    crate::{
        hypr::Desktop,
        layout::{self, Margins, Rect, Spec},
        lock::{LockManager, LockState, Seat},
        preview::{
            ExportManager, MappingManager, Previews, ScreenCaptureManager, ScreenSourceManager, Shm,
            ToplevelManager,
        },
    },
    serde_json::{Value, json},
    std::{
        cell::RefCell,
        collections::{BTreeMap, HashMap},
        rc::Rc,
    },
    wl_proxy::{
        global_mapper::GlobalMapper,
        object::{ConcreteObject, Object, ObjectCoreApi, ObjectRcUtils},
        protocols::{
            ObjectInterface,
            ext_image_capture_source_v1::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
            ext_image_copy_capture_v1::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
            ext_session_lock_v1::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
            hyprland_focus_grab_v1::{
                hyprland_focus_grab_manager_v1::{
                    HyprlandFocusGrabManagerV1, HyprlandFocusGrabManagerV1Handler,
                },
                hyprland_focus_grab_v1::{HyprlandFocusGrabV1, HyprlandFocusGrabV1Handler},
            },
            hyprland_global_shortcuts_v1::{
                hyprland_global_shortcut_v1::{
                    HyprlandGlobalShortcutV1, HyprlandGlobalShortcutV1Handler,
                },
                hyprland_global_shortcuts_manager_v1::{
                    HyprlandGlobalShortcutsManagerV1, HyprlandGlobalShortcutsManagerV1Handler,
                },
            },
            hyprland_toplevel_export_v1::hyprland_toplevel_export_manager_v1::HyprlandToplevelExportManagerV1,
            hyprland_toplevel_mapping_v1::hyprland_toplevel_mapping_manager_v1::HyprlandToplevelMappingManagerV1,
            wayland::{
                wl_display::{WlDisplay, WlDisplayHandler},
                wl_output::{WlOutput, WlOutputHandler},
                wl_registry::{WlRegistry, WlRegistryHandler},
                wl_seat::WlSeat,
                wl_shm::WlShm,
                wl_surface::{WlSurface, WlSurfaceHandler},
            },
            wlr_foreign_toplevel_management_unstable_v1::zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1,
            wlr_layer_shell_unstable_v1::{
                zwlr_layer_shell_v1::{ZwlrLayerShellV1, ZwlrLayerShellV1Handler, ZwlrLayerShellV1Layer},
                zwlr_layer_surface_v1::{
                    ZwlrLayerSurfaceV1, ZwlrLayerSurfaceV1Anchor, ZwlrLayerSurfaceV1Handler,
                    ZwlrLayerSurfaceV1KeyboardInteractivity,
                },
            },
            xdg_shell::{
                xdg_surface::{XdgSurface, XdgSurfaceHandler},
                xdg_toplevel::{XdgToplevel, XdgToplevelHandler},
                xdg_wm_base::{XdgWmBase, XdgWmBaseHandler},
            },
        },
    },
};

/// Titles of proxied windows are `<PREFIX><id>`; the extension matches on this.
pub const TITLE_PREFIX: &str = "caelestia-gnome-layer:";

pub type Ctx = Rc<RefCell<Shared>>;

struct Layer {
    namespace: String,
    output: Option<String>,
    layer: u32,
    keyboard: u32,
    spec: Spec,
    surface: Rc<WlSurface>,
    object: Rc<ZwlrLayerSurfaceV1>,
    xdg_surface: Rc<XdgSurface>,
    toplevel: Rc<XdgToplevel>,
    /// Mutter has sent the initial configure.
    ready: bool,
    /// The size last sent to the client.
    sent: Option<(i32, i32)>,
    /// The size last requested from Mutter through the min/max size.
    fixed: Option<(i32, i32)>,
}

struct Grab {
    object: Rc<HyprlandFocusGrabV1>,
    pending: Vec<Rc<WlSurface>>,
    active: Vec<Rc<WlSurface>>,
}

#[derive(Default)]
pub struct Shared {
    pub desktop: Desktop,
    /// Messages waiting to be written to the extension.
    pub outbox: Vec<Value>,
    pub previews: Previews,
    pub lock: LockState,
    layers: BTreeMap<u32, Layer>,
    next_layer: u32,
    pub next_serial: u32,
    outputs: HashMap<usize, String>,
    wm_base: Option<Rc<XdgWmBase>>,
    shortcuts: HashMap<String, Rc<HyprlandGlobalShortcutV1>>,
    grabs: HashMap<usize, Grab>,
    last_layers: Value,
    last_grab: Vec<u32>,
}

pub fn key<T: ?Sized>(rc: &Rc<T>) -> usize {
    Rc::as_ptr(rc) as *const () as usize
}

impl Shared {
    /// Recomputes the layout, configures clients and reports changes to the extension.
    pub fn arrange(&mut self) {
        let fallback = self.desktop.focused_monitor().map(|m| m.name.clone());
        let mut windows = vec![];
        let mut struts = vec![];
        for monitor in self.desktop.monitors.clone() {
            let ids: Vec<u32> = self
                .layers
                .iter()
                .filter(|(_, l)| l.output.as_ref().or(fallback.as_ref()) == Some(&monitor.name))
                .map(|(id, _)| *id)
                .collect();
            let specs: Vec<Spec> = ids.iter().map(|id| self.layers[id].spec.clone()).collect();
            let (rects, r) = layout::arrange(monitor.rect(), &specs);
            struts.push(json!({
                "monitor": monitor.id,
                "top": r.top, "right": r.right, "bottom": r.bottom, "left": r.left,
            }));
            for (id, rect) in ids.into_iter().zip(rects) {
                let layer = self.layers.get_mut(&id).unwrap();
                layer.resize(rect, &mut self.next_serial);
                windows.push(json!({
                    "id": id, "namespace": layer.namespace, "monitor": monitor.id,
                    "layer": layer.layer, "keyboard": layer.keyboard,
                    "x": rect.x, "y": rect.y, "w": rect.w, "h": rect.h,
                }));
            }
            windows.extend(self.arrange_lock(monitor.id, &monitor.name, monitor.rect()));
        }
        let msg = json!({ "t": "layers", "layers": windows, "struts": struts });
        if msg != self.last_layers {
            self.last_layers = msg.clone();
            self.outbox.push(msg);
        }
    }

    /// Repeats the full state for an extension that has just connected.
    pub fn resync(&mut self) {
        self.outbox.clear();
        self.last_layers = Value::Null;
        self.last_grab.clear();
        self.arrange();
        self.update_grab();
        self.outbox.extend(self.previews.pending());
        self.outbox.extend(self.pending_lock());
    }

    pub fn next_layer_id(&mut self) -> u32 {
        self.next_layer += 1;
        self.next_layer
    }

    pub fn output_name(&self, output: &Rc<WlOutput>) -> Option<String> {
        self.outputs.get(&key(output)).cloned()
    }

    pub fn wm_base(&self) -> Option<Rc<XdgWmBase>> {
        self.wm_base.clone()
    }

    pub fn has_shortcut(&self, name: &str) -> bool {
        self.shortcuts.contains_key(name)
    }

    fn update_grab(&mut self) {
        let mut ids: Vec<u32> = self
            .layers
            .iter()
            .filter(|(_, l)| {
                self.grabs.values().any(|g| g.active.iter().any(|s| Rc::ptr_eq(s, &l.surface)))
            })
            .map(|(id, _)| *id)
            .collect();
        ids.sort();
        if ids != self.last_grab {
            self.last_grab = ids.clone();
            self.outbox.push(json!({ "t": "grab", "layers": ids }));
        }
    }

    /// The user focused something outside of the grabbed surfaces.
    pub fn clear_grabs(&mut self) {
        for grab in self.grabs.values_mut() {
            if !grab.active.is_empty() {
                grab.active.clear();
                grab.pending.clear();
                grab.object.send_cleared();
            }
        }
        self.last_grab.clear();
    }

    pub fn shortcut(&self, name: &str, pressed: bool) -> bool {
        let Some(shortcut) = self.shortcuts.get(name) else {
            log::warn!("no shortcut named {name}");
            return false;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let (hi, lo) = ((now.as_secs() >> 32) as u32, now.as_secs() as u32);
        if pressed {
            shortcut.send_pressed(hi, lo, now.subsec_nanos());
        } else {
            shortcut.send_released(hi, lo, now.subsec_nanos());
        }
        true
    }
}

impl Layer {
    fn resize(&mut self, rect: Rect, serial: &mut u32) {
        let size = (rect.w, rect.h);
        if self.fixed != Some(size) {
            // A fixed size keeps Mutter from maximizing, tiling or resizing the window.
            self.fixed = Some(size);
            self.toplevel.send_set_min_size(size.0, size.1);
            self.toplevel.send_set_max_size(size.0, size.1);
        }
        if self.ready && self.sent != Some(size) {
            self.sent = Some(size);
            *serial += 1;
            self.object.send_configure(*serial, size.0 as u32, size.1 as u32);
        }
    }
}

pub struct Display(pub Ctx);

impl WlDisplayHandler for Display {
    fn handle_get_registry(&mut self, slf: &Rc<WlDisplay>, registry: &Rc<WlRegistry>) {
        registry.set_handler(Registry { ctx: self.0.clone(), mapper: Default::default(), init: false });
        slf.send_get_registry(registry);
    }
}

struct Registry {
    ctx: Ctx,
    mapper: GlobalMapper,
    init: bool,
}

impl WlRegistryHandler for Registry {
    fn handle_global(
        &mut self,
        slf: &Rc<WlRegistry>,
        name: u32,
        interface: ObjectInterface,
        version: u32,
    ) {
        if !self.init {
            self.init = true;
            let m = &mut self.mapper;
            m.add_synthetic_global(slf, ObjectInterface::ZwlrLayerShellV1, 4);
            m.add_synthetic_global(slf, ObjectInterface::HyprlandFocusGrabManagerV1, 1);
            m.add_synthetic_global(slf, ObjectInterface::HyprlandGlobalShortcutsManagerV1, 1);
            m.add_synthetic_global(slf, ObjectInterface::ZwlrForeignToplevelManagerV1, 3);
            m.add_synthetic_global(slf, ObjectInterface::HyprlandToplevelMappingManagerV1, 1);
            m.add_synthetic_global(slf, ObjectInterface::HyprlandToplevelExportManagerV1, 2);
            m.add_synthetic_global(slf, ObjectInterface::ExtSessionLockManagerV1, 1);
            m.add_synthetic_global(slf, ObjectInterface::ExtOutputImageCaptureSourceManagerV1, 1);
            m.add_synthetic_global(slf, ObjectInterface::ExtImageCopyCaptureManagerV1, 1);
        }
        if interface == XdgWmBase::INTERFACE && self.ctx.borrow().wm_base.is_none() {
            let base = slf.state().create_object::<XdgWmBase>(version.min(6));
            base.set_handler(WmBase);
            slf.send_bind(name, base.clone());
            self.ctx.borrow_mut().wm_base = Some(base);
        }
        self.mapper.forward_global(slf, name, interface, version);
    }

    fn handle_global_remove(&mut self, slf: &Rc<WlRegistry>, name: u32) {
        self.mapper.forward_global_remove(slf, name);
    }

    fn handle_bind(&mut self, slf: &Rc<WlRegistry>, name: u32, id: Rc<dyn Object>) {
        let ctx = self.ctx.clone();
        match id.interface() {
            ZwlrLayerShellV1::INTERFACE => {
                id.downcast::<ZwlrLayerShellV1>().set_handler(LayerShell(ctx));
                return;
            }
            HyprlandFocusGrabManagerV1::INTERFACE => {
                id.downcast::<HyprlandFocusGrabManagerV1>().set_handler(GrabManager(ctx));
                return;
            }
            HyprlandGlobalShortcutsManagerV1::INTERFACE => {
                id.downcast::<HyprlandGlobalShortcutsManagerV1>().set_handler(ShortcutManager(ctx));
                return;
            }
            ZwlrForeignToplevelManagerV1::INTERFACE => {
                ToplevelManager(ctx).bind(id.downcast());
                return;
            }
            HyprlandToplevelMappingManagerV1::INTERFACE => {
                id.downcast::<HyprlandToplevelMappingManagerV1>().set_handler(MappingManager);
                return;
            }
            ExtOutputImageCaptureSourceManagerV1::INTERFACE => {
                id.downcast::<ExtOutputImageCaptureSourceManagerV1>()
                    .set_handler(ScreenSourceManager(ctx));
                return;
            }
            ExtImageCopyCaptureManagerV1::INTERFACE => {
                id.downcast::<ExtImageCopyCaptureManagerV1>()
                    .set_handler(ScreenCaptureManager(ctx));
                return;
            }
            HyprlandToplevelExportManagerV1::INTERFACE => {
                id.downcast::<HyprlandToplevelExportManagerV1>().set_handler(ExportManager(ctx));
                return;
            }
            ExtSessionLockManagerV1::INTERFACE => {
                id.downcast::<ExtSessionLockManagerV1>().set_handler(LockManager(ctx));
                return;
            }
            WlSeat::INTERFACE => id.clone().downcast::<WlSeat>().set_handler(Seat(ctx)),
            WlShm::INTERFACE => id.clone().downcast::<WlShm>().set_handler(Shm),
            WlOutput::INTERFACE => id.clone().downcast::<WlOutput>().set_handler(Output(ctx)),
            _ => {}
        }
        self.mapper.forward_bind(slf, name, &id);
    }
}

/// Handler for the wm_base the bridge itself uses; the client's own is passed through.
struct WmBase;

impl XdgWmBaseHandler for WmBase {
    fn handle_ping(&mut self, slf: &Rc<XdgWmBase>, serial: u32) {
        slf.send_pong(serial);
    }
}

struct Output(Ctx);

impl WlOutputHandler for Output {
    fn handle_name(&mut self, slf: &Rc<WlOutput>, name: &str) {
        self.0.borrow_mut().outputs.insert(key(slf), name.to_string());
        slf.send_name(name);
    }

    fn handle_release(&mut self, slf: &Rc<WlOutput>) {
        self.0.borrow_mut().outputs.remove(&key(slf));
        slf.send_release();
    }
}

struct LayerShell(Ctx);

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
        let ctx = &mut *self.0.borrow_mut();
        let Some(wm_base) = ctx.wm_base.clone() else {
            log::error!("layer surface {namespace} requested before xdg_wm_base was announced");
            id.send_closed();
            return;
        };
        let layer_id = ctx.next_layer_id();
        let xdg_surface = wm_base.create_child::<XdgSurface>();
        xdg_surface.set_handler(LayerXdgSurface { ctx: self.0.clone(), id: layer_id });
        wm_base.send_get_xdg_surface(&xdg_surface, surface);
        let toplevel = xdg_surface.create_child::<XdgToplevel>();
        toplevel.set_handler(LayerToplevel);
        xdg_surface.send_get_toplevel(&toplevel);
        toplevel.send_set_title(&format!("{TITLE_PREFIX}{layer_id}"));
        toplevel.send_set_app_id("caelestia-shell");
        surface.set_handler(LayerWlSurface(self.0.clone()));
        id.set_handler(LayerSurface { ctx: self.0.clone(), id: layer_id });
        log::debug!("layer {layer_id}: {namespace}");
        ctx.layers.insert(
            layer_id,
            Layer {
                namespace: namespace.to_string(),
                output: output.and_then(|o| ctx.outputs.get(&key(o)).cloned()),
                layer: layer.0,
                keyboard: 0,
                spec: Spec::default(),
                surface: surface.clone(),
                object: id.clone(),
                xdg_surface,
                toplevel,
                ready: false,
                sent: None,
                fixed: None,
            },
        );
    }

    fn handle_destroy(&mut self, slf: &Rc<ZwlrLayerShellV1>) {
        slf.delete_id();
    }
}

/// Layer surface state is double buffered, so it takes effect on commit.
struct LayerWlSurface(Ctx);

impl WlSurfaceHandler for LayerWlSurface {
    fn handle_commit(&mut self, slf: &Rc<WlSurface>) {
        let ctx = &mut *self.0.borrow_mut();
        ctx.arrange();
        ctx.update_grab();
        slf.send_commit();
    }
}

struct LayerXdgSurface {
    ctx: Ctx,
    id: u32,
}

impl XdgSurfaceHandler for LayerXdgSurface {
    fn handle_configure(&mut self, slf: &Rc<XdgSurface>, serial: u32) {
        let ctx = &mut *self.ctx.borrow_mut();
        // Mutter may have sent this before it heard that the surface is gone. Answering then
        // would be an error, which ends the connection and with it the shell.
        let Some(layer) = ctx.layers.get_mut(&self.id) else { return };
        // The size is ours to decide, so Mutter's configures only need acknowledging.
        slf.send_ack_configure(serial);
        if !layer.ready {
            layer.ready = true;
            ctx.arrange();
        }
    }
}

pub struct LayerToplevel;

impl XdgToplevelHandler for LayerToplevel {
    fn handle_configure(&mut self, _: &Rc<XdgToplevel>, _: i32, _: i32, _: &[u8]) {}
    fn handle_configure_bounds(&mut self, _: &Rc<XdgToplevel>, _: i32, _: i32) {}
    fn handle_wm_capabilities(&mut self, _: &Rc<XdgToplevel>, _: &[u8]) {}

    fn handle_close(&mut self, _: &Rc<XdgToplevel>) {
        // Layer surfaces are not user-closable; GNOME offers it anyway in places.
        log::debug!("ignoring close request");
    }
}

struct LayerSurface {
    ctx: Ctx,
    id: u32,
}

impl LayerSurface {
    fn update(&self, f: impl FnOnce(&mut Layer)) {
        if let Some(layer) = self.ctx.borrow_mut().layers.get_mut(&self.id) {
            f(layer);
        }
    }
}

impl ZwlrLayerSurfaceV1Handler for LayerSurface {
    fn handle_set_size(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, width: u32, height: u32) {
        self.update(|l| (l.spec.width, l.spec.height) = (width as i32, height as i32));
    }

    fn handle_set_anchor(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, anchor: ZwlrLayerSurfaceV1Anchor) {
        self.update(|l| l.spec.anchor = anchor.0);
    }

    fn handle_set_exclusive_zone(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, zone: i32) {
        self.update(|l| l.spec.zone = zone);
    }

    fn handle_set_margin(
        &mut self,
        _: &Rc<ZwlrLayerSurfaceV1>,
        top: i32,
        right: i32,
        bottom: i32,
        left: i32,
    ) {
        self.update(|l| l.spec.margins = Margins { top, right, bottom, left });
    }

    fn handle_set_keyboard_interactivity(
        &mut self,
        _: &Rc<ZwlrLayerSurfaceV1>,
        interactivity: ZwlrLayerSurfaceV1KeyboardInteractivity,
    ) {
        self.update(|l| l.keyboard = interactivity.0);
    }

    fn handle_set_layer(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, layer: ZwlrLayerShellV1Layer) {
        self.update(|l| l.layer = layer.0);
    }

    fn handle_ack_configure(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, _: u32) {}

    fn handle_destroy(&mut self, slf: &Rc<ZwlrLayerSurfaceV1>) {
        let ctx = &mut *self.ctx.borrow_mut();
        if let Some(layer) = ctx.layers.remove(&self.id) {
            layer.surface.unset_handler();
            layer.toplevel.send_destroy();
            layer.xdg_surface.send_destroy();
        }
        slf.delete_id();
        ctx.arrange();
        ctx.update_grab();
    }
}

struct GrabManager(Ctx);

impl HyprlandFocusGrabManagerV1Handler for GrabManager {
    fn handle_create_grab(
        &mut self,
        _: &Rc<HyprlandFocusGrabManagerV1>,
        grab: &Rc<HyprlandFocusGrabV1>,
    ) {
        grab.set_handler(GrabHandler(self.0.clone()));
        self.0.borrow_mut().grabs.insert(
            key(grab),
            Grab { object: grab.clone(), pending: vec![], active: vec![] },
        );
    }

    fn handle_destroy(&mut self, slf: &Rc<HyprlandFocusGrabManagerV1>) {
        slf.delete_id();
    }
}

struct GrabHandler(Ctx);

impl HyprlandFocusGrabV1Handler for GrabHandler {
    fn handle_add_surface(&mut self, slf: &Rc<HyprlandFocusGrabV1>, surface: &Rc<WlSurface>) {
        if let Some(g) = self.0.borrow_mut().grabs.get_mut(&key(slf)) {
            g.pending.push(surface.clone());
        }
    }

    fn handle_remove_surface(&mut self, slf: &Rc<HyprlandFocusGrabV1>, surface: &Rc<WlSurface>) {
        if let Some(g) = self.0.borrow_mut().grabs.get_mut(&key(slf)) {
            g.pending.retain(|s| !Rc::ptr_eq(s, surface));
        }
    }

    fn handle_commit(&mut self, slf: &Rc<HyprlandFocusGrabV1>) {
        let ctx = &mut *self.0.borrow_mut();
        if let Some(g) = ctx.grabs.get_mut(&key(slf)) {
            g.active = g.pending.clone();
        }
        ctx.update_grab();
    }

    fn handle_destroy(&mut self, slf: &Rc<HyprlandFocusGrabV1>) {
        let ctx = &mut *self.0.borrow_mut();
        ctx.grabs.remove(&key(slf));
        ctx.update_grab();
        slf.delete_id();
    }
}

struct ShortcutManager(Ctx);

impl HyprlandGlobalShortcutsManagerV1Handler for ShortcutManager {
    fn handle_register_shortcut(
        &mut self,
        _: &Rc<HyprlandGlobalShortcutsManagerV1>,
        shortcut: &Rc<HyprlandGlobalShortcutV1>,
        id: &str,
        app_id: &str,
        _description: &str,
        _trigger: &str,
    ) {
        let name = format!("{app_id}:{id}");
        shortcut.set_handler(Shortcut { ctx: self.0.clone(), name: name.clone() });
        self.0.borrow_mut().shortcuts.insert(name, shortcut.clone());
    }

    fn handle_destroy(&mut self, slf: &Rc<HyprlandGlobalShortcutsManagerV1>) {
        slf.delete_id();
    }
}

struct Shortcut {
    ctx: Ctx,
    name: String,
}

impl HyprlandGlobalShortcutV1Handler for Shortcut {
    fn handle_destroy(&mut self, slf: &Rc<HyprlandGlobalShortcutV1>) {
        let shortcuts = &mut self.ctx.borrow_mut().shortcuts;
        // A reload registers the new shortcut before dropping the old one.
        if shortcuts.get(&self.name).is_some_and(|s| Rc::ptr_eq(s, slf)) {
            shortcuts.remove(&self.name);
        }
        slf.delete_id();
    }
}
