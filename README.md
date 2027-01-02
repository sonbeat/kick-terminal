# KICK Terminal

App SSH để vào và quản lý máy chủ (VPS) từ Windows, Linux, Mac và iPhone. Trang tải: [sonbeat.io.vn/kick-terminal](https://sonbeat.io.vn/kick-terminal/). [English below](#english).

- SSH bằng mật khẩu hoặc key, mỗi phiên một tab.
- Rớt mạng, tắt app, tắt máy: việc trên máy chủ vẫn chạy nhờ tmux, vào lại là thấy tiếp.
- Kéo chuột để bôi đen, Ctrl + bấm để mở link (Mac: ⌘ + bấm). Muốn kéo chuột trong tmux, vim thì giữ thêm Alt (Mac: ⌥).
- SFTP hai cột: máy bạn bên trái, máy chủ bên phải, kéo thả để chép. iPhone chỉ có cột máy chủ.
- Máy chủ, mật khẩu, key nằm trong vault mã hoá (AES-256-GCM).
- Nhật ký chỉ lưu trên máy bạn.
- Claude điều khiển được app qua MCP, khi bạn cho phép (Windows, Linux, Mac).

## Cài đặt

### Windows 10, 11

**[Tải KICK-Terminal-Setup.exe](https://github.com/sonbeat/kick-terminal/releases/latest/download/KICK-Terminal-Setup.exe)**, mở lên là cài, không cần quyền admin.

File chưa có chữ ký số nên Windows có thể hiện "Windows protected your PC": bấm **More info → Run anyway**. Mã SHA-256 để đối chiếu nằm ở trang [Releases](https://github.com/sonbeat/kick-terminal/releases).

- Cập nhật: tải bản mới, cài đè lên.
- Gỡ: Settings → Apps → KICK Terminal.

### Mac (macOS 15 trở lên, chip Apple và Intel)

**[Tải KICK-Terminal.dmg](https://github.com/sonbeat/kick-terminal/releases/latest/download/KICK-Terminal.dmg)**, mở ra rồi kéo KICK Terminal vào Applications.

- Cập nhật: tải bản mới, kéo đè lên bản cũ.
- Gỡ: kéo KICK Terminal trong Applications vào Thùng rác.

Linux và iPhone chưa có bản tải sẵn, phải build từ mã nguồn như dưới đây.

### Windows, tự build

1. Cài [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/), tích **Desktop development with C++**.
2. Cài Rust từ [rustup.rs](https://rustup.rs), rồi mở cửa sổ PowerShell **mới**.
3. Chạy:

```powershell
cargo install --locked --git https://github.com/sonbeat/kick-terminal kick-terminal
```

App nằm ở `%USERPROFILE%\.cargo\bin\kick-terminal.exe`. Dán `%USERPROFILE%\.cargo\bin` vào thanh địa chỉ của File Explorer, chuột phải `kick-terminal.exe` → **Pin to Start**.

### Linux (Debian, Ubuntu)

```bash
sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev libdbus-1-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # rồi mở terminal mới
cargo install --locked --git https://github.com/sonbeat/kick-terminal kick-terminal
kick-terminal
```

### iPhone (và Mac, tự build)

Cần Xcode (App Store) và [Homebrew](https://brew.sh). App cần macOS 15 hoặc iOS 17 trở lên.

```bash
brew install xcodegen
git clone https://github.com/sonbeat/kick-terminal
cd kick-terminal/apple && xcodegen && open Kick.xcodeproj
```

Trong Xcode: chọn Team (Signing & Capabilities) cho cả hai target `Kick_macOS` và `Kick_iOS`, chọn máy, bấm **Run**. Xcode hỏi về plugin của SwiftTerm thì chọn **Trust & Enable**. Tài khoản Apple miễn phí: app trên iPhone hết hạn sau 7 ngày, phải cài lại từ Xcode.

### Lệnh `kick` (tuỳ chọn)

```bash
cargo install --locked --git https://github.com/sonbeat/kick-terminal kick
kick help
```

### Cập nhật, gỡ bản tự build

- Cập nhật: đóng app, chạy lại đúng lệnh cài và thêm `--force`.
- Gỡ: `cargo uninstall kick-terminal` (và `cargo uninstall kick`).
- Cài kiểu nào thì dữ liệu cũng ở `~/.kick` (Windows: `%USERPROFILE%\.kick`, Mac: `~/Library/Application Support/KICK`) vẫn còn sau khi gỡ. **Nếu vault chỉ lưu trên máy, xoá thư mục này là mất vault vĩnh viễn.**

## Mở lần đầu

Chọn một trong hai, đổi lại được trong Cài đặt:

- **Chỉ trên máy này:** không cần tài khoản hay server. Khoá mở vault nằm trong kho mật khẩu của hệ điều hành. Mất máy là mất vault.
- **Đồng bộ nhiều máy:** cần [server riêng của bạn](#server-đồng-bộ-tự-dựng). Nhập địa chỉ server rồi đăng nhập Google.

Sau đó thêm máy chủ, bấm đúp vào thẻ để vào. Chọn chữ rồi chuột phải để copy, không chọn thì chuột phải để dán. Trong tmux giữ Shift khi kéo để chọn chữ. Mỗi lần vào, app chạy tmux trên máy chủ, thiếu thì tự cài. Gõ `exit` để kết thúc phiên.

## Cho Claude điều khiển (MCP)

Windows, Linux và Mac (iPhone không có). App phải đang mở.

1. Trong app: **Cài đặt → Claude**, bật **Cho phép Claude điều khiển**.
2. **Claude Code:** copy lệnh hiện ở đó, chạy trong terminal. Lệnh có dạng:

   ```bash
   claude mcp add --scope user kick-terminal "<đường dẫn tới app>" mcp
   ```

3. **Claude Desktop:** Settings → Developer → Edit Config, dán đoạn JSON hiện trong app vào `claude_desktop_config.json`, rồi khởi động lại Claude Desktop.

Claude có các công cụ: `list_hosts`, `open_terminal`, `read_screen`, `send_text`, `run_command`, `list_files`, `upload`, `download`.

- App không đưa mật khẩu hay khoá riêng cho Claude. Nhưng Claude đọc được những gì hiện trên màn hình và trong tệp nó mở.
- Claude mở terminal, gõ, chạy lệnh, xem thư mục hay chép tệp đều được ghi vào Nhật ký.
- Lệnh trông nguy hiểm (`rm -r`, `mkfs`, `reboot`, `drop database`…) phải chờ bạn bấm đồng ý trong app. Đây là dây an toàn, không phải hàng rào: app chỉ nhận ra các mẫu quen, lệnh viết khác đi có thể lọt.
- Tắt công tắc là Claude mất quyền ngay.

## Server đồng bộ (tự dựng)

Chỉ cần khi muốn đồng bộ nhiều máy. Thay `https://terminal.example.com` bằng domain của bạn.

1. Google Cloud Console → Credentials → OAuth client ID loại **Web application**, Authorized redirect URI: `https://terminal.example.com/api/v1/auth/google/callback`.
2. Cloudflare R2: tạo bucket `kick-terminal`, API token quyền Object Read & Write chỉ cho bucket đó.
3. Chép [server/.env.example](server/.env.example) thành `server/.env` và điền, nhớ đổi cả `WEB_URL` và `ALLOWED_EMAILS` có sẵn trong mẫu. Từ thư mục gốc của repo:

   ```bash
   docker build -f server/Dockerfile -t kick-server .
   docker run -d --restart unless-stopped --env-file server/.env -p 127.0.0.1:8080:8080 kick-server
   ```

   Đặt reverse proxy có HTTPS (Caddy, nginx, Cloudflare Tunnel…) trỏ domain vào cổng `8080`.
4. Kiểm tra: `curl https://terminal.example.com/healthz` → `ok`.

| Biến | Ý nghĩa |
|---|---|
| `WEB_URL` | Địa chỉ công khai, vd `https://terminal.example.com` |
| `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` | OAuth client ở bước 1 |
| `SESSION_SECRET` | Ký token đăng nhập (≥32 ký tự). Đổi = mọi máy đăng nhập lại |
| `ALLOWED_EMAILS` | Ai được vào: `a@example.com,@example.com`. Trống = chỉ admin |
| `OWNER_ADMIN` | Email admin: `kick accounts` để xem, xoá vault |
| `VAULT_SECRET` | Sinh khoá vault từng tài khoản (≥32 ký tự). Mất hoặc đổi = không mở được vault cũ |
| `R2_ENDPOINT`, `R2_BUCKET`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` | Nơi cất vault |

Vault được mã hoá ngay trên máy (AES-256-GCM) bằng khoá server cấp riêng cho từng tài khoản (HMAC từ `VAULT_SECRET`): ai nắm cả server (nơi cất vault lẫn `VAULT_SECRET`) thì đọc được vault, nên chỉ dùng server bạn tin.

## Giới hạn hiện tại

- Lần đầu vào một máy chủ, app tự nhớ khoá của nó mà không hỏi; lần sau khoá khác đi thì chặn và hỏi bạn.
- Bản Mac + iPhone chỉ đăng nhập bằng mật khẩu hoặc khoá ed25519, chưa nhận khoá RSA.
- Bản iPhone chưa chạy thử trên máy thật.

## Phát triển

| Thư mục | Là gì |
|---|---|
| `desktop/` | App Windows + Linux (Rust, egui, alacritty_terminal) |
| `cli/` | Lệnh `kick` + thư viện vault/SSH dùng chung |
| `apple/` | App SwiftUI cho macOS + iOS (SwiftTerm, Citadel) |
| `server/` | Server đồng bộ (Go) |

```bash
cargo run --release -p kick-terminal
cargo test
cd server && go test ./...
```

Đóng gói bản cài Windows ([Inno Setup 6](https://jrsoftware.org/isinfo.php)), trong PowerShell:

```powershell
$env:RUSTFLAGS="-C target-feature=+crt-static"; cargo build --release --locked -p kick-terminal
iscc "/DSrc=$PWD\target\release\kick-terminal.exe" /DAppVer=1.0.2 installer\setup.iss
installer\msix.ps1 -Exe target\release\kick-terminal.exe   # gói Microsoft Store
```

Chạy cả test vault của server: `docker run -d -p 127.0.0.1:9000:8080 rclone/rclone serve s3 --auth-key minioadmin,minioadmin --addr :8080 /data`, rồi đặt `TEST_S3=127.0.0.1:9000` khi chạy `go test`.

Xem giao diện không cần đăng nhập: `KICK_TEST_DEMO=hosts|keys|panel|key|newkey|log|local|login|unlock|settings`, hoặc `KICK_TEST_DEMO=term|sftp KICK_TEST_SSH=user:pass@host:port`. `KICK_HOME` đổi thư mục dữ liệu.

## English

SSH client for Windows, Linux, Mac and iPhone: password or key login, tabs, sessions that survive disconnects (tmux), an encrypted vault. Drag to select text and Ctrl-click (⌘-click on Mac) to open links; hold Alt (⌥ on Mac) while dragging to send the mouse to tmux or vim. It also has SFTP (two columns on desktop), a history kept on the device only, and Claude control over MCP (Windows, Linux, Mac). The app has an English interface.

**Windows 10, 11:** [download KICK-Terminal-Setup.exe](https://github.com/sonbeat/kick-terminal/releases/latest/download/KICK-Terminal-Setup.exe) and open it; no admin rights needed. The file is not code-signed, so Windows may show "Windows protected your PC": click **More info → Run anyway**. To update, install the new version over the old one.

**Mac (macOS 15+, Apple silicon and Intel):** [download KICK-Terminal.dmg](https://github.com/sonbeat/kick-terminal/releases/latest/download/KICK-Terminal.dmg), open it and drag KICK Terminal into Applications. To update, drag the new version over the old one.

Linux and iPhone have no ready-made download yet; build from source as below.

**Windows, from source:** install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with **Desktop development with C++**, then Rust from [rustup.rs](https://rustup.rs), open a new PowerShell window and run:

```powershell
cargo install --locked --git https://github.com/sonbeat/kick-terminal kick-terminal
```

The app is `%USERPROFILE%\.cargo\bin\kick-terminal.exe`; right-click it → **Pin to Start**.

**Linux (Debian, Ubuntu):** install Rust from [rustup.rs](https://rustup.rs), then:

```bash
sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev libdbus-1-dev
cargo install --locked --git https://github.com/sonbeat/kick-terminal kick-terminal
```

**iPhone, or Mac from source** (Xcode, macOS 15+ / iOS 17+):

```bash
brew install xcodegen
git clone https://github.com/sonbeat/kick-terminal
cd kick-terminal/apple && xcodegen && open Kick.xcodeproj
```

Choose your Team for both targets (`Kick_macOS`, `Kick_iOS`) and press Run; if Xcode asks about the SwiftTerm plugin, choose **Trust & Enable**. With a free Apple account the iPhone app must be re-installed after 7 days.

**Optional CLI:** `cargo install --locked --git https://github.com/sonbeat/kick-terminal kick`

**Update a source build:** close the app and run the same command with `--force`. **Uninstall:** Settings → Apps, or `cargo uninstall kick-terminal` for a source build. Data stays in `~/.kick` (Mac: `~/Library/Application Support/KICK`); deleting it destroys a device-only vault for good.

**First run:** keep the vault on this device only, or sync through your own server ([setup steps above](#server-đồng-bộ-tự-dựng)). Whoever controls that whole server can read the vaults on it.

**Claude (MCP), Windows, Linux, Mac:** Settings → Claude, turn on the switch, then run the command shown there (Claude Code) or paste the JSON into `claude_desktop_config.json` (Claude Desktop). The app must be open. Claude never receives passwords or private keys from the app. Commands that look destructive wait for your click: a seat belt, not a fence.

**Limits:** the app remembers a host's key on first connect without asking, then blocks and asks if it changes. The Mac + iPhone app signs in with a password or an ed25519 key only, no RSA keys yet. The iPhone app has not been run on a real device yet.
