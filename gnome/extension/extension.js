// Compositor half of the Caelestia GNOME port. The bridge owns all protocol logic; this
// file only does what needs Mutter: placing windows, struts, focus, and reporting state.

import Clutter from 'gi://Clutter';
import Cogl from 'gi://Cogl';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import {Extension, InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Background from 'resource:///org/gnome/shell/ui/background.js';
import {ControlsState} from 'resource:///org/gnome/shell/ui/overviewControls.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {getInputSourceManager} from 'resource:///org/gnome/shell/ui/status/keyboard.js';
import {PickPixel, showScreenshotUI} from 'resource:///org/gnome/shell/ui/screenshot.js';

import {ClipboardHistory} from './clipboard.js';
import {LockScreen} from './lock.js';
import {Notifications} from './notifications.js';
import {PanelItems} from './panel.js';
import {SpecialWorkspaces} from './special.js';
import {StyleSync} from './style.js';
import {SystemStyle} from './system.js';
import {Tray} from './tray.js';

const TITLE_PREFIX = 'caelestia-gnome-layer:';
const NOTIFICATIONS_HELPER = 'org.gnome.Shell.Notifications';
const KEYBINDINGS = [
    'launcher', 'showall', 'dashboard', 'sidebar', 'utilities', 'session', 'nexus',
];
// GNOME has a shortcut named "screenshot" itself, and names are shared.
const TOOLS = ['take-screenshot', 'annotate', 'pick-colour', 'toggle-recording', 'clipboard-history', 'emoji-picker'];
const SPECIAL = ['special-workspace', 'set-aside'];
// GNOME's shortcut for its own screenshot tool, and where that works
const PRINT = 'show-screenshot-ui';
const PRINT_MODES = Shell.ActionMode.ALL & ~Shell.ActionMode.LOGIN_SCREEN;
const BACKGROUND_NAMESPACE = 'caelestia-background';
const WALLPAPER_DELAY_MS = 500;
// Windows reach this far below Caelestia's frame, whose soft edge would show the wallpaper.
const FRAME_OVERLAP = 1;
// zwlr_layer_shell_v1.layer
const LAYER_BOTTOM = 1;
const LAYER_OVERLAY = 3;
const KEYBOARD_EXCLUSIVE = 1;
// The only panel buttons without another place in Caelestia. Without them nothing on
// screen tells that it is being recorded or shared.
const STOP_BUTTONS = ['screenRecording', 'screenSharing'];
const STOP_BUTTONS_MARGIN = 12;
const STATE_INTERVAL_MS = 40;
const PREVIEW_INTERVAL_MS = 100;
const TOOL_DELAY_MS = 500;
const DASH_ICON_PADDING = 6; // as in GNOME's style

Gio._promisify(Shell.Screenshot, 'composite_to_stream');
Gio._promisify(Shell.Screenshot.prototype, 'screenshot_stage_to_content');
Gio._promisify(Gio.File.prototype, 'replace_contents_bytes_async', 'replace_contents_finish');

/** Gives the wallpaper the same rounded corners as GNOME's own in the overview. */
const RoundedCorners = GObject.registerClass(
class CaelestiaRoundedCorners extends Clutter.ShaderEffect {
    vfunc_get_static_snippet() {
        return Cogl.Snippet.new(Cogl.SnippetHook.FRAGMENT, `
            uniform vec2 size;
            uniform vec4 bounds;
            uniform float radius;`, `
            vec2 center = (bounds.xy + bounds.zw) * 0.5;
            vec2 edge = abs(cogl_tex_coord_in[0].xy * size - center)
                - (bounds.zw - bounds.xy) * 0.5 + radius;
            float dist = length(max(edge, 0.0)) + min(max(edge.x, edge.y), 0.0) - radius;
            cogl_color_out *= 1.0 - smoothstep(-0.5, 0.5, dist / max(fwidth(dist), 0.0001));`);
    }

    update(monitorIndex, radius) {
        const m = Main.layoutManager.monitors[monitorIndex];
        if (!m)
            return;
        const area = Main.layoutManager.getWorkAreaForMonitor(monitorIndex);
        const [x, y] = [area.x - m.x, area.y - m.y];
        this.set_uniform_float('size', 2, [m.width, m.height]);
        this.set_uniform_float('bounds', 4, [x, y, x + area.width, y + area.height]);
        this.set_uniform_float('radius', 1, [radius]);
    }
});

/** Newline separated JSON over a unix socket. Only the latest client is served. */
class Server {
    constructor(onConnect, onMessage, onDisconnect) {
        this._handlers = {onConnect, onMessage, onDisconnect};
        this._path = GLib.build_filenamev([GLib.get_user_runtime_dir(), 'caelestia-gnome.sock']);
        this._cancellable = new Gio.Cancellable();
        GLib.unlink(this._path);
        this._service = new Gio.SocketService();
        this._service.add_address(Gio.UnixSocketAddress.new(this._path),
            Gio.SocketType.STREAM, Gio.SocketProtocol.DEFAULT, null);
        this._service.connect('incoming', (_service, connection) => {
            this._accept(connection);
            return true;
        });
        this._service.start();
    }

    get connected() {
        return !!this._connection;
    }

    _accept(connection) {
        this._drop();
        this._connection = connection;
        this._queue = [];
        this._writing = false;
        const input = new Gio.DataInputStream({base_stream: connection.get_input_stream()});
        this._read(connection, input);
        this._handlers.onConnect();
    }

    _read(connection, input) {
        input.read_line_async(GLib.PRIORITY_DEFAULT, this._cancellable, (_stream, res) => {
            let line = null;
            try {
                [line] = input.read_line_finish_utf8(res);
            } catch (e) {
                if (e.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED))
                    return;
            }
            if (connection !== this._connection)
                return;
            if (line === null) {
                this._drop();
                return;
            }
            try {
                this._handlers.onMessage(JSON.parse(line));
            } catch (e) {
                logError(e, 'caelestia-gnome: could not handle message');
            }
            this._read(connection, input);
        });
    }

    send(message) {
        if (!this._connection)
            return;
        this._queue.push(`${JSON.stringify(message)}\n`);
        this._flush();
    }

    _flush() {
        if (this._writing || !this._queue.length)
            return;
        const connection = this._connection;
        const data = new TextEncoder().encode(this._queue.join(''));
        this._queue = [];
        this._writing = true;
        const output = connection.get_output_stream();
        output.write_all_async(data, GLib.PRIORITY_DEFAULT, this._cancellable, (_stream, res) => {
            try {
                output.write_all_finish(res);
            } catch {
                if (connection === this._connection)
                    this._drop();
                return;
            }
            if (connection !== this._connection)
                return;
            this._writing = false;
            this._flush();
        });
    }

    _drop() {
        if (!this._connection)
            return;
        this._connection.close(null);
        this._connection = null;
        this._handlers.onDisconnect();
    }

    /** Writes a last message without waiting for the main loop. */
    destroy(farewell) {
        this._cancellable.cancel();
        if (this._connection && farewell) {
            try {
                this._connection.get_output_stream()
                    .write_all(`${JSON.stringify(farewell)}\n`, null);
            } catch {
                // The bridge is already gone.
            }
        }
        this._drop();
        this._service.stop();
        this._service.close();
        GLib.unlink(this._path);
    }
}

