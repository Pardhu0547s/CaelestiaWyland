// Draws Caelestia's lock screen card behind GDM's login dialog.
//
// GDM's own dialog keeps asking for the password and checking it. It is only moved and recoloured,
// so whatever goes wrong here leaves a login screen that works. The wallpaper stays the login
// screen's own, unless the user has chosen to see the desktop's.

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GnomeDesktop from 'gi://GnomeDesktop';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const COLOURS = {
    surface: '0a0f0f', surfaceContainer: '131919', surfaceContainerHigh: '1c2323',
    onSurface: 'e0e6e5', onSurfaceVariant: 'a2acab', primary: '9bd0cc', onPrimary: '10413e',
    secondary: 'b0ccc9', tertiary: 'afc9e7', error: 'fa746f', primaryContainer: '1b4e4b',
};
const CARD_HEIGHT = 0.7;
const DESIGN_HEIGHT = 630;
const ASPECT = 16 / 9;
const PROMPT_OFFSET = 100;
const PROMPT_GAP = 12;

export default class CaelestiaLoginExtension extends Extension {
    enable() {
        if (!Main.sessionMode.isGreeter)
            return;
        this._group = Main.screenShield?._lockDialogGroup;
        if (!this._group)
            return;
        this._interface = new Gio.Settings({schema_id: 'org.gnome.desktop.interface'});
        this._loginScreen = new Gio.Settings({schema_id: 'org.gnome.login-screen'});
        this._clock = new GnomeDesktop.WallClock();
        this._clock.connectObject('notify::clock', () => this._updateClock(), this);
        this._loginScreen.connectObject('changed', () => this._rebuild(), this);
        this._group.connectObject('child-added', (_group, child) => this._adjustDialog(child), this);
        Main.layoutManager.connectObject('monitors-changed', () => this._rebuild(), this);
        this._rebuild();
    }

    disable() {
        this._clock?.disconnectObject(this);
        this._loginScreen?.disconnectObject(this);
        this._group?.disconnectObject(this);
        Main.layoutManager.disconnectObject(this);
        this._clear();
        for (const child of this._group?.get_children() ?? [])
            this._adjustDialog(child, false);
        this._group = this._clock = this._interface = this._loginScreen = null;
    }

    _rebuild() {
        try {
            this._clear();
            this._build();
        } catch (e) {
            logError(e, 'caelestia-login: showing the plain login screen');
            this._clear();
        }
        for (const child of this._group.get_children())
            this._adjustDialog(child);
    }

    _clear() {
        this._backdrop?.destroy();
        this._backdrop = this._hour = this._minute = this._period = this._date = this._calendar = null;
        this._group?.remove_style_class_name('caelestia-login');
        if (this._sheet) {
            St.ThemeContext.get_for_stage(global.stage).get_theme().unload_stylesheet(this._sheet);
            this._sheet.delete_async(GLib.PRIORITY_DEFAULT, null, null);
        }
        this._sheet = null;
    }

    /** `login-screen` takes them from the login screen's own wallpaper. */
    _readColours() {
        let found = {};
        try {
            const [, bytes] = GLib.file_get_contents(GLib.getenv('CAELESTIA_LOGIN_SCHEME') ?? `${this.path}/scheme.json`);
            found = JSON.parse(new TextDecoder().decode(bytes)).colours ?? {};
        } catch (e) {
            console.warn(`caelestia-login: using the default colours: ${e.message}`);
        }
        return Object.fromEntries(Object.entries(COLOURS).map(([name, value]) =>
            [name, `#${/^[0-9a-f]{6}$/i.test(found[name]) ? found[name] : value}`]));
    }

