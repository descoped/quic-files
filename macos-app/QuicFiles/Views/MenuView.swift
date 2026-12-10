import AppKit
import SwiftUI

/// The panel under the menu bar icon: quick sharing, active links/transfers, and direct Open / Settings / Quit actions.
struct MenuView: View {
    @Environment(ShareStore.self) private var store
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings
    @Environment(\.dismiss) private var dismiss
    @State private var item: URL?
    @State private var pasteProblem: String?
    /// The folder last chosen in Receive with a Transfer Key.
    @AppStorage(AppSettings.receiveFolder) private var receiveFolder = ReceivePane.downloads.path

    private var activeTransfers: [TransferInfo] { store.direct.active }
    private var activePairings: [PairingInfo] { store.direct.pairings.filter { !$0.state.isFinished } }
    private var hasActivity: Bool { !store.shares.isEmpty || !activeTransfers.isEmpty || !activePairings.isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            header
            connectionBanner
            NewShareView(item: $item) { _ in item = nil }
            if item == nil {
                pasteKeyRow
            }
            activityList
            Divider()
            footer
        }
        .padding(14)
        .frame(width: 400)
        .onAppear { pasteProblem = nil }
    }

    /// Receiving in one click. Nothing is saved before the owner has seen the offer and accepted it.
    private var pasteKeyRow: some View {
        VStack(alignment: .leading, spacing: 4) {
            Button(action: pasteTransferKey) {
                Label("Paste Transfer Key", systemImage: "doc.on.clipboard")
                    .frame(maxWidth: .infinity)
            }
            .disabled(store.connection != .ready || store.direct.isStarting)
            .help("Receive with the transfer key on the clipboard")
            if let pasteProblem {
                Text(pasteProblem)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    /// The clipboard is read here only, when asked.
    private func pasteTransferKey() {
        switch PastedKey(NSPasteboard.general.string(forType: .string), isOwn: store.direct.isOwn) {
        case .problem(let why):
            pasteProblem = why
        case .receive(let key):
            pasteProblem = nil
            Task {
                let folder = URL(fileURLWithPath: receiveFolder, isDirectory: true)
                if let started = await store.direct.receive(transferKey: key, into: folder) {
                    openMain(.transfer(started.id))
                } else {
                    // Shown here, not left for the share form to find.
                    pasteProblem = store.direct.startError
                    store.direct.startError = nil
                }
            }
        }
    }

    private var header: some View {
        HStack(spacing: 10) {
            Image(nsImage: MenuBarIcon.image(active: hasActivity))
                .renderingMode(.template)
                .interpolation(.high)
                .resizable()
                .scaledToFit()
                .frame(width: 26, height: 22)
                .foregroundStyle(hasActivity ? Color.accentColor : .secondary)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text("QuicFiles")
                    .font(.headline)
                Text(
                    MenuSummary.line(
                        connection: store.connection,
                        links: store.shares.count,
                        transfers: activeTransfers.count,
                        pairings: activePairings.count
                    )
                )
                .font(.callout)
                .foregroundStyle(.secondary)
            }
            Spacer()
            if !store.shares.isEmpty {
                Button("Stop All Links") { store.stopAll() }
                    .controlSize(.small)
                    .help("Stop every running link")
            }
        }
    }

    @ViewBuilder
    private var connectionBanner: some View {
        switch store.connection {
        case .ready:
            EmptyView()
        case .connecting:
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Starting the sharing service…")
                    .foregroundStyle(.secondary)
            }
            .font(.callout)
        case .failed(let message):
            VStack(alignment: .leading, spacing: 6) {
                Label(message, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Try again") { store.retry() }
                    .controlSize(.small)
            }
            .font(.callout)
        }
    }

    @ViewBuilder
    private var activityList: some View {
        if hasActivity {
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(activeTransfers.reversed()) { transfer in
                        MenuTransferRow(transfer: transfer) {
                            openMain(.transfer(transfer.id))
                        }
                    }
                    ForEach(activePairings.reversed()) { pairing in
                        MenuPairingRow(pairing: pairing) {
                            openMain(.contacts)
                        }
                    }
                    ForEach(store.shares.reversed()) { share in
                        ShareRow(share: share)
                    }
                }
            }
            .frame(maxHeight: 380)
            .fixedSize(horizontal: false, vertical: true)
        } else if store.connection == .ready {
            Text("Nothing active. Drop a file above or open QuicFiles.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var footer: some View {
        HStack(spacing: 8) {
            Button("Open QuicFiles") {
                openMain(nil)
            }
            .buttonStyle(.borderedProminent)
            .keyboardShortcut("o")
            Spacer()
            Button {
                dismissMenuBar()
                AppDelegate.activateForWindow()
                openSettings()
            } label: {
                Image(systemName: "gearshape")
            }
            .help("Settings")
            .accessibilityLabel("Settings")
            Button {
                NSApp.terminate(nil)
            } label: {
                Label("Quit", systemImage: "power")
            }
            .keyboardShortcut("q")
            .help("Quit QuicFiles")
        }
    }

    private func openMain(_ selection: SidebarItem?) {
        if let selection {
            store.selection = selection
        }
        dismissMenuBar()
        AppDelegate.activateForWindow()
        openWindow(id: MainWindowID.value)
    }

    private func dismissMenuBar() {
        dismiss()
        AppDelegate.dismissMenuBarPanel()
    }
}

/// One active direct transfer in the menu bar panel.
private struct MenuTransferRow: View {
    @Environment(ShareStore.self) private var store
    let transfer: TransferInfo
    let open: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Image(systemName: transfer.direction == .send ? "arrow.up.circle.fill" : "arrow.down.circle.fill")
                    .foregroundStyle(tint)
                Text(transfer.title)
                    .font(.headline)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer()
                Button("Open", action: open)
                    .controlSize(.small)
                Button(role: .destructive) {
                    store.direct.cancel(transfer)
                } label: {
                    Label("Cancel", systemImage: "xmark.circle")
                        .labelStyle(.iconOnly)
                }
                .controlSize(.small)
                .help("Cancel this transfer")
            }
            if transfer.state == .transferring {
                ProgressView(value: transfer.fraction)
                    .controlSize(.small)
            }
            Text(statusLine)
                .font(.caption)
                .foregroundStyle(transfer.state.needsAnswer ? .orange : .secondary)
                .monospacedDigit()
                .lineLimit(2)
        }
        .padding(10)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
    }

    private var tint: Color {
        if transfer.state.needsAnswer {
            return .orange
        }
        return transfer.state == .transferring ? .accentColor : .secondary
    }

    private var statusLine: String {
        switch transfer.state {
        case .waiting:
            return transfer.direction == .send
                ? "Waiting for \(transfer.peer)"
                : "Connecting to \(transfer.peer)…"
        case .confirmCode:
            let code = transfer.code.map { " (\($0))" } ?? ""
            return "Confirm the code with \(transfer.peer)\(code)"
        case .showCode:
            let code = transfer.code.map { ": \($0)" } ?? ""
            return "Read the code to \(transfer.peer)\(code)"
        case .offered:
            return "\(transfer.peer.capitalizedFirst) wants to send \(Format.bytes(transfer.total))"
        case .transferring:
            let pct = Int(transfer.fraction * 100)
            let speed = store.direct.speed[transfer.id].map { " · \(Format.bytes($0))/s" } ?? ""
            let verb = transfer.direction == .send ? "Sending" : "Receiving"
            return "\(verb) · \(pct)% · \(Format.bytes(transfer.done)) of \(Format.bytes(transfer.total))\(speed)"
        case .done, .failed, .cancelled, .lost:
            return transfer.message ?? ""
        }
    }
}

