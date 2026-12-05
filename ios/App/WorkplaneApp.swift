import SwiftUI
import UniformTypeIdentifiers

@main
struct WorkplaneApp: App {
    var body: some Scene {
        WindowGroup {
            WorkshopView()
                .preferredColorScheme(.dark)
        }
    }
}

private let mint = Color(red: 0.39, green: 0.90, blue: 0.74)
private let panel = Color(red: 0.10, green: 0.13, blue: 0.16)

@MainActor
struct WorkshopView: View {
    @State private var model = WorkshopModel()
    @State private var faceDraft: FaceDraft?
    @State private var originalFace: FaceDraft?
    @State private var livePreview = true
    @State private var sheet: Sheet?
    @State private var importKind: ImportKind?
    @State private var showImporter = false
    @State private var showProjectPicker = false
    @State private var replaceAction: ProjectAction?
    @State private var confirmReplace = false
    @State private var projectFile: ProjectFile?
    @State private var showExporter = false
    @State private var chooseSTLMode = false
    @State private var exportedSTLs: [URL] = []
    @State private var showNew = false
    @State private var showDelete = false
    @State private var showNumber = false
    @State private var pendingFaceAction: WorkshopCommand?
    @State private var confirmFace = false

    enum Sheet: Identifiable {
        case palette, die, share([URL])
        var id: String {
            switch self {
            case .palette: "palette"
            case .die: "die"
            case .share: "share"
            }
        }
    }

    enum ProjectAction { case open, reload }

    enum ImportKind {
        case svg, font

