// The buttons that other extensions add to GNOME's panel. Caelestia shows them in its bar
// while the panel is hidden, and their menus open next to it.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const MENU_CLASS = 'caelestia-menu';
const CHANGES = ['notify::visible', 'child-added', 'child-removed'];

export class PanelItems {
    /** The path is that of the extension's own files. */
    constructor(path, changed) {
        this._path = path;
        this._changed = changed;
        this._sheet = Gio.File.new_for_path(
            GLib.build_filenamev([GLib.get_user_runtime_dir(), 'caelestia-gnome-menu.css']));
        this._style = null;
        this._watched = new Set();
        this._iconTheme = new St.IconTheme();
        this._anchor = null;
    }

    destroy() {
        this._unwatch();
        this._closed?.();
        this._anchor?.destroy();
        this._anchor = null;
        this._unloadStyle();
    }

    /** Describes the visible buttons, and reports the next change of any. */
    list() {
        this._unwatch();
        const items = [];
        for (const box of [Main.panel._leftBox, Main.panel._centerBox, Main.panel._rightBox])
            this._watch(box);
        for (const [id, button] of this._buttons()) {
            const found = {icon: '', text: '', opacity: 1};
            this._watch(button.container);
            this._describe(button, found);
            if (button.visible && button.container.visible && (found.icon || found.text))
                items.push({id, title: button.accessible_name || id, ...found});
        }
        return items;
    }

    /** Opens the menu of a button where the pointer is, which is on its icon in the bar. */
    open(id) {
        const {menu} = this._buttons().find(([role]) => role === id)?.[1] ?? {};
        const pointer = menu?._boxPointer;
        if (!pointer || menu.isOpen || menu.isEmpty())
            return;
        const [x, y] = global.get_pointer();
        const area = Main.layoutManager.getWorkAreaForMonitor(global.display.get_current_monitor());
        // A menu needs a visible actor to point to, and the button is in the hidden panel.
        this._anchor ??= new St.Widget({opacity: 0, width: 1, height: 1});
        if (!this._anchor.get_parent())
            Main.uiGroup.add_child(this._anchor);
        this._anchor.set_position(Math.max(area.x, x), y);

        this._closed?.();
        const side = pointer._userArrowSide;
        pointer.updateArrowSide(St.Side.LEFT);
        if (this._loadStyle())
            menu.actor.add_style_class_name(MENU_CLASS);
        const tracker = {};
        this._closed = () => {
            this._closed = null;
            menu.disconnectObject(tracker);
            pointer.updateArrowSide(side);
            menu.actor.remove_style_class_name(MENU_CLASS);
        };
        menu.connectObject(
            'menu-closed', () => this._closed?.(),
            'destroy', () => (this._closed = null), tracker);
        menu.open();
        pointer.setPosition(this._anchor, 0.5);
    }

    /** Colours come from Caelestia's current scheme. Without one, menus keep GNOME's. */
    _loadStyle() {
        let style;
        try {
            const read = path => new TextDecoder().decode(GLib.file_get_contents(path)[1]);
            const {colours} = JSON.parse(read(GLib.build_filenamev(
                [GLib.get_user_state_dir(), 'caelestia', 'scheme.json'])));
            style = read(`${this._path}/menu.css`).replace(/@(\w+)@/g, (_, name) => {
                if (!/^[0-9a-f]{6}$/i.test(colours[name]))
                    throw new Error(`no colour ${name}`);
                return `#${colours[name]}`;
            });
            if (style === this._style)
                return true;
            this._unloadStyle();
            GLib.file_set_contents(this._sheet.get_path(), style);
            this._theme().load_stylesheet(this._sheet);
            this._style = style;
            return true;
        } catch (e) {
            console.warn(`caelestia-gnome: menus keep GNOME's colours: ${e.message}`);
            return false;
        }
    }

    _unloadStyle() {
        if (this._style === null)
            return;
        this._style = null;
        this._theme().unload_stylesheet(this._sheet);
        GLib.unlink(this._sheet.get_path());
    }

    _theme() {
        return St.ThemeContext.get_for_stage(global.stage).get_theme();
    }

    /** All but GNOME's own, which Caelestia replaces, and those that are in its tray already. */
    _buttons() {
        const {left = [], center = [], right = []} = Main.sessionMode.panel ?? {};
        const own = new Set([...left, ...center, ...right]);
        const roles = new Map(Object.entries(Main.panel.statusArea)
            .filter(([role, button]) => button?.container && !own.has(role) && !role.startsWith('appindicator-'))
            .map(([role, button]) => [button.container, [role, button]]));
        return [Main.panel._leftBox, Main.panel._centerBox, Main.panel._rightBox]
            .flatMap(box => box.get_children())
            .map(container => roles.get(container))
            .filter(entry => entry);
    }

    /** Finds the first icon and the first text. */
    _describe(actor, found) {
        this._watch(actor);
        if (!actor.visible)
            return;
        if (actor instanceof St.Icon) {
            this._watch(actor, 'notify::gicon', 'notify::icon-name', 'notify::opacity');
            if (!found.icon && (found.icon = this._iconSource(actor)))
                found.opacity = Math.round(actor.opacity / 2.55) / 100;
        } else if (actor instanceof St.Label) {
            this._watch(actor, 'notify::text');
            found.text ||= actor.text.trim();
        } else {
            actor.get_children().forEach(child => this._describe(child, found));
        }
    }

    /** A path, or a name if the icon is in GNOME Shell itself. */
    _iconSource(icon) {
        const gicon = icon.gicon ?? (icon.icon_name ? new Gio.ThemedIcon({name: icon.icon_name}) : null);
        if (gicon instanceof Gio.FileIcon)
            return gicon.file.get_path() ?? '';
        if (!(gicon instanceof Gio.ThemedIcon))
            return '';
        return this._iconTheme.lookup_by_gicon(gicon, 24, St.IconLookupFlags.FORCE_SVG)?.get_filename() ??
            gicon.names[0];
    }

    _watch(actor, ...signals) {
        this._watched.add(actor);
        for (const signal of signals.length ? signals : CHANGES)
            actor.connectObject(signal, this._changed, this);
        if (!signals.length)
            actor.connectObject('destroy', () => this._watched.delete(actor), this);
    }

    _unwatch() {
        for (const actor of this._watched)
            actor.disconnectObject(this);
        this._watched.clear();
    }
}