export default class CaelestiaExtension extends Extension {
    enable() {
        this._settings = this.getSettings();
        this._injections = new InjectionManager();
        this._layers = new Map();
        this._windows = new Map();
        this._struts = [];
        this._grab = [];
        this._lastState = '';
        this._captures = new Map();
        this._captured = new Map();
        this._backgrounds = new Set();

        this._lock = new LockScreen({
            send: message => this._server?.send(message),
            surface: monitor => this._layerOn(monitor, l => l.lock),
            surfaceId: window => this._windows.get(window),
            wallpaper: monitor => this._layerOn(monitor, l => l.namespace === BACKGROUND_NAMESPACE),
            changed: () => {
                this._syncPanel();
                this._updateFocus();
            },
        });
        this._panelItems = new PanelItems(this.path, () => this._queueState());
        this._special = new SpecialWorkspaces(() => this._queueState());
        this._followBackgrounds();
        this._followWallpaper();
        this._connectState();
        this._server = new Server(
            () => this._onConnected(),
            message => this._onMessage(message),
            () => this._onDisconnected());
        for (const window of global.display.list_all_windows())
            this._trackWindow(window);
    }

    disable() {
        // GNOME restarts this extension while locking, to disable others that were enabled
        // before it. The shell should survive that.
        this._server.destroy(Main.sessionMode.isLocked ? null : {t: 'quit'});
        this._server = null;
        this._lock.destroy();
        this._lock = null;
        this._panelItems.destroy();
        this._panelItems = null;
        this._special.destroy();
        this._special = null;
        this._wallpaperSettings.disconnectObject(this);
        this._interfaceSettings.disconnectObject(this);
        this._wallpaperSettings = this._interfaceSettings = null;
        this._watchWallpaper(null);
        this._choiceMonitor.cancel();
        this._choiceMonitor = this._choice = null;
        if (this._stateSource)
            GLib.source_remove(this._stateSource);
        this._stateSource = 0;

        this._backgroundInjections.clear();
        this._backgroundInjections = null;
        for (const {actor} of this._backgrounds)
            actor.disconnectObject(this);
        this._backgrounds.clear();
        for (const window of this._windows.keys())
            window.disconnectObject(this);
        this._windows.clear();
        global.display.disconnectObject(this);
        global.workspace_manager.disconnectObject(this);
        Main.layoutManager.disconnectObject(this);
        Main.overview.disconnectObject(this);
        this._keymap.disconnectObject(this);
        this._keymap = null;
        this._inputSources.disconnectObject(this);
        this._inputSources = null;

        this._injections = null;
        this._settings = null;
        this._layers = null;
    }

    // --- Integration that is only active while the shell runs ---

    _onConnected() {
        this._lastState = '';
        this._sendState();
        this._lock.report();
        this._applyWallpaper();
        this._adoptWallpaper();

        for (const name of KEYBINDINGS) {
            Main.wm.addKeybinding(name, this._settings, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
                Shell.ActionMode.NORMAL, () => this._shortcut(name));
        }
        for (const name of TOOLS) {
            Main.wm.addKeybinding(name, this._settings, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
                Shell.ActionMode.NORMAL, () => this._tool(name));
        }
        for (const name of SPECIAL) {
            Main.wm.addKeybinding(name, this._settings, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
                Shell.ActionMode.NORMAL, () => this._specialShortcut(name));
        }
        if (this._settings.get_boolean('super-opens-launcher')) {
            this._overlayKeyId = global.display.connect('overlay-key', () => {
                if (this._lock.shielded)
                    return;
                if (Main.overview.visible)
                    Main.overview.hide();
                else
                    this._shortcut('launcher');
            });
        }
        if (this._settings.get_boolean('print-takes-screenshot')) {
            this._printReplaced = true;
            Main.wm.setCustomKeybindingHandler(PRINT, PRINT_MODES, (...args) => {
                // Caelestia's tool would close an open menu, or be below the overview.
                if (Main.actionMode === Shell.ActionMode.NORMAL && !this._lock?.shielded)
                    this._tool('take-screenshot');
                else
                    showScreenshotUI(...args);
            });
        }
        if (this._settings.get_boolean('hide-top-panel'))
            this._tray = new Tray();
        this._limitOverview();
        if (this._settings.get_boolean('hide-osd')) {
            const extension = this;
            // Caelestia's own popups are not visible on the lock screen.
            this._injections.overrideMethod(Main.osdWindowManager, 'show', original =>
                function (...args) {
                    if (extension._lock?.shielded)
                        original.apply(this, args);
                });
        }
        // GNOME's notification helper exits when it loses this name, which frees
        // org.freedesktop.Notifications for Caelestia.
        if (this._settings.get_boolean('replace-notifications')) {
            this._notificationsOwner = Gio.DBus.session.own_name(NOTIFICATIONS_HELPER,
                Gio.BusNameOwnerFlags.REPLACE, null, null);
            this._notifications = new Notifications();
        }
        const program = `${this.path}/../../.gnome/root/usr/bin/cliphist`; // see `build`
        if (this._settings.get_boolean('keep-clipboard-history') && GLib.file_test(program, GLib.FileTest.EXISTS))
            this._clipboard = new ClipboardHistory(program);
        if (this._settings.get_boolean('follow-style'))
            this._style = new StyleSync(mode => this._run('shell', 'colours', 'setMode', mode));
        this._systemStyle = new SystemStyle(this.path, {
            dialogs: this._settings.get_boolean('style-dialogs'),
            accent: this._settings.get_boolean('follow-accent-colour'),
        });
    }

