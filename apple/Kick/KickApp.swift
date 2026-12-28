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
    static let danger = Color(native: NativeColor(hex: 0xE5484D))
    static let fgMuted = Color(native: termFg).opacity(0.55)
}

struct KickButton: ButtonStyle {
    var danger = false
    var wide = true
    func makeBody(configuration: Configuration) -> some View { KickButtonLabel(configuration: configuration, danger: danger, wide: wide) }
}

struct KickButtonLabel: View {
    let configuration: ButtonStyleConfiguration
    let danger: Bool
    let wide: Bool
    @Environment(\.isEnabled) private var enabled
    var body: some View {
        configuration.label
            .font(.body.weight(.medium))
            .foregroundStyle(danger ? Color.white : Color.black)
            .frame(maxWidth: wide ? .infinity : nil)
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .background((danger ? Theme.danger : Theme.accent).opacity(!enabled ? 0.4 : configuration.isPressed ? 0.8 : 1), in: RoundedRectangle(cornerRadius: 8))
    }
}

struct GhostButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .background(Theme.muted.opacity(configuration.isPressed ? 1 : 0), in: RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(Theme.border))
            .contentShape(RoundedRectangle(cornerRadius: 8))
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
    case server(Server?), key(VaultKey?), settings
    var id: String {
        switch self {
        case .server(let s): "server-\(s?.name ?? "")"
        case .key(let k): "key-\(k?.name ?? "")"
        case .settings: "settings"
        }
    }
}

struct RootView: View {
    @EnvironmentObject var store: Store
    @AppStorage("lang") private var lang = defaultLang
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
        .id(lang)
        .background(Theme.bg)
        .sheet(item: $sheet) { kind in
            Group {
                switch kind {
                case .server(let s): ServerForm(s)
                case .key(let k): KeyForm(k)
                case .settings: AccountView()
                }
            }
            .environmentObject(store)
            .preferredColorScheme(.dark)
        }
        .confirmationDialog(tr("Xoá máy chủ \(deleteServer?.name ?? "")?", "Delete host \(deleteServer?.name ?? "")?"), isPresented: Binding(get: { deleteServer != nil }, set: { if !$0 { deleteServer = nil } }), titleVisibility: .visible) {
            Button(tr("Xoá", "Delete"), role: .destructive) {
                guard let d = deleteServer else { return }
                store.close(d.name)
                Task { await store.edit { v in v.hosts.removeAll { $0.name == d.name } } }
            }
        }
        .confirmationDialog(tr("Xoá khoá \(deleteKey?.name ?? "")? Máy chủ đang dùng khoá này sẽ không vào được.", "Delete key \(deleteKey?.name ?? "")? Hosts using it can no longer sign in."), isPresented: Binding(get: { deleteKey != nil }, set: { if !$0 { deleteKey = nil } }), titleVisibility: .visible) {
            Button(tr("Xoá khoá", "Delete key"), role: .destructive) {
                guard let d = deleteKey else { return }
                Task { await store.edit { v in v.keys.removeAll { $0.name == d.name } } }
            }
        }
        .alert(tr("Lỗi", "Error"), isPresented: Binding(get: { store.error != nil }, set: { if !$0 { store.error = nil } })) {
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
                Section(tr("Máy chủ", "Hosts")) {
                    ForEach(store.vault.hosts) { s in
                        ServerRow(server: s, live: store.sessions[s.name] != nil)
                            .tag(s.name)
                            .listRowBackground(Theme.card)
                            .contextMenu {
                                Button(tr("Sửa", "Edit")) { sheet = .server(s) }
                                Button(tr("Xoá", "Delete"), role: .destructive) { deleteServer = s }
                            }
                            .swipeActions {
                                Button(tr("Xoá", "Delete"), role: .destructive) { deleteServer = s }
                                Button(tr("Sửa", "Edit")) { sheet = .server(s) }
                            }
                    }
                    Button { sheet = .server(nil) } label: { Label(tr("Thêm máy chủ", "New host"), systemImage: "plus") }
                        .listRowBackground(Theme.card)
                }
                Section(tr("Khoá SSH", "SSH keys")) {
                    ForEach(store.vault.keys) { k in
                        Menu {
                            Button(tr("Xem, sửa khoá", "View or edit key")) { sheet = .key(k) }
                            Button(tr("Sao chép khoá công khai", "Copy public key")) { copyText(k.publicKey); store.show(tr("Đã sao chép khoá công khai", "Public key copied")) }
                            Menu(tr("Cài lên máy chủ", "Install on host")) {
                                ForEach(store.vault.hosts) { s in
                                    Button(s.name) { Task { await store.pushKey(k, to: s) } }
                                }
                            }
                            Button(tr("Xoá", "Delete"), role: .destructive) { deleteKey = k }
                        } label: {
                            Label(k.name, systemImage: "key.fill").foregroundStyle(.primary)
                        }
                        .menuIndicator(.hidden)
                        #if os(macOS)
                        .menuStyle(.borderlessButton)
                        #endif
                        .listRowBackground(Theme.card)
                    }
                    Button { sheet = .key(nil) } label: { Label(tr("Thêm khoá", "New key"), systemImage: "plus") }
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
                Text(tr("Chọn máy chủ để vào", "Pick a host to connect"))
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
        DispatchQueue.main.async { session.focus() }
        return session.view
    }
    func updateUIView(_ v: TerminalView, context: Context) {}
}
#else
struct TermView: NSViewRepresentable {
    let session: Session
    func makeNSView(context: Context) -> TerminalView {
        DispatchQueue.main.async { session.focus() }
        return session.view
    }
    func updateNSView(_ v: TerminalView, context: Context) {}
}
#endif

struct TerminalScreen: View {
    @ObservedObject var session: Session
    @EnvironmentObject var store: Store

