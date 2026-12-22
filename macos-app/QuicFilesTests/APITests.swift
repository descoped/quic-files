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
        // A service from before sealed links leaves `sealed` out: its links were plain, as the Rust type reads it.
        #expect(!share.sealed)
        for sealed in [true, false] {
            let marked = json.replacingOccurrences(of: #""active_downloads":0"#,
                                                   with: #""active_downloads":0,"sealed":\#(sealed)"#)
            #expect(try decoder.decode(ShareInfo.self, from: Data(marked.utf8)).sealed == sealed)
        }
    }

    /// A `--local` link opens only on this Mac; a network link is never one, whatever its address.
    @Test func knowsALinkOnlyThisMacOpens() {
        for link in ["http://127.0.0.1:52011/9f2c#key", "http://[::1]:8080/9f2c", "http://localhost:1/x", "http://127.8.0.1"] {
            #expect(ShareInfo.isLoopbackLink(link), "\(link)")
        }
        for link in ["https://quiet-river-1234.trycloudflare.com/acb0#k", "https://198.51.100.20:4433/abc",
                     "http://127.example.com/x", "http://[::2]:8080/x", "http://localhost.example.com/"] {
            #expect(!ShareInfo.isLoopbackLink(link), "\(link)")
        }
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

    /// As the service counts (`engine::validate`): it refuses "øøøøø", and takes three letters with a combining accent.
    @Test func passphraseLength() {
        #expect(Format.isPassphraseLongEnough("123456"))
        #expect(Format.isPassphraseLongEnough("e\u{301}e\u{301}e\u{301}"))
        #expect(!Format.isPassphraseLongEnough("12345"))
        #expect(!Format.isPassphraseLongEnough("øøøøø"))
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

    /// Try Again while the service does not answer: the attempt it replaces is cancelled, and a cancelled
    /// request is no failure to show over the new attempt.
    @Test(.timeLimit(.minutes(1))) func tryAgainIsNoFailure() async throws {
        let silent = try SilentPort()
        let store = ShareStore(persistHistory: false)
        store.connect = { DaemonClient(control: ControlInfo(port: silent.port, token: "t", pid: 1)) }
        store.start()
        try await Task.sleep(for: .milliseconds(300)) // the first attempt waits for an answer
        store.retry()
        try await Task.sleep(for: .milliseconds(300))
        #expect(store.connection == .connecting)
        silent.close()
        await store.stopService()
    }
}

/// A TCP port on 127.0.0.1 that takes connections and never answers, as a service that hangs.
private struct SilentPort {
    let fd: Int32
    let port: UInt16

    init() throws {
        fd = socket(AF_INET, SOCK_STREAM, 0)
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_addr.s_addr = inet_addr("127.0.0.1")
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        let fd = fd
        let listening = withUnsafeMutablePointer(to: &addr) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { address in
                bind(fd, address, len) == 0 && listen(fd, 8) == 0 && getsockname(fd, address, &len) == 0
            }
        }
        guard fd >= 0, listening else {
            if fd >= 0 {
                Darwin.close(fd)
            }
            throw DaemonError.message("no port to listen on")
        }
        port = UInt16(bigEndian: addr.sin_port)
    }

    func close() {
        Darwin.close(fd)
    }
}

