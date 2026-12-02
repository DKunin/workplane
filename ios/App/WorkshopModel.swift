import Foundation
import Observation

@MainActor
@Observable
final class WorkshopModel {
    private let engine = WorkshopEngine()
    private let files = FileManager.default
    private var recovery: URL?
    private var committed: [Int: WorkshopMesh] = [:]
    private var previewGeneration = 0

    private(set) var state: WorkshopState?
    private(set) var meshes: [Int: WorkshopMesh] = [:]
    private(set) var busy = false
    private(set) var fitRequest = 0
    var error: String?
    var previewError: String?
    var name = "Untitled"

    var die: SelectedDie? { state?.die }
    var selected: Int? { state?.selected }

    func start() async {
        guard state == nil else { return }
        do {
            let folder = try files.url(for: .applicationSupportDirectory, in: .userDomainMask,
                                       appropriateFor: nil, create: true)
            recovery = folder.appendingPathComponent("Workshop.workplane")
            do {
                try await perform(WorkshopCommand("fontLibrary", path: folder.appendingPathComponent("Fonts.json").path))
            } catch {
                self.error = error.localizedDescription
            }
            if let recovery, files.fileExists(atPath: recovery.path) {
                try await perform(WorkshopCommand("open", path: recovery.path), fit: true)
            } else {
                try await perform(WorkshopCommand("add", kind: .D20), fit: true, persist: true)
            }
        } catch {
            self.error = error.localizedDescription
            await send(WorkshopCommand("state"))
        }
    }

    private func adopt(_ state: WorkshopState) {
        self.state = state
        if let result = state.meshes {
            if state.replace { committed.removeAll() }
            for mesh in result { committed[mesh.index] = mesh }
        }
        meshes = committed
    }

    private func perform(_ command: WorkshopCommand, fit: Bool = false, persist: Bool = false) async throws {
        guard !busy else { return }
        busy = true
        resetPreview()
        defer { busy = false }
        adopt(try await engine.run(command))
        if fit { fitRequest += 1 }
        if persist, let recovery {
            _ = try await engine.run(WorkshopCommand("save", path: recovery.path))
        }
    }

    @discardableResult
    func send(_ command: WorkshopCommand, fit: Bool = false, persist: Bool = false) async -> Bool {
        guard !busy else { return false }
        do {
            try await perform(command, fit: fit, persist: persist)
            return true
        } catch {
            self.error = error.localizedDescription
            return false
        }
    }

    func newProject() async {
        if await send(WorkshopCommand("new"), fit: true, persist: true) {
            name = "Untitled"
        }
    }

    @discardableResult
    func read(_ url: URL, artwork: Bool) async -> Bool {
        let accessible = url.startAccessingSecurityScopedResource()
        defer { if accessible { url.stopAccessingSecurityScopedResource() } }
        let action = artwork ? "importSvg" : "open"
        let opened = await send(WorkshopCommand(action, path: url.path), fit: !artwork, persist: true)
        if opened && !artwork { name = url.deletingPathExtension().lastPathComponent }
        return opened
    }

    func importFont(_ url: URL) async {
        let accessible = url.startAccessingSecurityScopedResource()
        defer { if accessible { url.stopAccessingSecurityScopedResource() } }
        _ = await send(WorkshopCommand("importFont", path: url.path))
    }

    func output(stl: Bool) async -> URL? {
        let folder = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        do {
            try files.createDirectory(at: folder, withIntermediateDirectories: true)
            let url = folder.appendingPathComponent(name).appendingPathExtension(stl ? "stl" : "workplane")
            guard await send(WorkshopCommand(stl ? "export" : "save", path: url.path)) else { return nil }
            return url
        } catch {
            self.error = error.localizedDescription
            return nil
        }
    }

    func fit() { fitRequest += 1 }

    func resetPreview() {
        previewGeneration += 1
        meshes = committed
        previewError = nil
    }

    func preview(_ draft: FaceDraft) async {
        let generation = previewGeneration
        do {
            try await Task.sleep(for: .milliseconds(210))
            guard !busy, generation == previewGeneration else { return }
            let result = try await engine.run(WorkshopCommand("editFace", preview: true, settings: .face(draft)))
            guard !Task.isCancelled, generation == previewGeneration else { return }
            for mesh in result.meshes ?? [] { meshes[mesh.index] = mesh }
            previewError = nil
        } catch {
            guard !Task.isCancelled, generation == previewGeneration else { return }
            previewError = error.localizedDescription
        }
    }
}
