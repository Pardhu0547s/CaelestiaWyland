//! The parts of Hyprland's IPC that Caelestia uses, backed by GNOME state.

use crate::to_extension;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

pub const INSTANCE: &str = "caelestia-gnome";

fn socket_dir() -> PathBuf {
    let run = std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR is not set");
    PathBuf::from(run).join("hypr").join(INSTANCE)
}

pub struct Hypr {
    requests: UnixListener,
    events: UnixListener,
    listeners: Vec<UnixStream>,
    state: Value,
    /// The shell was told of a new focused monitor and has not reacted yet
    focus_unseen: Cell<bool>,
    /// Requests only the extension can answer, by the number they were sent with
    asked: HashMap<u64, UnixStream>,
    last_ask: u64,
}

/// Newlines would end an event early.
fn clean(v: &Value) -> String {
    v.as_str().unwrap_or_default().replace(['\n', '\r'], " ")
}

fn by_key<'a>(state: &'a Value, list: &str, key: &str) -> BTreeMap<String, &'a Value> {
    state[list]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| (v[key].as_str().map(String::from).unwrap_or_else(|| v[key].to_string()), v))
        .collect()
}

/// Lists the events that lead from one state to the next.
fn diff(old: &Value, new: &Value) -> Vec<String> {
    let mut ev = Vec::new();
    let (ows, nws) = (by_key(old, "workspaces", "id"), by_key(new, "workspaces", "id"));
    let (owin, nwin) = (by_key(old, "windows", "id"), by_key(new, "windows", "id"));
    let (omon, nmon) = (by_key(old, "monitors", "name"), by_key(new, "monitors", "name"));

    for (name, m) in &nmon {
        if !omon.contains_key(name) {
            ev.push(format!("monitoraddedv2>>{},{name},{name}", m["id"]));
            ev.push(format!("monitoradded>>{name}"));
        }
    }
    for id in nws.keys().filter(|id| !ows.contains_key(*id)) {
        ev.push(format!("createworkspacev2>>{id},{id}"));
        ev.push(format!("createworkspace>>{id}"));
    }
    for (id, w) in &nwin {
        match owin.get(id) {
            None => {
                ev.push(format!("openwindow>>{id},{},{},{}", w["ws"], clean(&w["class"]).replace(',', " "), clean(&w["title"])));
            }
            Some(o) => {
                // Workspaces span all monitors on GNOME, so a window can change monitor alone
                if o["ws"] != w["ws"] || o["monitor"] != w["monitor"] {
                    ev.push(format!("movewindowv2>>{id},{0},{0}", w["ws"]));
                    ev.push(format!("movewindow>>{id},{}", w["ws"]));
                }
                if o["title"] != w["title"] {
                    ev.push(format!("windowtitlev2>>{id},{}", clean(&w["title"])));
                    ev.push(format!("windowtitle>>{id}"));
                }
                if o["floating"] != w["floating"] {
                    ev.push(format!("changefloatingmode>>{id},{}", w["floating"].as_bool().unwrap_or(false) as u8));
                }
                if o["pinned"] != w["pinned"] {
                    ev.push(format!("pin>>{id},{}", w["pinned"].as_bool().unwrap_or(false) as u8));
                }
            }
        }
    }
    for id in owin.keys().filter(|id| !nwin.contains_key(*id)) {
        ev.push(format!("closewindow>>{id}"));
    }
    let focused = |s: &Value| {
        s["monitors"].as_array().into_iter().flatten().find(|m| m["focused"] == true).cloned().unwrap_or_default()
    };
    let (of, nf) = (focused(old), focused(new));
    if of["name"] != nf["name"] {
        ev.push(format!("focusedmonv2>>{},{}", clean(&nf["name"]), nf["ws"]));
        ev.push(format!("focusedmon>>{},{}", clean(&nf["name"]), nf["ws"]));
    }
    if of["ws"] != nf["ws"] {
        ev.push(format!("workspacev2>>{0},{0}", nf["ws"]));
        ev.push(format!("workspace>>{}", nf["ws"]));
    }
    for id in ows.keys().filter(|id| !nws.contains_key(*id)) {
        ev.push(format!("destroyworkspacev2>>{id},{id}"));
        ev.push(format!("destroyworkspace>>{id}"));
    }
    let full = |m: &BTreeMap<String, &Value>| -> Vec<String> {
        m.iter().filter(|(_, w)| w["fullscreen"] == true).map(|(k, _)| k.clone()).collect()
    };
    if full(&owin) != full(&nwin) {
        let here = nwin.values().any(|w| w["fullscreen"] == true && w["ws"] == nf["ws"]);
        ev.push(format!("fullscreen>>{}", here as u8));
    }
    if old["active"] != new["active"] {
        let id = clean(&new["active"]);
        let (class, title) = nwin.get(&id).map(|w| (clean(&w["class"]), clean(&w["title"]))).unwrap_or_default();
        ev.push(format!("activewindow>>{},{title}", class.replace(',', " ")));
        ev.push(format!("activewindowv2>>{id}"));
    }
    // Not a Hyprland event: GNOME owns the backlight, and Brightness.qml listens for this
    if old["brightness"] != new["brightness"] {
        ev.push(format!("gnomebrightness>>{}", new["brightness"]));
    }
    for name in omon.keys().filter(|n| !nmon.contains_key(*n)) {
        ev.push(format!("monitorremovedv2>>{name}"));
        ev.push(format!("monitorremoved>>{name}"));
    }
    ev
}

