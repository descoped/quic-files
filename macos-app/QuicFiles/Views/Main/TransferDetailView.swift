import AppKit
import SwiftUI

/// One direct transfer: the ticket to give, the code to compare, the files offered, the progress, the end.
struct TransferDetailView: View {
    @Environment(ShareStore.self) private var store
    let transfer: TransferInfo

    private var direct: DirectStore { store.direct }
    private var sending: Bool { transfer.direction == .send }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                ItemHeader(path: transfer.finderPath, name: transfer.title, detail: sizeLine)
                DirectBadge()
                stateBox
                if let message = transfer.message, !transfer.state.isFinished, !offeringToContact {
                    Label(message, systemImage: "info.circle")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if !transfer.files.isEmpty, transfer.state != .offered {
                    FileList(files: transfer.files, limit: 8)
                }
                ActivityList(entries: direct.log[transfer.id] ?? [])
            }
            .padding(24)
            .frame(maxWidth: 680, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .navigationTitle(transfer.title)
        .toolbar {
            ToolbarItemGroup {
                Button {
                    reveal(transfer.finderPath)
                } label: {
                    Label("Show in Finder", systemImage: "folder")
                }
                .disabled(!sending && transfer.saved == nil)
                if transfer.state.isFinished {
                    Button {
                        direct.forget(transfer.id)
                        store.selection = .newShare
                    } label: {
                        Label("Remove", systemImage: "trash")
                    }
                    .help("Remove from the list")
                } else {
                    Button(role: .destructive) {
                        direct.cancel(transfer)
                    } label: {
                        Label("Cancel", systemImage: "xmark.circle")
                    }
                    .help(sending ? "Stop: the ticket stops working at once" : "Stop receiving")
                }
            }
        }
    }

    /// Pushed to a contact, waiting for their answer: the waiting line says what is happening.
    private var offeringToContact: Bool { sending && transfer.state == .waiting && !transfer.givesTicket }

    private var sizeLine: String {
        guard !transfer.files.isEmpty else {
            return "Receiving into \(URL(fileURLWithPath: transfer.path).lastPathComponent)"
        }
        let count = transfer.files.count
        let what = count == 1 ? "File" : "\(count) files"
        return "\(what) · \(Format.bytes(transfer.total)) · \(sending ? "to" : "from") \(transfer.friend)"
    }

    @ViewBuilder
    private var stateBox: some View {
        switch transfer.state {
        case .waiting where transfer.givesTicket:
            TicketBox(transfer: transfer)
        case .waiting where sending:
            Waiting(text: transfer.message ?? "Waiting for \(transfer.friend) to answer…")
        case .waiting:
            Waiting(text: "Connecting directly to \(transfer.friend)…")
        case .confirmCode:
            CodeBox(
                code: transfer.code ?? "",
                title: "Someone connected with the ticket",
                text: "Ask your friend to read you the code on their screen. Send only if it is the same: "
                    + "if not, someone else has the ticket."
            ) {
                HStack {
                    Button("Codes Match, Send") { direct.answer(transfer, accept: true) }
                        .buttonStyle(.borderedProminent)
                        .keyboardShortcut(.defaultAction)
                    Button("Not the Same", role: .destructive) { direct.answer(transfer, accept: false) }
                }
            }
        case .showCode:
            CodeBox(
                code: transfer.code ?? "",
                title: "Read this code to your friend",
                text: "By phone or in person. The files come once they confirm it is the code they see."
            ) {
                Waiting(text: "Waiting for your friend to confirm…")
            }
        case .offered:
            OfferBox(transfer: transfer)
        case .transferring:
            ProgressBox(transfer: transfer, speed: direct.speed[transfer.id] ?? 0)
        case .done:
            EndBox(
                symbol: "checkmark.seal.fill", color: .green,
                title: sending ? "Sent" : "Received",
                text: sending
                    ? "\(transfer.friend.capitalizedFirst) has every file, and each one matched its checksum."
                    : "Every file arrived and matched its checksum."
            ) {
                if !sending, let saved = transfer.saved {
                    Button("Show in Finder") { reveal(saved) }
                }
            }
        case .failed, .lost:
            EndBox(
                symbol: "exclamationmark.triangle.fill", color: .orange,
                title: "It did not finish",
                text: transfer.message ?? "Something went wrong."
            ) {
                if direct.canRetry(transfer) {
                    Button("Try Again") {
                        Task {
                            if let again = await direct.retry(transfer) {
                                store.selection = .transfer(again.id)
                            }
                        }
                    }
                    .help("Connect again with the same ticket; what already arrived is kept")
                }
            }
        case .cancelled:
            EndBox(symbol: "xmark.circle.fill", color: .secondary, title: "Cancelled",
                   text: transfer.message ?? "Nothing more was sent.") { EmptyView() }
        }
    }
}