    _onDisconnected() {
        this._clipboard?.destroy();
        this._style?.destroy();
        this._systemStyle?.destroy();
        this._clipboard = this._style = this._systemStyle = null;
        this._setAnimations(true);
        for (const name of [...KEYBINDINGS, ...TOOLS, ...SPECIAL])
            Main.wm.removeKeybinding(name);
        if (this._printReplaced)
            Main.wm.setCustomKeybindingHandler(PRINT, PRINT_MODES, showScreenshotUI);
        this._printReplaced = false;
        this._tray?.destroy();
        this._tray = null;
        if (this._overlayKeyId)
            global.display.disconnect(this._overlayKeyId);
        this._overlayKeyId = 0;
        this._injections.clear();
        if (this._appGridHidden) {
            this._appGridHidden = false;
            this._restoreDash();
            Main.overview._overview.controls.dash._showAppsIcon.show();
            Main.wm.allowKeybinding('toggle-application-view',
                Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW);
        }
        this._notifications?.destroy();
        this._notifications = null;
        if (this._notificationsOwner) {
            Gio.DBus.session.unown_name(this._notificationsOwner);
            this._notificationsOwner = 0;
            Gio.DBus.session.call('org.freedesktop.DBus', '/org/freedesktop/DBus',
                'org.freedesktop.DBus', 'StartServiceByName',
                new GLib.Variant('(su)', [NOTIFICATIONS_HELPER, 0]),
                null, Gio.DBusCallFlags.NONE, -1, null, null);
        }
        if (this._toolSource)
            GLib.source_remove(this._toolSource);
        this._toolSource = 0;
        for (const capture of this._captures.values())
            this._dropCapture(capture);
        for (const {actor} of this._captured.values())
            actor.disconnectObject(this);
        this._captured.clear();
        this._layers.clear();
        this._syncBackgrounds();
        this._grab = [];
        this._previousFocus = null;
        this._setStruts([]);
        this._syncPanel();
        this._lock?.sync();
    }

    _syncPanel() {
        const active = this._layers.size > 0 && this._settings.get_boolean('hide-top-panel');
        // GNOME rebuilds its panel for the lock screen, so everything has to be in place.
        this._setPanelHidden(active && !this._lock?.shielded);
        if (this._lock?.shielded)
            Main.panel.visible = !this._lock.covered;
    }

    _setPanelHidden(hidden) {
        if (hidden === !!this._panelHidden)
            return;
        this._panelHidden = hidden;
        // Without its child panelBox has no height, which also drops its strut.
        Main.panel.visible = !hidden;
        if (hidden)
            this._floatStopButtons();
        else
            this._restoreStopButtons();
        this._queueState();
    }

    /** Moves GNOME's stop buttons out of the hidden panel, next to Caelestia's bar. */
    _floatStopButtons() {
        // The name gives the buttons their panel style.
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
        // Backwards, so that every index is still valid.
        for (const {button, parent, index} of this._floating.reverse()) {
            this._stopButtons.remove_child(button.container);
            parent.insert_child_at_index(button.container, index);
        }
        this._floating = [];
        this._stopButtons.destroy();
        this._stopButtons = null;
    }

    _shortcut(name) {
        // The focused monitor follows the pointer, which has no change notification.
        this._sendState();
        this._server.send({t: 'shortcut', name: `caelestia:${name}`, pressed: true});
        this._server.send({t: 'shortcut', name: `caelestia:${name}`, pressed: false});
    }

    // --- Requests from the bridge ---

    _onMessage(message) {
        switch (message.t) {
        case 'layers':
            this._layers = new Map(message.layers.map(l => [l.id, l]));
            for (const [window, id] of this._windows) {
                if (id)
                    this._applyLayer(window);
            }
            this._syncBackgrounds();
            this._setStruts(message.struts);
            this._syncPanel();
            this._lock.sync();
            this._updateFocus();
            break;
        case 'grab':
            this._grab = message.layers;
            this._updateFocus();
            break;
        case 'focusWs':
            global.workspace_manager.get_workspace_by_index(message.index)
                ?.activate(global.get_current_time());
            break;
        case 'moveWin': {
            const window = this._findWindow(message.id);
            const workspace = global.workspace_manager.get_workspace_by_index(message.index);
            if (!window || !workspace)
                break;
            this._special.takeBack(window, workspace);
            window.change_workspace(workspace);
            if (message.follow)
                workspace.activate_with_focus(window, global.get_current_time());
            break;
        }
        case 'toggleMax': {
            const window = this._findWindow(message.id);
            if (window?.is_maximized())
                window.unmaximize();
            else
                window?.maximize();
            break;
        }
        case 'togglePin': {
            const window = this._findWindow(message.id);
            if (window?.is_on_all_workspaces())
                window.unstick();
            else
                window?.stick();
            break;
        }
        case 'focus': {
            const window = this._findWindow(message.id);
            const name = window && this._special.nameOf(window);
            if (name)
                this._special.show(name);
            if (window)
                Main.activateWindow(window, global.display.get_current_time_roundtrip());
            break;
        }
        case 'minimize':
            this._findWindow(message.id)?.minimize();
            break;
        case 'setAside': {
            const window = this._findWindow(message.id);
            if (window)
                this._special.setAside(window, message.name);
            break;
        }
        case 'special':
            if (message.toggle)
                this._special.toggle(message.name);
            else
                this._special.show(message.name);
            break;
        case 'animations':
            this._setAnimations(message.on);
            break;
        case 'close':
            this._findWindow(message.id)?.delete(global.get_current_time());
            break;
        case 'lock':
            this._lock.lock();
            break;
        case 'unlock':
            this._lock.unlock();
            break;
        case 'capture':
            this._queueCapture(message);
            break;
        case 'captureScreen':
            this._captureScreen(message).catch(e => {
                console.warn(`caelestia-gnome: could not capture the screen: ${e.message}`);
                this._server?.send({t: 'captured', serial: message.serial});
            });
            break;
        case 'clipboard':
            this._copyFile(message.file, message.mime);
            break;
        case 'tool':
            // From the launcher, which has to close first.
            if (this._toolSource)
                GLib.source_remove(this._toolSource);
            this._toolSource = GLib.timeout_add(GLib.PRIORITY_DEFAULT, TOOL_DELAY_MS, () => {
                this._toolSource = 0;
                this._tool(message.name);
                return GLib.SOURCE_REMOVE;
            });
            break;
        case 'captureCancel': {
            const capture = this._captures.get(message.serial);
            if (capture)
                this._dropCapture(capture);
            break;
        }
        case 'panelOpen':
            this._panelItems.open(message.id);
            break;
        case 'layout':
            this._inputSources.inputSources[message.index]?.activate(true);
            break;
        }
    }

