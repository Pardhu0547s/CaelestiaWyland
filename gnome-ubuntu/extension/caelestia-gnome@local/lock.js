// Shows Caelestia's lock screen above GNOME's unlock dialog.
//
// GNOME locks and stays locked by itself. This only covers its dialog with the shell's lock
// surfaces and passes on input. Whenever a surface is missing, the dialog is usable again.

import Clutter from 'gi://Clutter';
import Cogl from 'gi://Cogl';
import GLib from 'gi://GLib';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {getKeyboardManager} from 'resource:///org/gnome/shell/misc/keyboardManager.js';

const EVDEV_BUTTONS = new Map([[1, 0x110], [2, 0x112], [3, 0x111]]);
const BTN_LEFT = 0x110;
const SCROLL_STEP = 10;
const REAL_MODIFIERS = 0xff;
// Unlocking destroys the surfaces slightly before the request to unlock arrives.
const SURFACE_GRACE_MS = 500;

export class LockScreen {
    /**
     * @param {object} params
     * @param {Function} params.send - sends a message to the bridge
     * @param {Function} params.surface - the lock window for a monitor index, if any
     * @param {Function} params.surfaceId - the bridge's id for a window
     * @param {Function} params.wallpaper - the wallpaper window for a monitor index, if any
     * @param {Function} params.changed - called when `locked` or `covered` changed
     */
    constructor(params) {
        Object.assign(this, params);
        this._wasLocked = this.locked;
        this._wasShielded = this.shielded;
        Main.sessionMode.connectObject('updated', () => this._onShield(), this);
        Main.screenShield?.connectObject(
            'locked-changed', () => this._onShield(),
            'active-changed', () => this._onShield(), this);
        Main.layoutManager.connectObject('monitors-changed', () => {
            this._destroyCover();
            this.sync();
        }, this);
    }

    destroy() {
        Main.sessionMode.disconnectObject(this);
        Main.screenShield?.disconnectObject(this);
        Main.layoutManager.disconnectObject(this);
        this._destroyCover();
    }

    /** Whether GNOME's shield is up. It can be up without asking for a password. */
    get shielded() {
        return Main.sessionMode.isLocked;
    }

    get locked() {
        return this.shielded && !!Main.screenShield?.locked;
    }

    /** Whether Caelestia hides GNOME's unlock dialog. */
    get covered() {
        return !!this._cover;
    }

    report() {
        this.send({t: this.locked ? 'locked' : 'unlocked'});
    }

    lock() {
        if (!this.locked)
            Main.screenShield?.lock(true);
        if (!this.locked)
            this.send({t: 'unlocked', refused: true});
    }

    unlock() {
        // GNOME 51's shield stays off-screen on the next lock after an animated unlock.
        if (this.locked)
            Main.screenShield?.deactivate(false);
    }

    _onShield() {
        if (this.locked !== this._wasLocked) {
            this._wasLocked = this.locked;
            this._dismissed = false;
            this.report();
        }
        this.sync();
        if (this.shielded !== this._wasShielded) {
            this._wasShielded = this.shielded;
            this.changed();
        }
    }

    sync() {
        const parent = Main.screenShield?._lockDialogGroup;
        const windows = Main.layoutManager.monitors.map(m => {
            const window = this.surface(m.index);
            return window?.get_frame_rect().width ? window : null;
        });
        if (this.locked) {
            if (parent && !this._dismissed && windows.length && windows.every(w => w))
                this._show(parent, windows);
            else if (this._cover && !this._graceId)
                this._graceId = GLib.timeout_add_once(GLib.PRIORITY_DEFAULT, SURFACE_GRACE_MS, () => {
                    this._graceId = 0;
                    if (this.locked)
                        this._destroyCover();
                });
        } else if (!Main.screenShield?.actor.visible) {
            // While the shield slides away, the cover goes with it.
            this._destroyCover();
        }
    }

    _show(parent, windows) {
        if (this._graceId)
            GLib.source_remove(this._graceId);
        this._graceId = 0;
        if (this._cover && windows.every((w, i) => w === this._windows[i]))
            return;
        this._destroyCover(false);
        this._windows = windows;
        const cover = new St.Widget({reactive: true, can_focus: true});
        cover.add_constraint(new Clutter.BindConstraint({
            source: Main.uiGroup, coordinate: Clutter.BindCoordinate.SIZE,
        }));
        this._cover = cover;
        Main.layoutManager.monitors.forEach((m, i) => {
            const {x, y, width, height} = m;
            const black = new Cogl.Color({red: 0, green: 0, blue: 0, alpha: 255});
            cover.add_child(new Clutter.Actor({x, y, width, height, background_color: black}));
            for (const window of [this.wallpaper(m.index), windows[i]]) {
                const source = window?.get_compositor_private();
                if (source)
                    cover.add_child(new Clutter.Clone({source, x, y, width, height}));
            }
        });
        cover.connect('event', (_actor, event) => this._onEvent(event));
        cover.connect('destroy', () => {
            global.stage.disconnectObject(cover);
        });
        parent.add_child(cover);
        // The dialog below asks for the focus at various times.
        global.stage.connectObject('notify::key-focus', () => this._takeFocus(), cover);
        this._takeFocus();
        const primary = Math.max(0, Main.layoutManager.primaryIndex);
        this._input({kind: 'focus', id: this.surfaceId(windows[primary])});
        this.changed();
    }

