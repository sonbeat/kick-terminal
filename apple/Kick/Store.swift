import Foundation
import AuthenticationServices
import Citadel
#if os(iOS)
import UIKit
#else
import AppKit
#endif

let apiBase = "https://terminal.kick.vn"
let defaultModel = "anthropic/claude-sonnet-5.5"

@MainActor
final class Store: ObservableObject {
    @Published var vault = Vault()
    @Published var sessions: [String: Session] = [:]
    @Published var error: String?
    @Published var toast: String?
    @Published var busy = false
    @Published var email = UserDefaults.standard.string(forKey: "email") ?? ""
    @Published var needsSetup = Keychain.get("session") == nil
    @Published var needsMaster = false
    private var migrate = false

    private let anchor = AuthAnchor()
    private var authSession: ASWebAuthenticationSession?

    private var cache: URL {
        let d = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("KICK")
        try? FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
        return d.appendingPathComponent("vault.kick")
    }

    init() {
        if !needsSetup { Task { await load() } }
    }

    func login() {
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
        Task { await load() }
    }

    // Chỉ dùng 1 lần cho vault cũ khoá bằng master password
    func unlock(_ master: String) async {
        Keychain.set("master", master)
        if await edit({ _ in }) {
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
        sessions.values.forEach { $0.close() }
        sessions = [:]
        Keychain.delete("session")
        Keychain.delete("master")
        Keychain.delete("vkey")
        UserDefaults.standard.removeObject(forKey: "email")
        try? FileManager.default.removeItem(at: cache)
        email = ""
        vault = Vault()
        needsSetup = true
    }

    func load() async {
        do {
            vault = try await fetch(strict: false)
            if migrate { await edit { _ in } }
        } catch { self.error = error.localizedDescription }
    }

    // pull → sửa → push. ponytail: ai ghi sau thắng, cần merge thì thêm ETag
    @discardableResult
    func edit(_ change: (inout Vault) throws -> Void) async -> Bool {
        busy = true
        defer { busy = false }
        do {
            var v = try await fetch(strict: true)
            try change(&v)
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
        let v = try await Task.detached { try Crypto.open(t, m) }.value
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

    func chat(_ msgs: [[String: String]]) async throws -> String {
        guard !vault.openrouterKey.isEmpty else { throw KickError(tr("Chưa có OpenRouter key, thêm trong Cài đặt", "No OpenRouter key, add one in Settings")) }
        var r = URLRequest(url: URL(string: "https://openrouter.ai/api/v1/chat/completions")!, timeoutInterval: 120)
        r.httpMethod = "POST"
        r.setValue("Bearer \(vault.openrouterKey)", forHTTPHeaderField: "Authorization")
        r.setValue("application/json", forHTTPHeaderField: "Content-Type")
        let body: [String: Any] = [
            "model": vault.model.isEmpty ? defaultModel : vault.model,
            "messages": msgs,
        ]
        r.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (d, _) = try await URLSession.shared.data(for: r)
        let j = try? JSONSerialization.jsonObject(with: d) as? [String: Any]
        guard let text = ((j?["choices"] as? [[String: Any]])?.first?["message"] as? [String: Any])?["content"] as? String else {
            throw KickError(tr("AI lỗi: ", "AI error: ") + String(decoding: d.prefix(300), as: UTF8.self))
        }
        return text
    }

    func saveAI(key: String, model: String) async -> Bool {
        let ok = await edit { v in
            if !key.isEmpty { v.openrouterKey = key }
            v.model = model.isEmpty ? defaultModel : model
        }
        if ok { show(tr("Đã lưu", "Saved")) }
        return ok
    }

    func saveServer(_ s: Server, replacing old: String?) async -> Bool {
        await edit { v in
            v.hosts.removeAll { $0.name == s.name || $0.name == old }
            v.hosts.append(s)
        }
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
        if ok { show(tr("Đã lưu khoá", "Key saved")) }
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
        x.ai.store = self
        sessions[s.name] = x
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
