import Network
import ServiceManagement
import SwiftUI

/// QuicFiles ▸ Settings (⌘,).
struct SettingsView: View {
    var body: some View {
        TabView {
            Tab("General", systemImage: "gearshape") { GeneralSettings() }
            Tab("New Shares", systemImage: "link") { NewShareSettings() }
            Tab("Direct", systemImage: "lock.shield") { DirectSettings() }
            Tab("Service", systemImage: "server.rack") { ServiceSettings() }
        }
        .frame(width: 480)
        .scenePadding()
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
            Toggle("Open at login", isOn: $openAtLogin)
                .onChange(of: openAtLogin) { _, on in setOpenAtLogin(on) }
            if let loginError {
                Text(loginError).foregroundStyle(.red)
            }
            Toggle("Show in the menu bar", isOn: $showMenuBarIcon)
            Toggle("Notify me when a download starts and finishes", isOn: $store.notificationsOn)
            Toggle("Ask before quitting while files are shared", isOn: $askOnQuit)
            Text(
                "Closing the window keeps QuicFiles in the menu bar, or quits it if the menu bar icon is off. "
                    + "Quitting stops the sharing service when nothing is shared; active shares keep working unless "
                    + "you choose Stop Sharing."
            )
                .font(.caption)
                .foregroundStyle(.secondary)
            UpdateSettings()
        }
    }

    private func setOpenAtLogin(_ on: Bool) {
        do {
            if on {
                try SMAppService.mainApp.register()
            } else {
                try SMAppService.mainApp.unregister()
            }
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
            Picker("Link works for", selection: $expiry) {
                ForEach(Expiry.allCases) { Text($0.label).tag($0.rawValue) }
            }
            Stepper("Downloads: \(maxDownloads)", value: $maxDownloads, in: 1...100)
            Text("A new share starts with these, and remembers what you choose for the next one.")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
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

    private var publicOK: Bool { publicAddress.isEmpty || IPv4Address(publicAddress) != nil || IPv6Address(publicAddress) != nil }
    private var valid: Bool {
        !name.trimmingCharacters(in: .whitespaces).isEmpty && (1024...65535).contains(port) && publicOK
    }

    var body: some View {
        Form {
            Section {
                TextField("Name", text: $name, prompt: Text("Alex's MacBook"))
                LabeledContent("Files from contacts go to") {
                    HStack {
                        Text(URL(fileURLWithPath: contactsFolder).lastPathComponent)
                        Button("Choose…") { choose { contactsFolder = $0 } }
                    }
                }
                LabeledContent("Files from a transfer key go to") {
                    HStack {
                        Text(URL(fileURLWithPath: receiveFolder).lastPathComponent)
                        Button("Choose…") { choose { receiveFolder = $0 } }
                    }
                }
            } header: {
                Text("This Mac, as your contacts know it")
            }
            Section {
                TextField("UDP port", value: $port, format: .number.grouping(.never))
                TextField("Your public IP address", text: $publicAddress, prompt: Text("Only with a forwarded port"))
                if !publicOK {
                    Text("This is not an IP address.").foregroundStyle(.red)
                }
                if let reachable = store.direct.me?.reachableFromInternet {
                    Label(
                        reachable
                            ? "Reachable from the internet, through the port you forwarded."
                            : "Only Macs and PCs on this network can reach this Mac.",
                        systemImage: reachable ? "checkmark.circle.fill" : "exclamationmark.triangle.fill"
                    )
                    .foregroundStyle(reachable ? .green : .orange)
                }
            } footer: {
                Text("Direct transfers have nobody in between and open no port in your router, so they work "
                    + "within this network (home, office or company VPN); anything from outside it is refused. "
                    + "Only if you forward this UDP port in the router yourself and enter your public IP address "
                    + "can machines elsewhere connect. The port stays the same, so contacts find you again.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                if let error {
                    Text(error).foregroundStyle(.red).font(.callout)
                } else if saved {
                    Label("Saved", systemImage: "checkmark").foregroundStyle(.secondary)
                }
                Spacer()
                Button("Save", action: save)
                    .disabled(!valid || store.direct.me == nil)
            }
        }
        .task {
            await store.direct.refreshMe()
            load()
        }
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
    }

    private func save() {
        guard var me = store.direct.me else {
            return
        }
        me.name = name.trimmingCharacters(in: .whitespaces)
        me.port = UInt16(clamping: port)
        me.public = publicAddress.isEmpty ? nil : publicAddress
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
            LabeledContent("Sharing service") {
                switch store.connection {
                case .ready: Text("Running\(store.serviceVersion.map { ", version \($0)" } ?? "")")
                case .connecting: Text("Starting…")
                case .failed(let message): Text(message).foregroundStyle(.red)
                }
            }
            LabeledContent("Shared now", value: "\(store.shares.count)")
            LabeledContent("History", value: "\(store.ended.count) ended share\(store.ended.count == 1 ? "" : "s")")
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
            Text(
                "Links go through Cloudflare's free quick tunnels, and network links (for curl) stay on this "
                    + "network: no account, no port opened on your router."
            )
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }
}

/// Keys of the settings more than one place reads.
enum AppSettings {
    static let showMenuBarIcon = "showMenuBarIcon"
    static let askOnQuit = "askOnQuit"
    static let receiveFolder = "receiveFolder"
}

/// This app's version, and checking for a new one.
private struct UpdateSettings: View {
    @Environment(UpdateStore.self) private var updates

    var body: some View {
        Section("Updates") {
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
                Text("Once a day QuicFiles looks for a new release. It asks before installing one, and the "
                    + "sharing service follows the app when nothing is shared or on its way.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else {
                Text("This copy does not check for updates: only a released copy does.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }
}