    _findWindow(id) {
        return global.display.list_all_windows()
            .find(w => w.get_id() === id && this._isReported(w));
    }

    // --- Layer surfaces ---

    _trackWindow(window) {
        if (this._windows.has(window))
            return;
        this._windows.set(window, 0);
        const identify = () => {
            const title = window.get_title();
            if (!title?.startsWith(TITLE_PREFIX))
                return;
            this._windows.set(window, parseInt(title.slice(TITLE_PREFIX.length)));
            this._applyLayer(window);
        };
        const changed = () => this._queueState();
        const moved = () => {
            if (this._windows.get(window)) {
                this._placeLayer(window);
                this._syncBackgrounds();
                this._lock?.sync();
            } else {
                changed();
            }
        };
        window.connectObject(
            'notify::title', () => {
                identify();
                changed();
            },
            'notify::wm-class', changed,
            'notify::minimized', changed,
            'notify::on-all-workspaces', changed,
            'workspace-changed', changed,
            'position-changed', moved,
            'size-changed', moved,
            'shown', () => {
                moved();
                // A layer may want the keyboard from the start, which took no effect until now.
                if (this._windows.get(window))
                    this._updateFocus();
            },
            'unmanaged', () => {
                window.disconnectObject(this);
                this._windows.delete(window);
                this._forgetCaptured(window.get_id());
                this._syncBackgrounds();
                this._lock?.sync();
                if (this._previousFocus === window)
                    this._previousFocus = null;
                changed();
            }, this);
        identify();
    }

    _applyLayer(window) {
        const layer = this._layers.get(this._windows.get(window));
        if (!layer)
            return;
        let type = Meta.WindowType.DOCK;
        if (layer.layer <= LAYER_BOTTOM)
            type = Meta.WindowType.DESKTOP;
        else if (layer.layer === LAYER_OVERLAY)
            type = Meta.WindowType.UTILITY; // Docks drop below fullscreen windows.
        if (window.get_window_type() !== type)
            window.set_type(type);
        if (layer.layer === LAYER_OVERLAY && !window.is_above())
            window.make_above();
        else if (layer.layer !== LAYER_OVERLAY && window.is_above())
            window.unmake_above();
        if (!window.is_skip_taskbar())
            window.hide_from_window_list();
        if (!window.is_on_all_workspaces())
            window.stick();
        this._placeLayer(window);
    }

    _placeLayer(window) {
        const layer = this._layers.get(this._windows.get(window));
        if (!layer)
            return;
        // Mutter rejects moves before the first buffer; size-changed retries then.
        const {x, y, width} = window.get_frame_rect();
        if (width && (x !== layer.x || y !== layer.y))
            // As if by the user: Mutter keeps others below the space reserved at the top.
            window.move_frame(true, layer.x, layer.y);
    }

    _setStruts(struts) {
        for (const actor of this._struts)
            Main.layoutManager.removeChrome(actor);
        this._struts.forEach(a => a.destroy());
        this._struts = [];
        for (const s of struts) {
            const m = Main.layoutManager.monitors[s.monitor];
            if (!m)
                continue;
            const add = (x, y, width, height) => {
                if (width <= 0 || height <= 0)
                    return;
                const actor = new St.Widget({x, y, width, height, reactive: false, opacity: 0});
                Main.layoutManager.addChrome(actor, {affectsStruts: true});
                this._struts.push(actor);
            };
            const [top, bottom, left, right] = [s.top, s.bottom, s.left, s.right].map(n => n - FRAME_OVERLAP);
            add(m.x, m.y, m.width, top);
            add(m.x, m.y + m.height - bottom, m.width, bottom);
            add(m.x, m.y, left, m.height);
            add(m.x + m.width - right, m.y, right, m.height);
        }
    }

    // --- Limits on the overview ---

