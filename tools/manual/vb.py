#!/usr/bin/env python3
"""Drive a running VoxelBase under Xvfb, step by step from the shell:
how the screenshots in docs/manual/ were taken (Linux; needs Xvfb,
xdotool, ImageMagick and `cargo build --release -p vb-app`).

Buttons are found by their probe ids (the same ones the UI lint uses,
VOXELBASE_PROBE). Each command waits for the screen to hold still.
xdotool cannot type shifted characters (@, capitals) or Chinese here.

  vb.py start NAME WxH [app args...]   (lang via VB_LANG=zh|en; a fresh
                            settings folder per NAME under target/manual-state)
  vb.py stop
  vb.py ids [substr]        buttons on screen (id, x,y wxh)
  vb.py texts [substr]      texts on screen;  vb.py all [substr]: every probe
  vb.py click ID|X,Y [n]    vb.py rclick X,Y   vb.py dclick ID|X,Y
  vb.py hover ID|X,Y
  vb.py key K [K...]        vb.py type TEXT
  vb.py drag X,Y X,Y [btn] [mods]
  vb.py wheel up|down N ID|X,Y [mods]
  vb.py shot FILE [crop]
  vb.py wait SECONDS
"""
import json, os, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
ST = os.environ.get("VB_STATE", os.path.join(ROOT, "target", "manual-state"))
BIN = os.path.join(ROOT, "target", "release", "voxelbase")


def state():
    return json.load(open(os.path.join(ST, "state.json")))


def x(*args, check=True):
    s = state()
    env = dict(os.environ, DISPLAY=s["display"])
    r = subprocess.run(["xdotool", *args], env=env, capture_output=True, text=True)
    if check and r.returncode:
        print(r.stderr, file=sys.stderr)
    return r.stdout


def read_probe():
    try:
        return open(state()["probe"]).read()
    except FileNotFoundError:
        return ""


def settle(quiet=0.5, limit=20):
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


def move(px, py):
    s = state()
    x("mousemove", "--window", s["window"], str(round(px)), str(round(py)))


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
        xv = subprocess.Popen(["Xvfb", "-displayfd", "1", "-screen", "0", "2000x1300x24",
                               "-extension", "COMPOSITE", "-nolisten", "tcp"],
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, start_new_session=True)
        disp = ":" + xv.stdout.readline().decode().strip()
        probe = os.path.join(d, "probe.tsv")
        if os.path.exists(probe):
            os.remove(probe)
        env = dict(os.environ, DISPLAY=disp, XDG_RUNTIME_DIR=d,
                   VOXELBASE_CONFIG=os.path.join(d, "config"),
                   VOXELBASE_CACHE=os.environ.get("VB_CACHE", os.path.join(ST, "cache")),
                   VOXELBASE_PROBE=probe, VOXELBASE_3D="cpu", RUST_BACKTRACE="1")
        env.pop("WAYLAND_DISPLAY", None)
        for k in list(env):
            if k.startswith("VBX_"):
                env[k[4:]] = env.pop(k)
        w, h = size.split("x")
        log = open(os.path.join(d, "app.log"), "a")
        app = subprocess.Popen([BIN, "--size", size, *args], env=env, stdout=log, stderr=log,
                               start_new_session=True)
        r = subprocess.run(["timeout", "60", "xdotool", "search", "--sync", "--onlyvisible",
                            "--name", "^VoxelBase"], env=env, capture_output=True, text=True)
        win = r.stdout.split()[0]
        json.dump({"display": disp, "window": win, "probe": probe, "size": [int(w), int(h)],
                   "pids": [app.pid, xv.pid], "dir": d}, open(os.path.join(ST, "state.json"), "w"))
        rest()
        settle()
        print("started", disp, win)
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
        move(px, py)
        time.sleep(0.15)
        if cmd == "click":
            x("click", "--repeat", a[1] if len(a) > 1 else "1", "--delay", "80", "1")
        elif cmd == "dclick":
            x("click", "--repeat", "2", "--delay", "60", "1")
        elif cmd == "rclick":
            x("click", "3")
        elif cmd == "mclick":
            x("click", "2")
        if cmd != "hover" and "--stay" not in a:
            time.sleep(0.1)
            rest()
        time.sleep(0.15)
        settle()
    elif cmd == "key":
        s = state()
        for k in a:
            x("key", "--window", s["window"], k)
            time.sleep(0.12)
        settle()
    elif cmd == "type":
        s = state()
        x("type", "--window", s["window"], "--delay", "40", a[0])
        settle()
    elif cmd == "drag":
        d = settle()
        f = find(d, a[0]); t = find(d, a[1])
        btn = a[2] if len(a) > 2 else "1"
        mods = a[3].split("+") if len(a) > 3 and a[3] else []
        move(*f)
        for m in mods:
            x("keydown", m)
        x("mousedown", btn)
        for k in range(1, 13):
            tt = k / 12
            move(f[0] + (t[0] - f[0]) * tt, f[1] + (t[1] - f[1]) * tt)
            time.sleep(0.02)
        x("mouseup", btn)
        for m in mods:
            x("keyup", m)
        settle()
    elif cmd == "wheel":
        d = settle()
        px, py = find(d, a[2])
        move(px, py)
        mods = a[3].split("+") if len(a) > 3 else []
        for m in mods:
            x("keydown", m)
        x("click", "--repeat", a[1], "--delay", "40", "4" if a[0] == "up" else "5")
        for m in mods:
            x("keyup", m)
        settle()
    elif cmd == "rest":
        rest(); settle()
    elif cmd == "shot":
        settle()
        s = state()
        env = dict(os.environ, DISPLAY=s["display"])
        out = a[0]
        os.makedirs(os.path.dirname(out) or ".", exist_ok=True)
        subprocess.run(["import", "-window", s["window"], "PNG24:" + out], env=env, check=True)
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
