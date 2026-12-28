//! Positions layer surfaces the way a wlr-layer-shell compositor would.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub const TOP: u32 = 1;
pub const BOTTOM: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Margins {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    pub width: i32,
    pub height: i32,
    pub anchor: u32,
    pub zone: i32,
    pub margins: Margins,
}

/// Space reserved at each monitor edge, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reserved {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

impl Spec {
    /// The edge an exclusive zone applies to, if the anchors make it unambiguous.
    fn exclusive_edge(&self) -> Option<u32> {
        const V: u32 = TOP | BOTTOM;
        const H: u32 = LEFT | RIGHT;
        match self.anchor {
            TOP => Some(TOP),
            BOTTOM => Some(BOTTOM),
            LEFT => Some(LEFT),
            RIGHT => Some(RIGHT),
            a if a == H | TOP => Some(TOP),
            a if a == H | BOTTOM => Some(BOTTOM),
            a if a == V | LEFT => Some(LEFT),
            a if a == V | RIGHT => Some(RIGHT),
            _ => None,
        }
    }

    fn place(&self, area: Rect) -> Rect {
        let m = self.margins;
        let axis = |start: i32, len: i32, size: i32, lo: bool, hi: bool, mlo: i32, mhi: i32| {
            let size = if size == 0 { len - mlo - mhi } else { size }.max(1);
            let pos = match (lo, hi) {
                (true, false) => start + mlo,
                (false, true) => start + len - size - mhi,
                (true, true) if size == (len - mlo - mhi).max(1) => start + mlo,
                _ => start + (len - size) / 2,
            };
            (pos, size)
        };
        let has = |e| self.anchor & e != 0;
        let (x, w) = axis(area.x, area.w, self.width, has(LEFT), has(RIGHT), m.left, m.right);
        let (y, h) = axis(area.y, area.h, self.height, has(TOP), has(BOTTOM), m.top, m.bottom);
        Rect { x, y, w, h }
    }
}

/// Lays out all surfaces of one monitor. Results are in the order of `specs`.
pub fn arrange(monitor: Rect, specs: &[Spec]) -> (Vec<Rect>, Reserved) {
    let mut reserved = Reserved::default();
    let mut rects = vec![Rect::default(); specs.len()];
    let usable = |r: &Reserved| Rect {
        x: monitor.x + r.left,
        y: monitor.y + r.top,
        w: (monitor.w - r.left - r.right).max(1),
        h: (monitor.h - r.top - r.bottom).max(1),
    };
    for (i, spec) in specs.iter().enumerate().filter(|(_, s)| s.zone > 0) {
        rects[i] = spec.place(usable(&reserved));
        let m = spec.margins;
        match spec.exclusive_edge() {
            Some(TOP) => reserved.top += spec.zone + m.top,
            Some(BOTTOM) => reserved.bottom += spec.zone + m.bottom,
            Some(LEFT) => reserved.left += spec.zone + m.left,
            Some(RIGHT) => reserved.right += spec.zone + m.right,
            _ => {}
        }
    }
    for (i, spec) in specs.iter().enumerate().filter(|(_, s)| s.zone <= 0) {
        let area = if spec.zone < 0 { monitor } else { usable(&reserved) };
        rects[i] = spec.place(area);
    }
    (rects, reserved)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON: Rect = Rect { x: 100, y: 0, w: 1920, h: 1080 };

    fn spec(width: i32, height: i32, anchor: u32, zone: i32) -> Spec {
        Spec { width, height, anchor, zone, ..Default::default() }
    }

    #[test]
    fn caelestia_layout() {
        // Fullscreen drawers ignoring zones, four border exclusions, a normal panel.
        let specs = [
            spec(0, 0, 15, -1),
            spec(1, 1, LEFT, 60),
            spec(1, 1, TOP, 10),
            spec(1, 1, RIGHT, 10),
            spec(1, 1, BOTTOM, 10),
            spec(0, 0, 15, 0),
        ];
        let (rects, reserved) = arrange(MON, &specs);
        assert_eq!(rects[0], MON);
        assert_eq!(reserved, Reserved { top: 10, right: 10, bottom: 10, left: 60 });
        assert_eq!(rects[5], Rect { x: 160, y: 10, w: 1850, h: 1060 });
    }

    #[test]
    fn anchors_margins_and_centering() {
        let mut s = spec(200, 50, BOTTOM | RIGHT, 0);
        s.margins = Margins { right: 5, bottom: 7, ..Default::default() };
        assert_eq!(arrange(MON, &[s]).0[0], Rect { x: 1815, y: 1023, w: 200, h: 50 });
        assert_eq!(
            arrange(MON, &[spec(200, 50, 0, 0)]).0[0],
            Rect { x: 960, y: 515, w: 200, h: 50 }
        );
    }

    #[test]
    fn corner_anchor_reserves_nothing() {
        assert_eq!(arrange(MON, &[spec(10, 10, TOP | LEFT, 30)]).1, Reserved::default());
    }
}
