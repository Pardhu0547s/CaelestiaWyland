//! Window previews. Quickshell captures windows with Hyprland's toplevel export protocol;
//! the extension paints the window, and the pixels are copied into the shell's buffer here.

use {
    crate::{
        hypr::Window,
        wayland::{Ctx, key},
    },
    serde_json::{Value, json},
    std::{
        collections::HashMap,
        fs::{self, File},
        io,
        os::{fd::OwnedFd, unix::fs::FileExt},
        path::Path,
        rc::Rc,
    },
    wl_proxy::{
        object::{ObjectCoreApi, ObjectUtils},
        protocols::{
            hyprland_toplevel_export_v1::{
                hyprland_toplevel_export_frame_v1::{
                    HyprlandToplevelExportFrameV1, HyprlandToplevelExportFrameV1Handler,
                },
                hyprland_toplevel_export_manager_v1::{
                    HyprlandToplevelExportManagerV1, HyprlandToplevelExportManagerV1Handler,
                },
            },
            hyprland_toplevel_mapping_v1::{
                hyprland_toplevel_mapping_manager_v1::{
                    HyprlandToplevelMappingManagerV1, HyprlandToplevelMappingManagerV1Handler,
                },
                hyprland_toplevel_window_mapping_handle_v1::{
                    HyprlandToplevelWindowMappingHandleV1,
                    HyprlandToplevelWindowMappingHandleV1Handler,
                },
            },
            wayland::{
                wl_buffer::{WlBuffer, WlBufferHandler},
                wl_shm::{WlShm, WlShmFormat, WlShmHandler},
                wl_shm_pool::{WlShmPool, WlShmPoolHandler},
            },
            wlr_foreign_toplevel_management_unstable_v1::{
                zwlr_foreign_toplevel_handle_v1::{
                    ZwlrForeignToplevelHandleV1, ZwlrForeignToplevelHandleV1Handler,
                },
                zwlr_foreign_toplevel_manager_v1::{
                    ZwlrForeignToplevelManagerV1, ZwlrForeignToplevelManagerV1Handler,
                },
            },
        },
    },
};

/// Previews are shown small, so larger captures would only cost time.
const MAX_SIZE: f64 = 1000.0;

#[derive(Default)]
pub struct Previews {
    manager: Option<Rc<ZwlrForeignToplevelManagerV1>>,
    toplevels: HashMap<u64, Toplevel>,
    frames: HashMap<usize, Frame>,
    next_serial: u32,
}

struct Toplevel {
    object: Rc<ZwlrForeignToplevelHandleV1>,
    sent: Option<Info>,
}

#[derive(PartialEq)]
struct Info {
    title: String,
    class: String,
    state: Vec<u8>,
}

impl Info {
    fn new(w: &Window) -> Self {
        // Values of zwlr_foreign_toplevel_handle_v1.state.
        let flags = [(0u32, w.maximized), (1, w.hidden), (2, w.focused), (3, w.fullscreen)];
        Self {
            title: w.title.clone(),
            class: w.class.clone(),
            state: flags.iter().filter(|f| f.1).flat_map(|f| f.0.to_ne_bytes()).collect(),
        }
    }
}

struct Frame {
    object: Rc<HyprlandToplevelExportFrameV1>,
    window: u64,
    size: (i32, i32),
    copy: Option<Copy>,
}

struct Copy {
    serial: u32,
    request: Value,
    buffer: ShmBuffer,
}

/// The size of a window's preview in pixels.
fn preview_size(w: i32, h: i32, scale: f64) -> (i32, i32) {
    let factor = scale.min(MAX_SIZE / w.max(h).max(1) as f64);
    let px = |n: i32| ((n as f64 * factor).round() as i32).max(1);
    (px(w), px(h))
}

