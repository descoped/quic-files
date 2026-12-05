import Foundation
import OSLog

/// Finds the running daemon, or starts the one inside the app.
nonisolated enum DaemonLauncher {
    private static let log = Logger(subsystem: "io.descoped.quicfiles.app", category: "daemon")

    /// The daemon inside the app: `Contents/Helpers/quicfilesd`.
    static var bundledDaemon: URL {
        Bundle.main.bundleURL.appending(path: "Contents/Helpers/quicfilesd")
    }

    /// A client for a daemon that answers, starting the bundled one first if none does. A daemon older than
    /// this app (it kept running while the app was updated) is replaced by the app's own when nothing would
    /// be cut off; a busy one is kept until it is idle at a later start.
    static func connect() async throws -> DaemonClient {
        if let client = await running() {
            guard await replaceIfOlder(client) else {
                return client
            }
        }
        try start()
        for _ in 0..<50 {
            try await Task.sleep(for: .milliseconds(100))
            if let client = await running() {
                return client
            }
        }
        throw DaemonError.message("The sharing service did not start. Its log is \(DaemonClient.logFile.path).")
    }

    static func running() async -> DaemonClient? {
        guard let client = DaemonClient.fromControlFile(),
              (try? await client.health()) != nil
        else {
            return nil
        }
        return client
    }

    /// Stops `client`'s daemon if it is older than this app and has nothing under way, and waits for it to
    /// exit. Returns whether it was stopped, so that the app's own is started.
    private static func replaceIfOlder(_ client: DaemonClient) async -> Bool {
        guard let health = try? await client.health(),
              AppVersion.isOlder(health.version, than: AppVersion.current) else {
            return false
        }
        let busy: Bool
        do {
            let shares = try await client.shares()
            let transfers = try await client.transfers()
            let pairings = try await client.pairings()
            busy = !shares.isEmpty || !transfers.isEmpty || !pairings.isEmpty
        } catch {
            busy = true
        }
        guard ServiceFollow.replaces(running: health.version, app: AppVersion.current, busy: busy) else {
            log.info("quicfilesd \(health.version) is older than the app, but busy; kept for now")
            return false
        }
        log.info("replacing quicfilesd \(health.version) with the app's own \(AppVersion.current)")
        guard (try? await client.shutdown()) != nil else {
            return false
        }
        // The new one can start only once the old one has let go of its lock: wait for it to exit.
        let pid = pid_t(health.pid)
        for _ in 0..<50 where kill(pid, 0) == 0 {
            try? await Task.sleep(for: .milliseconds(100))
        }
        return kill(pid, 0) != 0
    }

    /// Starts the daemon with its output going to its log. It keeps running when the app quits, so shares
    /// do too; "Quit and stop sharing" stops it.
    private static func start() throws {
        let daemon = bundledDaemon
        guard FileManager.default.isExecutableFile(atPath: daemon.path) else {
            throw DaemonError.message("The sharing service is missing from the app. Reinstall QuicFiles.")
        }
        let home = DaemonClient.homeDirectory
        if ProcessInfo.processInfo.environment["QUICFILES_HOME"] == nil {
            adoptOldHome(home)
        }
        try FileManager.default.createDirectory(
            at: home, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700]
        )
        let logURL = DaemonClient.logFile
        Self.trimLog(logURL)
        if !FileManager.default.fileExists(atPath: logURL.path) {
            FileManager.default.createFile(atPath: logURL.path, contents: nil)
        }
        let logHandle = try FileHandle(forWritingTo: logURL)
        try logHandle.seekToEnd()

        let process = Process()
        process.executableURL = daemon
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = logHandle
        process.standardError = logHandle
        try process.run()
        log.info("started quicfilesd, pid \(process.processIdentifier)")
    }

    /// Moves the service's folder from the app's old name (`share-files`, beside it) to `home`, once, before
    /// anything creates `home`: contacts, this Mac's port and the log carry over.
    nonisolated static func adoptOldHome(_ home: URL) {
        let old = home.deletingLastPathComponent().appending(path: "share-files", directoryHint: .isDirectory)
        let files = FileManager.default
        guard !files.fileExists(atPath: home.path), files.fileExists(atPath: old.path) else {
            return
        }
        try? files.moveItem(at: old, to: home)
    }

    /// Past 5 MB, the log is cut back to its last megabyte, from the start of a line. Only before the service
    /// starts: nothing writes to it then.
    nonisolated static func trimLog(_ url: URL, limit: Int = 5 << 20, keep: Int = 1 << 20) {
        guard let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, size > limit,
              let handle = try? FileHandle(forReadingFrom: url) else { return }
        defer { try? handle.close() }
        guard (try? handle.seek(toOffset: UInt64(size - keep))) != nil,
              var tail = try? handle.readToEnd() else { return }
        if let newline = tail.firstIndex(of: UInt8(ascii: "\n")) {
            tail = tail.suffix(from: tail.index(after: newline))
        }
        try? tail.write(to: url, options: .atomic)
    }
}

/// When the running service is replaced by the app's own.
nonisolated enum ServiceFollow {
    /// The service is replaced when it is older than the app and nothing is shared, sent, received or paired
    /// through it: stopping it then cuts nothing off. A service of the same version (another build of it) is
    /// never replaced.
    static func replaces(running: String, app: String, busy: Bool) -> Bool {
        AppVersion.isOlder(running, than: app) && !busy
    }
}
