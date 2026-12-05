import CryptoKit
import SwiftUI
import UniformTypeIdentifiers

struct SharedProject: Codable {
    let name: String
    let bookmark: Data?
    let revision: Data

    func resolve() throws -> URL {
        guard let bookmark else { throw SharedProjectError.reselect }
        var stale = false
        return try URL(resolvingBookmarkData: bookmark, options: [.withoutUI],
                       relativeTo: nil, bookmarkDataIsStale: &stale)
    }
}

enum SharedProjectError: LocalizedError {
    case changed
    case reselect

    var errorDescription: String? {
        switch self {
        case .changed:
            "This project changed on another device. Reload it, or use Save As to keep your phone edits in a separate file."
        case .reselect:
            "Workplane could not locate the shared project. Open it again from Files, or use Save As to keep your phone edits."
        }
    }
}

extension WorkshopEngine {
    func openSharedProject(_ url: URL) throws -> (WorkshopState, SharedProject) {
        let files = FileManager.default
        let scratch = files.temporaryDirectory.appendingPathComponent(UUID().uuidString).appendingPathExtension("workplane")
        defer { try? files.removeItem(at: scratch) }
        let project = try withScope(url) {
            let revision = try coordinate(url, writing: false) { coordinated in
                let before = try fileRevision(coordinated)
                try files.copyItem(at: coordinated, to: scratch)
                guard try fileRevision(scratch) == before else { throw SharedProjectError.changed }
                return before
            }
            return link(url, revision: revision)
        }
        let state = try run(WorkshopCommand("open", path: scratch.path))
        return (state, project)
    }

    func saveSharedProject(_ project: SharedProject, at url: URL, scratch: URL) throws -> SharedProject {
        _ = try run(WorkshopCommand("save", path: scratch.path))
        let data = try Data(contentsOf: scratch, options: .mappedIfSafe)
        let revision = Data(SHA256.hash(data: data))
        return try withScope(url) {
            try coordinate(url, writing: true) { coordinated in
                guard (try? fileRevision(coordinated)) == project.revision else {
                    throw SharedProjectError.changed
                }
                try data.write(to: coordinated, options: .atomic)
            }
            return link(url, revision: revision, fallback: project.bookmark)
        }
    }

    func linkSavedProject(_ url: URL, data: Data) throws -> SharedProject {
        let revision = Data(SHA256.hash(data: data))
        return try withScope(url) {
            try coordinate(url, writing: false) { coordinated in
                guard try fileRevision(coordinated) == revision else { throw SharedProjectError.changed }
            }
            return link(url, revision: revision)
        }
    }

    private func link(_ url: URL, revision: Data, fallback: Data? = nil) -> SharedProject {
        let bookmark = try? url.bookmarkData(options: [.minimalBookmark], includingResourceValuesForKeys: nil, relativeTo: nil)
        return SharedProject(name: url.deletingPathExtension().lastPathComponent,
                             bookmark: bookmark ?? fallback, revision: revision)
    }

    private func fileRevision(_ url: URL) throws -> Data {
        let reader = try FileHandle(forReadingFrom: url)
        defer { try? reader.close() }
        var hash = SHA256()
        while let block = try reader.read(upToCount: 128 * 1024), !block.isEmpty {
            hash.update(data: block)
        }
        return Data(hash.finalize())
    }

    private func withScope<T>(_ url: URL, body: () throws -> T) rethrows -> T {
        let accessed = url.startAccessingSecurityScopedResource()
        defer { if accessed { url.stopAccessingSecurityScopedResource() } }
        return try body()
    }

    private func coordinate<T>(_ url: URL, writing: Bool, operation: (URL) throws -> T) throws -> T {
        let coordinator = NSFileCoordinator()
        var coordinationError: NSError?
        var result: Result<T, Error>?
        let accessor: (URL) -> Void = { url in
            result = Result { try operation(url) }
        }
        if writing {
            coordinator.coordinate(writingItemAt: url, options: .forReplacing, error: &coordinationError, byAccessor: accessor)
        } else {
            coordinator.coordinate(readingItemAt: url, options: [], error: &coordinationError, byAccessor: accessor)
        }
        if let coordinationError { throw coordinationError }
        guard let result else { throw SharedProjectError.reselect }
        return try result.get()
    }
}

struct SharedProjectPicker: UIViewControllerRepresentable {
    let open: (URL) -> Void
    let cancel: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(open: open, cancel: cancel) }

    func makeUIViewController(context: Context) -> UIDocumentPickerViewController {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.workplaneProject, .json], asCopy: false)
        picker.delegate = context.coordinator
        return picker
    }

    func updateUIViewController(_ controller: UIDocumentPickerViewController, context: Context) {}

    final class Coordinator: NSObject, UIDocumentPickerDelegate {
        let open: (URL) -> Void
        let cancel: () -> Void

        init(open: @escaping (URL) -> Void, cancel: @escaping () -> Void) {
            self.open = open
            self.cancel = cancel
        }

        func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
            if let url = urls.first { open(url) }
            else { cancel() }
        }

        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { cancel() }
    }
}
