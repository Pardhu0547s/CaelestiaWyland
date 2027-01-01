"""Helpers for the end-to-end tests, which run in an isolated headless GNOME session (see test-session)."""
import json, os, pathlib, shutil, signal, subprocess, sys, tempfile, time

here = pathlib.Path(__file__).resolve().parent
repo = here.parent.parent
dir = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="cg-"))
failures = 0
W, H = [round(int(n) / float(os.environ.get("SCALE", 1)))
        for n in os.environ.get("SIZE", "1600x900").split()[0].split("x")]

def js(code):
    r = subprocess.run([here / "test-eval", dir, code], capture_output=True, text=True)
    ok, _, val = r.stdout.strip()[1:-1].partition(", ")
    if ok != "true":
        raise RuntimeError(f"eval failed: {r.stdout}{r.stderr}")
    val = val[1:-1].replace("\\\\", "\\").replace('\\"', '"') if val[:1] in "'\"" else val
    try:
        val = json.loads(val)
        return json.loads(val) if isinstance(val, str) else val
    except ValueError:
        return val

def env():
    home = dir / "home"
    return {"PATH": f"{home}/.local/bin:" + os.environ["PATH"], "HOME": str(home), "USER": os.environ["USER"],
            "XDG_RUNTIME_DIR": str(dir / "run"), "WAYLAND_DISPLAY": "wayland-test", "GSETTINGS_BACKEND": "keyfile",
            "DBUS_SESSION_BUS_ADDRESS": (dir / "bus").read_text().strip(), "LANG": "C.UTF-8",
            "HYPRLAND_INSTANCE_SIGNATURE": "caelestia-gnome"}

def out(*cmd):
    return subprocess.run(cmd, capture_output=True, text=True, env=env(), timeout=15).stdout.strip()

def ipc(*args):
    return out("qs", "-c", "caelestia", "ipc", "call", *args)

def check(name, probe, want=True, timeout=6):
    global failures
    end = time.time() + timeout
    while True:
        try:
            got = probe()
        except Exception as e:
            got = repr(e)
        if got == want:
            print(f"PASS  {name}")
            return True
        if time.time() > end:
            failures += 1
            print(f"FAIL  {name}: got {got!r}, want {want!r}")
            if watchers_left() < 3:
                print("      no file watchers are left, which alone can cause this: run fewer tests at once")
            return False
        time.sleep(0.15)

SEAT = "const C=imports.gi.Clutter; const S=global.stage.context.get_backend().get_default_seat();"
def key(*vals):
    js(SEAT + "globalThis._k ??= S.create_virtual_device(C.InputDeviceType.KEYBOARD_DEVICE);"
       + "".join(f"_k.notify_keyval(imports.gi.GLib.get_monotonic_time(),{v},1);" for v in vals)
       + "".join(f"_k.notify_keyval(imports.gi.GLib.get_monotonic_time(),{v},0);" for v in reversed(vals)) + "1")
def move(x, y):
    js(SEAT + "globalThis._p ??= S.create_virtual_device(C.InputDeviceType.POINTER_DEVICE);"
       f"_p.notify_absolute_motion(imports.gi.GLib.get_monotonic_time(),{x},{y});1")
def click(x, y):
    move(x, y); time.sleep(0.25)
    for s in (1, 0):
        js(f"_p.notify_button(imports.gi.GLib.get_monotonic_time(),1,{s});1"); time.sleep(0.05)

def plug_mouse():
    """A new virtual mouse is stuck to the edge of the screen for its first moves."""
    for i in range(20):
        move(50 + i, 50 + i); time.sleep(0.2)
        if js("global.get_pointer()[1]") > 40:
            break

