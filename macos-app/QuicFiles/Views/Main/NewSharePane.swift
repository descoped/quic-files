import SwiftUI

/// The main window's new share: a large drop zone, then the share's options.
struct NewSharePane: View {
    @Environment(ShareStore.self) private var store

    var body: some View {
        @Bindable var store = store
        VStack(spacing: 16) {
            if store.newShareItem == nil {
                NewShareView(item: $store.newShareItem, prominent: true, created: created)
            } else {
                Spacer()
                NewShareView(item: $store.newShareItem, created: created)
                    .frame(maxWidth: 560)
                Spacer()
            }
        }
        .padding(24)
        .navigationTitle("New Share")
    }

    private func created(_ share: ShareInfo) {
        store.newShareItem = nil
        store.selection = .share(share.id)
    }
}
