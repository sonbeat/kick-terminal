import SwiftUI
import SwiftTerm

#if os(iOS)
typealias NativeColor = UIColor
#else
typealias NativeColor = NSColor
#endif

extension NativeColor {
    convenience init(hex: Int) {
        self.init(red: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255, blue: CGFloat(hex & 255) / 255, alpha: 1)
    }
}

extension Color {
    init(native c: NativeColor) {
        #if os(iOS)
        self.init(uiColor: c)
        #else
        self.init(nsColor: c)
        #endif
    }
}

// KICK dark (giống klass): nền #131313, card #161616, viền #2b2b2b, accent #7c6dff chữ đen
enum Theme {
    static let accentNative = NativeColor(hex: 0x7C6DFF)
    static let termBg = NativeColor(hex: 0x131313)
    static let termFg = NativeColor(hex: 0xFEFEFE)
    static let accent = Color(native: accentNative)
    static let bg = Color(native: termBg)
    static let card = Color(native: NativeColor(hex: 0x161616))
    static let muted = Color(native: NativeColor(hex: 0x232323))
    static let border = Color(native: NativeColor(hex: 0x2B2B2B))
    static let fgMuted = Color(native: termFg).opacity(0.55)
}

struct KickButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { KickButtonLabel(configuration: configuration) }
}

struct KickButtonLabel: View {
    let configuration: ButtonStyleConfiguration
    @Environment(\.isEnabled) private var enabled
    var body: some View {
        configuration.label
            .font(.body.weight(.medium))
            .foregroundStyle(.black)
            .frame(maxWidth: .infinity)
            .padding(.vertical, 10)
            .background(Theme.accent.opacity(!enabled ? 0.4 : configuration.isPressed ? 0.8 : 1), in: RoundedRectangle(cornerRadius: 8))
    }
}

extension View {
    func plain() -> some View {
        #if os(iOS)
        return self.textInputAutocapitalization(.never).autocorrectionDisabled()
        #else
        return self.autocorrectionDisabled()
        #endif
    }

    func kickBackground() -> some View {
        scrollContentBackground(.hidden).background(Theme.bg)
    }
}

@main
struct KickApp: App {
    @StateObject private var store = Store()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            RootView()
                .environmentObject(store)
                .preferredColorScheme(.dark)
                .tint(Theme.accent)
                .onChange(of: phase) { _, p in
                    if p == .active { store.wake() }
                    #if os(iOS)
                    if p == .background { store.background() }
                    #endif
                }
        }
        #if os(macOS)
        .defaultSize(width: 1100, height: 700)
        #endif
    }
}

enum SheetKind: Identifiable {
    case server(Server?), newKey, importKey, settings
    var id: String {
        switch self {
        case .server(let s): "server-\(s?.name ?? "")"
        case .newKey: "newKey"
        case .importKey: "importKey"
        case .settings: "settings"
        }
    }
}

struct RootView: View {
    @EnvironmentObject var store: Store
    @State private var selected: String?
    @State private var sheet: SheetKind?
    @State private var deleteServer: Server?
    @State private var deleteKey: VaultKey?

    var body: some View {
        Group {
            if store.needsSetup {
                LoginView()
            } else {
                split
            }
        }
        .background(Theme.bg)
        .sheet(item: $sheet) { kind in
            Group {
                switch kind {
                case .server(let s): ServerForm(s)
                case .newKey: KeyForm(importing: false)
                case .importKey: KeyForm(importing: true)
                case .settings: AccountView()
                }
            }
            .environmentObject(store)
            .preferredColorScheme(.dark)
        }
        .confirmationDialog("Xoá VPS \(deleteServer?.name ?? "")?", isPresented: Binding(get: { deleteServer != nil }, set: { if !$0 { deleteServer = nil } }), titleVisibility: .visible) {
            Button("Xoá", role: .destructive) {
                guard let d = deleteServer else { return }
                store.close(d.name)
                Task { await store.edit { v in v.hosts.removeAll { $0.name == d.name } } }
            }
        }
        .confirmationDialog("Xoá key \(deleteKey?.name ?? "")? VPS đang dùng key này sẽ không vào được.", isPresented: Binding(get: { deleteKey != nil }, set: { if !$0 { deleteKey = nil } }), titleVisibility: .visible) {
            Button("Xoá key", role: .destructive) {
                guard let d = deleteKey else { return }
                Task { await store.edit { v in v.keys.removeAll { $0.name == d.name } } }
            }
        }
        .alert("Lỗi", isPresented: Binding(get: { store.error != nil }, set: { if !$0 { store.error = nil } })) {
            Button("OK") {}
        } message: {
            Text(store.error ?? "")
        }
        .overlay {
            if store.busy { ProgressView().padding(20).background(Theme.muted, in: RoundedRectangle(cornerRadius: 12)) }
        }
        .overlay(alignment: .bottom) {
            if let t = store.toast {
                Text(t).font(.callout).padding(.horizontal, 14).padding(.vertical, 8)
                    .background(Theme.muted, in: Capsule()).overlay(Capsule().stroke(Theme.border)).padding(.bottom, 24)
            }
        }
    }

