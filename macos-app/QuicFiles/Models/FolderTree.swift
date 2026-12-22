import Foundation
import Observation

/// One file or folder inside a folder being shared.
nonisolated struct FileNode: Identifiable, Sendable {
    /// The path relative to the shared folder, as the daemon takes it in `include`.
    let id: String
    let name: String
    let isFolder: Bool
    /// The bytes of the file, or of every file in the folder.
    let size: UInt64
    /// Every file at or under this node, by relative path.
    let files: [String]
    /// Nil for a file; `OutlineGroup` shows no disclosure triangle then.
    let children: [FileNode]?

    /// Reads `folder` as the daemon would zip it: only regular files, so symbolic links, named pipes, sockets
    /// and devices are left out, and so is `.DS_Store`.
    /// A folder that cannot be read, here or further down, is an error: it would be left out unseen.
    /// Runs off the main thread, and stops when the task that asked is cancelled.
    @concurrent
    static func read(_ folder: URL) async throws -> FileNode {
        try read(folder, rel: "")
    }

    private static func read(_ url: URL, rel: String) throws -> FileNode {
        let keys: [URLResourceKey] = [.isDirectoryKey, .isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey]
        let entries = try FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: keys)
        var children: [FileNode] = []
        let sorted = entries.sorted {
            $0.lastPathComponent.localizedStandardCompare($1.lastPathComponent) == .orderedAscending
        }
        for entry in sorted {
            try Task.checkCancellation()
            let name = entry.lastPathComponent
            let values = try? entry.resourceValues(forKeys: Set(keys))
            if values?.isSymbolicLink == true || name == ".DS_Store" {
                continue
            }
            let path = rel.isEmpty ? name : "\(rel)/\(name)"
            if values?.isDirectory == true {
                children.append(try read(entry, rel: path))
            } else if values?.isRegularFile == true {
                let size = UInt64(values?.fileSize ?? 0)
                children.append(FileNode(id: path, name: name, isFolder: false, size: size, files: [path], children: nil))
            }
        }
        return FileNode(
            id: rel, name: url.lastPathComponent, isFolder: true,
            size: children.reduce(0) { $0 + $1.size }, files: children.flatMap(\.files), children: children
        )
    }
}

/// Which files of a folder are chosen for sharing. Everything is chosen at first.
@Observable
final class FolderSelection {
    enum State {
        case all, some, none
    }

    let folder: URL
    private(set) var root: FileNode?
    /// Why the folder could not be read; there is no tree then.
    private(set) var loadError: String?
    /// The files left out, by relative path.
    private(set) var left: Set<String> = []

    init(folder: URL) {
        self.folder = folder
    }

    func load() async {
        do {
            root = try await FileNode.read(folder)
        } catch is CancellationError { // the form was closed, or has another folder
        } catch {
            loadError = error.localizedDescription
        }
    }

    func state(of node: FileNode) -> State {
        let out = node.files.reduce(0) { $0 + (left.contains($1) ? 1 : 0) }
        if out == 0 {
            return .all
        }
        return out == node.files.count ? .none : .some
    }

    /// Ticks a node: everything in it is chosen, unless it all was, then none of it is.
    func toggle(_ node: FileNode) {
        if state(of: node) == .all {
            left.formUnion(node.files)
        } else {
            left.subtract(node.files)
        }
    }

    func chooseAll() {
        left = []
    }

    func chooseNone() {
        left = Set(root?.files ?? [])
    }

    var isEverything: Bool { left.isEmpty }

    var chosenFiles: Int { (root?.files.count ?? 0) - left.count }

    var chosenSize: UInt64 {
        func size(_ node: FileNode) -> UInt64 {
            switch state(of: node) {
            case .all: node.size
            case .none: 0
            case .some: (node.children ?? []).reduce(0) { $0 + size($1) }
            }
        }
        return root.map(size) ?? 0
    }

    /// What to send as `include`: each chosen file by its own path, also when all are chosen. Only the files
    /// shown here are shared then; one that turns up in the folder after it was read is not, as nobody saw it
    /// to choose it.
    var include: [String] {
        guard let root else {
            return []
        }
        return root.files.filter { !left.contains($0) }
    }
}
