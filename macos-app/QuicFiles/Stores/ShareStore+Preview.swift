#if DEBUG
import Foundation

extension ShareStore {
    /// A store with sample shares, for previews and the rendering test. Starts no daemon.
    static func preview() -> ShareStore {
        let store = ShareStore(persistHistory: false)
        store.notificationsOn = false
        store.direct.client = { throw DaemonError.message("Preview") }
        store.markReadyForPreview()
        let now = UInt64(Date().timeIntervalSince1970)
        let trip = ShareInfo(
            id: "6db31a8d", name: "Trip photos.zip", path: "/Users/me/Pictures/Trip photos", len: 432_300_000,
            zippedFiles: 214, sha256: "90404efe", link: "https://quiet-river-1234.trycloudflare.com/9f2c4be41a",
            createdAt: now, expiresAt: now + 86_000, maxDownloads: 1, completed: 0,
            allow: ["name@example.com"], passphrase: true, activeDownloads: 0, sealed: true
        )
        let report = ShareInfo(
            id: "a1b2c3d4", name: "Quarterly report.pdf", path: "/Users/me/Documents/Quarterly report.pdf",
            len: 2_100_000, zippedFiles: nil, sha256: "3f9a", link: "https://silver-lake-77.trycloudflare.com/77ab01",
            createdAt: now, expiresAt: now + 2_700, maxDownloads: 3, completed: 1,
            allow: [], passphrase: false, activeDownloads: 0, sealed: true
        )
        store.apply(.shareStarted(report))
        store.apply(.shareStarted(trip))
        store.apply(.downloadStarted(id: trip.id, from: "198.51.100.23", resumedAtPercent: nil))
        store.apply(.progress(id: trip.id, sent: 272_000_000, len: trip.len, bytesPerSec: 8_100_000))
        store.apply(.downloadCompleted(id: report.id, completed: 1, maxDownloads: 3))
        store.apply(.shareStarted(ShareInfo(
            id: "old1", name: "Contract draft.docx", path: "/x", len: 80_000, zippedFiles: nil, sha256: "0",
            link: "https://x/y", createdAt: now, expiresAt: now, maxDownloads: 1, completed: 1, allow: [],
            passphrase: false, activeDownloads: 0, sealed: true
        )))
        store.apply(.shareEnded(id: "old1", reason: .limitReached))
        return store
    }
}
#endif