/// Straight RGB(A) rows to premultiplied ARGB8888, which is BGRA in memory.
fn convert(pixels: &[u8], channels: usize, width: usize, stride: usize, out: &mut [u8]) {
    for (src, dst) in pixels.chunks(stride).zip(out.chunks_mut(width * 4)) {
        for (s, d) in src.chunks_exact(channels).zip(dst.chunks_exact_mut(4)) {
            let a = if channels == 4 { s[3] as u32 } else { 255 };
            let mul = |c: u8| ((c as u32 * a + 127) / 255) as u8;
            d.copy_from_slice(&[mul(s[2]), mul(s[1]), mul(s[0]), a as u8]);
        }
    }
}

/// Reply to a capture request; the pixels are in a file named after the serial.
#[derive(serde::Deserialize)]
pub struct Captured {
    serial: u32,
    #[serde(default)]
    channels: usize,
    #[serde(default)]
    stride: usize,
}

impl Previews {
    /// Tells the shell about opened, changed and closed windows.
    pub fn sync(&mut self, windows: &[Window]) {
        let Some(manager) = &self.manager else {
            return;
        };
        self.toplevels.retain(|id, t| {
            let open = windows.iter().any(|w| w.id == *id);
            if !open {
                t.object.send_closed();
            }
            open
        });
        for w in windows {
            let t = self.toplevels.entry(w.id).or_insert_with(|| {
                let object = manager.new_send_toplevel();
                object.set_handler(ToplevelHandler { window: w.id });
                Toplevel { object, sent: None }
            });
            let info = Info::new(w);
            if t.sent.as_ref() != Some(&info) {
                t.object.send_title(&info.title);
                t.object.send_app_id(&info.class);
                t.object.send_state(&info.state);
                t.object.send_done();
                t.sent = Some(info);
            }
        }
    }

    /// Requests an extension that has just connected has not seen.
    pub fn pending(&self) -> impl Iterator<Item = Value> {
        self.frames.values().filter_map(|f| f.copy.as_ref()).map(|c| c.request.clone())
    }

    pub fn captured(&mut self, reply: Captured, runtime_dir: &Path) {
        let path = runtime_dir.join(format!("caelestia-gnome-preview-{}", reply.serial));
        let pixels = fs::read(&path);
        let _ = fs::remove_file(&path);
        // The shell may have dropped the frame in the meantime.
        let Some(frame) = self
            .frames
            .values_mut()
            .find(|f| f.copy.as_ref().is_some_and(|c| c.serial == reply.serial))
        else {
            return;
        };
        let buffer = frame.copy.take().unwrap().buffer;
        let (w, h) = (frame.size.0 as usize, frame.size.1 as usize);
        let res = pixels.and_then(|p| {
            // GdkPixbuf leaves out the padding after the last row.
            if !matches!(reply.channels, 3 | 4)
                || reply.stride < w * reply.channels
                || p.len() < reply.stride * (h - 1) + w * reply.channels
            {
                return Err(io::Error::other("unexpected image layout"));
            }
            let mut out = vec![0; w * h * 4];
            let rows = p.chunks(reply.stride).take(h);
            for (row, dst) in rows.zip(out.chunks_mut(w * 4)) {
                let row = &row[..w * reply.channels];
                convert(row, reply.channels, w, row.len(), dst);
            }
            buffer.write(&out, w * 4)
        });
        match res {
            Ok(()) => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                let secs = now.as_secs();
                frame.object.send_ready((secs >> 32) as u32, secs as u32, now.subsec_nanos());
            }
            Err(e) => {
                log::warn!("window preview failed: {e}");
                frame.object.send_failed();
            }
        }
    }
}

// --- Shared memory ---

/// Remembers what is behind the shell's buffers. They still exist in Mutter as well, since
/// ordinary surfaces use them too.
pub struct Shm;

impl WlShmHandler for Shm {
    fn handle_create_pool(
        &mut self,
        slf: &Rc<WlShm>,
        id: &Rc<WlShmPool>,
        fd: &Rc<OwnedFd>,
        size: i32,
    ) {
        id.set_handler(Pool(fd.clone()));
        slf.send_create_pool(id, fd, size);
    }
}

