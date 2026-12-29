// Runs the Caelestia shell on GNOME. The Rust bridge started here gives Caelestia the
// Wayland protocols and Hyprland IPC it expects; this file places its windows, reports
// workspaces and windows, and handles its keyboard shortcuts.

import GdkPixbuf from 'gi://GdkPixbuf';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Gio from 'gi://Gio';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as Screenshot from 'resource:///org/gnome/shell/ui/screenshot.js';
import * as KeyboardStatus from 'resource:///org/gnome/shell/ui/status/keyboard.js';
import {Extension, InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';

// Free in a default Ubuntu session. Tapping Super opens the launcher.
const SHORTCUTS = {
    '<Super>g': 'dashboard',
    '<Super>b': 'sidebar',
    '<Super>u': 'utilities',
    '<Super>k': 'showall',
    '<Super>i': 'nexus',
    '<Super>x': 'session',
};

const LAYER_TITLE = 'caelestia-layer:';
const LAYER_TOP = 2;
const LAYER_OVERLAY = 3;
const MAX_QUICK_EXITS = 3;

const PREVIEW_SIZE = 1280;
const PREVIEW_FILES = 8;
const CLIPBOARD_ITEMS = 200;
const CLIPBOARD_BYTES = 5 * 1024 * 1024;
// In order of preference
const CLIPBOARD_TYPES = ['text/plain;charset=utf-8', 'UTF8_STRING', 'text/plain', 'image/png'];
// Password managers mark what they copy with this type
const CLIPBOARD_SECRET = 'x-kde-passwordManagerHint';

export default class CaelestiaExtension extends Extension {
    enable() {
        this._enabled = true;
        this._quickExits = 0;
        this._layers = new Map(); // id -> last message from the bridge
        this._windows = new Map(); // id -> Meta.Window
        this._struts = [];
        this._grab = [];
        this._lastFocus = null;
        this._timers = new Set();
        this._winSignals = new Map();
        this._injections = new InjectionManager();

        const changed = () => this._queueState();
        const wm = global.workspace_manager;
        wm.connectObject(
            'active-workspace-changed', changed,
            'notify::n-workspaces', changed,
            'workspaces-reordered', changed, this);
        global.display.connectObject(
            'window-created', (_d, win) => this._onWindow(win),
            'notify::focus-window', () => this._onFocus(),
            'in-fullscreen-changed', changed, this);
        Main.layoutManager.connectObject('monitors-changed', () => {
            this._syncStruts();
            changed();
            // mutter moves windows around on its own when monitors change
            for (const ms of [0, 300, 1000])
                this._after(ms, () => [...this._layers.keys()].forEach(id => this._place(id)));
        }, this);
        Main.sessionMode.connectObject('updated', () => {
            this._syncPanel();
            if (Main.sessionMode.isLocked && this._grab.length > 0) {
                this._grab = [];
                this._send({t: 'cleared'});
            }
        }, this);
        Main.brightnessManager.connectObject('changed', () => {
            this._watchBrightness();
            changed();
        }, this);
        this._watchBrightness();

        this._keymap = global.stage.context.get_backend().get_default_seat().get_keymap();
        this._keymap.connectObject('state-changed', () => this._sendKeyboard(), this);
        this._sources = KeyboardStatus.getInputSourceManager();
        this._sources.connectObject(
            'current-source-changed', () => this._sendKeyboard(),
            'sources-changed', () => this._sendKeyboard(), this);

        this._selection = global.display.get_selection();
        this._selection.connectObject('owner-changed', (_s, type, source) => {
            if (type === Meta.SelectionType.SELECTION_CLIPBOARD && source)
                this._queueClipboard();
        }, this);

        for (const actor of global.get_window_actors())
            this._onWindow(actor.meta_window);
        this._fixTray().catch(e => console.warn(`Caelestia: some tray icons may be missing: ${e.message}`));
        this._start();
    }

    disable() {
        // Also runs in unlock-dialog mode only when the extension is turned off, so that
        // locking the screen does not restart the shell.
        this._enabled = false;
        this._deactivate();
        this._unfixTray?.();
        this._unfixTray = null;
        for (const t of this._timers)
            GLib.source_remove(t);
        this._timers.clear();
        this._stateTimer = 0;
        global.workspace_manager.disconnectObject(this);
        global.display.disconnectObject(this);
        Main.layoutManager.disconnectObject(this);
        Main.sessionMode.disconnectObject(this);
        Main.brightnessManager.disconnectObject(this);
        this._brightness?.disconnectObject(this);
        this._brightness = null;
        this._keymap.disconnectObject(this);
        this._sources.disconnectObject(this);
        this._selection.disconnectObject(this);
        this._selection = null;
        this._clipTimer = 0;
        for (const [win, ids] of this._winSignals)
            ids.forEach(id => win.disconnect(id));
        this._winSignals.clear();
        this._cancellable?.cancel();
        // Closing its stdin makes the bridge stop the shell and exit
        this._stdin?.close(null);
        this._stdin = this._stdout = this._proc = this._cancellable = null;
        this._keymap = this._sources = this._injections = this._lastFocus = null;
        this._layers = this._windows = null;
    }

    _after(ms, fn) {
        const id = GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => {
            this._timers.delete(id);
            fn();
            return GLib.SOURCE_REMOVE;
        });
        this._timers.add(id);
        return id;
    }

    // ---- Bridge process ----

    _start() {
        const home = GLib.get_home_dir();
        const lib = `${home}/.local/lib/caelestia-gnome`;
        const launcher = new Gio.SubprocessLauncher({
            flags: Gio.SubprocessFlags.STDIN_PIPE | Gio.SubprocessFlags.STDOUT_PIPE,
        });
        // The bridge directory holds a stand-in for hyprctl
        launcher.setenv('PATH', `${home}/.local/bin:${GLib.getenv('PATH')}:${lib}/bin`, true);
        launcher.set_cwd(home);
        this._startTime = GLib.get_monotonic_time();
        try {
            this._proc = launcher.spawnv([`${lib}/caelestia-gnome-bridge`,
                `${home}/.local/bin/qs`, '-c', 'caelestia', '-n']);
        } catch (e) {
            Main.notifyError('Caelestia could not start', e.message);
            return;
        }
        this._pid = Number(this._proc.get_identifier());
        this._cancellable = new Gio.Cancellable();
        this._stdin = this._proc.get_stdin_pipe();
        this._stdout = new Gio.DataInputStream({base_stream: this._proc.get_stdout_pipe()});
        this._read(this._stdout, this._cancellable);
        this._sendState();
        this._proc.wait_async(null, proc => {
            if (this._enabled && proc === this._proc)
                this._onExit();
        });
    }

    _onExit() {
        const ran = (GLib.get_monotonic_time() - this._startTime) / 1e6;
        console.warn(`Caelestia: shell stopped after ${Math.round(ran)} s`);
        this._cancellable.cancel();
        this._proc = this._stdin = null;
        this._deactivate();
        this._layers.clear();
        this._windows.clear();
        this._quickExits = ran < 20 ? this._quickExits + 1 : 0;
        if (this._quickExits < MAX_QUICK_EXITS)
            this._after(1000, () => this._start());
        else
            Main.notifyError('Caelestia keeps stopping', 'The normal GNOME top bar is back. Details are in the system log.');
    }

    _send(msg) {
        try {
            this._stdin?.write_all(`${JSON.stringify(msg)}\n`, null);
        } catch (e) {
            console.warn(`Caelestia: bridge not reachable: ${e.message}`);
        }
    }

    _read(stream, cancellable) {
        stream.read_line_async(GLib.PRIORITY_DEFAULT, cancellable, (s, res) => {
            let line;
            try {
                [line] = s.read_line_finish_utf8(res);
            } catch {
                return;
            }
            if (line === null || !this._enabled)
                return;
            try {
                this._onMessage(JSON.parse(line));
            } catch (e) {
                console.error(`Caelestia: ${e.message}\n${e.stack}`);
            }
            this._read(stream, cancellable);
        });
    }

    _onMessage(m) {
        switch (m.t) {
        case 'layer':
            this._layers.set(m.id, m);
            this._place(m.id);
            break;
        case 'layer-gone':
            this._layers.delete(m.id);
            this._windows.delete(m.id);
            break;
        case 'struts':
            this._struts = m.struts;
            this._syncStruts();
            break;
        case 'grab':
            this._setGrab(m.layers);
            break;
        case 'workspace':
            this._workspaceFor(m.to)?.activate(global.get_current_time());
            break;
        case 'window':
            this._windowAction(m);
            break;
        case 'brightness':
            this._setBrightness(m.monitor, m.value);
            break;
        case 'preview':
            this._preview(m.id).catch(() => '').then(text => this._send({t: 'answer', ask: m.ask, text}));
            break;
        case 'screenshot':
            // Leaves time for the launcher to close
            this._after(400, () => Screenshot.showScreenshotUI());
            break;
        case 'layout':
            this._sources.inputSources[m.index]?.activate(true);
            break;
        }
    }

    // ---- Taking over from the GNOME top bar ----

    _activate() {
        if (this._active)
            return;
        this._active = true;

        const {panelBox} = Main.layoutManager;
        Main.layoutManager.untrackChrome(panelBox);
        Main.layoutManager.trackChrome(panelBox, {affectsStruts: false});
        this._syncPanel();
        this._syncStruts();

        this._accels = new Map();
        for (const [accel, name] of Object.entries(SHORTCUTS)) {
            const action = global.display.grab_accelerator(accel, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT);
            if (action === Meta.KeyBindingAction.NONE) {
                console.warn(`Caelestia: ${accel} is already in use`);
                continue;
            }
            Main.wm.allowKeybinding(Meta.external_binding_name_for_action(action),
                Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW);
            this._accels.set(action, name);
        }
        this._accelId = global.display.connect('accelerator-activated', (_d, action) => {
            const name = this._accels.get(action);
            if (name)
                this._press(name);
        });

        // Super opens Caelestia's launcher in place of the overview
        this._overlayBlocked = GObject.signal_handler_find(global.display, {signalId: 'overlay-key'});
        if (this._overlayBlocked)
            GObject.signal_handler_block(global.display, this._overlayBlocked);
        this._overlayId = global.display.connect('overlay-key', () => this._press('launcher'));

        this._takeNotifications().catch(e =>
            console.warn(`Caelestia: notifications stay with GNOME: ${e.message}`));

        // Caelestia shows its own volume and brightness indicators
        this._injections.overrideMethod(Main.osdWindowManager, '_showOsdWindow', original =>
            function (index, icon, ...args) {
                if (/audio-volume|display-brightness/.test(icon?.to_string?.()))
                    return;
                original.call(this, index, icon, ...args);
            });
    }

    // GNOME's notification service never gives up its bus name. Restarting it lets
    // Caelestia take the name; the new instance queues for it, so GNOME shows
    // notifications again as soon as Caelestia stops.
    async _takeNotifications() {
        const bus = (method, type, args) => new Promise((resolve, reject) => {
            Gio.DBus.session.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
                method, new GLib.Variant(type, args), null, Gio.DBusCallFlags.NONE, 2000, this._cancellable,
                (c, res) => {
                    try {
                        resolve(c.call_finish(res).recursiveUnpack()[0]);
                    } catch (e) {
                        reject(e);
                    }
                });
        });
        const service = 'org.gnome.Shell.Notifications';
        const owner = await bus('GetNameOwner', '(s)', ['org.freedesktop.Notifications']);
        if (owner !== await bus('GetNameOwner', '(s)', [service]))
            return;
        const pid = await bus('GetConnectionUnixProcessID', '(s)', [owner]);
        GLib.spawn_async(null, ['kill', `${pid}`], null, GLib.SpawnFlags.SEARCH_PATH, null);
        await new Promise(resolve => this._after(1500, resolve));
        await bus('StartServiceByName', '(su)', [service, 0]);
    }

    // Ubuntu's tray service lists apps that registered with an object path without saying
    // which app the path belongs to, so Caelestia cannot reach them. Add the bus name.
    async _fixTray() {
        const dir = Main.extensionManager.lookup('ubuntu-appindicators@ubuntu.com')?.dir;
        if (!dir)
            return;
        const {AppIndicator} = await import(dir.get_child('appIndicator.js').get_uri());
        const proto = AppIndicator.prototype;
        const original = Object.getOwnPropertyDescriptor(proto, 'service');
        if (!this._enabled || this._unfixTray || !original?.get)
            return;
        Object.defineProperty(proto, 'service', {
            ...original,
            get() {
                const service = original.get.call(this);
                return service?.startsWith('/') ? `${this.busName}${service}` : service;
            },
        });
        this._unfixTray = () => Object.defineProperty(proto, 'service', original);
    }

    _deactivate() {
        this._setGrab([]);
        if (!this._active)
            return;
        this._active = false;
        global.display.disconnect(this._accelId);
        for (const action of this._accels.keys()) {
            Main.wm.allowKeybinding(Meta.external_binding_name_for_action(action), Shell.ActionMode.NONE);
            global.display.ungrab_accelerator(action);
        }
        global.display.disconnect(this._overlayId);
        if (this._overlayBlocked)
            GObject.signal_handler_unblock(global.display, this._overlayBlocked);
        this._injections.clear();

        const {panelBox} = Main.layoutManager;
        Main.layoutManager.untrackChrome(panelBox);
        Main.layoutManager.trackChrome(panelBox, {affectsStruts: true, trackFullscreen: true});
        this._syncPanel();
        this._syncStruts();
    }

    _syncPanel() {
        // The lock screen keeps GNOME's own bar
        Main.layoutManager.panelBox.visible = !this._active || Main.sessionMode.isLocked;
    }

    _syncStruts() {
        this._strutActors?.forEach(a => {
            Main.layoutManager.removeChrome(a);
            a.destroy();
        });
        this._strutActors = [];
        if (!this._active)
            return;
        for (const s of this._struts) {
            const m = Main.layoutManager.monitors[this._connectors().indexOf(s.monitor)];
            if (!m)
                continue;
            const add = (x, y, width, height) => {
                if (width <= 0 || height <= 0)
                    return;
                const actor = new St.Widget({x, y, width, height, reactive: false, opacity: 0});
                Main.layoutManager.addChrome(actor, {affectsStruts: true});
                // Keep them below every other piece of GNOME's interface
                Main.layoutManager.uiGroup.set_child_below_sibling(actor, null);
                this._strutActors.push(actor);
            };
            add(m.x, m.y, m.width, s.top);
            add(m.x, m.y + m.height - s.bottom, m.width, s.bottom);
            add(m.x, m.y, s.left, m.height);
            add(m.x + m.width - s.right, m.y, s.right, m.height);
        }
    }

    _press(name) {
        if (Main.sessionMode.isLocked)
            return;
        if (Main.overview.visible)
            Main.overview.hide();
        // The panels open on the focused monitor, so make sure that is current
        this._sendState();
        this._send({t: 'press', name});
    }

    // ---- Caelestia's own windows ----

    _onWindow(win) {
        if (this._winSignals.has(win))
            return;
        const changed = () => this._queueState();
        const ids = [
            win.connect('notify::title', () => {
                this._adopt(win);
                this._queueState();
            }),
            win.connect('unmanaged', () => {
                this._winSignals.get(win)?.forEach(id => win.disconnect(id));
                this._winSignals.delete(win);
                if (this._lastFocus === win)
                    this._lastFocus = null;
                this._queueState();
            }),
        ];
        for (const s of ['workspace-changed', 'position-changed', 'size-changed', 'notify::wm-class',
            'notify::fullscreen', 'notify::above', 'notify::minimized'])
            ids.push(win.connect(s, changed));
        this._winSignals.set(win, ids);
        this._adopt(win);
        this._queueState();
    }

    _layerId(win) {
        const title = win.get_title();
        if (!title?.startsWith(LAYER_TITLE) || win.get_pid() !== this._pid)
            return null;
        return Number(title.slice(LAYER_TITLE.length));
    }

    _adopt(win) {
        const id = this._layerId(win);
        if (id === null || this._windows.get(id) === win)
            return;
        this._windows.set(id, win);
        const place = () => this._place(id);
        this._winSignals.get(win).push(win.connect('shown', place), win.connect('size-changed', place));
        this._place(id);
    }

    _place(id) {
        const m = this._layers.get(id);
        const win = this._windows.get(id);
        if (!m || !win)
            return;
        const type = m.layer >= LAYER_TOP ? Meta.WindowType.DOCK : Meta.WindowType.DESKTOP;
        if (win.get_window_type() !== type)
            win.set_type(type);
        if (!win.is_on_all_workspaces())
            win.stick();
        if (m.layer === LAYER_OVERLAY && !win.is_above())
            win.make_above();
        else if (m.layer !== LAYER_OVERLAY && win.is_above())
            win.unmake_above();
        const r = win.get_frame_rect();
        if (r.width > 0 && (r.x !== m.x || r.y !== m.y))
            win.move_frame(false, m.x, m.y);
        if (m.ns === 'caelestia-drawers' && r.width > 1)
            this._activate();
        if (m.keyboard === 1)
            this._focus(win);
    }

    _focus(win) {
        if (global.display.focus_window !== win)
            win.focus(global.display.get_current_time_roundtrip());
    }

    _setGrab(layers) {
        const had = this._grab.length > 0;
        this._grab = layers;
        if (layers.length > 0) {
            const win = this._windows.get(layers[0]);
            if (win)
                this._focus(win);
        } else if (had) {
            this._restoreFocus();
        }
    }

    _restoreFocus() {
        const focus = global.display.focus_window;
        if (focus && this._layerId(focus) === null)
            return;
        if (this._lastFocus?.located_on_workspace(global.workspace_manager.get_active_workspace()) &&
            !this._lastFocus.minimized)
            this._focus(this._lastFocus);
    }

    _onFocus() {
        const win = global.display.focus_window;
        const id = win ? this._layerId(win) : null;
        if (win && id === null) {
            this._lastFocus = win;
            this._queueState();
        }
        if (this._grab.length > 0) {
            // Clicking elsewhere closes the open panel
            if (!this._grab.includes(id)) {
                this._grab = [];
                this._send({t: 'cleared'});
            }
        } else if (id !== null && !this._layers.get(id)?.keyboard) {
            // The bar takes clicks but not the keyboard
            this._after(0, () => this._grab.length === 0 && this._restoreFocus());
        }
    }

    // ---- State for Caelestia ----

    _connectors() {
        const manager = global.backend.get_monitor_manager();
        const names = [];
        for (const monitor of manager.get_monitors()) {
            const index = manager.get_monitor_for_connector(monitor.get_connector());
            if (index >= 0)
                names[index] = monitor.get_connector();
        }
        return names;
    }

    // The global scale changes along with every monitor's own scale
    _watchBrightness() {
        const scale = Main.brightnessManager.globalScale;
        if (scale === this._brightness)
            return;
        this._brightness?.disconnectObject(this);
        this._brightness = scale;
        scale?.connectObject('notify::value', () => this._queueState(), this);
    }

    _brightnessScale(connector) {
        const {scales, globalScale} = Main.brightnessManager;
        return scales.find(s => s.monitor.get_monitors().some(m => m.get_connector() === connector)) ?? globalScale;
    }

    _setBrightness(connector, value) {
        const scale = this._brightnessScale(connector);
        if (scale)
            scale.value = value;
    }

    _queueState() {
        if (this._stateTimer || !this._enabled)
            return;
        this._stateTimer = this._after(30, () => {
            this._stateTimer = 0;
            this._sendState();
        });
    }

    _keyboard() {
        const sources = Object.values(this._sources.inputSources);
        // GNOME has no current source for a moment after the list changes
        const current = this._sources.currentSource ?? sources[0];
        this._layoutName = current?.displayName || this._layoutName;
        return {
            layouts: sources.map(s => s.xkbId.split('+')[0]).join(','),
            name: this._layoutName ?? '',
            index: current?.index ?? 0,
            caps: this._keymap.get_caps_lock_state(),
            num: this._keymap.get_num_lock_state(),
        };
    }

    _sendKeyboard() {
        this._send({t: 'keyboard', kb: this._keyboard()});
    }

    _reported(win) {
        return !win.skip_taskbar && !win.is_override_redirect() && this._layerId(win) === null &&
            [Meta.WindowType.NORMAL, Meta.WindowType.DIALOG, Meta.WindowType.MODAL_DIALOG,
                Meta.WindowType.UTILITY].includes(win.get_window_type());
    }

    _sendState() {
        const wm = global.workspace_manager;
        const active = wm.get_active_workspace_index() + 1;
        const names = this._connectors();
        const current = global.display.get_current_monitor();
        const primary = Main.layoutManager.primaryIndex;
        const monitors = Main.layoutManager.monitors.map((m, i) => ({
            id: i, name: names[i] ?? `monitor-${i}`, x: m.x, y: m.y, w: m.width, h: m.height,
            scale: global.display.get_monitor_scale(i), focused: i === current, ws: active,
        }));
        if (monitors.length === 0)
            return;
        const workspaces = [];
        for (let i = 0; i < wm.n_workspaces; i++)
            workspaces.push({id: i + 1, monitor: monitors[primary]?.name, monitorID: primary});
        const recent = global.display.get_tab_list(Meta.TabList.NORMAL_ALL, null);
        const windows = global.get_window_actors()
            .map(a => a.meta_window)
            .filter(w => w && this._reported(w))
            .map(w => {
                const r = w.get_frame_rect();
                return {
                    id: w.get_id().toString(16),
                    ws: w.is_on_all_workspaces() ? active : (w.get_workspace()?.index() ?? 0) + 1,
                    class: w.get_wm_class() ?? '', title: w.get_title() ?? '',
                    x: r.x, y: r.y, w: r.width, h: r.height, pid: w.get_pid(), monitor: w.get_monitor(),
                    fullscreen: w.is_fullscreen() && !w.minimized,
                    floating: !w.is_maximized(), pinned: w.is_above(),
                    xwayland: w.get_client_type() === Meta.WindowClientType.X11,
                    order: recent.indexOf(w),
                };
            });
        const focus = this._lastFocus && this._reported(this._lastFocus)
            ? this._lastFocus.get_id().toString(16) : '';
        const [x, y] = global.get_pointer();
        const brightness = {};
        for (const {name} of monitors) {
            const scale = this._brightnessScale(name);
            if (scale)
                brightness[name] = Math.round(scale.value * 1000) / 1000;
        }
        this._send({t: 'state', brightness, monitors, workspaces, windows, active: focus, kb: this._keyboard(), cursor: {x, y}});
    }

    // ---- Clipboard history ----

    // GNOME does not let other programs watch the clipboard, so this fills cliphist
    _queueClipboard() {
        if (this._clipTimer)
            GLib.source_remove(this._clipTimer);
        this._timers.delete(this._clipTimer);
        this._clipTimer = this._after(200, () => {
            this._clipTimer = 0;
            this._storeClipboard().catch(e => console.warn(`Caelestia: clipboard not saved: ${e.message}`));
        });
    }

    async _storeClipboard() {
        const type = Meta.SelectionType.SELECTION_CLIPBOARD;
        const offered = this._selection.get_mimetypes(type);
        const mime = CLIPBOARD_TYPES.find(t => offered.includes(t));
        if (!mime || offered.includes(CLIPBOARD_SECRET))
            return;
        const selection = this._selection;
        const out = Gio.MemoryOutputStream.new_resizable();
        await new Promise((resolve, reject) => {
            selection.transfer_async(type, mime, CLIPBOARD_BYTES + 1, out, null, (s, res) => {
                try {
                    resolve(s.transfer_finish(res));
                } catch (e) {
                    reject(e);
                }
            });
        });
        out.close(null);
        const bytes = out.steal_as_bytes();
        if (!this._enabled || bytes.get_size() === 0 || bytes.get_size() > CLIPBOARD_BYTES)
            return;
        const proc = Gio.Subprocess.new(['cliphist', '-max-items', `${CLIPBOARD_ITEMS}`, 'store'],
            Gio.SubprocessFlags.STDIN_PIPE);
        proc.communicate_async(bytes, null, (p, res) => {
            try {
                p.communicate_finish(res);
            } catch (e) {
                console.warn(`Caelestia: clipboard not saved: ${e.message}`);
            }
        });
    }

    // ---- Requests from Caelestia ----

    // Saves a reduced picture of one window and returns the path
    async _preview(id) {
        const actor = global.get_window_actors().find(a => a.meta_window?.get_id().toString(16) === id);
        if (!actor || !this._reported(actor.meta_window) || Main.sessionMode.isLocked)
            return '';
        const texture = actor.paint_to_content(null)?.get_texture();
        if (!texture)
            return '';
        const [w, h] = [texture.get_width(), texture.get_height()];
        const pixbuf = await new Promise((resolve, reject) => {
            Shell.Screenshot.composite_to_stream(texture, 0, 0, w, h, 1, null, 0, 0, 1,
                Gio.MemoryOutputStream.new_resizable(), (_o, res) => {
                    try {
                        resolve(Shell.Screenshot.composite_to_stream_finish(res));
                    } catch (e) {
                        reject(e);
                    }
                });
        });
        const f = Math.min(1, PREVIEW_SIZE / Math.max(w, h));
        const small = pixbuf.scale_simple(Math.max(1, Math.round(w * f)), Math.max(1, Math.round(h * f)),
            GdkPixbuf.InterpType.BILINEAR);
        const dir = `${GLib.get_user_runtime_dir()}/caelestia-gnome`;
        GLib.mkdir_with_parents(dir, 0o700);
        this._previews = ((this._previews ?? 0) + 1) % PREVIEW_FILES;
        const path = `${dir}/preview-${this._previews}.png`;
        small.savev(path, 'png', ['compression'], ['1']);
        return path;
    }

    _workspaceFor(to) {
        const wm = global.workspace_manager;
        const last = wm.n_workspaces - 1;
        const relative = to.match(/^[a-z]?([+-]\d+)$/);
        const index = relative ? wm.get_active_workspace_index() + Number(relative[1]) : Number(to) - 1;
        if (!Number.isInteger(index))
            return null;
        return wm.get_workspace_by_index(Math.max(0, Math.min(last, index)));
    }

    _windowAction(m) {
        const win = global.get_window_actors().map(a => a.meta_window)
            .find(w => w?.get_id().toString(16) === m.id);
        if (!win)
            return;
        const time = global.get_current_time();
        switch (m.do) {
        case 'move': {
            const ws = this._workspaceFor(m.to);
            if (!ws)
                return;
            win.change_workspace(ws);
            if (m.follow)
                ws.activate_with_focus(win, time);
            break;
        }
        case 'float':
            if (win.is_maximized())
                win.unmaximize();
            else
                win.maximize();
            break;
        case 'pin':
            if (win.is_above()) {
                win.unmake_above();
                win.unstick();
            } else {
                win.make_above();
                win.stick();
            }
            break;
        case 'close':
            win.delete(time);
            break;
        }
    }
}