        var types: [UTType] {
            switch self {
            case .svg: [.svgArtwork]
            case .font: [.trueTypeFont, .openTypeFont]
            }
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            if !exportedSTLs.isEmpty {
                HStack {
                    Text("STL saved in Workplane › Exports").font(.footnote)
                    Spacer()
                    Button("Share") { sheet = .share(exportedSTLs) }
                    Button {
                        exportedSTLs = []
                    } label: {
                        Image(systemName: "xmark")
                    }.accessibilityLabel("Dismiss export status")
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(panel)
            }
            GeometryReader { area in
                VStack(spacing: 0) {
                    ZStack(alignment: .bottomTrailing) {
                        Viewport(meshes: model.meshes, selected: model.selected,
                                 outline: faceDraft == nil ? nil : model.state?.outline, fitRequest: model.fitRequest) { index, point in
                            edit(WorkshopCommand("pick", index: index, point: point))
                        }
                        if model.meshes.isEmpty, !model.busy {
                            VStack(spacing: 12) {
                                Image(systemName: "cube.transparent").font(.system(size: 44, weight: .light))
                                Button("Add die") { sheet = .palette }.buttonStyle(.borderedProminent)
                            }
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                        }
                        if model.busy {
                            ProgressView().padding(12)
                                .background(.regularMaterial, in: Circle())
                                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
                                .padding(12)
                        }
                        Button { model.fit() } label: {
                            Image(systemName: "viewfinder").font(.title3).frame(width: 44, height: 44)
                        }
                        .buttonStyle(.plain)
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 13))
                        .accessibilityLabel("Fit model")
                        .padding(14)
                    }
                    if let draft = faceDraft, let die = model.die {
                        FaceInspector(
                            die: die,
                            fonts: model.state?.fonts ?? [],
                            draft: Binding(get: { faceDraft ?? draft }, set: { faceDraft = $0 }),
                            live: $livePreview,
                            warning: model.previewError,
                            busy: model.busy,
                            selectFace: { edit(WorkshopCommand("face", face: $0)) },
                            close: { edit(nil) },
                            apply: { Task { _ = await applyFace() } },
                            importSVG: { requestImport(.svg) }
                        )
                        .frame(maxHeight: min(area.size.height * 0.48, 375))
                        .background(panel, in: UnevenRoundedRectangle(topLeadingRadius: 24, topTrailingRadius: 24))
                        .task(id: PreviewKey(draft: draft, active: livePreview)) {
                            if livePreview, draft != originalFace { await model.preview(draft) }
                            else { model.resetPreview() }
                        }
                    } else {
                        selectionBar
                    }
                }
            }
        }
        .background(panel)
        .tint(mint)
        .task { await model.start() }
        .sheet(item: $sheet) { item in
            switch item {
            case .palette:
                palette
            case .die:
                if let die = model.die {
                    DieInspector(
                        die: die,
                        fonts: model.state?.fonts ?? [],
                        busy: model.busy,
                        save: { draft in
                            Task {
                                if await model.send(WorkshopCommand("editDie", settings: .die(draft)), fit: true, persist: true) {
                                    sheet = nil
                                }
                            }
                        },
                        generateBlank: { draft in
                            await model.send(WorkshopCommand("generateBlank", settings: .die(draft)), fit: true, persist: true)
                        }
                    )
                    .alert("Workplane", isPresented: Binding(get: { model.error != nil }, set: { if !$0 { model.error = nil } })) {
                        Button("OK") { model.error = nil }
                    } message: {
                        Text(model.error ?? "")
                    }
                }
            case .share(let urls):
                ShareSheet(urls: urls).ignoresSafeArea()
            }
        }
        .sheet(isPresented: $showProjectPicker) {
            SharedProjectPicker(open: { url in
                showProjectPicker = false
                Task { await model.openFromFiles(url) }
            }, cancel: { showProjectPicker = false })
        }
        .fileImporter(isPresented: $showImporter, allowedContentTypes: importKind?.types ?? ImportKind.svg.types) { result in
            switch result {
            case .success(let url):
                let kind = importKind
                Task {
                    if kind == .font {
                        await model.importFont(url)
                    } else if await model.importArtwork(url), let die = model.die {
                        showFace(die)
                    }
                }
            case .failure(let error):
                model.error = error.localizedDescription
            }
        }
        .fileExporter(isPresented: $showExporter, document: projectFile, contentType: .workplaneProject, defaultFilename: model.name) { result in
            switch result {
            case .success(let url):
                if let data = projectFile?.contents {
                    Task { await model.associateSavedCopy(url, data: data) }
                }
            case .failure(let error):
                model.error = error.localizedDescription
            }
        }
        .confirmationDialog("Replace the working project?", isPresented: $confirmReplace, titleVisibility: .visible) {
            Button("Discard local changes", role: .destructive) {
                if let action = replaceAction { performProjectAction(action) }
            }
            Button("Keep editing", role: .cancel) {}
        } message: {
            Text("Save the current project or use Save As before replacing your local changes.")
        }
        .confirmationDialog("Export all models", isPresented: $chooseSTLMode, titleVisibility: .visible) {
            Button("One STL") { exportSTL(separate: false) }
            Button("Separate STLs") { exportSTL(separate: true) }
            Button("Cancel", role: .cancel) {}
        }
        .confirmationDialog("Start a new project?", isPresented: $showNew, titleVisibility: .visible) {
            Button("New project", role: .destructive) {
                closeFace()
                Task { await model.newProject() }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Save a copy in Files first if you want to keep this project.")
        }
        .confirmationDialog("Delete this die?", isPresented: $showDelete, titleVisibility: .visible) {
            Button("Delete die", role: .destructive) {
                Task { _ = await model.send(WorkshopCommand("delete"), fit: true, persist: true) }
            }
        }
        .confirmationDialog("Replace the face artwork with numbers?", isPresented: $showNumber, titleVisibility: .visible) {
            Button("Auto-number", role: .destructive) {
                Task { _ = await model.send(WorkshopCommand("number"), persist: true) }
            }
        }
        .confirmationDialog("Apply face changes?", isPresented: $confirmFace, titleVisibility: .visible) {
            Button("Apply changes") {
                Task {
                    if await applyFace() { await performFaceAction(pendingFaceAction) }
                }
            }
            Button("Discard changes", role: .destructive) { Task { await performFaceAction(pendingFaceAction) } }
            Button("Keep editing", role: .cancel) {}
        }
        .alert("Workplane", isPresented: Binding(get: { model.error != nil }, set: { if !$0 { model.error = nil } })) {
            Button("OK") { model.error = nil }
        } message: { Text(model.error ?? "") }
    }