    var body: some View {
        VStack(spacing: 0) {
            TermView(session: session)
            AgentBar(ai: session.ai)
        }
        .background(Theme.bg)
        .overlay(alignment: .top) {
            if session.ended || !session.status.isEmpty {
                HStack(spacing: 10) {
                    Text(session.ended ? tr("Phiên đã kết thúc", "Session ended") : session.status).font(.caption).lineLimit(2)
                    if session.ended || session.failed {
                        Button(tr("Nối lại", "Reconnect")) { store.open(session.server) }.font(.caption.weight(.semibold))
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
                Button {
                    if session.ai.open { session.ai.close() } else { session.ai.open = true }
                } label: { Image(systemName: "sparkles") }
                    .keyboardShortcut("k", modifiers: [.command, .shift])
            }
            ToolbarItem {
                Button { store.close(session.server.name) } label: { Label(tr("Ngắt", "Disconnect"), systemImage: "xmark.circle") }
            }
        }
    }
}

struct AgentBar: View {
    @ObservedObject var ai: Agent
    @State private var input = ""
    @FocusState private var focused: Bool

    var body: some View {
        if ai.open { bar }
    }

    private var bar: some View {
        VStack(alignment: .leading, spacing: 10) {
            if !ai.note.isEmpty {
                Text(ai.note)
                    .font(.callout)
                    .foregroundStyle(ai.err ? Theme.danger : Color.primary)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            if let c = ai.cmd {
                let red = Agent.danger(c)
                Text(c)
                    .font(.system(.callout, design: .monospaced))
                    .textSelection(.enabled)
                    .padding(.horizontal, 12).padding(.vertical, 10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Theme.card, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(red ? Theme.danger : Theme.border))
                HStack(spacing: 8) {
                    Button { ai.run(); focused = true } label: { Label(tr("Chạy", "Run"), systemImage: "return") }
                        .buttonStyle(KickButton(danger: red, wide: false))
                    Button(tr("Bỏ qua", "Skip")) { ai.cmd = nil; focused = true }
                        .buttonStyle(GhostButton())
                }
            }
            if !ai.idle {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(ai.busy ? tr("AI đang nghĩ…", "Thinking…") : tr("Đang chạy lệnh…", "Running…")).foregroundStyle(Theme.fgMuted)
                    if ai.running {
                        Button(tr("Dừng", "Stop")) { ai.stop() }.buttonStyle(GhostButton())
                    }
                }
            }
            if ai.msgs.isEmpty && !ai.busy {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(recipes.indices, id: \.self) { i in
                            Button { ai.say(recipe(i)); focused = true } label: {
                                Label(recipes[i].name, systemImage: "arrow.down.to.line")
                                    .font(.callout)
                                    .padding(.horizontal, 14)
                                    .frame(height: 34)
                                    .background(Theme.card, in: Capsule())
                                    .overlay(Capsule().stroke(Theme.border))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            HStack(spacing: 8) {
                Image(systemName: "sparkles").foregroundStyle(Theme.accent)
                TextField(tr("Bảo AI làm gì, vd: cài docker", "Tell AI what to do, e.g. install docker"), text: $input)
                    .textFieldStyle(.plain)
                    .plain()
                    .focused($focused)
                    .onSubmit(submit)
                    .padding(.horizontal, 12).padding(.vertical, 10)
                    .background(Theme.card, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(Theme.border))
                Button { ai.close() } label: { Image(systemName: "xmark").frame(width: 36, height: 36) }
                    .buttonStyle(.plain)
                    .foregroundStyle(Theme.fgMuted)
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 12)
        .background(Theme.bg)
        .overlay(alignment: .top) { Rectangle().fill(Theme.border).frame(height: 1) }
        .onAppear { focused = true }
        #if os(macOS)
        .onExitCommand { if ai.running { ai.stop() } else { ai.close() } }
        #endif
    }

    private func submit() {
        let t = input.trimmed
        if !t.isEmpty {
            if ai.idle {
                input = ""
                ai.say(t)
            }
        } else if ai.cmd != nil {
            ai.run()
        }
        focused = true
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
                    TextField(tr("Tên, vd: vps-sg", "Name, e.g. vps-sg"), text: $s.name).plain()
                    TextField(tr("IP hoặc domain", "IP or domain"), text: $s.host).plain()
                    TextField(tr("Cổng", "Port"), value: $s.port, format: .number.grouping(.never))
                    TextField(tr("Người dùng", "User"), text: $s.user).plain()
                }
                Section(tr("Đăng nhập", "Sign in")) {
                    Picker(tr("Bằng", "With"), selection: $s.key) {
                        Text(tr("Mật khẩu", "Password")).tag("")
                        ForEach(store.vault.keys) { k in Text(tr("Khoá \(k.name)", "Key \(k.name)")).tag(k.name) }
                    }
                    if s.key.isEmpty { SecureField(tr("Mật khẩu", "Password"), text: $s.password) }
                }
                Section {
                    Toggle(tr("Giữ phiên bằng tmux", "Keep session with tmux"), isOn: $s.tmux)
                }
            }
            .formStyle(.grouped)
            .kickBackground()
            .navigationTitle(original == nil ? tr("Thêm máy chủ", "New host") : tr("Sửa máy chủ", "Edit host"))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Huỷ", "Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Lưu", "Save")) { Task { if await store.saveServer(s, replacing: original?.name) { dismiss() } } }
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
    @State private var old: VaultKey?
    @State private var name: String
    @State private var pub: String
    @State private var pem: String

    init(_ key: VaultKey?) {
        _old = State(initialValue: key)
        _name = State(initialValue: key?.name ?? "")
        _pub = State(initialValue: key?.publicKey ?? "")
        _pem = State(initialValue: key?.privateKey ?? "")
    }

    private var blank: Bool { (pub + pem).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        NavigationStack {
            Form {
                if old == nil {
                    TextField(tr("Tên khoá, vd: kick-main", "Key name, e.g. kick-main"), text: $name).plain()
                }
                area(tr("Khoá công khai (trống thì tự tính)", "Public key (derived if empty)"), $pub, 80)
                area(tr("Khoá riêng (không gửi cho ai)", "Private key (never share it)"), $pem, 180)
            }
            .formStyle(.grouped)
            .kickBackground()
            .navigationTitle(old?.name ?? tr("Thêm khoá", "New key"))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Đóng", "Close")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(old == nil && blank ? tr("Tạo ed25519", "Generate ed25519") : tr("Lưu", "Save")) { Task { await save() } }
                        .disabled(name.isEmpty)
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 480, minHeight: 480)
        #endif
    }

    private func area(_ title: String, _ text: Binding<String>, _ height: CGFloat) -> some View {
        Section(title) {
            TextEditor(text: text)
                .font(.system(.caption, design: .monospaced))
                .frame(minHeight: height)
                .plain()
            if !text.wrappedValue.isEmpty {
                Button(tr("Sao chép", "Copy")) { copyText(text.wrappedValue); store.show(tr("Đã sao chép", "Copied")) }
            }
        }
    }

    private func save() async {
        // chỉ đổi khoá riêng: tự tính lại
        let stale = old.map { $0.publicKey == pub && $0.privateKey != pem } ?? false
        guard let k = await store.saveKey(name, pub: stale ? "" : pub, pem: old == nil && blank ? nil : pem, isNew: old == nil) else { return }
        (old, pub, pem) = (k, k.publicKey, k.privateKey)
    }
}

struct LoginView: View {
    @EnvironmentObject var store: Store
    @State private var master = ""

    var body: some View {
        VStack(spacing: 14) {
            Text("KICK").font(.largeTitle.weight(.heavy)).padding(.bottom, 12)
            if !store.needsMaster {
                Button(tr("Đăng nhập bằng Google", "Sign in with Google")) { store.login() }.buttonStyle(KickButton())
            } else {
                Text(store.email).foregroundStyle(Theme.fgMuted)
                Text(tr("Vault cũ: nhập master password một lần", "Old vault: enter the master password once")).foregroundStyle(Theme.fgMuted)
                SecureField("Master password", text: $master)
                    .textFieldStyle(.plain)
                    .padding(12)
                    .background(Theme.card, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(Theme.border))
                    .onSubmit { Task { await store.unlock(master) } }
                Button(tr("Mở vault", "Unlock vault")) { Task { await store.unlock(master) } }
                    .buttonStyle(KickButton())
                    .disabled(master.isEmpty || store.busy)
                Button(tr("Đổi tài khoản", "Switch account")) { store.logout() }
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
    @AppStorage("lang") private var lang = defaultLang
    @State private var confirm = false
    @State private var aiKey = ""
    @State private var model = ""

    var body: some View {
        NavigationStack {
            Form {
                Section(tr("Tài khoản", "Account")) { Text(store.email) }
                Section(tr("Ngôn ngữ", "Language")) {
                    Picker(tr("Ngôn ngữ", "Language"), selection: $lang) {
                        Text("Tiếng Việt").tag("vi")
                        Text("English").tag("en")
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                }
                Section("AI (OpenRouter)") {
                    SecureField(store.vault.openrouterKey.isEmpty ? "OpenRouter key" : tr("OpenRouter key (trống = giữ nguyên)", "OpenRouter key (empty = keep)"), text: $aiKey)
                    TextField("Model", text: $model).plain()
                    Button(tr("Lưu", "Save")) { Task { if await store.saveAI(key: aiKey, model: model) { aiKey = "" } } }
                        .disabled(aiKey.isEmpty && model == store.vault.model)
                }
                Section {
                    Button(tr("Đăng xuất", "Sign out"), role: .destructive) { confirm = true }
                }
            }
            .formStyle(.grouped)
            .kickBackground()
            .navigationTitle(tr("Cài đặt", "Settings"))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Đóng", "Close")) { dismiss() } }
            }
            .onAppear { model = store.vault.model.isEmpty ? defaultModel : store.vault.model }
            .confirmationDialog(tr("Đăng xuất khỏi máy này?", "Sign out on this device?"), isPresented: $confirm, titleVisibility: .visible) {
                Button(tr("Đăng xuất", "Sign out"), role: .destructive) {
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
