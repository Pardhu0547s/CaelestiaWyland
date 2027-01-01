// Runs the Caelestia shell on GNOME. The Rust bridge started here gives Caelestia the
// Wayland protocols and Hyprland IPC it expects; this file places its windows, reports
// workspaces and windows, and handles its keyboard shortcuts.

import GdkPixbuf from 'gi://GdkPixbuf';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {ControlsState} from 'resource:///org/gnome/shell/ui/overviewControls.js';
import * as Screenshot from 'resource:///org/gnome/shell/ui/screenshot.js';
import * as KeyboardStatus from 'resource:///org/gnome/shell/ui/status/keyboard.js';
import {Extension, InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';

import {LockScreen} from './lock.js';
import {Notifications} from './notifications.js';
import {PanelItems} from './panel.js';
import {StyleSync} from './style.js';
import {SystemStyle} from './system.js';

// Free in a default Ubuntu session. Tapping Super opens the launcher.
// ~/.config/caelestia/gnome.json can change these and the switches below.
const SHORTCUTS = {
    '<Super>g': 'dashboard',
    '<Super>b': 'sidebar',
    '<Super>u': 'utilities',
    '<Super>k': 'showall',
    '<Super>i': 'nexus',
    '<Super>x': 'session',
    // The others are handled below
    '<Super>z': 'special',
    '<Super><Shift>z': 'set-aside',
    '<Super><Shift>s': 'screenshot',
    '<Super><Shift>r': 'record',
    '<Super><Shift>v': 'clipboard',
    '<Super><Shift>e': 'emoji',
    '<Super><Shift>c': 'pick-colour',
};

const OPTIONS = {
    // Caelestia's launcher replaces GNOME's app grid
    hideAppGrid: true,
    // Caelestia's dock has the open apps, so the overview needs no bar for them
    hideOverviewBar: true,
    // A wallpaper chosen in GNOME is used in Caelestia, and the other way round
    syncWallpaper: true,
    // The same for the light or dark style
    syncStyle: true,
    // GNOME's dialogs and switchers use Caelestia's colours
    styleDialogs: true,
    // GNOME's accent colour, which apps use, becomes the one closest to Caelestia's
    syncAccent: true,
};

const LAYER_TITLE = 'caelestia-layer:';
const LAYER_TOP = 2;
const LAYER_OVERLAY = 3;
const MAX_QUICK_EXITS = 3;
const PROVEN_MS = 20000;
const EXIT_MS = 200;

// GNOME turns this extension off and on again while it locks the screen
const SUSPEND_MS = 3000;
// Windows reach this far below Caelestia's frame, whose soft edge would show the wallpaper
const FRAME_OVERLAP = 1;
// Without these panel buttons nothing on screen tells that it is being recorded or shared
const STOP_BUTTONS = ['screenRecording', 'screenSharing'];
const STOP_BUTTONS_MARGIN = 12;
const DASH_ICON_PADDING = 6; // as in GNOME's style
const WALLPAPER_DELAY_MS = 500;
const LOGIN_THEME = '/usr/share/gnome-shell/gnome-shell-theme.gresource'; // has the login screen's wallpaper
const LOGIN_DELAY_MS = 1000;

const PREVIEW_SIZE = 1280;
const PREVIEW_FILES = 8;
const CLIPBOARD_ITEMS = 200;
const CLIPBOARD_BYTES = 5 * 1024 * 1024;
// In order of preference
const CLIPBOARD_TYPES = ['text/plain;charset=utf-8', 'UTF8_STRING', 'text/plain', 'image/png'];
// Password managers mark what they copy with this type
const CLIPBOARD_SECRET = 'x-kde-passwordManagerHint';

// Windows on a special workspace -> {name, above}. GNOME has no such workspaces, so these
// windows are minimized until theirs is shown. Kept while the extension is off, as GNOME
// turns it off and on for its own reasons.
const setAside = new Map();

/** In ms, on the same clock as Xwayland's. Mutter's own function waits for Xwayland to answer. */
const now = () => Math.floor(GLib.get_monotonic_time() / 1000) >>> 0;

export default class CaelestiaExtension extends Extension {
    enable() {
        if (this._suspended) {
            GLib.source_remove(this._suspended);
            this._suspended = 0;
            return;
        }
        this._enabled = true;
        this._loadOptions();
        this._quickExits = 0;
        this._layers = new Map(); // id -> last message from the bridge
        this._windows = new Map(); // id -> Meta.Window
        this._struts = [];
        this._grab = [];
        this._lastFocus = null;
        this._special = null; // The special workspace on screen: {name, monitor}
        this._timers = new Set();
        this._winSignals = new Map();
        this._injections = new InjectionManager();

        const changed = () => this._queueState();
        const wm = global.workspace_manager;
        wm.connectObject(
            'active-workspace-changed', () => {
                this._hideSpecial();
                changed();
            },
            'notify::n-workspaces', changed,
            'workspaces-reordered', changed, this);
        global.display.connectObject(
            'window-created', (_d, win) => this._onWindow(win),
            'notify::focus-window', () => this._onFocus(),
            'in-fullscreen-changed', changed,
            'x11-display-opened', () => this._after(500, () => this._outliveShell()),
            'x11-display-closing', () => this._leaveX11(), this);
        // GNOME destroys this first when it ends, while timers still run
        Main.panel.connectObject('destroy', () => (this._ending = true), this);
        this._outliveShell();
        Main.layoutManager.connectObject('monitors-changed', () => {
            this._syncStruts();
            changed();
            // mutter moves windows around on its own when monitors change
            for (const ms of [0, 300, 1000])
                this._after(ms, () => [...this._layers.keys()].forEach(id => this._place(id)));
        }, this);
        this._lock = new LockScreen({
            send: message => this._send(message),
            surface: monitor => this._windowOn(monitor, m => m.lock),
            surfaceId: win => this._layerId(win),
            wallpaper: monitor => this._windowOn(monitor, m => m.ns === 'caelestia-background'),
            changed: () => this._syncPanel(),
        });
        this._panelItems = new PanelItems(this.path, changed);
        Main.sessionMode.connectObject('updated', () => {
            this._syncPanel();
            changed();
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
        this._linkFace();
        this._start();
        this._followWallpaper();
        this._followLogin();
        if (this._options.syncStyle)
            this._style = new StyleSync(mode => this._run('scheme', 'set', '-m', mode));
        this._systemStyle = new SystemStyle(this.path,
            {dialogs: this._options.styleDialogs, accent: this._options.syncAccent});
    }

    disable() {
        // GNOME restarts extensions while it locks, to turn off others that were enabled
        // before them. The shell should survive that.
        if (Main.sessionMode.isLocked && !this._suspended) {
            this._suspended = GLib.timeout_add_once(GLib.PRIORITY_DEFAULT, SUSPEND_MS, () => {
                this._suspended = 0;
                this._stop();
            });
            return;
        }
        this._stop();
    }

    _stop() {
        if (this._suspended)
            GLib.source_remove(this._suspended);
        this._suspended = 0;
        this._enabled = false;
        this._hideSpecial();
        this._unfollowWallpaper();
        this._loginMonitors?.forEach(m => m.cancel());
        this._loginMonitors = null;
        this._loginTimer = 0;
        this._style?.destroy();
        this._style = null;
        this._systemStyle?.destroy();
        this._systemStyle = null;
        this._setScreensOn(true);
        this._lock.destroy();
        this._lock = null;
        this._deactivate();
        this._panelItems.destroy();
        this._panelItems = null;
        this._unfixTray?.();
        this._unfixTray = null;
        for (const t of this._timers)
            GLib.source_remove(t);
        this._timers.clear();
        this._stateTimer = 0;
        global.workspace_manager.disconnectObject(this);
        global.display.disconnectObject(this);
        Main.panel.disconnectObject(this);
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

    // {"shortcuts": {"<Super>g": "sidebar", "<Super>k": null}, "syncStyle": false}
    _loadOptions() {
        this._options = {...OPTIONS};
        this._shortcuts = {...SHORTCUTS};
        const path = GLib.build_filenamev([GLib.get_user_config_dir(), 'caelestia', 'gnome.json']);
        if (!GLib.file_test(path, GLib.FileTest.EXISTS))
            return;
        try {
            const own = JSON.parse(new TextDecoder().decode(GLib.file_get_contents(path)[1]));
            for (const name of Object.keys(OPTIONS)) {
                if (typeof own[name] === 'boolean')
                    this._options[name] = own[name];
            }
            for (const [keys, action] of Object.entries(own.shortcuts ?? {})) {
                if (action)
                    this._shortcuts[keys] = String(action);
                else
                    delete this._shortcuts[keys];
            }
        } catch (e) {
            console.warn(`Caelestia: gnome.json is not used: ${e.message}`);
        }
    }

    _after(ms, fn) {
        const id = GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => {
            this._timers.delete(id);
            if (!this._ending)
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
        this._lock.report();
        this._proc.wait_async(null, proc => {
            // On logout this stops along with GNOME, which has taken its own parts apart already
            this._after(EXIT_MS, () => {
                if (this._enabled && proc === this._proc)
                    this._onExit();
            });
        });
        const proc = this._proc;
        this._after(PROVEN_MS, () => {
            if (proc === this._proc && this._active)
                this._keepExtensions();
        });
    }

    /**
     * On logout systemd stops GNOME and Xwayland at once. If Xwayland is gone first, GNOME asks
     * it for the time whenever a window closes, and waits forever. In a unit of its own that
     * systemd stops after GNOME's, Xwayland stays until GNOME ends it.
     */
    _outliveShell() {
        try {
            const read = path => new TextDecoder().decode(GLib.file_get_contents(path)[1]).trim();
            const unit = cgroup => cgroup.slice(cgroup.lastIndexOf('/') + 1);
            const own = read('/proc/self/cgroup');
            if (!unit(own).endsWith('.service'))
                return;
            const pid = read('/proc/thread-self/children').split(' ').find(child => {
                try {
                    return read(`/proc/${child}/comm`) === 'Xwayland' && read(`/proc/${child}/cgroup`) === own;
                } catch {
                    return false; // it has ended
                }
            });
            if (!pid)
                return;
            Gio.DBus.session.call('org.freedesktop.systemd1', '/org/freedesktop/systemd1',
                'org.freedesktop.systemd1.Manager', 'StartTransientUnit',
                new GLib.Variant('(ssa(sv)a(sa(sv)))', [`caelestia-xwayland-${pid}.scope`, 'fail', [
                    ['Description', new GLib.Variant('s', 'Xwayland, which has to end after GNOME Shell')],
                    ['PIDs', new GLib.Variant('au', [Number(pid)])],
                    ['Before', new GLib.Variant('as', [unit(own)])],
                    ['Slice', new GLib.Variant('s', 'session.slice')],
                    ['CollectMode', new GLib.Variant('s', 'inactive-or-failed')],
                ], []]), null, Gio.DBusCallFlags.NONE, -1, null, (bus, res) => {
                    try {
                        bus.call_finish(res);
                    } catch (e) {
                        console.warn(`Caelestia: GNOME may freeze on logout: ${e.message}`);
                    }
                });
        } catch (e) {
            console.warn(`Caelestia: GNOME may freeze on logout: ${e.message}`);
        }
    }

    /** GNOME also asks for the time when it loses a focused X11 window along with Xwayland. */
    _leaveX11() {
        if (global.display.focus_window?.get_client_type() === Meta.WindowClientType.X11)
            global.display.unset_input_focus(now());
    }

    /**
     * GNOME turns all extensions off when it does not close properly in its first minute, which
     * it marks with a file. It can freeze on logout, so the mark goes once Caelestia runs well.
     */
    _keepExtensions() {
        const mark = Gio.File.new_for_path(
            GLib.build_filenamev([GLib.get_user_runtime_dir(), 'gnome-shell-disable-extensions']));
        try {
            if (!mark.query_exists(null))
                return;
            // GNOME deletes the file later and fails without one. A link to nothing counts as missing.
            mark.delete(null);
            mark.make_symbolic_link('caelestia-runs-well', null);
        } catch (e) {
            console.warn(`Caelestia: GNOME may turn extensions off after a freeze: ${e.message}`);
        }
    }

    _onExit() {
        const ran = (GLib.get_monotonic_time() - this._startTime) / 1e6;
        console.warn(`Caelestia: shell stopped after ${Math.round(ran)} s`);
        this._cancellable.cancel();
        this._proc = this._stdin = null;
        this._deactivate();
        this._layers.clear();
        this._windows.clear();
        this._lock.sync();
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
            this._stdin = null; // it has ended, which wait_async reports
            if (!e.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.BROKEN_PIPE))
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
            if (m.lock)
                this._lock.sync();
            break;
        case 'layer-gone':
            this._layers.delete(m.id);
            this._windows.delete(m.id);
            this._lock.sync();
            break;
        case 'lock':
            this._lock.lock();
            break;
        case 'unlock':
            this._lock.unlock();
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
            this._preview(m.id).catch(e => {
                console.warn(`Caelestia: no preview of a window: ${e.message}`);
                return '';
            }).then(text => this._send({t: 'answer', ask: m.ask, text}));
            break;
        case 'capture':
            this._capture(m.monitor).catch(e => {
                console.warn(`Caelestia: could not capture the screen: ${e.message}`);
                return '';
            }).then(text => this._send({t: 'answer', ask: m.ask, text}));
            break;
        case 'special':
            if (m.do === 'show')
                this._showSpecial(m.name);
            else
                this._toggleSpecial(m.name);
            break;
        case 'panel-open':
            this._panelItems.open(m.id);
            break;
        case 'dpms':
            this._setScreensOn(m.on);
            break;
        case 'animations':
            this._setAnimations(m.on);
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
        for (const [accel, name] of Object.entries(this._shortcuts)) {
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
            if (name === 'special')
                this._toggleSpecial('special');
            else if (name === 'set-aside')
                this._toggleAside(global.display.focus_window);
            else if (name === 'screenshot')
                this._run('screenshot', 'region', '--clipboard');
            else if (name === 'record')
                this._run('record', 'toggle');
            else if (name === 'clipboard')
                this._ipc('launcher', 'search', '>clip ');
            else if (name === 'emoji')
                this._ipc('launcher', 'search', '>emoji ');
            else if (name === 'pick-colour')
                this._pickColour().catch(e => console.warn(`Caelestia: no colour picked: ${e.message}`));
            else if (name)
                this._press(name);
        });

        // Super opens Caelestia's launcher in place of the overview
        this._overlayBlocked = GObject.signal_handler_find(global.display, {signalId: 'overlay-key'});
        if (this._overlayBlocked)
            GObject.signal_handler_block(global.display, this._overlayBlocked);
        this._overlayId = global.display.connect('overlay-key', () => this._press('launcher'));

        this._takeNotifications().catch(e =>
            console.warn(`Caelestia: notifications stay with GNOME: ${e.message}`));
        this._notifications = new Notifications();

        this._limitOverview();

        // Caelestia shows its own volume and brightness indicators, but not on the lock screen
        this._injections.overrideMethod(Main.osdWindowManager, '_showOsdWindow', original =>
            function (index, icon, ...args) {
                if (!Main.sessionMode.isLocked && /audio-volume|display-brightness/.test(icon?.to_string?.()))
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
        // It is gone for a moment if Caelestia restarts during this
        if (owner !== await bus('GetNameOwner', '(s)', [service]).catch(() => null))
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
        this._setAnimations(true);
        if (!this._active)
            return;
        this._active = false;
        this._notifications.destroy();
        this._notifications = null;
        global.display.disconnect(this._accelId);
        for (const action of this._accels.keys()) {
            Main.wm.allowKeybinding(Meta.external_binding_name_for_action(action), Shell.ActionMode.NONE);
            global.display.ungrab_accelerator(action);
        }
        global.display.disconnect(this._overlayId);
        if (this._overlayBlocked)
            GObject.signal_handler_unblock(global.display, this._overlayBlocked);
        this._injections.clear();
        this._showDash();
        if (this._appGridHidden) {
            this._appGridHidden = false;
            this._unsizeDash();
            Main.overview._overview.controls.dash?._showAppsIcon.show();
            Main.wm.allowKeybinding('toggle-application-view',
                Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW);
        }

        const {panelBox} = Main.layoutManager;
        Main.layoutManager.untrackChrome(panelBox);
        Main.layoutManager.trackChrome(panelBox, {affectsStruts: true, trackFullscreen: true});
        this._syncPanel();
        this._syncStruts();
    }

    _syncPanel() {
        // GNOME's lock screen keeps its own bar, unless Caelestia's covers it
        const locked = Main.sessionMode.isLocked;
        Main.layoutManager.panelBox.visible = locked ? !this._lock?.covered : !this._active;
        const float = !!this._active && !locked;
        if (float && !this._stopButtons)
            this._floatStopButtons();
        else if (!float && this._stopButtons)
            this._restoreStopButtons();
        this._queueState();
    }

    // Moves GNOME's stop buttons out of the hidden panel, next to Caelestia's bar
    _floatStopButtons() {
        // The name gives the buttons their panel style
        const box = new St.BoxLayout({
            name: 'panel', style: 'border-radius: 99px; padding: 0;', visible: false,
        });
        const place = () => {
            const area = Main.layoutManager.getWorkAreaForMonitor(Main.layoutManager.primaryIndex);
            box.set_position(area.x + STOP_BUTTONS_MARGIN,
                area.y + area.height - box.height - STOP_BUTTONS_MARGIN);
        };
        this._floating = [];
        const sync = () => {
            box.visible = this._floating.some(({button}) => button.visible);
        };
        for (const role of STOP_BUTTONS) {
            const button = Main.panel.statusArea[role];
            const parent = button?.container.get_parent();
            if (!parent)
                continue;
            const index = parent.get_children().indexOf(button.container);
            parent.remove_child(button.container);
            box.add_child(button.container);
            button.connectObject('notify::visible', sync, box);
            this._floating.push({button, parent, index});
        }
        Main.layoutManager.addTopChrome(box, {trackFullscreen: false});
        box.connect('notify::height', place);
        global.display.connectObject('workareas-changed', place, box);
        this._stopButtons = box;
        place();
        sync();
    }

    _restoreStopButtons() {
        // Backwards, so that every index is still valid
        for (const {button, parent, index} of this._floating.reverse()) {
            this._stopButtons.remove_child(button.container);
            parent.insert_child_at_index(button.container, index);
        }
        this._floating = [];
        this._stopButtons.destroy();
        this._stopButtons = null;
    }

    // Super belongs to the launcher, and that also replaces the app grid
    _limitOverview() {
        // Other extensions reconnect GNOME's handler for Super when they are turned off, so
        // blocking it is not enough. Refuse what it asks for while the signal is emitted.
        const overlayKey = GObject.signal_lookup('overlay-key', Meta.Display.$gtype);
        const superPressed = () => GObject.signal_get_invocation_hint(global.display)?.signal_id === overlayKey;
        const {controls} = Main.overview._overview;
        const {hideAppGrid, hideOverviewBar} = this._options;
        // Without a style, GNOME fails to measure new apps and leaves them invisible. With no
        // apps at all it measures the button of the app grid, which has none while it is hidden.
        this._injections.overrideMethod(controls.dash, '_adjustIconSize', original =>
            function () {
                const icons = [...this._box.get_children().filter(c => !c.animatingOut), this._showAppsIcon]
                    .map(c => c.child?._delegate?.icon).filter(icon => icon);
                icons.forEach(icon => icon.ensure_style());
                if (icons[0].icon)
                    original.call(this);
            });
        if (hideOverviewBar)
            this._hideDash(controls.dash);
        this._injections.overrideMethod(Main.overview, 'show', original =>
            function (state, ...args) {
                if (!superPressed() && !(hideAppGrid && state === ControlsState.APP_GRID))
                    original.call(this, state, ...args);
            });
        this._injections.overrideMethod(controls, '_shiftState', original =>
            function (direction) {
                const toGrid = direction === Meta.MotionDirection.UP && Main.overview.visible;
                if (!superPressed() && !(hideAppGrid && toGrid))
                    original.call(this, direction);
            });
        if (!hideAppGrid)
            return;
        this._injections.overrideMethod(controls, 'gestureBegin', original =>
            function (tracker) {
                original.call(this, {
                    confirmSwipe: (distance, points, ...args) => tracker.confirmSwipe(
                        distance, points.filter(p => p !== ControlsState.APP_GRID), ...args),
                });
            });
        controls.dash.showAppsButton.checked = false;
        controls.dash._showAppsIcon.hide();
        this._sizeDash(controls.dash);
        Main.wm.allowKeybinding('toggle-application-view', Shell.ActionMode.NONE);
        this._appGridHidden = true;
    }

    _hideDash(dash) {
        dash.hide();
        dash.height = 0; // GNOME keeps its place otherwise
        // Another extension may replace it with its own
        const id = dash.connect('destroy', () => (this._showDash = () => {}));
        this._showDash = () => {
            this._showDash = () => {};
            dash.disconnect(id);
            dash.set_height(-1);
            dash.show();
        };
    }

    _showDash() {}

    // The background of GNOME's dash is as high as the button that is hidden now, which no
    // longer follows the size of the icons. Without any icons it would be a narrow strip.
    _sizeDash(dash) {
        const sizer = dash._background.get_first_child();
        const constraint = sizer.get_constraints().find(c => c.coordinate === Clutter.BindCoordinate.HEIGHT);
        if (!constraint)
            return;
        sizer.remove_constraint(constraint);
        const size = () => {
            const {scale_factor: scale} = St.ThemeContext.get_for_stage(global.stage);
            sizer.height = (dash.iconSize + 2 * DASH_ICON_PADDING) * scale;
        };
        const id = dash.connect('icon-size-changed', size);
        size();
        const show = () => (dash._background.visible = dash._box.get_n_children() > 0);
        const ids = ['child-added', 'child-removed'].map(s => dash._box.connect(s, show));
        show();
        // Another extension may replace it with its own
        const gone = dash._background.connect('destroy', () => {
            this._unsizeDash = () => {};
            dash.disconnect(id);
            ids.forEach(i => dash._box.disconnect(i));
        });
        this._unsizeDash = () => {
            this._unsizeDash = () => {};
            dash.disconnect(id);
            dash._background.disconnect(gone);
            ids.forEach(i => dash._box.disconnect(i));
            dash._background.show();
            sizer.set_height(-1);
            sizer.add_constraint(constraint);
        };
    }

    _unsizeDash() {}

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
            const [top, bottom, left, right] =
                [s.top, s.bottom, s.left, s.right].map(n => n - FRAME_OVERLAP);
            add(m.x, m.y, m.width, top);
            add(m.x, m.y + m.height - bottom, m.width, bottom);
            add(m.x, m.y, left, m.height);
            add(m.x + m.width - right, m.y, right, m.height);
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
                setAside.delete(win);
                if (this._lastFocus === win)
                    this._lastFocus = null;
                this._queueState();
            }),
        ];
        for (const s of ['workspace-changed', 'position-changed', 'size-changed', 'notify::wm-class',
            'notify::fullscreen', 'notify::above', 'notify::minimized'])
            ids.push(win.connect(s, changed));
        ids.push(win.connect('notify::minimized', () => this._onMinimized(win)));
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

    // The window of one of Caelestia's layers on a monitor
    _windowOn(monitor, matches) {
        for (const [id, m] of this._layers) {
            if (m.monitor === monitor && matches(m))
                return this._windows.get(id) ?? null;
        }
        return null;
    }

    _adopt(win) {
        const id = this._layerId(win);
        if (id === null || this._windows.get(id) === win)
            return;
        this._windows.set(id, win);
        const place = () => {
            this._place(id);
            this._lock?.sync();
        };
        // GNOME places a new window itself at some point, which undoes a move from before that
        let tries = 20;
        const moved = () => {
            if (tries-- > 0)
                this._after(0, () => this._windows.get(id) === win && this._place(id));
        };
        this._winSignals.get(win).push(win.connect('shown', place), win.connect('shown', moved),
            win.connect('size-changed', place), win.connect('position-changed', moved));
        this._place(id);
        this._after(200, () => this._windows.get(id) === win && this._place(id));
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
            win.focus(now());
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

    // ---- Special workspaces ----

    _windowsAside(name) {
        return [...setAside.keys()].filter(w => setAside.get(w).name === name);
    }

    // Moves a window to a special workspace, or takes it back
    _toggleAside(win, name = 'special') {
        if (!win || !this._reported(win) || Main.sessionMode.isLocked)
            return;
        if (setAside.has(win))
            this._takeBack(win);
        else
            this._setAside(win, name);
    }

    _setAside(win, name) {
        const {above} = setAside.get(win) ?? {above: win.is_above()};
        setAside.set(win, {name, above});
        if (this._special?.name === name)
            this._raise(win);
        else
            this._lower(win);
        this._queueState();
    }

    _takeBack(win) {
        const {above} = setAside.get(win);
        setAside.delete(win);
        if (!above)
            win.unmake_above();
        win.change_workspace(global.workspace_manager.get_active_workspace());
        win.unminimize();
        if (this._special && this._windowsAside(this._special.name).length === 0)
            this._special = null;
        this._queueState();
    }

    _raise(win) {
        win.change_workspace(global.workspace_manager.get_active_workspace());
        if (win.get_monitor() !== this._special.monitor)
            win.move_to_monitor(this._special.monitor);
        win.unminimize();
        win.make_above();
    }

    _lower(win) {
        if (!setAside.get(win).above)
            win.unmake_above();
        win.minimize();
    }

    _toggleSpecial(name) {
        if (this._special?.name === name)
            this._hideSpecial();
        else
            this._showSpecial(name);
    }

    _showSpecial(name) {
        if (Main.sessionMode.isLocked || this._special?.name === name)
            return;
        const windows = this._windowsAside(name);
        if (windows.length === 0) {
            Main.osdWindowManager.showAll(Gio.ThemedIcon.new('window-minimize-symbolic'),
                'No windows are set aside. Super+Shift+Z sets one aside.');
            return;
        }
        this._hideSpecial();
        Main.overview.hide();
        this._special = {name, monitor: global.display.get_current_monitor()};
        windows.forEach(w => this._raise(w));
        windows.at(-1).activate(now());
        this._queueState();
    }

    _hideSpecial() {
        if (!this._special)
            return;
        const windows = this._windowsAside(this._special.name);
        this._special = null; // First, as minimizing the last one would do the same
        windows.forEach(w => this._lower(w));
        this._queueState();
    }

    // Windows can also be minimized and brought back in GNOME's own ways
    _onMinimized(win) {
        const aside = setAside.get(win);
        if (!aside)
            return;
        const shown = this._special?.name === aside.name;
        if (!win.minimized && !shown)
            this._after(0, () => setAside.has(win) && !win.minimized && this._showSpecial(aside.name));
        else if (win.minimized && shown && this._windowsAside(aside.name).every(w => w.minimized))
            this._special = null;
    }

    // ---- Game mode ----

    _setAnimations(on) {
        if (on === !this._still)
            return;
        this._still = !on;
        const settings = St.Settings.get();
        if (on)
            settings.uninhibit_animations();
        else
            settings.inhibit_animations();
    }

    // ---- Turning the screens off ----

    _setScreensOn(on) {
        if (on === !this._screensOff)
            return;
        this._screensOff = !on;
        const idle = global.backend.get_core_idle_monitor();
        if (this._activeWatch)
            idle.remove_watch(this._activeWatch);
        this._activeWatch = 0;
        Gio.DBus.session.call('org.gnome.Mutter.DisplayConfig', '/org/gnome/Mutter/DisplayConfig',
            'org.freedesktop.DBus.Properties', 'Set', new GLib.Variant('(ssv)',
                ['org.gnome.Mutter.DisplayConfig', 'PowerSaveMode', new GLib.Variant('i', on ? 0 : 3)]),
            null, Gio.DBusCallFlags.NONE, -1, null, null);
        // Whatever turned them off, moving the mouse or a key has to bring them back
        if (!on) {
            this._activeWatch = idle.add_user_active_watch(() => {
                this._activeWatch = 0;
                this._setScreensOn(true);
            });
        }
    }

    // ---- Screenshots and colours ----

    _run(...args) {
        try {
            return Gio.Subprocess.new([`${GLib.get_home_dir()}/.local/bin/caelestia`, ...args], Gio.SubprocessFlags.NONE);
        } catch (e) {
            console.warn(`Caelestia: could not run caelestia ${args[0]}: ${e.message}`);
            return null;
        }
    }

    _ipc(...args) {
        return this._run('shell', 'ipc', ...args);
    }

    // Copies the colour of the pixel that is clicked
    async _pickColour() {
        if (this._picking)
            return;
        this._picking = true;
        try {
            const colour = await new Screenshot.PickPixel(new Shell.Screenshot()).pickAsync();
            if (!colour)
                return; // Escape
            const hex = `#${[colour.red, colour.green, colour.blue].map(n => n.toString(16).padStart(2, '0')).join('')}`;
            St.Clipboard.get_default().set_text(St.ClipboardType.CLIPBOARD, hex);
            this._ipc('toaster', 'success', 'Colour copied', hex, 'colorize');
        } finally {
            this._picking = false;
        }
    }

    // Saves a picture of one monitor, which Caelestia deletes after loading it
    async _capture(connector) {
        const monitor = Main.layoutManager.monitors[this._connectors().indexOf(connector)];
        if (!monitor || Main.sessionMode.isLocked)
            return '';
        const [content, scale] = await new Promise((resolve, reject) => {
            const shooter = new Shell.Screenshot();
            shooter.screenshot_stage_to_content((_s, res) => {
                try {
                    resolve(shooter.screenshot_stage_to_content_finish(res));
                } catch (e) {
                    reject(e);
                }
            });
        });
        const dir = `${GLib.get_user_runtime_dir()}/caelestia-gnome`;
        GLib.mkdir_with_parents(dir, 0o700);
        const path = `${dir}/capture-${GLib.uuid_string_random()}.png`;
        const stream = Gio.File.new_for_path(path).create(Gio.FileCreateFlags.PRIVATE, null);
        const [x, y, w, h] = [monitor.x, monitor.y, monitor.width, monitor.height].map(n => Math.round(n * scale));
        await new Promise((resolve, reject) => {
            Shell.Screenshot.composite_to_stream(content.get_texture(), x, y, w, h, scale, null, 0, 0, 1, stream,
                (_o, res) => {
                    try {
                        resolve(Shell.Screenshot.composite_to_stream_finish(res));
                    } catch (e) {
                        reject(e);
                    }
                });
        });
        stream.close(null);
        return path;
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
                    minimized: w.minimized,
                    floating: !w.is_maximized(), pinned: setAside.get(w)?.above ?? w.is_above(),
                    special: setAside.get(w)?.name ?? null,
                    xwayland: w.get_client_type() === Meta.WindowClientType.X11,
                    order: recent.indexOf(w),
                };
            });
        const focus = this._lastFocus && this._reported(this._lastFocus) && !this._lastFocus.minimized
            ? this._lastFocus.get_id().toString(16) : '';
        const [x, y] = global.get_pointer();
        const brightness = {};
        for (const {name} of monitors) {
            const scale = this._brightnessScale(name);
            if (scale)
                brightness[name] = Math.round(scale.value * 1000) / 1000;
        }
        // Buttons of other extensions, which are out of sight while GNOME's panel is hidden
        const panel = this._active && !Main.sessionMode.isLocked ? this._panelItems.list() : [];
        this._send({t: 'state', brightness, panel, monitors, workspaces, windows, special: this._special, active: focus, kb: this._keyboard(), cursor: {x, y}});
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

    // ---- Wallpaper ----

    _followWallpaper() {
        if (!this._options.syncWallpaper)
            return;
        this._wallpaperDir = GLib.build_filenamev([GLib.get_user_state_dir(), 'caelestia-gnome']);
        GLib.mkdir_with_parents(this._wallpaperDir, 0o700);
        this._background = new Gio.Settings({schema_id: 'org.gnome.desktop.background'});
        this._interface = new Gio.Settings({schema_id: 'org.gnome.desktop.interface'});
        const changed = () => this._applyWallpaper();
        this._background.connectObject('changed::picture-uri', changed, 'changed::picture-uri-dark', changed, this);
        this._interface.connectObject('changed::color-scheme', changed, this);
        this._choice = Gio.File.new_for_path(GLib.build_filenamev(
            [GLib.get_user_state_dir(), 'caelestia', 'wallpaper', 'path.txt']));
        this._choiceMonitor = this._choice.monitor_file(Gio.FileMonitorFlags.WATCH_MOVES, null);
        this._choiceMonitor.connect('changed', () => this._adoptWallpaper());
        this._applyWallpaper();
        this._adoptWallpaper();
    }

    /** The login screen cannot read the user's files, so it gets its wallpaper and colours from here. */
    _followLogin() {
        const script = `${GLib.get_home_dir()}/.local/lib/caelestia-gnome/login-look`;
        if (!GLib.file_test(script, GLib.FileTest.IS_EXECUTABLE))
            return;
        const update = () => {
            this._loginTimer ||= this._after(LOGIN_DELAY_MS, () => {
                this._loginTimer = 0;
                try {
                    Gio.Subprocess.new([script], Gio.SubprocessFlags.NONE);
                } catch (e) {
                    console.warn(`Caelestia: the login screen stays as it is: ${e.message}`);
                }
            });
        };
        const state = GLib.build_filenamev([GLib.get_user_state_dir(), 'caelestia']);
        this._loginMonitors = [
            GLib.getenv('CAELESTIA_LOGIN_THEME') ?? LOGIN_THEME,
            GLib.build_filenamev([GLib.get_user_config_dir(), 'caelestia', 'login.json']),
            `${state}/scheme.json`,
            `${state}/wallpaper/path.txt`,
        ].map(path => {
            const monitor = Gio.File.new_for_path(path).monitor_file(Gio.FileMonitorFlags.WATCH_MOVES, null);
            monitor.connect('changed', update);
            return monitor;
        });
        update();
    }

    _unfollowWallpaper() {
        this._background?.disconnectObject(this);
        this._interface?.disconnectObject(this);
        this._choiceMonitor?.cancel();
        this._watchWallpaper(null);
        this._background = this._interface = this._choice = this._choiceMonitor = null;
    }

    _readText(path) {
        try {
            return new TextDecoder().decode(GLib.file_get_contents(path)[1]).trim();
        } catch {
            return '';
        }
    }

    _setLastWallpaper(text) {
        GLib.file_set_contents(`${this._wallpaperDir}/last-wallpaper`, text);
    }

    _modified(file) {
        try {
            return file.query_info('time::modified,time::modified-usec', Gio.FileQueryInfoFlags.NONE, null)
                .get_modification_date_time().to_utc().format('%s.%f');
        } catch {
            return null; // It is being replaced, or gone
        }
    }

    _isImage(path) {
        return !!Gio.content_type_guess(path, null)[0]?.startsWith('image/');
    }

    // Makes a wallpaper that was chosen in Caelestia GNOME's own one, too
    _adoptWallpaper() {
        if (!this._choice || this._wallpaperProc)
            return;
        const path = this._readText(this._choice.get_path());
        // Not one that came from GNOME, as it is or as a copy
        if (!path || path === this._sentWallpaper || path.startsWith(`${this._wallpaperDir}/`))
            return;
        const file = Gio.File.new_for_path(path);
        const modified = this._modified(file);
        const uri = file.get_uri();
        if (!modified || !this._isImage(path))
            return; // GNOME cannot show videos
        this._sentWallpaper = path;
        const keys = ['picture-uri', 'picture-uri-dark'];
        const dark = this._interface.get_string('color-scheme') === 'prefer-dark';
        if (this._background.get_string(keys[Number(dark)]) === uri)
            return;
        this._setLastWallpaper(`${uri} ${modified}`);
        const settings = new Gio.Settings({schema_id: 'org.gnome.desktop.background'});
        settings.delay(); // both at once, so that no mixture is applied to Caelestia
        keys.forEach(key => settings.set_string(key, uri));
        settings.apply();
    }

    // Applies each change in GNOME once, so that a wallpaper chosen in Caelestia stays
    _applyWallpaper() {
        if (!this._background || this._wallpaperProc)
            return;
        const dark = this._interface.get_string('color-scheme') === 'prefer-dark';
        const uri = this._background.get_string(dark ? 'picture-uri-dark' : 'picture-uri');
        const path = uri ? Gio.File.new_for_uri(uri).get_path() : null;
        this._watchWallpaper(path);
        const modified = path && this._modified(Gio.File.new_for_path(path));
        if (!modified)
            return;
        const wallpaper = `${uri} ${modified}`;
        const last = this._readText(`${this._wallpaperDir}/last-wallpaper`);
        if (wallpaper === last)
            return;
        this._setLastWallpaper(wallpaper);
        const current = this._readText(this._choice.get_path());
        // The first time, the one already chosen in Caelestia wins
        if ((!last && current) || !(this._isImage(path) || path.endsWith('/background')))
            return;
        // Caelestia knows pictures by their path. GNOME's apps overwrite one file with each
        // new wallpaper, so give it a copy with a name of its own.
        let source = path;
        if (path === `${GLib.get_user_config_dir()}/background` || path === current) {
            source = `${this._wallpaperDir}/wallpaper-${GLib.get_real_time()}`;
            try {
                Gio.File.new_for_path(path).copy(Gio.File.new_for_path(source), Gio.FileCopyFlags.NONE, null, null);
            } catch (e) {
                console.warn(`Caelestia: could not copy the wallpaper: ${e.message}`);
                return;
            }
        }
        this._sentWallpaper = source;
        try {
            this._wallpaperProc = Gio.Subprocess.new(
                [`${GLib.get_home_dir()}/.local/bin/caelestia`, 'wallpaper', 'set', source],
                Gio.SubprocessFlags.STDOUT_SILENCE | Gio.SubprocessFlags.STDERR_SILENCE);
        } catch (e) {
            console.warn(`Caelestia: could not set the wallpaper: ${e.message}`);
            return;
        }
        this._wallpaperProc.wait_check_async(null, (proc, res) => {
            this._wallpaperProc = null;
            try {
                proc.wait_check_finish(res);
            } catch (e) {
                console.warn(`Caelestia: could not set the wallpaper: ${e.message}`);
            }
            if (!this._choice)
                return;
            this._removeCopies();
            // It may have changed again
            this._applyWallpaper();
            this._adoptWallpaper();
        });
    }

    // Keeps only the copy that Caelestia shows
    _removeCopies() {
        const current = this._readText(this._choice.get_path());
        const dir = Gio.File.new_for_path(this._wallpaperDir);
        const files = dir.enumerate_children('standard::name', Gio.FileQueryInfoFlags.NONE, null);
        for (let info; (info = files.next_file(null));) {
            const path = `${this._wallpaperDir}/${info.get_name()}`;
            if (info.get_name().startsWith('wallpaper-') && path !== current)
                GLib.unlink(path);
        }
        files.close(null);
    }

    // Files and the image viewer overwrite one file, which leaves the settings as they are
    _watchWallpaper(path) {
        if (path === (this._watched ?? null))
            return;
        this._watched = path;
        this._watchMonitor?.cancel();
        this._watchMonitor = null;
        if (this._watchTimer) {
            GLib.source_remove(this._watchTimer);
            this._timers.delete(this._watchTimer);
        }
        this._watchTimer = 0;
        if (!path)
            return;
        this._watchMonitor = Gio.File.new_for_path(path).monitor_file(Gio.FileMonitorFlags.NONE, null);
        this._watchMonitor.connect('changed', () => {
            // Wait until it is written completely
            if (this._watchTimer) {
                GLib.source_remove(this._watchTimer);
                this._timers.delete(this._watchTimer);
            }
            this._watchTimer = this._after(WALLPAPER_DELAY_MS, () => {
                this._watchTimer = 0;
                this._applyWallpaper();
            });
        });
    }

    // Caelestia shows ~/.face. Unless there is one, use the picture from GNOME's settings.
    _linkFace() {
        const face = Gio.File.new_for_path(`${GLib.get_home_dir()}/.face`);
        const icon = `/var/lib/AccountsService/icons/${GLib.get_user_name()}`;
        if (face.query_exists(null) || !GLib.file_test(icon, GLib.FileTest.EXISTS))
            return;
        try {
            face.make_symbolic_link(icon, null);
        } catch (e) {
            console.warn(`Caelestia: could not use the picture from GNOME: ${e.message}`);
        }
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
            if (m.to.startsWith('special:')) {
                this._setAside(win, m.to.slice('special:'.length) || 'special');
                return;
            }
            if (setAside.has(win))
                this._takeBack(win);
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
        case 'focus':
            if (setAside.has(win))
                this._showSpecial(setAside.get(win).name);
            Main.activateWindow(win, now());
            break;
        case 'minimize':
            win.minimize();
            break;
        case 'close':
            win.delete(time);
            break;
        }
    }
}