    private var toolbar: some View {
        HStack {
            Menu {
                Button("New project", systemImage: "doc.badge.plus") { showNew = true }
                Button("Open project…", systemImage: "folder") { requestProjectAction(.open) }
                Button("Add font…", systemImage: "textformat") { requestImport(.font) }
                if model.hasSharedProject {
                    Button("Save project", systemImage: "square.and.arrow.down") {
                        Task { await model.saveToFiles() }
                    }
                    Button("Reload project", systemImage: "arrow.clockwise") { requestProjectAction(.reload) }
                    Button("Save As…", systemImage: "doc.on.doc") { exportProjectCopy() }
                } else {
                    Button("Save project…", systemImage: "square.and.arrow.down") { exportProjectCopy() }
                }
            } label: {
                Image(systemName: "folder").frame(width: 44, height: 44)
            }.accessibilityLabel("Files")

            Spacer()
            VStack(spacing: 1) {
                Text("Workplane").font(.headline)
                if model.hasSharedProject || model.hasLocalChanges {
                    Text(model.name + (model.hasLocalChanges ? " •" : ""))
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer()

            Button {
                if model.selected == nil { chooseSTLMode = true }
                else { exportSTL(separate: false) }
            } label: {
                Image(systemName: "square.and.arrow.down").frame(width: 44, height: 44)
            }
            .accessibilityLabel("Export STL")
            .disabled(model.meshes.isEmpty)
        }
        .font(.title3)
        .padding(.horizontal, 12)
        .background(panel)
        .disabled(model.busy || faceDraft != nil)
    }

    private var selectionBar: some View {
        HStack(spacing: 8) {
            Button { sheet = .palette } label: {
                Label("Add die", systemImage: "plus").padding(.horizontal, 4)
            }.buttonStyle(.borderedProminent)

            if let state = model.state, !state.objects.isEmpty {
                Menu {
                    if state.selected != nil {
                        Button("Deselect model") {
                            Task { await model.send(WorkshopCommand("deselect")) }
                        }
                    }
                    ForEach(Array(state.objects.enumerated()), id: \.offset) { index, name in
                        Button("\(name) · \(index + 1)") {
                            Task { _ = await model.send(WorkshopCommand("select", index: index)) }
                        }
                    }
                } label: { Label(state.die?.name ?? "Objects", systemImage: "cube") }
                .buttonStyle(.bordered)
            }

            Spacer()
            if let die = model.die {
                Button {
                    showFace(die)
                } label: {
                    Image(systemName: "pencil").frame(width: 44, height: 44)
                }.accessibilityLabel("Edit face")
                Menu {
                    Button("Die settings…", systemImage: "slider.horizontal.3") { sheet = .die }
                    Button("Auto-number", systemImage: "number") { showNumber = true }
                    Button("Delete die", systemImage: "trash", role: .destructive) { showDelete = true }
                } label: {
                    Image(systemName: "ellipsis.circle").frame(width: 44, height: 44)
                }.accessibilityLabel("Die actions")
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 7)
        .background(panel)
        .disabled(model.busy)
    }

    private var palette: some View {
        NavigationStack {
            ScrollView {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 10), count: 3), spacing: 10) {
                    ForEach(DieKind.allCases) { kind in
                        Button {
                            Task {
                                if await model.send(WorkshopCommand("add", kind: kind), fit: true, persist: true) {
                                    sheet = nil
                                }
                            }
                        } label: {
                            VStack(spacing: 8) {
                                Image(systemName: kind == .D6 ? "cube" : kind == .D2 ? "circle" : "hexagon")
                                    .font(.title2).foregroundStyle(mint)
                                Text(kind.name).font(.footnote.weight(.medium)).lineLimit(1)
                            }
                            .frame(maxWidth: .infinity, minHeight: 76)
                            .background(panel, in: RoundedRectangle(cornerRadius: 15))
                        }.buttonStyle(.plain)
                    }
                }.padding()
            }
            .navigationTitle("Add die")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { sheet = nil } } }
        }
        .presentationDetents([.medium, .large])
        .disabled(model.busy)
    }

    private func exportProjectCopy() {
        Task {
            if let url = await model.projectCopy() {
                do {
                    projectFile = try ProjectFile(contents: Data(contentsOf: url, options: .mappedIfSafe))
                    showExporter = true
                } catch { model.error = error.localizedDescription }
            }
        }
    }

    private func exportSTL(separate: Bool) {
        Task {
            if let urls = await model.exportSTL(separate: separate) { exportedSTLs = urls }
        }
    }

    private func requestProjectAction(_ action: ProjectAction) {
        if model.hasLocalChanges {
            replaceAction = action
            confirmReplace = true
        } else {
            performProjectAction(action)
        }
    }

    private func performProjectAction(_ action: ProjectAction) {
        switch action {
        case .open: showProjectPicker = true
        case .reload: Task { await model.reloadSharedProject() }
        }
    }

    private func requestImport(_ kind: ImportKind) {
        importKind = kind
        showImporter = true
    }

    private func showFace(_ die: SelectedDie) {
        faceDraft = die.mark
        originalFace = die.mark
    }

    private func closeFace() {
        faceDraft = nil
        originalFace = nil
        model.resetPreview()
    }

    private func applyFace() async -> Bool {
        guard let faceDraft else { return true }
        let success = await model.send(WorkshopCommand("editFace", preview: false, settings: .face(faceDraft)), persist: true)
        if success { closeFace() }
        return success
    }

    private func edit(_ action: WorkshopCommand?) {
        guard !model.busy else { return }
        if faceDraft != originalFace {
            pendingFaceAction = action
            confirmFace = true
        } else {
            Task { await performFaceAction(action) }
        }
    }

    private func performFaceAction(_ action: WorkshopCommand?) async {
        closeFace()
        guard let action else { return }
        if await model.send(action), let die = model.die { showFace(die) }
    }
}

