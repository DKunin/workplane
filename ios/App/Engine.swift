import Foundation
import SwiftUI
import UniformTypeIdentifiers

enum DieKind: String, Codable, CaseIterable, Identifiable {
    case D2, D3, D4, D4Crystal, D4Infinity, D4Pyramid, D6, D8, D10, D00, D12, D12Rhombic, D16, D20
    var id: String { rawValue }
    var name: String {
        switch self {
        case .D4Crystal: "D4 Crystal"
        case .D4Infinity: "D4 Infinity"
        case .D4Pyramid: "D4 Pyramid"
        case .D12Rhombic: "D12 Rhombic"
        default: rawValue
        }
    }
}

struct FontOption: Decodable, Identifiable {
    let id: String
    let name: String
}

enum Indicator: String, Codable, CaseIterable, Identifiable {
    case None, Dot, Underline
    var id: String { rawValue }
}

struct FaceDraft: Codable, Equatable {
    var mode: String
    var content: String
    var raised: Bool
    var font: String?
    var depth: Double?
    var scale: Double
    var degrees: Double
    var x: Double
    var y: Double
    var indicator: Indicator
    var indicatorSize: Double
    var indicatorX: Double
    var indicatorY: Double
    var bumper: Bool
}

struct DieDraft: Codable {
    var size: Double
    var rounding: Double
    var depth: Double
    var markSize: Double
    var bumpers: Bool
    var bumperWidth: Double
    var lengthModifier: Double?
    var bodyLength: Double
    var pointLength: Double
    var x: Double
    var y: Double
    var font: String?

    init(_ die: SelectedDie) {
        size = die.size
        rounding = die.rounding
        depth = die.depth
        markSize = die.markSize
        bumpers = die.bumpers
        bumperWidth = die.bumperWidth
        lengthModifier = die.lengthModifierOverride
        bodyLength = die.bodyLength
        pointLength = die.pointLength
        x = die.x
        y = die.y
    }
}

struct SelectedDie: Decodable {
    let kind: DieKind
    let name: String
    let size: Double
    let rounding: Double
    let depth: Double
    let markSize: Double
    let bumpers: Bool
    let bumperWidth: Double
    let lengthModifier: Double?
    let lengthModifierOverride: Double?
    let bodyLength: Double
    let pointLength: Double
    let x: Double
    let y: Double
    let font: String
    let faceCount: Int
    let face: Int
    let mark: FaceDraft

    func label(for index: Int) -> String {
        switch kind {
        case .D3: "Face \(index % 3 + 1), mark \(index / 3 + 1)"
        case .D4: "Face \(index % 4 + 1), corner \(index / 4 + 1)"
        default: "Face \(index + 1)"
        }
    }
}

struct WorkshopMesh: Decodable, Equatable {
    let index: Int
    let vertices: [Float]
    let triangles: [UInt32]
}

struct WorkshopState: Decodable {
    let objects: [String]
    let selected: Int?
    let die: SelectedDie?
    let meshes: [WorkshopMesh]?
    let replace: Bool
    let outline: [[Float]]?
    let fonts: [FontOption]
    let exportedPaths: [String]?
}

struct WorkshopCommand: Encodable {
    let op: String
    var index: Int?
    var face: Int?
    var kind: DieKind?
    var path: String?
    var point: [Double]?
    var preview: Bool?
    var projectName: String?
    var separate: Bool?

    let settings: Settings?

    enum Settings: Encodable {
        case die(DieDraft), face(FaceDraft)
        func encode(to encoder: Encoder) throws {
            switch self {
            case .die(let draft): try draft.encode(to: encoder)
            case .face(let draft): try draft.encode(to: encoder)
            }
        }
    }

    init(_ op: String, index: Int? = nil, face: Int? = nil, kind: DieKind? = nil,
         path: String? = nil, point: [Double]? = nil, preview: Bool? = nil,
         projectName: String? = nil, separate: Bool? = nil, settings: Settings? = nil) {
        self.op = op
        self.index = index
        self.face = face
        self.kind = kind
        self.path = path
        self.point = point
        self.preview = preview
        self.projectName = projectName
        self.separate = separate
        self.settings = settings
    }
}

struct WorkshopError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

actor WorkshopEngine {
    private let workshop = workplane_create()

    deinit {
        workplane_destroy(workshop)
    }

    func run(_ command: WorkshopCommand) throws -> WorkshopState {
        struct Response: Decodable {
            let state: WorkshopState?
            let error: String?
        }
        let bytes = try JSONEncoder().encode(command)
        let request = String(decoding: bytes, as: UTF8.self)
        guard let response = request.withCString({ workplane_send(workshop, $0) }) else {
            throw WorkshopError(message: "Workplane could not read the geometry response.")
        }
        defer { workplane_free_string(response) }
        let result = try JSONDecoder().decode(Response.self, from: Data(String(cString: response).utf8))
        guard let state = result.state else {
            throw WorkshopError(message: result.error ?? "Geometry calculation failed.")
        }
        return state
    }
}

extension UTType {
    static let workplaneProject = UTType(exportedAs: "com.dkunin.workplane.project", conformingTo: .json)
    static let trueTypeFont = UTType(filenameExtension: "ttf") ?? .font
    static let openTypeFont = UTType(filenameExtension: "otf") ?? .font
    static let svgArtwork = UTType(filenameExtension: "svg") ?? .xml
}

struct ProjectFile: FileDocument {
    static let readableContentTypes: [UTType] = [.workplaneProject]
    var contents: Data
    init(contents: Data) { self.contents = contents }
    init(configuration: ReadConfiguration) throws {
        guard let data = configuration.file.regularFileContents else {
            throw CocoaError(.fileReadCorruptFile)
        }
        contents = data
    }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: contents)
    }
}