    private var split: some View {
        NavigationSplitView {
            List(selection: $selected) {
                Section("VPS") {
                    ForEach(store.vault.hosts) { s in
                        ServerRow(server: s, live: store.sessions[s.name] != nil)
                            .tag(s.name)
                            .listRowBackground(Theme.card)
                            .contextMenu {
                                Button("Sửa") { sheet = .server(s) }
                                Button("Xoá", role: .destructive) { deleteServer = s }
                            }
                            .swipeActions {
                                Button("Xoá", role: .destructive) { deleteServer = s }
                                Button("Sửa") { sheet = .server(s) }
                            }
                    }
                    Button { sheet = .server(nil) } label: { Label("Thêm VPS", systemImage: "plus") }
                        .listRowBackground(Theme.card)
                }
                Section("SSH key") {
                    ForEach(store.vault.keys) { k in
                        Menu {
                            Button("Copy public key") { copyText(k.publicKey); store.show("Đã copy public key") }
                            Menu("Cài lên VPS") {
                                ForEach(store.vault.hosts) { s in
                                    Button(s.name) { Task { await store.pushKey(k, to: s) } }
                                }
                            }
                            Button("Xoá", role: .destructive) { deleteKey = k }
                        } label: {
                            Label(k.name, systemImage: "key.fill").foregroundStyle(.primary)
                        }
                        .menuIndicator(.hidden)
                        #if os(macOS)
                        .menuStyle(.borderlessButton)
                        #endif
                        .listRowBackground(Theme.card)
                    }
                    Button { sheet = .newKey } label: { Label("Tạo key mới", systemImage: "plus") }
                        .listRowBackground(Theme.card)
                    Button { sheet = .importKey } label: { Label("Nhập key có sẵn", systemImage: "square.and.arrow.down") }
                        .listRowBackground(Theme.card)
                }
            }
            .kickBackground()
            .navigationTitle("KICK")
            .navigationSplitViewColumnWidth(min: 220, ideal: 260)
            .refreshable { await store.load() }
            .toolbar {
                ToolbarItem {
                    Button { sheet = .settings } label: { Image(systemName: "gearshape") }
                }
                ToolbarItem {
                    Button { Task { await store.load() } } label: { Image(systemName: "arrow.triangle.2.circlepath") }
                }
            }
        } detail: {
            if let name = selected, let s = store.sessions[name] {
                TerminalScreen(session: s).id(ObjectIdentifier(s))
            } else {
                Text("Chọn VPS để vào")
                    .foregroundStyle(Theme.fgMuted)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Theme.bg)
            }
        }
        .onChange(of: selected) { _, name in
            if let name, let s = store.vault.hosts.first(where: { $0.name == name }) { store.open(s) }
        }
    }
}

struct ServerRow: View {
    let server: Server
    let live: Bool
    var body: some View {
        HStack(spacing: 10) {
            Circle().fill(live ? Theme.accent : Theme.border).frame(width: 8, height: 8)
            VStack(alignment: .leading, spacing: 2) {
                Text(server.name).font(.body.weight(.medium))
                Text("\(server.user)@\(server.host)").font(.caption).foregroundStyle(Theme.fgMuted)
            }
        }
        .padding(.vertical, 4)
    }
}

