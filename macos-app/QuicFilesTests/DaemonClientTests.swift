import Foundation
import Network
import Testing
@testable import QuicFiles

/// The client against a stand-in for the service, for answers the real one of this version does not give.
struct DaemonClientTests {
    private static let cloudflareLink = """
    {"id":"s1","name":"firmware.bin","path":"/firmware.bin","len":100,"zipped_files":null,"sha256":"00",
     "link":"https://quiet-river-1234.trycloudflare.com/x","created_at":0,"expires_at":99999999999,"max_downloads":1,
     "completed":0,"allow":[],"passphrase":false,"active_downloads":0}
    """

    private func networkLinkError(whenStopAnswers status: Int, _ body: String) async throws -> String {
        let service = try await StandInService(["POST": (200, Self.cloudflareLink), "DELETE": (status, body)])
        defer { service.stop() }
        let client = DaemonClient(control: ControlInfo(port: service.port, token: "t", pid: 1))
        let error = await #expect(throws: DaemonError.self) {
            try await client.create(CreateShare(
                path: "/firmware.bin", expiresSecs: 600, maxDownloads: 1, allow: [], passphrase: nil, network: true
            ))
        }
        return error?.localizedDescription ?? ""
    }

    /// A service from before network links makes a Cloudflare link instead. When that cannot be stopped, the
    /// owner is told which link is still open.
    @Test(.timeLimit(.minutes(1))) func saysWhenAnUnwantedCloudflareLinkIsStillOpen() async throws {
        let left = try await networkLinkError(whenStopAnswers: 500, #"{"error":"it is stuck"}"#)
        #expect(left.contains("firmware.bin") && left.contains("could not be stopped") && left.contains("It is stuck."))
        for (status, body) in [(200, "{}"), (404, #"{"error":"no such share"}"#)] {
            let stopped = try await networkLinkError(whenStopAnswers: status, body)
            #expect(stopped.contains("cannot make a network link") && !stopped.contains("firmware.bin"))
        }
    }
}

/// Answers HTTP requests on 127.0.0.1 by their method alone.
private final class StandInService: Sendable {
    let port: UInt16
    private let listener: NWListener

    init(_ answers: [String: (Int, String)]) async throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        let listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { connection in
            connection.start(queue: .global())
            Self.read(connection, Data()) { method in
                let (status, body) = answers[method] ?? (404, "{}")
                return Data("HTTP/1.1 \(status) X\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n\(body)".utf8)
            }
        }
        let states = AsyncStream<NWListener.State> { states in
            listener.stateUpdateHandler = { states.yield($0) }
        }
        listener.start(queue: .global())
        for await state in states {
            if case .failed(let error) = state {
                throw error
            }
            if state == .ready {
                break
            }
        }
        self.listener = listener
        port = try #require(listener.port).rawValue
    }

    func stop() {
        listener.cancel()
    }

    /// Reads one request, its body too, and answers it.
    nonisolated private static func read(
        _ connection: NWConnection, _ before: Data, answer: @escaping @Sendable (String) -> Data
    ) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { data, _, ended, error in
            let request = before + (data ?? Data())
            let text = String(bytes: request, encoding: .utf8) ?? ""
            let parts = text.components(separatedBy: "\r\n\r\n")
            let length = parts[0].lowercased().components(separatedBy: "content-length: ").dropFirst().first
                .flatMap { Int($0.prefix { $0.isNumber }) } ?? 0
            if parts.count > 1, parts[1].utf8.count >= length {
                let method = String(text.prefix { $0 != " " })
                connection.send(content: answer(method), completion: .contentProcessed { _ in connection.cancel() })
            } else if ended || error != nil {
                connection.cancel()
            } else {
                read(connection, request, answer: answer)
            }
        }
    }
}