struct Pool(Rc<OwnedFd>);

impl WlShmPoolHandler for Pool {
    fn handle_create_buffer(
        &mut self,
        slf: &Rc<WlShmPool>,
        id: &Rc<WlBuffer>,
        offset: i32,
        width: i32,
        height: i32,
        stride: i32,
        format: WlShmFormat,
    ) {
        id.set_handler(ShmBuffer { fd: self.0.clone(), offset, width, height, stride, format });
        slf.send_create_buffer(id, offset, width, height, stride, format);
    }
}

#[derive(Clone)]
struct ShmBuffer {
    fd: Rc<OwnedFd>,
    offset: i32,
    width: i32,
    height: i32,
    stride: i32,
    format: WlShmFormat,
}

impl WlBufferHandler for ShmBuffer {}

impl ShmBuffer {
    fn write(&self, data: &[u8], row: usize) -> io::Result<()> {
        let file = File::from(self.fd.try_clone()?);
        for (i, line) in data.chunks(row).enumerate() {
            file.write_all_at(line, self.offset as u64 + i as u64 * self.stride as u64)?;
        }
        Ok(())
    }
}

// --- Window list ---

pub struct ToplevelManager(pub Ctx);

impl ToplevelManager {
    pub fn bind(self, manager: Rc<ZwlrForeignToplevelManagerV1>) {
        let ctx = self.0.clone();
        manager.set_handler(self);
        let ctx = &mut *ctx.borrow_mut();
        ctx.previews.toplevels.clear();
        ctx.previews.manager = Some(manager);
        ctx.previews.sync(&ctx.desktop.windows);
    }
}

impl ZwlrForeignToplevelManagerV1Handler for ToplevelManager {
    fn handle_stop(&mut self, slf: &Rc<ZwlrForeignToplevelManagerV1>) {
        self.0.borrow_mut().previews.manager = None;
        slf.send_finished();
    }
}

/// Caelestia controls windows through Hyprland's IPC and uses these only to identify them.
struct ToplevelHandler {
    window: u64,
}

impl ZwlrForeignToplevelHandleV1Handler for ToplevelHandler {
    fn handle_destroy(&mut self, slf: &Rc<ZwlrForeignToplevelHandleV1>) {
        slf.delete_id();
    }
}

fn window_of(toplevel: &Rc<ZwlrForeignToplevelHandleV1>) -> Option<u64> {
    toplevel.try_get_handler_ref::<ToplevelHandler>().ok().map(|h| h.window)
}

pub struct MappingManager;

impl HyprlandToplevelMappingManagerV1Handler for MappingManager {
    fn handle_get_window_for_toplevel_wlr(
        &mut self,
        _: &Rc<HyprlandToplevelMappingManagerV1>,
        handle: &Rc<HyprlandToplevelWindowMappingHandleV1>,
        toplevel: &Rc<ZwlrForeignToplevelHandleV1>,
    ) {
        handle.set_handler(MappingHandle);
        match window_of(toplevel) {
            Some(id) => handle.send_window_address((id >> 32) as u32, id as u32),
            None => handle.send_failed(),
        }
    }

    fn handle_destroy(&mut self, slf: &Rc<HyprlandToplevelMappingManagerV1>) {
        slf.delete_id();
    }
}

struct MappingHandle;

impl HyprlandToplevelWindowMappingHandleV1Handler for MappingHandle {
    fn handle_destroy(&mut self, slf: &Rc<HyprlandToplevelWindowMappingHandleV1>) {
        slf.delete_id();
    }
}

// --- Capture ---

pub struct ExportManager(pub Ctx);

