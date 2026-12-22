import AppKit
import SwiftUI

/// Everything about one running share: its link and QR code, progress, terms, checksum and activity.
struct ShareDetailView: View {
    @Environment(ShareStore.self) private var store
    let share: ShareInfo

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                ItemHeader(path: share.path, name: share.name, detail: sizeLine)
                if let curl = share.curl {
                    curlBox(curl)
                } else if share.pending {
                    pendingBox
                } else {
                    linkBox
                }
                if let transfer = store.transfers[share.id] {
                    progressBox(transfer)
                }
                termsBox
                ActivityList(entries: store.log[share.id] ?? [])
            }
            .padding(24)
            .frame(maxWidth: 680, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .navigationTitle(share.name)
        .toolbar {
            ToolbarItemGroup {
                Button {
                    reveal(share.path)
                } label: {
                    Label("Show in Finder", systemImage: "folder")
                }
                .help("Show what is shared in the Finder")
                Button(role: .destructive) {
                    store.stop(share)
                } label: {
                    Label("Stop Sharing", systemImage: "stop.circle")
                }
                .help("Stop sharing: the link stops working at once")
            }
        }
    }

    private var sizeLine: String {
        if let files = share.zippedFiles {
            return "Folder of \(files) file\(files == 1 ? "" : "s"), sent as a zip · \(Format.bytes(share.len))"
        }
        return "File · \(Format.bytes(share.len))"
    }

    /// A link that does not open yet is not shown: one that is gets sent.
    private var pendingBox: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 10) {
                Label(ShareInfo.pendingText, systemImage: "clock")
                    .font(.callout.bold())
                    .fixedSize(horizontal: false, vertical: true)
                Button(store.copiedShareID == share.id ? "Copied" : share.copyTitle) { store.copy(share) }
                linkKind
            }
            .padding(6)
        } label: {
            Label("Waiting for Cloudflare", systemImage: "link")
        }
    }

    private var linkBox: some View {
        GroupBox {
            HStack(alignment: .top, spacing: 16) {
                VStack(alignment: .leading, spacing: 10) {
                    Text(share.link)
                        .font(.system(.body, design: .monospaced))
                        .textSelection(.enabled)
                        .lineLimit(3)
                        .fixedSize(horizontal: false, vertical: true)
                    HStack {
                        Button {
                            store.copy(share)
                        } label: {
                            Label(store.copiedShareID == share.id ? "Copied" : "Copy Link",
                                  systemImage: store.copiedShareID == share.id ? "checkmark" : "doc.on.doc")
                        }
                        .buttonStyle(.borderedProminent)
                        if let link = URL(string: share.link) {
                            ShareLink(item: link) {
                                Label("Send…", systemImage: "square.and.arrow.up")
                            }
                        }
                    }
                    linkKind
                }
                Spacer(minLength: 0)
                VStack(spacing: 4) {
                    QRCodeView(text: share.link, size: 132)
                    Text("Scan on a phone")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(6)
        } label: {
            Label("Link", systemImage: "link")
        }
    }

    /// Who can read what goes through the link. A plain one (`quicfiles send --open`) is said loud: Cloudflare
    /// can read the file.
    private var linkKind: some View {
        Label {
            if share.isLocal {
                Text("Only on this Mac, for testing (quicfiles send --local): no tunnel, nothing leaves it.")
            } else if share.sealed {
                Text("End-to-end encrypted: Cloudflare carries the file but cannot read it. It does see your IP "
                    + "address and the recipient's. Anyone with the whole link can open it in a browser.")
            } else {
                Text("Plain link through Cloudflare, not encrypted end to end: Cloudflare can read the file. It sees "
                    + "your IP address and the recipient's, and anyone with the link can open it.")
            }
        } icon: {
            if share.isLocal {
                Image(systemName: "lock.shield.fill").foregroundStyle(.green)
            } else if share.sealed {
                Image(systemName: "info.circle.fill").foregroundStyle(.blue)
            } else {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
            }
        }
        .font(.callout)
        .fixedSize(horizontal: false, vertical: true)
    }

    /// A network link: the command to paste into the other device's terminal.
    private func curlBox(_ curl: String) -> some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 10) {
                Text(curl)
                    .font(.system(.body, design: .monospaced))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                HStack {
                    Button {
                        store.copy(share)
                    } label: {
                        Label(store.copiedShareID == share.id ? "Copied" : share.copyTitle,
                              systemImage: store.copiedShareID == share.id ? "checkmark" : "doc.on.doc")
                    }
                    .buttonStyle(.borderedProminent)
                    .help("For macOS, Linux and devices such as a router or a NAS")
                    if share.curlWindows != nil {
                        Button {
                            store.copyForWindows(share)
                        } label: {
                            Label(store.copiedWindowsShareID == share.id ? "Copied" : "Copy for Windows",
                                  systemImage: store.copiedWindowsShareID == share.id ? "checkmark" : "doc.on.doc")
                        }
                        .help("For PowerShell or the Command Prompt on Windows: it runs curl.exe")
                    }
                }
                Label {
                    Text("Paste it into the terminal of a device on this network, such as a router or a NAS: the file "
                        + "is saved in the folder it runs in. curl checks this link's own key, so nothing else can "
                        + "pose as this Mac. If the download breaks off, run the same command again: it resumes.")
                } icon: {
                    Image(systemName: "lock.shield.fill").foregroundStyle(.green)
                }
                .font(.callout)
                .fixedSize(horizontal: false, vertical: true)
            }
            .padding(6)
        } label: {
            Label("curl Command", systemImage: "terminal")
        }
    }

    private func progressBox(_ transfer: Transfer) -> some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 6) {
                ProgressView(value: transfer.fraction)
                HStack {
                    Text("\(Int(transfer.fraction * 100))%  ·  \(Format.bytes(transfer.sent)) of \(Format.bytes(transfer.len))")
                    Spacer()
                    Text("\(Format.bytes(transfer.bytesPerSec))/s")
                    if transfer.bytesPerSec > 0, transfer.len > transfer.sent {
                        let secs = TimeInterval((transfer.len - transfer.sent) / transfer.bytesPerSec)
                        Text("·  \(Format.timeLeft(until: Date().addingTimeInterval(max(secs, 60)))) left")
                    }
                }
                .font(.callout)
                .foregroundStyle(.secondary)
                .monospacedDigit()
            }
            .padding(6)
        } label: {
            Label("Downloading", systemImage: "arrow.down.circle")
        }
    }

    private var termsBox: some View {
        GroupBox {
            TimelineView(.periodic(from: .now, by: 30)) { context in
                Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 14, verticalSpacing: 8) {
                    row("Downloads", downloads)
                    row("Works until", "\(share.expiresDate.formatted(date: .abbreviated, time: .shortened)) "
                        + "(\(Format.timeLeft(until: share.expiresDate, now: context.date)) left)")
                    row("Who can open it", access)
                    row("Started", share.createdDate.formatted(date: .abbreviated, time: .shortened))
                    GridRow {
                        Text("SHA-256")
                            .foregroundStyle(.secondary)
                        HStack(alignment: .firstTextBaseline) {
                            Text(share.sha256)
                                .font(.system(.caption, design: .monospaced))
                                .textSelection(.enabled)
                                .lineLimit(2)
                                .fixedSize(horizontal: false, vertical: true)
                            CopyChecksumButton(checksum: share.sha256)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(6)
            HStack {
                Button("Allow One More Download") { store.change(share, addDownloads: 1) }
                Menu("Add Time") {
                    ForEach(Expiry.allCases.filter { $0 != .month }) { expiry in
                        Button(expiry.label) { store.change(share, extendSecs: UInt64(expiry.rawValue)) }
                    }
                }
                .fixedSize()
                Spacer()
            }
            .controlSize(.small)
            .padding([.horizontal, .bottom], 6)
        } label: {
            Label("Terms", systemImage: "checklist")
        }
    }

    private func row(_ name: String, _ value: String) -> some View {
        GridRow {
            Text(name)
                .foregroundStyle(.secondary)
            Text(value)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var downloads: String {
        let active = share.activeDownloads > 0 ? ", \(share.activeDownloads) under way" : ""
        return "\(share.completed) of \(share.maxDownloads) done\(active). The link stops after the last one."
    }

    private var access: String {
        var parts: [String] = []
        if !share.allow.isEmpty {
            parts.append("Only \(share.allow.joined(separator: ", ")), after an emailed PIN")
        }
        if share.passphrase {
            parts.append(parts.isEmpty ? "Anyone with the link and the passphrase" : "and the passphrase")
        }
        return parts.isEmpty ? "Anyone with the link" : parts.joined(separator: ", ")
    }
}

private struct CopyChecksumButton: View {
    let checksum: String
    /// The checksum just copied, for two seconds.
    @State private var copied: String?
    @State private var clearing: Task<Void, Never>?

    var body: some View {
        Button {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(checksum, forType: .string)
            copied = checksum
            clearing?.cancel()
            clearing = Task {
                try? await Task.sleep(for: .seconds(2))
                if !Task.isCancelled {
                    copied = nil
                }
            }
        } label: {
            Label(copied == checksum ? "Copied" : "Copy SHA-256",
                  systemImage: copied == checksum ? "checkmark" : "doc.on.doc")
                .labelStyle(.iconOnly)
        }
        .buttonStyle(.borderless)
        .help("Copy the checksum, so the recipient can check the file arrived whole")
    }
}

/// The icon, name and size of what is or was shared.
struct ItemHeader: View {
    let path: String
    let name: String
    let detail: String

    var body: some View {
        HStack(spacing: 14) {
            Image(nsImage: NSWorkspace.shared.icon(forFile: path))
                .resizable()
                .frame(width: 56, height: 56)
            VStack(alignment: .leading, spacing: 3) {
                Text(name)
                    .font(.title2.weight(.semibold))
                    .lineLimit(2)
                    .truncationMode(.middle)
                Text(detail)
                    .foregroundStyle(.secondary)
                Text(path)
                    .font(.caption)
                    .foregroundStyle(.tertiary)
                    .lineLimit(1)
                    .truncationMode(.head)
                    .textSelection(.enabled)
            }
        }
    }
}

/// What happened to a share, newest last.
struct ActivityList: View {
    let entries: [ActivityEntry]

    var body: some View {
        if !entries.isEmpty {
            GroupBox {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(entries) { entry in
                        HStack(alignment: .firstTextBaseline, spacing: 10) {
                            Image(systemName: entry.symbol)
                                .foregroundStyle(.secondary)
                                .frame(width: 16)
                            Text(entry.text)
                                .fixedSize(horizontal: false, vertical: true)
                            Spacer(minLength: 8)
                            Text(entry.at.formatted(date: .omitted, time: .shortened))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .monospacedDigit()
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(6)
            } label: {
                Label("Activity", systemImage: "clock")
            }
        }
    }
}
