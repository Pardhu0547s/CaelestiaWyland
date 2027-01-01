// Special workspaces, which Hyprland shows on top of the current one. GNOME has none, so the
// windows on them are minimized until theirs is shown.

import Gio from 'gi://Gio';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const DEFAULT = 'special';

// Window -> {name, above}. Kept while the extension is off, as GNOME turns it off and on for
// its own reasons.
const setAside = new Map();

export class SpecialWorkspaces {
    /** Calls `changed` after every change. */
    constructor(changed) {
        this._changed = changed;
        this._shown = null; // {name, monitor}
        for (const window of setAside.keys())
            this._watch(window);
        global.workspace_manager.connectObject('active-workspace-changed', () => this.hide(), this);
    }

    destroy() {
        this.hide();
        global.workspace_manager.disconnectObject(this);
        for (const window of setAside.keys())
            window.disconnectObject(this);
    }

    get shown() {
        return this._shown ?? {name: '', monitor: 0};
    }

    nameOf(window) {
        return setAside.get(window)?.name ?? '';
    }

    _windows(name) {
        return [...setAside.keys()].filter(w => setAside.get(w).name === name);
    }

    _watch(window) {
        window.connectObject(
            'notify::minimized', () => this._onMinimized(window),
            'unmanaged', () => this._forget(window), this);
    }

    _forget(window) {
        window.disconnectObject(this);
        setAside.delete(window);
        if (this._shown && !this._windows(this._shown.name).length)
            this._shown = null;
        this._changed();
    }

    toggleWindow(window, name = DEFAULT) {
        if (setAside.has(window))
            this.takeBack(window);
        else
            this.setAside(window, name);
    }

    setAside(window, name = DEFAULT) {
        const known = setAside.get(window);
        setAside.set(window, {name, above: known?.above ?? window.is_above()});
        if (!known)
            this._watch(window);
        if (this._shown?.name === name)
            this._raise(window);
        else
            this._lower(window);
        this._changed();
    }

    /** Back to the current workspace, or a given one. */
    takeBack(window, workspace = global.workspace_manager.get_active_workspace()) {
        const {above} = setAside.get(window) ?? {};
        if (above === undefined)
            return;
        this._forget(window);
        if (!above)
            window.unmake_above();
        window.change_workspace(workspace);
        window.unminimize();
    }

    _raise(window) {
        window.change_workspace(global.workspace_manager.get_active_workspace());
        if (window.get_monitor() !== this._shown.monitor)
            window.move_to_monitor(this._shown.monitor);
        window.unminimize();
        window.make_above();
    }

    _lower(window) {
        if (!setAside.get(window).above)
            window.unmake_above();
        window.minimize();
    }

    toggle(name = DEFAULT) {
        if (this._shown?.name === name)
            this.hide();
        else
            this.show(name);
    }

    show(name = DEFAULT) {
        if (this._shown?.name === name)
            return;
        const windows = this._windows(name);
        if (!windows.length) {
            Main.osdWindowManager.showAll(Gio.ThemedIcon.new('window-minimize-symbolic'),
                'No windows are set aside. Super+Shift+Z sets one aside.');
            return;
        }
        this.hide();
        Main.overview.hide();
        this._shown = {name, monitor: global.display.get_current_monitor()};
        windows.forEach(w => this._raise(w));
        windows.at(-1).activate(global.display.get_current_time_roundtrip());
        this._changed();
    }

    hide() {
        if (!this._shown)
            return;
        const windows = this._windows(this._shown.name);
        this._shown = null; // First, as minimizing the last one would do the same.
        windows.forEach(w => this._lower(w));
        this._changed();
    }

    /** Windows can also be minimized and brought back in GNOME's own ways. */
    _onMinimized(window) {
        const {name} = setAside.get(window) ?? {};
        if (name === undefined)
            return;
        const shown = this._shown?.name === name;
        if (!window.minimized && !shown)
            this.show(name);
        else if (window.minimized && shown && this._windows(name).every(w => w.minimized))
            this._shown = null;
        this._changed();
    }
}
