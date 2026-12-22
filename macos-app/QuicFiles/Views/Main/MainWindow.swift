import SwiftUI

/// The app's window: new share, the shares running now and the history in the sidebar; the chosen one beside.
struct MainWindow: View {
    @Environment(ShareStore.self) private var store
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        @Bindable var store = store
        NavigationSplitView {
            Sidebar()
                .navigationSplitViewColumnWidth(min: 220, ideal: 250, max: 340)
        } detail: {
            detail
                .frame(minWidth: 460, maxWidth: .infinity, maxHeight: .infinity)
        }
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button {
                    FilePicker.choose(preferMainWindow: true) { url in
                        store.startNewShare(url)
                    }
                } label: {
                    Label("New Share", systemImage: "plus")
                }
                .help("Share a file or folder")
            }
        }
        .frame(minWidth: 720, minHeight: 480)
        // A file dropped anywhere on the window goes to the new-share form.
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first(where: \.isFileURL) else {
                return false
            }
            store.startNewShare(url)
            return true
        }
        .onAppear {
            AppDelegate.activateForWindow()
            AppDelegate.registerOpenMainWindow { openWindow(id: MainWindowID.value) }
        }
    }

    @ViewBuilder
    private var detail: some View {
        switch store.selection {
        case .share(let id):
            if let share = store.shares.first(where: { $0.id == id }) {
                ShareDetailView(share: share)
            } else {
                NewSharePane()
            }
        case .ended(let id):
            if let ended = store.ended.first(where: { $0.id == id }) {
                EndedDetailView(ended: ended)
            } else {
                NewSharePane()
            }
        case .receive:
            ReceivePane()
        case .contacts:
            ContactsPane()
        case .transfer(let id):
            if let transfer = store.direct.transfer(id) {
                TransferDetailView(transfer: transfer)
            } else {
                NewSharePane()
            }
        case .newShare, nil:
            NewSharePane()
        }
    }
}

/// The sidebar: new share, the shares running now, and the ended ones.
private struct Sidebar: View {
    @Environment(ShareStore.self) private var store

    var body: some View {
        @Bindable var store = store
        List(selection: $store.selection) {
            Label("New Share", systemImage: "plus.circle")
                .tag(SidebarItem.newShare)
            Label("Receive with a Transfer Key", systemImage: "tray.and.arrow.down")
                .tag(SidebarItem.receive)
            Label {
                HStack {
                    Text("Contacts")
                    Spacer()
                    if store.direct.pairings.contains(where: { $0.state == .confirmCode }) {
                        Circle().fill(Color.accentColor).frame(width: 8, height: 8)
                    } else if !store.direct.contacts.isEmpty {
                        Text("\(store.direct.contacts.count)")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            } icon: {
                Image(systemName: "person.2")
            }
            .tag(SidebarItem.contacts)

            if !store.direct.transfers.isEmpty {
                Section("Direct, end-to-end encrypted") {
                    ForEach(store.direct.transfers.reversed()) { transfer in
                        SidebarTransferRow(transfer: transfer)
                            .tag(SidebarItem.transfer(transfer.id))
                            .contextMenu {
                                if transfer.state.isFinished {
                                    Button("Remove") { store.direct.forget(transfer.id) }
                                } else {
                                    if transfer.givesTransferKey, transfer.transferKey != nil {
                                        Button("Copy Transfer Key") { store.direct.copyTransferKey(transfer) }
                                    }
                                    Button("Cancel", role: .destructive) { store.direct.cancel(transfer) }
                                }
                            }
                    }
                }
            }

            Section("Links") {
                if store.shares.isEmpty {
                    Text("Nothing is shared")
                        .foregroundStyle(.secondary)
                        .selectionDisabled()
                }
                ForEach(store.shares.reversed()) { share in
                    SidebarShareRow(share: share)
                        .tag(SidebarItem.share(share.id))
                        .contextMenu { ShareActions(share: share) }
                }
            }

            if !store.ended.isEmpty {
                Section("Ended") {
                    ForEach(store.ended) { ended in
                        SidebarEndedRow(ended: ended)
                            .tag(SidebarItem.ended(ended.id))
                            .contextMenu {
                                Button("Show in Finder") { reveal(ended.path) }
                                Button("Share Again…") { store.startNewShare(URL(fileURLWithPath: ended.path)) }
                                Divider()
                                Button("Remove from History") { store.forget(ended.id) }
                            }
                    }
                }
            }
        }
        .listStyle(.sidebar)
        .safeAreaInset(edge: .bottom) { ServiceStatus() }
    }
}

private struct SidebarShareRow: View {
    @Environment(ShareStore.self) private var store
    let share: ShareInfo

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: share.zippedFiles == nil ? "doc" : "folder")
                .foregroundStyle(.secondary)
                .frame(width: 18)
            VStack(alignment: .leading, spacing: 1) {
                Text(share.name)
                    .lineLimit(1)
                    .truncationMode(.middle)
                TimelineView(.periodic(from: .now, by: 30)) { context in
                    Text(subtitle(now: context.date))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                }
            }
            Spacer(minLength: 0)
            if let transfer = store.transfers[share.id] {
                ProgressView(value: transfer.fraction)
                    .progressViewStyle(.circular)
                    .controlSize(.small)
            }
        }
    }

    private func subtitle(now: Date) -> String {
        if let transfer = store.transfers[share.id] {
            return "Downloading, \(Int(transfer.fraction * 100))%"
        }
        return "\(share.completed) of \(share.maxDownloads) · \(Format.timeLeft(until: share.expiresDate, now: now)) left"
    }
}

