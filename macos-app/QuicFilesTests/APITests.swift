import Foundation
import Testing
@testable import QuicFiles

/// The app must read what the daemon writes. These strings are the daemon's own output, recorded from
/// `GET /v1/events` and `POST /v1/shares`.
struct APITests {
    private let decoder = APICoding.decoder()

    private func event(_ json: String) throws -> DaemonEvent {
        try decoder.decode(DaemonEvent.self, from: Data(json.utf8))
    }

    @Test func readsEveryEvent() throws {
        #expect(try event(#"{"type":"download_started","id":"6af244ef","from":"this Mac","resumed_at_percent":null}"#)
            == .downloadStarted(id: "6af244ef", from: "this Mac", resumedAtPercent: nil))
        #expect(try event(#"{"type":"download_started","id":"a","from":"198.51.100.23","resumed_at_percent":49}"#)
            == .downloadStarted(id: "a", from: "198.51.100.23", resumedAtPercent: 49))
        #expect(try event(#"{"type":"progress","id":"6af244ef","sent":25690112,"len":40012446,"bytes_per_sec":11025382}"#)
            == .progress(id: "6af244ef", sent: 25_690_112, len: 40_012_446, bytesPerSec: 11_025_382))
        #expect(try event(#"{"type":"download_completed","id":"6af244ef","completed":1,"max_downloads":1}"#)
            == .downloadCompleted(id: "6af244ef", completed: 1, maxDownloads: 1))
        #expect(try event(#"{"type":"download_interrupted","id":"e3c90551","percent":31}"#)
            == .downloadInterrupted(id: "e3c90551", percent: 31))
        #expect(try event(#"{"type":"wrong_passphrase","id":"a","count":1,"max":5}"#)
            == .wrongPassphrase(id: "a", count: 1, max: 5))
        #expect(try event(#"{"type":"share_ended","id":"6af244ef","reason":"limit_reached"}"#)
            == .shareEnded(id: "6af244ef", reason: .limitReached))
    }

    @Test func toleratesEventsItDoesNotKnow() throws {
        #expect(try event(#"{"type":"something_new","id":"a"}"#) == .unknown("something_new"))
    }

    @Test func readsAShare() throws {
        let json = #"""
        {"id":"6db31a8d","name":"Trip photos.zip","path":"/Users/me/Trip photos","len":2001107,"zipped_files":2,
         "sha256":"90404efea59da73d1789d048e9d3a90157bbc31c9d5e1086f0f491673c66e75d",
         "link":"https://quiet-river-1234.trycloudflare.com/acb0","created_at":1796414000,"expires_at":1796421200,
         "max_downloads":2,"completed":0,"allow":["name@example.com"],"passphrase":true,"active_downloads":0}
        """#
        let share = try decoder.decode(ShareInfo.self, from: Data(json.utf8))
        #expect(share.zippedFiles == 2)
        #expect(share.maxDownloads == 2)
        #expect(share.allow == ["name@example.com"])
        #expect(Format.access(share) == "Email PIN + Passphrase")
        #expect(Format.downloads(share) == "0 of 2 downloads")
    }

    @Test func writesARequestTheDaemonReads() throws {
        let request = CreateShare(path: "/tmp/a b.pdf", expiresSecs: 3600, maxDownloads: 1, allow: [], passphrase: nil)
        let json = try JSONSerialization.jsonObject(with: APICoding.encoder().encode(request)) as? [String: Any]
        #expect(json?["expires_secs"] as? Int == 3600)
        #expect(json?["max_downloads"] as? Int == 1)
        #expect(json?["path"] as? String == "/tmp/a b.pdf")
        #expect(json?["passphrase"] == nil)
    }
}

struct FormatTests {
    @Test func timeLeft() {
        let now = Date(timeIntervalSince1970: 0)
        #expect(Format.timeLeft(until: now.addingTimeInterval(30), now: now) == "less than a minute")
        #expect(Format.timeLeft(until: now.addingTimeInterval(45 * 60), now: now) == "45m")
        #expect(Format.timeLeft(until: now.addingTimeInterval(3 * 3600 + 12 * 60), now: now) == "3h 12m")
        #expect(Format.timeLeft(until: now.addingTimeInterval(2 * 86_400 + 3 * 3600), now: now) == "2d 3h")
    }

    @Test func emails() {
        #expect(
            Format.emails(from: "a@example.com, b@example.org\n*@example.net")
                == ["a@example.com", "b@example.org", "*@example.net"]
        )
        #expect(Format.isEmailLike("*@example.com"))
        #expect(!Format.isEmailLike("example.com"))
        #expect(!Format.isEmailLike("a@b"))
    }
}

struct StoreTests {
    @Test func followsAShareThroughItsEvents() throws {
        let store = ShareStore(persistHistory: false)
        let share = try APICoding.decoder().decode(ShareInfo.self, from: Data(#"""
        {"id":"s1","name":"report.pdf","path":"/r.pdf","len":100,"zipped_files":null,"sha256":"00","link":"https://x/t",
         "created_at":0,"expires_at":99999999999,"max_downloads":1,"completed":0,"allow":[],"passphrase":false,
         "active_downloads":0}
        """#.utf8))
        store.notificationsOn = false
        store.apply(.shareStarted(share))
        store.apply(.downloadStarted(id: "s1", from: "198.51.100.23", resumedAtPercent: nil))
        store.apply(.progress(id: "s1", sent: 50, len: 100, bytesPerSec: 10))
        #expect(store.transfers["s1"]?.fraction == 0.5)
        #expect(store.shares.first?.activeDownloads == 1)
        store.apply(.downloadCompleted(id: "s1", completed: 1, maxDownloads: 1))
        #expect(store.transfers["s1"] == nil)
        #expect(store.shares.first?.completed == 1)
        store.apply(.shareEnded(id: "s1", reason: .limitReached))
        #expect(store.shares.isEmpty)
        #expect(store.ended.first?.name == "report.pdf")
        #expect(store.ended.first?.reason == .limitReached)
    }
}

struct FolderSelectionTests {
    /// Trip/{day 1/{a.jpg, raw/a.dng}, day 2/b.jpg, notes.txt}
    private func trip() throws -> URL {
        let root = FileManager.default.temporaryDirectory.appending(path: "sel-\(UUID().uuidString)/Trip")
        for dir in ["day 1/raw", "day 2"] {
            try FileManager.default.createDirectory(at: root.appending(path: dir), withIntermediateDirectories: true)
        }
        let files = [("day 1/a.jpg", "a"), ("day 1/raw/a.dng", "raw"), ("day 2/b.jpg", "b"), ("notes.txt", "n")]
        for (file, text) in files {
            try Data(text.utf8).write(to: root.appending(path: file))
        }
        try Data("junk".utf8).write(to: root.appending(path: ".DS_Store"))
        return root
    }

    @Test func everythingIsChosenAtFirst() async throws {
        let selection = FolderSelection(folder: try trip())
        await selection.load()
        #expect(selection.chosenFiles == 4)
        #expect(selection.isEverything)
        #expect(selection.include == ["day 1/a.jpg", "day 1/raw/a.dng", "day 2/b.jpg", "notes.txt"])
    }

    @Test func aFolderThatCannotBeReadIsAnErrorNotAnEmptyFolder() async throws {
        for locked in ["", "day 1/raw"] {
            let folder = try trip()
            let path = locked.isEmpty ? folder.path : folder.appending(path: locked).path
            try FileManager.default.setAttributes([.posixPermissions: 0o000], ofItemAtPath: path)
            defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: path) }
            let selection = FolderSelection(folder: folder)
            await selection.load()
            #expect(selection.root == nil)
            let error = try #require(selection.loadError)
            #expect(error.contains(locked.isEmpty ? "Trip" : "raw"))
        }
    }

    @Test func aFileThatTurnsUpLaterIsNotShared() async throws {
        let folder = try trip()
        let selection = FolderSelection(folder: folder)
        await selection.load()
        try Data("later".utf8).write(to: folder.appending(path: "day 2/later.jpg"))
        #expect(!selection.include.contains("day 2/later.jpg"))
        #expect(selection.include.count == 4)
    }

    @Test func sendsEachChosenFile() async throws {
        let selection = FolderSelection(folder: try trip())
        await selection.load()
        let root = try #require(selection.root)
        let day1 = try #require(root.children?.first { $0.name == "day 1" })
        let day2 = try #require(root.children?.first { $0.name == "day 2" })
        let photo = try #require(day1.children?.first { $0.name == "a.jpg" })
        selection.toggle(day2)
        selection.toggle(photo)
        #expect(selection.state(of: day1) == .some)
        #expect(selection.state(of: day2) == .none)
        #expect(selection.include == ["day 1/raw/a.dng", "notes.txt"])
        #expect(selection.chosenFiles == 2)
        selection.toggle(day1)
        #expect(selection.state(of: day1) == .all)
        selection.chooseNone()
        #expect(selection.chosenFiles == 0)
    }

    @Test func readsChangesAndWritesIncludes() throws {
        let share = #"{"id":"a","name":"x","path":"/x","len":1,"zipped_files":null,"sha256":"0","link":"l","#
            + #""created_at":1,"expires_at":2,"max_downloads":3,"completed":0,"allow":[],"passphrase":false,"#
            + #""active_downloads":0}"#
        let json = Data(#"{"type":"share_changed","share":\#(share)}"#.utf8)
        let event = try APICoding.decoder().decode(DaemonEvent.self, from: json)
        guard case .shareChanged(let info) = event else {
            Issue.record("not a change: \(event)")
            return
        }
        #expect(info.maxDownloads == 3)
        let body = try APICoding.encoder().encode(ChangeShare(addDownloads: 1, extendSecs: 60))
        let fields = try #require(try JSONSerialization.jsonObject(with: body) as? [String: Any])
        #expect(fields["add_downloads"] as? Int == 1)
        #expect(fields["extend_secs"] as? Int == 60)
    }
}