private struct PreviewKey: Equatable {
    let draft: FaceDraft
    let active: Bool
}

private struct FaceInspector: View {
    let die: SelectedDie
    let fonts: [FontOption]
    @Binding var draft: FaceDraft
    @Binding var live: Bool
    let warning: String?
    let busy: Bool
    let selectFace: (Int) -> Void
    let close: () -> Void
    let apply: () -> Void
    let importSVG: () -> Void

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Button(action: close) { Image(systemName: "xmark").frame(width: 44, height: 44) }
                    .accessibilityLabel("Close face editor")
                Text("Edit face").font(.headline)
                Text(die.name).font(.caption.weight(.medium)).foregroundStyle(.secondary)
                Spacer()
                Button("Done", action: apply).fontWeight(.semibold).frame(minWidth: 48, minHeight: 44)
            }.padding(.horizontal, 14)

            ScrollView {
                VStack(spacing: 11) {
                    Picker("Face", selection: Binding(get: { die.face }, set: selectFace)) {
                        ForEach(0..<die.faceCount, id: \.self) { Text(die.label(for: $0)).tag($0) }
                    }.frame(maxWidth: .infinity, alignment: .leading)
                    Picker("Mark", selection: $draft.mode) {
                        Text("Text").tag("text")
                        Text("SVG").tag("svg")
                        Text("Blank").tag("blank")
                    }.pickerStyle(.segmented)
                    if draft.mode == "text" {
                        TextField("Number or label", text: $draft.content).textFieldStyle(.roundedBorder)
                            .accessibilityIdentifier("faceText")
                        fontPicker("Font", selection: $draft.font, inherited: "Die font", fonts: fonts)
                    }
                    if draft.mode == "svg" {
                        Button("Load SVG…", systemImage: "doc") { importSVG() }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if !draft.content.isEmpty { Text(draft.content).font(.footnote).foregroundStyle(.secondary) }
                    }
                    if draft.mode != "blank" {
                        Picker("Relief", selection: $draft.raised) {
                            Text("Engraved").tag(false)
                            Text("Raised").tag(true)
                        }.pickerStyle(.segmented)
                        Toggle("Override depth", isOn: Binding(get: { draft.depth != nil }, set: {
                            draft.depth = $0 ? die.depth : nil
                        }))
                        if draft.depth != nil {
                            NumberRow(title: "Depth / height", value: Binding(get: { draft.depth ?? die.depth }, set: { draft.depth = $0 }), unit: "mm")
                        }
                        if draft.content == "6" || draft.content == "9", draft.mode == "text" {
                            Picker("6 / 9 mark", selection: $draft.indicator) {
                                ForEach(Indicator.allCases) { Text($0.rawValue).tag($0) }
                            }.frame(maxWidth: .infinity, alignment: .leading)
                            if draft.indicator != .None {
                                NumberRow(title: "Mark size", value: $draft.indicatorSize, unit: "%")
                                NumberRow(title: "Mark X", value: $draft.indicatorX, unit: "mm")
                                NumberRow(title: "Mark Y", value: $draft.indicatorY, unit: "mm")
                            }
                        }
                        DisclosureGroup("Placement") {
                            NumberRow(title: "Scale", value: $draft.scale, unit: "%")
                            NumberRow(title: "Rotation", value: $draft.degrees, unit: "°")
                            NumberRow(title: "Offset X", value: $draft.x, unit: "mm")
                            NumberRow(title: "Offset Y", value: $draft.y, unit: "mm")
                        }
                    }
                    if die.bumpers { Toggle("Bumper around this face", isOn: $draft.bumper) }
                    Toggle("Live preview", isOn: $live)
                    if let warning {
                        Text(warning).font(.footnote).foregroundStyle(.orange).frame(maxWidth: .infinity, alignment: .leading)
                    }
                }.padding(.horizontal, 18).padding(.bottom, 12)
            }.scrollDismissesKeyboard(.interactively)
        }.disabled(busy)
    }
}