/// Finds `key = "value"` or `key = value` in a Lua-style argument list.
fn lua_arg(s: &str, key: &str) -> Option<String> {
    let mut rest = s;
    loop {
        let i = rest.find(key)?;
        let before_ok = !rest[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        let after = rest[i + key.len()..].trim_start();
        if let (true, Some(v)) = (before_ok, after.strip_prefix('=')) {
            let v = v.trim_start();
            return Some(match v.strip_prefix('"') {
                Some(q) => q.split('"').next().unwrap_or_default().into(),
                None => v.split([',', '}', ')']).next().unwrap_or_default().trim().into(),
            });
        }
        rest = &rest[i + key.len()..];
    }
}

const MAX_ASKED: u64 = 16;

/// `preview 0xID` asks for a picture of one window.
fn preview_window(req: &str) -> Option<String> {
    let id = req.trim().strip_prefix("preview 0x")?;
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit())).then(|| id.to_string())
}

/// Turns a dispatcher call into a message for the extension.
fn dispatch(req: &str) -> Option<Value> {
    let call = req.strip_prefix("hl.dsp.")?;
    let name = call.split('(').next()?;
    let window = || lua_arg(call, "window").map(|w| w.trim_start_matches("address:").trim_start_matches("0x").to_string());
    Some(match name {
        "focus" => json!({"t": "workspace", "to": lua_arg(call, "workspace")?}),
        "window.move" => json!({"t": "window", "do": "move", "id": window()?, "to": lua_arg(call, "workspace")?,
                                "follow": lua_arg(call, "follow").as_deref() == Some("true")}),
        "window.float" => json!({"t": "window", "do": "float", "id": window()?}),
        "window.pin" => json!({"t": "window", "do": "pin", "id": window()?}),
        "window.kill" => json!({"t": "window", "do": "close", "id": window()?}),
        "dpms" => json!({"t": "dpms", "on": lua_arg(call, "action").as_deref() != Some("disable")}),
        _ => return None,
    })
}

impl Hypr {
    pub fn new() -> std::io::Result<Self> {
        let dir = socket_dir();
        std::fs::create_dir_all(&dir)?;
        let bind = |name: &str| {
            let path = dir.join(name);
            let _ = std::fs::remove_file(&path);
            let l = UnixListener::bind(path)?;
            l.set_nonblocking(true)?;
            Ok::<_, std::io::Error>(l)
        };
        Ok(Hypr {
            requests: bind(".socket.sock")?,
            events: bind(".socket2.sock")?,
            listeners: Vec::new(),
            state: Value::Null,
            focus_unseen: Cell::new(false),
            asked: HashMap::new(),
            last_ask: 0,
        })
    }

