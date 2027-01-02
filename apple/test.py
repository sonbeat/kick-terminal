# Chạy trên máy build (CI): python apple/test.py <KICK Terminal.app>
import base64, getpass, hashlib, json, os, pathlib, shutil, signal, subprocess, sys, time
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

exe = sys.argv[1] + "/Contents/MacOS/KICK Terminal"
data = pathlib.Path.home() / "Library/Application Support/KICK"
if not os.environ.get("CI"):
    sys.exit("Ghi đè vault của máy, chỉ chạy trên CI")
tmp = pathlib.Path("mactest").absolute()
shutil.rmtree(tmp, ignore_errors=True)
tmp.mkdir()
data.mkdir(parents=True, exist_ok=True)

for k in ("host", "user"):
    subprocess.run(["ssh-keygen", "-qt", "ed25519", "-N", "", "-f", tmp / k], check=True)
(tmp / "cfg").write_text(f"""Port 2222
ListenAddress 127.0.0.1
HostKey {tmp}/host
AuthorizedKeysFile {tmp}/user.pub
StrictModes no
PidFile none
Subsystem sftp internal-sftp
""")
sshd = subprocess.Popen(["/usr/sbin/sshd", "-D", "-e", "-f", tmp / "cfg"], stderr=open(tmp / "sshd.log", "w"))

host = {"name": "ci", "host": "127.0.0.1", "port": 2222, "user": getpass.getuser(), "password": "", "key": "k", "tmux": False}
key = {"name": "k", "privateKey": (tmp / "user").read_text(), "publicKey": (tmp / "user.pub").read_text().strip()}
vault = json.dumps({"hosts": [host], "keys": [key], "openrouterKey": "", "model": ""}).encode()
lkey, salt, nonce = base64.b64encode(os.urandom(32)).decode(), os.urandom(16), os.urandom(12)
box = nonce + AESGCM(hashlib.pbkdf2_hmac("sha256", lkey.encode(), salt, 1000)).encrypt(nonce, vault, None)
b64 = lambda b: base64.b64encode(b).decode()
(data / "local.kick").write_text(json.dumps({"v": 1, "salt": b64(salt), "iter": 1000, "data": b64(box)}))
(data / "mcp").touch()
# Keychain riêng, cho sẵn app quyền đọc để khỏi hiện hộp hỏi mật khẩu
sign = subprocess.run(["codesign", "-dvvv", "-a", os.uname().machine, sys.argv[1]], capture_output=True, text=True).stderr
info = dict(x.split("=", 1) for x in sign.splitlines() if "=" in x)
team = info.get("TeamIdentifier", "not set")
who = "cdhash:" + info["CDHash"] if team == "not set" else "teamid:" + team
kc = str(tmp / "t.keychain-db")
for c in (["create-keychain", "-p", "x", kc], ["list-keychains", "-d", "user", "-s", kc], ["default-keychain", "-s", kc], ["unlock-keychain", "-p", "x", kc],
          ["add-generic-password", "-A", "-s", "kick-terminal", "-a", "lkey", "-w", lkey, kc],
          ["set-generic-password-partition-list", "-S", "apple-tool:,apple:," + who, "-s", "kick-terminal", "-a", "lkey", "-k", "x", kc]):
    subprocess.run(["security", *c], check=True, stdout=subprocess.DEVNULL)

subprocess.run(["open", "--stdout", tmp / "app.log", "--stderr", tmp / "app.log", sys.argv[1]], check=True)
time.sleep(8)
mcp = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
n = 0


def rpc(method, params):
    global n
    n += 1
    mcp.stdin.write(json.dumps({"jsonrpc": "2.0", "id": n, "method": method, "params": params}) + "\n")
    print(f">>> {method} {params.get('name', '')}", flush=True)
    r = json.loads(mcp.stdout.readline())
    assert r["id"] == n and "result" in r, r
    return r["result"]


def call(name, **args):
    r = rpc("tools/call", {"name": name, "arguments": args})
    print(f"--- {name}\n{r['content'][0]['text']}", flush=True)
    assert not r["isError"], name
    return r["content"][0]["text"]


def shot(name):
    subprocess.run(["screencapture", "-x", f"{name}.png"])


