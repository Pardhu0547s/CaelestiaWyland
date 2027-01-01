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

const SPECIAL: &str = "special:";

/// Special workspaces have negative ids, which must stay the same for a name.
fn special_id(name: &str) -> i64 {
    -100 - name.bytes().fold(7i64, |h, b| (h * 31 + i64::from(b)) % 1_000_000)
}

/// GNOME has no special workspaces. The extension reports windows that are set aside, and
/// this gives them a workspace of their own.
fn add_special(state: &mut Value) {
    let shown = state["special"].clone();
    let mut found: BTreeMap<String, Value> = BTreeMap::new();
    for w in state["windows"].as_array_mut().into_iter().flatten() {
        if let Some(name) = w["special"].as_str().map(String::from) {
            let id = special_id(&name);
            w["ws"] = json!(id);
            w["wsName"] = json!(format!("{SPECIAL}{name}"));
            found.entry(name).or_insert_with(|| json!({"id": id, "monitorID": w["monitor"]}));
        }
    }
    for m in state["monitors"].as_array_mut().into_iter().flatten() {
        if let Some(name) = shown["name"].as_str().filter(|n| shown["monitor"] == m["id"] && found.contains_key(*n)) {
            m["special"] = json!({"id": special_id(name), "name": format!("{SPECIAL}{name}")});
        }
    }
    for (name, mut ws) in found {
        let monitor = state["monitors"].as_array().into_iter().flatten().find(|m| m["id"] == ws["monitorID"]);
        ws["monitor"] = monitor.map(|m| m["name"].clone()).unwrap_or_default();
        ws["name"] = json!(format!("{SPECIAL}{name}"));
        if let Some(list) = state["workspaces"].as_array_mut() {
            list.push(ws);
        }
    }
}

fn ws_name(ws: &Value, id: &str) -> String {
    ws["name"].as_str().unwrap_or(id).to_string()
}

fn window_ws(w: &Value) -> String {
    w["wsName"].as_str().map(String::from).unwrap_or_else(|| w["ws"].to_string())
}

/// The buttons other extensions added to GNOME's panel. Not a Hyprland event either:
/// PanelItems.qml listens for it. JSON escapes newlines.
fn panel_event(state: &Value) -> String {
    format!("panelitems>>{}", panel(state))
}

