//! Layer-surface state and geometry.

use crate::{Shared, to_extension};
use serde_json::{Value, json};
use std::rc::Rc;
use wl_proxy::protocols::wlr_layer_shell_unstable_v1::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1;

pub const TOP: u32 = 1;
pub const BOTTOM: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Props {
    pub size: (i32, i32),
    pub anchor: u32,
    pub zone: i32,
    /// top, right, bottom, left
    pub margin: [i32; 4],
    pub keyboard: u32,
    pub layer: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub struct Layer {
    pub id: u64,
    pub surface: Rc<ZwlrLayerSurfaceV1>,
    pub output: Option<String>,
    pub namespace: String,
    pub pending: Props,
    pub current: Props,
    /// Size last sent to the client; None until the first configure
    pub configured: Option<(i32, i32)>,
    pub committed: bool,
    announced: Option<Value>,
}

impl Layer {
    pub fn new(id: u64, surface: Rc<ZwlrLayerSurfaceV1>, output: Option<String>, namespace: &str, layer: u32) -> Self {
        let props = Props { layer, ..Default::default() };
        Layer {
            id,
            surface,
            output,
            namespace: namespace.into(),
            pending: props.clone(),
            current: props,
            configured: None,
            committed: false,
            announced: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub rect: Rect,
}

#[derive(Default)]
pub struct Layers {
    pub list: Vec<Layer>,
    pub monitors: Vec<Monitor>,
    pub next_serial: u32,
    struts: Option<Value>,
}

/// Serials from here on are made up by the bridge and unknown to mutter.
pub const SYNTHETIC: u32 = 0xf000_0000;

/// The edge a surface reserves space on, following the layer-shell rules.
fn exclusive_edge(anchor: u32) -> Option<u32> {
    match anchor {
        TOP | BOTTOM | LEFT | RIGHT => Some(anchor),
        a if a == TOP | LEFT | RIGHT => Some(TOP),
        a if a == BOTTOM | LEFT | RIGHT => Some(BOTTOM),
        a if a == LEFT | TOP | BOTTOM => Some(LEFT),
        a if a == RIGHT | TOP | BOTTOM => Some(RIGHT),
        _ => None,
    }
}

fn place(p: &Props, area: Rect) -> Rect {
    let [mt, mr, mb, ml] = p.margin;
    let axis = |lo: bool, hi: bool, start: i32, len: i32, size: i32, mlo: i32, mhi: i32| {
        if size == 0 {
            return (start + mlo, (len - mlo - mhi).max(1));
        }
        let pos = match (lo, hi) {
            (true, false) => start + mlo,
            (false, true) => start + len - size - mhi,
            _ => start + (len - size) / 2,
        };
        (pos, size)
    };
    let has = |e| p.anchor & e != 0;
    let (x, w) = axis(has(LEFT), has(RIGHT), area.x, area.w, p.size.0, ml, mr);
    let (y, h) = axis(has(TOP), has(BOTTOM), area.y, area.h, p.size.1, mt, mb);
    Rect { x, y, w, h }
}

/// Places all surfaces of one monitor. Returns the reserved space (top, right, bottom,
/// left) and each surface's rectangle, in the order given.
fn arrange(mon: Rect, props: &[&Props]) -> ([i32; 4], Vec<Rect>) {
    let mut area = mon;
    let mut out = vec![Rect::default(); props.len()];
    for (i, p) in props.iter().enumerate().filter(|(_, p)| p.zone > 0) {
        out[i] = place(p, area);
        let [mt, mr, mb, ml] = p.margin;
        match exclusive_edge(p.anchor) {
            Some(TOP) => {
                area.y += p.zone + mt;
                area.h -= p.zone + mt;
            }
            Some(BOTTOM) => area.h -= p.zone + mb,
            Some(LEFT) => {
                area.x += p.zone + ml;
                area.w -= p.zone + ml;
            }
            Some(RIGHT) => area.w -= p.zone + mr,
            _ => {}
        }
    }
    for (i, p) in props.iter().enumerate().filter(|(_, p)| p.zone <= 0) {
        out[i] = place(p, if p.zone < 0 { mon } else { area });
    }
    let struts = [
        area.y - mon.y,
        mon.x + mon.w - area.x - area.w,
        mon.y + mon.h - area.y - area.h,
        area.x - mon.x,
    ];
    (struts, out)
}

impl Layers {
    pub fn set_monitors(&mut self, v: &Value) {
        let int = |v: &Value| v.as_i64().unwrap_or(0) as i32;
        self.monitors = v
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| Monitor {
                name: m["name"].as_str().unwrap_or_default().into(),
                rect: Rect { x: int(&m["x"]), y: int(&m["y"]), w: int(&m["w"]), h: int(&m["h"]) },
            })
            .collect();
    }

    pub fn get(&mut self, id: u64) -> Option<&mut Layer> {
        self.list.iter_mut().find(|l| l.id == id)
    }

    fn monitor_of(&self, l: &Layer) -> usize {
        self.monitors.iter().position(|m| Some(&m.name) == l.output.as_ref()).unwrap_or(0)
    }
}

/// Recomputes all geometry, then tells clients and the extension what changed.
/// `xdg_configure` carries mutter's serial for a surface that must be configured now.
pub fn relayout_with(ctx: &Shared, xdg_configure: Option<(u64, u32)>) {
    let mut configures = Vec::new();
    let mut messages = Vec::new();
    {
        let c = &mut *ctx.borrow_mut();
        let l = &mut c.layers;
        let mut struts = Vec::new();
        for (mi, mon) in l.monitors.clone().iter().enumerate() {
            let idx: Vec<usize> = (0..l.list.len())
                .filter(|&i| l.list[i].committed && l.monitor_of(&l.list[i]) == mi)
                .collect();
            let props: Vec<&Props> = idx.iter().map(|&i| &l.list[i].current).collect();
            let (strut, rects) = arrange(mon.rect, &props);
            struts.push(json!({"monitor": mon.name, "top": strut[0], "right": strut[1],
                               "bottom": strut[2], "left": strut[3]}));
            for (i, r) in idx.into_iter().zip(rects) {
                let serial = xdg_configure.filter(|(id, _)| *id == l.list[i].id).map(|(_, s)| s);
                let known = l.list[i].configured;
                if serial.is_some() || known.is_some_and(|s| s != (r.w, r.h)) {
                    let serial = serial.unwrap_or_else(|| {
                        l.next_serial = (l.next_serial + 1) & 0x0fff_ffff;
                        SYNTHETIC | l.next_serial
                    });
                    l.list[i].configured = Some((r.w, r.h));
                    configures.push((l.list[i].surface.clone(), serial, r));
                }
                let s = &mut l.list[i];
                let msg = json!({"t": "layer", "id": s.id, "ns": s.namespace, "monitor": mi, "layer": s.current.layer,
                    "keyboard": s.current.keyboard, "x": r.x, "y": r.y, "w": r.w, "h": r.h});
                if s.announced.as_ref() != Some(&msg) {
                    s.announced = Some(msg.clone());
                    messages.push(msg);
                }
            }
        }
        let struts = json!({"t": "struts", "struts": struts});
        if l.struts.as_ref() != Some(&struts) {
            l.struts = Some(struts.clone());
            messages.push(struts);
        }
    }
    for (s, serial, r) in configures {
        s.send_configure(serial, r.w as u32, r.h as u32);
    }
    messages.iter().for_each(to_extension);
}

pub fn relayout(ctx: &Shared) {
    relayout_with(ctx, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    const MON: Rect = Rect { x: 100, y: 0, w: 1440, h: 900 };
    fn p(anchor: u32, size: (i32, i32), zone: i32) -> Props {
        Props { anchor, size, zone, ..Default::default() }
    }

    #[test]
    fn full_screen_surface_ignores_reserved_space() {
        let bar = p(LEFT, (1, 1), 60);
        let full = p(15, (0, 0), -1);
        let (s, r) = arrange(MON, &[&bar, &full]);
        assert_eq!(s, [0, 0, 0, 60]);
        assert_eq!(r[1], MON);
        assert_eq!(r[0], Rect { x: 100, y: 449, w: 1, h: 1 });
    }

    #[test]
    fn zones_on_all_edges_add_up() {
        let z: Vec<Props> = [LEFT, TOP, RIGHT, BOTTOM].iter().map(|&a| p(a, (1, 1), 10)).collect();
        let normal = p(15, (0, 0), 0);
        let mut v: Vec<&Props> = z.iter().collect();
        v.push(&normal);
        let (s, r) = arrange(MON, &v);
        assert_eq!(s, [10, 10, 10, 10]);
        assert_eq!(r[4], Rect { x: 110, y: 10, w: 1420, h: 880 });
    }

    #[test]
    fn margins_and_corner_anchors() {
        let mut c = p(TOP | RIGHT, (200, 100), 0);
        c.margin = [5, 7, 0, 0];
        let (s, r) = arrange(MON, &[&c]);
        assert_eq!(s, [0; 4]);
        assert_eq!(r[0], Rect { x: 1540 - 200 - 7, y: 5, w: 200, h: 100 });
    }
}