#if os(iOS)
struct TermView: UIViewRepresentable {
    let session: Session
    func makeUIView(context: Context) -> TerminalView {
        let v = session.view
        DispatchQueue.main.async { _ = v.becomeFirstResponder() }
        return v
    }
    func updateUIView(_ v: TerminalView, context: Context) {}
}
#else
struct TermView: NSViewRepresentable {
    let session: Session
    func makeNSView(context: Context) -> TerminalView {
        let v = session.view
        DispatchQueue.main.async { v.window?.makeFirstResponder(v) }
        return v
    }
    func updateNSView(_ v: TerminalView, context: Context) {}
}
#endif

struct TerminalScreen: View {
    @ObservedObject var session: Session
    @EnvironmentObject var store: Store
    @State private var ai = false

    var body: some View {
        TermView(session: session)
            .background(Theme.bg)
            .overlay(alignment: .top) {
                if session.ended || !session.status.isEmpty {
                    HStack(spacing: 10) {
                        Text(session.ended ? "Phiên đã kết thúc" : session.status).font(.caption).lineLimit(2)
                        if session.ended || session.failed {
                            Button("Nối lại") { store.open(session.server) }.font(.caption.weight(.semibold))
                        }
                    }
                    .padding(.horizontal, 12).padding(.vertical, 6)
                    .background(Theme.muted, in: Capsule())
                    .padding(8)
                }
            }
            .navigationTitle(session.server.name)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem {
                    Button { ai = true } label: { Image(systemName: "sparkles") }
                }
                ToolbarItem {
                    Button { store.close(session.server.name) } label: { Label("Ngắt", systemImage: "xmark.circle") }
                }
            }
            .sheet(isPresented: $ai) {
                AIView(session: session).environmentObject(store).preferredColorScheme(.dark)
            }
    }
}

struct AIView: View {
    let session: Session?
    @EnvironmentObject var store: Store
    @Environment(\.dismiss) private var dismiss
    @State private var q = ""
    @State private var answer = ""
    @State private var busy = false

    private var command: String? {
        let parts = answer.components(separatedBy: "```")
        guard parts.count >= 3 else { return nil }
        var c = parts[1]
        if let nl = c.firstIndex(of: "\n") { c = String(c[c.index(after: nl)...]) }
        let t = c.trimmingCharacters(in: .whitespacesAndNewlines)
        return t.isEmpty ? nil : t
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    TextField("Hỏi gì cũng được, vd: xem RAM, dọn ổ cứng", text: $q, axis: .vertical)
                        .textFieldStyle(.plain)
                        .lineLimit(1...5)
                        .padding(12)
                        .background(Theme.card, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(Theme.border))
                        .onSubmit { Task { await send() } }
                    Button(busy ? "Đang hỏi..." : "Hỏi AI") { Task { await send() } }
                        .buttonStyle(KickButton())
                        .disabled(q.isEmpty || busy)
                    if !answer.isEmpty {
                        Text(answer)
                            .font(.callout)
                            .textSelection(.enabled)
                            .padding(12)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(Theme.card, in: RoundedRectangle(cornerRadius: 12))
                            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Theme.border))
                    }
                    if let c = command, let s = session {
                        Button("Gõ lệnh vào terminal") { s.type(c); dismiss() }
                            .buttonStyle(KickButton())
                    }
                }
                .padding()
            }
            .background(Theme.bg)
            .navigationTitle("Hỏi AI")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Đóng") { dismiss() } }
            }
        }
        #if os(macOS)
        .frame(minWidth: 480, minHeight: 420)
        #endif
    }

    private func send() async {
        guard !q.isEmpty, !busy else { return }
        busy = true
        defer { busy = false }
        do { answer = try await store.ask(q) } catch { answer = error.localizedDescription }
    }
}

struct ServerForm: View {
    @EnvironmentObject var store: Store
    @Environment(\.dismiss) private var dismiss
    let original: Server?
    @State private var s: Server

