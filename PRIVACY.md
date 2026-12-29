# Chính sách bảo mật KICK Terminal

Cập nhật: 29/12/2026 · [English](#privacy-policy)

- **App không gửi dữ liệu sử dụng, quảng cáo hay theo dõi về KICK.**
- **Lưu trên máy bạn:** danh sách máy chủ, tên đăng nhập, mật khẩu, khoá SSH (trong vault mã hoá AES-256-GCM, khoá mở vault nằm trong kho mật khẩu của hệ điều hành), nhật ký kết nối và cài đặt.
- **Kết nối SSH, SFTP** đi thẳng từ máy bạn tới máy chủ bạn chọn, không qua KICK.
- **Chế độ chỉ lưu trên máy** không cần tài khoản và không gửi vault đi đâu.
- **Chế độ đồng bộ** chỉ chạy khi bạn nhập địa chỉ một server và đăng nhập Google. Server đó nhận email Google của bạn và vault đã mã hoá, cất ở nơi người dựng server chọn (Cloudflare R2). Server cũng giữ khoá để cấp lại cho bạn, nên người quản lý server có thể mở được vault: chỉ dùng server bạn tin.
- **Điều khiển bằng Claude (MCP)** mặc định tắt. Khi bạn bật, ứng dụng Claude trên máy đọc được danh sách máy chủ, nội dung terminal và tệp nó mở, rồi xử lý theo chính sách của Anthropic. App không đưa mật khẩu hay khoá riêng cho Claude.
- **Xoá dữ liệu:** xoá thư mục `~/.kick` trên máy. Với chế độ đồng bộ, yêu cầu người quản lý server xoá vault.

Liên hệ: hotro@kick.vn

# Privacy policy

Updated: 29 December 2026

- **The app sends no usage data, advertising data or tracking to KICK.**
- **Stored on your device:** hosts, user names, passwords and SSH keys (in a vault encrypted with AES-256-GCM, whose key is kept in the operating system's credential store), the connection log and settings.
- **SSH and SFTP connections** go straight from your device to the hosts you choose, not through KICK.
- **Device-only mode** needs no account and sends the vault nowhere.
- **Sync mode** runs only after you enter a server address and sign in with Google. That server receives your Google email and the encrypted vault, and stores them where its operator chose (Cloudflare R2). The server also holds the key so it can give it back to you, so its operator is able to open the vault: only use a server you trust.
- **Control by Claude (MCP)** is off by default. When you turn it on, the Claude app on your device can read your host list, terminal contents and the files it opens, and handles them under Anthropic's policy. The app does not give Claude passwords or private keys.
- **Deleting data:** delete the `~/.kick` folder on your device. In sync mode, ask the server's operator to delete the vault.

Contact: hotro@kick.vn
