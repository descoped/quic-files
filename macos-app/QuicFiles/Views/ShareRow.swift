import SwiftUI

/// One running share: what it is, its link, how it stands, and its buttons.
struct ShareRow: View {
    @Environment(ShareStore.self) private var store
    let share: ShareInfo
    @State private var showingQR = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Image(systemName: share.zippedFiles == nil ? "doc" : "folder")
                    .foregroundStyle(.secondary)
                Text(share.name)
                    .font(.headline)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer()
                Text(Format.bytes(share.len))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
            }

            TimelineView(.periodic(from: .now, by: 30)) { context in
                HStack(spacing: 6) {
                    Text(Format.downloads(share))
                    Text("·")
                    Text("\(Format.timeLeft(until: share.expiresDate, now: context.date)) left")
                    if let access = Format.access(share) {
                        Text("·")
                        Label(access, systemImage: "lock.fill")
                            .labelStyle(.titleAndIcon)
                    }
                }
                .font(.callout)
                .foregroundStyle(.secondary)
            }

            if let transfer = store.transfers[share.id] {
                VStack(alignment: .leading, spacing: 2) {
                    ProgressView(value: transfer.fraction)
                    Text(
                        "\(Int(transfer.fraction * 100))%  ·  \(Format.bytes(transfer.sent)) of \(Format.bytes(transfer.len))"
                            + "  ·  \(Format.bytes(transfer.bytesPerSec))/s"
                    )
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
                }
            } else if let activity = store.activity[share.id] {
                Text(activity)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            HStack(spacing: 8) {
                Text(share.pending ? "Waiting for Cloudflare" : share.copyText)
                    .font(.system(.caption, design: .monospaced))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
                    .foregroundStyle(.secondary)
                Spacer(minLength: 4)
                Button {
                    store.copy(share)
                } label: {
                    Label(store.copiedShareID == share.id ? "Copied" : share.copyTitle,
                          systemImage: store.copiedShareID == share.id ? "checkmark" : "doc.on.doc")
                }
                .help(share.curl == nil ? "Copy the link" : "Copy the curl command to paste into the other device's terminal")
                if share.curl == nil, !share.pending {
                    qrButton
                } else if share.curlWindows != nil {
                    Button {
                        store.copyForWindows(share)
                    } label: {
                        Label(store.copiedWindowsShareID == share.id ? "Copied" : "Windows",
                              systemImage: store.copiedWindowsShareID == share.id ? "checkmark" : "doc.on.doc")
                    }
                    .help("Copy the curl command for Windows PowerShell or the Command Prompt")
                }
                Button(role: .destructive) {
                    store.stop(share)
                } label: {
                    Label("Stop", systemImage: "xmark.circle")
                        .labelStyle(.iconOnly)
                }
                .help("Stop sharing: the link stops working at once")
            }
            .controlSize(.small)
        }
        .padding(10)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
        .accessibilityElement(children: .contain)
    }

    private var qrButton: some View {
        Button {
            showingQR.toggle()
        } label: {
            Label("QR code", systemImage: "qrcode")
                .labelStyle(.iconOnly)
        }
        .help("Show the link as a QR code")
        .popover(isPresented: $showingQR, arrowEdge: .bottom) {
            VStack(spacing: 10) {
                QRCodeView(text: share.link)
                Text("Scan to open the link on a phone.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            .padding()
        }
    }
}
