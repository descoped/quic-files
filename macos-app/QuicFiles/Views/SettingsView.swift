import ServiceManagement
import SwiftUI

enum SettingsTab: String, CaseIterable {
    case general
    case newShares
    case direct
    case service
}

/// QuicFiles ▸ Settings (⌘,).
struct SettingsView: View {
    @State private var tab: SettingsTab

    init(tab: SettingsTab = .general) {
        _tab = State(initialValue: tab)
    }

    var body: some View {
        TabView(selection: $tab) {
            Tab("General", systemImage: "gearshape", value: SettingsTab.general) { GeneralSettings() }
            Tab("New Shares", systemImage: "link", value: SettingsTab.newShares) { NewShareSettings() }
            Tab("Direct", systemImage: "lock.shield", value: SettingsTab.direct) { DirectSettings() }
            Tab("Service", systemImage: "server.rack", value: SettingsTab.service) { ServiceSettings() }
        }
        .frame(width: 520)
        .onAppear { AppDelegate.activateForWindow() }
    }
}

private struct GeneralSettings: View {
    @Environment(ShareStore.self) private var store
    @AppStorage(AppSettings.showMenuBarIcon) private var showMenuBarIcon = true
    @AppStorage(AppSettings.askOnQuit) private var askOnQuit = true
    @State private var openAtLogin = SMAppService.mainApp.status == .enabled
    @State private var loginError: String?

    var body: some View {
        @Bindable var store = store
        Form {
            Section {
                Toggle("Open at login", isOn: Binding(get: { openAtLogin }, set: setOpenAtLogin))
                if let loginError {
                    Text(loginError)
                        .font(.caption)
                        .foregroundStyle(.red)
                }
                Toggle("Show in the menu bar", isOn: $showMenuBarIcon)
                Toggle("Notify me when a download starts and finishes", isOn: $store.notificationsOn)
                Toggle("Ask before quitting while files are shared", isOn: $askOnQuit)
            } footer: {
                Text(
                    "Closing the window keeps QuicFiles in the menu bar, or quits it if the menu bar icon is off. "
                        + "Quitting stops the sharing service and ends any active shares."
                )
            }
            UpdateSettings()
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
        .onAppear { openAtLogin = SMAppService.mainApp.status == .enabled }
    }

    private func setOpenAtLogin(_ on: Bool) {
        do {
            if on {
                try SMAppService.mainApp.register()
            } else {
                try SMAppService.mainApp.unregister()
            }
            openAtLogin = on
            loginError = nil
        } catch {
            loginError = "Could not change: \(error.localizedDescription)"
            openAtLogin = SMAppService.mainApp.status == .enabled
        }
    }
}

private struct NewShareSettings: View {
    @AppStorage("expiry") private var expiry = Expiry.day.rawValue
    @AppStorage("maxDownloads") private var maxDownloads = 1

    var body: some View {
        Form {
            Section {
                Picker("Link works for", selection: $expiry) {
                    ForEach(Expiry.allCases) { Text($0.label).tag($0.rawValue) }
                }
                LabeledContent("Downloads") {
                    HStack(spacing: 8) {
                        Text("\(maxDownloads)")
                            .monospacedDigit()
                        Stepper("", value: $maxDownloads, in: 1...100)
                            .labelsHidden()
                    }
                }
            } footer: {
                Text("A new share starts with these, and remembers what you choose for the next one.")
            }
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
    }
}

/// This Mac as contacts know it, and who can reach it for a direct transfer. Kept by the
/// sharing service, which uses them.
private struct DirectSettings: View {
    @Environment(ShareStore.self) private var store
    @AppStorage(AppSettings.receiveFolder) private var receiveFolder = ReceivePane.downloads.path
    @State private var name = ""
    @State private var port = 0
    @State private var publicAddress = ""
    @State private var contactsFolder = ""
    @State private var error: String?
    @State private var saved = false
    /// The fields hold what the service said; what is typed after that is not overwritten.
    @State private var loaded = false

