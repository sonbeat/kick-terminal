import SwiftUI
import UniformTypeIdentifiers
import Citadel
import NIOCore

struct FilesItem: Identifiable, Hashable {
    var name: String
    var dir = false
    var link = false
    var special = false
    var size: UInt64 = 0
    var date: Date?
    var id: String { name }
}

struct FilesAsk: Identifiable {
    let id = UUID()
    var title: String
    var info = ""
    var field: String?
    var must: String?
    var ok: String
    var danger = false
    var run: @MainActor (String) -> Void
}

typealias FilesTick = @MainActor @Sendable (Double, Double) -> Void

enum FilesPath {
    static func join(_ dir: String, _ name: String) -> String {
        dir.hasSuffix("/") ? dir + name : dir + "/" + name
    }

    static func parent(_ p: String) -> String {
        let parts = p.split(separator: "/").dropLast()
        return "/" + parts.joined(separator: "/")
    }

    static func valid(_ n: String) -> Bool {
        !n.isEmpty && n != "." && n != ".." && !n.contains("/") && !n.contains("\0")
    }

    // Tên từ server không đáng tin
    static func safe(_ name: String) -> String {
        let bad = "/\\:*?\"<>|".unicodeScalars
        let chars: [Character] = name.unicodeScalars.map { c in
            c.properties.generalCategory == .control || bad.contains(c) ? "_" : Character(c)
        }
        var s = String(chars)
        while s.hasSuffix(".") || s.hasSuffix(" ") { s.removeLast() }
        return s.isEmpty ? "_" : s
    }

    static func free(_ dir: URL, _ name: String) -> URL {
        let ns = name as NSString
        let ext = ns.pathExtension.isEmpty ? "" : "." + ns.pathExtension
        let stem = ns.deletingPathExtension
        var url = dir.appendingPathComponent(name)
        var i = 1
        while FileManager.default.fileExists(atPath: url.path) {
            url = dir.appendingPathComponent("\(stem) (\(i))\(ext)")
            i += 1
        }
        return url
    }

    static func sorted(_ items: [FilesItem]) -> [FilesItem] {
        items.sorted { a, b in
            if a.dir != b.dir { return a.dir }
            return a.name.lowercased() < b.name.lowercased()
        }
    }

    static func bytes(_ n: Double) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(min(n, 9e18)), countStyle: .file)
    }

    static func many(_ names: [String]) -> String {
        if names.count == 1, let n = names.first { return n }
        return "\(names.count) " + tr("mục", "items")
    }

    static func text(_ e: Error) -> String {
        if e is CancellationError { return tr("Đã huỷ", "Cancelled") }
        if let s = e as? SFTPMessage.Status {
            switch s.errorCode {
            case .noSuchFile: return tr("Không có tệp hoặc thư mục này", "No such file or folder")
            case .permissionDenied: return tr("Không có quyền", "Permission denied")
            default: return tr("Máy chủ từ chối", "The host refused") + ": " + (s.message.isEmpty ? s.errorCode.debugDescription : s.message)
            }
        }
        if let s = e as? SSHClientError, case .allAuthenticationOptionsFailed = s { return tr("Sai mật khẩu hoặc khoá", "Wrong password or key") }
        if e is SFTPError { return tr("Lỗi kết nối SFTP", "SFTP connection error") + " (\(e))" }
        let domain = (e as NSError).domain
        if e is LocalizedError || domain == NSCocoaErrorDomain || domain == NSPOSIXErrorDomain { return e.localizedDescription }
        return tr("Lỗi kết nối", "Connection error") + " (\(e))"
    }

    static func local(_ url: URL) -> (dir: Bool, file: Bool, link: Bool, size: Int, date: Date?) {
        let link = (try? url.resourceValues(forKeys: [.isSymbolicLinkKey]))?.isSymbolicLink == true
        let real = link ? url.resolvingSymlinksInPath() : url
        let v = try? real.resourceValues(forKeys: [.isDirectoryKey, .isRegularFileKey, .fileSizeKey, .contentModificationDateKey])
        return (v?.isDirectory == true, v?.isRegularFile == true, link, v?.fileSize ?? 0, v?.contentModificationDate)
    }

    static func listLocal(_ dir: URL) async throws -> [FilesItem] {
        let all = try FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
        return sorted(all.map { u in
            let v = local(u)
            return FilesItem(name: u.lastPathComponent, dir: v.dir, special: !v.dir && !v.file, size: UInt64(max(v.size, 0)), date: v.date)
        })
    }
}

