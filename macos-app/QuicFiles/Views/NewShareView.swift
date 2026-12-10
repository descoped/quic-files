import AppKit
import SwiftUI

/// Pick a file or folder, choose who may open it and for how long, and make the link.
struct NewShareView: View {
    @Environment(ShareStore.self) private var store
    /// The file or folder in the form; nil shows the drop zone. Cancel sets it to nil.
    @Binding var item: URL?
    /// The main window shows a large drop zone.
    var prominent = false
    let created: (ShareInfo) -> Void
    @State private var isTargeted = false

    var body: some View {
        if let current = item {
            let mine = { item == current } // a file dropped meanwhile stays when this one's share finishes
            ShareOptionsForm(item: current, cancel: { if mine() { item = nil } }, created: { if mine() { created($0) } })
        } else {
            dropZone
        }
    }

    private var dropZone: some View {
        VStack(spacing: prominent ? 14 : 8) {
            Image(systemName: "arrow.down.doc")
                .font(.system(size: prominent ? 54 : 26, weight: .light))
                .foregroundStyle(isTargeted ? Color.accentColor : .secondary)
            Text("Drop a file or folder here")
                .font(prominent ? .title2.weight(.semibold) : .headline)
            if prominent {
                Text("You get a private link to send. It stops working after the download, the time you set, "
                    + "or when you stop it.")
                    .multilineTextAlignment(.center)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: 380)
            }
            Button("Choose…") {
                FilePicker.choose { url in
                    item = url
                }
            }
            .controlSize(prominent ? .large : .regular)
        }
        .frame(maxWidth: .infinity, maxHeight: prominent ? .infinity : nil)
        .padding(.vertical, prominent ? 40 : 18)
        .padding(.horizontal, 16)
        .background(
            RoundedRectangle(cornerRadius: prominent ? 18 : 12)
                .strokeBorder(isTargeted ? Color.accentColor : Color.secondary.opacity(0.4),
                              style: StrokeStyle(lineWidth: prominent ? 2 : 1.5, dash: [6, 4]))
        )
        .contentShape(Rectangle())
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first(where: \.isFileURL) else {
                return false
            }
            item = url
            return true
        } isTargeted: { isTargeted = $0 }
    }
}

/// The open panel for one file or folder to share.
enum FilePicker {
    /// Presents the file chooser as an in-window sheet when a main window is available, falling back to a modal panel.
    static func choose(in window: NSWindow? = nil, completion: @escaping @MainActor (URL) -> Void) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Share"
        panel.message = "Choose a file or folder to share with a link."
        NSApp.activate()
        let host = window ?? NSApp.keyWindow ?? NSApp.mainWindow
        if let host, !(host is NSPanel), host.isVisible {
            guard host.attachedSheet == nil else {
                return
            }
            panel.beginSheetModal(for: host) { response in
                if response == .OK, let url = panel.url {
                    MainActor.assumeIsolated {
                        completion(url)
                    }
                }
            }
        } else if panel.runModal() == .OK, let url = panel.url {
            completion(url)
        }
    }
}

/// How a new share goes: as a link anyone with a browser can open, over HTTPS on this network to a device with
/// only curl (a router, a NAS), or straight to another QuicFiles on this network.
enum ShareMode: String, CaseIterable {
    case link
    case network
    case direct
}

/// The options of a new share, remembered between shares.
private struct ShareOptionsForm: View {
    @Environment(ShareStore.self) private var store
    @Environment(\.openWindow) private var openWindow
    @State private var mode = ShareMode.link.rawValue // every new share starts as a link
    /// The contact it goes to; empty for a transfer key.
    @State private var recipient = ""
    let item: URL
    let cancel: () -> Void
    let created: (ShareInfo) -> Void

    @AppStorage("expiry") private var expiry = Expiry.day.rawValue
    @AppStorage("maxDownloads") private var maxDownloads = 1
    @AppStorage("onlyPeople") private var onlyPeople = false
    @AppStorage("emails") private var emailText = ""
    @State private var usePassphrase = false
    @State private var passphrase = ""
    /// For a folder: which of its files are shared.
    @State private var folder: FolderSelection?