    _takeFocus() {
        const focus = global.stage.key_focus;
        const group = this._cover?.get_parent();
        if (group && focus !== this._cover && this.locked &&
            (!focus || focus === Main.uiGroup || group.contains(focus)))
            this._cover.grab_key_focus();
    }

    _destroyCover(notify = true) {
        if (this._graceId)
            GLib.source_remove(this._graceId);
        this._graceId = 0;
        if (!this._cover)
            return;
        const cover = this._cover;
        this._cover = this._windows = this._touch = null;
        cover.destroy();
        if (this.locked)
            Main.screenShield?._dialog?.grab_key_focus();
        if (notify)
            this.changed();
    }

    _input(input) {
        this.send({t: 'input', ...input});
    }

    _onEvent(event) {
        const time = event.get_time();
        switch (event.type()) {
        case Clutter.EventType.KEY_PRESS:
        case Clutter.EventType.KEY_RELEASE:
            return this._onKey(event, time);
        case Clutter.EventType.MOTION:
            this._motion(event, time);
            return Clutter.EVENT_PROPAGATE; // GNOME shows the pointer on motion.
        case Clutter.EventType.BUTTON_PRESS:
        case Clutter.EventType.BUTTON_RELEASE: {
            const code = EVDEV_BUTTONS.get(event.get_button());
            this._motion(event, time);
            if (code)
                this._button(code, event.type() === Clutter.EventType.BUTTON_PRESS, time);
            return Clutter.EVENT_STOP;
        }
        case Clutter.EventType.SCROLL: {
            let [dx, dy] = [0, 0];
            switch (event.get_scroll_direction()) {
            case Clutter.ScrollDirection.UP: dy = -1; break;
            case Clutter.ScrollDirection.DOWN: dy = 1; break;
            case Clutter.ScrollDirection.LEFT: dx = -1; break;
            case Clutter.ScrollDirection.RIGHT: dx = 1; break;
            default: [dx, dy] = event.get_scroll_delta();
            }
            this._input({kind: 'scroll', dx: dx * SCROLL_STEP, dy: dy * SCROLL_STEP, time});
            return Clutter.EVENT_STOP;
        }
        // The first finger acts as the pointer.
        case Clutter.EventType.TOUCH_BEGIN:
            this._touch ??= event.get_event_sequence();
            // fallthrough
        case Clutter.EventType.TOUCH_UPDATE:
        case Clutter.EventType.TOUCH_END:
            if (event.get_event_sequence() !== this._touch)
                return Clutter.EVENT_STOP;
            this._motion(event, time);
            if (event.type() !== Clutter.EventType.TOUCH_UPDATE)
                this._button(BTN_LEFT, event.type() === Clutter.EventType.TOUCH_BEGIN, time);
            if (event.type() === Clutter.EventType.TOUCH_END)
                this._touch = null;
            return Clutter.EVENT_STOP;
        case Clutter.EventType.TOUCH_CANCEL:
            this._touch = null;
            return Clutter.EVENT_STOP;
        }
        return Clutter.EVENT_PROPAGATE;
    }

    _onKey(event, time) {
        const pressed = event.type() === Clutter.EventType.KEY_PRESS;
        const wanted = Clutter.ModifierType.CONTROL_MASK | Clutter.ModifierType.MOD1_MASK;
        if (pressed && event.get_key_symbol() === Clutter.KEY_Escape &&
            (event.get_state() & wanted) === wanted) {
            // The way out if Caelestia hangs or does not accept the password.
            this._dismissed = true;
            this._destroyCover();
            return Clutter.EVENT_STOP;
        }
        const [, down, latched, locked] = event.get_key_state().length === 4
            ? event.get_key_state() : [null, ...event.get_key_state()];
        this._input({
            kind: 'key', code: event.get_event_code() || event.get_key_code() - 8, pressed, time,
            repeated: (event.get_flags() & Clutter.EventFlags.REPEATED) !== 0,
            mods: [down & REAL_MODIFIERS, latched & REAL_MODIFIERS, locked & REAL_MODIFIERS,
                getKeyboardManager()._current?.groupIndex ?? 0],
        });
        return Clutter.EVENT_STOP;
    }

    _motion(event, time) {
        const [x, y] = event.get_coords();
        const index = Main.layoutManager.monitors.findIndex(m =>
            x >= m.x && y >= m.y && x < m.x + m.width && y < m.y + m.height);
        if (index < 0 || !this._windows)
            return;
        const m = Main.layoutManager.monitors[index];
        this._input({
            kind: 'motion', id: this.surfaceId(this._windows[index]), x: x - m.x, y: y - m.y, time,
        });
    }

    _button(code, pressed, time) {
        this._input({kind: 'button', code, pressed, time});
    }
}