actor FilesLink {
    private let server: Server
    private let key: VaultKey?
    private var ssh: SSHClient?
    private var sftp: SFTPClient?
    private var closed = false
    private var lists = 0
    private var done = 0.0
    private var total = 0.0
    private var shown = Date.distantPast
    private let chunk = 32_000

    init(_ server: Server, _ key: VaultKey?) {
        self.server = server
        self.key = key
    }

    func wake() { closed = false }

    func close() async {
        closed = true
        let (s, c) = (sftp, ssh)
        sftp = nil
        ssh = nil
        try? await s?.close()
        try? await c?.close()
    }

    private func open() async throws -> SFTPClient {
        if closed { throw CancellationError() }
        if let s = sftp, s.isActive, ssh?.isConnected == true { return s }
        try? await ssh?.close()
        let c = try await connectSSH(server, key)
        if closed {
            try? await c.close()
            throw CancellationError()
        }
        ssh = c
        let s = try await c.openSFTP()
        if closed {
            try? await c.close()
            throw CancellationError()
        }
        sftp = s
        lists = 0
        return s
    }

    private static func kind(_ a: SFTPFileAttributes) -> UInt32 { (a.permissions ?? 0) & 0o170000 }

    private func entries(_ path: String) async throws -> [FilesItem] {
        // Citadel quên đóng handle
        if lists >= 200, let old = sftp, let c = ssh {
            sftp = try await c.openSFTP()
            lists = 0
            try? await old.close()
        }
        lists += 1
        let pages = try await open().listDirectory(atPath: path)
        var out: [FilesItem] = []
        for c in pages.flatMap({ $0.components }) where FilesPath.valid(c.filename) {
            let k = Self.kind(c.attributes)
            let first = c.longname.first
            let dir = k == 0o040000 || (k == 0 && first == "d")
            let link = k == 0o120000 || (k == 0 && first == "l")
            let special = !dir && !link && k != 0 && k != 0o100000
            out.append(FilesItem(name: c.filename, dir: dir, link: link, special: special,
                                 size: c.attributes.size ?? 0, date: c.attributes.accessModificationTime?.modificationTime))
        }
        return out
    }

    func list(_ path: String) async throws -> (path: String, items: [FilesItem]) {
        let real = try await open().getRealPath(atPath: path.isEmpty ? "." : path)
        return (real, FilesPath.sorted(try await entries(real)))
    }

    func isDir(_ path: String) async throws -> Bool {
        Self.kind(try await open().getAttributes(at: path)) == 0o040000
    }

    func isEmpty(_ path: String) async throws -> Bool { try await entries(path).isEmpty }

    func mkdir(_ path: String) async throws { try await open().createDirectory(atPath: path) }

    func rename(_ old: String, _ new: String, in dir: String) async throws {
        if try await entries(dir).contains(where: { $0.name == new }) {
            throw KickError("\(new): " + tr("đã có tên này", "name already exists"))
        }
        try await open().rename(at: FilesPath.join(dir, old), to: FilesPath.join(dir, new))
    }

    func delete(_ names: Set<String>, in dir: String) async throws {
        for item in try await entries(dir) where names.contains(item.name) {
            try Task.checkCancellation()
            let top = FilesPath.join(dir, item.name)
            if !item.dir {
                try await open().remove(at: top)
                continue
            }
            var dirs = [top]
            var i = 0
            while i < dirs.count {
                let d = dirs[i]
                i += 1
                for e in try await entries(d) {
                    try Task.checkCancellation()
                    let p = FilesPath.join(d, e.name)
                    if e.dir { dirs.append(p) } else { try await open().remove(at: p) }
                }
            }
            for d in dirs.reversed() { try await open().rmdir(at: d) }
        }
    }

    private func step(_ n: Int, _ tick: FilesTick) async throws {
        try Task.checkCancellation()
        done += Double(n)
        if Date().timeIntervalSince(shown) > 0.1 {
            shown = Date()
            await tick(done, total)
        }
    }

    func upload(_ files: [URL], to dir: String, _ tick: FilesTick) async throws {
        let scoped = files.filter { $0.startAccessingSecurityScopedResource() }
        defer { scoped.forEach { $0.stopAccessingSecurityScopedResource() } }
        done = 0
        total = 0
        var queue: [(from: URL, to: String, top: Bool)] = files.map { ($0, FilesPath.join(dir, Self.remote($0)), true) }
        var todo: [(from: URL, to: String, dir: Bool)] = []
        var i = 0
        while i < queue.count {
            try Task.checkCancellation()
            let q = queue[i]
            i += 1
            let v = FilesPath.local(q.from)
            // link thư mục có thể lặp vòng
            if v.dir && (q.top || !v.link) {
                todo.append((q.from, q.to, true))
                for e in try FileManager.default.contentsOfDirectory(at: q.from, includingPropertiesForKeys: nil) {
                    queue.append((e, FilesPath.join(q.to, Self.remote(e)), false))
                }
            } else if v.file {
                todo.append((q.from, q.to, false))
                total += Double(v.size)
            } else if q.top {
                throw KickError("\(q.from.lastPathComponent): " + tr("không đọc được tệp này", "cannot read this file"))
            }
        }
        for t in todo {
            try Task.checkCancellation()
            if t.dir {
                do {
                    try await open().createDirectory(atPath: t.to)
                } catch {
                    guard (try? await isDir(t.to)) == true else { throw error }
                }
            } else {
                try await send(t.from, t.to, tick)
            }
        }
    }

    private static func remote(_ u: URL) -> String { u.lastPathComponent.precomposedStringWithCanonicalMapping }

    private func send(_ from: URL, _ to: String, _ tick: FilesTick) async throws {
        let h = try FileHandle(forReadingFrom: from)
        defer { try? h.close() }
        let f = try await open().openFile(filePath: to, flags: [.write, .create, .truncate])
        do {
            var at: UInt64 = 0
            while let d = try h.read(upToCount: chunk), !d.isEmpty {
                try await f.write(ByteBuffer(bytes: d), at: at)
                at += UInt64(d.count)
                try await step(d.count, tick)
            }
        } catch {
            try? await f.close()
            throw error
        }
        try await f.close()
    }

    func download(_ names: [String], from dir: String, to dest: URL, _ tick: FilesTick) async throws {
        done = 0
        total = 0
        var todo: [(from: String, to: URL, dir: Bool)] = []
        for n in names {
            let p = FilesPath.join(dir, n)
            let a = try await open().getAttributes(at: p)
            let k = Self.kind(a)
            let isDir = k == 0o040000
            #if os(iOS)
            let fine = k == 0 || k == 0o100000
            #else
            let fine = k == 0 || k == 0o100000 || isDir
            #endif
            if !fine { throw KickError("\(n): " + tr("không tải được loại này", "this kind cannot be downloaded")) }
            todo.append((p, FilesPath.free(dest, FilesPath.safe(n)), isDir))
            if !isDir { total += Double(a.size ?? 0) }
        }
        var i = 0
        while i < todo.count {
            try Task.checkCancellation()
            let t = todo[i]
            i += 1
            if !t.dir { continue }
            for e in try await entries(t.from) where !e.special {
                let p = FilesPath.join(t.from, e.name)
                var size = e.size
                if e.link {
                    guard let a = try? await open().getAttributes(at: p), Self.kind(a) == 0o100000 else { continue }
                    size = a.size ?? 0
                }
                todo.append((p, t.to.appendingPathComponent(FilesPath.safe(e.name)), e.dir))
                if !e.dir { total += Double(size) }
            }
        }
        let fm = FileManager.default
        for t in todo {
            try Task.checkCancellation()
            if t.dir {
                try fm.createDirectory(at: t.to, withIntermediateDirectories: true)
                continue
            }
            let folder = t.to.deletingLastPathComponent()
            let name = t.to.lastPathComponent
            let part = FilesPath.free(folder, name + ".part")
            try Data().write(to: part, options: .withoutOverwriting)
            do {
                try await fetch(t.from, part, tick)
                try fm.moveItem(at: part, to: FilesPath.free(folder, name))
            } catch {
                try? fm.removeItem(at: part)
                throw error
            }
        }
    }

    private func fetch(_ from: String, _ part: URL, _ tick: FilesTick) async throws {
        let h = try FileHandle(forWritingTo: part)
        defer { try? h.close() }
        let f = try await open().openFile(filePath: from, flags: .read)
        do {
            var at: UInt64 = 0
            while true {
                let b = try await f.read(from: at, length: UInt32(chunk))
                if b.readableBytes == 0 { break }
                try h.write(contentsOf: Data(b.readableBytesView))
                at += UInt64(b.readableBytes)
                try await step(b.readableBytes, tick)
            }
        } catch {
            try? await f.close()
            throw error
        }
        try? await f.close()
    }
}

