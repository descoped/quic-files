import SwiftUI

/// The main window's new share: a large drop zone, then the share's options.
struct NewSharePane: View {
    @Environment(ShareStore.self) private var store
    /// A folder's file list takes what the window has left, so the form fits and its buttons can be clicked.
    @State private var listHeight = FolderChooser.defaultHeight
    @State private var formHeight: CGFloat = 0
    @State private var available: CGFloat = 0

    var body: some View {
        @Bindable var store = store
        VStack(spacing: 16) {
            if store.newShareItem == nil {
                NewShareView(item: $store.newShareItem, prominent: true, created: created)
            } else {
                // Centred when it fits; when even the shortest list does not, it scrolls rather than hiding the
                // buttons under the window's edge.
                ScrollView {
                    NewShareView(item: $store.newShareItem, created: created)
                        .environment(\.folderListHeight, listHeight)
                        .frame(maxWidth: 560)
                        .onGeometryChange(for: CGFloat.self, of: \.size.height) { formHeight = $0; fit() }
                        .frame(maxWidth: .infinity, minHeight: available)
                }
                .scrollBounceBehavior(.basedOnSize)
                .onGeometryChange(for: CGFloat.self, of: \.size.height) { available = $0; fit() }
            }
        }
        .padding(24)
        .onChange(of: store.newShareItem) { listHeight = FolderChooser.defaultHeight }
        .navigationTitle("New Share")
    }

    /// Grows or shrinks the list by the room left over, within its bounds. Without a list the form's height
    /// does not follow, and the next folder starts from the default again.
    private func fit() {
        guard available > 0, formHeight > 0 else {
            return
        }
        let fitted = min(max(listHeight + available - formHeight, FolderChooser.heights.lowerBound),
                         FolderChooser.heights.upperBound)
        if abs(fitted - listHeight) >= 1 {
            listHeight = fitted
        }
    }

    private func created(_ share: ShareInfo) {
        store.newShareItem = nil
        store.selection = .share(share.id)
    }
}