    pub fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(socket_dir());
    }

    pub fn ready(&self) -> bool {
        !self.state.is_null()
    }

    pub fn focus_unseen(&self) -> bool {
        self.focus_unseen.get()
    }

    pub fn fds(&self) -> Vec<RawFd> {
        vec![self.requests.as_raw_fd(), self.events.as_raw_fd()]
    }

    fn emit(&mut self, events: Vec<String>) {
        if events.is_empty() {
            return;
        }
        let text = events.join("\n") + "\n";
        self.listeners.retain_mut(|l| l.write_all(text.as_bytes()).is_ok());
    }

    pub fn update(&mut self, new: &Value) {
        let events = diff(&self.state, new);
        let kb = self.state["kb"] != new["kb"];
        self.state = new.clone();
        if !self.listeners.is_empty() && events.iter().any(|e| e.starts_with("focusedmon>>")) {
            self.focus_unseen.set(true);
        }
        self.emit(events);
        if kb {
            self.emit(vec!["activelayout>>keyboard,".into()]);
        }
    }

    pub fn set_keyboard(&mut self, kb: &Value) {
        if self.state.is_object() && self.state["kb"] != *kb {
            self.state["kb"] = kb.clone();
            // Caelestia re-reads caps/num lock and the layout on this event
            self.emit(vec!["activelayout>>keyboard,".into()]);
        }
    }

    pub fn serve(&mut self, ready: &[libc::pollfd]) {
        if ready[1].revents != 0 {
            while let Ok((s, _)) = self.events.accept() {
                let _ = s.set_write_timeout(Some(Duration::from_millis(200)));
                self.listeners.push(s);
            }
        }
        if ready[0].revents != 0 {
            while let Ok((mut s, _)) = self.requests.accept() {
                let _ = s.set_nonblocking(false);
                let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
                let _ = s.set_write_timeout(Some(Duration::from_millis(500)));
                let mut buf = vec![0u8; 65536];
                if let Ok(n) = s.read(&mut buf) {
                    if let Some(id) = preview_window(&String::from_utf8_lossy(&buf[..n])) {
                        self.ask(s, json!({"t": "preview", "id": id}));
                        continue;
                    }
                    let reply = self.reply(&String::from_utf8_lossy(&buf[..n]));
                    let _ = s.write_all(reply.as_bytes());
                }
            }
        }
    }

    /// Passes a request on; the connection stays open until `answer`.
    fn ask(&mut self, stream: UnixStream, mut msg: Value) {
        self.last_ask += 1;
        msg["ask"] = json!(self.last_ask);
        self.asked.retain(|n, _| n + MAX_ASKED > self.last_ask);
        self.asked.insert(self.last_ask, stream);
        to_extension(&msg);
    }

    pub fn answer(&mut self, msg: &Value) {
        if let Some(mut s) = msg["ask"].as_u64().and_then(|n| self.asked.remove(&n)) {
            let _ = s.write_all(msg["text"].as_str().unwrap_or_default().as_bytes());
        }
    }

    fn reply(&self, req: &str) -> String {
        if let Some(batch) = req.strip_prefix("[[BATCH]]") {
            let parts = batch.split(';').map(str::trim).filter(|p| !p.is_empty());
            return parts.map(|p| self.reply(p)).collect::<Vec<_>>().join("\n\n\n");
        }
        let (json_out, cmd) = match req.trim().split_once('/') {
            Some((flags, rest)) if flags.chars().all(|c| c.is_ascii_lowercase()) && flags.len() <= 2 => (flags.contains('j'), rest),
            _ => (false, req.trim()),
        };
        if let Some(d) = cmd.strip_prefix("dispatch ") {
            return match dispatch(d.trim()) {
                Some(msg) => {
                    to_extension(&msg);
                    "ok".into()
                }
                None => format!("not supported on GNOME: {d}"),
            };
        }
        if let Some(rest) = cmd.strip_prefix("switchxkblayout ") {
            let idx = rest.split_whitespace().last().and_then(|i| i.parse::<u32>().ok());
            to_extension(&json!({"t": "layout", "index": idx}));
            return "ok".into();
        }
        if let Some(rest) = cmd.strip_prefix("setbrightness ") {
            return match rest.split_once(' ').map(|(m, v)| (m, v.parse::<f64>())) {
                Some((monitor, Ok(value))) if (0.0..=1.0).contains(&value) => {
                    to_extension(&json!({"t": "brightness", "monitor": monitor, "value": value}));
                    "ok".into()
                }
                _ => "usage: setbrightness MONITOR 0..1".into(),
            };
        }
        if cmd == "screenshot" {
            to_extension(&json!({"t": "screenshot"}));
            return "ok".into();
        }
        let out = match cmd {
            "brightness" => self.state["brightness"].clone(),
            "status" => json!({"configProvider": "lua"}),
            "monitors" => {
                // Caelestia asks for this whenever it handles a focusedmon event
                self.focus_unseen.set(false);
                self.monitors()
            }
            "workspaces" => self.workspaces(),
            "clients" => self.clients(),
            "activewindow" => {
                let active = format!("0x{}", clean(&self.state["active"]));
                let all = self.clients();
                all.as_array().into_iter().flatten().find(|c| c["address"] == active.as_str()).cloned().unwrap_or(json!({}))
            }
            "devices" => self.devices(),
            "cursorpos" => self.state["cursor"].clone(),
            "locked" => json!({"locked": false}),
            "descriptions" => json!([]),
            "version" => json!({"tag": "GNOME", "version": "GNOME"}),
            "getoption input:kb_layout" => json!({"option": "input:kb_layout", "str": self.state["kb"]["layouts"], "set": true}),
            c if c.starts_with("getoption ") => json!({"option": &c[10..], "int": 0, "set": false}),
            // Rules, options and reloads have no counterpart in GNOME
            _ if !json_out => return "ok".into(),
            _ => json!({}),
        };
        out.to_string()
    }

    fn list(&self, key: &str) -> impl Iterator<Item = &Value> {
        self.state[key].as_array().into_iter().flatten()
    }

    fn monitors(&self) -> Value {
        self.list("monitors")
            .map(|m| {
                let scale = m["scale"].as_f64().unwrap_or(1.0);
                let px = |k: &str| (m[k].as_f64().unwrap_or(0.0) * scale).round() as i64;
                let ws = m["ws"].to_string();
                json!({"id": m["id"], "name": m["name"], "description": m["name"], "make": "", "model": "",
                    "width": px("w"), "height": px("h"), "refreshRate": 60.0, "x": m["x"], "y": m["y"],
                    "activeWorkspace": {"id": m["ws"], "name": ws, "address": ws},
                    "specialWorkspace": {"id": 0, "name": "", "address": ""},
                    "reserved": [0, 0, 0, 0], "scale": scale, "transform": 0, "focused": m["focused"],
                    "dpmsStatus": true, "vrr": false, "disabled": false})
            })
            .collect()
    }

    fn workspaces(&self) -> Value {
        self.list("workspaces")
            .map(|w| {
                let id = w["id"].to_string();
                let windows: Vec<&Value> = self.list("windows").filter(|x| x["ws"] == w["id"]).collect();
                json!({"id": w["id"], "name": id, "address": id, "type": "normal",
                    "monitor": w["monitor"], "monitorID": w["monitorID"], "windows": windows.len(),
                    "hasfullscreen": windows.iter().any(|x| x["fullscreen"] == true),
                    "lastwindow": "0x0", "lastwindowtitle": "", "ispersistent": false})
            })
            .collect()
    }

    fn clients(&self) -> Value {
        self.list("windows")
            .map(|w| {
                let ws = w["ws"].to_string();
                let full = if w["fullscreen"] == true { 2 } else { 0 };
                json!({"address": format!("0x{}", clean(&w["id"])), "mapped": true, "hidden": false,
                    "at": [w["x"], w["y"]], "size": [w["w"], w["h"]],
                    "workspace": {"id": w["ws"], "name": ws, "address": ws},
                    "floating": w["floating"], "pseudo": false, "monitor": w["monitor"], "class": w["class"],
                    "title": w["title"], "initialClass": w["class"], "initialTitle": w["title"], "pid": w["pid"],
                    "xwayland": w["xwayland"], "pinned": w["pinned"], "fullscreen": full, "fullscreenClient": full,
                    "grouped": [], "tags": [], "swallowing": "0x0", "focusHistoryID": w["order"]})
            })
            .collect()
    }

    fn devices(&self) -> Value {
        let kb = &self.state["kb"];
        json!({"mice": [], "tablets": [], "touch": [], "switches": [], "keyboards": [{
            "address": "0x1", "name": "gnome-keyboard", "rules": "", "model": "", "layout": kb["layouts"],
            "variant": "", "options": "", "active_keymap": kb["name"], "active_layout_index": kb["index"],
            "capsLock": kb["caps"], "numLock": kb["num"], "main": true}]})
    }
}

