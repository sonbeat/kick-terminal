import Foundation
import CryptoKit
import CommonCrypto
import Security

let defaultLang = Locale.preferredLanguages.first?.hasPrefix("vi") == false ? "en" : "vi"
var isEn: Bool { (UserDefaults.standard.string(forKey: "lang") ?? defaultLang) == "en" }
func tr(_ vi: String, _ en: String) -> String { isEn ? en : vi }

let dataDir: URL = {
    let d = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("KICK")
    try? FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
    return d
}()

extension StringProtocol {
    var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
}

struct KickError: LocalizedError {
    let msg: String
    init(_ m: String) { msg = m }
    var errorDescription: String? { msg }
}

struct Server: Codable, Identifiable, Hashable {
    var name: String
    var host: String
    var port: Int
    var user: String
    var password = ""
    var key = ""
    var tmux = true
    var id: String { name }
}

struct VaultKey: Codable, Identifiable, Hashable {
    var name: String
    var privateKey: String
    var publicKey: String
    var id: String { name }
}

struct Vault: Codable {
    var hosts: [Server] = []
    var keys: [VaultKey] = []
    var openrouterKey = ""
    var model = ""

    // trùng tên thì giữ cả hai
    mutating func merge(_ old: Vault) {
        var names: [String: String] = [:]
        for var k in old.keys {
            let was = k.name
            if !keys.contains(where: { $0.name == was && $0.privateKey == k.privateKey }) {
                k.name = Vault.spare(was, keys.map { $0.name })
                keys.append(k)
            }
            names[was] = k.name
        }
        for var h in old.hosts {
            h.key = names[h.key] ?? h.key
            if !hosts.contains(h) {
                h.name = Vault.spare(h.name, hosts.map { $0.name })
                hosts.append(h)
            }
        }
        if openrouterKey.isEmpty {
            openrouterKey = old.openrouterKey
            model = old.model
        }
    }

    private static func spare(_ name: String, _ used: [String]) -> String {
        var n = name
        var i = 2
        while used.contains(n) {
            n = "\(name)-\(i)"
            i += 1
        }
        return n
    }
}

// Cùng định dạng với kick CLI (Rust): PBKDF2-SHA256 600k + AES-256-GCM, data = nonce|ct|tag
enum Crypto {
    static let iter = 1_000
    struct Envelope: Codable { var v: Int; var salt: String; var iter: Int; var data: String }

    static func derive(_ pass: String, _ salt: Data, _ iter: Int) -> SymmetricKey {
        var out = [UInt8](repeating: 0, count: 32)
        let pw = Array(pass.utf8).map { CChar(bitPattern: $0) }
        let s = [UInt8](salt)
        _ = CCKeyDerivationPBKDF(CCPBKDFAlgorithm(kCCPBKDF2), pw, pw.count, s, s.count,
                                 CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA256), UInt32(iter), &out, out.count)
        return SymmetricKey(data: out)
    }

    static func seal(_ v: Vault, _ pass: String) throws -> String {
        let salt = Data((0..<16).map { _ in UInt8.random(in: 0...255) })
        let box = try AES.GCM.seal(JSONEncoder().encode(v), using: derive(pass, salt, iter))
        let env = Envelope(v: 1, salt: salt.base64EncodedString(), iter: iter, data: box.combined!.base64EncodedString())
        return String(decoding: try JSONEncoder().encode(env), as: UTF8.self)
    }

    static func open(_ text: String, _ pass: String) throws -> Vault {
        let e = try JSONDecoder().decode(Envelope.self, from: Data(text.utf8))
        guard let salt = Data(base64Encoded: e.salt), let data = Data(base64Encoded: e.data) else { throw KickError(tr("Vault hỏng", "Vault is corrupted")) }
        let plain: Data
        do { plain = try AES.GCM.open(AES.GCM.SealedBox(combined: data), using: derive(pass, salt, e.iter)) }
        catch { throw KickError(tr("Sai khoá vault", "Wrong vault key")) }
        return try JSONDecoder().decode(Vault.self, from: plain)
    }
}

enum Keychain {
    static func base(_ k: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "kick-terminal", kSecAttrAccount as String: k]
    }

    static func get(_ k: String) -> String? {
        var q = base(k)
        q[kSecReturnData as String] = true
        var out: AnyObject?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let d = out as? Data else { return nil }
        return String(decoding: d, as: UTF8.self)
    }

    static func delete(_ k: String) { SecItemDelete(base(k) as CFDictionary) }

    static func set(_ k: String, _ v: String) {
        SecItemDelete(base(k) as CFDictionary)
        var q = base(k)
        q[kSecValueData as String] = Data(v.utf8)
        q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlock
        SecItemAdd(q as CFDictionary, nil)
    }
}

