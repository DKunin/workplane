import Foundation
import Observation

@MainActor
@Observable
final class WorkshopModel {
    private let engine = WorkshopEngine()
    private let files = FileManager.default
    private struct RecoveryInfo: Codable {
        var project: SharedProject?
        var edited: Bool
    }

    private let recoveryKey = "shared-project-recovery"
    private var project: SharedProject?
    private var projectURL: URL?
    private(set) var hasLocalChanges = false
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
    var hasSharedProject: Bool { project != nil }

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
            if let data = UserDefaults.standard.data(forKey: recoveryKey),
               let info = try? JSONDecoder().decode(RecoveryInfo.self, from: data) {
                project = info.project
                hasLocalChanges = info.edited
                if let project { name = project.name }
            }
            if let project, !hasLocalChanges, let url = try? project.resolve(),
               (try? await openProject(url)) != nil {
                return
            }
            if let recovery, files.fileExists(atPath: recovery.path) {
                try await perform(WorkshopCommand("open", path: recovery.path), fit: true)
            } else {
                try await perform(WorkshopCommand("add", kind: .D20), fit: true, persist: true)
                hasLocalChanges = false
                rememberProject()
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
        if persist {
            hasLocalChanges = true
            rememberProject()
            try await saveRecovery()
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
            project = nil
            projectURL = nil
            hasLocalChanges = false
            name = "Untitled"
            rememberProject()
        }
    }

    private func rememberProject() {
        let info = RecoveryInfo(project: project, edited: hasLocalChanges)
        UserDefaults.standard.set(try? JSONEncoder().encode(info), forKey: recoveryKey)
    }

    private func saveRecovery() async throws {
        if let recovery { _ = try await engine.run(WorkshopCommand("save", path: recovery.path)) }
    }

    private func openProject(_ url: URL) async throws {
        guard !busy else { return }
        busy = true
        resetPreview()
        defer { busy = false }
        let (opened, link) = try await engine.openSharedProject(url)
        adopt(opened)
        project = link
        projectURL = url
        name = link.name
        hasLocalChanges = false
        fitRequest += 1
        rememberProject()
        try await saveRecovery()
    }

    func openFromFiles(_ url: URL) async {
        do { try await openProject(url) }
        catch { self.error = error.localizedDescription }
    }

    func reloadSharedProject() async {
        do {
            guard let project else { throw SharedProjectError.reselect }
            try await openProject(projectURL ?? project.resolve())
        } catch { self.error = error.localizedDescription }
    }

    func saveToFiles() async {
        guard !busy, let project else { return }
        busy = true
        defer { busy = false }
        do {
            let url = try projectURL ?? project.resolve()
            let folder = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
            try files.createDirectory(at: folder, withIntermediateDirectories: true)
            defer { try? files.removeItem(at: folder) }
            self.project = try await engine.saveSharedProject(project, at: url,
                scratch: folder.appendingPathComponent("Shared.workplane"))
            name = self.project?.name ?? name
            projectURL = url
            hasLocalChanges = false
            rememberProject()
        } catch { self.error = error.localizedDescription }
    }

    func associateSavedCopy(_ url: URL, data: Data) async {
        guard !busy else { return }
        busy = true
        defer { busy = false }
        do {
            let link = try await engine.linkSavedProject(url, data: data)
            project = link
            projectURL = url
            name = link.name
            hasLocalChanges = false
            rememberProject()
        } catch {
            // The exporter already wrote a copy. Keep the existing association if it cannot be reopened.
            self.error = "The copy was saved. Open it from Files to continue editing it in place."
        }
    }

    @discardableResult
    func importArtwork(_ url: URL) async -> Bool {
        let accessible = url.startAccessingSecurityScopedResource()
        defer { if accessible { url.stopAccessingSecurityScopedResource() } }
        return await send(WorkshopCommand("importSvg", path: url.path), persist: true)
    }

    func importFont(_ url: URL) async {
        let accessible = url.startAccessingSecurityScopedResource()
        defer { if accessible { url.stopAccessingSecurityScopedResource() } }
        _ = await send(WorkshopCommand("importFont", path: url.path))
    }

    func projectCopy() async -> URL? {
        let folder = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        do {
            try files.createDirectory(at: folder, withIntermediateDirectories: true)
            let url = folder.appendingPathComponent(name).appendingPathExtension("workplane")
            guard await send(WorkshopCommand("save", path: url.path)) else { return nil }
            return url
        } catch {
            self.error = error.localizedDescription
            return nil
        }
    }

    func exportSTL(separate: Bool) async -> [URL]? {
        guard !busy else { return nil }
        do {
            let documents = try files.url(for: .documentDirectory, in: .userDomainMask,
                                          appropriateFor: nil, create: true)
            let folder = documents.appendingPathComponent("Exports", isDirectory: true)
            try files.createDirectory(at: folder, withIntermediateDirectories: true)
            let command = WorkshopCommand("exportStl", path: folder.path, projectName: name, separate: separate)
            guard await send(command) else { return nil }
            return state?.exportedPaths?.map { URL(fileURLWithPath: $0) }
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
