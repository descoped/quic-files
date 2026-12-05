import AppKit
import SwiftUI

/// Receive with a transfer key: paste the transfer key the sender gave you, choose where to save, connect.
struct ReceivePane: View {
    @Environment(ShareStore.self) private var store
    @AppStorage(AppSettings.receiveFolder) private var folderPath = ReceivePane.downloads.path
    @State private var transferKey = ""

    static var downloads: URL {
        FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
            ?? FileManager.default.homeDirectoryForCurrentUser
    }

    private var folder: URL { URL(fileURLWithPath: folderPath, isDirectory: true) }
    private var transferKeyOK: Bool { TransferKey.looksValid(transferKey) && !isOwn }
    /// One this Mac made for sending: it goes to the recipient, it cannot be received here.
    private var isOwn: Bool {
        let clean = transferKey.filter { !$0.isWhitespace }
        return !clean.isEmpty && store.direct.transfers.contains { $0.transferKey == clean }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 12) {
                    Image(systemName: "tray.and.arrow.down.fill")
                        .font(.system(size: 34))
                        .foregroundStyle(Color.accentColor)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Receive with a Transfer Key")
                            .font(.title2.weight(.semibold))
                        Text("Paste the transfer key the sender's QuicFiles made for you. The sender must be on this network.")
                            .foregroundStyle(.secondary)
                    }
                }
                DirectBadge()

                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text("Transfer key")
                            .font(.headline)
                        Spacer()
                        // Read only when asked: the clipboard is not looked at on its own.
                        Button("Paste") {
                            transferKey = NSPasteboard.general.string(forType: .string) ?? ""
                        }
                        .controlSize(.small)
                    }
                    TextField("qf1-…", text: $transferKey, axis: .vertical)
                        .font(.system(.body, design: .monospaced))
                        .lineLimit(3...6)
                        .textFieldStyle(.roundedBorder)
                    if isOwn {
                        Text("This is a transfer key this Mac made for sending. Give it to the recipient; "
                            + "it cannot be received here.")
                            .font(.caption)
                            .foregroundStyle(.red)
                            .fixedSize(horizontal: false, vertical: true)
                    } else if !transferKey.isEmpty, !TransferKey.looksValid(transferKey) {
                        Text("This is not a whole transfer key: it starts with qf1- and is a few hundred letters long.")
                            .font(.caption)
                            .foregroundStyle(.red)
                    }
                }

                HStack {
                    Text("Save in")
                    Image(nsImage: NSWorkspace.shared.icon(forFile: folder.path))
                        .resizable()
                        .frame(width: 16, height: 16)
                    Text(folder.lastPathComponent)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Button("Choose…", action: chooseFolder)
                }

                if let error = store.direct.startError {
                    Text(error)
                        .foregroundStyle(.red)
                        .fixedSize(horizontal: false, vertical: true)
                }

                HStack {
                    Text("You see a code to read to the sender, then what they offer, before anything is saved.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    if store.direct.isStarting {
                        ProgressView().controlSize(.small)
                    }
                    Button("Connect", action: connect)
                        .buttonStyle(.borderedProminent)
                        .keyboardShortcut(.defaultAction)
                        .disabled(!transferKeyOK || store.direct.isStarting)
                }
            }
            .padding(24)
            .frame(maxWidth: 560, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .navigationTitle("Receive with a Transfer Key")
        .onAppear {
            store.direct.startError = nil
        }
    }

    private func chooseFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.directoryURL = folder
        panel.prompt = "Save Here"
        if panel.runModal() == .OK, let url = panel.url {
            folderPath = url.path
        }
    }

    private func connect() {
        Task {
            if let started = await store.direct.receive(transferKey: transferKey, into: folder) {
                transferKey = ""
                store.selection = .transfer(started.id)
            }
        }
    }
}
