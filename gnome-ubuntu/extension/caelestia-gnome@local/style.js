// Keeps GNOME's light or dark style and Caelestia's the same. Whichever changed last wins.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

// A wallpaper that changes along with GNOME's style makes Caelestia choose its own once more
const SETTLE_MS = 5000;

export class StyleSync {
    /** @param {Function} setMode - makes Caelestia 'light' or 'dark', returns a Gio.Subprocess */
    constructor(setMode) {
        this._setMode = setMode;
        this._interface = new Gio.Settings({schema_id: 'org.gnome.desktop.interface'});
        this._interface.connectObject('changed::color-scheme', () => this._onGnome(), this);
        const scheme = GLib.build_filenamev([GLib.get_user_state_dir(), 'caelestia', 'scheme.json']);
        GLib.mkdir_with_parents(GLib.path_get_dirname(scheme), 0o700);
        this._scheme = Gio.File.new_for_path(scheme);
        this._monitor = this._scheme.monitor_file(Gio.FileMonitorFlags.WATCH_MOVES, null);
        this._monitor.connect('changed', () => this._onCaelestia());
        // Only changes count, so that logging in never changes the style
        this._mode = this._read();
        this._wanted = null;
        this._until = 0;
    }

    destroy() {
        this._interface.disconnectObject(this);
        this._monitor.cancel();
        this._interface = this._monitor = null;
    }

    _read() {
        try {
            const {mode} = JSON.parse(new TextDecoder().decode(GLib.file_get_contents(this._scheme.get_path())[1]));
            return ['light', 'dark'].includes(mode) ? mode : null;
        } catch {
            return null; // Not there, or being written
        }
    }

    get _gnome() {
        return this._interface.get_string('color-scheme') === 'prefer-dark' ? 'dark' : 'light';
    }

    _onGnome() {
        if (!this._proc && this._gnome === this._mode)
            return;
        this._wanted = this._gnome;
        this._until = GLib.get_monotonic_time() + SETTLE_MS * 1000;
        this._ask();
    }

    _ask() {
        if (this._proc)
            return;
        this._asked = this._wanted;
        this._proc = this._setMode(this._wanted);
        this._proc?.wait_async(null, () => {
            this._proc = null;
            if (this._interface)
                this._onCaelestia();
        });
    }

    _onCaelestia() {
        const mode = this._read();
        if (!mode || this._proc)
            return;
        if (this._wanted && GLib.get_monotonic_time() < this._until) {
            // A fixed colour scheme may exist in one of the two only. Then the style stays apart.
            const again = mode !== this._wanted && (mode !== this._mode || this._asked !== this._wanted);
            this._mode = mode;
            if (again)
                this._ask();
            return;
        }
        this._wanted = null;
        if (mode === this._mode)
            return;
        this._mode = mode;
        if (mode !== this._gnome)
            this._setGnome(mode);
    }

    _setGnome(mode) {
        this._interface.set_string('color-scheme', mode === 'dark' ? 'prefer-dark' : 'default');
        // Ubuntu's switch changes the theme of older apps along with it
        for (const key of ['gtk-theme', 'icon-theme']) {
            const theme = this._interface.get_string(key);
            const plain = theme.replace(/-dark$/, '');
            if (/^Yaru(-|$)/.test(theme) && (key === 'gtk-theme' || theme !== plain))
                this._interface.set_string(key, mode === 'dark' ? `${plain}-dark` : plain);
        }
    }
}