#if os(iOS)
struct FilesShare: Identifiable {
    let id = UUID()
    let urls: [URL]
}

private struct FilesShareSheet: UIViewControllerRepresentable {
    let urls: [URL]
    func makeUIViewController(context: Context) -> UIActivityViewController {
        UIActivityViewController(activityItems: urls, applicationActivities: nil)
    }
    func updateUIViewController(_ c: UIActivityViewController, context: Context) {}
}
#endif

@MainActor
final class FilesModel: ObservableObject {
    let server: Server
    @Published var path = ""
    @Published var items: [FilesItem] = []
    @Published var sel: Set<String> = []
    @Published var busy = false
    @Published var job = ""
    @Published var progress = ""
    @Published var note = ""
    @Published var bad = false
    @Published var ask: FilesAsk?
    #if os(macOS)
    @Published var local = FileManager.default.homeDirectoryForCurrentUser
    @Published var localItems: [FilesItem] = []
    @Published var localSel: Set<String> = []
    #else
    @Published var share: FilesShare?
    private var temps: [URL] = []
    #endif
    private let link: FilesLink
    private var task: Task<Void, Never>?
    private var gone = false

    init(_ server: Server, _ key: VaultKey?) {
        self.server = server
        link = FilesLink(server, key)
    }

    var ready: Bool { !busy && !path.isEmpty }

