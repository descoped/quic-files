import AppKit
import SwiftUI

/// Contacts: Macs and PCs paired once, comparing a code; after that, files go between them directly, without
/// transfer keys or codes, and only contacts can offer this Mac files.
struct ContactsPane: View {
    @Environment(ShareStore.self) private var store
    @State private var invite = ""
    @State private var renaming: ContactInfo?
    @State private var newName = ""
    @State private var removing: ContactInfo?

    private var direct: DirectStore { store.direct }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                header
                DirectBadge()
                if let message = direct.contactsMessage {
                    Label(message, systemImage: "info.circle")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                ForEach(direct.pairings) { PairingBox(pairing: $0) }
                pairControls
                contactList
            }
            .padding(24)
            .frame(maxWidth: 680, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .navigationTitle("Contacts")
        .alert("Rename Contact", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } })) {
            TextField("Name", text: $newName)
            Button("Rename") {
                if let renaming, !newName.trimmingCharacters(in: .whitespaces).isEmpty {
                    direct.rename(renaming, to: newName)
                }
                renaming = nil
            }
            Button("Cancel", role: .cancel) { renaming = nil }
        } message: {
            Text("The name you know them by, on this Mac only.")
        }
        .confirmationDialog(
            "Remove \(removing?.name ?? "")?",
            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } })
        ) {
            Button("Remove", role: .destructive) {
                if let removing {
                    direct.remove(removing)
                }
                removing = nil
            }
        } message: {
            Text("They can no longer offer you files, and you send to them with a transfer key and a code again. "
                + "To be contacts again, you pair again.")
        }
    }

    private var header: some View {
        HStack(spacing: 12) {
            Image(systemName: "person.2.fill")
                .font(.system(size: 30))
                .foregroundStyle(Color.accentColor)
            VStack(alignment: .leading, spacing: 2) {
                Text("Contacts")
                    .font(.title2.weight(.semibold))
                Text("Pair once with another QuicFiles, comparing a code. After that, files go between you "
                    + "directly, without transfer keys or codes.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var pairControls: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Button {
                        direct.invite()
                    } label: {
                        Label("Make an Invite", systemImage: "person.badge.plus")
                    }
                    .buttonStyle(.borderedProminent)
                    Text("makes an invite for you to give them.")
                        .foregroundStyle(.secondary)
                }
                HStack {
                    TextField("Or paste an invite you were given (qf1p-…)", text: $invite)
                        .font(.system(.body, design: .monospaced))
                        .textFieldStyle(.roundedBorder)
                        .onSubmit(join)
                    Button("Join", action: join)
                        .disabled(!Invite.looksValid(invite))
                }
                if !invite.isEmpty, !Invite.looksValid(invite) {
                    Text("This is not a whole invite: it starts with qf1p- and is a few hundred letters long.")
                        .font(.caption)
                        .foregroundStyle(.red)
                }
            }
            .padding(6)
        }
    }

    @ViewBuilder
    private var contactList: some View {
        if direct.contacts.isEmpty {
            Text("No contacts yet.")
                .foregroundStyle(.secondary)
        } else {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(direct.contacts) { contact in
                    ContactRow(contact: contact) {
                        newName = contact.name
                        renaming = contact
                    } remove: {
                        removing = contact
                    }
                    if contact.id != direct.contacts.last?.id {
                        Divider()
                    }
                }
            }
            .padding(.horizontal, 10)
            .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: 8))
        }
    }

    private func join() {
        guard Invite.looksValid(invite) else {
            return
        }
        direct.join(invite)
        invite = ""
    }
}

private struct ContactRow: View {
    @Environment(ShareStore.self) private var store
    let contact: ContactInfo
    let rename: () -> Void
    let remove: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "person.crop.circle.fill")
                .font(.title2)
                .foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 2) {
                Text(contact.name)
                    .font(.headline)
                Text(seen)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            Button("Send Files…") {
                store.direct.sendTo = contact.id
                store.startNewShare(nil)
            }
            Menu {
                Button("Rename…", action: rename)
                Button("Remove…", role: .destructive, action: remove)
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .menuStyle(.borderlessButton)
            .fixedSize()
        }
        .padding(.vertical, 8)
    }

    private var seen: String {
        guard contact.lastSeen > 0 else {
            return "Paired"
        }
        let date = Date(timeIntervalSince1970: TimeInterval(contact.lastSeen))
        return "Last seen " + date.formatted(.relative(presentation: .named))
    }
}

/// A pairing under way: the invite to give, or the code to compare.
private struct PairingBox: View {
    @Environment(ShareStore.self) private var store
    let pairing: PairingInfo
    @State private var copied = false

    private var direct: DirectStore { store.direct }
    private var other: String { pairing.peer ?? "the other person" }

    var body: some View {
        switch pairing.state {
        case .confirmCode:
            CodeBox(
                code: pairing.code ?? "",
                title: "\(other.capitalizedFirst) wants to become a contact",
                text: "Ask them to read you the code on their screen. Accept only if it is the same: if not, "
                    + "someone else has the invite."
            ) {
                HStack {
                    // No Return shortcut: a code is confirmed by comparing it, never by a stray key.
                    Button("Codes Match, Add") { direct.answer(pairing, accept: true) }
                        .buttonStyle(.borderedProminent)
                    Button("Not the Same", role: .destructive) { direct.answer(pairing, accept: false) }
                    Spacer()
                    // A way out in every state: the answer buttons do nothing once the other side has left.
                    Button("Cancel") { direct.cancel(pairing) }
                        .help("Stop: the invite stops working at once")
                }
            }
        case .showCode:
            CodeBox(
                code: pairing.code ?? "",
                title: "Read this code to \(other)",
                text: "By phone or in person. You become contacts once they confirm it is the code they see."
            ) {
                HStack {
                    Waiting(text: "Waiting for \(other) to confirm…")
                    Spacer()
                    Button("Cancel") { direct.cancel(pairing) }
                }
            }
        default:
            if pairing.role == .invite {
                inviteBox
            } else {
                GroupBox {
                    HStack {
                        Waiting(text: "Connecting to \(other)…")
                        Spacer()
                        Button("Cancel") { direct.cancel(pairing) }
                    }
                    .padding(6)
                }
            }
        }
    }

    private var inviteBox: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 10) {
                Text("Give the other person this invite, privately")
                    .font(.headline)
                Text(pairing.invite ?? "")
                    .font(.system(.body, design: .monospaced))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.background, in: RoundedRectangle(cornerRadius: 6))
                HStack {
                    Button {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(pairing.invite ?? "", forType: .string)
                        copied = true
                    } label: {
                        Label(copied ? "Copied" : "Copy Invite", systemImage: copied ? "checkmark" : "doc.on.doc")
                    }
                    .buttonStyle(.borderedProminent)
                    if let invite = pairing.invite {
                        ShareLink(item: invite) {
                            Label("Send…", systemImage: "square.and.arrow.up")
                        }
                    }
                    Spacer()
                    Button("Cancel") { direct.cancel(pairing) }
                }
                Text("They open QuicFiles, choose Contacts and paste it in Join. You then compare a code once, and "
                    + "never again. It works once, and only while QuicFiles runs here.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                // Why it is waiting again: a code that was not the same, or someone who left before the end.
                if let message = pairing.message {
                    Label(message, systemImage: "info.circle")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Waiting(text: "Waiting for the other person to join…")
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(6)
        }
    }
}