/// One active pairing/invite in the menu bar panel.
private struct MenuPairingRow: View {
    let pairing: PairingInfo
    let open: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "person.badge.plus")
                .foregroundStyle(pairing.state == .confirmCode ? .orange : .secondary)
            VStack(alignment: .leading, spacing: 2) {
                Text(pairing.peer ?? (pairing.role == .invite ? "Contact invite" : "Joining contact"))
                    .font(.callout.weight(.semibold))
                    .lineLimit(1)
                Text(statusLine)
                    .font(.caption)
                    .foregroundStyle(pairing.state == .confirmCode ? .orange : .secondary)
                    .lineLimit(1)
            }
            Spacer()
            Button("Open", action: open)
                .controlSize(.small)
        }
        .padding(10)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
    }

    private var statusLine: String {
        switch pairing.state {
        case .waiting:
            return pairing.role == .invite ? "Waiting for the other person" : "Connecting…"
        case .confirmCode:
            let code = pairing.code.map { " (\($0))" } ?? ""
            return "Confirm the code\(code)"
        case .showCode:
            let code = pairing.code.map { ": \($0)" } ?? ""
            return "Read the code\(code)"
        case .done, .failed, .cancelled:
            return pairing.message ?? ""
        }
    }
}

/// The one-line summary shown under the title in the menu bar panel.
nonisolated enum MenuSummary {
    static func line(connection: ShareStore.Connection, links: Int, transfers: Int, pairings: Int) -> String {
        switch connection {
        case .connecting:
            return "Starting the sharing service…"
        case .failed:
            return "Sharing service unavailable"
        case .ready:
            var parts: [String] = []
            if links > 0 {
                parts.append(links == 1 ? "1 link active" : "\(links) links active")
            }
            if transfers > 0 {
                parts.append(transfers == 1 ? "1 transfer active" : "\(transfers) transfers active")
            }
            if pairings > 0 {
                parts.append(pairings == 1 ? "1 invite waiting" : "\(pairings) invites waiting")
            }
            return parts.isEmpty ? "Ready to share" : parts.joined(separator: " · ")
        }
    }
}

#if DEBUG
#Preview {
    MenuView()
        .environment(ShareStore.preview())
}
#endif
