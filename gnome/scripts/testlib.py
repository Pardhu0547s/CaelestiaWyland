"""Helpers for the end-to-end tests, which run in an isolated headless GNOME session (see test-session)."""
import json, os, pathlib, signal, subprocess, sys, tempfile, time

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
    e = dict(os.environ, XDG_RUNTIME_DIR=str(dir / "run"), WAYLAND_DISPLAY="wayland-test",
             DBUS_SESSION_BUS_ADDRESS=(dir / "bus").read_text().strip(), GSETTINGS_BACKEND="keyfile",
             HOME=str(dir / "home"), XDG_CONFIG_HOME=str(dir / "config"), XDG_DATA_HOME=str(dir / "data"),
             XDG_CACHE_HOME=str(dir / "cache"), XDG_STATE_HOME=str(dir / "state"),
             CAELESTIA_GNOME_SHELL=str(dir / "shell"))
    for name in ("DISPLAY", "WAYLAND_SOCKET"):
        e.pop(name, None)
    sig = next((dir / "run/hypr").glob("caelestia-gnome-*"), None)
    if sig:
        e["HYPRLAND_INSTANCE_SIGNATURE"] = sig.name
    return e

def out(*cmd):
    return subprocess.run(cmd, capture_output=True, text=True, env=env(), timeout=15).stdout.strip()

def hypr(*args):
    return out(repo / ".gnome/bin/hyprctl", *args)

def ipc(*args):
    return out(here / "caelestia-gnome", "ipc", "call", *args)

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

SUPER, ESC = 0xffeb, 0xff1b
FOCUS = "global.display.focus_window?.get_title() ?? null"
WINDOW = """import Gtk from 'gi://Gtk?version=4.0'; import GLib from 'gi://GLib';
Gtk.init(); const w=new Gtk.Window({title:'Test, window',default_width:500,default_height:400});
const css=new Gtk.CssProvider(); css.load_from_string('.r{background:#f00;}.b{background:#00f;}');
Gtk.StyleContext.add_provider_for_display(w.get_display(),css,900);
const box=new Gtk.Box({orientation:1,homogeneous:true}); for (const c of ['r','b']) box.append(new Gtk.Box({css_classes:[c]}));
w.set_child(box); w.connect('close-request',()=>loop.quit()); const loop=new GLib.MainLoop(null,false); w.present(); loop.run();"""
WIN = "global.display.list_all_windows().find(w=>w.get_title()==='Test, window')"

LAYERS = """JSON.stringify(global.display.list_all_windows().filter(w=>w.get_title()?.startsWith('caelestia-gnome-layer'))
    .map(w=>{const r=w.get_frame_rect();return [w.get_title(),w.get_window_type(),w.is_skip_taskbar(),r.x,r.y,r.width,r.height]}).sort())"""

EXT = "Main.extensionManager.lookup('caelestia-gnome@caelestia-dots.github.io').stateObj"
# The wallpaper must cover GNOME's exactly, without changing the overview's layout.
CLONES = f"""JSON.stringify((()=>{{const b=[...{EXT}._backgrounds]; const a=Main.layoutManager.getWorkAreaForMonitor(0);
    const s=b.map(({{actor}})=>actor.get_parent().get_parent()).filter(x=>x.width>100)[0];
    return [b.length>0 && b.every(({{actor,clone}})=>clone?.source.meta_window.get_title().startsWith('caelestia-gnome-layer')
        && Math.abs(clone.width-actor.width)<1 && Math.abs(clone.height-actor.height)<1),
        Math.abs(s.width/s.height-a.width/a.height)<0.02]}})())"""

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

def start():
    return subprocess.Popen([here / "test-session", dir], start_new_session=True,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

def finish(session):
    os.killpg(session.pid, signal.SIGTERM)
    session.wait()
    # GNOME Shell may outlive that a little, and the next session needs its socket.
    import fcntl
    with open(dir / "run/wayland-test.lock", "w") as lock:
        for _ in range(100):
            try:
                return fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                time.sleep(0.1)

def ready():
    """Waits for the shell to put its windows on the monitors, and for the mouse to move freely."""
    check("shell maps its layers", lambda: js("global.display.list_all_windows()"
          ".filter(w=>w.get_title()?.startsWith('caelestia-gnome-layer')).length>=6"), timeout=25)
    js("Main.overview.hide();1"); key(0xffe1)
    for i in range(20):
        move(50 + i, 50 + i); time.sleep(0.2)
        if js("global.get_pointer()[1]") > 40:
            break
    time.sleep(1)

def configure(**changes):
    """Changes sections of the shell's settings."""
    file = dir / "config/caelestia/shell.json"
    config = json.loads(file.read_text())
    for name, values in changes.items():
        config.setdefault(name, {}).update(values)
    file.write_text(json.dumps(config))

def wallpaper(file):
    out(here / "caelestia-gnome", "wallpaper", file)

def screen(name):
    """A screenshot of the first monitor with one pixel for each of its units: a function of x and y."""
    import gi
    gi.require_version("GdkPixbuf", "2.0")
    from gi.repository import GdkPixbuf
    subprocess.run([here / "test-shot", dir, dir / f"{name}.png"])
    p, k = GdkPixbuf.Pixbuf.new_from_file(str(dir / f"{name}.png")), float(os.environ.get("SCALE", 1))
    data, stride, n = p.get_pixels(), p.get_rowstride(), p.get_n_channels()
    def pixel(x, y):
        i = int((y + .5) * k) * stride + int((x + .5) * k) * n
        return tuple(data[i:i + 3])
    return pixel

def report(expected=None):
    """Fails on errors in the log too, except for those that contain the expected text."""
    errors = [l for l in (dir / "gnome-shell.log").read_text().splitlines()
              if ("JS ERROR" in l or "caelestia-gnome:" in l) and not (expected and expected in l)]
    for line in errors:
        print("LOG  ", line)
    print(f"{failures} failed; logs and screenshots in {dir}")
    sys.exit(bool(failures or errors))
