import SwiftUI

/// The main window's new share: a large drop zone, then the share's options.
struct NewSharePane: View {
    @Environment(ShareStore.self) private var store
    /// A folder's file list takes what the window has left, so the form fits and its buttons can be clicked.
    @State private var listHeight = FolderChooser.defaultHeight
    /// The list on screen now (0 when there is none), the form's height with it, and the room in the window.
    @State private var listShown: CGFloat = 0
    @State private var formHeight: CGFloat = 0
    @State private var available: CGFloat = 0

    private static let margin: CGFloat = 24

    var body: some View {
        @Bindable var store = store
        Group {
            if store.newShareItem == nil {
                NewShareView(item: $store.newShareItem, prominent: true, created: created)
                    .padding(Self.margin)
            } else {
                // Centred when it fits; when even the shortest list does not, it scrolls, to the window's edge,
                // rather than hiding the buttons under it.
                ScrollView {
                    NewShareView(item: $store.newShareItem, created: created)
                        .environment(\.folderListHeight, listHeight)
                        .frame(maxWidth: 560)
                        .onPreferenceChange(FolderListShown.self) { listShown = $0 }
                        .onGeometryChange(for: CGFloat.self, of: \.size.height) { formHeight = $0 }
                        .padding(Self.margin)
                        .frame(maxWidth: .infinity, minHeight: available)
                }
                .scrollBounceBehavior(.basedOnSize)
                .onGeometryChange(for: CGFloat.self, of: \.size.height) { available = $0 }
            }
        }
        .onChange(of: [listShown, formHeight, available]) { fit() }
        .onChange(of: store.newShareItem) { listHeight = FolderChooser.defaultHeight }
        .navigationTitle("New Share")
    }

    /// Sizes the list to the room the rest of the form leaves, within its bounds; only while a list is on screen,
    /// as without one the form's height says nothing about it.
    private func fit() {
        guard listShown > 0, formHeight > 0, available > 0 else {
            return
        }
        let rest = formHeight - listShown
        let room = available - 2 * Self.margin - rest
        let fitted = min(max(room, FolderChooser.heights.lowerBound), FolderChooser.heights.upperBound)
        if abs(fitted - listHeight) >= 1 {
            listHeight = fitted
        }
    }

    private func created(_ share: ShareInfo) {
        store.newShareItem = nil
        store.selection = .share(share.id)
    }
}
