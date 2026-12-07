#!/usr/bin/env python3
"""Drive a running VoxelBase step by step from the shell, through
`voxelbase ctl`: how the screenshots in docs/manual/ are taken. The same on
macOS and Linux (an X11 session there); needs
`cargo build --release -p vb-app`. The window opens in the background
(VOXELBASE_BACKGROUND): on macOS just off the screen's edge, so the screen,
keyboard and mouse stay yours.

Buttons are found by their probe ids (the same ones the UI lint uses,
VOXELBASE_PROBE). Each command waits for the screen to hold still. Keys
are X key names (Escape, Return, ctrl+z, equal…): ctrl means the platform's
primary modifier (Cmd on macOS).

  vb.py start NAME WxH [app args...]   (lang via VB_LANG=zh|en; a fresh
                            settings folder per NAME under target/manual-state)
  vb.py stop
  vb.py ids [substr]        buttons on screen (id, x,y wxh)
  vb.py texts [substr]      texts on screen;  vb.py all [substr]: every probe
  vb.py click ID|X,Y [n]    vb.py rclick X,Y   vb.py dclick ID|X,Y
  vb.py hover ID|X,Y
  vb.py key K [K...]        vb.py type TEXT
  vb.py drag X,Y X,Y [btn] [mods]     (btn 1 left, 3 right)
  vb.py wheel up|down N ID|X,Y [mods]
  vb.py shot FILE [crop]    (crop WxH+X+Y needs ImageMagick's mogrify)
  vb.py wait SECONDS
"""
import json, os, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
ST = os.environ.get("VB_STATE", os.path.join(ROOT, "target", "manual-state"))
BIN = os.path.join(ROOT, "target", "release", "voxelbase")
MAC = sys.platform == "darwin"


def state():
    return json.load(open(os.path.join(ST, "state.json")))


def ctl(*args, check=True):
    """One `voxelbase ctl` command to the running app."""
    env = dict(os.environ, VOXELBASE_CTL=state()["sock"])
    r = subprocess.run([BIN, "ctl", *map(str, args)], env=env, capture_output=True, text=True)
    if check and r.returncode:
        sys.exit(f"ctl {' '.join(map(str, args))}: {r.stdout.strip()} {r.stderr.strip()}")
    return r.stdout


def key_name(k):
    """An X key chord (ctrl+shift+z, Escape, grave) as ctl names it."""
    names = {"Escape": "escape", "Return": "enter", "BackSpace": "backspace", "Tab": "tab",
             "grave": "`", "semicolon": ";", "equal": "=", "plus": "+", "minus": "-",
             "backslash": "\\", "bracketleft": "[", "bracketright": "]", "space": "space"}
    out = []
    for p in k.split("+"):
        if p in ("ctrl", "super"):
            out.append("cmd" if MAC else "ctrl")
        elif p in ("Up", "Down", "Left", "Right", "Home", "End"):
            out.append(p.lower())
        else:
            out.append(names.get(p, p))
    return "-".join(out)


def mods_of(text):
    """X modifier names (ctrl+shift) as ctl --mods."""
    if not text:
        return []
    m = ["cmd" if (p in ("ctrl", "super") and MAC) else ("ctrl" if p == "super" else p)
         for p in text.split("+")]
    return ["--mods", "+".join(m)]


def read_probe():
    try:
        return open(state()["probe"]).read()
    except FileNotFoundError:
        return ""


def settle(quiet=0.5, limit=20):
    ctl("wait", check=False)
    t = time.time()
    last = read_probe()
    since = time.time()
    while time.time() - t < limit:
        if last and time.time() - since > quiet:
            break
        time.sleep(0.06)
        now = read_probe()
        if now != last:
            last, since = now, time.time()
    return parse(last)


def parse(text):
    out = []
    for line in text.splitlines():
        f = line.split("\t")
        if len(f) == 10:
            v = list(map(float, f[2:]))
            out.append((f[0], f[1], v[:4], v[4:]))
    return out


def find(d, ident):
    if "," in ident and ident.replace(",", "").replace(".", "").replace("-", "").isdigit():
        a, b = ident.split(",")
        return float(a), float(b)
    for kind, i, b, m in d:
        if kind == "Button" and i == ident:
            return b[0] + b[2] / 2, b[1] + b[3] / 2
    for kind, i, b, m in d:
        if i == ident:
            return b[0] + b[2] / 2, b[1] + b[3] / 2
    sys.exit(f"no {ident!r} on screen")


def move(px, py, *extra):
    ctl("input", "move", round(px), round(py), *extra)


def rest():
    w, h = state()["size"]
    move(w * 0.5, h - 6)


