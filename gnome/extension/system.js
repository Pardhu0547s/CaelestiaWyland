// Gives the parts of GNOME that Caelestia does not replace its colours: dialogs such as those
// for logging out and for passwords, the window switcher, and the accent colour of apps.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';

const DELAY_MS = 300;
// The hues of GNOME's accent colours, in degrees
const ACCENTS = {red: 356, orange: 21, yellow: 41, green: 130, teal: 189, blue: 213, purple: 288, pink: 330};
const GREY = 0.12; // Less colourful than this is slate

export function closestAccent(hex) {
    const [r, g, b] = hex.match(/../g).map(c => parseInt(c, 16) / 255);
    const max = Math.max(r, g, b), range = max - Math.min(r, g, b);
    if (range < GREY)
        return 'slate';
    const hue = 60 * (max === r ? (g - b) / range : max === g ? 2 + (b - r) / range : 4 + (r - g) / range);
    const distance = name => Math.abs((hue - ACCENTS[name] + 540) % 360 - 180);
    return Object.keys(ACCENTS).reduce((a, b) => distance(b) < distance(a) ? b : a);
}

export class SystemStyle {
    constructor(path, {dialogs, accent}) {
        this._template = dialogs ? `${path}/system.css` : null;
        this._syncAccent = accent;
        this._sheet = Gio.File.new_for_path(
            GLib.build_filenamev([GLib.get_user_runtime_dir(), 'caelestia-gnome-system.css']));
        this._style = this._accent = null;
        this._timer = 0;
        const scheme = GLib.build_filenamev([GLib.get_user_state_dir(), 'caelestia', 'scheme.json']);
        GLib.mkdir_with_parents(GLib.path_get_dirname(scheme), 0o700);
        this._scheme = Gio.File.new_for_path(scheme);
        this._monitor = this._scheme.monitor_file(Gio.FileMonitorFlags.WATCH_MOVES, null);
        this._monitor.connect('changed', () => {
            if (!this._timer)
                this._timer = GLib.timeout_add_once(GLib.PRIORITY_DEFAULT, DELAY_MS, () => {
                    this._timer = 0;
                    this._update();
                });
        });
        this._update();
    }

    destroy() {
        if (this._timer)
            GLib.source_remove(this._timer);
        this._monitor.cancel();
        this._unload();
    }

    _update() {
        let colours;
        try {
            const read = path => new TextDecoder().decode(GLib.file_get_contents(path)[1]);
            ({colours} = JSON.parse(read(this._scheme.get_path())));
            if (this._template)
                this._load(read(this._template).replace(/@(\w+)@/g, (_, name) => `#${this._colour(colours, name)}`));
            // Only changes count, so that logging in keeps an accent chosen in GNOME
            const accent = closestAccent(this._colour(colours, 'primary'));
            if (this._syncAccent && this._accent && accent !== this._accent)
                new Gio.Settings({schema_id: 'org.gnome.desktop.interface'}).set_string('accent-color', accent);
            this._accent = accent;
        } catch (e) {
            // Not there yet, or being written. Another change follows then.
            console.log(`Caelestia: colours not read: ${e.message}`);
        }
    }

    _colour(colours, name) {
        if (!/^[0-9a-f]{6}$/i.test(colours[name]))
            throw new Error(`no colour ${name}`);
        return colours[name];
    }

    _load(style) {
        if (style === this._style)
            return;
        this._unload();
        GLib.file_set_contents(this._sheet.get_path(), style);
        this._theme().load_stylesheet(this._sheet);
        this._style = style;
    }

    _unload() {
        if (this._style === null)
            return;
        this._style = null;
        this._theme().unload_stylesheet(this._sheet);
        GLib.unlink(this._sheet.get_path());
    }

    _theme() {
        return St.ThemeContext.get_for_stage(global.stage).get_theme();
    }
}
