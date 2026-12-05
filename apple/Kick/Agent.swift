import Foundation

let agentSystem = """
You operate a Linux server through the user's SSH terminal, step by step. \
Each turn: one short sentence saying what you do, then exactly ONE ```bash``` block with a command that runs as-is. \
Commands must be non-interactive (apt-get -y, DEBIAN_FRONTEND=noninteractive, --no-pager; never vim, nano, less, top, watch); chain with && when needed. \
After each command you get the exit code and the terminal screen (ignore the [kick#N:code] markers). \
Check the OS first when it matters. If you don't know how to install something, read its website or GitHub README with curl, or ask the user. \
When the task is done, or the user must decide something, reply without a code block. Reply in the user's language, very short.
"""

let recipes: [(name: String, cmd: String, note: String)] = [
    ("Litepod", "curl -fsSL https://litepod.sh/install.sh | bash", "needs 1 CPU, 800 MB RAM minimum; at the end show the panel URL"),
    ("Coolify", "curl -fsSL https://cdn.coollabs.io/coolify/install.sh | sudo bash", "needs 2 CPU, 2 GB RAM, 10 GB disk; at the end show the panel URL (port 8000)"),
    ("Dokploy", "curl -sSL https://dokploy.com/install.sh | sh", "run as root on a non-container Linux; ports 80, 443, 3000 must be free; at the end show the panel URL (port 3000)"),
    ("Claude Code", "curl -fsSL https://claude.ai/install.sh | bash", "afterwards make sure ~/.local/bin is in PATH, then tell the user to run `claude` to sign in"),
    ("OpenClaw", "curl -fsSL https://openclaw.ai/install.sh | bash -s -- --no-onboard", "afterwards tell the user to run `openclaw onboard --install-daemon` to finish setup"),
]

func recipe(_ i: Int) -> String {
    let r = recipes[i]
    return isEn
        ? "Install \(r.name) for me. Official installer: `\(r.cmd)`. Notes: \(r.note)."
        : "Cài \(r.name) giúp tôi. Lệnh cài chính thức: `\(r.cmd)`. Lưu ý (trả lời tiếng Việt): \(r.note)."
}

extension StringProtocol {
    var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
}

@MainActor
final class Agent: ObservableObject {
    @Published var open = false
    @Published var msgs: [[String: String]] = []
    @Published var note = ""
    @Published var err = false
    @Published var cmd: String?
    @Published var running = false
    @Published var busy = false
    weak var session: Session?
    weak var store: Store?
    private var step = 0
    private var task: Task<Void, Never>?

    var idle: Bool { !busy && !running }

    func say(_ text: String) {
        guard idle, let s = session else { return }
        if msgs.isEmpty { msgs.append(["role": "system", "content": agentSystem]) }
        msgs.append(["role": "user", "content": "\(text)\n\nTerminal:\n```\n\(s.screen())\n```"])
        think()
    }

    func run() {
        guard let c = cmd, let s = session else { return }
        guard s.status.isEmpty, !s.ended else {
            note = tr("Chưa kết nối", "Not connected")
            err = true
            return
        }
        cmd = nil
        // tránh khớp mốc cũ của tmux
        step = Int.random(in: 100_000...999_999)
        running = true
        s.type(Agent.line(c, step))
    }

    func check(_ screen: String) {
        guard running, let code = Agent.exitCode(screen, step) else { return }
        running = false
        msgs.append(["role": "user", "content": "exit \(code)\n```\n\(screen)\n```"])
        think()
    }

    func stop() {
        session?.type("\u{3}")
        running = false
        err = false
        note = tr("Đã dừng", "Stopped")
    }

    func close() {
        task?.cancel()
        open = false
        msgs = []
        note = ""
        err = false
        cmd = nil
        running = false
        busy = false
        session?.focus()
    }

    private func think() {
        cmd = nil
        note = ""
        err = false
        busy = true
        let m = msgs
        task = Task {
            do {
                guard let store else { return }
                let a = try await store.chat(m)
                if Task.isCancelled { return }
                let p = Agent.parse(a)
                note = p.0
                cmd = p.1
                msgs.append(["role": "assistant", "content": a])
            } catch {
                if Task.isCancelled { return }
                note = error.localizedDescription
                err = true
            }
            busy = false
        }
    }

    nonisolated static func line(_ c: String, _ step: Int) -> String {
        let body = c.contains("\n") ? "{\n\(c)\n}" : c
        return "\u{15}\(body); echo \"[kick#\(step):$?]\"\r".replacingOccurrences(of: "\n", with: "\r")
    }

    nonisolated static func parse(_ a: String) -> (String, String?) {
        guard let r = a.range(of: "```") else { return (a.trimmed, nil) }
        let rest = a[r.upperBound...]
        let body = rest.firstIndex(of: "\n").map { rest[rest.index(after: $0)...] } ?? ""
        let end = body.range(of: "```")
        let code = end.map { body[..<$0.lowerBound] } ?? body
        let after = end.map { body[$0.upperBound...] } ?? ""
        let note = (a[..<r.lowerBound].trimmed + "\n" + after.trimmed).trimmed
        let c = code.trimmed
        return (note, c.isEmpty ? nil : c)
    }

    nonisolated static func exitCode(_ screen: String, _ step: Int) -> Int? {
        let tag = "[kick#\(step):"
        var rest = screen[...]
        while let r = rest.range(of: tag) {
            rest = rest[r.upperBound...]
            if let e = rest.firstIndex(of: "]"), let n = Int(rest[..<e]) { return n }
        }
        return nil
    }

    nonisolated static func danger(_ c: String) -> Bool {
        let c = c.lowercased()
        return ["rm -rf", "rm -fr", "mkfs", "dd if=", "reboot", "shutdown", "poweroff", "drop database", "drop table", "userdel", "iptables -f", "ufw disable", "> /dev/sd", "chmod -r 777 /", "system prune"].contains { c.contains($0) }
    }
}
