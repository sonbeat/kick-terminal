import Foundation
import AuthenticationServices
import Citadel
#if os(iOS)
import UIKit
#else
import AppKit
#endif

private let oldApi = "https://terminal.kick.vn"
// Keychain còn sau khi gỡ app
var apiBase: String { Keychain.get("api") ?? oldApi }

func cleanApi(_ url: String) throws -> String {
    var u = url.trimmed
    while u.hasSuffix("/") { u.removeLast() }
    if !u.contains("://") { u = "https://" + u }
    let host = u.range(of: "://").map { String(u[$0.upperBound...]) } ?? ""
    let home = ["localhost", "127.0.0.1"].contains(host.components(separatedBy: ":")[0])
    let bad = host.isEmpty || host.contains { "/@?#".contains($0) || $0.isWhitespace }
    guard !bad, u.hasPrefix("https://") || (home && u.hasPrefix("http://")), URL(string: u) != nil else {
        throw KickError(tr("Địa chỉ server sai, cần dạng https://terminal.example.com", "Invalid server address, use https://terminal.example.com"))
    }
    return u
}

private let localFile = dataDir.appendingPathComponent("local.kick")
private var localExists: Bool { FileManager.default.fileExists(atPath: localFile.path) }

@MainActor
final class Store: ObservableObject {
    @Published var vault = Vault()
    @Published var sessions: [String: Session] = [:]
    @Published var error: String?
    @Published var toast: String?
    @Published var busy = false
    @Published var email = UserDefaults.standard.string(forKey: "email") ?? ""
    @Published var needsSetup = Keychain.get("session") == nil && !localExists
    @Published var needsMaster = false
    private var migrate = false
    private var merging = false

    private let anchor = AuthAnchor()
    private var authSession: ASWebAuthenticationSession?

    private let cache = dataDir.appendingPathComponent("vault.kick")

    // Chỉ lưu trên máy này
    var local: Bool { Keychain.get("session") == nil && localExists }

    init() {
        if Keychain.get("session") != nil, Keychain.get("api") == nil { Keychain.set("api", oldApi) }
        if !needsSetup { Task { await load() } }
    }

    private func localOpen() throws -> Vault {
        guard let k = Keychain.get("lkey") else {
            throw KickError(tr("Mất khoá vault trong Keychain của máy này", "The vault key is missing from this device's Keychain"))
        }
        return try Crypto.open(String(contentsOf: localFile, encoding: .utf8), k)
    }

    private func localSave(_ v: Vault) throws {
        if localExists {
            _ = try localOpen()
        } else if Keychain.get("lkey") == nil {
            Keychain.set("lkey", Data((0..<32).map { _ in UInt8.random(in: 0...255) }).base64EncodedString())
        }
        guard let k = Keychain.get("lkey") else {
            throw KickError(tr("Không lưu được khoá vault vào Keychain", "Could not save the vault key to the Keychain"))
        }
        #if os(iOS)
        let opts: Data.WritingOptions = [.atomic, .completeFileProtection]
        #else
        let opts: Data.WritingOptions = [.atomic]
        #endif
        try Data(Crypto.seal(v, k).utf8).write(to: localFile, options: opts)
    }

    func useLocal() {
        do {
            if !localExists { try localSave(Vault()) }
            vault = try localOpen()
            needsSetup = false
        } catch { self.error = error.localizedDescription }
    }

    // Bỏ server, giữ vault trên máy
    func goLocal() async {
        guard !local, !merging else { return }
        busy = true
        defer { busy = false }
        do {
            var v = try await (vault.hosts.isEmpty && vault.keys.isEmpty) ? fetch(strict: false) : vault
            if localExists { v.merge(try localOpen()) }
            try localSave(v)
            vault = try localOpen()
            History.shared.add(false, tr("Đã đăng xuất", "Signed out"), email)
            forget()
            show(tr("Vault giờ chỉ lưu trên máy này", "Vault now lives on this device only"))
        } catch { self.error = error.localizedDescription }
    }

    // Gộp vault máy lên server
    private func goCloud() async -> Bool {
        guard !merging else { return false }
        merging = true
        defer { merging = false }
        do {
            let old = try localOpen()
            if await edit({ $0.merge(old) }), !local {
                try FileManager.default.removeItem(at: localFile)
                return true
            }
            if needsMaster { return false }
        } catch { self.error = error.localizedDescription }
        History.shared.add(true, tr("Không gộp được vault, đã đăng xuất", "Could not merge the vault, signed out"), email)
        forget()
        if let v = try? localOpen() { vault = v }
        return false
    }

    func login(_ address: String) {
        do { try Keychain.set("api", cleanApi(address)) } catch {
            self.error = error.localizedDescription
            return
        }
        let url = URL(string: "\(apiBase)/api/v1/auth/google?redirect=kickterm://auth" + (isEn ? "%3Flang%3Den" : ""))!
        let s = ASWebAuthenticationSession(url: url, callbackURLScheme: "kickterm") { [weak self] cb, err in
            Task { @MainActor in self?.finishLogin(cb, err) }
        }
        s.presentationContextProvider = anchor
        authSession = s
        s.start()
    }

