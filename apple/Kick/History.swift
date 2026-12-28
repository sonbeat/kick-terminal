import SwiftUI

@MainActor
final class History: ObservableObject {
    static let shared = History()

    struct Entry: Identifiable, Codable {
        var id = UUID()
        var date = Date()
        var bad: Bool
        var what: String
        var on: String
    }

    @Published private(set) var entries: [Entry] = []
    private let file = dataDir.appendingPathComponent("history.jsonl")
    private let limit = 5000

    private init() {
        let lines = ((try? Data(contentsOf: file)) ?? Data()).split(separator: 10)
        let dec = JSONDecoder()
        entries = lines.suffix(limit).compactMap { try? dec.decode(Entry.self, from: Data($0)) }
        if lines.count > limit {
            var d = Data()
            for l in lines.suffix(limit) { d.append(l); d.append(10) }
            try? d.write(to: file, options: .atomic)
        }
    }

    func add(_ bad: Bool, _ what: String, _ on: String) {
        let e = Entry(bad: bad, what: what, on: on)
        entries.append(e)
        if entries.count > limit { entries.removeFirst(entries.count - limit) }
        guard var line = try? JSONEncoder().encode(e) else { return }
        line.append(10)
        if let h = try? FileHandle(forWritingTo: file) {
            _ = try? h.seekToEnd()
            try? h.write(contentsOf: line)
            try? h.close()
        } else {
            try? line.write(to: file, options: .withoutOverwriting)
        }
    }

    func clear() {
        entries = []
        try? FileManager.default.removeItem(at: file)
    }
}

struct HistoryScreen: View {
    @ObservedObject private var log = History.shared
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @State private var confirm = false

    private func fold(_ s: String) -> String {
        s.folding(options: [.diacriticInsensitive, .caseInsensitive], locale: nil).replacingOccurrences(of: "đ", with: "d")
    }

    private var rows: [History.Entry] {
        let q = fold(query.trimmed)
        return log.entries.reversed().filter { q.isEmpty || fold($0.what).contains(q) || fold($0.on).contains(q) }
    }

    var body: some View {
        let rows = self.rows
        NavigationStack {
            VStack(spacing: 0) {
                HStack(spacing: 8) {
                    TextField(tr("Tìm máy chủ, khoá, thao tác…", "Search hosts, keys, actions…"), text: $query)
                        .textFieldStyle(.plain)
                        .plain()
                        .boxed()
                    Button(tr("Xoá nhật ký", "Clear")) { confirm = true }
                        .buttonStyle(GhostButton())
                        .disabled(log.entries.isEmpty)
                }
                .padding(16)
                if rows.isEmpty {
                    Text(log.entries.isEmpty ? tr("Chưa có hoạt động", "No activity yet") : tr("Không tìm thấy", "No results"))
                        .foregroundStyle(Theme.fgMuted)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    List(rows) { e in
                        row(e).listRowBackground(Theme.card)
                    }
                    .kickBackground()
                }
            }
            .background(Theme.bg)
            .navigationTitle(tr("Lịch sử", "History"))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Đóng", "Close")) { dismiss() } }
            }
            .confirmationDialog(tr("Xoá toàn bộ lịch sử trên máy này?", "Remove all history on this device?"), isPresented: $confirm, titleVisibility: .visible) {
                Button(tr("Xoá", "Delete"), role: .destructive) { log.clear() }
            }
        }
        #if os(macOS)
        .frame(minWidth: 560, minHeight: 480)
        #endif
    }

    private func row(_ e: History.Entry) -> some View {
        HStack(spacing: 10) {
            Circle().fill(e.bad ? Theme.danger : Theme.accent).frame(width: 8, height: 8)
            VStack(alignment: .leading, spacing: 2) {
                Text(e.what).font(.body.weight(.medium))
                if !e.on.isEmpty { Text(e.on).font(.caption).foregroundStyle(Theme.fgMuted) }
            }
            Spacer(minLength: 8)
            Text(e.date.formatted(date: .numeric, time: .standard)).font(.caption.monospacedDigit()).foregroundStyle(Theme.fgMuted)
        }
        .padding(.vertical, 4)
    }
}
