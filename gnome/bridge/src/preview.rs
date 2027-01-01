//! Pictures of windows and screens. Quickshell captures windows with Hyprland's toplevel export
//! protocol, and Caelestia's screenshot tool captures screens with ext-image-copy-capture. The
//! extension paints them, and the pixels are copied into the shell's buffer here.
//!
//! Only the shell can use these, as no other program is connected to this proxy.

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
            ext_image_capture_source_v1::{
                ext_image_capture_source_v1::{ExtImageCaptureSourceV1, ExtImageCaptureSourceV1Handler},
                ext_output_image_capture_source_manager_v1::{
                    ExtOutputImageCaptureSourceManagerV1, ExtOutputImageCaptureSourceManagerV1Handler,
                },
            },
            ext_image_copy_capture_v1::{
                ext_image_copy_capture_frame_v1::{
                    ExtImageCopyCaptureFrameV1, ExtImageCopyCaptureFrameV1FailureReason,
                    ExtImageCopyCaptureFrameV1Handler,
                },
                ext_image_copy_capture_manager_v1::{
                    ExtImageCopyCaptureManagerV1, ExtImageCopyCaptureManagerV1Handler,
                    ExtImageCopyCaptureManagerV1Options,
                },
                ext_image_copy_capture_session_v1::{
                    ExtImageCopyCaptureSessionV1, ExtImageCopyCaptureSessionV1Handler,
                },
            },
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
                wl_output::{WlOutput, WlOutputTransform},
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
    object: FrameObject,
    size: (i32, i32),
    copy: Option<Copy>,
}

enum FrameObject {
    Window { object: Rc<HyprlandToplevelExportFrameV1>, id: u64 },
    Screen { object: Rc<ExtImageCopyCaptureFrameV1>, monitor: String },
}

impl FrameObject {
    fn ready(&self, (w, h): (i32, i32)) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let (hi, lo) = ((now.as_secs() >> 32) as u32, now.as_secs() as u32);
        match self {
            Self::Window { object, .. } => object.send_ready(hi, lo, now.subsec_nanos()),
            Self::Screen { object, .. } => {
                object.send_transform(WlOutputTransform::NORMAL);
                object.send_damage(0, 0, w, h);
                object.send_presentation_time(hi, lo, now.subsec_nanos());
                object.send_ready();
            }
        }
    }

    fn failed(&self) {
        match self {
            Self::Window { object, .. } => object.send_failed(),
            Self::Screen { object, .. } => {
                object.send_failed(ExtImageCopyCaptureFrameV1FailureReason::UNKNOWN)
            }
        }
    }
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
    /// Asks the extension for the pixels of a frame, now that there is a place for them.
    fn copy(&mut self, frame: usize, buffer: Option<&Rc<WlBuffer>>, now: bool) -> Option<Value> {
        let frame = self.frames.get_mut(&frame)?;
        let buffer = buffer
            .and_then(|b| b.try_get_handler_ref::<ShmBuffer>().ok().map(|b| b.clone()))
            .filter(|b| (b.width, b.height) == frame.size && b.format == WlShmFormat::ARGB8888);
        let Some(buffer) = buffer else {
            log::warn!("capture: unusable buffer");
            frame.object.failed();
            return None;
        };
        self.next_serial += 1;
        let serial = self.next_serial;
        let (w, h) = frame.size;
        let request = match &frame.object {
            FrameObject::Window { id, .. } => {
                json!({ "t": "capture", "serial": serial, "id": id, "w": w, "h": h, "now": now })
            }
            FrameObject::Screen { monitor, .. } => {
                json!({ "t": "captureScreen", "serial": serial, "monitor": monitor, "w": w, "h": h })
            }
        };
        frame.copy = Some(Copy { serial, request: request.clone(), buffer });
        Some(request)
    }

    /// The shell no longer wants a frame.
    fn forget(&mut self, frame: usize) -> Option<Value> {
        let copy = self.frames.remove(&frame)?.copy?;
        Some(json!({ "t": "captureCancel", "serial": copy.serial }))
    }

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
            Ok(()) => frame.object.ready(frame.size),
            Err(e) => {
                log::warn!("capture failed: {e}");
                frame.object.failed();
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
        let target = FrameObject::Window { object: object.clone(), id: w.id };
        ctx.previews.frames.insert(key(object), Frame { object: target, size, copy: None });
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
        let request = ctx.previews.copy(key(slf), Some(buffer), ignore_damage != 0);
        ctx.outbox.extend(request);
    }

    fn handle_destroy(&mut self, slf: &Rc<HyprlandToplevelExportFrameV1>) {
        let ctx = &mut *self.0.borrow_mut();
        let cancel = ctx.previews.forget(key(slf));
        ctx.outbox.extend(cancel);
        slf.delete_id();
    }
}