/// What a direct transfer is, in one line.
struct DirectBadge: View {
    var body: some View {
        Label {
            Text("Direct and end-to-end encrypted. Nothing passes through a server.")
        } icon: {
            Image(systemName: "lock.shield.fill").foregroundStyle(.green)
        }
        .font(.callout)
    }
}

/// The ticket to give the friend, and whether they can reach this Mac.
private struct TicketBox: View {
    @Environment(ShareStore.self) private var store
    let transfer: TransferInfo

    var body: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 10) {
                Text("Give your friend this ticket, privately")
                    .font(.headline)
                // One line: a wrapped ticket gets hyphens that are not in it. Copy takes the whole of it.
                Text(transfer.ticket ?? "")
                    .font(.system(.body, design: .monospaced))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.background, in: RoundedRectangle(cornerRadius: 6))
                HStack {
                    Button {
                        store.direct.copyTicket(transfer)
                    } label: {
                        let copied = store.direct.copiedID == transfer.id
                        Label(copied ? "Copied" : "Copy Ticket", systemImage: copied ? "checkmark" : "doc.on.doc")
                    }
                    .buttonStyle(.borderedProminent)
                    if let ticket = transfer.ticket {
                        ShareLink(item: ticket) {
                            Label("Send…", systemImage: "square.and.arrow.up")
                        }
                    }
                }
                Text("They open QuicFiles, choose Receive from a Friend and paste it. It works once, and only "
                    + "while QuicFiles runs here. Whoever has it can ask for the files, so you compare a code "
                    + "before anything is sent.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if !transfer.reachableFromInternet {
                    Label {
                        Text("Only Macs and PCs on your network can reach you now: your router did not open a port "
                            + "when asked. For a friend elsewhere, turn on UPnP or NAT-PMP in the router, or forward "
                            + "a UDP port to this Mac and enter it in Settings ▸ Direct.")
                    } icon: {
                        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                    }
                    .font(.caption)
                    .fixedSize(horizontal: false, vertical: true)
                }
                Waiting(text: "Waiting for your friend to connect…")
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(6)
        }
    }
}

/// The code the two compare, large, with what to do about it.
struct CodeBox<Actions: View>: View {
    let code: String
    let title: String
    let text: String
    @ViewBuilder let actions: Actions

    var body: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 12) {
                Text(title)
                    .font(.headline)
                Text(code)
                    .font(.system(size: 44, weight: .semibold, design: .monospaced))
                    .textSelection(.enabled)
                    .accessibilityLabel("Code \(code.map { String($0) }.joined(separator: " "))")
                Text(text)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                actions
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(6)
        }
    }
}

/// What the friend offers, to take or decline.
private struct OfferBox: View {
    @Environment(ShareStore.self) private var store
    let transfer: TransferInfo

    var body: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 12) {
                Text("\(transfer.friend.capitalizedFirst) offers \(transfer.title)")
                    .font(.headline)
                Text("\(transfer.files.count) file\(transfer.files.count == 1 ? "" : "s"), "
                    + "\(Format.bytes(transfer.total)), to save in \(transfer.path)")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                FileList(files: transfer.files, limit: 12)
                HStack {
                    Button("Receive") { store.direct.answer(transfer, accept: true) }
                        .buttonStyle(.borderedProminent)
                        .keyboardShortcut(.defaultAction)
                    Button("Decline") { store.direct.answer(transfer, accept: false) }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(6)
        }
    }
}

private struct ProgressBox: View {
    let transfer: TransferInfo
    let speed: UInt64

    var body: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 8) {
                ProgressView(value: transfer.fraction)
                HStack {
                    Text("\(Format.bytes(transfer.done)) of \(Format.bytes(transfer.total))")
                    Spacer()
                    if speed > 0 {
                        Text("\(Format.bytes(speed))/s")
                    }
                }
                .font(.callout)
                .monospacedDigit()
                .foregroundStyle(.secondary)
            }
            .padding(6)
        }
    }
}

private struct EndBox<Actions: View>: View {
    let symbol: String
    let color: Color
    let title: String
    let text: String
    @ViewBuilder let actions: Actions

    var body: some View {
        GroupBox {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: symbol)
                    .font(.title)
                    .foregroundStyle(color)
                VStack(alignment: .leading, spacing: 6) {
                    Text(title).font(.headline)
                    Text(text)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    actions
                }
                Spacer(minLength: 0)
            }
            .padding(6)
        }
    }
}

struct Waiting: View {
    let text: String

    var body: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text(text)
                .foregroundStyle(.secondary)
        }
    }
}

/// The files of a transfer, the first `limit` of them.
private struct FileList: View {
    let files: [TransferFile]
    let limit: Int

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(files.prefix(limit)) { file in
                HStack {
                    Image(systemName: "doc")
                        .foregroundStyle(.tertiary)
                    Text(file.path)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer()
                    Text(Format.bytes(file.size))
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                }
                .font(.callout)
            }
            if files.count > limit {
                Text("… and \(files.count - limit) more")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
    }
}