    func appear() {
        gone = false
        #if os(macOS)
        goLocal(local.path)
        #endif
        start { [self] in
            await link.wake()
            try await load(path)
        }
    }

    func close() {
        gone = true
        task?.cancel()
        let l = link
        Task { await l.close() }
        #if os(iOS)
        temps.forEach { try? FileManager.default.removeItem(at: $0) }
        temps = []
        #endif
    }

    func cancel() { task?.cancel() }

    func fail(_ e: Error) {
        bad = true
        note = FilesPath.text(e)
    }

    private func start(_ work: @escaping @MainActor () async throws -> Void) {
        guard !busy else { return }
        busy = true
        job = ""
        progress = ""
        note = ""
        task = Task { @MainActor in
            do { try await work() } catch { self.fail(error) }
            self.busy = false
            self.job = ""
        }
    }

    private func load(_ p: String) async throws {
        let r = try await link.list(p)
        if r.path != path { sel = [] }
        path = r.path
        items = r.items
        sel.formIntersection(r.items.map { $0.name })
    }

    private func perform(_ label: String, _ what: String, _ on: String, _ work: @MainActor () async throws -> Void) async {
        job = label
        do {
            try await work()
            bad = false
            note = "\(what): \(on)"
            History.shared.add(false, what, "\(server.name) · \(on)")
        } catch {
            fail(error)
            History.shared.add(true, tr("SFTP lỗi", "SFTP failed"), "\(server.name) · \(on): \(note)")
        }
        if gone { return }
        try? await load(path)
        #if os(macOS)
        goLocal(local.path)
        #endif
    }

    private var tick: FilesTick {
        return { [weak self] done, total in
            let all = total > 0 ? " / \(FilesPath.bytes(total)) (\(Int(min(done / total, 1) * 100))%)" : ""
            self?.progress = FilesPath.bytes(done) + all
        }
    }

    func go(_ p: String) {
        start { [self] in try await load(p) }
    }