def main():
    cmd, *a = sys.argv[1:]
    if cmd == "start":
        name, size, *args = a
        stop_quiet()
        d = os.path.join(ST, name)
        os.makedirs(os.path.join(d, "config"), exist_ok=True)
        lang = os.environ.get("VB_LANG", "zh")
        cfg = os.path.join(d, "config", "interface.json")
        if not os.path.exists(cfg):
            json.dump({"language": "en" if lang == "en" else "zh-CN"}, open(cfg, "w"))
        probe = os.path.join(d, "probe.tsv")
        if os.path.exists(probe):
            os.remove(probe)
        sock = os.path.join("/tmp" if MAC else (os.environ.get("XDG_RUNTIME_DIR") or "/tmp"),
                            f"vb-manual-{os.getpid()}.sock")
        env = dict(os.environ, XDG_RUNTIME_DIR=d,
                   VOXELBASE_CONFIG=os.path.join(d, "config"),
                   VOXELBASE_CACHE=os.environ.get("VB_CACHE", os.path.join(ST, "cache")),
                   VOXELBASE_PROBE=probe, VOXELBASE_3D="cpu", RUST_BACKTRACE="1",
                   VOXELBASE_CTL=sock, VOXELBASE_BACKGROUND="1")
        for k in list(env):
            if k.startswith("VBX_"):
                env[k[4:]] = env.pop(k)
        w, h = size.split("x")
        log = open(os.path.join(d, "app.log"), "a")
        app = subprocess.Popen([BIN, "--ctl", "--size", size, *args], env=env, stdout=log, stderr=log,
                               start_new_session=True)
        json.dump({"sock": sock, "probe": probe, "size": [int(w), int(h)],
                   "pids": [app.pid], "dir": d}, open(os.path.join(ST, "state.json"), "w"))
        t = time.time()
        while ctl("version", check=False) == "":
            if time.time() - t > 60:
                sys.exit("the app did not answer on its ctl socket")
            time.sleep(0.2)
        rest()
        settle()
        print("started", sock)
    elif cmd == "stop":
        stop_quiet()
    elif cmd in ("ids", "texts", "all"):
        d = settle()
        kinds = {"ids": ("Button",), "texts": ("Text",), "all": None}[cmd]
        for kind, i, b, m in d:
            if kinds and kind not in kinds:
                continue
            if a and a[0] not in i:
                continue
            print(f"{kind}\t{i}\t{b[0]:.0f},{b[1]:.0f} {b[2]:.0f}x{b[3]:.0f}")
    elif cmd in ("click", "dclick", "rclick", "hover", "mclick"):
        d = settle()
        px, py = find(d, a[0])
        if cmd == "hover":
            move(px, py)
        elif cmd == "click":
            for _ in range(int(a[1]) if len(a) > 1 and a[1].isdigit() else 1):
                ctl("input", "click", round(px), round(py))
                time.sleep(0.08)
        elif cmd == "dclick":
            ctl("input", "click", round(px), round(py), "--double")
        elif cmd == "rclick":
            ctl("input", "click", round(px), round(py), "--right")
        else:
            sys.exit("the middle button is not offered")
        if cmd != "hover" and "--stay" not in a:
            time.sleep(0.1)
            rest()
        time.sleep(0.15)
        settle()
    elif cmd == "key":
        for k in a:
            ctl("input", "key", key_name(k))
            time.sleep(0.12)
        settle()
    elif cmd == "type":
        ctl("input", "type", a[0])
        settle()
    elif cmd == "drag":
        d = settle()
        f = find(d, a[0]); t = find(d, a[1])
        right = ["--right"] if len(a) > 2 and a[2] == "3" else []
        mods = mods_of(a[3] if len(a) > 3 else "")
        move(*f)
        ctl("input", "down", round(f[0]), round(f[1]), *right, *mods)
        for k in range(1, 13):
            tt = k / 12
            move(f[0] + (t[0] - f[0]) * tt, f[1] + (t[1] - f[1]) * tt, "--held", *right, *mods)
            time.sleep(0.02)
        ctl("input", "up", round(t[0]), round(t[1]), *right, *mods)
        settle()
    elif cmd == "wheel":
        d = settle()
        px, py = find(d, a[2])
        n = int(a[1]) if a[0] == "up" else -int(a[1])
        ctl("input", "wheel", round(px), round(py), n, *mods_of(a[3] if len(a) > 3 else ""))
        settle()
    elif cmd == "rest":
        rest(); settle()
    elif cmd == "shot":
        settle()
        out = os.path.abspath(a[0])
        os.makedirs(os.path.dirname(out) or ".", exist_ok=True)
        ctl("shot", out)
        if len(a) > 1:
            subprocess.run(["mogrify", "-crop", a[1], "+repage", out], check=True)
        print(out)
    elif cmd == "wait":
        time.sleep(float(a[0])); settle()
    else:
        sys.exit(__doc__)


def stop_quiet():
    try:
        s = state()
    except Exception:
        return
    for p in s["pids"]:
        try:
            os.killpg(p, 9)
        except Exception:
            pass
    os.remove(os.path.join(ST, "state.json"))


if __name__ == "__main__":
    os.makedirs(ST, exist_ok=True)
    main()
