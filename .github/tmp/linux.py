# chuột thật (xdotool) + tmux thật + app thật
import os, subprocess, time, sys
from PIL import Image
env = dict(os.environ, DISPLAY=":9", KICK_HOME="/tmp/kh", KICK_TEST_DEMO="term", KICK_TEST_SSH="t:pw@127.0.0.1:2222", KICK_TEST_TYPE="sh x.sh\\n",
           BROWSER="/tmp/br", LIBGL_ALWAYS_SOFTWARE="1", WINIT_UNIX_BACKEND="x11")
open("/tmp/br", "w").write('#!/bin/sh\necho "$1" >> /tmp/urls\n'); os.chmod("/tmp/br", 0o755); open("/tmp/urls", "w")
app = subprocess.Popen(["target/release/kick-terminal"], env=env, stdout=open("/tmp/app.log", "w"), stderr=subprocess.STDOUT)
def x(*a): subprocess.run(["xdotool", *map(str, a)], env=env, check=True)
def shot(n):
    subprocess.run(["import", "-window", "root", f"out/{n}.png"], env=env, check=True); return Image.open(f"out/{n}.png").convert("RGB")
def box(im, c, tol=6):
    px = im.load(); pts = [(i, j) for i in range(im.width) for j in range(im.height) if all(abs(px[i, j][k] - c[k]) <= tol for k in range(3))]
    return pts and (min(p[0] for p in pts), min(p[1] for p in pts), max(p[0] for p in pts), max(p[1] for p in pts), len(pts))
RED, ACC = (255, 0, 0), (0x7c, 0x6d, 0xff)
os.makedirs("out", exist_ok=True); bad = 0
def check(n, ok, got=""):
    global bad; bad += not ok; print("ok  " if ok else "SAI ", n, "" if ok else got, flush=True)
def drag(a, b, key=None):
    x("mousemove", *a); time.sleep(.2)
    if key: x("keydown", key); time.sleep(.2)
    x("mousedown", 1)
    for i in range(1, 9): x("mousemove", int(a[0] + (b[0] - a[0]) * i / 8), int(a[1] + (b[1] - a[1]) * i / 8)); time.sleep(.05)
    x("mouseup", 1); time.sleep(.2)
    if key: x("keyup", key)
    time.sleep(.6)
time.sleep(12)
r = box(shot("0-dau"), RED); print("ô đỏ", r)
if not r: print(open("/tmp/app.log").read()); sys.exit("không thấy chữ mốc")
cw, ch = (r[2] - r[0] + 1) / 10, r[3] - r[1] + 1
at = lambda c, l: (int(r[0] + (c + .3) * cw), int(r[1] + (l + .5) * ch))
drag(at(0, 0), at(10, 0)); im = shot("1-boi-den"); a = box(im.crop((r[0] - 2, r[1] - 2, r[2] + 3, r[3] + 3)), ACC)
check("bôi đen còn nguyên sau khi thả chuột", a and a[4] > cw * ch * 5, a)
time.sleep(16); a = box(shot("2-sau-16s").crop((r[0] - 2, r[1] - 2, r[2] + 3, r[3] + 3)), ACC)
check("đồng hồ tmux nhảy vẫn giữ", a and a[4] > cw * ch * 5, a)
x("key", "ctrl+c"); time.sleep(.6)
clip = subprocess.run(["xclip", "-o", "-selection", "clipboard"], env=env, capture_output=True, text=True, timeout=5).stdout
check("Ctrl+C chép đúng chữ", clip == "CHONTOINAY", repr(clip))
def ctrl_click(p):
    open("/tmp/urls", "w"); x("mousemove", *p); x("keydown", "ctrl"); time.sleep(.5); im = shot(f"3-link-{p[1]}"); x("click", 1); time.sleep(.3); x("keyup", "ctrl"); time.sleep(1); return open("/tmp/urls").read().split()
u = ctrl_click(at(5, 1)); check("Ctrl + bấm mở link", u == ["https://sonbeat.io.vn/kick-terminal/"], u)
u = ctrl_click(at(5, 3)); check("link dài qua tmux", u == ["https://kick.vn/" + "a" * 200], u)
open("/tmp/urls", "w"); x("mousemove", *at(5, 1)); x("click", 1); time.sleep(1); check("bấm thường không mở", open("/tmp/urls").read() == "")
drag(at(0, 0), at(6, 0), "alt"); shot("4-alt-keo")
buf = subprocess.run(["sudo", "-u", "t", "tmux", "-u", "show-buffer"], capture_output=True, text=True).stdout
check("Alt + kéo: tmux nhận", buf.startswith("CHONTO"), repr(buf))
x("mousemove", *at(20, 8)); [x("click", 4) for _ in range(6)]; time.sleep(.6); shot("5-cuon")
m = subprocess.run(["sudo", "-u", "t", "tmux", "display", "-p", "#{pane_in_mode}"], capture_output=True, text=True).stdout.strip()
check("lăn chuột vẫn cuộn tmux", m == "1", m)
app.kill(); sys.exit(bad)