    func open(_ name: String) {
        guard ready, let i = items.first(where: { $0.name == name }) else { return }
        let p = FilesPath.join(path, name)
        if i.dir {
            go(p)
        } else if i.link {
            start { [self] in
                if try await link.isDir(p) { try await load(p) } else { await get([name]) }
            }
        } else {
            download([name])
        }
    }

    func download(_ names: [String]) {
        guard ready, !names.isEmpty else { return }
        start { [self] in await get(names) }
    }

    private func get(_ names: [String]) async {
        let dir = path
        let from = FilesPath.join(dir, FilesPath.many(names))
        let label = tr("Đang tải xuống", "Downloading")
        let what = tr("Đã tải xuống", "Downloaded")
        #if os(macOS)
        let dest = local
        await perform(label, what, "\(from) → \(dest.path)") { [self] in
            try await link.download(names, from: dir, to: dest, tick)
        }
        #else
        let dest = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        temps.append(dest)
        await perform(label, what, from) { [self] in
            try FileManager.default.createDirectory(at: dest, withIntermediateDirectories: true)
            try await link.download(names, from: dir, to: dest, tick)
            share = FilesShare(urls: try FileManager.default.contentsOfDirectory(at: dest, includingPropertiesForKeys: nil))
        }
        #endif
    }

    func upload(_ files: [URL]) {
        guard ready, !files.isEmpty else { return }
        let dir = path
        start { [self] in
            let have = Set(try await link.list(dir).items.map { $0.name })
            let same = files.map { $0.lastPathComponent }.filter { have.contains($0) }
            if same.isEmpty {
                await put(files, dir)
                return
            }
            ask = FilesAsk(title: tr("Ghi đè \(FilesPath.many(same))?", "Overwrite \(FilesPath.many(same))?"),
                           info: tr("Đã có trên máy chủ: ", "Already on the host: ") + same.prefix(5).joined(separator: ", ") + (same.count > 5 ? "..." : ""),
                           ok: tr("Ghi đè", "Overwrite"), danger: true) { [weak self] _ in
                guard let self else { return }
                self.start { await self.put(files, dir) }
            }
        }
    }

    private func put(_ files: [URL], _ dir: String) async {
        let on = "\(FilesPath.many(files.map { $0.lastPathComponent })) → \(dir)"
        await perform(tr("Đang tải lên", "Uploading"), tr("Đã tải lên", "Uploaded"), on) { [self] in
            try await link.upload(files, to: dir, tick)
        }
    }

    func askFolder() {
        guard ready else { return }
        let dir = path
        ask = FilesAsk(title: tr("Thư mục mới", "New folder"), field: "", ok: tr("Tạo", "Create")) { [weak self] name in
            guard let self else { return }
            let p = FilesPath.join(dir, name)
            self.start {
                await self.perform(tr("Đang tạo", "Creating"), tr("Đã tạo thư mục", "Folder created"), p) { try await self.link.mkdir(p) }
            }
        }
    }

    func askRename(_ old: String) {
        guard ready else { return }
        let dir = path
        ask = FilesAsk(title: tr("Đổi tên", "Rename"), field: old, ok: tr("Đổi tên", "Rename")) { [weak self] name in
            guard let self, name != old else { return }
            self.start {
                await self.perform(tr("Đang đổi tên", "Renaming"), tr("Đã đổi tên", "Renamed"), "\(FilesPath.join(dir, old)) → \(name)") {
                    try await self.link.rename(old, name, in: dir)
                }
            }
        }
    }

    func askDelete(_ names: Set<String>) {
        guard ready else { return }
        let dir = path
        let picked = items.filter { names.contains($0.name) }
        if picked.isEmpty { return }
        let title = FilesPath.many(picked.map { $0.name })
        start { [self] in
            var full: String?
            for i in picked where i.dir {
                let empty = try await link.isEmpty(FilesPath.join(dir, i.name))
                if !empty {
                    full = i.name
                    break
                }
            }
            var info = tr("Không khôi phục được.", "This cannot be undone.")
            if let full { info = tr("Thư mục \(full) có dữ liệu bên trong. Gõ lại \(full) để xoá.", "Folder \(full) is not empty. Type \(full) again to delete.") }
            ask = FilesAsk(title: tr("Xoá \(title)?", "Delete \(title)?"), info: info, field: full == nil ? nil : "", must: full,
                           ok: tr("Xoá", "Delete"), danger: true) { [weak self] _ in
                guard let self else { return }
                self.start {
                    await self.perform(tr("Đang xoá", "Deleting"), tr("Đã xoá tệp", "Files deleted"), FilesPath.join(dir, title)) {
                        try await self.link.delete(names, in: dir)
                    }
                }
            }
        }
    }