    _build() {
        const monitor = Main.layoutManager.primaryMonitor;
        if (!monitor)
            return;
        const height = Math.round(Math.min(monitor.height * CARD_HEIGHT, monitor.width * 0.8 / ASPECT));
        const {scaleFactor} = St.ThemeContext.get_for_stage(global.stage);
        this._unit = height / DESIGN_HEIGHT / scaleFactor;
        const colours = this._readColours();
        this._loadStyle(colours);

        this._backdrop = new St.Widget();
        this._group.insert_child_at_index(this._backdrop, 0);
        this._group.add_style_class_name('caelestia-login');
        this._addWallpaper();

        const card = new St.BoxLayout({style_class: 'caelestia-card'});
        card.set_size(Math.round(height * ASPECT), height);
        card.set_position(monitor.x + Math.round((monitor.width - card.width) / 2),
            monitor.y + Math.round((monitor.height - height) / 2));
        this._backdrop.add_child(card);
        card.add_child(this._makeColumn([this._makeFetch(colours)]));
        card.add_child(this._makeCentre());
        const message = this._loginScreen.get_boolean('banner-message-enable')
            ? this._loginScreen.get_string('banner-message-text') : '';
        card.add_child(this._makeColumn(
            [this._makeCalendar(), ...message ? [this._makeMessage(message)] : []]));
        this._updateClock();
    }

    _addWallpaper() {
        const file = Gio.File.new_for_path(GLib.getenv('CAELESTIA_LOGIN_WALLPAPER') ?? `${this.path}/wallpaper`);
        if (!file.query_exists(null) || !file.query_info('standard::size', Gio.FileQueryInfoFlags.NONE, null).get_size())
            return;
        for (const {x, y, width, height} of Main.layoutManager.monitors) {
            this._backdrop.add_child(new St.Widget({
                x, y, width, height, style_class: 'caelestia-wallpaper',
                style: `background-image: url("${file.get_uri()}");`,
            }));
        }
    }

    _loadStyle(colours) {
        const [, bytes] = GLib.file_get_contents(`${this.path}/style.css`);
        const css = new TextDecoder().decode(bytes)
            .replace(/@(\d+)px@/g, (_, n) => `${Math.round(n * this._unit)}px`)
            .replace(/@(\w+)\/(\d+)@/g, (_, name, percent) => {
                const rgb = colours[name].match(/\w\w/g).map(c => parseInt(c, 16));
                return `rgba(${rgb.join(', ')}, ${percent / 100})`;
            })
            .replace(/@(\w+)@/g, (_, name) => colours[name]);
        const [file, stream] = Gio.File.new_tmp('caelestia-login-XXXXXX.css');
        stream.close(null);
        file.replace_contents(css, null, false, Gio.FileCreateFlags.NONE, null);
        St.ThemeContext.get_for_stage(global.stage).get_theme().load_stylesheet(file);
        this._sheet = file;
    }

    _makeColumn(panels) {
        const column = new St.BoxLayout({
            style_class: 'caelestia-column', orientation: Clutter.Orientation.VERTICAL,
        });
        panels.forEach(panel => column.add_child(panel));
        return column;
    }

    _makePanel(title, ...children) {
        const panel = new St.BoxLayout({
            style_class: 'caelestia-panel', orientation: Clutter.Orientation.VERTICAL, y_expand: true,
        });
        panel.add_child(new St.Label({style_class: 'caelestia-title', text: title}));
        children.forEach(child => panel.add_child(child));
        return panel;
    }