    init(_ server: Server?) {
        original = server
        _s = State(initialValue: server ?? Server(name: "", host: "", port: 22, user: "root"))
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Tên, vd: vps-sg", text: $s.name).plain()
                    TextField("IP hoặc domain", text: $s.host).plain()
                    TextField("Port", value: $s.port, format: .number.grouping(.never))
                    TextField("User", text: $s.user).plain()
                }
                Section("Đăng nhập") {
                    Picker("Bằng", selection: $s.key) {
                        Text("Mật khẩu").tag("")
                        ForEach(store.vault.keys) { k in Text("Key \(k.name)").tag(k.name) }
                    }
                    if s.key.isEmpty { SecureField("Mật khẩu", text: $s.password) }
                }
                Section {
                    Toggle("Giữ phiên bằng tmux", isOn: $s.tmux)
                }
            }
            .formStyle(.grouped)
            .kickBackground()
            .navigationTitle(original == nil ? "Thêm VPS" : "Sửa VPS")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Huỷ") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Lưu") { Task { if await store.saveServer(s, replacing: original?.name) { dismiss() } } }
                        .disabled(s.name.isEmpty || s.host.isEmpty || s.user.isEmpty)
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 440, minHeight: 420)
        #endif
    }
}

struct KeyForm: View {
    @EnvironmentObject var store: Store
    @Environment(\.dismiss) private var dismiss
    let importing: Bool
    @State private var name = ""
    @State private var pem = ""

    var body: some View {
        NavigationStack {
            Form {
                TextField("Tên key, vd: kick-main", text: $name).plain()
                if importing {
                    Section("Private key OpenSSH (ed25519)") {
                        TextEditor(text: $pem)
                            .font(.system(.caption, design: .monospaced))
                            .frame(minHeight: 160)
                            .plain()
                    }
                }
            }
            .formStyle(.grouped)
            .kickBackground()
            .navigationTitle(importing ? "Nhập key" : "Tạo key ed25519")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Huỷ") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(importing ? "Lưu" : "Tạo") { Task { if await store.addKey(name, pem: importing ? pem : nil) { dismiss() } } }
                        .disabled(name.isEmpty || (importing && pem.isEmpty))
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 440, minHeight: importing ? 380 : 200)
        #endif
    }
}

struct LoginView: View {
    @EnvironmentObject var store: Store
    @State private var master = ""

    var body: some View {
        VStack(spacing: 14) {
            Text("KICK").font(.largeTitle.weight(.heavy)).padding(.bottom, 12)
            if !store.needsMaster {
                Button("Đăng nhập bằng Google") { store.login() }.buttonStyle(KickButton())
            } else {
                Text(store.email).foregroundStyle(Theme.fgMuted)
                Text("Vault cũ: nhập master password một lần").foregroundStyle(Theme.fgMuted)
                SecureField("Master password", text: $master)
                    .textFieldStyle(.plain)
                    .padding(12)
                    .background(Theme.card, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(Theme.border))
                    .onSubmit { Task { await store.unlock(master) } }
                Button("Mở vault") { Task { await store.unlock(master) } }
                    .buttonStyle(KickButton())
                    .disabled(master.isEmpty || store.busy)
                Button("Đổi tài khoản") { store.logout() }
                    .buttonStyle(.plain)
                    .foregroundStyle(Theme.fgMuted)
                    .padding(.top, 4)
            }
        }
        .frame(maxWidth: 360)
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.bg)
    }
}

struct AccountView: View {
    @EnvironmentObject var store: Store
    @Environment(\.dismiss) private var dismiss
    @State private var confirm = false
    @State private var aiKey = ""
    @State private var model = ""

    var body: some View {
        NavigationStack {
            Form {
                Section("Tài khoản") { Text(store.email) }
                Section("AI (OpenRouter)") {
                    SecureField(store.vault.openrouterKey.isEmpty ? "OpenRouter key" : "OpenRouter key (trống = giữ nguyên)", text: $aiKey)
                    TextField("Model", text: $model).plain()
                    Button("Lưu") { Task { if await store.saveAI(key: aiKey, model: model) { aiKey = "" } } }
                        .disabled(aiKey.isEmpty && model == store.vault.model)
                }
                Section {
                    Button("Đăng xuất", role: .destructive) { confirm = true }
                }
            }
            .formStyle(.grouped)
            .kickBackground()
            .navigationTitle("Cài đặt")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Đóng") { dismiss() } }
            }
            .onAppear { model = store.vault.model.isEmpty ? defaultModel : store.vault.model }
            .confirmationDialog("Đăng xuất khỏi máy này?", isPresented: $confirm, titleVisibility: .visible) {
                Button("Đăng xuất", role: .destructive) {
                    store.logout()
                    dismiss()
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 420, minHeight: 380)
        #endif
    }
}