/// `hyprctl [-j] COMMAND..`, as called by the keyboard layout popout.
pub fn hyprctl(args: Vec<String>) -> i32 {
    let json = args.iter().any(|a| a == "-j");
    let cmd: Vec<&str> = args.iter().filter(|a| *a != "-j").map(String::as_str).collect();
    let run = || -> std::io::Result<String> {
        let mut s = UnixStream::connect(socket_dir().join(".socket.sock"))?;
        s.write_all(format!("{}{}", if json { "j/" } else { "" }, cmd.join(" ")).as_bytes())?;
        let mut out = String::new();
        s.read_to_string(&mut out)?;
        Ok(out)
    };
    match run() {
        Ok(out) => {
            println!("{out}");
            0
        }
        Err(e) => {
            eprintln!("hyprctl (Caelestia on GNOME): {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(ws: i32, windows: Value, active: &str) -> Value {
        json!({"monitors": [{"id": 0, "name": "eDP-1", "x": 0, "y": 0, "w": 1440, "h": 900, "scale": 1.3333, "focused": true, "ws": ws}],
            "workspaces": [{"id": 1, "monitor": "eDP-1", "monitorID": 0}, {"id": 2, "monitor": "eDP-1", "monitorID": 0}],
            "windows": windows, "active": active, "kb": {}})
    }

    #[test]
    fn opening_and_switching() {
        let a = state(1, json!([]), "");
        let b = state(2, json!([{"id": "1f", "ws": 2, "class": "a,b", "title": "x\ny"}]), "1f");
        assert_eq!(
            diff(&a, &b),
            ["openwindow>>1f,2,a b,x y", "workspacev2>>2,2", "workspace>>2", "activewindow>>a b,x y", "activewindowv2>>1f"]
        );
        assert_eq!(diff(&b, &b), Vec::<String>::new());
        assert!(diff(&b, &a).contains(&"closewindow>>1f".to_string()));
    }

    #[test]
    fn window_changes_monitor() {
        let win = |m: i32| json!([{"id": "1f", "ws": 1, "monitor": m, "fullscreen": true}]);
        let (a, b) = (state(1, win(0), "1f"), state(1, win(1), "1f"));
        assert_eq!(diff(&a, &b), ["movewindowv2>>1f,1,1", "movewindow>>1f,1"]);
    }

    #[test]
    fn brightness_changes() {
        let (mut a, mut b) = (state(1, json!([]), ""), state(1, json!([]), ""));
        a["brightness"] = json!({"eDP-1": 0.17});
        b["brightness"] = json!({"eDP-1": 0.5});
        assert_eq!(diff(&a, &b), [r#"gnomebrightness>>{"eDP-1":0.5}"#]);
        assert_eq!(diff(&b, &b), Vec::<String>::new());
    }

    #[test]
    fn previews() {
        assert_eq!(preview_window("preview 0x1f"), Some("1f".into()));
        assert_eq!(preview_window("preview 0x"), None);
        assert_eq!(preview_window("preview 0x../../a"), None);
        assert_eq!(preview_window("j/clients"), None);
    }

    #[test]
    fn dispatchers() {
        assert_eq!(dispatch(r#"hl.dsp.focus({ workspace = "r+1" })"#), Some(json!({"t": "workspace", "to": "r+1"})));
        assert_eq!(
            dispatch(r#"hl.dsp.window.move({ window = "address:0x1f", workspace = "3", follow = true })"#),
            Some(json!({"t": "window", "do": "move", "id": "1f", "to": "3", "follow": true}))
        );
        assert_eq!(dispatch("exec rm"), None);
    }
}
