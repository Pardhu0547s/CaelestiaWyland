// Keeps GNOME's light or dark style and Caelestia's the same. Whichever changed last wins.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

// A wallpaper that changes along with GNOME's style makes Caelestia choose its own once more.
const SETTLE_US = 5_000_000;

export class StyleSync {
    /** `setMode` asks Caelestia to become 'light' or 'dark'. */
    constructor(setMode) {
        this._setMode = setMode;
        this._interface = new Gio.Settings({schema_id: 'org.gnome.desktop.interface'});
        this._interface.connectObject('changed::color-scheme', () => this._onGnome(), this);
        this._scheme = Gio.File.new_for_path(
            GLib.build_filenamev([GLib.get_user_state_dir(), 'caelestia', 'scheme.json']));
        this._monitor = this._scheme.monitor_file(Gio.FileMonitorFlags.WATCH_MOVES, null);
        this._monitor.connect('changed', () => this._onCaelestia());
        // Only changes count, so that logging in never changes the style.
        this._mode = this._read();
        this._wanted = null;
        this._until = 0;
    }

    destroy() {
        this._interface.disconnectObject(this);
        this._monitor.cancel();
    }

    _read() {
        try {
            const {mode} = JSON.parse(new TextDecoder().decode(this._scheme.load_contents(null)[1]));
            return ['light', 'dark'].includes(mode) ? mode : null;
        } catch {
            return null; // Not there, or being written.
        }
    }

    get _gnome() {
        return this._interface.get_string('color-scheme') === 'prefer-dark' ? 'dark' : 'light';
    }

    /** Whether Caelestia was asked a moment ago, and may still change its mode for that. */
    get _settling() {
        return this._wanted !== null && GLib.get_monotonic_time() < this._until;
    }

    _onGnome() {
        const mode = this._gnome;
        if (mode === (this._settling ? this._wanted : this._mode))
            return;
        this._wanted = mode;
        this._until = GLib.get_monotonic_time() + SETTLE_US;
        this._setMode(mode);
    }

    _onCaelestia() {
        const mode = this._read();
        if (!mode || mode === this._mode)
            return;
        this._mode = mode;
        if (this._settling) {
            if (mode !== this._wanted)
                this._setMode(this._wanted);
            return;
        }
        this._wanted = null;
        if (mode !== this._gnome)
            this._interface.set_string('color-scheme', mode === 'dark' ? 'prefer-dark' : 'default');
    }
}