    private func finishLogin(_ cb: URL?, _ err: Error?) {
        authSession = nil
        if let err {
            if (err as? ASWebAuthenticationSessionError)?.code != .canceledLogin { error = err.localizedDescription }
            return
        }
        let items = cb.flatMap { URLComponents(url: $0, resolvingAgainstBaseURL: false)?.queryItems } ?? []
        func value(_ k: String) -> String? { items.first { $0.name == k }?.value }
        if let e = value("error") {
            error = e
            return
        }
        guard let token = value("token"), let mail = value("email") else {
            error = tr("Không nhận được token đăng nhập", "No sign-in token received")
            return
        }
        Keychain.set("session", token)
        Keychain.delete("vkey")
        email = mail
        UserDefaults.standard.set(mail, forKey: "email")
        try? FileManager.default.removeItem(at: cache)
        needsSetup = false
        History.shared.add(false, tr("Đã đăng nhập", "Signed in"), mail)
        Task { await load() }
    }

    // Chỉ dùng 1 lần cho vault cũ khoá bằng master password
    func unlock(_ master: String) async {
        Keychain.set("master", master)
        if await localExists ? goCloud() : edit({ _ in }) {
            Keychain.delete("master")
            needsMaster = false
            needsSetup = false
        }
    }

    // Khoá vault server cấp theo tài khoản Google
    private func vaultKey() async throws -> String {
        if let k = Keychain.get("vkey") { return k }
        let (code, d) = try await api("GET", "/vault/key")
        guard code == 200, let k = (try? JSONSerialization.jsonObject(with: d) as? [String: Any])?["key"] as? String else {
            throw KickError(tr("Server không cấp khoá vault", "Server did not issue a vault key") + " (\(code))")
        }
        Keychain.set("vkey", k)
        return k
    }

    func logout() {
        History.shared.add(false, tr("Đã đăng xuất", "Signed out"), email)
        sessions.values.forEach { $0.close() }
        sessions = [:]
        vault = Vault()
        forget()
        if localExists { Task { await load() } }
    }

    private func forget() {
        Keychain.delete("session")
        Keychain.delete("master")
        Keychain.delete("vkey")
        UserDefaults.standard.removeObject(forKey: "email")
        try? FileManager.default.removeItem(at: cache)
        email = ""
        migrate = false
        needsMaster = false
        needsSetup = !localExists
    }

    func load() async {
        if !local, localExists {
            _ = await goCloud()
            return
        }
        do {
            vault = try await local ? localOpen() : fetch(strict: false)
            if migrate { await edit { _ in } }
        } catch { self.error = error.localizedDescription }
    }

    // pull → sửa → push. ponytail: ai ghi sau thắng, cần merge thì thêm ETag
    @discardableResult
    func edit(_ change: (inout Vault) throws -> Void) async -> Bool {
        busy = true
        defer { busy = false }
        do {
            let here = local
            var v = try await here ? localOpen() : fetch(strict: true)
            try change(&v)
            if here {
                try localSave(v)
                vault = v
                return true
            }
            let snapshot = v
            let pass = try await vaultKey()
            let text = try await Task.detached { try Crypto.seal(snapshot, pass) }.value
            try text.write(to: cache, atomically: true, encoding: .utf8)
            _ = try await api("PUT", "/vault", Data(text.utf8))
            vault = snapshot
            if migrate {
                migrate = false
                Keychain.delete("master")
            }
            return true
        } catch {
            self.error = error.localizedDescription
            return false
        }
    }

    private func fetch(strict: Bool) async throws -> Vault {
        let pass = try await vaultKey()
        var text: String?
        do {
            let (code, d) = try await api("GET", "/vault")
            if code == 200 {
                text = String(decoding: d, as: UTF8.self)
                try? text?.write(to: cache, atomically: true, encoding: .utf8)
            }
        } catch {
            if strict { throw error }
            toast = tr("Offline, đang dùng bản lưu trên máy", "Offline, using the local copy")
            text = try? String(contentsOf: cache, encoding: .utf8)
        }
        guard let t = text else { return Vault() }
        if let v = try? await Task.detached(operation: { try Crypto.open(t, pass) }).value { return v }
        guard let m = Keychain.get("master") else {
            needsMaster = true
            needsSetup = true
            throw KickError(tr("Vault cũ khoá bằng master password, nhập một lần để chuyển", "Old vault is locked with a master password, enter it once to migrate"))
        }
        guard let v = try? await Task.detached(operation: { try Crypto.open(t, m) }).value else {
            Keychain.delete("master")
            throw KickError(tr("Sai master password", "Wrong master password"))
        }
        migrate = true
        return v
    }

