import Foundation
import CryptoKit
import Citadel
import NIOCore
import NIOSSH
import SwiftTerm
#if os(iOS)
import UIKit
#else
import AppKit
#endif

let tmuxBoot = #" command -v tmux >/dev/null || for p in apt-get dnf yum apk; do command -v $p >/dev/null && { $p install -y tmux || sudo -n $p install -y tmux; } >/dev/null 2>&1 && break; done; command -v tmux >/dev/null && exec tmux -u new -A -s kick \; set -g mouse on \; set -g history-limit 50000 \; set -sg escape-time 10"# + "\n"

func connectSSH(_ s: Server, _ key: VaultKey?) async throws -> SSHClient {
    let auth: SSHAuthenticationMethod = try key.map { .ed25519(username: s.user, privateKey: try KeyFormat.parse($0.privateKey)) }
        ?? .passwordBased(username: s.user, password: s.password)
    let check = HostCheck(s)
    do {
        return try await SSHClient.connect(host: s.host, port: s.port, authenticationMethod: auth,
                                           hostKeyValidator: .custom(check), reconnect: .never, connectTimeout: .seconds(15))
    } catch {
        throw HostCheck.changed(s) ?? error
    }
}

struct HostKeyChanged: LocalizedError {
    let print: String
    var errorDescription: String? { tr("Khoá máy chủ đã đổi, đã chặn kết nối", "Host key changed, connection blocked") + " (\(print))" }
}

// Lần đầu thì nhớ, sau đó phải đúng khoá cũ
final class HostCheck: NIOSSHClientServerAuthenticationDelegate, Sendable {
    private static let file = dataDir.appendingPathComponent("known_hosts")
    private static let lock = NSLock()
    nonisolated(unsafe) private static var refused: [String: String] = [:]
    private let tag: String

    init(_ s: Server) {
        tag = Self.tag(s)
        Self.lock.lock()
        Self.refused[tag] = nil
        Self.lock.unlock()
    }

    private static func tag(_ s: Server) -> String {
        let h = s.host.lowercased()
        return s.port == 22 ? h : "[\(h)]:\(s.port)"
    }

    private static func lines() throws -> [String] {
        guard FileManager.default.fileExists(atPath: file.path) else { return [] }
        return try String(contentsOf: file, encoding: .utf8).split(separator: "\n").map(String.init)
    }

    private static func save(_ l: [String]) throws {
        try Data((l.joined(separator: "\n") + "\n").utf8).write(to: file, options: .atomic)
    }

    func validateHostKey(hostKey: NIOSSHPublicKey, validationCompletePromise done: EventLoopPromise<Void>) {
        let line = tag + " " + String(openSSHPublicKey: hostKey)
        Self.lock.lock()
        defer { Self.lock.unlock() }
        do {
            let all = try Self.lines()
            let old = all.filter { $0.hasPrefix(tag + " ") }
            if old.isEmpty { try Self.save(all + [line]) }
            Self.refused[tag] = old.isEmpty || old.contains(line) ? nil : line
            if Self.refused[tag] == nil { done.succeed(()) } else { done.fail(HostKeyChanged(print: "")) }
        } catch {
            done.fail(error)
        }
    }

    static func changed(_ s: Server) -> HostKeyChanged? {
        lock.lock()
        defer { lock.unlock() }
        guard let b64 = refused[tag(s)]?.components(separatedBy: " ").last, let blob = Data(base64Encoded: b64) else { return nil }
        return HostKeyChanged(print: "SHA256:" + Data(SHA256.hash(data: blob)).base64EncodedString().replacingOccurrences(of: "=", with: ""))
    }

    static func trust(_ s: Server) throws {
        lock.lock()
        defer { lock.unlock() }
        let t = tag(s)
        guard let line = refused[t] else { return }
        try save(lines().filter { !$0.hasPrefix(t + " ") } + [line])
        refused[t] = nil
    }
}

final class TermBridge: TerminalViewDelegate {
    var onSend: (ArraySlice<UInt8>) -> Void = { _ in }
    var onSize: (Int, Int) -> Void = { _, _ in }
    func sizeChanged(source: TerminalView, newCols: Int, newRows: Int) { onSize(newCols, newRows) }
    func setTerminalTitle(source: TerminalView, title: String) {}
    func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}
    func send(source: TerminalView, data: ArraySlice<UInt8>) { onSend(data) }
    func scrolled(source: TerminalView, position: Double) {}
    func requestOpenLink(source: TerminalView, link: String, params: [String: String]) {
        guard let u = URL(string: link), ["http", "https"].contains(u.scheme?.lowercased()) else { return }
        #if os(iOS)
        UIApplication.shared.open(u)
        #else
        NSWorkspace.shared.open(u)
        #endif
    }
    func bell(source: TerminalView) {}
    func clipboardCopy(source: TerminalView, content: Data) { copyText(String(decoding: content, as: UTF8.self)) }
    func clipboardRead(source: TerminalView) -> Data? { nil }
    func iTermContent(source: TerminalView, content: ArraySlice<UInt8>) {}
    func rangeChanged(source: TerminalView, startY: Int, endY: Int) {}
}

func copyText(_ s: String) {
    #if os(iOS)
    UIPasteboard.general.string = s
    #else
    NSPasteboard.general.clearContents()
    NSPasteboard.general.setString(s, forType: .string)
    #endif
}

