import SwiftUI

/// The window under the menu bar icon.
struct MenuView: View {
    @Environment(ShareStore.self) private var store
    @State private var item: URL?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            header
            connectionBanner
            NewShareView(item: $item) { _ in item = nil }
            sharesList
            endedList
        }
        .padding(14)
        .frame(width: 400)
    }

    private var header: some View {
        HStack {
            Text("QuicFiles")
                .font(.title3.weight(.semibold))
            Spacer()
            SettingsMenu()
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
    private var sharesList: some View {
        if !store.shares.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                Text(store.shares.count == 1 ? "Shared now" : "Shared now (\(store.shares.count))")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.secondary)
                ScrollView {
                    VStack(spacing: 8) {
                        ForEach(store.shares.reversed()) { share in
                            ShareRow(share: share)
                        }
                    }
                }
                .frame(maxHeight: 420)
                .fixedSize(horizontal: false, vertical: true)
            }
        } else if store.connection == .ready {
            Text(
                "Nothing is shared. A link works only for the file you pick, and stops working after the download, "
                    + "the time you set, or when you stop it."
            )
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    @ViewBuilder
    private var endedList: some View {
        if !store.ended.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text("Ended")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button("Clear") { store.clearEnded() }
                        .buttonStyle(.link)
                        .font(.caption)
                }
                ForEach(store.ended.prefix(5)) { share in
                    HStack(alignment: .firstTextBaseline) {
                        Text(share.name)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Text(share.reason.sentence)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                        Spacer()
                        Text(share.at, format: .relative(presentation: .named))
                            .foregroundStyle(.tertiary)
                            .monospacedDigit()
                    }
                    .font(.caption)
                }
            }
        }
    }
}

/// The window, settings and quitting, behind the gear.
private struct SettingsMenu: View {
    @Environment(ShareStore.self) private var store
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Menu {
            Button("Open QuicFiles") {
                AppDelegate.activateForWindow()
                openWindow(id: MainWindowID.value)
            }
            SettingsLink { Text("Settings…") }
            Divider()
            Button("Stop All Shares") { store.stopAll() }
                .disabled(store.shares.isEmpty)
            Divider()
            Button("Quit QuicFiles") { NSApp.terminate(nil) }
                .keyboardShortcut("q")
            Button("Quit and Stop Service") { store.quitAndStopSharing() }
                .keyboardShortcut("q", modifiers: [.command, .option])
        } label: {
            Image(systemName: "gearshape")
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .accessibilityLabel("Settings")
        .onAppear {
            AppDelegate.registerOpenMainWindow { openWindow(id: MainWindowID.value) }
        }
    }
}

#if DEBUG
#Preview {
    MenuView()
        .environment(ShareStore.preview())
}
#endif