def open_window():
    (dir / "window.js").write_text(WINDOW)
    return subprocess.Popen(["gjs", "-m", dir / "window.js"], env=env(),
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

SUPER, ESC = 0xffeb, 0xff1b
FOCUS = "global.display.focus_window?.get_title() ?? null"
WINDOW = """import Gtk from 'gi://Gtk?version=4.0'; import GLib from 'gi://GLib';
Gtk.init(); const w=new Gtk.Window({title:'Test, window',default_width:500,default_height:400});
const css=new Gtk.CssProvider(); css.load_from_string('.r{background:#f00;}.b{background:#00f;}');
Gtk.StyleContext.add_provider_for_display(w.get_display(),css,900);
const box=new Gtk.Box({orientation:1,homogeneous:true}); for (const c of ['r','b']) box.append(new Gtk.Box({css_classes:[c]}));
w.set_child(box); w.connect('close-request',()=>loop.quit()); const loop=new GLib.MainLoop(null,false); w.present(); loop.run();"""
WIN = "global.display.list_all_windows().find(w=>w.get_title()==='Test, window')"

LAYERS = """JSON.stringify(global.display.list_all_windows().filter(w=>w.get_title()?.startsWith('caelestia-layer:'))
    .map(w=>{const r=w.get_frame_rect();return [w.get_title(),w.get_window_type(),w.is_skip_taskbar(),r.x,r.y,r.width,r.height]}).sort())"""

EXT = "Main.extensionManager.lookup('caelestia-gnome@local').stateObj"
def colours(png, x1, x2):
    """The pure colours in a strip of the first monitor, from top to bottom."""
    import gi
    gi.require_version("GdkPixbuf", "2.0")
    from gi.repository import GdkPixbuf
    p = GdkPixbuf.Pixbuf.new_from_file(str(png))
    data, k = memoryview(p.get_pixels()), float(os.environ.get("SCALE", 1))
    found = []
    for y in range(p.get_height()):
        for x in range(int(x1 * k), int(x2 * k), 8):
            r, g, b = data[y * p.get_rowstride() + x * p.get_n_channels():][:3]
            c = "red" if r > 220 and g < 40 and b < 40 else "blue" if b > 220 and r < 40 and g < 40 else None
            if c and c not in found:
                found.append(c)
    return found

def watchers_left():
    """Each session needs about 35 of the 128 file watchers a user may have. Without them, settings
    and wallpapers changed from outside go unnoticed."""
    used = 0
    for fd in pathlib.Path("/proc").glob("[0-9]*/fd/*"):
        try:
            used += os.readlink(fd) == "anon_inode:inotify"
        except OSError:
            pass
    return int(pathlib.Path("/proc/sys/fs/inotify/max_user_instances").read_text()) - used

def start():
    if watchers_left() < 35:
        sys.exit("too few file watchers left: run fewer tests at once, or close some apps")
    dir.mkdir(parents=True, exist_ok=True)
    return subprocess.Popen([here / "session", dir], start_new_session=True,
                            stdout=(dir / "session.log").open("w"), stderr=subprocess.STDOUT)

def log_lines():
    log = dir / "gnome-shell.log"
    return log.read_text().splitlines() if log.exists() else []

def finish(session):
    global tested
    tested = len(log_lines()) # ending the session in the middle of things logs errors, too
    if session.poll() is None:
        os.killpg(session.pid, signal.SIGTERM)
        time.sleep(1.5) # for GNOME Shell to end the extension properly
    try:
        os.killpg(session.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    session.wait()
    # Copies of the shell and wallpapers fill up /tmp
    if not os.environ.get("KEEP"):
        shutil.rmtree(dir / "home", ignore_errors=True)

def ready(session):
    """Waits for the shell to put its windows on every monitor."""
    def up():
        if session.poll() is not None:
            sys.exit(f"the test session ended, see {dir}/session.log")
        return js(f"{EXT}._active === true && {EXT}._windows.size >= 4")
    if not check("shell maps its layers", up, timeout=25):
        finish(session)
        sys.exit(1)
    js("Main.overview.hide();1"); time.sleep(1)

def report(expected=None):
    """Fails on errors in the log too, except for those that contain the expected text."""
    errors = [l for l in log_lines()[:tested]
              if ("JS ERROR" in l or "Caelestia:" in l) and not (expected and expected in l)]
    for line in errors:
        print("LOG  ", line)
    print(f"{failures} failed; logs and screenshots in {dir}")
    sys.exit(bool(failures or errors))