    private var isFolder: Bool { (try? item.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true }
    private var emails: [String] { Format.emails(from: emailText) }
    private var badEmail: String? { emails.first { !Format.isEmailLike($0) } }

    private var isDirect: Bool { mode == ShareMode.direct.rawValue }
    private var isNetwork: Bool { mode == ShareMode.network.rawValue }
    private var isBusy: Bool { store.isCreating || store.direct.isStarting }

    private var problem: String? {
        if let folder, folder.root != nil, folder.chosenFiles == 0 {
            return "Tick at least one file to share."
        }
        if isDirect || isNetwork {
            return nil
        }
        if onlyPeople, emails.isEmpty {
            return "Add at least one email address."
        }
        if onlyPeople, let badEmail {
            return "“\(badEmail)” is not an email address."
        }
        if usePassphrase, passphrase.count < 6 {
            return "The passphrase needs at least 6 characters."
        }
        return nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            header
            modePicker
            if let folder {
                FolderChooser(selection: folder)
            }
            if isDirect {
                recipientPicker
            } else {
                linkOptions
            }
            footer
        }
        .padding(12)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 12))
        .onAppear {
            store.createError = nil
            store.direct.startError = nil
            if let to = store.direct.sendTo, store.direct.contact(to) != nil {
                recipient = to
                mode = ShareMode.direct.rawValue
            }
            store.direct.sendTo = nil
        }
        .task(id: item) {
            guard isFolder else {
                folder = nil
                return
            }
            let selection = FolderSelection(folder: item)
            folder = selection
            await selection.load()
        }
    }

    private var header: some View {
        HStack {
            Image(systemName: isFolder ? "folder.fill" : "doc.fill")
                .foregroundStyle(Color.accentColor)
            VStack(alignment: .leading, spacing: 0) {
                Text(item.lastPathComponent)
                    .font(.headline)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(kind)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            Button("Cancel", action: cancel)
                .disabled(isBusy)
        }
    }

    /// The choice between the three ways, each with what it means for privacy.
    @ViewBuilder
    private var modePicker: some View {
        Picker("How", selection: $mode) {
            Label("As a Download Link", systemImage: "link").tag(ShareMode.link.rawValue)
            Label("With curl", systemImage: "terminal").tag(ShareMode.network.rawValue)
            Label("Directly to QuicFiles", systemImage: "lock.fill").tag(ShareMode.direct.rawValue)
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        if isDirect {
            Label {
                Text("Private: end-to-end encrypted and sent straight to the recipient's Mac or PC, with nothing in "
                    + "between. The recipient needs QuicFiles, on this network (home, office or company VPN).")
            } icon: {
                Image(systemName: "lock.shield.fill").foregroundStyle(.green)
            }
            .font(.callout)
            .fixedSize(horizontal: false, vertical: true)
        } else if isNetwork {
            Label {
                Text("For a device on this network with only curl, such as a router or a NAS: you get a command to "
                    + "paste into its terminal. HTTPS straight from this Mac, checked against a key made for this "
                    + "link; nothing passes through a server, and no port is opened in the router.")
            } icon: {
                Image(systemName: "lock.shield.fill").foregroundStyle(.green)
            }
            .font(.callout)
            .fixedSize(horizontal: false, vertical: true)
        } else {
            Label {
                Text("End-to-end encrypted: Cloudflare carries the file but cannot read it. It does see your IP "
                    + "address and the recipient's. Anyone with the whole link can open it in a browser.")
            } icon: {
                Image(systemName: "info.circle.fill").foregroundStyle(.blue)
            }
            .font(.callout)
            .fixedSize(horizontal: false, vertical: true)
        }
    }

    @ViewBuilder
    private var footer: some View {
        if let error = shownError {
            Text(error)
                .font(.callout)
                .foregroundStyle(.red)
                .fixedSize(horizontal: false, vertical: true)
        }
        HStack {
            if isBusy {
                ProgressView()
                    .controlSize(.small)
                Text(busyText)
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            Button(actionTitle) {
                if isDirect {
                    sendDirect()
                } else {
                    create()
                }
            }
            .keyboardShortcut(.defaultAction)
            .buttonStyle(.borderedProminent)
            .disabled(problem != nil || isBusy || (folder != nil && folder?.root == nil))
        }
    }

    private var shownError: String? {
        (isDirect ? store.direct.startError : store.createError) ?? problemShown
    }

    @ViewBuilder
    private var linkOptions: some View {
        VStack(alignment: .leading, spacing: 10) {
            Grid(alignment: .leading, horizontalSpacing: 10, verticalSpacing: 8) {
                GridRow {
                    Text("Link works for")
                    Picker("Link works for", selection: $expiry) {
                        ForEach(Expiry.allCases) { Text($0.label).tag($0.rawValue) }
                    }
                    .labelsHidden()
                    .fixedSize()
                }
                GridRow {
                    Text("Downloads")
                    Stepper("\(maxDownloads)", value: $maxDownloads, in: 1...100)
                        .monospacedDigit()
                }
            }

            if !isNetwork {
                accessOptions
            }
        }
    }

    /// Problems with what was typed, once there is something typed to be wrong.
    private var problemShown: String? {
        let typed = (onlyPeople && !emailText.isEmpty) || (usePassphrase && !passphrase.isEmpty)
            || folder?.chosenFiles == 0
        return typed ? problem : nil
    }

    private func sendDirect() {
        let request = SendDirect(
            path: item.standardizedFileURL.path,
            include: folder?.include ?? [],
            to: recipient.isEmpty ? nil : recipient
        )
        Task {
            if let transfer = await store.direct.send(request) {
                if store.newShareItem == item { store.newShareItem = nil }
                store.selection = .transfer(transfer.id)
                // From the menu bar, the transfer key is shown in the main window.
                openWindow(id: MainWindowID.value)
                cancel()
            }
        }
    }

    private func create() {
        let request = CreateShare(
            path: item.standardizedFileURL.path,
            expiresSecs: UInt64(expiry),
            maxDownloads: UInt32(maxDownloads),
            allow: onlyPeople && !isNetwork ? emails : [],
            passphrase: usePassphrase && !isNetwork ? passphrase : nil,
            include: folder?.include ?? [],
            network: isNetwork
        )
        Task {
            if let share = await store.create(request) {
                created(share)
            }
        }
    }
}

extension ShareOptionsForm {
    private var busyText: String {
        if isDirect {
            return store.direct.contact(recipient) == nil
                ? "Listing and checksumming…"
                : "Checksumming and offering it to \(store.direct.contact(recipient)?.name ?? "them")…"
        }
        if isNetwork {
            return isFolder ? "Zipping and checksumming…" : "Checksumming…"
        }
        return isFolder ? "Zipping and opening the tunnel…" : "Opening the tunnel…"
    }

    /// Who may open a link through Cloudflare: named people, a passphrase.
    @ViewBuilder
    private var accessOptions: some View {
        Toggle("Only people I name", isOn: $onlyPeople)
        if onlyPeople {
            TextField("name@example.com", text: $emailText, axis: .vertical)
                .lineLimit(1...3)
                .textFieldStyle(.roundedBorder)
            Text(
                "Cloudflare emails them a one-time PIN before the link opens. Separate addresses with commas; "
                    + "*@example.com allows a whole domain."
            )
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }

        Toggle("Passphrase", isOn: $usePassphrase)
        if usePassphrase {
            SecureField("At least 6 characters", text: $passphrase)
                .textFieldStyle(.roundedBorder)
            Text("Send it another way than the link, such as by phone. Five wrong tries close the link.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var kind: String {
        guard isFolder else {
            return "File"
        }
        return isDirect ? "Folder, sent as its files" : "Folder, sent as one zip"
    }

    private var actionTitle: String {
        if isNetwork {
            return "Create curl Command"
        }
        guard isDirect else {
            return "Create Link"
        }
        return store.direct.contact(recipient).map { "Send to \($0.name)" } ?? "Create Transfer Key"
    }

    /// To a contact, without a transfer key or code; or to anyone with a transfer key.
    @ViewBuilder
    private var recipientPicker: some View {
        if !store.direct.contacts.isEmpty {
            Picker("To", selection: $recipient) {
                Text("Anyone, with a transfer key and a code").tag("")
                Divider()
                ForEach(store.direct.contacts) { contact in
                    Label(contact.name, systemImage: "person.crop.circle").tag(contact.id)
                }
            }
        }
    }
}
