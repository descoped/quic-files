import AppKit
import SwiftUI

/// Receive from a friend: paste the ticket they gave you, choose where to save, connect.
struct ReceivePane: View {
    @Environment(ShareStore.self) private var store
    @AppStorage(AppSettings.receiveFolder) private var folderPath = ReceivePane.downloads.path
    @State private var ticket = ""

    static var downloads: URL {
        FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
            ?? FileManager.default.homeDirectoryForCurrentUser
    }

    private var folder: URL { URL(fileURLWithPath: folderPath, isDirectory: true) }
    private var ticketOK: Bool { Ticket.looksValid(ticket) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 12) {
                    Image(systemName: "tray.and.arrow.down.fill")
                        .font(.system(size: 34))
                        .foregroundStyle(Color.accentColor)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Receive from a Friend")
                            .font(.title2.weight(.semibold))
                        Text("Paste the ticket your friend's QuicFiles made for you.")
                            .foregroundStyle(.secondary)
                    }
                }
                DirectBadge()

                VStack(alignment: .leading, spacing: 6) {
                    Text("Ticket")
                        .font(.headline)
                    TextField("qf1-…", text: $ticket, axis: .vertical)
                        .font(.system(.body, design: .monospaced))
                        .lineLimit(3...6)
                        .textFieldStyle(.roundedBorder)
                    if !ticket.isEmpty, !ticketOK {
                        Text("This is not a whole ticket: it starts with qf1- and is a few hundred letters long.")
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
                    Text("You see a code to read to your friend, then what they offer, before anything is saved.")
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
                        .disabled(!ticketOK || store.direct.isStarting)
                }
            }
            .padding(24)
            .frame(maxWidth: 560, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .navigationTitle("Receive from a Friend")
        .onAppear {
            store.direct.startError = nil
            // A ticket just copied from a chat is most likely the one to use.
            if ticket.isEmpty, let copied = NSPasteboard.general.string(forType: .string), Ticket.looksValid(copied) {
                ticket = copied
            }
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
            if let started = await store.direct.receive(ticket: ticket, into: folder) {
                ticket = ""
                store.selection = .transfer(started.id)
            }
        }
    }
}
