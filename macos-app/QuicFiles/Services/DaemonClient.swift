import Foundation

/// Talks to `quicfilesd` over its control API on 127.0.0.1, with the access key from `control.json`.
nonisolated struct DaemonClient: Sendable {
    let control: ControlInfo
    private let session: URLSession

    init(control: ControlInfo) {
        self.control = control
        let config = URLSessionConfiguration.ephemeral
        config.connectionProxyDictionary = [:]
        config.timeoutIntervalForRequest = 120
        self.session = URLSession(configuration: config)
    }

    /// `~/Library/Application Support/quicfiles`, or `$QUICFILES_HOME`.
    static var homeDirectory: URL {
        if let dir = ProcessInfo.processInfo.environment["QUICFILES_HOME"] {
            return URL(fileURLWithPath: dir, isDirectory: true)
        }
        return FileManager.default.homeDirectoryForCurrentUser
            .appending(path: "Library/Application Support/quicfiles", directoryHint: .isDirectory)
    }

    static var logFile: URL { homeDirectory.appending(path: "daemon.log") }

    /// A client for the daemon that `control.json` names, or nil when there is no such file.
    static func fromControlFile() -> DaemonClient? {
        let url = homeDirectory.appending(path: "control.json")
        guard let data = try? Data(contentsOf: url),
              let control = try? JSONDecoder().decode(ControlInfo.self, from: data)
        else {
            return nil
        }
        return DaemonClient(control: control)
    }

    private var base: URL { URL(string: "http://127.0.0.1:\(control.port)")! }

    private func request(_ method: String, _ path: String, timeout: TimeInterval = 10) -> URLRequest {
        var req = URLRequest(url: base.appending(path: path))
        req.httpMethod = method
        req.timeoutInterval = timeout
        req.setValue("Bearer \(control.token)", forHTTPHeaderField: "Authorization")
        return req
    }

    private func send(_ req: URLRequest) async throws -> Data {
        let (data, response) = try await session.data(for: req)
        try Self.check(response, data: data)
        return data
    }

    private static func check(_ response: URLResponse, data: Data?) throws {
        guard let http = response as? HTTPURLResponse else {
            throw DaemonError.message("The daemon gave no answer.")
        }
        guard (200..<300).contains(http.statusCode) else {
            if let data, let body = try? APICoding.decoder().decode(APIErrorBody.self, from: data) {
                if http.statusCode == 404 {
                    throw DaemonError.notFound(Self.sentence(body.error))
                }
                throw DaemonError.message(Self.sentence(body.error))
            }
            // The service's own refusals carry a message; a request it could not read at all comes from an
            // app of another version than the service running (one kept while it was busy).
            if http.statusCode == 422 {
                throw DaemonError.message("The sharing service running is of another version and did not "
                    + "understand this. Quit QuicFiles once nothing is shared, then open it again.")
            }
            throw DaemonError.message("The daemon answered \(http.statusCode).")
        }
    }

    /// The daemon's own message, starting with a capital and ending with a full stop.
    static func sentence(_ text: String) -> String {
        guard let first = text.first else {
            return text
        }
        let capital = first.uppercased() + text.dropFirst()
        return capital.hasSuffix(".") ? capital : capital + "."
    }

    func health() async throws -> Health {
        try APICoding.decoder().decode(Health.self, from: try await send(request("GET", "/v1/health", timeout: 2)))
    }

    func shares() async throws -> [ShareInfo] {
        try APICoding.decoder().decode([ShareInfo].self, from: try await send(request("GET", "/v1/shares")))
    }

    /// Answers once the link works: after zipping a folder and opening the tunnel, which takes seconds.
    func create(_ share: CreateShare) async throws -> ShareInfo {
        var req = request("POST", "/v1/shares", timeout: 600)
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try APICoding.encoder().encode(share)
        let info = try APICoding.decoder().decode(ShareInfo.self, from: try await send(req))
        // A service from before network links ignores `network` and makes a Cloudflare link instead.
        if share.network && info.curl == nil {
            do {
                try await stop(info.id)
            } catch DaemonError.notFound { // it ended by itself
            } catch {
                throw DaemonError.message("The sharing service running is older: it made a link through Cloudflare "
                    + "instead, and that link could not be stopped. Stop “\(info.name)” in the list of shares. "
                    + "(\(error.localizedDescription))")
            }
            throw DaemonError.message("The sharing service running is older and cannot make a network link. "
                + "Quit QuicFiles once nothing is shared, then open it again.")
        }
        return info
    }

    func change(_ id: String, _ change: ChangeShare) async throws -> ShareInfo {
        var req = request("PATCH", "/v1/shares/\(id)")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try APICoding.encoder().encode(change)
        return try APICoding.decoder().decode(ShareInfo.self, from: try await send(req))
    }

    func stop(_ id: String) async throws {
        _ = try await send(request("DELETE", "/v1/shares/\(id)"))
    }

    func transfers() async throws -> [TransferInfo] {
        try APICoding.decoder().decode([TransferInfo].self, from: try await send(request("GET", "/v1/transfers")))
    }

    /// Answers once the files are listed and checksummed and the node listens, with the transfer key.
    func sendDirect(_ body: SendDirect) async throws -> TransferInfo {
        try await post("/v1/transfers/send", body, timeout: 600)
    }

    func receiveDirect(_ body: ReceiveDirect) async throws -> TransferInfo {
        try await post("/v1/transfers/receive", body)
    }

    func answer(_ id: String, accept: Bool) async throws {
        var req = request("POST", "/v1/transfers/\(id)/answer")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try APICoding.encoder().encode(TransferAnswer(accept: accept))
        _ = try await send(req)
    }

    func cancelTransfer(_ id: String) async throws {
        _ = try await send(request("DELETE", "/v1/transfers/\(id)"))
    }

    func me() async throws -> MeInfo {
        try APICoding.decoder().decode(MeInfo.self, from: try await send(request("GET", "/v1/me")))
    }

    func setMe(_ me: MeInfo) async throws -> MeInfo {
        try await post("/v1/me", me, method: "PUT")
    }

    func contacts() async throws -> [ContactInfo] {
        try APICoding.decoder().decode([ContactInfo].self, from: try await send(request("GET", "/v1/contacts")))
    }

    func renameContact(_ id: String, to name: String) async throws -> ContactInfo {
        try await post("/v1/contacts/\(id)", RenameContact(name: name), method: "PATCH")
    }

    func removeContact(_ id: String) async throws {
        _ = try await send(request("DELETE", "/v1/contacts/\(id)"))
    }

    func pairings() async throws -> [PairingInfo] {
        try APICoding.decoder().decode([PairingInfo].self, from: try await send(request("GET", "/v1/pairings")))
    }

    /// Makes an invite; the pairing waits for them in the background.
    func invite() async throws -> PairingInfo {
        try await post("/v1/pairings/invite", [String: String](), timeout: 30)
    }

    func join(_ invite: String) async throws -> PairingInfo {
        try await post("/v1/pairings/join", JoinPairing(invite: invite), timeout: 30)
    }

    func answerPairing(_ id: String, accept: Bool) async throws {
        var req = request("POST", "/v1/pairings/\(id)/answer")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try APICoding.encoder().encode(TransferAnswer(accept: accept))
        _ = try await send(req)
    }

    func cancelPairing(_ id: String) async throws {
        _ = try await send(request("DELETE", "/v1/pairings/\(id)"))
    }

    private func post<Body: Encodable, Answer: Decodable>(
        _ path: String, _ body: Body, method: String = "POST", timeout: TimeInterval = 10
    ) async throws -> Answer {
        var req = request(method, path, timeout: timeout)
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try APICoding.encoder().encode(body)
        return try APICoding.decoder().decode(Answer.self, from: try await send(req))
    }

    func shutdown() async throws {
        _ = try await send(request("POST", "/v1/shutdown", timeout: 3))
    }

    /// The daemon's events until the connection ends. Each event is one `data:` line of JSON.
    func events() -> AsyncThrowingStream<DaemonEvent, Error> {
        let req = {
            var req = request("GET", "/v1/events", timeout: 3600)
            req.setValue("text/event-stream", forHTTPHeaderField: "Accept")
            return req
        }()
        let session = session
        return AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    let (bytes, response) = try await session.bytes(for: req)
                    try Self.check(response, data: nil)
                    let decoder = APICoding.decoder()
                    for try await line in bytes.lines {
                        guard line.hasPrefix("data:") else {
                            continue
                        }
                        let json = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
                        if let event = try? decoder.decode(DaemonEvent.self, from: Data(json.utf8)) {
                            continuation.yield(event)
                        }
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}

nonisolated enum DaemonError: LocalizedError {
    case message(String)
    /// What was asked about is gone: a share or transfer that ended meanwhile, say.
    case notFound(String)

    var errorDescription: String? {
        switch self {
        case .message(let text), .notFound(let text): text
        }
    }
}