/// The public address in Settings is what the service reads as an IP address (Rust's `IpAddr`), or it is
/// refused before it is sent: the service's refusal reads as an app of another version.
struct PublicAddressTests {
    @Test func takesWhatTheServiceTakes() {
        let taken = [
            "203.0.113.10": "203.0.113.10", " 203.0.113.10 \n": "203.0.113.10", "0.0.0.0": "0.0.0.0",
            "255.255.255.255": "255.255.255.255", "2001:db8::1": "2001:db8::1", "::1": "::1", "::": "::",
            "::ffff:203.0.113.10": "::ffff:203.0.113.10", "FE80::1": "FE80::1", "1:2:3:4:5:6:7:8": "1:2:3:4:5:6:7:8",
        ]
        for (typed, address) in taken {
            #expect(MeInfo.publicAddress(typed) == address, "\(typed)")
        }
        let refused = [
            "", " ", "1", "203.0.113", "010.0.0.1", "1.2.3.04", "256.1.1.1", "1.2.3.4.5", "1..2.3", "0x7f.0.0.1",
            "fe80::1%en0", "2001:db8::1%lo0", "[::1]", "::ffff:010.0.0.1", "2001:db8::g", "1.2.3.4 5", "+1.2.3.4",
            "\u{0661}.2.3.4", "1:2:3:4:5:6:7:8:9", "12345::1", "example.com",
        ]
        for typed in refused {
            #expect(MeInfo.publicAddress(typed) == nil, "\(typed)")
        }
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

    /// Cancel, or another folder in the form: the rest of a large folder is not read for nobody.
    @Test func readingStopsWhenItIsCancelled() async throws {
        let selection = FolderSelection(folder: try trip())
        let loading = Task { await selection.load() }
        loading.cancel()
        await loading.value
        #expect(selection.root == nil)
        #expect(selection.loadError == nil)
    }

    /// A named pipe (or a socket, or a device) is no file: the service shares only regular files, so the
    /// chooser must not offer it, nor count it.
    @Test func onlyRegularFilesAreOffered() async throws {
        let folder = try trip()
        #expect(mkfifo(folder.appending(path: "day 2/pipe").path, 0o600) == 0)
        let selection = FolderSelection(folder: folder)
        await selection.load()
        #expect(selection.include == ["day 1/a.jpg", "day 1/raw/a.dng", "day 2/b.jpg", "notes.txt"])
        #expect(selection.chosenFiles == 4)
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

    /// A link whose name Cloudflare has yet to publish is pending until the service says it opens.
    @Test func aPendingLinkOpensLater() throws {
        let share = #"{"id":"a","name":"x","path":"/x","len":1,"zipped_files":null,"sha256":"0","link":"l","#
            + #""created_at":1,"expires_at":2,"max_downloads":3,"completed":0,"allow":[],"passphrase":false,"#
            + #""active_downloads":0,"pending":true}"#
        let store = ShareStore(persistHistory: false)
        store.notificationsOn = false
        for json in [#"{"type":"share_started","share":\#(share)}"#, #"{"type":"link_ready","id":"a"}"#] {
            #expect(store.shares.first?.pending ?? true)
            store.apply(try APICoding.decoder().decode(DaemonEvent.self, from: Data(json.utf8)))
        }
        #expect(store.shares.first?.pending == false)
        #expect(store.activity["a"] == "The link opens now.")
    }

    /// What is said once a new link is on the clipboard, for each kind of link.
    @Test func tellsWhatWasCopied() throws {
        func share(_ link: String, _ more: String = "") throws -> ShareInfo {
            let json = #"{"id":"a","name":"x","path":"/x","len":1,"zipped_files":null,"sha256":"0","created_at":1,"#
                + #""expires_at":2,"max_downloads":3,"completed":0,"allow":[],"passphrase":false,"#
                + #""active_downloads":0,"link":"\#(link)"\#(more)}"#
            return try APICoding.decoder().decode(ShareInfo.self, from: Data(json.utf8))
        }
        let link = "https://quiet-river-1234.trycloudflare.com/t#k"
        #expect(try share(link).copiedNote == "Link copied.")
        #expect(try share(link, #","pending":true"#).copiedNote == ShareInfo.pendingText)
        #expect(try share(link, #","pending":true"#).copyTitle == "Copy Link Anyway")
        #expect(try share(link).copyTitle == "Copy Link")
        #expect(try share("http://127.0.0.1:8080/t").copiedNote == nil)
        let curl = try share("https://203.0.113.5:8443/t", #","curl":"curl x""#).copiedNote
        #expect(curl == "curl command copied. Paste it into the other device's terminal.")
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