signal.alarm(170)
signal.signal(signal.SIGALRM, lambda *_: sys.exit("Treo quá 90 giây"))
try:
    assert rpc("initialize", {"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "ci", "version": "1"}})["serverInfo"]["name"] == "kick-terminal"
    assert len(rpc("tools/list", {})["tools"]) == 8
    assert '"ci"' in call("list_hosts")
    shot("home")
    out = call("run_command", host="ci", command="echo xin-chao; exit 3")
    assert "xin-chao" in out and "exit code 3" in out
    call("open_terminal", host="ci")
    time.sleep(5)
    call("send_text", host="ci", text="echo so-$((40+2))")
    time.sleep(2)
    assert "so-42" in call("read_screen", host="ci")
    shot("terminal")
    blob = os.urandom(300_000)
    (tmp / "gửi.bin").write_bytes(blob)
    for d in ("server", "may"):
        (tmp / d).mkdir()
    call("upload", host="ci", local_path=str(tmp / "gửi.bin"), remote_dir=str(tmp / "server"))
    assert "gửi.bin" in call("list_files", host="ci", path=str(tmp / "server"))
    call("download", host="ci", remote_path=str(tmp / "server/gửi.bin"), local_dir=str(tmp / "may"))
    assert (tmp / "may/gửi.bin").read_bytes() == blob
    try:
        from PIL import Image
        def box(f, c, tol=40):
            im = Image.open(f).convert("RGB"); px = im.load()
            q = [(i, j) for i in range(im.width) for j in range(im.height) if all(abs(px[i, j][k] - c[k]) <= tol for k in range(3))]
            return q and (min(a for a, _ in q), min(b for _, b in q), max(a for a, _ in q), max(b for _, b in q), len(q))
        call("send_text", host="ci", text="clear; printf '\\033[?1002h\\033[?1006h\\033[48;5;196mCHONTOINAY\\033[0m con\\nhttps://127.0.0.1:9/abc nhe\\n'")
        time.sleep(2); shot("chuot-0"); im = Image.open("chuot-0.png").convert("RGB"); px = im.load()
        q = [(i, j) for i in range(200, im.width) for j in range(80, 140) if px[i, j][0] > 170 and px[i, j][1] < 90 and px[i, j][2] < 90]
        r = (min(a for a, _ in q), min(b for _, b in q), max(a for a, _ in q), max(b for _, b in q)); print("ô đỏ", r, flush=True)
        cw, ch = (r[2] - r[0] + 1) / 10, r[3] - r[1] + 1
        go = lambda *a: print(a[0], subprocess.run(["./mouse", *map(str, a)], capture_output=True, text=True), flush=True)
        go("drag", r[0] + cw * .3, r[1] + ch / 2, r[0] + cw * 9.8, r[1] + ch / 2); time.sleep(1); shot("chuot-1-boi-den")
        h = subprocess.Popen(["./mouse", "cmdhover", str(r[0] + cw * 5), str(r[1] + ch * 1.5)]); time.sleep(1.6); shot("chuot-2-re-link"); h.wait()
        go("cmdclick", r[0] + cw * 5, r[1] + ch * 1.5); time.sleep(5); shot("chuot-3-mo-link")
        print("màn hình sau khi bấm:\n" + call("read_screen", host="ci"))
    except Exception as e:
        print("THỬ CHUỘT LỖI", repr(e), flush=True)
    known = data / "known_hosts"
    assert known.read_text().startswith("[127.0.0.1]:2222 ssh-ed25519 "), known.read_text()
    known.write_text("[127.0.0.1]:2222 " + (tmp / "user.pub").read_text())
    r = rpc("tools/call", {"name": "run_command", "arguments": {"host": "ci", "command": "id"}})
    print(r["content"][0]["text"])
    assert r["isError"] and "SHA256:" in r["content"][0]["text"]
    print("OK")
finally:
    signal.alarm(0)
    shot("cuoi")
    subprocess.run(["sh", "-c", f"sample $(pgrep -o -x 'KICK Terminal') 1 -mayDie -file {tmp}/sample.log"], stdout=subprocess.DEVNULL)
    mcp.kill()
    subprocess.run(["pkill", "-x", "KICK Terminal"])
    sshd.kill()
    for f in ("app.log", "sshd.log", "sample.log"):
        print(f"=== {f}\n{(tmp / f).read_text(errors='replace')[:4000] if (tmp / f).exists() else ''}")
