import Foundation
import OSLog
import UserNotifications

/// Posts macOS notifications. Permission is asked for the first time there is something to say.
final class Notifier {
    private static let log = Logger(subsystem: "io.descoped.quicfiles.app", category: "notifications")

    func post(title: String, body: String) {
        Task {
            // Asks the first time only, and answers with what System Settings says now.
            guard (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])) == true else {
                return
            }
            let content = UNMutableNotificationContent()
            content.title = title
            content.body = body
            let request = UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil)
            do {
                try await UNUserNotificationCenter.current().add(request)
            } catch {
                Self.log.error("could not post a notification: \(error.localizedDescription)")
            }
        }
    }
}
