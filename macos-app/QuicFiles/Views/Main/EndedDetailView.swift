import SwiftUI

/// A share from the history: why it ended, what happened to it, and sharing it again.
struct EndedDetailView: View {
    @Environment(ShareStore.self) private var store
    let ended: EndedShare

    private var stillThere: Bool { FileManager.default.fileExists(atPath: ended.path) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                ItemHeader(path: ended.path, name: ended.name, detail: Format.bytes(ended.len))
                GroupBox {
                    Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 14, verticalSpacing: 8) {
                        row("Ended", "\(ended.at.formatted(date: .abbreviated, time: .shortened)). \(ended.reason.sentence)")
                        row("Downloads", "\(ended.completed) of \(ended.maxDownloads)")
                        row("Shared", ended.createdAt.formatted(date: .abbreviated, time: .shortened))
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(6)
                } label: {
                    Label("The link no longer works", systemImage: "link.badge.plus")
                }
                ActivityList(entries: ended.activity)
                HStack {
                    Button("Share Again…") { store.startNewShare(URL(fileURLWithPath: ended.path)) }
                        .buttonStyle(.borderedProminent)
                        .disabled(!stillThere)
                    if !stillThere {
                        Text("It is no longer where it was.")
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("Remove from History") { store.forget(ended.id) }
                }
            }
            .padding(24)
            .frame(maxWidth: 680, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .navigationTitle(ended.name)
    }

    private func row(_ name: String, _ value: String) -> some View {
        GridRow {
            Text(name)
                .foregroundStyle(.secondary)
            Text(value)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
