// AirBridge's helper inside GNOME Shell. GNOME tells no app which window is in front or when a drag starts, so this
// tells AirBridge (over the session bus, only to its own name) the app in front, for per-app screen time, and when a
// drag begins and ends, for the drop dock. It sends nothing anywhere else and stops when AirBridge isn't running.
import GLib from 'gi://GLib';
import Gio from 'gi://Gio';
import Shell from 'gi://Shell';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const BUS = 'dev.airbridge.ScreenTime';

export default class AirBridgeExtension extends Extension {
    enable() {
        this._tracker = Shell.WindowTracker.get_default();
        this._focus = this._tracker.connect('notify::focus-app', () => this._front());
        this._begin = Main.xdndHandler.connect('drag-begin', () => this._call('Drag', '(b)', true));
        this._end = Main.xdndHandler.connect('drag-end', () => this._call('Drag', '(b)', false));
        // Again now and then, for an AirBridge that started after the last change.
        this._timer = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 15, () => {
            this._front();
            return GLib.SOURCE_CONTINUE;
        });
        this._front();
    }

    disable() {
        if (this._focus) this._tracker.disconnect(this._focus);
        if (this._begin) Main.xdndHandler.disconnect(this._begin);
        if (this._end) Main.xdndHandler.disconnect(this._end);
        if (this._timer) GLib.source_remove(this._timer);
        this._focus = this._begin = this._end = this._timer = null;
        this._tracker = null;
    }

    _front() {
        const app = this._tracker?.focus_app;
        let id = app ? (app.get_id() || '') : '';
        if (id.endsWith('.desktop')) id = id.slice(0, -8);
        this._call('Front', '(s)', id);
    }

    _call(method, sig, arg) {
        Gio.DBus.session.call(BUS, '/', BUS, method, new GLib.Variant(sig, [arg]), null,
            Gio.DBusCallFlags.NO_AUTO_START, 1000, null, null);
    }
}