// Một phiên SSH: tự nối lại mãi (trừ khi bấm Ngắt), tmux giữ code chạy trên VPS
@MainActor
final class Session: ObservableObject {
    let server: Server
    let key: VaultKey?
    #if os(iOS)
    let view: TerminalView
    #else
    let view: MouseTerminalView
    #endif
    private let bridge = TermBridge()
    @Published var status = tr("Đang kết nối...", "Connecting...")
    @Published var ended = false
    @Published var failed = false
    @Published var blocked: String?
    private var client: SSHClient?
    private var writer: TTYStdinWriter?
    private var userClosed = false
    private var connectedOnce = false
    private var up = false
    private var nudge = false
    private var lastPong = Date.distantPast

    init(server: Server, key: VaultKey?) {
        self.server = server
        self.key = key
        view = .init(frame: CGRect(x: 0, y: 0, width: 800, height: 500), font: .monospacedSystemFont(ofSize: 13, weight: .regular))
        view.nativeBackgroundColor = Theme.termBg
        view.nativeForegroundColor = Theme.termFg
        view.caretColor = Theme.accentNative
        view.selectedTextBackgroundColor = Theme.accentNative
        view.terminalDelegate = bridge
        bridge.onSend = { [weak self] data in self?.write(Array(data)) }
        bridge.onSize = { [weak self] c, r in
            guard let w = self?.writer else { return }
            Task { try? await w.changeSize(cols: c, rows: r, pixelWidth: 0, pixelHeight: 0) }
        }
        Task { await loop() }
    }

    func focus() {
        #if os(iOS)
        _ = view.becomeFirstResponder()
        #else
        view.window?.makeFirstResponder(view)
        #endif
    }

    func write(_ bytes: [UInt8]) {
        guard let w = writer else { return }
        Task { try? await w.write(ByteBuffer(bytes: bytes)) }
    }

    func close() {
        userClosed = true
        ended = true
        Task { try? await client?.close() }
    }

    // App quay lại foreground: nối lại ngay, không đợi backoff
    func wake() {
        if client?.isConnected == true {
            Task { if await !ping() { try? await client?.close() } }
        } else {
            nudge = true
        }
    }

    private func loop() async {
        var wait = 1
        while !userClosed {
            var on = server.name
            do {
                try await runOnce()
                try? await Task.sleep(nanoseconds: 300_000_000)
                if client?.isConnected == true { break }
            } catch {
                on += " · " + error.localizedDescription
                let changed = error as? HostKeyChanged
                if !connectedOnce || changed != nil {
                    blocked = changed?.print
                    up = false
                    History.shared.add(true, tr("Không kết nối được", "Could not connect"), on)
                    failed = true
                    status = error.localizedDescription
                    return
                }
            }
            if userClosed { break }
            if up {
                up = false
                History.shared.add(true, tr("Mất kết nối", "Connection lost"), on)
            }
            status = tr("Mất kết nối, đang nối lại...", "Connection lost, reconnecting...")
            for _ in 0..<(wait * 4) where !nudge && !userClosed {
                try? await Task.sleep(nanoseconds: 250_000_000)
            }
            nudge = false
            wait = min(wait * 2, 20)
        }
        try? await client?.close()
        ended = true
        if up {
            up = false
            History.shared.add(false, tr("Đã ngắt", "Disconnected"), server.name)
        }
    }

    private func runOnce() async throws {
        status = tr("Đang kết nối...", "Connecting...")
        let c = try await connectSSH(server, key)
        client = c
        connectedOnce = true
        let t = view.getTerminal()
        let pty = SSHChannelRequestEvent.PseudoTerminalRequest(
            wantReply: true, term: "xterm-256color",
            terminalCharacterWidth: t.cols, terminalRowHeight: t.rows,
            terminalPixelWidth: 0, terminalPixelHeight: 0,
            terminalModes: SSHTerminalModes([.ECHO: 1]))
        let pinger = Task { await keepAlive(c) }
        defer { pinger.cancel(); writer = nil }
        try await c.withPTY(pty) { inbound, outbound in
            await MainActor.run {
                self.writer = outbound
                self.status = ""
                self.up = true
                History.shared.add(false, tr("Đã kết nối", "Connected"), self.server.name)
            }
            if self.server.tmux { try await outbound.write(ByteBuffer(string: tmuxBoot)) }
            for try await chunk in inbound {
                switch chunk {
                case .stdout(let b), .stderr(let b):
                    let bytes = [UInt8](b.readableBytesView)
                    #if os(iOS)
                    await MainActor.run { self.view.feed(byteArray: bytes[...]) }
                    #else
                    await MainActor.run { self.view.show(bytes) }
                    #endif
                default:
                    break
                }
            }
        }
    }

    // SSH ping mỗi 20s, treo quá 8s là coi như đứt → đóng để nối lại
    private func keepAlive(_ c: SSHClient) async {
        while !Task.isCancelled {
            try? await Task.sleep(nanoseconds: 20_000_000_000)
            if Task.isCancelled { return }
            if await !ping() {
                try? await c.close()
                return
            }
        }
    }

    private func ping() async -> Bool {
        guard let c = client else { return false }
        let sent = Date()
        Task { if (try? await c.executeCommand("true")) != nil { self.lastPong = Date() } }
        for _ in 0..<32 {
            if lastPong >= sent { return true }
            try? await Task.sleep(nanoseconds: 250_000_000)
        }
        return false
    }
}