private struct SidebarTransferRow: View {
    @Environment(ShareStore.self) private var store
    let transfer: TransferInfo

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: transfer.direction == .send ? "arrow.up.circle" : "arrow.down.circle")
                .foregroundStyle(transfer.state.isFinished ? .tertiary : .secondary)
                .frame(width: 18)
            VStack(alignment: .leading, spacing: 1) {
                Text(transfer.title)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .foregroundStyle(transfer.state.isFinished ? .secondary : .primary)
                Text(subtitle)
                    .font(.caption)
                    .foregroundStyle(transfer.state.needsAnswer ? Color.accentColor : .secondary)
                    .monospacedDigit()
            }
            Spacer(minLength: 0)
            if transfer.state == .transferring {
                ProgressView(value: transfer.fraction)
                    .progressViewStyle(.circular)
                    .controlSize(.small)
            } else if transfer.state.needsAnswer {
                Circle().fill(Color.accentColor).frame(width: 8, height: 8)
            }
        }
    }

    private var subtitle: String {
        let sending = transfer.direction == .send
        switch transfer.state {
        case .waiting: return sending ? "Waiting for \(transfer.peer)" : "Connecting…"
        case .confirmCode: return "Check the code"
        case .showCode: return "Read the code to the sender"
        case .offered: return "Offered to you"
        case .transferring: return "\(sending ? "Sending" : "Receiving"), \(Int(transfer.fraction * 100))%"
        case .done: return sending ? "Sent" : "Received"
        case .failed, .lost: return "Did not finish"
        case .cancelled: return "Cancelled"
        }
    }
}

private struct SidebarEndedRow: View {
    let ended: EndedShare

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: ended.zippedFiles == nil ? "doc" : "folder")
                .foregroundStyle(.tertiary)
                .frame(width: 18)
            VStack(alignment: .leading, spacing: 1) {
                Text(ended.name)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .foregroundStyle(.secondary)
                Text("\(ended.reason.short) · \(ended.at.formatted(.relative(presentation: .named)))")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
        }
    }
}

/// The sharing service's state, at the foot of the sidebar.
private struct ServiceStatus: View {
    @Environment(ShareStore.self) private var store

    var body: some View {
        HStack(spacing: 6) {
            switch store.connection {
            case .ready:
                Circle().fill(.green).frame(width: 7, height: 7)
                Text("Ready to share")
            case .connecting:
                ProgressView().controlSize(.mini)
                Text("Starting the sharing service…")
            case .failed(let why):
                Circle().fill(.red).frame(width: 7, height: 7)
                Text("The sharing service stopped")
                    .help(why)
                Spacer()
                Button("Try Again") { store.retry() }
                    .controlSize(.small)
            }
            Spacer(minLength: 0)
        }
        .font(.caption)
        .foregroundStyle(.secondary)
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
    }
}

/// The actions on a running share, for its context menu and the Share menu.
struct ShareActions: View {
    @Environment(ShareStore.self) private var store
    let share: ShareInfo

    var body: some View {
        Button(share.copyTitle) { store.copy(share) }
        if share.curlWindows != nil {
            Button("Copy curl Command for Windows") { store.copyForWindows(share) }
        }
        Button("Show in Finder") { reveal(share.path) }
        Divider()
        Button("Allow One More Download") { store.change(share, addDownloads: 1) }
        Button("Add a Day") { store.change(share, extendSecs: UInt64(Expiry.day.rawValue)) }
        Divider()
        Button("Stop Sharing", role: .destructive) { store.stop(share) }
    }
}

/// Selects `path` in a Finder window; opens its folder when it is gone.
@MainActor
func reveal(_ path: String) {
    let url = URL(fileURLWithPath: path)
    if FileManager.default.fileExists(atPath: path) {
        NSWorkspace.shared.activateFileViewerSelecting([url])
    } else {
        NSWorkspace.shared.open(url.deletingLastPathComponent())
    }
}