    _makeFetch(colours) {
        const lines = [
            ['OS', GLib.get_os_info('PRETTY_NAME')?.replace(/ \(.*/, '')],
            ['WM', 'GNOME'],
            ['HOST', GLib.get_host_name()],
        ].filter(([, value]) => value);
        const dots = new St.BoxLayout({style_class: 'caelestia-dots'});
        for (const name of ['primary', 'secondary', 'tertiary', 'primaryContainer', 'error'])
            dots.add_child(new St.Widget({style_class: 'caelestia-dot', style: `background-color: ${colours[name]};`}));
        const text = lines.map(([name, value]) => `${name.padEnd(4)}: ${value}`);
        return this._makePanel('caelestiafetch.sh',
            ...text.map(line => new St.Label({style_class: 'caelestia-fetch', text: line})), dots);
    }

    _makeMessage(text) {
        const label = new St.Label({style_class: 'caelestia-message', text});
        label.clutter_text.set({line_wrap: true, ellipsize: 0});
        return this._makePanel('Message', label);
    }

    _makeCalendar() {
        const layout = new Clutter.GridLayout();
        this._calendar = new St.Widget({
            style_class: 'caelestia-calendar', layout_manager: layout, x_align: Clutter.ActorAlign.CENTER,
        });
        const panel = this._makePanel('', this._calendar);
        this._month = panel.get_first_child();
        this._shownDay = null;
        return panel;
    }

    _makeCentre() {
        const centre = new St.BoxLayout({
            style_class: 'caelestia-centre', orientation: Clutter.Orientation.VERTICAL, x_expand: true,
        });
        const {CENTER} = Clutter.ActorAlign;
        const clock = new St.BoxLayout({style_class: 'caelestia-clock', x_align: CENTER});
        this._hour = new St.Label({style_class: 'caelestia-hour', y_align: CENTER});
        this._minute = new St.Label({style_class: 'caelestia-minute', x_align: CENTER});
        this._period = new St.Label({style_class: 'caelestia-period', x_align: CENTER});
        const right = new St.BoxLayout({orientation: Clutter.Orientation.VERTICAL, y_align: CENTER});
        right.add_child(this._minute);
        right.add_child(this._period);
        clock.add_child(this._hour);
        clock.add_child(right);
        this._date = new St.Label({style_class: 'caelestia-date', x_align: CENTER});
        centre.add_child(clock);
        centre.add_child(this._date);
        return centre;
    }

    _updateClock() {
        if (!this._hour)
            return;
        const now = GLib.DateTime.new_now_local();
        const twelve = this._interface.get_string('clock-format') === '12h';
        this._hour.text = now.format(twelve ? '%I' : '%H');
        this._minute.text = now.format('%M');
        this._period.text = now.format('%p');
        this._period.visible = twelve;
        this._date.text = now.format('%A • %-d %b').toUpperCase();
        if (this._shownDay !== now.get_day_of_year())
            this._fillCalendar(now);
    }

    _fillCalendar(now) {
        this._shownDay = now.get_day_of_year();
        this._month.text = now.format('%B %Y');
        this._calendar.destroy_all_children();
        const start = Shell.util_get_week_start(); // 0 is Sunday
        const first = now.add_days(1 - now.get_day_of_month());
        const offset = (first.get_day_of_week() % 7 - start + 7) % 7;
        const add = (text, column, row, style) => this._calendar.layout_manager.attach(
            new St.Label({text, style_class: `caelestia-day ${style}`}), column, row, 1, 1);
        for (let i = 0; i < 7; i++)
            add(first.add_days(i - offset).format('%a').slice(0, 2), i, 0, 'caelestia-weekday');
        const days = first.add_months(1).add_days(-1).get_day_of_month();
        for (let day = 1; day <= days; day++) {
            const cell = day - 1 + offset;
            add(`${day}`, cell % 7, 1 + Math.floor(cell / 7), day === now.get_day_of_month() ? 'caelestia-today' : '');
        }
    }

    /** Some distributions' themes place the prompt higher, where it would cover the date. */
    _clearDate(dialog, offset) {
        const prompt = dialog._authPrompt;
        if (!this._date?.mapped || !prompt.mapped)
            return;
        const {scaleFactor} = St.ThemeContext.get_for_stage(global.stage);
        const bottom = this._date.get_transformed_position()[1] + this._date.height + PROMPT_GAP * this._unit * scaleFactor;
        const top = prompt._userWell.get_transformed_position()[1] - prompt.translation_y;
        prompt.translation_y = Math.round(Math.max(offset, bottom - top));
    }

    /** Makes room for the clock above GDM's prompt. */
    _adjustDialog(dialog, active = !!this._backdrop) {
        if (!dialog._authPrompt || !dialog._userSelectionBox)
            return;
        const {scaleFactor} = St.ThemeContext.get_for_stage(global.stage);
        const offset = active ? Math.round(PROMPT_OFFSET * this._unit * scaleFactor) : 0;
        dialog._authPrompt.translation_y = offset;
        dialog._userSelectionBox.translation_y = offset;
        const well = dialog._authPrompt._userWell;
        well?.disconnectObject(this);
        if (active)
            well?.connectObject('notify::allocation', () => this._clearDate(dialog, offset), this);
        // The card shows the message. The dialog changes the opacity and visibility itself.
        const scale = active ? 0 : 1;
        dialog._bannerView?.set_scale(scale, scale);
    }
}
