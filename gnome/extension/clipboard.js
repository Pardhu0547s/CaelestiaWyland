// Keeps the clipboard history for the launcher. GNOME does not let other programs watch the
// clipboard, so this fills cliphist, which has the history in ~/.cache/cliphist. Only you can
// read that.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';

const DELAY_MS = 200;
const ITEMS = 200;
const MAX_BYTES = 5 * 1024 * 1024;
// In order of preference
const TYPES = ['text/plain;charset=utf-8', 'UTF8_STRING', 'text/plain', 'image/png'];
// Password managers mark what they copy with this type.
const SECRET = 'x-kde-passwordManagerHint';

export class ClipboardHistory {
    /** The program is cliphist. */
    constructor(program) {
        this._program = program;
        this._source = 0;
        this._cancellable = new Gio.Cancellable();
        this._selection = global.display.get_selection();
        this._selection.connectObject('owner-changed', (_selection, type, owner) => {
            if (type === Meta.SelectionType.SELECTION_CLIPBOARD && owner)
                this._queue();
        }, this);
    }

    destroy() {
        if (this._source)
            GLib.source_remove(this._source);
        this._source = 0;
        this._cancellable.cancel();
        this._selection.disconnectObject(this);
    }

    _queue() {
        if (this._source)
            GLib.source_remove(this._source);
        this._source = GLib.timeout_add(GLib.PRIORITY_DEFAULT, DELAY_MS, () => {
            this._source = 0;
            this._store().catch(e => {
                if (!e.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED))
                    console.warn(`caelestia-gnome: clipboard not kept: ${e.message}`);
            });
            return GLib.SOURCE_REMOVE;
        });
    }

    async _store() {
        const type = Meta.SelectionType.SELECTION_CLIPBOARD;
        const offered = this._selection.get_mimetypes(type);
        const mime = TYPES.find(t => offered.includes(t));
        if (!mime || offered.includes(SECRET))
            return;
        const output = Gio.MemoryOutputStream.new_resizable();
        await new Promise((resolve, reject) => {
            // One byte more shows that there was more than that.
            this._selection.transfer_async(type, mime, MAX_BYTES + 1, output, this._cancellable, (selection, result) => {
                try {
                    resolve(selection.transfer_finish(result));
                } catch (e) {
                    reject(e);
                }
            });
        });
        output.close(null);
        const bytes = output.steal_as_bytes();
        if (this._cancellable.is_cancelled() || !bytes.get_size() || bytes.get_size() > MAX_BYTES)
            return;
        const process = Gio.Subprocess.new(['sh', '-c', 'umask 077; exec "$0" "$@"', this._program, '-max-items', `${ITEMS}`, 'store'],
            Gio.SubprocessFlags.STDIN_PIPE);
        await new Promise((resolve, reject) => {
            process.communicate_async(bytes, null, (_process, result) => {
                try {
                    resolve(process.communicate_finish(result));
                } catch (e) {
                    reject(e);
                }
            });
        });
    }
}
