//! Presents GNOME's window and workspace state in Hyprland's IPC format.

use {
    crate::layout::Rect,
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
    std::collections::HashMap,
};

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Monitor {
    pub id: i32,
    pub name: String,
    pub description: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: f64,
    pub refresh: f64,
    pub focused: bool,
}

impl Monitor {
    pub fn rect(&self) -> Rect {
        Rect { x: self.x, y: self.y, w: self.w, h: self.h }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Window {
    pub id: u64,
    pub class: String,
    pub title: String,
    pub ws: i32,
    pub monitor: i32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub pid: i32,
    pub fullscreen: bool,
    pub maximized: bool,
    pub pinned: bool,
    pub hidden: bool,
    pub focused: bool,
    pub xwayland: bool,
    pub order: i32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Keyboard {
    /// Comma separated XKB layouts, in GNOME's input source order.
    pub layouts: String,
    pub variants: String,
    pub index: i32,
    pub keymap: String,
    pub caps: bool,
    pub num: bool,
}

/// A button that another extension added to GNOME's panel.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct PanelItem {
    pub id: String,
    pub title: String,
    /// Path or name.
    pub icon: String,
    pub text: String,
    /// Of the icon, from 0 to 1. Extensions use it to show that something is off.
    pub opacity: f64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Desktop {
    pub monitors: Vec<Monitor>,
    pub workspaces: i32,
    pub active: i32,
    pub windows: Vec<Window>,
    pub keyboard: Keyboard,
    pub cursor: (i32, i32),
    pub panel: Vec<PanelItem>,
}

/// What a request on the command socket asks for.
#[derive(Debug, PartialEq)]
pub enum Action {
    /// Message for the GNOME extension.
    Extension(Value),
    /// A `global` dispatch, addressed as `appid:name`.
    Shortcut(String),
}

/// Newlines would break the line based event socket.
fn clean(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

fn ws_json(index: i32) -> Value {
    let name = (index + 1).to_string();
    json!({ "id": index + 1, "name": name, "address": name })
}

impl Desktop {
    pub fn focused_monitor(&self) -> Option<&Monitor> {
        self.monitors.iter().find(|m| m.focused).or(self.monitors.first())
    }

    fn active_window(&self) -> Option<&Window> {
        self.windows.iter().find(|w| w.focused)
    }

    /// Windows shown on every workspace report as being on the active one.
    fn ws_of(&self, w: &Window) -> i32 {
        if w.ws < 0 { self.active } else { w.ws }
    }

    fn monitors_json(&self) -> Value {
        let focused = self.focused_monitor().map(|m| m.id);
        self.monitors
            .iter()
            .map(|m| {
                json!({
                    "id": m.id, "name": m.name, "description": m.description,
                    "x": m.x, "y": m.y,
                    "width": (m.w as f64 * m.scale).round() as i32,
                    "height": (m.h as f64 * m.scale).round() as i32,
                    "scale": m.scale, "refreshRate": m.refresh,
                    "transform": 0, "reserved": [0, 0, 0, 0], "dpmsStatus": true,
                    "focused": Some(m.id) == focused,
                    "activeWorkspace": ws_json(self.active),
                    "specialWorkspace": { "id": 0, "name": "", "address": "" },
                })
            })
            .collect()
    }

    fn workspaces_json(&self) -> Value {
        let mon = self.focused_monitor();
        (0..self.workspaces)
            .map(|i| {
                let on: Vec<_> = self.windows.iter().filter(|w| self.ws_of(w) == i).collect();
                let mut ws = ws_json(i);
                let extra = json!({
                    "type": "normal",
                    "monitor": mon.map(|m| m.name.as_str()).unwrap_or(""),
                    "monitorID": mon.map(|m| m.id).unwrap_or(0),
                    "windows": on.len(),
                    "hasfullscreen": on.iter().any(|w| w.fullscreen),
                    "ispersistent": false,
                });
                ws.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
                ws
            })
            .collect()
    }

    fn client_json(&self, w: &Window) -> Value {
        json!({
            "address": format!("0x{:x}", w.id), "mapped": true, "hidden": w.hidden,
            "at": [w.x, w.y], "size": [w.w, w.h],
            "workspace": ws_json(self.ws_of(w)),
            // Every GNOME window floats.
            "floating": true, "pseudo": false, "monitor": w.monitor,
            "class": w.class, "title": w.title,
            "initialClass": w.class, "initialTitle": w.title,
            "pid": w.pid, "xwayland": w.xwayland, "pinned": w.pinned,
            "fullscreen": if w.fullscreen { 2 } else if w.maximized { 1 } else { 0 },
            "fullscreenClient": if w.fullscreen { 2 } else { 0 },
            "grouped": [], "tags": [], "swallowing": "0x0", "focusHistoryID": w.order,
        })
    }

    fn clients_json(&self) -> Value {
        self.windows.iter().map(|w| self.client_json(w)).collect()
    }

    fn devices_json(&self) -> Value {
        let k = &self.keyboard;
        json!({
            "mice": [], "tablets": [], "touch": [], "switches": [],
            "keyboards": [{
                "address": "0x1", "name": "gnome-keyboard", "rules": "", "model": "",
                "layout": k.layouts, "variant": k.variants, "options": "",
                "active_keymap": k.keymap, "active_layout_index": k.index,
                "capsLock": k.caps, "numLock": k.num, "main": true,
            }],
        })
    }

    /// Events that take a Hyprland client from `old` to `self`.
    pub fn events_since(&self, old: &Desktop) -> Vec<String> {
        let mut ev = vec![];

        for m in &self.monitors {
            if !old.monitors.iter().any(|o| o.name == m.name) {
                ev.push(format!("monitoradded>>{}", m.name));
                ev.push(format!("monitoraddedv2>>{},{},{}", m.id, m.name, clean(&m.description)));
            }
        }
        for m in &old.monitors {
            if !self.monitors.iter().any(|n| n.name == m.name) {
                ev.push(format!("monitorremoved>>{}", m.name));
            }
        }

        for i in old.workspaces..self.workspaces {
            let n = i + 1;
            ev.push(format!("createworkspace>>{n}"));
            ev.push(format!("createworkspacev2>>{n},{n}"));
        }

        let before: HashMap<u64, &Window> = old.windows.iter().map(|w| (w.id, w)).collect();
        let after: HashMap<u64, &Window> = self.windows.iter().map(|w| (w.id, w)).collect();
        for w in &old.windows {
            if !after.contains_key(&w.id) {
                ev.push(format!("closewindow>>{:x}", w.id));
            }
        }
        for w in &self.windows {
            let (id, ws, title) = (w.id, self.ws_of(w) + 1, clean(&w.title));
            let Some(o) = before.get(&id) else {
                ev.push(format!("openwindow>>{id:x},{ws},{},{title}", w.class.replace(',', " ")));
                continue;
            };
            if old.ws_of(o) + 1 != ws {
                ev.push(format!("movewindow>>{id:x},{ws}"));
                ev.push(format!("movewindowv2>>{id:x},{ws},{ws}"));
            }
            if o.title != w.title || o.class != w.class {
                ev.push(format!("windowtitle>>{id:x}"));
                ev.push(format!("windowtitlev2>>{id:x},{title}"));
            }
            if o.fullscreen != w.fullscreen || o.maximized != w.maximized {
                ev.push(format!("fullscreen>>{}", w.fullscreen as i32));
            }
            if o.pinned != w.pinned {
                ev.push(format!("pin>>{id:x},{}", w.pinned as i32));
            }
        }

        let (of, nf) = (old.focused_monitor(), self.focused_monitor());
        if let Some(m) = nf
            && of.map(|o| &o.name) != Some(&m.name)
        {
            ev.push(format!("focusedmon>>{},{}", m.name, self.active + 1));
        }
        if self.active != old.active {
            let n = self.active + 1;
            ev.push(format!("workspace>>{n}"));
            ev.push(format!("workspacev2>>{n},{n}"));
        }
        // Workspaces may only go away once nothing refers to them any more.
        for i in self.workspaces..old.workspaces {
            let n = i + 1;
            ev.push(format!("destroyworkspace>>{n}"));
            ev.push(format!("destroyworkspacev2>>{n},{n}"));
        }

        let key = |w: Option<&Window>| w.map(|w| (w.id, w.class.clone(), w.title.clone()));
        if key(self.active_window()) != key(old.active_window()) {
            match self.active_window() {
                Some(w) => {
                    ev.push(format!("activewindow>>{},{}", w.class, clean(&w.title)));
                    ev.push(format!("activewindowv2>>{:x}", w.id));
                }
                None => {
                    ev.push("activewindow>>,".into());
                    ev.push("activewindowv2>>".into());
                }
            }
        }

        let geometry = |d: &Desktop| {
            d.monitors.iter().map(|m| (m.rect(), m.scale.to_bits())).collect::<Vec<_>>()
        };
        if geometry(self) != geometry(old) {
            ev.push("monitorlayoutchanged>>".into());
        }
        if self.keyboard != old.keyboard {
            ev.push(format!("activelayout>>gnome-keyboard,{}", self.keyboard.keymap));
        }
        // Not one of Hyprland's. JSON escapes newlines.
        if self.panel != old.panel {
            ev.push(self.panel_event());
        }
        ev
    }

    pub fn panel_event(&self) -> String {
        format!("panelitems>>{}", json!(self.panel))
    }

    /// Answers one request, which may be a batch.
    pub fn request(&self, req: &str) -> (String, Vec<Action>) {
        let mut actions = vec![];
        let reply = match req.trim_start_matches('/').strip_prefix("[[BATCH]]") {
            Some(batch) => split_batch(batch)
                .iter()
                .map(|r| self.single(r, &mut actions))
                .collect::<Vec<_>>()
                .join("\n\n\n"),
            None => self.single(req, &mut actions),
        };
        (reply, actions)
    }

    fn single(&self, req: &str, actions: &mut Vec<Action>) -> String {
        let req = req.trim();
        // Flags such as `j/` precede the command.
        let cmd = match req.split_once('/') {
            Some((flags, rest)) if flags.chars().all(|c| c.is_ascii_alphabetic()) => rest,
            _ => req,
        };
        let (name, arg) = cmd.split_once(' ').unwrap_or((cmd, ""));
        match name {
            "status" => json!({ "configProvider": "lua" }).to_string(),
            "version" => json!({ "tag": "caelestia-gnome-bridge" }).to_string(),
            "monitors" => self.monitors_json().to_string(),
            "workspaces" => self.workspaces_json().to_string(),
            "clients" => self.clients_json().to_string(),
            "devices" => self.devices_json().to_string(),
            "panelitems" => json!(self.panel).to_string(),
            "descriptions" | "layers" | "binds" => "[]".into(),
            "activeworkspace" => ws_json(self.active).to_string(),
            "activewindow" => self
                .active_window()
                .map(|w| self.client_json(w).to_string())
                .unwrap_or("{}".into()),
            "cursorpos" => json!({ "x": self.cursor.0, "y": self.cursor.1 }).to_string(),
            "locked" => json!({ "locked": false }).to_string(),
            "getoption" if arg == "input:kb_layout" => {
                json!({ "option": arg, "str": self.keyboard.layouts, "set": true }).to_string()
            }
            "getoption" => json!({ "option": arg, "int": 0, "set": false }).to_string(),
            "switchxkblayout" => {
                let index = arg.split(' ').next_back().and_then(|i| i.parse::<i32>().ok());
                if let Some(index) = index {
                    actions.push(Action::Extension(json!({ "t": "layout", "index": index })));
                }
                "ok".into()
            }
            "dispatch" => match self.dispatch(arg) {
                Some(a) => {
                    actions.push(a);
                    "ok".into()
                }
                None => format!("not supported on GNOME: {arg}"),
            },
            // Compositor styling has no GNOME counterpart, so accept and ignore it.
            "eval" | "keyword" | "reload" => "ok".into(),
            _ => "unknown request".into(),
        }
    }

    fn target_ws(&self, spec: &str) -> Option<i32> {
        let relative = spec.trim_start_matches(['r', 'e', 'm']);
        let last = (self.workspaces - 1).max(0);
        if relative.starts_with(['+', '-']) {
            Some((self.active + relative.parse::<i32>().ok()?).clamp(0, last))
        } else {
            let n = spec.parse::<i32>().ok()?;
            (n > 0).then(|| (n - 1).min(last))
        }
    }

    fn dispatch(&self, arg: &str) -> Option<Action> {
        let (func, args) = parse_lua_call(arg)?;
        let window = || {
            let addr = args.get("window")?.strip_prefix("address:0x")?;
            u64::from_str_radix(addr, 16).ok()
        };
        let msg = match func.as_str() {
            "hl.dsp.focus" => {
                json!({ "t": "focusWs", "index": self.target_ws(args.get("workspace")?)? })
            }
            "hl.dsp.window.move" => json!({
                "t": "moveWin", "id": window()?,
                "index": self.target_ws(args.get("workspace")?)?,
                "follow": args.get("follow").is_some_and(|f| f == "true"),
            }),
            "hl.dsp.window.float" => json!({ "t": "toggleMax", "id": window()? }),
            "hl.dsp.window.pin" => json!({ "t": "togglePin", "id": window()? }),
            "hl.dsp.window.kill" | "hl.dsp.window.close" => {
                json!({ "t": "close", "id": window()? })
            }
            // What GNOME itself has to start: "take-screenshot", "annotate" or "pick-colour"
            "gnome.tool" => json!({ "t": "tool", "name": args.get("")? }),
            // See gnome/scripts/wl-copy
            "gnome.clipboard" => {
                let (file, mime) = args.get("")?.split_once(' ')?;
                json!({ "t": "clipboard", "file": file.parse::<u32>().ok()?, "mime": mime })
            }
            "gnome.panel.open" => json!({ "t": "panelOpen", "id": args.get("")? }),
            "hl.dsp.global" => return Some(Action::Shortcut(args.get("")?.clone())),
            _ => return None,
        };
        Some(Action::Extension(msg))
    }
}

/// Splits on `;` outside of string literals.
fn split_batch(batch: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut escaped) = (vec![], String::new(), false, false);
    for c in batch.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ';' if !quoted => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out.retain(|s| !s.trim().is_empty());
    out
}

/// Parses `name({ key = "value", other = true })` and `name("value")`; the positional
/// argument of the latter is stored under the empty key.
fn parse_lua_call(src: &str) -> Option<(String, HashMap<String, String>)> {
    let (name, rest) = src.trim().split_once('(')?;
    let body = rest.trim_end().strip_suffix(')')?.trim();
    let body = match body.strip_prefix('{') {
        Some(b) => b.strip_suffix('}')?,
        None => body,
    };
    let mut args = HashMap::new();
    let (mut key, mut val, mut quoted) = (String::new(), String::new(), false);
    let mut chars = body.chars();
    loop {
        let c = chars.next();
        match c {
            Some('"') => quoted = !quoted,
            Some('\\') if quoted => val.extend(chars.next()),
            Some('=') if !quoted => key = std::mem::take(&mut val).trim().to_string(),
            Some(',') | None if !quoted => {
                let value = std::mem::take(&mut val).trim().to_string();
                if !value.is_empty() {
                    args.insert(std::mem::take(&mut key), value);
                }
            }
            None => return None,
            Some(c) => val.push(c),
        }
        if c.is_none() {
            return Some((name.trim().to_string(), args));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk() -> Desktop {
        Desktop {
            monitors: vec![Monitor {
                name: "eDP-1".into(), w: 1920, h: 1080, scale: 1.0, focused: true,
                ..Default::default()
            }],
            workspaces: 3,
            active: 1,
            windows: vec![Window {
                id: 0xab, class: "org.gnome.Nautilus".into(), title: "Home, sweet".into(),
                ws: 1, focused: true, ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn ext(v: Value) -> Vec<Action> {
        vec![Action::Extension(v)]
    }

    #[test]
    fn dispatches() {
        let d = desk();
        let run = |s: &str| d.request(&format!("dispatch {s}")).1;
        assert_eq!(run(r#"hl.dsp.focus({ workspace = "3" })"#), ext(json!({"t":"focusWs","index":2})));
        assert_eq!(run(r#"hl.dsp.focus({ workspace = "r-1" })"#), ext(json!({"t":"focusWs","index":0})));
        assert_eq!(run(r#"hl.dsp.focus({ workspace = "r+9" })"#), ext(json!({"t":"focusWs","index":2})));
        assert_eq!(
            run(r#"hl.dsp.window.move({ window = "address:0xab", workspace = "1", follow = true })"#),
            ext(json!({"t":"moveWin","id":0xab,"index":0,"follow":true}))
        );
        assert_eq!(
            run(r#"hl.dsp.global("caelestia:launcher")"#),
            vec![Action::Shortcut("caelestia:launcher".into())]
        );
        assert_eq!(
            run(r#"gnome.panel.open("a@b.c")"#),
            ext(json!({"t":"panelOpen","id":"a@b.c"}))
        );
        assert_eq!(
            run(r#"gnome.clipboard("12 image/png")"#),
            ext(json!({"t":"clipboard","file":12,"mime":"image/png"}))
        );
        assert!(run(r#"gnome.clipboard("../12 image/png")"#).is_empty());
        assert!(d.request("dispatch garbage(").0.starts_with("not supported"));
    }

    #[test]
    fn batches_keep_reply_count() {
        let d = desk();
        let (reply, _) = d.request("[[BATCH]]j/cursorpos;eval hl.bind(\"a;b\", 1);j/clients;");
        let parts: Vec<_> = reply.split("\n\n\n").collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[1], "ok");
        let clients: Value = serde_json::from_str(parts[2]).unwrap();
        assert_eq!(clients[0]["address"], "0xab");
        assert_eq!(clients[0]["workspace"]["address"], "2");
    }

    #[test]
    fn panel_items_fit_on_one_line() {
        let old = desk();
        let mut new = desk();
        new.panel.push(PanelItem { id: "a".into(), text: "1\n2".into(), ..Default::default() });
        let events = new.events_since(&old);
        let sent = events[0].strip_prefix("panelitems>>").unwrap();
        assert!(events.len() == 1 && !sent.contains('\n'));
        assert_eq!(new.request("j/panelitems").0, sent);
        assert_eq!(old.request("j/panelitems").0, "[]");
    }

    #[test]
    fn events_are_ordered() {
        let old = desk();
        let mut new = desk();
        new.workspaces = 4;
        new.active = 3;
        new.windows[0].ws = 3;
        new.windows.push(Window { id: 0xcd, class: "x".into(), title: "a\nb".into(), ws: 3, ..Default::default() });
        let ev = new.events_since(&old);
        let pos = |p: &str| ev.iter().position(|e| e.starts_with(p)).unwrap_or_else(|| panic!("{p}: {ev:?}"));
        assert!(pos("createworkspacev2>>4,4") < pos("movewindowv2>>ab,4,4"));
        assert!(pos("openwindow>>cd,4,x,a b") < pos("workspacev2>>4,4"));
        let back = old.events_since(&new);
        assert_eq!(back.last().unwrap(), "destroyworkspacev2>>4,4");
        assert!(back.contains(&"closewindow>>cd".to_string()));
        assert!(old.events_since(&old).is_empty());
    }
}