    #if os(macOS)
    func goLocal(_ p: String) {
        let url = URL(fileURLWithPath: p.isEmpty ? NSHomeDirectory() : (p as NSString).expandingTildeInPath)
        Task { @MainActor in
            do {
                let list = try await FilesPath.listLocal(url)
                if url.path != self.local.path { self.localSel = [] }
                self.local = url
                self.localItems = list
                self.localSel.formIntersection(list.map { $0.name })
            } catch {
                self.fail(error)
            }
        }
    }

    func openLocal(_ name: String) {
        guard let i = localItems.first(where: { $0.name == name }) else { return }
        let url = local.appendingPathComponent(name)
        if i.dir { goLocal(url.path) } else { upload([url]) }
    }

    func uploadLocal(_ names: Set<String>) {
        upload(names.sorted().map { local.appendingPathComponent($0) })
    }

    func dropOnHost(_ urls: [URL]) {
        let files = urls.filter { $0.isFileURL }
        if files.count == 1, let f = files.first, localSel.contains(f.lastPathComponent),
           f.deletingLastPathComponent().standardizedFileURL.path == local.standardizedFileURL.path {
            uploadLocal(localSel)
        } else {
            upload(files)
        }
    }

    func dropOnLocal(_ names: [String]) {
        let known = names.filter { n in items.contains { $0.name == n } }
        if known.count == 1, let n = known.first, sel.contains(n) { download(sel.sorted()) } else { download(known) }
    }
    #endif
}

private struct FilesIcon: View {
    let name: String
    let tip: String
    let run: () -> Void
    var body: some View {
        Button(action: run) {
            Image(systemName: name).frame(width: 36, height: 36).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(tip)
        .accessibilityLabel(tip)
    }
}

private struct FilesNav: View {
    let path: String
    let go: (String) -> Void
    @State private var text = ""
    var body: some View {
        HStack(spacing: 4) {
            FilesIcon(name: "arrow.up", tip: tr("Lên một cấp", "Up")) { go(FilesPath.parent(path)) }
            FilesIcon(name: "house", tip: tr("Thư mục nhà", "Home")) { go("") }
            FilesIcon(name: "arrow.clockwise", tip: tr("Tải lại", "Refresh")) { go(path) }
            TextField("/", text: $text)
                .plain()
                .textFieldStyle(.plain)
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .background(Theme.muted, in: RoundedRectangle(cornerRadius: 8))
                .onSubmit { go(text.trimmed) }
        }
        .onAppear { text = path }
        .onChange(of: path) { _, p in text = p }
    }
}

private struct FilesRow: View {
    let item: FilesItem
    let folder: URL?

    private var detail: String {
        var parts: [String] = []
        if !item.dir && !item.link { parts.append(FilesPath.bytes(Double(item.size))) }
        if let d = item.date { parts.append(d.formatted(date: .numeric, time: .shortened)) }
        return parts.joined(separator: " · ")
    }

    private var icon: some View {
        Image(systemName: item.link ? "link" : (item.dir ? "folder.fill" : "doc.fill"))
            .foregroundStyle(item.dir ? Theme.accent : Theme.fgMuted)
            .frame(width: 24, height: 24)
            .contentShape(Rectangle())
    }

    var body: some View {
        HStack(spacing: 10) {
            #if os(macOS)
            if let folder {
                icon.draggable(folder.appendingPathComponent(item.name))
            } else {
                icon.draggable(item.name)
            }
            #else
            icon
            #endif
            VStack(alignment: .leading, spacing: 2) {
                Text(item.name).lineLimit(1).truncationMode(.middle)
                Text(detail).font(.caption).foregroundStyle(Theme.fgMuted)
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 2)
        .contentShape(Rectangle())
    }
}

private struct FilesList<M: View>: View {
    let items: [FilesItem]
    @Binding var sel: Set<String>
    let folder: URL?
    let empty: String
    let open: (String) -> Void
    @ViewBuilder let menu: (Set<String>) -> M

