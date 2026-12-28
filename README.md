# KICK Terminal

SSH client thay Termius: vào VPS bằng mật khẩu hoặc key, SFTP, vault mã hoá, không mất phiên (tmux), hỏi AI.

Hai chế độ trong cùng một app, đổi qua lại trong Cài đặt (Windows + Linux, CLI):

- **Chỉ trên máy này:** không cần tài khoản hay server. Vault mã hoá nằm ở `~/.kick/local.kick`, khoá mở nằm trong kho mật khẩu của hệ điều hành. Mất máy là mất vault.
- **Đồng bộ nhiều máy:** tự dựng `server/`, nhập địa chỉ trong app rồi đăng nhập Google. Vault trên máy được gộp lên server.

App Mac + iPhone hiện chỉ có chế độ đồng bộ, chưa có SFTP và Nhật ký.

| Thư mục | Là gì |
|---|---|
| `server/` | Backend Go: đăng nhập Google, mỗi account 1 vault trên R2 |
| `desktop/` | App Windows + Linux (Rust, egui + alacritty_terminal), giao diện kiểu Termius |
| `cli/` | `kick` (Rust): lệnh dòng lệnh + thư viện vault/ssh dùng chung cho `desktop/` |
| `apple/` | App SwiftUI cho macOS + iOS (SwiftTerm + Citadel) |
| `assets/` | Logo, icon KICK |

Ở chế độ đồng bộ, vault mã hoá ngay trên máy (AES-256-GCM) bằng khoá server cấp riêng cho từng tài khoản Google (HMAC từ `VAULT_SECRET`), không cần master password. R2 chỉ thấy blob mã hoá; phải lộ cả R2 lẫn `VAULT_SECRET` mới đọc được vault. Vault cũ khoá bằng master password: nhập master một lần, app tự chuyển sang khoá tài khoản.

## 1. Server (chỉ cần khi đồng bộ)

1. Google Cloud Console → Credentials → OAuth client ID loại **Web application**, Authorized redirect URI: `https://terminal.kick.vn/api/v1/auth/google/callback`.
2. Cloudflare R2: tạo bucket `kick-terminal`, API token quyền Object Read & Write chỉ cho bucket đó.
3. Litepod: app mới, deploy từ git repo này, Dockerfile `./server/Dockerfile`, cổng `8080`, domain `terminal.kick.vn` (A record → IP Litepod). Env theo [server/.env.example](server/.env.example).
4. Kiểm tra: `curl https://terminal.kick.vn/healthz` → `ok`.

Domain khác: nhập trong app, `kick login <server>`, hoặc env `KICK_API`. App Mac + iPhone thì sửa `apiBase` trong [apple/Kick/Store.swift](apple/Kick/Store.swift).

| Biến | Ý nghĩa |
|---|---|
| `WEB_URL` | Domain API, vd `https://terminal.kick.vn` |
| `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` | OAuth client Web |
| `SESSION_SECRET` | Ký token đăng nhập (≥32 ký tự). Đổi = mọi máy đăng nhập lại |
| `ALLOWED_EMAILS` | Ai được vào: `a@x.com,@kick.vn`. Bỏ ai ra = thu hồi quyền ngay |
| `OWNER_ADMIN` | Admin: `kick accounts` xem/xoá vault |
| `VAULT_SECRET` | Sinh khoá vault từng tài khoản (≥32 ký tự). Mất hoặc đổi = không mở được vault cũ |
| `R2_ENDPOINT`, `R2_BUCKET`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` | Nơi cất vault |

Test: `cd server && go test ./...` (thêm `TEST_S3=127.0.0.1:9000` + `docker run -d -p 127.0.0.1:9000:8080 rclone/rclone serve s3 --auth-key minioadmin,minioadmin --addr :8080 /data` để chạy cả test vault).

## 2. Windows + Linux

```powershell
cargo build --release -p kick-terminal   # ra target/release/kick-terminal.exe
cargo clean                              # xoá cache build khi xong
```

Mở app → chọn chế độ → thêm host. Bấm thẻ host để chọn, bấm đúp, nút Connect hoặc Enter để vào, mỗi phiên 1 tab. Cài đặt: đổi theme (có Đen trắng) và màu chữ KICK trên icon (Desktop, Start, Taskbar). Ctrl+Tab đổi tab. Đang chọn chữ thì chuột phải để copy, không chọn thì chuột phải để dán. tmux bật chuột thì Shift+kéo để chọn chữ.

SFTP: nút **SFTP** cạnh AI trong tab, hoặc chuột phải vào thẻ host. Trái là máy bạn, phải là máy chủ: kéo qua lại, bấm đúp hoặc chọn rồi bấm nút để truyền; kéo tệp từ ngoài vào cũng được. Nhật ký chỉ lưu trên máy (`~/.kick/history.tsv`).

Linux cần trước: `sudo apt install libxkbcommon-dev libwayland-dev libdbus-1-dev`.

Kiểm UI không cần đăng nhập: `KICK_TEST_DEMO=hosts|keys|panel|key|newkey|log|local|login|unlock|ai|settings`, hoặc `KICK_TEST_DEMO=term|sftp KICK_TEST_SSH=user:pass@host:port` để vào thẳng 1 VPS. `KICK_HOME` đổi thư mục dữ liệu.

CLI (tuỳ chọn): `cargo build --release -p kick`, rồi `kick local` hoặc `kick login <server>`, `kick`. Mỗi VPS có sẵn trong menu ▼ của Windows Terminal (`KICK · tên`). `kick help` xem hết lệnh: `keygen`, `import`, `push-key`, `ai`, `ai-key`, `accounts`.

AI: nhập OpenRouter key một lần (`kick ai-key` hoặc Cài đặt trong app), key nằm trong vault mã hoá, sync theo account.

## 3. Mac + iPhone

```bash
brew install xcodegen
cd apple && xcodegen && open Kick.xcodeproj
```

Chọn Team (Signing & Capabilities) cho 2 target `Kick_macOS`, `Kick_iOS`, bấm Run. iPhone cắm cáp hoặc cùng Wi-Fi.

## Không bao giờ mất phiên

- Mỗi lần vào VPS, app tự chạy `tmux -u new -A -s kick` (escape-time 10ms) (thiếu tmux thì tự cài). Thoát app, tắt máy, rớt mạng: code trên VPS vẫn chạy. Vào lại là thấy tiếp, máy nào cũng được.
- Mạng chập chờn: app ping 15–20s/lần, đứt là tự nối lại (1s, 2s, 4s… tối đa 20s).
- iPhone: iOS cắt kết nối sau ~30s ở nền. Mở app là nối lại ngay, tmux giữ nguyên màn hình.
- Chỉ ngắt khi bấm **Ngắt** (app) hoặc Ctrl+C lúc đang nối lại (CLI). Gõ `exit` hoặc `Ctrl+b d` cũng kết thúc phiên.
- Trong tmux: `Ctrl+b c` mở cửa sổ mới, `Ctrl+b n` qua cửa sổ kế, cuộn bằng chuột/trackpad.