fn panel(state: &Value) -> Value {
    Some(&state["panel"]).filter(|p| p.is_array()).cloned().unwrap_or(json!([]))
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
        let name = ws_name(nws[id], id);
        ev.push(format!("createworkspacev2>>{id},{name}"));
        ev.push(format!("createworkspace>>{name}"));
    }
    for (id, w) in &nwin {
        match owin.get(id) {
            None => {
                ev.push(format!("openwindow>>{id},{},{},{}", window_ws(w), clean(&w["class"]).replace(',', " "), clean(&w["title"])));
            }
            Some(o) => {
                // Workspaces span all monitors on GNOME, so a window can change monitor alone
                if o["ws"] != w["ws"] || o["monitor"] != w["monitor"] {
                    ev.push(format!("movewindowv2>>{id},{},{}", w["ws"], window_ws(w)));
                    ev.push(format!("movewindow>>{id},{}", window_ws(w)));
                }
                if o["title"] != w["title"] {
                    ev.push(format!("windowtitlev2>>{id},{}", clean(&w["title"])));
                    ev.push(format!("windowtitle>>{id}"));
                }
                if o["floating"] != w["floating"] {
                    ev.push(format!("changefloatingmode>>{id},{}", w["floating"].as_bool().unwrap_or(false) as u8));
                }
                // Hyprland has no event for this. The dock hides from windows that reach it.
                if ["x", "y", "w", "h", "minimized"].iter().any(|k| o[k] != w[k]) {
                    ev.push(format!("gnomewindow>>{id}"));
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
    for (name, m) in &nmon {
        let shown = clean(&m["special"]["name"]);
        if omon.get(name).map(|o| clean(&o["special"]["name"])).unwrap_or_default() != shown {
            ev.push(format!("activespecial>>{shown},{name}"));
        }
    }
    for id in ows.keys().filter(|id| !nws.contains_key(*id)) {
        let name = ws_name(ows[id], id);
        ev.push(format!("destroyworkspacev2>>{id},{name}"));
        ev.push(format!("destroyworkspace>>{name}"));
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
    if old["panel"] != new["panel"] {
        ev.push(panel_event(new));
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

/// `capture MONITOR` asks for a picture of a screen.
fn capture_monitor(req: &str) -> Option<&str> {
    req.trim().strip_prefix("capture ").map(str::trim).filter(|m| !m.is_empty())
}

/// The few `eval` requests with a counterpart in GNOME.
fn eval(code: &str) -> Option<Value> {
    // Game mode turns the animations off, and a reload brings them back
    if let Some((_, rest)) = code.split_once("animations = {") {
        return Some(json!({"t": "animations", "on": !matches!(lua_arg(rest, "enabled")?.as_str(), "0" | "false")}));
    }
    // `caelestia toggle NAME`
    let (_, rest) = code.split_once("\"utils.functions\").toggle(\"")?;
    Some(json!({"t": "special", "do": "toggle", "name": rest.split('"').next()?}))
}

/// `preview 0xID` asks for a picture of one window.
fn preview_window(req: &str) -> Option<String> {
    let id = req.trim().strip_prefix("preview 0x")?;
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit())).then(|| id.to_string())
}

/// Turns a dispatcher call into a message for the extension.
fn dispatch(req: &str) -> Option<Value> {
    if let Some(id) = req.strip_prefix("gnome.panel.open(").and_then(|r| r.strip_suffix(')')) {
        return Some(json!({"t": "panel-open", "id": serde_json::from_str::<String>(id).ok()?}));
    }
    let call = req.strip_prefix("hl.dsp.")?;
    let name = call.split('(').next()?;
    let window = || lua_arg(call, "window").map(|w| w.trim_start_matches("address:").trim_start_matches("0x").to_string());
    Some(match name {
        "focus" => {
            let Some(to) = lua_arg(call, "workspace") else {
                return Some(json!({"t": "window", "do": "focus", "id": window()?}));
            };
            match to.strip_prefix(SPECIAL) {
                Some(name) => json!({"t": "special", "do": "show", "name": name}),
                None => json!({"t": "workspace", "to": to}),
            }
        }
        "workspace.toggle_special" => {
            let name = call.split('"').nth(1).filter(|n| !n.is_empty()).unwrap_or("special");
            json!({"t": "special", "do": "toggle", "name": name.trim_start_matches(SPECIAL)})
        }
        "window.move" => json!({"t": "window", "do": "move", "id": window()?, "to": lua_arg(call, "workspace")?,
                                "follow": lua_arg(call, "follow").as_deref() == Some("true")}),
        "window.float" => json!({"t": "window", "do": "float", "id": window()?}),
        "window.pin" => json!({"t": "window", "do": "pin", "id": window()?}),
        "window.minimize" => json!({"t": "window", "do": "minimize", "id": window()?}),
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
        let mut new = new.clone();
        add_special(&mut new);
        let events = diff(&self.state, &new);
        let kb = self.state["kb"] != new["kb"];
        self.state = new;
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
            while let Ok((mut s, _)) = self.events.accept() {
                let _ = s.set_write_timeout(Some(Duration::from_millis(200)));
                // The buttons may have changed after the shell asked for them, but before it
                // listened: both happen while its bar appears, which hides GNOME's panel
                if s.write_all(format!("{}\n", panel_event(&self.state)).as_bytes()).is_ok() {
                    self.listeners.push(s);
                }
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
                    if let Some(monitor) = capture_monitor(&String::from_utf8_lossy(&buf[..n])) {
                        self.ask(s, json!({"t": "capture", "monitor": monitor}));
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
            let Some(idx) = rest.split_whitespace().last().and_then(|i| i.parse::<u32>().ok()) else {
                eprintln!("not a keyboard layout's number: {cmd}");
                return "usage: switchxkblayout KEYBOARD NUMBER".into();
            };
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
        if let Some(msg) = cmd.strip_prefix("eval ").and_then(eval) {
            to_extension(&msg);
            return "ok".into();
        }
        if cmd == "reload" {
            to_extension(&json!({"t": "animations", "on": true}));
            return "ok".into();
        }
        if cmd == "screenshot" {
            to_extension(&json!({"t": "screenshot"}));
            return "ok".into();
        }
        let out = match cmd {
            "panelitems" => panel(&self.state),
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
            _ => {
                eprintln!("ignored, GNOME has nothing like it: {cmd}");
                if !json_out {
                    return "ok".into();
                }
                json!({})
            }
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
                let special = match m["special"]["id"].as_i64() {
                    Some(id) => json!({"id": id, "name": m["special"]["name"], "address": id.to_string()}),
                    None => json!({"id": 0, "name": "", "address": ""}),
                };
                json!({"id": m["id"], "name": m["name"], "description": m["name"], "make": "", "model": "",
                    "width": px("w"), "height": px("h"), "refreshRate": 60.0, "x": m["x"], "y": m["y"],
                    "activeWorkspace": {"id": m["ws"], "name": ws, "address": ws},
                    "specialWorkspace": special,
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
                json!({"id": w["id"], "name": ws_name(w, &id), "address": id,
                    "type": if w["name"].is_string() { "special" } else { "normal" },
                    "monitor": w["monitor"], "monitorID": w["monitorID"], "windows": windows.len(),
                    "hasfullscreen": windows.iter().any(|x| x["fullscreen"] == true),
                    "lastwindow": "0x0", "lastwindowtitle": "", "ispersistent": false})
            })
            .collect()
    }

    fn clients(&self) -> Value {
        self.list("windows")
            .map(|w| {
                let (ws, ws_name) = (w["ws"].to_string(), window_ws(w));
                let full = if w["fullscreen"] == true { 2 } else { 0 };
                json!({"address": format!("0x{}", clean(&w["id"])), "mapped": true, "hidden": false, "minimized": w["minimized"] == true,
                    "at": [w["x"], w["y"]], "size": [w["w"], w["h"]],
                    "workspace": {"id": w["ws"], "name": ws_name, "address": ws},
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
    fn panel_items() {
        let (a, mut b) = (state(1, json!([]), ""), state(1, json!([]), ""));
        b["panel"] = json!([{"id": "a@b.c", "text": "1\n2"}]);
        assert_eq!(diff(&a, &b), [r#"panelitems>>[{"id":"a@b.c","text":"1\n2"}]"#]);
        assert_eq!(panel_event(&a), "panelitems>>[]");
        assert_eq!(dispatch(r#"gnome.panel.open("a@b.c")"#), Some(json!({"t": "panel-open", "id": "a@b.c"})));
        assert_eq!(dispatch("gnome.panel.open(1)"), None);
    }

    #[test]
    fn previews() {
        assert_eq!(preview_window("preview 0x1f"), Some("1f".into()));
        assert_eq!(preview_window("preview 0x"), None);
        assert_eq!(preview_window("preview 0x../../a"), None);
        assert_eq!(preview_window("j/clients"), None);
    }

    #[test]
    fn dock() {
        let focus = json!({"t": "window", "do": "focus", "id": "1f"});
        assert_eq!(dispatch(r#"hl.dsp.focus({ window = "address:0x1f" })"#), Some(focus));
        let minimize = json!({"t": "window", "do": "minimize", "id": "1f"});
        assert_eq!(dispatch(r#"hl.dsp.window.minimize({ window = "address:0x1f" })"#), Some(minimize));
        let window = |x: i32, minimized: bool| json!([{"id": "1f", "ws": 1, "x": x, "minimized": minimized}]);
        let (a, b, c) = (state(1, window(0, false), ""), state(1, window(5, false), ""), state(1, window(5, true), ""));
        assert_eq!(diff(&a, &b), ["gnomewindow>>1f"]);
        assert_eq!(diff(&b, &c), ["gnomewindow>>1f"]);
        assert!(diff(&c, &c).is_empty());
    }

    #[test]
    fn dispatchers() {
        assert_eq!(dispatch(r#"hl.dsp.focus({ workspace = "r+1" })"#), Some(json!({"t": "workspace", "to": "r+1"})));
        assert_eq!(
            dispatch(r#"hl.dsp.window.move({ window = "address:0x1f", workspace = "3", follow = true })"#),
            Some(json!({"t": "window", "do": "move", "id": "1f", "to": "3", "follow": true}))
        );
        assert_eq!(dispatch("exec rm"), None);
        assert_eq!(
            dispatch(r#"hl.dsp.workspace.toggle_special("music")"#),
            Some(json!({"t": "special", "do": "toggle", "name": "music"}))
        );
        assert_eq!(
            dispatch(r#"hl.dsp.focus({ workspace = "special:music" })"#),
            Some(json!({"t": "special", "do": "show", "name": "music"}))
        );
    }

    #[test]
    fn game_mode_and_toggle() {
        assert_eq!(eval("hl.config({ animations = { enabled = 0 } })"), Some(json!({"t": "animations", "on": false})));
        assert_eq!(eval("hl.config({ decoration = { rounding = 0 } })"), None);
        assert_eq!(
            eval(r#"require("utils.functions").toggle("music")()"#),
            Some(json!({"t": "special", "do": "toggle", "name": "music"}))
        );
    }

    #[test]
    fn special_workspace() {
        let win = |name: Value| json!([{"id": "1f", "ws": 1, "monitor": 0, "special": name}]);
        let (a, mut b) = (state(1, win(Value::Null), ""), state(1, win(json!("special")), ""));
        b["special"] = json!({"name": "special", "monitor": 0});
        add_special(&mut b);
        let id = special_id("special");
        assert!(id < 0);
        assert_eq!(b["workspaces"][2]["name"], "special:special");
        assert_eq!(b["monitors"][0]["special"]["id"], id);
        let n = "special:special";
        assert_eq!(
            diff(&a, &b),
            [
                format!("createworkspacev2>>{id},{n}"),
                format!("createworkspace>>{n}"),
                format!("movewindowv2>>1f,{id},{n}"),
                format!("movewindow>>1f,{n}"),
                format!("activespecial>>{n},eDP-1"),
            ]
        );
        assert!(diff(&b, &a).contains(&"activespecial>>,eDP-1".to_string()));
    }
}