    var body: some View {
        List(selection: $sel) {
            ForEach(items) { item in
                FilesRow(item: item, folder: folder)
                    .tag(item.name)
                    .listRowBackground(sel.contains(item.name) ? Theme.muted : Theme.bg)
            }
        }
        .listStyle(.plain)
        .kickBackground()
        .contextMenu(forSelectionType: String.self) { ids in
            menu(ids)
        } primaryAction: { ids in
            if ids.count == 1, let n = ids.first { open(n) }
        }
        .overlay {
            if items.isEmpty { Text(empty).foregroundStyle(Theme.fgMuted) }
        }
    }
}

private struct FilesDialog: View {
    let ask: FilesAsk
    let close: () -> Void
    @State private var text: String
    @FocusState private var focus: Bool

    init(ask: FilesAsk, close: @escaping () -> Void) {
        self.ask = ask
        self.close = close
        _text = State(initialValue: ask.field ?? "")
    }

    private var ready: Bool {
        if ask.field == nil { return true }
        if let must = ask.must { return text == must }
        return FilesPath.valid(text.trimmed)
    }

    private func done() {
        guard ready else { return }
        close()
        ask.run(text.trimmed)
    }

    var body: some View {
        ZStack {
            Color.black.opacity(0.55).ignoresSafeArea()
            VStack(alignment: .leading, spacing: 14) {
                Text(ask.title).font(.headline).lineLimit(3)
                if !ask.info.isEmpty { Text(ask.info).font(.callout).foregroundStyle(Theme.fgMuted) }
                if ask.field != nil {
                    TextField(ask.must ?? tr("Tên", "Name"), text: $text)
                        .plain()
                        .textFieldStyle(.plain)
                        .focused($focus)
                        .padding(10)
                        .background(Theme.muted, in: RoundedRectangle(cornerRadius: 8))
                        .onSubmit { done() }
                }
                HStack(spacing: 10) {
                    Spacer()
                    Button(tr("Huỷ", "Cancel")) { close() }.buttonStyle(GhostButton())
                    Button(ask.ok) { done() }.buttonStyle(KickButton(danger: ask.danger, wide: false)).disabled(!ready)
                }
            }
            .padding(20)
            .frame(maxWidth: 420)
            .background(Theme.card, in: RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).stroke(Theme.border))
            .padding(20)
        }
        .onAppear { focus = ask.field != nil }
    }
}

struct FilesScreen: View {
    @StateObject private var m: FilesModel
    @Environment(\.dismiss) private var dismiss
    @State private var picking = false