    /** Super belongs to the launcher, and that also replaces the app grid. */
    _limitOverview() {
        // Other extensions reconnect GNOME's handler for Super when they are turned off, so
        // rather than blocking handlers, refuse what they ask for while the signal is emitted.
        const overlayKey = GObject.signal_lookup('overlay-key', Meta.Display.$gtype);
        const superPressed = this._settings.get_boolean('super-opens-launcher')
            ? () => GObject.signal_get_invocation_hint(global.display)?.signal_id === overlayKey
            : () => false;
        const hideGrid = this._settings.get_boolean('hide-app-grid');
        const {controls} = Main.overview._overview;
        this._injections.overrideMethod(Main.overview, 'show', original =>
            function (state, ...args) {
                if (!superPressed() && !(hideGrid && state === ControlsState.APP_GRID))
                    original.call(this, state, ...args);
            });
        this._injections.overrideMethod(controls, '_shiftState', original =>
            function (direction) {
                const toGrid = direction === Meta.MotionDirection.UP && Main.overview.visible;
                if (!superPressed() && !(hideGrid && toGrid))
                    original.call(this, direction);
            });
        if (!hideGrid)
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

    /**
     * The background of GNOME's dash is as high as the button that is hidden now, which no
     * longer follows the size of the icons. Without any icons it would be a narrow strip.
     */
    _sizeDash(dash) {
        const sizer = dash._background.get_first_child();
        const constraint = sizer?.get_constraints().find(c => c.coordinate === Clutter.BindCoordinate.HEIGHT);
        if (!constraint)
            return;
        sizer.remove_constraint(constraint);
        const size = () => {
            const {scale_factor: scale} = St.ThemeContext.get_for_stage(global.stage);
            sizer.height = (dash.iconSize + 2 * DASH_ICON_PADDING) * scale;
        };
        const show = () => (dash._background.visible = dash._box.get_n_children() > 0);
        const id = dash.connect('icon-size-changed', size);
        const ids = ['child-added', 'child-removed'].map(s => dash._box.connect(s, show));
        size();
        show();
        this._dashRestorer = () => {
            dash.disconnect(id);
            ids.forEach(i => dash._box.disconnect(i));
            dash._background.show();
            sizer.set_height(-1);
            sizer.add_constraint(constraint);
        };
    }

    _restoreDash() {
        this._dashRestorer?.();
        this._dashRestorer = null;
    }

    // --- Wallpaper in the overview ---

    /** The overview paints GNOME's wallpaper itself, so cover it with Caelestia's. */
    _followBackgrounds() {
        const extension = this;
        this._backgroundInjections = new InjectionManager();
        this._backgroundInjections.overrideMethod(Background.BackgroundManager.prototype,
            '_createBackgroundActor', original => function () {
                const actor = original.call(this);
                // Only the overview scales its backgrounds.
                if (!this._useContentSize)
                    extension._trackBackground(actor, this._monitorIndex);
                return actor;
            });
        // GNOME opens the overview at login before it loads extensions.
        const visit = parent => {
            const manager = parent._bgManager;
            if (manager?.backgroundActor && !manager._useContentSize)
                this._trackBackground(manager.backgroundActor, manager._monitorIndex);
            parent.get_children().forEach(visit);
        };
        visit(Main.layoutManager.overviewGroup);
    }

    _trackBackground(actor, monitorIndex) {
        const background = {actor, monitorIndex, clone: null, corners: null};
        this._backgrounds.add(background);
        actor.layout_manager = new Clutter.BinLayout();
        actor.connectObject('destroy', () => this._backgrounds.delete(background), this);
        actor.content.connectObject('notify::rounded-clip-radius',
            () => background.corners?.update(monitorIndex, actor.content.rounded_clip_radius),
            actor);
        this._syncBackgrounds();
    }

    _syncBackgrounds() {
        for (const background of this._backgrounds) {
            const {actor, monitorIndex} = background;
            const window = this._layerOn(monitorIndex, l => l.namespace === BACKGROUND_NAMESPACE);
            const source = window?.get_frame_rect().width
                ? window.get_compositor_private() : null;
            if (source === (background.clone?.source ?? null))
                continue;
            background.clone?.destroy();
            background.clone = background.corners = null;
            if (!source)
                continue;
            // Without a size of its own, so that it does not affect the overview's layout.
            background.clone = new Clutter.Clone({
                source, x_expand: true, y_expand: true,
                min_width: 0, natural_width: 0, min_height: 0, natural_height: 0,
            });
            background.corners = new RoundedCorners();
            background.corners.update(monitorIndex, actor.content.rounded_clip_radius);
            background.clone.add_effect(background.corners);
            actor.add_child(background.clone);
        }
    }

    // --- GNOME's wallpaper setting ---

    _followWallpaper() {
        this._wallpaperSettings = new Gio.Settings({schema_id: 'org.gnome.desktop.background'});
        this._interfaceSettings = new Gio.Settings({schema_id: 'org.gnome.desktop.interface'});
        const changed = () => {
            if (this._server?.connected)
                this._applyWallpaper();
        };
        this._wallpaperSettings.connectObject(
            'changed::picture-uri', changed, 'changed::picture-uri-dark', changed, this);
        this._interfaceSettings.connectObject('changed::color-scheme', changed, this);
        this._choice = Gio.File.new_for_path(GLib.build_filenamev(
            [GLib.get_user_state_dir(), 'caelestia', 'wallpaper', 'path.txt']));
        this._choiceMonitor = this._choice.monitor_file(Gio.FileMonitorFlags.WATCH_MOVES, null);
        this._choiceMonitor.connect('changed', () => this._adoptWallpaper());
    }

    /** Makes a wallpaper that was chosen in Caelestia GNOME's own one, too. */
    _adoptWallpaper() {
        if (!this._server?.connected || !this._settings.get_boolean('follow-wallpaper') || this._wallpaperProcess)
            return;
        let path;
        try {
            path = new TextDecoder().decode(this._choice.load_contents(null)[1]).trim();
        } catch {
            return; // none was chosen yet
        }
        // Not one that came from GNOME, as it is or as a copy.
        if (!path || path === this._sentWallpaper ||
            path.startsWith(GLib.build_filenamev([GLib.get_user_state_dir(), 'caelestia-gnome', ''])))
            return;
        const file = Gio.File.new_for_path(path);
        const modified = this._modified(file);
        const uri = file.get_uri();
        if (!modified || !Gio.content_type_guess(path, null)[0]?.startsWith('image/'))
            return; // GNOME cannot show videos
        this._sentWallpaper = path;
        const settings = new Gio.Settings({schema_id: 'org.gnome.desktop.background'});
        const keys = ['picture-uri', 'picture-uri-dark'];
        const dark = this._interfaceSettings.get_string('color-scheme') === 'prefer-dark';
        if (settings.get_string(keys[Number(dark)]) === uri)
            return;
        this._settings.set_string('last-wallpaper', `${uri} ${modified}`);
        settings.delay(); // both at once, so that no mixture is applied to Caelestia
        keys.forEach(key => settings.set_string(key, uri));
        settings.apply();
    }

    _modified(file) {
        try {
            return file.query_info('time::modified,time::modified-usec', Gio.FileQueryInfoFlags.NONE, null)
                .get_modification_date_time().to_utc().format('%s.%f');
        } catch {
            return null; // It is being replaced, or gone.
        }
    }

    /** Files and the image viewer overwrite one file, which leaves the settings as they are. */
    _watchWallpaper(path) {
        if (path === (this._wallpaperPath ?? null))
            return;
        this._wallpaperPath = path;
        this._wallpaperMonitor?.cancel();
        this._wallpaperMonitor = null;
        if (this._wallpaperSource)
            GLib.source_remove(this._wallpaperSource);
        this._wallpaperSource = 0;
        if (!path)
            return;
        try {
            this._wallpaperMonitor = Gio.File.new_for_path(path).monitor_file(Gio.FileMonitorFlags.NONE, null);
        } catch (e) {
            logError(e, 'caelestia-gnome: could not watch the wallpaper');
            return;
        }
        this._wallpaperMonitor.connect('changed', () => {
            // Wait until it is written completely.
            if (this._wallpaperSource)
                GLib.source_remove(this._wallpaperSource);
            this._wallpaperSource = GLib.timeout_add(GLib.PRIORITY_DEFAULT, WALLPAPER_DELAY_MS, () => {
                this._wallpaperSource = 0;
                if (this._server?.connected)
                    this._applyWallpaper();
                return GLib.SOURCE_REMOVE;
            });
        });
    }

    /** Applies each change once, so that a wallpaper or colours chosen in Caelestia stay. */
    _applyWallpaper() {
        if (!this._settings.get_boolean('follow-wallpaper') || this._wallpaperProcess)
            return;
        const dark = this._interfaceSettings.get_string('color-scheme') === 'prefer-dark';
        const uri = this._wallpaperSettings.get_string(dark ? 'picture-uri-dark' : 'picture-uri');
        const path = uri ? Gio.File.new_for_uri(uri).get_path() : null;
        this._watchWallpaper(path);
        const first = !this._settings.get_boolean('colours-set-up');
        const modified = path && this._modified(Gio.File.new_for_path(path));
        const wallpaper = `${uri} ${modified}`;
        if (!modified || (!first && wallpaper === this._settings.get_string('last-wallpaper')))
            return;
        this._settings.set_string('last-wallpaper', wallpaper);
        this._settings.set_boolean('colours-set-up', true);
        this._sentWallpaper = path;
        try {
            // `..` leads out of the symlink that `install` made, into the repository.
            this._wallpaperProcess = Gio.Subprocess.new(
                [`${this.path}/../scripts/caelestia-gnome`, 'wallpaper', ...first ? ['--dynamic'] : [], path],
                Gio.SubprocessFlags.STDOUT_SILENCE | Gio.SubprocessFlags.STDERR_SILENCE);
        } catch (e) {
            logError(e, 'caelestia-gnome: could not set the wallpaper');
            return;
        }
        this._wallpaperProcess.wait_check_async(null, (process, result) => {
            this._wallpaperProcess = null;
            try {
                process.wait_check_finish(result);
            } catch (e) {
                logError(e, 'caelestia-gnome: could not set the wallpaper');
            }
            if (this._server?.connected) { // it may have changed again
                this._applyWallpaper();
                this._adoptWallpaper();
            }
        });
    }

    // --- Window previews ---

    /** Captures now, or once the window has changed since its last capture. */
    _queueCapture(request) {
        const window = this._findWindow(request.id);
        const actor = window?.get_compositor_private();
        if (!actor) {
            this._server.send({t: 'captured', serial: request.serial});
            return;
        }
        let state = this._captured.get(request.id);
        if (!state) {
            state = {actor, dirty: true, time: 0};
            this._captured.set(request.id, state);
            actor.connectObject('damaged', () => {
                state.dirty = true;
                for (const capture of this._captures.values()) {
                    if (capture.state === state)
                        this._scheduleCapture(capture);
                }
            }, this);
        }
        const capture = {...request, window, state, source: 0};
        this._captures.set(request.serial, capture);
        if (request.now || state.dirty)
            this._scheduleCapture(capture);
    }

    _scheduleCapture(capture) {
        if (capture.source || capture.running)
            return;
        const elapsed = (GLib.get_monotonic_time() - capture.state.time) / 1000;
        capture.source = GLib.timeout_add(GLib.PRIORITY_DEFAULT,
            Math.max(0, PREVIEW_INTERVAL_MS - elapsed), () => {
                capture.source = 0;
                capture.running = true;
                this._capture(capture).catch(e => {
                    logError(e, 'caelestia-gnome: could not capture window');
                    if (this._captures.delete(capture.serial))
                        this._server?.send({t: 'captured', serial: capture.serial});
                });
                return GLib.SOURCE_REMOVE;
            });
    }

    _dropCapture(capture) {
        if (capture.source)
            GLib.source_remove(capture.source);
        capture.source = 0;
        this._captures.delete(capture.serial);
    }

    _forgetCaptured(id) {
        this._captured.get(id)?.actor.disconnectObject(this);
        this._captured.delete(id);
        for (const capture of this._captures.values()) {
            if (capture.id === id && !capture.running) {
                this._dropCapture(capture);
                this._server?.send({t: 'captured', serial: capture.serial});
            }
        }
    }

    async _capture({serial, window, state, w, h}) {
        state.dirty = false;
        state.time = GLib.get_monotonic_time();
        const texture = window.get_compositor_private()?.paint_to_content(null)?.get_texture();
        if (!texture)
            throw new Error('the window has no content');

        // Scale down on the GPU, and leave out the shadow around the frame.
        const frame = window.get_frame_rect();
        const buffer = window.get_buffer_rect();
        const pixbuf = await this._readPixels(texture, w, h, [
            (frame.x - buffer.x) / buffer.width,
            (frame.y - buffer.y) / buffer.height,
            (frame.x - buffer.x + frame.width) / buffer.width,
            (frame.y - buffer.y + frame.height) / buffer.height,
        ]);
        if (!this._captures.has(serial))
            return;
        await this._sendPixels(serial, pixbuf);
        this._captures?.delete(serial);
    }

    /** A picture of one monitor, without the pointer. */
    async _captureScreen({serial, monitor, w, h}) {
        const {x, y, w: width, h: height} =
            this._monitorState().find(m => m.name === monitor) ?? {};
        if (!width || Main.sessionMode.isLocked)
            throw new Error(width ? 'the session is locked' : `there is no monitor ${monitor}`);
        const [content] = await new Shell.Screenshot().screenshot_stage_to_content();
        const stage = global.stage;
        await this._sendPixels(serial, await this._readPixels(content.get_texture(), w, h, [
            x / stage.width, y / stage.height,
            (x + width) / stage.width, (y + height) / stage.height,
        ]));
    }

    /** Draws a part of the texture, in fractions of its size, as w by h pixels. */
    _readPixels(texture, w, h, part) {
        const context = global.stage.context.get_backend().get_cogl_context();
        const small = Cogl.Texture2D.new_with_size(context, w, h);
        const target = Cogl.Offscreen.new_with_texture(small);
        target.allocate();
        target.orthographic(0, 0, w, h, -1, 1);
        target.clear4f(Cogl.BufferBit.COLOR, 0, 0, 0, 0);
        const pipeline = Cogl.Pipeline.new(context);
        pipeline.set_layer_texture(0, texture);
        pipeline.set_layer_filters(0,
            Cogl.PipelineFilter.LINEAR_MIPMAP_LINEAR, Cogl.PipelineFilter.LINEAR);
        target.draw_textured_rectangle(pipeline, 0, 0, w, h, ...part);
        target.flush(); // Reading the texture does not wait for pending drawing.

        return Shell.Screenshot.composite_to_stream(small, 0, 0, w, h, 1,
            null, 0, 0, 1, Gio.MemoryOutputStream.new_resizable());
    }

    async _sendPixels(serial, pixbuf) {
        const file = Gio.File.new_for_path(GLib.build_filenamev(
            [GLib.get_user_runtime_dir(), `caelestia-gnome-preview-${serial}`]));
        await file.replace_contents_bytes_async(pixbuf.read_pixel_bytes(), null, false,
            Gio.FileCreateFlags.PRIVATE | Gio.FileCreateFlags.REPLACE_DESTINATION, null);
        // The bridge removes the file, even if the shell no longer wants the frame.
        this._server?.send({
            t: 'captured', serial, channels: pixbuf.n_channels, stride: pixbuf.rowstride,
        });
    }

    // --- Screenshots and colours ---

    _tool(name) {
        if (this._lock?.shielded)
            return;
        if (name === 'pick-colour') {
            this._pickColour().catch(e =>
                console.warn(`caelestia-gnome: no colour picked: ${e.message}`));
        } else if (TOOLS.includes(name)) {
            const commands = {
                'take-screenshot': ['screenshot'],
                'annotate': ['screenshot', '--annotate'],
                'toggle-recording': ['record', 'toggle'],
                'clipboard-history': ['shell', 'launcher', 'search', '>clip '],
                'emoji-picker': ['shell', 'launcher', 'search', '>emoji '],
            };
            this._sendState(); // for the monitor the pointer is on
            this._run(...commands[name]);
        }
    }

    _specialShortcut(name) {
        if (this._lock?.shielded)
            return;
        const window = global.display.focus_window;
        if (name === 'special-workspace')
            this._special.toggle();
        else if (window && this._isReported(window))
            this._special.toggleWindow(window);
    }

    /** Game mode turns GNOME's animations off. */
    _setAnimations(on) {
        if (on === !this._still)
            return;
        this._still = !on;
        if (on)
            St.Settings.get().uninhibit_animations();
        else
            St.Settings.get().inhibit_animations();
    }

    _run(...args) {
        this._server?.send({t: 'run', args});
    }

    /** For gnome/scripts/wl-copy, which waits for the file to go away. */
    _copyFile(number, mime) {
        const file = Gio.File.new_for_path(GLib.build_filenamev(
            [GLib.get_user_runtime_dir(), `caelestia-gnome-clipboard-${number}`]));
        file.load_bytes_async(null, (_file, result) => {
            try {
                const [bytes] = file.load_bytes_finish(result);
                const clipboard = St.Clipboard.get_default();
                if (mime.startsWith('text/plain')) {
                    clipboard.set_text(St.ClipboardType.CLIPBOARD,
                        new TextDecoder().decode(bytes.toArray()));
                } else {
                    clipboard.set_content(St.ClipboardType.CLIPBOARD, mime, bytes);
                }
                file.delete(null);
            } catch (e) {
                console.warn(`caelestia-gnome: could not copy: ${e.message}`);
            }
        });
    }

    /** Copies the colour of the pixel that is clicked. */
    async _pickColour() {
        if (this._picking)
            return;
        this._picking = true;
        try {
            const colour = await new PickPixel(new Shell.Screenshot()).pickAsync();
            if (!colour)
                return; // Escape
            const hex = `#${[colour.red, colour.green, colour.blue]
                .map(n => n.toString(16).padStart(2, '0')).join('')}`;
            St.Clipboard.get_default().set_text(St.ClipboardType.CLIPBOARD, hex);
            this._run('shell', 'toaster', 'success', 'Colour copied', hex, 'colorize');
        } finally {
            this._picking = false;
        }
    }

    // --- Keyboard focus ---

    _layerWindow(id) {
        for (const [window, layerId] of this._windows) {
            if (layerId === id)
                return window;
        }
        return null;
    }

    _layerOn(monitor, matches) {
        const layer = [...this._layers.values()].find(l => l.monitor === monitor && matches(l));
        return layer ? this._layerWindow(layer.id) : null;
    }

    _updateFocus() {
        if (this._lock?.shielded)
            return;
        const focused = global.display.focus_window;
        const focusedLayer = this._windows.get(focused) ?? 0;
        const wanted = this._grab.concat([...this._layers.values()]
            .filter(l => l.keyboard === KEYBOARD_EXCLUSIVE).map(l => l.id));
        const time = global.get_current_time();
        if (wanted.length) {
            if (wanted.includes(focusedLayer))
                return;
            if (focused && !focusedLayer)
                this._previousFocus = focused;
            this._layerWindow(wanted[0])?.focus(time);
        } else if (focusedLayer && this._layers.get(focusedLayer)?.layer > LAYER_BOTTOM) {
            const previous = this._previousFocus;
            this._previousFocus = null;
            if (previous?.showing_on_its_workspace() && !previous.minimized)
                previous.focus(time);
            else
                global.display.focus_default_window(time);
        }
    }

    _clearGrab() {
        if (!this._grab.length)
            return;
        this._grab = [];
        this._previousFocus = null;
        this._server.send({t: 'grabCleared'});
    }

    // --- State reporting ---

    _connectState() {
        const changed = () => this._queueState();
        global.display.connectObject(
            'window-created', (_display, window) => {
                this._trackWindow(window);
                changed();
            },
            'notify::focus-window', () => {
                const window = global.display.focus_window;
                if (window && !this._grab.includes(this._windows.get(window)))
                    this._clearGrab();
                changed();
            },
            'in-fullscreen-changed', changed,
            'window-entered-monitor', changed, this);
        global.workspace_manager.connectObject(
            'active-workspace-changed', changed,
            'notify::n-workspaces', changed,
            'workspaces-reordered', changed, this);
        Main.layoutManager.connectObject('monitors-changed', changed, this);
        Main.overview.connectObject('showing', () => this._clearGrab(), this);
        this._keymap = global.stage.context.get_backend().get_default_seat().get_keymap();
        this._keymap.connectObject('state-changed', changed, this);
        this._inputSources = getInputSourceManager();
        this._inputSources.connectObject(
            'current-source-changed', changed,
            'sources-changed', changed, this);
    }

    _queueState() {
        if (this._stateSource || !this._server?.connected)
            return;
        this._stateSource = GLib.timeout_add(GLib.PRIORITY_DEFAULT, STATE_INTERVAL_MS, () => {
            this._stateSource = 0;
            this._sendState();
            return GLib.SOURCE_REMOVE;
        });
    }

    _sendState() {
        if (!this._server?.connected)
            return;
        const state = {
            monitors: this._monitorState(),
            workspaces: global.workspace_manager.n_workspaces,
            active: global.workspace_manager.get_active_workspace_index(),
            windows: this._windowState(),
            keyboard: this._keyboardState(),
            panel: this._panelHidden ? this._panelItems.list() : [],
            special: this._special.shown,
        };
        const text = JSON.stringify(state);
        if (text === this._lastState)
            return;
        this._lastState = text;
        const [x, y] = global.get_pointer();
        this._server.send({t: 'state', ...state, cursor: [Math.round(x), Math.round(y)]});
    }

    _monitorState() {
        const manager = global.backend.get_monitor_manager();
        const current = global.display.get_current_monitor();
        const connectors = new Map();
        for (const monitor of manager.get_monitors()) {
            const index = manager.get_monitor_for_connector(monitor.get_connector());
            if (index >= 0 && !connectors.has(index))
                connectors.set(index, monitor);
        }
        return Main.layoutManager.monitors.map(m => {
            const monitor = connectors.get(m.index);
            return {
                id: m.index,
                name: monitor?.get_connector() ?? `unknown-${m.index}`,
                description: monitor?.get_display_name?.() ?? '',
                x: m.x, y: m.y, w: m.width, h: m.height,
                scale: m.geometryScale > 1
                    ? m.geometryScale : global.display.get_monitor_scale(m.index),
                refresh: 60,
                focused: m.index === current,
            };
        });
    }

    _isReported(window) {
        return !this._windows.get(window) && !window.is_skip_taskbar() &&
            !window.is_override_redirect();
    }

    _windowState() {
        const focus = global.display.focus_window;
        return global.display.list_all_windows()
            .filter(w => this._isReported(w))
            .sort((a, b) => b.get_user_time() - a.get_user_time())
            .map((w, order) => {
                const rect = w.get_frame_rect();
                const workspace = w.get_workspace();
                return {
                    id: w.get_id(),
                    class: w.get_wm_class() ?? w.get_gtk_application_id() ?? '',
                    title: w.get_title() ?? '',
                    ws: w.is_on_all_workspaces() || !workspace ? -1 : workspace.index(),
                    monitor: w.get_monitor(),
                    x: rect.x, y: rect.y, w: rect.width, h: rect.height,
                    pid: w.get_pid(),
                    fullscreen: w.is_fullscreen(),
                    maximized: w.is_maximized(),
                    pinned: w.is_on_all_workspaces(),
                    hidden: w.minimized,
                    special: this._special.nameOf(w),
                    focused: w === focus,
                    xwayland: w.get_client_type() === Meta.WindowClientType.X11,
                    order,
                };
            })
            // A stable order keeps unrelated focus changes from looking like new state.
            .sort((a, b) => a.id - b.id);
    }

    _keyboardState() {
        const sources = Object.values(this._inputSources.inputSources);
        const current = this._inputSources.currentSource;
        const ids = sources.map(s => s.xkbId ?? s.id);
        return {
            layouts: ids.map(id => id.split('+')[0]).join(','),
            variants: ids.map(id => id.split('+')[1] ?? '').join(','),
            index: current?.index ?? 0,
            keymap: current?.displayName ?? '',
            caps: this._keymap.get_caps_lock_state(),
            num: this._keymap.get_num_lock_state(),
        };
    }
}