    private func api(_ method: String, _ path: String, _ body: Data? = nil) async throws -> (Int, Data) {
        guard let token = Keychain.get("session") else { throw KickError(tr("Chưa đăng nhập", "Not signed in")) }
        var r = URLRequest(url: URL(string: apiBase + "/api/v1" + path)!, timeoutInterval: 120)
        r.httpMethod = method
        r.httpBody = body
        r.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        r.setValue("application/json", forHTTPHeaderField: "Content-Type")
        r.setValue(isEn ? "en" : "vi", forHTTPHeaderField: "Accept-Language")
        let (d, res) = try await URLSession.shared.data(for: r)
        let code = (res as? HTTPURLResponse)?.statusCode ?? 0
        if code == 401 {
            Keychain.delete("session")
            email = ""
            needsSetup = true
            throw KickError(tr("Phiên đăng nhập hết hạn, đăng nhập lại", "Session expired, sign in again"))
        }
        guard code == 200 || code == 404 else {
            let msg = (try? JSONSerialization.jsonObject(with: d) as? [String: Any])?["error"] as? String
            throw KickError(msg ?? tr("Server lỗi", "Server error") + " \(code)")
        }
        return (code, d)
    }

    func saveServer(_ s: Server, replacing old: String?) async -> Bool {
        let ok = await edit { v in
            v.hosts.removeAll { $0.name == s.name || $0.name == old }
            v.hosts.append(s)
        }
        if ok { History.shared.add(false, tr("Đã lưu máy chủ", "Host saved"), s.name) }
        return ok
    }

    func deleteServer(_ name: String) async {
        close(name)
        if await edit({ v in v.hosts.removeAll { $0.name == name } }) { History.shared.add(false, tr("Đã xoá máy chủ", "Host deleted"), name) }
    }

    func deleteKey(_ name: String) async {
        if await edit({ v in v.keys.removeAll { $0.name == name } }) { History.shared.add(false, tr("Đã xoá khoá", "Key deleted"), name) }
    }

    func saveKey(_ name: String, pub: String, pem: String?, isNew: Bool) async -> VaultKey? {
        let k: VaultKey
        do {
            if isNew, vault.keys.contains(where: { $0.name == name }) { throw KickError(tr("Đã có khoá tên này", "A key with this name already exists")) }
            k = try pem.map { try KeyFormat.importing(name, pub, $0) } ?? KeyFormat.make(name)
        } catch {
            self.error = error.localizedDescription
            return nil
        }
        let ok = await edit { v in
            if let i = v.keys.firstIndex(where: { $0.name == name }) { v.keys[i] = k } else { v.keys.append(k) }
        }
        if ok {
            show(tr("Đã lưu khoá", "Key saved"))
            History.shared.add(false, tr("Đã lưu khoá", "Key saved"), name)
        }
        return ok ? k : nil
    }

    func pushKey(_ k: VaultKey, to s: Server) async {
        busy = true
        defer { busy = false }
        do {
            let c = try await connectSSH(s, vault.keys.first { $0.name == s.key })
            let pub = k.publicKey
            _ = try await c.executeCommand("mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys && (grep -qxF '\(pub)' ~/.ssh/authorized_keys || echo '\(pub)' >> ~/.ssh/authorized_keys)")
            try? await c.close()
            if await edit({ v in
                if let i = v.hosts.firstIndex(where: { $0.name == s.name }) { v.hosts[i].key = k.name }
            }) { show(tr("\(s.name) giờ đăng nhập bằng khoá \(k.name)", "\(s.name) now signs in with key \(k.name)")) }
        } catch {
            self.error = error.localizedDescription
        }
    }

    func show(_ msg: String) {
        toast = msg
        Task {
            try? await Task.sleep(nanoseconds: 2_500_000_000)
            if toast == msg { toast = nil }
        }
    }

    func open(_ s: Server) {
        if let x = sessions[s.name], !x.ended, !x.failed { return }
        let x = Session(server: s, key: vault.keys.first { $0.name == s.key })
        sessions[s.name] = x
    }

    func trust(_ s: Server) {
        do { try HostCheck.trust(s) } catch {
            self.error = error.localizedDescription
            return
        }
        History.shared.add(false, tr("Đã tin khoá mới của máy chủ", "Trusted the new host key"), s.name)
        open(s)
    }

    func close(_ name: String) {
        sessions[name]?.close()
        sessions[name] = nil
    }

    func wake() {
        #if os(iOS)
        if bgTask != .invalid {
            UIApplication.shared.endBackgroundTask(bgTask)
            bgTask = .invalid
        }
        #endif
        sessions.values.forEach { $0.wake() }
    }

    #if os(iOS)
    private var bgTask: UIBackgroundTaskIdentifier = .invalid

    // iOS cho chạy nền thêm ~30s; sau đó mất socket thì tmux vẫn giữ code, mở app là nối lại
    func background() {
        guard !sessions.isEmpty, bgTask == .invalid else { return }
        bgTask = UIApplication.shared.beginBackgroundTask { [weak self] in
            guard let self else { return }
            UIApplication.shared.endBackgroundTask(self.bgTask)
            self.bgTask = .invalid
        }
    }
    #endif
}

@MainActor
final class AuthAnchor: NSObject, ASWebAuthenticationPresentationContextProviding {
    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        #if os(iOS)
        return UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first ?? ASPresentationAnchor()
        #else
        return NSApplication.shared.keyWindow ?? ASPresentationAnchor()
        #endif
    }
}