    init(server: Server, key: VaultKey?) {
        _m = StateObject(wrappedValue: FilesModel(server, key))
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                #if os(macOS)
                HStack(spacing: 0) {
                    computer
                    Rectangle().fill(Theme.border).frame(width: 1)
                    host
                }
                #else
                host
                #endif
                foot
            }
            .background(Theme.bg)
            .navigationTitle("SFTP")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(tr("Đóng", "Close")) { dismiss() }.disabled(m.ask != nil)
                }
                #if os(iOS)
                ToolbarItem(placement: .primaryAction) { EditButton() }
                #endif
            }
        }
        .overlay {
            if let a = m.ask { FilesDialog(ask: a) { m.ask = nil }.id(a.id) }
        }
        .interactiveDismissDisabled(m.busy)
        .onAppear { m.appear() }
        .onDisappear { m.close() }
        #if os(macOS)
        .frame(minWidth: 900, minHeight: 560)
        #else
        .fileImporter(isPresented: $picking, allowedContentTypes: [.item], allowsMultipleSelection: true) { r in
            switch r {
            case .success(let urls): m.upload(urls)
            case .failure(let e): m.fail(e)
            }
        }
        .sheet(item: $m.share) { s in FilesShareSheet(urls: s.urls) }
        #endif
    }

    #if os(macOS)
    private var computer: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text(tr("Máy bạn", "Your computer")).font(.headline)
                Spacer()
                if !m.localSel.isEmpty {
                    Button(tr("Tải lên", "Upload") + " (\(m.localSel.count)) →") { m.uploadLocal(m.localSel) }
                        .buttonStyle(KickButton(wide: false))
                        .disabled(!m.ready)
                }
            }
            .frame(height: 42)
            FilesNav(path: m.local.path) { m.goLocal($0) }
            FilesList(items: m.localItems, sel: $m.localSel, folder: m.local, empty: tr("Thư mục trống", "Empty folder"), open: { m.openLocal($0) }) { ids in
                if !ids.isEmpty { Button(tr("Tải lên", "Upload")) { m.uploadLocal(ids) } }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity)
        .dropDestination(for: String.self) { names, _ in
            m.dropOnLocal(names)
            return true
        }
    }
    #endif

    private var hostEmpty: String {
        if m.busy { return tr("Đang mở...", "Opening...") }
        return m.path.isEmpty ? tr("Chưa mở được SFTP", "SFTP is not open") : tr("Thư mục trống", "Empty folder")
    }

    private var hostPane: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 2) {
                Text(tr("Máy chủ", "Host") + ": " + m.server.name).font(.headline).lineLimit(1)
                Spacer(minLength: 8)
                Group {
                    if !m.sel.isEmpty {
                        #if os(macOS)
                        Button("← " + tr("Tải xuống", "Download") + " (\(m.sel.count))") { m.download(m.sel.sorted()) }
                            .buttonStyle(KickButton(wide: false))
                        #else
                        FilesIcon(name: "arrow.down.circle", tip: tr("Tải xuống", "Download")) { m.download(m.sel.sorted()) }
                        #endif
                        if m.sel.count == 1, let n = m.sel.first {
                            FilesIcon(name: "pencil", tip: tr("Đổi tên", "Rename")) { m.askRename(n) }
                        }
                        FilesIcon(name: "trash", tip: tr("Xoá", "Delete")) { m.askDelete(m.sel) }
                    }
                    FilesIcon(name: "folder.badge.plus", tip: tr("Thư mục mới", "New folder")) { m.askFolder() }
                    #if os(iOS)
                    FilesIcon(name: "arrow.up.circle", tip: tr("Tải lên", "Upload")) { picking = true }
                    #endif
                }
                .disabled(!m.ready)
            }
            .frame(height: 42)
            FilesNav(path: m.path) { m.go($0) }.disabled(m.busy)
            FilesList(items: m.items, sel: $m.sel, folder: nil, empty: hostEmpty, open: { m.open($0) }) { ids in
                if ids.isEmpty {
                    Button(tr("Thư mục mới", "New folder")) { m.askFolder() }
                } else {
                    Button(tr("Tải xuống", "Download")) { m.download(ids.sorted()) }
                    if ids.count == 1, let n = ids.first {
                        Button(tr("Đổi tên", "Rename")) { m.askRename(n) }
                    }
                    Button(tr("Xoá", "Delete"), role: .destructive) { m.askDelete(ids) }
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity)
    }

    private var host: some View {
        #if os(macOS)
        hostPane.dropDestination(for: URL.self) { urls, _ in
            m.dropOnHost(urls)
            return true
        }
        #else
        hostPane
        #endif
    }

    private var status: String {
        if !m.busy { return m.note }
        return m.job.isEmpty ? tr("Đang mở...", "Opening...") : "\(m.job) \(m.progress)"
    }

    @ViewBuilder private var foot: some View {
        if m.busy || !m.note.isEmpty {
            HStack(spacing: 10) {
                if m.busy { ProgressView().controlSize(.small) }
                Text(status)
                    .font(.callout)
                    .monospacedDigit()
                    .lineLimit(3)
                    .foregroundStyle(!m.busy && m.bad ? Theme.danger : Color.primary)
                Spacer(minLength: 0)
                if !m.job.isEmpty {
                    Button(tr("Huỷ", "Cancel")) { m.cancel() }.buttonStyle(GhostButton())
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .overlay(alignment: .top) { Rectangle().fill(Theme.border).frame(height: 1) }
        }
    }
}
