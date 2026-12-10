import SwiftUI

/// The tree of a folder with a checkbox on every file and folder, to share all of it or a part.
struct FolderChooser: View {
    let selection: FolderSelection
    @Environment(\.folderListHeight) private var height

    static let defaultHeight: CGFloat = 240
    /// The main window fits the list between these, so the buttons under it stay in the window.
    static let heights: ClosedRange<CGFloat> = 120...480

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(summary)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
                Spacer()
                Button("All") { selection.chooseAll() }
                    .disabled(selection.isEverything)
                Button("None") { selection.chooseNone() }
                    .disabled(selection.chosenFiles == 0)
            }
            .controlSize(.small)

            if let root = selection.root {
                if (root.children ?? []).isEmpty {
                    Text("The folder is empty.")
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, minHeight: 60)
                } else {
                    List {
                        OutlineGroup(root.children ?? [], children: \.children) { node in
                            FileRow(node: node, selection: selection)
                        }
                    }
                    .listStyle(.bordered)
                    .alternatingRowBackgrounds()
                    .frame(height: height)
                    .preference(key: FolderListShown.self, value: height)
                }
            } else if let error = selection.loadError {
                Label(error, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, minHeight: 60)
            } else {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Reading the folder…").foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, minHeight: 60)
            }
        }
    }

    private var summary: String {
        guard let root = selection.root else {
            return ""
        }
        let total = root.files.count
        if selection.isEverything {
            return "All \(total) file\(total == 1 ? "" : "s") · \(Format.bytes(root.size))"
        }
        return "\(selection.chosenFiles) of \(total) files · \(Format.bytes(selection.chosenSize))"
    }
}

/// The height of the file list on screen; 0 while there is none (reading the folder, an empty folder, a file).
struct FolderListShown: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

extension EnvironmentValues {
    /// The height of a folder's file list; the main window sets it to what it has room for.
    @Entry var folderListHeight = FolderChooser.defaultHeight
}

private struct FileRow: View {
    let node: FileNode
    let selection: FolderSelection

    var body: some View {
        HStack(spacing: 6) {
            Button {
                selection.toggle(node)
            } label: {
                Image(systemName: symbol)
                    .foregroundStyle(selection.state(of: node) == .none ? Color.secondary : Color.accentColor)
                    .font(.body)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(selection.state(of: node) == .none ? "Share \(node.name)" : "Leave out \(node.name)")
            Image(systemName: node.isFolder ? "folder" : "doc")
                .foregroundStyle(.secondary)
            Text(node.name)
                .lineLimit(1)
                .truncationMode(.middle)
                .foregroundStyle(selection.state(of: node) == .none ? .secondary : .primary)
            Spacer(minLength: 8)
            Text(Format.bytes(node.size))
                .font(.caption)
                .foregroundStyle(.secondary)
                .monospacedDigit()
        }
        .contentShape(Rectangle())
        .onTapGesture { selection.toggle(node) }
    }

    private var symbol: String {
        switch selection.state(of: node) {
        case .all: "checkmark.square.fill"
        case .some: "minus.square.fill"
        case .none: "square"
        }
    }
}