// --- Capture of screens ---

pub struct ScreenSourceManager(pub Ctx);

impl ExtOutputImageCaptureSourceManagerV1Handler for ScreenSourceManager {
    fn handle_create_source(
        &mut self,
        _: &Rc<ExtOutputImageCaptureSourceManagerV1>,
        source: &Rc<ExtImageCaptureSourceV1>,
        output: &Rc<WlOutput>,
    ) {
        source.set_handler(ScreenSource(self.0.borrow().output_name(output)));
    }

    fn handle_destroy(&mut self, slf: &Rc<ExtOutputImageCaptureSourceManagerV1>) {
        slf.delete_id();
    }
}

struct ScreenSource(Option<String>);

impl ExtImageCaptureSourceV1Handler for ScreenSource {
    fn handle_destroy(&mut self, slf: &Rc<ExtImageCaptureSourceV1>) {
        slf.delete_id();
    }
}

pub struct ScreenCaptureManager(pub Ctx);

impl ExtImageCopyCaptureManagerV1Handler for ScreenCaptureManager {
    fn handle_create_session(
        &mut self,
        _: &Rc<ExtImageCopyCaptureManagerV1>,
        session: &Rc<ExtImageCopyCaptureSessionV1>,
        source: &Rc<ExtImageCaptureSourceV1>,
        _: ExtImageCopyCaptureManagerV1Options,
    ) {
        let name = source.try_get_handler_ref::<ScreenSource>().ok().and_then(|s| s.0.clone());
        let ctx = self.0.borrow();
        let monitor = ctx.desktop.monitors.iter().find(|m| Some(&m.name) == name.as_ref());
        let target = monitor.map(|m| {
            let px = |n: i32| (n as f64 * m.scale).round() as i32;
            (m.name.clone(), (px(m.w), px(m.h)))
        });
        session.set_handler(ScreenSession { ctx: self.0.clone(), target: target.clone() });
        let Some((_, (w, h))) = target else {
            session.send_stopped();
            return;
        };
        session.send_buffer_size(w as u32, h as u32);
        session.send_shm_format(WlShmFormat::ARGB8888);
        session.send_done();
    }

    fn handle_destroy(&mut self, slf: &Rc<ExtImageCopyCaptureManagerV1>) {
        slf.delete_id();
    }
}

struct ScreenSession {
    ctx: Ctx,
    target: Option<(String, (i32, i32))>,
}

impl ExtImageCopyCaptureSessionV1Handler for ScreenSession {
    fn handle_create_frame(
        &mut self,
        _: &Rc<ExtImageCopyCaptureSessionV1>,
        frame: &Rc<ExtImageCopyCaptureFrameV1>,
    ) {
        frame.set_handler(ScreenFrame { ctx: self.ctx.clone(), buffer: None });
        let Some((monitor, size)) = self.target.clone() else {
            return; // fails once it is captured
        };
        let object = FrameObject::Screen { object: frame.clone(), monitor };
        let frames = &mut self.ctx.borrow_mut().previews.frames;
        frames.insert(key(frame), Frame { object, size, copy: None });
    }

    fn handle_destroy(&mut self, slf: &Rc<ExtImageCopyCaptureSessionV1>) {
        slf.delete_id();
    }
}

struct ScreenFrame {
    ctx: Ctx,
    buffer: Option<Rc<WlBuffer>>,
}

impl ExtImageCopyCaptureFrameV1Handler for ScreenFrame {
    fn handle_attach_buffer(
        &mut self,
        _: &Rc<ExtImageCopyCaptureFrameV1>,
        buffer: &Rc<WlBuffer>,
    ) {
        self.buffer = Some(buffer.clone());
    }

    /// Every picture is complete, so it does not matter what the shell still has.
    fn handle_damage_buffer(
        &mut self,
        _: &Rc<ExtImageCopyCaptureFrameV1>,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
    ) {
    }

    fn handle_capture(&mut self, slf: &Rc<ExtImageCopyCaptureFrameV1>) {
        let ctx = &mut *self.ctx.borrow_mut();
        if !ctx.previews.frames.contains_key(&key(slf)) {
            slf.send_failed(ExtImageCopyCaptureFrameV1FailureReason::STOPPED);
            return;
        }
        let request = ctx.previews.copy(key(slf), self.buffer.as_ref(), true);
        ctx.outbox.extend(request);
    }

    fn handle_destroy(&mut self, slf: &Rc<ExtImageCopyCaptureFrameV1>) {
        let ctx = &mut *self.ctx.borrow_mut();
        let cancel = ctx.previews.forget(key(slf));
        ctx.outbox.extend(cancel);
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
