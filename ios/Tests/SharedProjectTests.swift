import XCTest
@testable import Workplane

final class SharedProjectTests: XCTestCase {
    func testSaveInPlaceAndRejectExternalChanges() async throws {
        let files = FileManager.default
        let folder = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try files.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? files.removeItem(at: folder) }
        let shared = folder.appendingPathComponent("Shared.workplane")
        let scratch = folder.appendingPathComponent("Draft.workplane")

        let first = WorkshopEngine()
        _ = try await first.run(WorkshopCommand("add", kind: .D6))
        _ = try await first.run(WorkshopCommand("save", path: shared.path))

        let second = WorkshopEngine()
        let (initial, link) = try await second.openSharedProject(shared)
        XCTAssertEqual(initial.objects, ["D6"])
        _ = try await second.run(WorkshopCommand("add", kind: .D20))
        _ = try await second.saveSharedProject(link, at: shared, scratch: scratch)

        let (updated, current) = try await first.openSharedProject(shared)
        XCTAssertEqual(updated.objects, ["D6", "D20"])
        _ = try await second.run(WorkshopCommand("add", kind: .D10))
        do {
            _ = try await second.saveSharedProject(link, at: shared, scratch: scratch)
            XCTFail("An older copy must never replace a newer project")
        } catch SharedProjectError.changed {
            let atDestination = try await first.openSharedProject(shared).0
            let phoneDraft = try await second.run(WorkshopCommand("state"))
            XCTAssertEqual(atDestination.objects, ["D6", "D20"])
            XCTAssertEqual(phoneDraft.objects, ["D6", "D20", "D10"])
        }

        let resolved = try current.resolve()
        XCTAssertEqual(resolved.lastPathComponent, "Shared.workplane")
    }
}