    private var publicTyped: Bool { !publicAddress.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    private var publicOK: Bool { !publicTyped || MeInfo.publicAddress(publicAddress) != nil }
    private var valid: Bool {
        !name.trimmingCharacters(in: .whitespaces).isEmpty && (1024...65535).contains(port) && publicOK
    }

    var body: some View {
        Form {
            Section("This Mac, as your contacts know it") {
                TextField("Name", text: $name, prompt: Text("Alex's MacBook"))
                LabeledContent("Files from contacts go to") {
                    HStack(spacing: 8) {
                        Text(URL(fileURLWithPath: contactsFolder).lastPathComponent)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Button("Choose…") { choose { contactsFolder = $0 } }
                    }
                }
                LabeledContent("Files from a transfer key go to") {
                    HStack(spacing: 8) {
                        Text(URL(fileURLWithPath: receiveFolder).lastPathComponent)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Button("Choose…") { choose { receiveFolder = $0 } }
                    }
                }
            }
            Section {
                TextField("UDP port", value: $port, format: .number.grouping(.never))
                TextField("Your public IP address", text: $publicAddress, prompt: Text("Only with a forwarded port"))
                if !publicOK {
                    Text("This is not an IP address.")
                        .font(.caption)
                        .foregroundStyle(.red)
                }
                if let reachable = store.direct.me?.reachableFromInternet {
                    Label(
                        reachable
                            ? "Reachable from the internet, through the port you forwarded."
                            : "Only Macs and PCs on this network can reach this Mac.",
                        systemImage: reachable ? "checkmark.circle.fill" : "exclamationmark.triangle.fill"
                    )
                    .font(.callout)
                    .foregroundStyle(reachable ? .green : .orange)
                }
            } header: {
                Text("Network")
            } footer: {
                Text("Direct transfers have nobody in between and open no port in your router, so they work "
                    + "within this network (home, office or company VPN); anything from outside it is refused. "
                    + "Only if you forward this UDP port in the router yourself and enter your public IP address "
                    + "can machines elsewhere connect. The port stays the same, so contacts find you again.")
            }
            Section {
                HStack {
                    if let error {
                        Text(error).foregroundStyle(.red).font(.callout)
                    } else if saved {
                        Label("Saved", systemImage: "checkmark").foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("Save", action: save)
                        .buttonStyle(.borderedProminent)
                        .disabled(!valid || store.direct.me == nil)
                }
            }
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
        .task(id: store.connection) {
            await store.direct.refreshMe()
            if !loaded, !Task.isCancelled {
                load()
            }
        }
        .onChange(of: [name, "\(port)", publicAddress, contactsFolder]) { saved = false }
    }

    private func load() {
        guard let me = store.direct.me else {
            error = "The sharing service is not running."
            return
        }
        name = me.name
        port = Int(me.port)
        publicAddress = me.public ?? ""
        contactsFolder = me.receiveDir
        error = nil
        loaded = true
    }

    private func save() {
        guard var me = store.direct.me else {
            return
        }
        me.name = name.trimmingCharacters(in: .whitespaces)
        me.port = UInt16(clamping: port)
        me.public = MeInfo.publicAddress(publicAddress)
        me.receiveDir = contactsFolder
        me.reachableFromInternet = nil
        Task {
            error = await store.direct.save(me)
            saved = error == nil
        }
    }

    private func choose(_ chosen: (String) -> Void) {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        if panel.runModal() == .OK, let url = panel.url {
            chosen(url.path)
        }
    }
}

private struct ServiceSettings: View {
    @Environment(ShareStore.self) private var store

    var body: some View {
        Form {
            Section("Status") {
                LabeledContent("Sharing service") {
                    switch store.connection {
                    case .ready: Text("Running\(store.serviceVersion.map { ", version \($0)" } ?? "")")
                    case .connecting: Text("Starting…")
                    case .failed(let message): Text(message).foregroundStyle(.red)
                    }
                }
                LabeledContent("Shared now", value: "\(store.shares.count)")
                    .monospacedDigit()
                LabeledContent("History", value: "\(store.ended.count) ended share\(store.ended.count == 1 ? "" : "s")")
            }
            Section {
                HStack {
                    Button("Show the Service's Log") {
                        NSWorkspace.shared.activateFileViewerSelecting([DaemonClient.logFile])
                    }
                    Button("Clear History") { store.clearEnded() }
                        .disabled(store.ended.isEmpty)
                    Spacer()
                    Button("Stop All Shares", role: .destructive) { store.stopAll() }
                        .disabled(store.shares.isEmpty)
                }
            } footer: {
                Text(
                    "Links go through Cloudflare's free quick tunnels, and network links (for curl) stay on this "
                        + "network: no account, no port opened on your router."
                )
            }
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
    }
}

/// Keys of the settings more than one place reads.
enum AppSettings {
    static let showMenuBarIcon = "showMenuBarIcon"
    /// Fresh key after unifying Quit to always stop the service, so users who opted out under the old "keep sharing"
    /// semantics still see the confirmation prompt.
    static let askOnQuit = "askBeforeStoppingOnQuit"
    static let receiveFolder = "receiveFolder"
}

/// This app's version, and checking for a new one.
private struct UpdateSettings: View {
    @Environment(UpdateStore.self) private var updates

    var body: some View {
        Section {
            LabeledContent("This app", value: AppVersion.title)
            if updates.isAvailable {
                @Bindable var updates = updates
                Toggle("Check for updates automatically", isOn: $updates.checksAutomatically)
                HStack {
                    Button("Check for Updates…") {
                        updates.check()
                    }
                    .disabled(!updates.canCheck)
                    Spacer()
                    if let checked = updates.lastChecked {
                        Text("Last checked \(checked.formatted(.relative(presentation: .named)))")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        } header: {
            Text("Updates")
        } footer: {
            if updates.isAvailable {
                Text("Once a day QuicFiles looks for a new release. It asks before installing one, and the "
                    + "sharing service follows the app when nothing is shared or on its way.")
            } else {
                Text("This copy does not check for updates: only a released copy does.")
            }
        }
    }
}