private struct DieInspector: View {
    let die: SelectedDie
    let fonts: [FontOption]
    let busy: Bool
    let save: (DieDraft) -> Void
    let generateBlank: (DieDraft) async -> Bool
    @Environment(\.dismiss) private var dismiss
    @State private var draft: DieDraft
    @State private var blankAdded = false

    init(die: SelectedDie, fonts: [FontOption], busy: Bool, save: @escaping (DieDraft) -> Void,
         generateBlank: @escaping (DieDraft) async -> Bool) {
        self.die = die
        self.fonts = fonts
        self.busy = busy
        self.save = save
        self.generateBlank = generateBlank
        _draft = State(initialValue: DieDraft(die))
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Geometry") {
                    NumberRow(title: "Size", value: $draft.size, unit: "mm")
                    NumberRow(title: "Edge rounding", value: $draft.rounding, unit: "mm")
                    if die.kind == .D4Crystal {
                        NumberRow(title: "Body length", value: $draft.bodyLength, unit: "×")
                        NumberRow(title: "Point length", value: $draft.pointLength, unit: "×")
                    }
                    if let modifier = die.lengthModifier {
                        NumberRow(title: "Length modifier", value: Binding(get: {
                            draft.lengthModifier ?? modifier
                        }, set: { draft.lengthModifier = $0 }), unit: "mm²")
                    }
                    Toggle("Bumpers", isOn: $draft.bumpers)
                    if draft.bumpers { NumberRow(title: "Bumper width", value: $draft.bumperWidth, unit: "mm") }
                }
                Section("Marks") {
                    fontPicker("Font for all faces", selection: $draft.font, inherited: "Keep current", fonts: fonts)
                    NumberRow(title: "Mark size", value: $draft.markSize, unit: "%")
                    NumberRow(title: "Depth / height", value: $draft.depth, unit: "mm")
                }
                Section("Position") {
                    NumberRow(title: "X", value: $draft.x, unit: "mm")
                    NumberRow(title: "Y", value: $draft.y, unit: "mm")
                }
                Section {
                    Button("Generate Blank") {
                        blankAdded = false
                        Task { blankAdded = await generateBlank(draft) }
                    }
                    if blankAdded {
                        Label("Blank added to the project", systemImage: "checkmark")
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .navigationTitle(die.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button("Apply") { save(draft) } }
            }
            .disabled(busy)
        }
    }
}

private func fontPicker(_ title: String, selection: Binding<String?>, inherited: String, fonts: [FontOption]) -> some View {
    Picker(title, selection: selection) {
        Text(inherited).tag(String?.none)
        ForEach(fonts) { Text($0.name).tag(Optional($0.id)) }
    }.frame(maxWidth: .infinity, alignment: .leading)
}

private struct NumberRow: View {
    let title: String
    @Binding var value: Double
    let unit: String

    var body: some View {
        HStack {
            Text(title)
            Spacer()
            TextField(title, value: $value, format: .number.precision(.fractionLength(0...3)))
                .keyboardType(.numbersAndPunctuation)
                .multilineTextAlignment(.trailing)
                .frame(minWidth: 62, maxWidth: 94)
            Text(unit).foregroundStyle(.secondary)
        }.padding(.vertical, 4)
    }
}

private struct ShareSheet: UIViewControllerRepresentable {
    let urls: [URL]
    func makeUIViewController(context: Context) -> UIActivityViewController {
        UIActivityViewController(activityItems: urls, applicationActivities: nil)
    }
    func updateUIViewController(_ controller: UIActivityViewController, context: Context) {}
}