impl ExportManager {
    fn capture(&self, object: &Rc<HyprlandToplevelExportFrameV1>, window: Option<u64>) {
        object.set_handler(FrameHandler(self.0.clone()));
        let ctx = &mut *self.0.borrow_mut();
        let Some(w) = ctx.desktop.windows.iter().find(|w| Some(w.id) == window) else {
            object.send_failed();
            return;
        };
        let scale =
            ctx.desktop.monitors.iter().find(|m| m.id == w.monitor).map_or(1.0, |m| m.scale);
        let size = preview_size(w.w, w.h, scale);
        ctx.previews
            .frames
            .insert(key(object), Frame { object: object.clone(), window: w.id, size, copy: None });
        object.send_buffer(WlShmFormat::ARGB8888, size.0 as u32, size.1 as u32, size.0 as u32 * 4);
        object.send_buffer_done();
    }
}

impl HyprlandToplevelExportManagerV1Handler for ExportManager {
    fn handle_capture_toplevel(
        &mut self,
        _: &Rc<HyprlandToplevelExportManagerV1>,
        frame: &Rc<HyprlandToplevelExportFrameV1>,
        _overlay_cursor: i32,
        handle: u32,
    ) {
        self.capture(frame, Some(handle as u64));
    }

    fn handle_capture_toplevel_with_wlr_toplevel_handle(
        &mut self,
        _: &Rc<HyprlandToplevelExportManagerV1>,
        frame: &Rc<HyprlandToplevelExportFrameV1>,
        _overlay_cursor: i32,
        handle: &Rc<ZwlrForeignToplevelHandleV1>,
    ) {
        self.capture(frame, window_of(handle));
    }

    fn handle_destroy(&mut self, slf: &Rc<HyprlandToplevelExportManagerV1>) {
        slf.delete_id();
    }
}

struct FrameHandler(Ctx);

impl HyprlandToplevelExportFrameV1Handler for FrameHandler {
    fn handle_copy(
        &mut self,
        slf: &Rc<HyprlandToplevelExportFrameV1>,
        buffer: &Rc<WlBuffer>,
        ignore_damage: i32,
    ) {
        let ctx = &mut *self.0.borrow_mut();
        let Some(frame) = ctx.previews.frames.get_mut(&key(slf)) else {
            return;
        };
        let buffer = buffer.try_get_handler_ref::<ShmBuffer>().ok().map(|b| b.clone());
        let Some(buffer) = buffer.filter(|b| {
            (b.width, b.height) == frame.size && b.format == WlShmFormat::ARGB8888
        }) else {
            log::warn!("window preview: unusable buffer");
            slf.send_failed();
            return;
        };
        ctx.previews.next_serial += 1;
        let serial = ctx.previews.next_serial;
        let request = json!({
            "t": "capture", "serial": serial, "id": frame.window,
            "w": frame.size.0, "h": frame.size.1, "now": ignore_damage != 0,
        });
        ctx.outbox.push(request.clone());
        frame.copy = Some(Copy { serial, request, buffer });
    }

    fn handle_destroy(&mut self, slf: &Rc<HyprlandToplevelExportFrameV1>) {
        let ctx = &mut *self.0.borrow_mut();
        if let Some(copy) = ctx.previews.frames.remove(&key(slf)).and_then(|f| f.copy) {
            ctx.outbox.push(json!({ "t": "captureCancel", "serial": copy.serial }));
        }
        slf.delete_id();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_are_bounded_and_keep_their_shape() {
        assert_eq!(preview_size(400, 300, 1.25), (500, 375));
        assert_eq!(preview_size(2000, 1000, 1.25), (1000, 500));
        assert_eq!(preview_size(0, 0, 1.0), (1, 1));
    }

    #[test]
    fn pixels_become_premultiplied_bgra() {
        let mut out = [0; 8];
        convert(&[255, 0, 10, 255, 200, 100, 0, 0], 4, 2, 8, &mut out);
        assert_eq!(out, [10, 0, 255, 255, 0, 0, 0, 0]);
        convert(&[1, 2, 3, 4, 5, 6], 3, 2, 6, &mut out);
        assert_eq!(out, [3, 2, 1, 255, 6, 5, 4, 255]);
    }
}