// OpenSSH private key ed25519 (không passphrase), đọc/ghi được với ssh-keygen và kick CLI
enum KeyFormat {
    struct Reader {
        var b: [UInt8]
        var i = 0
        mutating func take(_ n: Int) throws -> [UInt8] {
            guard n >= 0, i + n <= b.count else { throw KickError(tr("Khoá lỗi", "Invalid key")) }
            defer { i += n }
            return Array(b[i..<i + n])
        }
        mutating func u32() throws -> Int { try take(4).reduce(0) { $0 << 8 | Int($1) } }
        mutating func string() throws -> [UInt8] { try take(u32()) }
    }

    static func parse(_ pem: String) throws -> Curve25519.Signing.PrivateKey {
        let b64 = pem.components(separatedBy: .newlines)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && !$0.hasPrefix("-----") }
            .joined()
        guard let d = Data(base64Encoded: b64) else { throw KickError(tr("Khoá không phải định dạng OpenSSH", "Key is not in OpenSSH format")) }
        var r = Reader(b: [UInt8](d))
        guard try r.take(15) == Array("openssh-key-v1\0".utf8) else { throw KickError(tr("Khoá không phải định dạng OpenSSH", "Key is not in OpenSSH format")) }
        guard try r.string() == Array("none".utf8) else { throw KickError(tr("Khoá có passphrase, bỏ passphrase rồi nhập lại", "Key has a passphrase, remove it and import again")) }
        _ = try r.string(); _ = try r.string(); _ = try r.u32(); _ = try r.string()
        var p = Reader(b: try r.string())
        _ = try p.u32(); _ = try p.u32()
        guard try p.string() == Array("ssh-ed25519".utf8) else { throw KickError(tr("App chỉ dùng khoá ed25519 (khoá RSA dùng kick CLI)", "The app only uses ed25519 keys (use kick CLI for RSA)")) }
        _ = try p.string()
        let priv = try p.string()
        guard priv.count == 64 else { throw KickError(tr("Khoá lỗi", "Invalid key")) }
        return try Curve25519.Signing.PrivateKey(rawRepresentation: priv[0..<32])
    }

    static func publicLine(_ k: Curve25519.Signing.PrivateKey, comment: String) -> String {
        var blob = Data()
        blob.str(Data("ssh-ed25519".utf8))
        blob.str(k.publicKey.rawRepresentation)
        return "ssh-ed25519 \(blob.base64EncodedString()) \(comment)"
    }

    static func pem(_ k: Curve25519.Signing.PrivateKey, comment: String) -> String {
        let pub = k.publicKey.rawRepresentation
        var blob = Data()
        blob.str(Data("ssh-ed25519".utf8))
        blob.str(pub)
        var p = Data()
        let check = Int(UInt32.random(in: .min ... .max))
        p.u32(check); p.u32(check)
        p.str(Data("ssh-ed25519".utf8))
        p.str(pub)
        p.str(k.rawRepresentation + pub)
        p.str(Data(comment.utf8))
        var pad: UInt8 = 1
        while p.count % 8 != 0 { p.append(pad); pad += 1 }
        var o = Data("openssh-key-v1\0".utf8)
        o.str(Data("none".utf8)); o.str(Data("none".utf8)); o.str(Data()); o.u32(1)
        o.str(blob); o.str(p)
        let s = Array(o.base64EncodedString())
        let lines = stride(from: 0, to: s.count, by: 70).map { String(s[$0..<min($0 + 70, s.count)]) }
        return "-----BEGIN OPENSSH PRIVATE KEY-----\n" + lines.joined(separator: "\n") + "\n-----END OPENSSH PRIVATE KEY-----\n"
    }

    static func make(_ name: String) -> VaultKey {
        let k = Curve25519.Signing.PrivateKey()
        return VaultKey(name: name, privateKey: pem(k, comment: "kick-\(name)"), publicKey: publicLine(k, comment: "kick-\(name)"))
    }

    static func importing(_ name: String, _ pub: String, _ pem: String) throws -> VaultKey {
        let k = try parse(pem)
        var line = publicLine(k, comment: "kick-\(name)")
        let own = pub.trimmingCharacters(in: .whitespacesAndNewlines)
        if !own.isEmpty {
            guard own.split(separator: " ").prefix(2) == line.split(separator: " ").prefix(2) else { throw KickError(tr("Khoá công khai không khớp khoá riêng", "Public key does not match the private key")) }
            line = own
        }
        // dòng này được ghép vào lệnh shell
        line.removeAll { $0 == "'" || $0.isNewline }
        return VaultKey(name: name, privateKey: pem.trimmingCharacters(in: .whitespacesAndNewlines) + "\n", publicKey: line)
    }
}

extension Data {
    mutating func u32(_ v: Int) { append(contentsOf: [UInt8(v >> 24 & 255), UInt8(v >> 16 & 255), UInt8(v >> 8 & 255), UInt8(v & 255)]) }
    mutating func str(_ d: Data) { u32(d.count); append(d) }
}
