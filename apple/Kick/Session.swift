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
    // ponytail: nhận mọi host key như Termius mặc định
    return try await SSHClient.connect(host: s.host, port: s.port, authenticationMethod: auth,
                                       hostKeyValidator: .acceptAnything(), reconnect: .never, connectTimeout: .seconds(15))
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
        guard let u = URL(string: link) else { return }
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
    let view: TerminalView
    let ai = Agent()
    private let bridge = TermBridge()
    @Published var status = tr("Đang kết nối...", "Connecting...")
    @Published var ended = false
    @Published var failed = false
    private var client: SSHClient?
    private var writer: TTYStdinWriter?
    private var userClosed = false
    private var connectedOnce = false
    private var nudge = false
    private var lastPong = Date.distantPast

    init(server: Server, key: VaultKey?) {
        self.server = server
        self.key = key
        view = TerminalView(frame: CGRect(x: 0, y: 0, width: 800, height: 500), font: .monospacedSystemFont(ofSize: 13, weight: .regular))
        view.nativeBackgroundColor = Theme.termBg
        view.nativeForegroundColor = Theme.termFg
        view.caretColor = Theme.accentNative
        view.terminalDelegate = bridge
        bridge.onSend = { [weak self] data in self?.write(Array(data)) }
        bridge.onSize = { [weak self] c, r in
            guard let w = self?.writer else { return }
            Task { try? await w.changeSize(cols: c, rows: r, pixelWidth: 0, pixelHeight: 0) }
        }
        ai.session = self
        Task { await loop() }
    }

    func screen() -> String {
        let t = view.getTerminal()
        return (0..<t.rows).map { t.getLine(row: $0)?.translateToString(trimRight: true) ?? "" }.joined(separator: "\n").trimmed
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

    func type(_ text: String) { write(Array(text.utf8)) }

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
            do {
                try await runOnce()
                try? await Task.sleep(nanoseconds: 300_000_000)
                if client?.isConnected == true { break }
            } catch {
                if !connectedOnce {
                    failed = true
                    status = error.localizedDescription
                    return
                }
            }
            if userClosed { break }
            status = tr("Mất kết nối, đang nối lại...", "Connection lost, reconnecting...")
            for _ in 0..<(wait * 4) where !nudge && !userClosed {
                try? await Task.sleep(nanoseconds: 250_000_000)
            }
            nudge = false
            wait = min(wait * 2, 20)
        }
        try? await client?.close()
        ended = true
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
            }
            if self.server.tmux { try await outbound.write(ByteBuffer(string: tmuxBoot)) }
            for try await chunk in inbound {
                switch chunk {
                case .stdout(let b), .stderr(let b):
                    let bytes = [UInt8](b.readableBytesView)
                    await MainActor.run {
                        self.view.feed(byteArray: bytes[...])
                        if self.ai.running { self.ai.check(self.screen()) }
                    }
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
