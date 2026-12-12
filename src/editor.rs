use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use anyhow::Context;
use eframe::{
    egui::{self, Color32, Key, PointerButton, RichText},
    egui_wgpu,
};
use glam::{DMat3, DQuat, DVec2, DVec3, Vec3};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

use crate::{
    app_data::{self, RecentProjects},
    dense_mesh::DENSE_TRIANGLES,
    dice::{Die, Kind as DieKind},
    dice_dialog::{self, DiceDialog},
    font_library::FontLibrary,
    lettering::{Text, TextFont},
    model::{self, AlignAxis, AlignPoint, Footprint, Object, Scene, Shape},
    svg,
    viewport::{self, Camera, DisplayMesh, GpuTransform, Meshes, RenderGeometry, Workplane},
};

const BACKGROUND: Color32 = Color32::from_rgb(25, 34, 41);
const ACCENT: Color32 = Color32::from_rgb(113, 227, 193);
const HISTORY: usize = 60;
const REFERENCE: Color32 = Color32::from_rgb(255, 208, 112);
const RULER: Color32 = Color32::from_rgb(135, 192, 255);

fn editing_text(ctx: &egui::Context) -> bool {
    ctx.memory(|memory| memory.focused())
        .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
}

fn command_shortcut(ctx: &egui::Context, key: Key, shift: bool) -> String {
    let modifiers = if shift {
        egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT)
    } else {
        egui::Modifiers::COMMAND
    };
    ctx.format_shortcut(&egui::KeyboardShortcut::new(modifiers, key))
}

#[derive(Clone, Copy)]
enum Primitive {
    Box,
    Cylinder,
    Dice(&'static str, &'static [u8]),
    EditableDie(DieKind),
    Text,
}

const PALETTE: [(Primitive, &[u8]); 9 + DieKind::ALL.len()] = [
    (Primitive::Box, include_bytes!("../assets/shapes/box.png")),
    (
        Primitive::Cylinder,
        include_bytes!("../assets/shapes/cylinder.png"),
    ),
    (
        Primitive::Dice("D4", include_bytes!("../assets/shapes/d4.stl")),
        include_bytes!("../assets/shapes/d4.png"),
    ),
    (
        Primitive::Dice("D6", include_bytes!("../assets/shapes/d6.stl")),
        include_bytes!("../assets/shapes/d6.png"),
    ),
    (
        Primitive::Dice("D8", include_bytes!("../assets/shapes/d8.stl")),
        include_bytes!("../assets/shapes/d8.png"),
    ),
    (
        Primitive::Dice("D10", include_bytes!("../assets/shapes/d10.stl")),
        include_bytes!("../assets/shapes/d10.png"),
    ),
    (
        Primitive::Dice("D12", include_bytes!("../assets/shapes/d12.stl")),
        include_bytes!("../assets/shapes/d12.png"),
    ),
    (
        Primitive::Dice("D20", include_bytes!("../assets/shapes/d20.stl")),
        include_bytes!("../assets/shapes/d20.png"),
    ),
    (Primitive::Text, include_bytes!("../assets/shapes/text.png")),
    (
        Primitive::EditableDie(DieKind::D2),
        include_bytes!("../assets/shapes/d2.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D3),
        include_bytes!("../assets/shapes/d3.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D4),
        include_bytes!("../assets/shapes/d4-editable.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D4Crystal),
        include_bytes!("../assets/shapes/d4c.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D4Infinity),
        include_bytes!("../assets/shapes/d4i.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D4Pyramid),
        include_bytes!("../assets/shapes/d4p.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D6),
        include_bytes!("../assets/shapes/d6.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D8),
        include_bytes!("../assets/shapes/d8.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D10),
        include_bytes!("../assets/shapes/d10.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D00),
        include_bytes!("../assets/shapes/d00.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D12),
        include_bytes!("../assets/shapes/d12.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D12Rhombic),
        include_bytes!("../assets/shapes/d12r.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D16),
        include_bytes!("../assets/shapes/d16.png"),
    ),
    (
        Primitive::EditableDie(DieKind::D20),
        include_bytes!("../assets/shapes/d20.png"),
    ),
];

impl Primitive {
    fn name(self) -> &'static str {
        match self {
            Self::Box => "Box",
            Self::Cylinder => "Cylinder",
            Self::Dice(name, _) => name,
            Self::EditableDie(kind) => kind.name(),
            Self::Text => "Text",
        }
    }

    fn object(self, position: [f64; 3]) -> Object {
        let shape = match self {
            Self::Box => Shape::Box {
                size: [20., 20., 20.],
            },
            Self::Cylinder => Shape::Cylinder {
                size: [20., 20., 20.],
                sides: 48,
            },
            Self::Dice(name, data) => {
                return model::palette_mesh(name, data, position)
                    .expect("bundled shape must be a valid solid");
            }
            Self::Text => Shape::Text(Text::default()),
            Self::EditableDie(kind) => Shape::Die(Die::new(kind)),
        };
        Object::new(shape, position)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Handle {
    Corner([bool; 2]),
    Edge { axis: usize, high: bool },
    Height,
    Lift,
    Turn,
}

impl Handle {
    fn footprint_directions(self) -> Option<DVec2> {
        match self {
            Self::Corner(high) => Some(DVec2::from_array(
                high.map(|high| if high { 1. } else { -1. }),
            )),
            Self::Edge { axis, high } => {
                let mut direction = DVec2::ZERO;
                direction[axis] = if high { 1. } else { -1. };
                Some(direction)
            }
            _ => None,
        }
    }

    fn radius(self) -> f32 {
        if matches!(self, Self::Lift | Self::Height) {
            14.
        } else {
            9.
        }
    }
}

const FOOTPRINT_CORNERS: [[bool; 2]; 4] =
    [[false, false], [true, false], [true, true], [false, true]];

enum Gesture {
    Move {
        plane: Workplane,
    },
    Handle {
        index: usize,
        control: Handle,
        bounds_min: DVec3,
        dimensions: DVec3,
        footprint: Option<Footprint>,
    },
}

struct Drag {
    start: egui::Pos2,
    scene: Scene,
    gesture: Gesture,
}

const DIMENSION_NAMES: [&str; 3] = ["Width", "Depth", "Height"];

struct DimensionEdit {
    index: usize,
    axis: usize,
    anchor: egui::Pos2,
    value: String,
    focus: bool,
    error: Option<String>,
}

#[derive(Clone, Copy)]
enum TextTarget {
    Add(Option<DVec2>),
    Edit(usize),
}

struct TextEdit {
    target: TextTarget,
    text: Text,
    focus: bool,
    error: Option<String>,
}

pub struct Editor {
    thumbnails: [egui::TextureHandle; PALETTE.len()],
    scene: Scene,
    saved: Scene,
    path: Option<PathBuf>,
    recent_projects: RecentProjects,
    project_revision: Option<model::ProjectRevision>,
    selection: BTreeSet<usize>,
    align_reference: Option<usize>,
    workplane: Option<Workplane>,
    picking_workplane: bool,
    ruler: Option<DVec2>,
    picking_ruler: bool,
    picking_die_face: bool,
    dice_dialog: Option<DiceDialog>,
    dice_preview: Option<DicePreview>,
    undo: Vec<Scene>,
    redo: Vec<Scene>,
    camera: Camera,
    pan_mode: bool,
    pan_drag: Option<PointerButton>,
    meshes: Meshes,
    geometry: Arc<RenderGeometry>,
    transforms: Arc<Vec<GpuTransform>>,
    snap: f64,
    status: String,
    error: bool,
    drag: Option<Drag>,
    field_edit: Option<Scene>,
    dimension_edit: Option<DimensionEdit>,
    svg_import: Option<SvgImport>,
    stl_import: Option<mpsc::Receiver<anyhow::Result<LoadedStl>>>,
    text_edit: Option<TextEdit>,
    font_library: anyhow::Result<FontLibrary>,
    managing_fonts: bool,
    font_error: Option<String>,
    allow_close: bool,
    fit: bool,
}

struct DicePreview {
    original: Meshes,
    draft: Vec<(usize, Die)>,
    changed: Instant,
    submitted: bool,
    job: Option<DicePreviewJob>,
}

struct DicePreviewJob {
    draft: Vec<(usize, Die)>,
    result: mpsc::Receiver<Result<Meshes, String>>,
}

struct SvgImport {
    art: svg::Svg,
    settings: svg::Settings,
    error: Option<String>,
}

struct LoadedStl {
    object: Object,
    display: Option<DisplayMesh>,
}

impl Editor {
    pub fn new(ctx: &egui::Context, path: Option<PathBuf>) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        let serif = TextFont::LibreBaskerville.name();
        fonts.font_data.insert(
            serif.into(),
            Arc::new(egui::FontData::from_static(TextFont::LIBRE_BASKERVILLE)),
        );
        for (font, key) in TextFont::ALL
            .into_iter()
            .zip(["Hack", "Ubuntu-Light", serif])
        {
            fonts
                .families
                .insert(lettering_family(&font), vec![key.into()]);
        }
        ctx.set_fonts(fonts);
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(31, 40, 47);
        visuals.selection.bg_fill = Color32::from_rgb(46, 83, 78);
        ctx.set_visuals(visuals);
        ctx.style_mut(|style| {
            style.spacing.item_spacing = egui::vec2(8., 7.);
            style.spacing.button_padding = egui::vec2(10., 5.);
        });
        let mut app = Self {
            thumbnails: PALETTE.map(|(primitive, bytes)| {
                let image =
                    eframe::icon_data::from_png_bytes(bytes).expect("valid shape thumbnail");
                ctx.load_texture(
                    primitive.name(),
                    egui::ColorImage::from_rgba_unmultiplied(
                        [image.width as usize, image.height as usize],
                        &image.rgba,
                    ),
                    egui::TextureOptions::LINEAR,
                )
            }),
            scene: Scene::default(),
            saved: Scene::default(),
            path: None,
            recent_projects: RecentProjects::default(),
            project_revision: None,
            selection: BTreeSet::new(),
            align_reference: None,
            workplane: None,
            picking_workplane: false,
            ruler: None,
            picking_ruler: false,
            picking_die_face: false,
            dice_dialog: None,
            dice_preview: None,
            undo: Vec::new(),
            redo: Vec::new(),
            camera: Camera::default(),
            pan_mode: false,
            pan_drag: None,
            meshes: Vec::new(),
            geometry: Arc::new(RenderGeometry::default()),
            transforms: Arc::new(Vec::new()),
            snap: 1.,
            status: "Ready".into(),
            error: false,
            drag: None,
            field_edit: None,
            dimension_edit: None,
            svg_import: None,
            stl_import: None,
            text_edit: None,
            font_library: FontLibrary::user(),
            managing_fonts: false,
            font_error: None,
            allow_close: false,
            fit: false,
        };
        let recent_result = app_data::user_directory().and_then(|directory| {
            app.recent_projects
                .load(directory.join("recent-projects.json"))
        });
        if let Some(path) = path {
            app.open(path);
        }
        if let Err(error) = recent_result
            && !app.error
        {
            app.fail(error);
        }
        app
    }

    fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
        self.error = false;
    }

    fn fail(&mut self, error: anyhow::Error) {
        self.status = format!("{error:#}");
        self.error = true;
    }

    fn recolor(&mut self) {
        self.geometry = viewport::vertices(&self.meshes, |i| {
            let selected = self.selection.contains(&i);
            match (self.scene.objects[i].hole, selected) {
                (true, true) => [0.82, 0.9, 0.94, 0.23],
                (true, false) => [0.64, 0.71, 0.77, 0.17],
                (false, true) => [0.49, 0.97, 0.8, 1.],
                (false, false) => [0.27, 0.75, 0.68, 1.],
            }
        });
    }

    fn rebuild(&mut self) {
        let previous = std::mem::take(&mut self.meshes);
        for (index, object) in self.scene.objects.iter().enumerate() {
            if let Shape::Mesh(source) = &object.shape
                && source.faces.len() >= DENSE_TRIANGLES
            {
                let display = if let Some(display) = previous
                    .iter()
                    .find(|display| display.matches_dense(source))
                {
                    let mut display = display.clone();
                    display.set_dense_pose(index, object);
                    display
                } else {
                    DisplayMesh::from_dense(index, Arc::clone(source), object)
                };
                self.meshes.push(display);
                continue;
            }
            match object.solid() {
                Ok(body) => {
                    self.meshes.push(DisplayMesh::new(
                        index,
                        &body,
                        DVec3::from_array(object.position),
                    ));
                }
                Err(error) => {
                    self.status = format!("{error:#}");
                    self.error = true;
                }
            }
        }
        self.recolor();
        self.update_transforms();
    }

    fn refresh_pose(&mut self, index: usize) {
        let object = &self.scene.objects[index];
        if let Shape::Mesh(source) = &object.shape
            && let Ok(mesh) = self.meshes.binary_search_by_key(&index, |mesh| mesh.index)
            && self.meshes[mesh].matches_dense(source)
        {
            self.meshes[mesh].set_dense_pose(index, object);
            self.update_transforms();
        } else {
            self.rebuild();
        }
    }

    fn update_transforms(&mut self) {
        let transforms = Arc::make_mut(&mut self.transforms);
        transforms.resize_with(self.scene.objects.len(), GpuTransform::default);
        for mesh in &self.meshes {
            transforms[mesh.index] = mesh.gpu_transform();
        }
    }

    fn move_objects(&mut self, positions: impl IntoIterator<Item = (usize, [f64; 3])>) {
        let mut changed = false;
        for (index, position) in positions {
            let object = &mut self.scene.objects[index];
            if object.position == position {
                continue;
            }
            object.position = position;
            if let Ok(mesh) = self.meshes.binary_search_by_key(&index, |mesh| mesh.index) {
                self.meshes[mesh].position = DVec3::from_array(position);
            }
            changed = true;
        }
        if changed {
            self.update_transforms();
        }
    }

    fn commit_positions(&mut self, positions: Vec<(usize, [f64; 3])>) {
        let before = self.scene.clone();
        self.move_objects(positions);
        self.checkpoint(before);
    }

    fn checkpoint(&mut self, before: Scene) {
        if self.scene != before {
            self.undo.push(before);
            if self.undo.len() > HISTORY {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.scene.clone();
        let aligned_selection = self.align_reference.map(|_| self.selection.clone());
        change(self);
        if aligned_selection.is_some_and(|selection| selection != self.selection) {
            self.align_reference = None;
        }
        if self.scene != before {
            self.checkpoint(before);
            self.rebuild();
        }
    }

    fn undo(&mut self, redo: bool) {
        let (source, destination) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(scene) = source.pop() {
            destination.push(std::mem::replace(&mut self.scene, scene));
            self.selection.clear();
            self.align_reference = None;
            self.set_status(if redo { "Redone" } else { "Undone" });
            self.rebuild();
        }
    }

    fn add(&mut self, object: Object) {
        self.change(|app| {
            app.selection = BTreeSet::from([app.scene.objects.len()]);
            app.set_status(format!("Added {}", object.name));
            app.scene.objects.push(object);
        });
    }

    fn active_workplane(&self) -> Workplane {
        self.workplane.unwrap_or_default()
    }

    fn set_workplane(&mut self, plane: Option<Workplane>) {
        self.dimension_edit = None;
        if self.workplane != plane {
            self.ruler = None;
        }
        self.workplane = plane;
        self.picking_workplane = false;
        self.picking_ruler = false;
        if plane.is_some() {
            self.set_status("Workplane set on face");
        } else {
            self.set_status("Workplane reset to ground");
        }
    }

    fn toggle_workplane_picker(&mut self) {
        self.picking_die_face = false;
        self.picking_workplane = !self.picking_workplane;
        if self.picking_workplane {
            self.pan_mode = false;
            self.align_reference = None;
            self.picking_ruler = false;
            self.set_status("Click a face or empty space for ground");
        } else {
            self.set_status("Workplane pick cancelled");
        }
    }

    fn toggle_ruler_picker(&mut self) {
        self.picking_die_face = false;
        self.picking_ruler = !self.picking_ruler;
        if self.picking_ruler {
            self.pan_mode = false;
            self.align_reference = None;
            self.picking_workplane = false;
            self.set_status("Click the workplane to set zero · Select one object to measure it");
        } else {
            self.set_status("Ruler pick cancelled");
        }
    }

    fn pick_ruler(&mut self, matrix: glam::Mat4, rect: egui::Rect, pointer: egui::Pos2) {
        let plane = self.active_workplane();
        let vertex = viewport::snap_vertex_on_plane(&self.meshes, matrix, rect, pointer, plane);
        let datum = vertex.map(|vertex| plane.coordinates(vertex)).or_else(|| {
            plane
                .intersect(viewport::ray(matrix, rect, pointer))
                .map(|point| (point / self.snap).round() * self.snap)
        });
        if let Some(datum) = datum {
            self.ruler = Some(datum);
            self.picking_ruler = false;
            self.set_status("Ruler set · Select one object to view and edit its offsets");
        } else {
            self.fail(anyhow::anyhow!("Point the camera toward the workplane"));
        }
    }

    fn ruler_offset(&self, index: usize) -> Option<DVec3> {
        let plane = self.active_workplane();
        let origin = plane.point(self.ruler?);
        let mesh = self.meshes.iter().find(|mesh| mesh.index == index)?;
        Some(plane.basis.transpose() * (mesh.footprint(plane).min - origin))
    }

    fn pick_workplane(&mut self, ray: (Vec3, Vec3)) {
        self.set_workplane(viewport::pick_surface(&self.meshes, ray).map(|hit| hit.plane));
    }

    fn place_primitive(&mut self, primitive: Primitive, coordinates: DVec2) {
        if matches!(primitive, Primitive::Text) {
            self.edit_text(TextTarget::Add(Some(coordinates)));
            return;
        }
        self.place_on_workplane(primitive.object([0.; 3]), coordinates);
    }

    fn place_on_workplane(&mut self, mut object: Object, coordinates: DVec2) {
        let plane = self.active_workplane();
        let position = plane.point(coordinates);
        if position.is_finite() && position.abs().max_element() <= 1e6 {
            object.position = position.to_array();
            if plane.basis != DMat3::IDENTITY {
                object.set_orientation(DQuat::from_mat3(&plane.basis));
            }
            self.add(object);
        } else {
            self.fail(anyhow::anyhow!("Shape is outside the work area"));
        }
    }

    fn add_primitive(&mut self, primitive: Primitive) {
        if matches!(primitive, Primitive::Text) {
            self.edit_text(TextTarget::Add(None));
            return;
        }
        if self.workplane.is_some() {
            self.place_primitive(primitive, DVec2::ZERO);
            return;
        }
        let mut object = primitive.object([0.; 3]);
        let left_extent = match &object.shape {
            Shape::Mesh(mesh) => mesh
                .vertices
                .iter()
                .map(|point| -f64::from(point[0]))
                .fold(0., f64::max),
            Shape::Die(die) => die.left_extent(),
            _ => 10.,
        };
        object.position[0] = self.ground_x(left_extent);
        self.add(object);
        self.fit = true;
    }

    fn ground_x(&self, left_extent: f64) -> f64 {
        self.meshes
            .iter()
            .map(|mesh| f64::from(mesh.max().x) + left_extent + 4.)
            .reduce(f64::max)
            .unwrap_or(0.)
    }

    fn group(&mut self) {
        if self.selection.len() < 2 {
            return;
        }
        let objects = self
            .selection
            .iter()
            .map(|&i| self.scene.objects[i].clone())
            .collect();
        match model::group(objects) {
            Ok(group) => self.change(|app| {
                for &i in app.selection.iter().rev() {
                    app.scene.objects.remove(i);
                }
                app.selection = BTreeSet::from([app.scene.objects.len()]);
                app.scene.objects.push(group);
                app.set_status("Grouped selection");
            }),
            Err(error) => self.fail(error),
        }
    }

    fn ungroup(&mut self) {
        let Some(index) = self.single() else {
            return;
        };
        match model::ungroup(&self.scene.objects[index]) {
            Ok(children) => self.change(|app| {
                app.scene.objects.remove(index);
                let first = app.scene.objects.len();
                app.scene.objects.extend(children);
                app.selection = (first..app.scene.objects.len()).collect();
                app.set_status("Ungrouped selection");
            }),
            Err(error) => self.fail(error),
        }
    }

    fn single(&self) -> Option<usize> {
        (self.selection.len() == 1).then(|| *self.selection.first().unwrap())
    }

    fn toggle_holes(&mut self, hole: bool) {
        self.change(|app| {
            for &i in &app.selection {
                app.scene.objects[i].hole = hole;
            }
        });
    }

    fn select(&mut self, index: Option<usize>, extend: bool) {
        self.dimension_edit = None;
        self.picking_die_face = false;
        self.align_reference = None;
        if !extend {
            self.selection.clear();
        }
        if let Some(i) = index
            && (!extend || !self.selection.remove(&i))
        {
            self.selection.insert(i);
        }
        self.recolor();
    }

    fn delete(&mut self) {
        self.change(|app| {
            for &index in app.selection.iter().rev() {
                app.scene.objects.remove(index);
            }
            app.selection.clear();
        });
    }

    fn duplicate(&mut self) {
        self.change(|app| {
            let first = app.scene.objects.len();
            for &i in &app.selection {
                let mut copy = app.scene.objects[i].clone();
                copy.position[0] += 5.;
                app.scene.objects.push(copy);
            }
            app.selection = (first..app.scene.objects.len()).collect();
        });
    }

    fn drop_to_plane(&mut self) {
        let plane = self.active_workplane();
        let selection: Vec<_> = self
            .meshes
            .iter()
            .filter(|mesh| self.selection.contains(&mesh.index))
            .map(|mesh| (mesh.index, mesh.clearance(plane)))
            .collect();
        if let Some(bottom) = selection
            .iter()
            .map(|&(_, clearance)| clearance)
            .reduce(f64::min)
            && bottom.abs() > 1e-9
        {
            let offset = plane.normal() * -bottom;
            let position = |object: &Object| DVec3::from_array(object.position) + offset;
            if selection
                .iter()
                .any(|&(i, _)| position(&self.scene.objects[i]).abs().max_element() > 1e6)
            {
                self.fail(anyhow::anyhow!("Dropped shape is outside the work area"));
                return;
            }
            let positions = selection
                .into_iter()
                .map(|(index, _)| (index, position(&self.scene.objects[index]).to_array()))
                .collect();
            self.commit_positions(positions);
        }
    }

    fn confirm_discard(&mut self) -> bool {
        if self.scene == self.saved {
            return true;
        }
        match MessageDialog::new()
            .set_title("Unsaved work")
            .set_description("Save changes before continuing?")
            .set_level(MessageLevel::Warning)
            .set_buttons(MessageButtons::YesNoCancelCustom(
                "Save".into(),
                "Discard".into(),
                "Cancel".into(),
            ))
            .show()
        {
            MessageDialogResult::Custom(answer) if answer == "Save" => self.save(false),
            MessageDialogResult::Custom(answer) if answer == "Discard" => true,
            _ => false,
        }
    }

    fn reset(&mut self, scene: Scene, path: Option<PathBuf>) {
        self.dimension_edit = None;
        self.text_edit = None;
        self.dice_dialog = None;
        self.dice_preview = None;
        self.picking_die_face = false;
        self.stl_import = None;
        self.scene = scene;
        self.saved = self.scene.clone();
        self.path = path;
        self.project_revision = None;
        self.selection.clear();
        self.align_reference = None;
        self.undo.clear();
        self.redo.clear();
        self.camera = Camera::default();
        self.workplane = None;
        self.picking_workplane = false;
        self.ruler = None;
        self.picking_ruler = false;
        self.fit = true;
        self.rebuild();
    }

    fn open(&mut self, path: PathBuf) {
        match model::open_versioned(&path) {
            Ok((scene, revision)) => {
                self.set_status(format!(
                    "Opened {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
                self.reset(scene, Some(path.clone()));
                self.project_revision = Some(revision);
                self.remember_project(&path);
            }
            Err(error) => self.fail(error.context("Could not open project")),
        }
    }

    fn open_dialog(&mut self) {
        if self.confirm_discard()
            && let Some(path) = FileDialog::new()
                .add_filter("Workplane project", &["workplane"])
                .pick_file()
        {
            self.open(path);
        }
    }

    fn save(&mut self, save_as: bool) -> bool {
        let path = if save_as || self.path.is_none() {
            FileDialog::new()
                .add_filter("Workplane project", &["workplane"])
                .set_file_name(
                    self.path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|s| s.to_str())
                        .unwrap_or("Untitled.workplane"),
                )
                .save_file()
        } else {
            self.path.clone()
        };
        let Some(path) = path else {
            return false;
        };
        let expected = if self.path.as_deref() == Some(path.as_path()) {
            self.project_revision
        } else {
            None
        };
        match model::save_versioned(&self.scene, &path, expected) {
            Ok(revision) => {
                self.set_status(format!(
                    "Saved {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
                self.path = Some(path.clone());
                self.project_revision = Some(revision);
                self.saved = self.scene.clone();
                self.remember_project(&path);
                true
            }
            Err(error) => {
                self.fail(error.context("Could not save project"));
                false
            }
        }
    }

    fn remember_project(&mut self, path: &Path) {
        if let Err(error) = self.recent_projects.remember(path) {
            self.fail(error);
        }
    }

    fn import(&mut self, ctx: &egui::Context) {
        if self.stl_import.is_some() {
            return;
        }
        if let Some(path) = FileDialog::new()
            .add_filter("STL mesh", &["stl"])
            .pick_file()
        {
            let (send, receive) = mpsc::channel();
            let ctx = ctx.clone();
            self.set_status(format!(
                "Importing {}…",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
            let worker = std::thread::Builder::new()
                .name("Workplane STL import".into())
                .spawn(move || {
                    let result = model::import(&path).map(|object| {
                        let display = match &object.shape {
                            Shape::Mesh(source) if source.faces.len() >= DENSE_TRIANGLES => {
                                Some(DisplayMesh::from_dense(0, Arc::clone(source), &object))
                            }
                            _ => None,
                        };
                        LoadedStl { object, display }
                    });
                    let _ = send.send(result);
                    ctx.request_repaint();
                });
            match worker {
                Ok(_) => self.stl_import = Some(receive),
                Err(error) => {
                    self.fail(anyhow::Error::from(error).context("Could not start STL import"))
                }
            }
        }
    }

    fn finish_stl_import(&mut self) {
        let Some(receive) = &self.stl_import else {
            return;
        };
        let result = match receive.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("The STL import worker stopped"))
            }
        };
        self.stl_import = None;
        match result {
            Ok(loaded) => {
                if let Some(display) = loaded.display {
                    self.meshes.push(display);
                }
                self.add(loaded.object);
                self.fit = true;
            }
            Err(error) => self.fail(error.context("Could not import STL")),
        }
    }

    fn import_svg(&mut self) {
        if let Some(path) = FileDialog::new()
            .add_filter("SVG vector drawing", &["svg"])
            .pick_file()
        {
            match svg::Svg::open(&path) {
                Ok(art) => {
                    self.svg_import = Some(SvgImport {
                        art,
                        settings: svg::Settings::default(),
                        error: None,
                    })
                }
                Err(error) => self.fail(error.context("Could not import SVG")),
            }
        }
    }

    fn edit_text(&mut self, target: TextTarget) {
        let text = match target {
            TextTarget::Add(_) => Text::default(),
            TextTarget::Edit(index) => {
                let Shape::Text(text) = &self.scene.objects[index].shape else {
                    return;
                };
                text.clone()
            }
        };
        self.text_edit = Some(TextEdit {
            target,
            text,
            focus: true,
            error: None,
        });
    }

    fn show_text_edit(&mut self, ctx: &egui::Context) {
        let Some(edit) = &mut self.text_edit else {
            return;
        };
        let target = edit.target;
        let fonts = self
            .font_library
            .as_ref()
            .map_or(&[][..], |library| library.fonts());
        let embedded = match target {
            TextTarget::Edit(index) => match &self.scene.objects[index].shape {
                Shape::Text(Text {
                    font: TextFont::Custom(font),
                    ..
                }) if !fonts.contains(font) => Some(font),
                _ => None,
            },
            TextTarget::Add(_) => None,
        };
        let preview = lettering_preview(ctx, &edit.text.font);
        let mut applied = None;
        let response = egui::Modal::new(egui::Id::new("text_edit")).show(ctx, |ui| {
            let adding = matches!(target, TextTarget::Add(_));
            ui.set_min_width(280.);
            ui.heading(if adding { "Add text" } else { "Edit text" });
            let input = ui.add(
                egui::TextEdit::singleline(&mut edit.text.content)
                    .char_limit(128)
                    .desired_width(270.)
                    .font(egui::FontId::new(16., preview))
                    .hint_text("Numbers or a short label"),
            );
            if edit.focus {
                input.request_focus();
                if let Some(mut state) = egui::TextEdit::load_state(ctx, input.id) {
                    use egui::text::{CCursor, CCursorRange};
                    state.cursor.set_char_range(Some(CCursorRange::two(
                        CCursor::new(0),
                        CCursor::new(edit.text.content.chars().count()),
                    )));
                    state.store(ctx, input.id);
                }
                edit.focus = false;
            }
            egui::Grid::new("text_size").num_columns(2).show(ui, |ui| {
                ui.label("Font");
                let font = egui::ComboBox::from_id_salt("lettering_font")
                    .selected_text(edit.text.font.name())
                    .show_ui(ui, |ui| {
                        for font in TextFont::ALL {
                            let name = font.name().to_owned();
                            ui.selectable_value(&mut edit.text.font, font, name);
                        }
                        for font in fonts {
                            ui.selectable_value(
                                &mut edit.text.font,
                                TextFont::Custom(Arc::clone(font)),
                                font.name(),
                            );
                        }
                        if let Some(font) = embedded {
                            ui.selectable_value(
                                &mut edit.text.font,
                                TextFont::Custom(Arc::clone(font)),
                                font.name(),
                            );
                        }
                    });
                font.response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::ComboBox,
                        true,
                        edit.text.font.name(),
                    )
                });
                ui.end_row();
                ui.label("Letter height");
                ui.add(
                    egui::DragValue::new(&mut edit.text.size)
                        .speed(0.1)
                        .range(0.1..=1_000.)
                        .suffix(" mm"),
                );
                ui.end_row();
                ui.label("Extrusion depth");
                ui.add(
                    egui::DragValue::new(&mut edit.text.depth)
                        .speed(0.05)
                        .range(0.1..=10_000.)
                        .suffix(" mm"),
                );
                ui.end_row();
            });
            if let Some(error) = &edit.error {
                ui.colored_label(Color32::LIGHT_RED, error);
            }
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
                let enter = input.lost_focus() && ctx.input(|i| i.key_pressed(Key::Enter));
                if ui.button(if adding { "Add" } else { "Apply" }).clicked() || enter {
                    let shape = Shape::Text(edit.text.clone());
                    let mut object = match target {
                        TextTarget::Add(_) => Object::new(shape.clone(), [0.; 3]),
                        TextTarget::Edit(index) => self.scene.objects[index].clone(),
                    };
                    object.shape = shape;
                    match object.solid() {
                        Ok(body) => applied = Some((object, -body.bounding_box().min.x)),
                        Err(error) => edit.error = Some(format!("{error:#}")),
                    }
                }
            });
        });
        if response.should_close() || applied.is_some() {
            self.text_edit = None;
        }
        if let Some((mut object, left_extent)) = applied {
            match target {
                TextTarget::Edit(index) => {
                    self.change(|editor| editor.scene.objects[index] = object)
                }
                TextTarget::Add(coordinates) => {
                    if coordinates.is_some() || self.workplane.is_some() {
                        self.place_on_workplane(object, coordinates.unwrap_or(DVec2::ZERO));
                    } else {
                        object.position[0] = self.ground_x(left_extent);
                        self.add(object);
                        self.fit = true;
                    }
                }
            }
        }
    }

    fn manage_fonts(&mut self, ctx: &egui::Context) {
        if !self.managing_fonts {
            return;
        }
        let mut add = false;
        let mut remove = None;
        let response = egui::Modal::new(egui::Id::new("manage_fonts")).show(ctx, |ui| {
            ui.set_min_width(330.);
            ui.heading("Manage fonts");
            egui::ScrollArea::vertical()
                .max_height(280.)
                .show(ui, |ui| {
                    for font in TextFont::ALL {
                        ui.horizontal(|ui| {
                            ui.label(font.name());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.weak("Built in");
                                },
                            );
                        });
                    }
                    if let Ok(library) = &self.font_library {
                        for (index, font) in library.fonts().iter().enumerate() {
                            ui.push_id(index, |ui| {
                                ui.horizontal(|ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .button("Remove")
                                                .on_hover_text(format!(
                                                    "Remove {} from the font picker",
                                                    font.name()
                                                ))
                                                .clicked()
                                            {
                                                remove = Some(index);
                                            }
                                            ui.add(egui::Label::new(font.name()).truncate());
                                        },
                                    );
                                });
                            });
                        }
                    }
                });
            let error = self.font_error.as_deref().map(str::to_owned).or_else(|| {
                self.font_library
                    .as_ref()
                    .err()
                    .map(|error| format!("{error:#}"))
            });
            if let Some(error) = error {
                ui.colored_label(Color32::LIGHT_RED, error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                add = ui
                    .add_enabled(self.font_library.is_ok(), egui::Button::new("Add font…"))
                    .clicked();
                if ui.button("Done").clicked() {
                    ui.close();
                }
            });
        });
        if response.should_close() {
            self.managing_fonts = false;
        }
        if let Ok(library) = &mut self.font_library {
            let result = if add {
                FileDialog::new()
                    .add_filter("TrueType or OpenType font", &["ttf", "otf"])
                    .pick_file()
                    .map(|path| library.add(&path))
            } else {
                remove.map(|index| library.remove(index))
            };
            if let Some(result) = result {
                self.font_error = result.err().map(|error| format!("{error:#}"));
            }
        }
    }

    fn show_svg_import(&mut self, ctx: &egui::Context) {
        let Some(import) = &mut self.svg_import else {
            return;
        };
        let mut object = None;
        let response = egui::Modal::new(egui::Id::new("svg_import")).show(ctx, |ui| {
            ui.set_min_width(315.);
            ui.heading("Import SVG");
            ui.label(&import.art.name);
            ui.separator();
            let settings = &mut import.settings;
            egui::Grid::new("svg_import_settings")
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label("Center on");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut settings.center_on_art, true, "Art");
                        ui.selectable_value(&mut settings.center_on_art, false, "Artboard");
                    });
                    ui.end_row();
                    ui.label("Scale");
                    ui.add(
                        egui::DragValue::new(&mut settings.scale_percent)
                            .speed(1.)
                            .range(0.001..=100_000.)
                            .suffix(" %"),
                    );
                    ui.end_row();
                    let [width, depth] = import.art.dimensions(settings.scale_percent);
                    ui.label("Artwork size");
                    ui.label(format!("{width:.2} × {depth:.2} mm"));
                    ui.end_row();
                    ui.label("Height");
                    ui.add(
                        egui::DragValue::new(&mut settings.height)
                            .speed(0.25)
                            .range(0.1..=10_000.)
                            .suffix(" mm"),
                    );
                    ui.end_row();
                    ui.label("Fill mode");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut settings.fill, svg::Fill::Solid, "Solid");
                        ui.selectable_value(&mut settings.fill, svg::Fill::InnerLine, "Inner Line");
                        ui.selectable_value(&mut settings.fill, svg::Fill::OuterLine, "Outer Line");
                    });
                    ui.end_row();
                    if settings.fill != svg::Fill::Solid {
                        ui.label("Line width");
                        ui.add(
                            egui::DragValue::new(&mut settings.line_width)
                                .speed(0.05)
                                .range(0.01..=1000.)
                                .suffix(" mm"),
                        );
                        ui.end_row();
                    }
                });
            if let Some(error) = &import.error {
                ui.colored_label(Color32::LIGHT_RED, error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
                if ui.button("Import").clicked() {
                    match import.art.object(settings) {
                        Ok(imported) => object = Some(imported),
                        Err(error) => import.error = Some(format!("{error:#}")),
                    }
                }
            });
        });
        if response.should_close() || object.is_some() {
            self.svg_import = None;
        }
        if let Some(object) = object {
            self.place_on_workplane(object, DVec2::ZERO);
            self.fit = true;
        }
    }

    fn export(&mut self) {
        let selection: Vec<_> = self.selection.iter().copied().collect();
        let result = if selection.is_empty() {
            if !self.scene.objects.iter().any(|object| !object.hole) {
                self.fail(anyhow::anyhow!("There are no solids to export"));
                return;
            }
            let mode = match MessageDialog::new()
                .set_title("Export STL")
                .set_description("Export all models as one STL or as separate files?")
                .set_buttons(MessageButtons::YesNoCancelCustom(
                    "One STL".into(),
                    "Separate STLs".into(),
                    "Cancel".into(),
                ))
                .show()
            {
                MessageDialogResult::Custom(answer) if answer == "One STL" => {
                    model::StlExport::Combined
                }
                MessageDialogResult::Custom(answer) if answer == "Separate STLs" => {
                    model::StlExport::Separate
                }
                _ => return,
            };
            let mut dialog = FileDialog::new().set_title("Choose an STL export folder");
            if let Ok(directory) = self.stl_export_folder() {
                dialog = dialog.set_directory(directory);
            }
            let Some(directory) = dialog.pick_folder() else {
                return;
            };
            self.export_stl_to(&directory, mode)
        } else {
            self.stl_export_folder().and_then(|directory| {
                if self.path.is_none() {
                    std::fs::create_dir_all(&directory)?;
                }
                self.export_stl_to(&directory, model::StlExport::Selection(&selection))
            })
        };
        match result {
            Ok(paths) => {
                let description = if let [path] = paths.as_slice() {
                    path.display().to_string()
                } else {
                    format!(
                        "{} STL files to {}",
                        paths.len(),
                        paths[0].parent().unwrap().display()
                    )
                };
                self.set_status(format!("Exported {description}"));
            }
            Err(error) => self.fail(error.context("Could not export STL")),
        }
    }

    fn stl_export_folder(&self) -> anyhow::Result<PathBuf> {
        if let Some(path) = &self.path {
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty());
            return Ok(parent.unwrap_or_else(|| Path::new(".")).to_path_buf());
        }
        std::env::home_dir()
            .map(|home| home.join("Downloads"))
            .context("Could not find the Downloads folder")
    }

    fn export_stl_to(
        &self,
        directory: &Path,
        mode: model::StlExport<'_>,
    ) -> anyhow::Result<Vec<PathBuf>> {
        let name = self.path.as_deref().and_then(Path::file_stem);
        let name = name.map(|name| name.to_string_lossy());
        model::export_stl(
            &self.scene,
            directory,
            name.as_deref().unwrap_or("Untitled"),
            mode,
        )
    }

    fn edit_dice(&mut self, face: usize) {
        let items: Vec<_> = self
            .selection
            .iter()
            .filter_map(|&index| {
                let Shape::Die(die) = &self.scene.objects[index].shape else {
                    return None;
                };
                Some((index, die.clone()))
            })
            .collect();
        if !items.is_empty() && items.len() == self.selection.len() {
            self.picking_die_face = false;
            self.dice_dialog = Some(DiceDialog::new(items, face));
        }
    }

    fn toggle_die_face_picker(&mut self) {
        self.picking_die_face = !self.picking_die_face;
        if self.picking_die_face {
            self.pan_mode = false;
            self.align_reference = None;
            self.picking_workplane = false;
            self.picking_ruler = false;
            self.set_status("Click a face of the selected die");
        } else {
            self.set_status("Die face selection cancelled");
        }
    }

    fn pick_die_face(&mut self, ray: (Vec3, Vec3)) {
        let Some(index) = self.single() else { return };
        if let Some(hit) =
            viewport::pick_surface(&self.meshes, ray).filter(|hit| hit.index == index)
            && let Some(face) = self.die_face_at(&hit)
        {
            self.edit_dice(face);
        }
    }

    fn die_face_at(&self, hit: &viewport::SurfaceHit) -> Option<usize> {
        let object = &self.scene.objects[hit.index];
        let Shape::Die(die) = &object.shape else {
            return None;
        };
        let point = object.linear_transform().inverse()
            * (hit.plane.origin - DVec3::from_array(object.position));
        Some(die.face_at(point))
    }

    fn show_dice_dialog(&mut self, ctx: &egui::Context) {
        let Some(edit) = &mut self.dice_dialog else {
            return;
        };
        let fonts = self
            .font_library
            .as_ref()
            .map_or(&[][..], |library| library.fonts());
        let action = edit.show(ctx, fonts);
        if matches!(action, dice_dialog::Action::Stay) && edit.preview {
            self.update_dice_preview(ctx);
            return;
        }
        edit.preview_error = None;
        self.restore_dice_preview();
        match action {
            dice_dialog::Action::Stay => {}
            dice_dialog::Action::Cancel => self.dice_dialog = None,
            dice_dialog::Action::Apply => {
                let items = self.dice_dialog.take().expect("open dice dialog").items;
                self.commit_dice(items);
            }
            dice_dialog::Action::GenerateBlank => self.generate_die_blank(),
        }
    }

    fn generate_die_blank(&mut self) {
        let edit = self.dice_dialog.as_ref().expect("open dice dialog");
        let (index, die) = &edit.items[0];
        let result = self.scene.fitted_die_blank(*index, die).map(|blank| {
            self.change(|app| {
                app.set_status(format!("Added {}", blank.name));
                app.scene.objects.push(blank);
            });
            self.fit = true;
        });
        self.dice_dialog.as_mut().unwrap().set_blank_result(result);
    }

    fn restore_dice_preview(&mut self) {
        if let Some(preview) = self.dice_preview.take() {
            self.meshes = preview.original;
            self.recolor();
            self.update_transforms();
        }
    }

    fn update_dice_preview(&mut self, ctx: &egui::Context) {
        const DEBOUNCE: Duration = Duration::from_millis(140);
        let edit = self.dice_dialog.as_mut().expect("open dice dialog");
        let preview = self.dice_preview.get_or_insert_with(|| DicePreview {
            original: self.meshes.clone(),
            draft: edit.items.clone(),
            changed: Instant::now(),
            submitted: false,
            job: None,
        });
        if preview.draft != edit.items {
            preview.draft.clone_from(&edit.items);
            preview.changed = Instant::now();
            preview.submitted = false;
            edit.preview_error = None;
        }
        let ready = preview
            .job
            .as_ref()
            .and_then(|job| match job.result.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Live preview could not finish.".to_owned()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            });
        let mut refresh = false;
        if let Some(result) = ready
            && preview.job.take().unwrap().draft == edit.items
        {
            match result {
                Ok(replacements) => {
                    for mesh in replacements {
                        if let Ok(index) = self
                            .meshes
                            .binary_search_by_key(&mesh.index, |mesh| mesh.index)
                        {
                            self.meshes[index] = mesh;
                        } else {
                            let index = self
                                .meshes
                                .partition_point(|current| current.index < mesh.index);
                            self.meshes.insert(index, mesh);
                        }
                    }
                    edit.preview_error = None;
                    refresh = true;
                }
                Err(error) => edit.preview_error = Some(error),
            }
        }
        if preview.job.is_none() && !preview.submitted {
            if let Some(delay) = DEBOUNCE.checked_sub(preview.changed.elapsed()) {
                ctx.request_repaint_after(delay);
            } else {
                let objects: Vec<_> = preview
                    .draft
                    .iter()
                    .map(|(index, die)| {
                        let mut object = self.scene.objects[*index].clone();
                        object.shape = Shape::Die(die.clone());
                        (*index, object)
                    })
                    .collect();
                let (sender, result) = mpsc::channel();
                let context = ctx.clone();
                let worker = std::thread::Builder::new()
                    .name("workplane-die-preview".into())
                    .spawn(move || {
                        let meshes = objects
                            .into_iter()
                            .map(|(index, object)| {
                                let body = object.solid().map_err(|error| format!("{error:#}"))?;
                                Ok(DisplayMesh::new(
                                    index,
                                    &body,
                                    DVec3::from_array(object.position),
                                ))
                            })
                            .collect();
                        let _ = sender.send(meshes);
                        context.request_repaint();
                    });
                preview.submitted = true;
                match worker {
                    Ok(_) => {
                        preview.job = Some(DicePreviewJob {
                            draft: preview.draft.clone(),
                            result,
                        })
                    }
                    Err(error) => {
                        edit.preview_error = Some(format!("Could not start live preview: {error}"))
                    }
                }
            }
        }
        if refresh {
            self.recolor();
            self.update_transforms();
            ctx.request_repaint();
        }
    }

    fn commit_dice(&mut self, items: Vec<(usize, Die)>) {
        let count = items.len();
        self.change(|app| {
            for (index, die) in items {
                app.scene.objects[index].shape = Shape::Die(die);
            }
        });
        self.set_status(format!(
            "Updated {count} {}",
            if count == 1 { "die" } else { "dice" }
        ));
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.managing_fonts
            || self.dimension_edit.is_some()
            || self.svg_import.is_some()
            || self.text_edit.is_some()
            || self.dice_dialog.is_some()
            || editing_text(ctx)
        {
            return;
        }
        let menu = |key, shift| {
            let modifiers = if shift {
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT
            } else {
                egui::Modifiers::COMMAND
            };
            ctx.input_mut(|input| input.consume_key(modifiers, key))
        };
        if menu(Key::S, true) {
            self.save(true);
            return;
        }
        if menu(Key::S, false) {
            self.save(false);
            return;
        }
        if menu(Key::O, false) {
            self.open_dialog();
            return;
        }
        if menu(Key::Z, true) {
            self.undo(true);
            return;
        }
        if menu(Key::Z, false) {
            self.undo(false);
            return;
        }
        if menu(Key::G, true) {
            self.ungroup();
            return;
        }
        if menu(Key::G, false) {
            self.group();
            return;
        }
        if menu(Key::D, false) {
            self.duplicate();
            return;
        }
        if menu(Key::A, false) {
            self.align_reference = None;
            self.selection = (0..self.scene.objects.len()).collect();
            self.recolor();
            return;
        }
        let (command, shift) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift));
        if command {
            return;
        }
        let pressed = |k| ctx.input(|i| i.key_pressed(k));
        if pressed(Key::Delete) || pressed(Key::Backspace) {
            self.delete();
        }
        if pressed(Key::Escape) {
            if self.picking_die_face {
                self.toggle_die_face_picker();
            } else if self.picking_workplane {
                self.toggle_workplane_picker();
            } else if self.picking_ruler {
                self.toggle_ruler_picker();
            } else if self.align_reference.take().is_none() {
                self.select(None, false);
            }
        }
        if pressed(Key::W) {
            self.toggle_workplane_picker();
        }
        if pressed(Key::R) {
            self.toggle_ruler_picker();
        }
        if pressed(Key::L) {
            self.toggle_align();
        }
        if pressed(Key::H) {
            self.toggle_holes(true);
        }
        if pressed(Key::S) {
            self.toggle_holes(false);
        }
        if pressed(Key::D) {
            self.drop_to_plane();
        }
        if pressed(Key::F) {
            self.fit = true;
        }
        let offset = [
            i32::from(pressed(Key::ArrowRight)) - i32::from(pressed(Key::ArrowLeft)),
            i32::from(pressed(Key::ArrowUp)) - i32::from(pressed(Key::ArrowDown)),
        ];
        if offset != [0, 0] {
            let distance = self.snap * if shift { 10. } else { 1. };
            let offset = self
                .active_workplane()
                .vector(DVec2::from_array(offset.map(f64::from)))
                * distance;
            let positions = self
                .selection
                .iter()
                .map(|&index| {
                    let position = DVec3::from_array(self.scene.objects[index].position) + offset;
                    (
                        index,
                        position
                            .clamp(DVec3::splat(-1e6), DVec3::splat(1e6))
                            .to_array(),
                    )
                })
                .collect();
            self.commit_positions(positions);
        }
    }

    fn toggle_align(&mut self) {
        self.picking_workplane = false;
        self.picking_ruler = false;
        self.align_reference = if self.align_reference.is_none() && self.selection.len() >= 2 {
            self.selection.first().copied()
        } else {
            None
        };
    }

    fn align_controls(&mut self, ui: &mut egui::Ui, rect: egui::Rect, mut reference: usize) {
        let controls =
            egui::Rect::from_min_size(rect.min + egui::vec2(14., 52.), egui::vec2(330., 115.));
        ui.scope_builder(egui::UiBuilder::new().max_rect(controls), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Fixed reference").color(REFERENCE));
                    egui::ComboBox::from_id_salt("align_reference")
                        .selected_text(format!(
                            "{} · {}",
                            reference + 1,
                            self.scene.objects[reference].name
                        ))
                        .show_ui(ui, |ui| {
                            for &index in &self.selection {
                                ui.selectable_value(
                                    &mut reference,
                                    index,
                                    format!("{} · {}", index + 1, self.scene.objects[index].name),
                                );
                            }
                        });
                    if ui.button("Done").on_hover_text("Esc").clicked() {
                        self.align_reference = None;
                    } else {
                        self.align_reference = Some(reference);
                    }
                });
                for (axis, name) in [(AlignAxis::X, "X"), (AlignAxis::Y, "Y")] {
                    ui.horizontal(|ui| {
                        for (point, label) in [
                            (AlignPoint::Min, "Min"),
                            (AlignPoint::Center, "Center"),
                            (AlignPoint::Max, "Max"),
                        ] {
                            if ui.button(format!("{name} {label}")).clicked() {
                                self.change(|app| {
                                    match model::align(
                                        &mut app.scene,
                                        reference,
                                        app.selection.iter().copied(),
                                        axis,
                                        point,
                                    ) {
                                        Ok(()) => app.set_status(format!(
                                            "Aligned {name} {}",
                                            label.to_lowercase()
                                        )),
                                        Err(error) => app.fail(error),
                                    }
                                });
                            }
                        }
                    });
                }
            });
        });
    }

    fn set_canvas_dimension(
        &mut self,
        index: usize,
        axis: usize,
        target: f64,
    ) -> anyhow::Result<()> {
        let mesh = self
            .meshes
            .iter()
            .find(|mesh| mesh.index == index)
            .ok_or_else(|| anyhow::anyhow!("Selected object is unavailable"))?;
        let bounds = mesh.footprint(self.active_workplane());
        let mut object = self.scene.objects[index].clone();
        object.resize_exact(bounds, axis, target)?;
        self.change(|app| {
            app.scene.objects[index] = object;
            app.set_status(format!("{} set to {target} mm", DIMENSION_NAMES[axis]));
        });
        Ok(())
    }

    fn canvas_dimensions(&mut self, ui: &mut egui::Ui, matrix: glam::Mat4, rect: egui::Rect) {
        let Some(index) = self.single() else {
            return;
        };
        let Some(mesh) = self.meshes.iter().find(|mesh| mesh.index == index) else {
            return;
        };
        let bounds = mesh.footprint(self.active_workplane());
        let dimensions = bounds.dimensions();
        let points = [
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 1., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
            [1., 0., 1.],
            [1., 1., 1.],
            [0., 1., 1.],
        ]
        .map(|corner| {
            let world = bounds.min + bounds.basis * (dimensions * DVec3::from_array(corner));
            viewport::project(matrix, rect, world.as_vec3())
        });
        let painter = ui.painter().with_clip_rect(rect);
        for (axis, position) in dimension_label_positions(&painter, rect, points)
            .into_iter()
            .enumerate()
        {
            let dimension = dimensions[axis];
            let rounded = (dimension * 1000.).round() / 1000.;
            if ui
                .put(
                    egui::Rect::from_center_size(position, egui::vec2(98., 22.)),
                    egui::Button::new(format!("{} {dimension:.3} mm", ["W", "D", "H"][axis])),
                )
                .on_hover_text(format!(
                    "Set exact {} on the active workplane",
                    DIMENSION_NAMES[axis].to_lowercase()
                ))
                .clicked()
            {
                self.dimension_edit = Some(DimensionEdit {
                    index,
                    axis,
                    anchor: position,
                    value: if (rounded - dimension).abs() <= 1e-10 {
                        rounded
                    } else {
                        dimension
                    }
                    .to_string(),
                    focus: true,
                    error: None,
                });
            }
        }
    }

    fn show_dimension_edit(&mut self, ctx: &egui::Context) {
        let Some(mut edit) = self.dimension_edit.take() else {
            return;
        };
        if self.single() != Some(edit.index) {
            return;
        }
        let cancel_key =
            ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape));
        if cancel_key {
            return;
        }

        let mut apply = false;
        let mut cancel = false;
        egui::Window::new(format!("Set {}", DIMENSION_NAMES[edit.axis].to_lowercase()))
            .id(egui::Id::new("exact_canvas_dimension"))
            .fixed_pos(edit.anchor + egui::vec2(12., -77.))
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let field =
                        ui.add(egui::TextEdit::singleline(&mut edit.value).desired_width(95.));
                    if edit.focus {
                        field.request_focus();
                        if let Some(mut state) = egui::TextEdit::load_state(ctx, field.id) {
                            use egui::text::{CCursor, CCursorRange};
                            state.cursor.set_char_range(Some(CCursorRange::two(
                                CCursor::new(0),
                                CCursor::new(edit.value.chars().count()),
                            )));
                            state.store(ctx, field.id);
                        }
                        edit.focus = false;
                    }
                    if field.changed() {
                        edit.error = None;
                    }
                    apply |= (field.has_focus() || field.lost_focus())
                        && ui.input(|input| input.key_pressed(Key::Enter));
                    ui.label("mm");
                });
                if let Some(error) = &edit.error {
                    ui.colored_label(Color32::LIGHT_RED, error);
                }
                ui.horizontal(|ui| {
                    apply |= ui.button("Apply").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if apply {
            let result = edit
                .value
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .map_err(|_| anyhow::anyhow!("Enter a size from 0.1 to 10,000 mm"))
                .and_then(|target| self.set_canvas_dimension(edit.index, edit.axis, target));
            match result {
                Ok(()) => return,
                Err(error) => edit.error = Some(error.to_string()),
            }
        }
        if !cancel {
            self.dimension_edit = Some(edit);
        }
    }

    fn toolbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.add_space(5.);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Workplane").size(21.).strong().color(ACCENT));
                ui.separator();
                ui.menu_button("File", |ui| {
                    if ui.button("New").clicked() {
                        ui.close();
                        if self.confirm_discard() {
                            self.reset(Scene::default(), None);
                            self.set_status("New project");
                        }
                    }
                    if ui
                        .add(egui::Button::new("Open…").shortcut_text(command_shortcut(
                            ctx,
                            Key::O,
                            false,
                        )))
                        .clicked()
                    {
                        ui.close();
                        self.open_dialog();
                    }
                    ui.menu_button("Recent Projects", |ui| {
                        if self.recent_projects.paths().is_empty() {
                            ui.weak("No recent projects");
                        }
                        let mut chosen = None;
                        for path in self.recent_projects.paths() {
                            let name = path
                                .file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy();
                            if ui
                                .button(name)
                                .on_hover_text(path.display().to_string())
                                .clicked()
                            {
                                chosen = Some(path.clone());
                            }
                        }
                        if let Some(path) = chosen {
                            ui.close();
                            if self.confirm_discard() {
                                self.open(path);
                            }
                        }
                    });
                    if ui
                        .add_enabled(self.path.is_some(), egui::Button::new("Reload Project"))
                        .clicked()
                    {
                        ui.close();
                        if self.confirm_discard()
                            && let Some(path) = self.path.clone()
                        {
                            self.open(path);
                        }
                    }
                    if ui
                        .add(egui::Button::new("Save").shortcut_text(command_shortcut(
                            ctx,
                            Key::S,
                            false,
                        )))
                        .clicked()
                    {
                        ui.close();
                        self.save(false);
                    }
                    if ui
                        .add(
                            egui::Button::new("Save As…").shortcut_text(command_shortcut(
                                ctx,
                                Key::S,
                                true,
                            )),
                        )
                        .clicked()
                    {
                        ui.close();
                        self.save(true);
                    }
                    if ui.button("Manage Fonts…").clicked() {
                        ui.close();
                        self.font_library = FontLibrary::user();
                        self.font_error = None;
                        self.managing_fonts = true;
                    }
                    ui.separator();
                    if ui.button("Import STL…").clicked() {
                        ui.close();
                        self.import(ctx);
                    }
                    if ui.button("Import SVG…").clicked() {
                        ui.close();
                        self.import_svg();
                    }
                    if ui.button("Export STL…").clicked() {
                        ui.close();
                        self.export();
                    }
                });
                let title = self
                    .path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .and_then(|s| s.to_str())
                    .unwrap_or("Untitled");
                ui.scope(|ui| {
                    ui.set_max_width(125.);
                    ui.add(
                        egui::Label::new(format!(
                            "{title}{}",
                            if self.scene == self.saved { "" } else { " •" }
                        ))
                        .truncate(),
                    );
                });
                ui.separator();
                if ui
                    .add_enabled(!self.undo.is_empty(), egui::Button::new("Undo"))
                    .clicked()
                {
                    self.undo(false);
                }
                if ui
                    .add_enabled(!self.redo.is_empty(), egui::Button::new("Redo"))
                    .clicked()
                {
                    self.undo(true);
                }
                if ui
                    .add_enabled(self.selection.len() >= 2, egui::Button::new("Group"))
                    .on_hover_text(command_shortcut(ctx, Key::G, false))
                    .clicked()
                {
                    self.group();
                }
                if ui
                    .add_enabled(
                        self.selection.len() >= 2,
                        egui::Button::new("Align").selected(self.align_reference.is_some()),
                    )
                    .on_hover_text("L")
                    .clicked()
                {
                    self.toggle_align();
                }
                let grouped = self
                    .single()
                    .is_some_and(|i| matches!(self.scene.objects[i].shape, Shape::Group(_)));
                if ui
                    .add_enabled(grouped, egui::Button::new("Ungroup"))
                    .on_hover_text(command_shortcut(ctx, Key::G, true))
                    .clicked()
                {
                    self.ungroup();
                }
                if ui.button("Fit").on_hover_text("F").clicked() {
                    self.fit = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if transfer_button(ui, "Export STL", "STL", true).clicked() {
                        self.export();
                    }
                    if transfer_button(ui, "Import STL", "STL", false).clicked() {
                        self.import(ctx);
                    }
                    if transfer_button(ui, "Import SVG", "SVG", false).clicked() {
                        self.import_svg();
                    }
                });
            });
            ui.add_space(5.);
        });
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("editor")
            .exact_width(232.)
            .resizable(false)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (title, first, last, columns) in
                        [("Shapes", 0, 9, 4), ("Editable dice", 9, PALETTE.len(), 3)]
                    {
                        ui.heading(title);
                        for (row, entries) in PALETTE[first..last].chunks(columns).enumerate() {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().button_padding = egui::vec2(4., 4.);
                                for (column, &(primitive, _)) in entries.iter().enumerate() {
                                    let texture =
                                        self.thumbnails[first + row * columns + column].id();
                                    let image = egui::Image::new((texture, egui::vec2(36., 36.)));
                                    let response = if first == 0 {
                                        ui.add_sized(
                                            [47., 46.],
                                            egui::Button::image(image)
                                                .sense(egui::Sense::click_and_drag()),
                                        )
                                    } else {
                                        let (rect, response) = ui.allocate_exact_size(
                                            egui::vec2(67., 42.),
                                            egui::Sense::click_and_drag(),
                                        );
                                        let visuals = ui.style().interact(&response);
                                        ui.painter().rect_filled(
                                            rect,
                                            visuals.corner_radius,
                                            visuals.weak_bg_fill,
                                        );
                                        image.paint_at(
                                            ui,
                                            egui::Rect::from_center_size(
                                                rect.center_top() + egui::vec2(0., 15.),
                                                egui::vec2(29., 29.),
                                            ),
                                        );
                                        ui.painter().text(
                                            rect.center_bottom() - egui::vec2(0., 2.),
                                            egui::Align2::CENTER_BOTTOM,
                                            primitive.name(),
                                            egui::FontId::proportional(10.),
                                            visuals.text_color(),
                                        );
                                        response
                                    };
                                    response.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::WidgetType::Button,
                                            true,
                                            primitive.name(),
                                        )
                                    });
                                    response.dnd_set_drag_payload(primitive);
                                    if response.clicked() {
                                        self.add_primitive(primitive);
                                    }
                                    response.on_hover_text(format!(
                                        "{} · Click to add or drag to the workplane",
                                        primitive.name()
                                    ));
                                }
                            });
                        }
                    }
                    ui.separator();
                    ui.heading("Objects");
                    for i in 0..self.scene.objects.len() {
                        let object = &self.scene.objects[i];
                        let label = if object.hole {
                            format!("{} · Hole", object.name)
                        } else {
                            object.name.clone()
                        };
                        if ui
                            .selectable_label(self.selection.contains(&i), label)
                            .clicked()
                        {
                            self.select(Some(i), ctx.input(|input| input.modifiers.shift));
                        }
                    }
                    if self.scene.objects.is_empty() {
                        ui.weak("Add a shape to start.");
                    }
                    if self.selection.is_empty() {
                        return;
                    }
                    ui.separator();
                    ui.heading("Selection");
                    ui.horizontal(|ui| {
                        let all_solid = self.selection.iter().all(|&i| !self.scene.objects[i].hole);
                        let all_holes = self.selection.iter().all(|&i| self.scene.objects[i].hole);
                        if ui
                            .selectable_label(all_solid, "Solid")
                            .on_hover_text("S")
                            .clicked()
                        {
                            self.toggle_holes(false);
                        }
                        if ui
                            .selectable_label(all_holes, "Hole")
                            .on_hover_text("H")
                            .clicked()
                        {
                            self.toggle_holes(true);
                        }
                    });
                    if self
                        .selection
                        .iter()
                        .all(|&index| matches!(self.scene.objects[index].shape, Shape::Die(_)))
                    {
                        ui.horizontal(|ui| {
                            if ui
                                .button(if self.selection.len() == 1 {
                                    "Edit die…"
                                } else {
                                    "Edit dice…"
                                })
                                .clicked()
                            {
                                self.edit_dice(0);
                            }
                            if self.selection.len() == 1
                                && ui
                                    .selectable_label(self.picking_die_face, "Pick face")
                                    .clicked()
                            {
                                self.toggle_die_face_picker();
                            }
                        });
                    }
                    if let Some(i) = self.single() {
                        if let Shape::Text(text) = &self.scene.objects[i].shape {
                            ui.label(egui::RichText::new(&text.content).strong());
                            if ui.button("Edit text…").clicked() {
                                self.edit_text(TextTarget::Edit(i));
                            }
                        }
                        self.properties(ui, i);
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .button("Drop")
                            .on_hover_text("Drop to workplane · D")
                            .clicked()
                        {
                            self.drop_to_plane();
                        }
                        if ui
                            .button("Duplicate")
                            .on_hover_text(command_shortcut(ctx, Key::D, false))
                            .clicked()
                        {
                            self.duplicate();
                        }
                        if ui.button("Delete").clicked() {
                            self.delete();
                        }
                    });
                });
            });
    }

    fn properties(&mut self, ui: &mut egui::Ui, i: usize) {
        let before = self.scene.clone();
        let plane = self.active_workplane();
        let (labels, axes, zeros) = if let Some(offset) = self.ruler_offset(i) {
            let labels = if plane.normal() == DVec3::Z {
                ["X offset", "Y offset", "Z offset"]
            } else {
                ["U offset", "V offset", "Normal offset"]
            };
            let position = DVec3::from_array(self.scene.objects[i].position);
            (
                labels,
                plane.basis,
                plane.basis.transpose() * position - offset,
            )
        } else {
            (["X", "Y", "Lift Z"], DMat3::IDENTITY, DVec3::ZERO)
        };
        let object = &mut self.scene.objects[i];
        let mut changed = false;
        let mut active = false;
        let mut edit = |response: egui::Response| {
            changed |= response.changed();
            active |= response.dragged() || response.has_focus();
        };
        egui::Grid::new("properties")
            .num_columns(2)
            .spacing([12., 6.])
            .show(ui, |ui| {
                if let Some(size) = object.dimensions_mut() {
                    for (axis, value) in ["Width", "Depth", "Height"].into_iter().zip(size) {
                        ui.label(axis);
                        edit(
                            ui.add(
                                egui::DragValue::new(value)
                                    .speed(0.25)
                                    .range(0.1..=10000.)
                                    .suffix(" mm"),
                            ),
                        );
                        ui.end_row();
                    }
                }
                if let Shape::Cylinder { sides, .. } = &mut object.shape {
                    ui.label("Sides");
                    edit(ui.add(egui::DragValue::new(sides).range(8..=128)));
                    ui.end_row();
                }
                for (index, label) in labels.into_iter().enumerate() {
                    ui.label(label);
                    let axis = axes.col(index);
                    let zero = zeros[index];
                    let response = ui.add(
                        egui::DragValue::from_get_set(|offset| {
                            let position = DVec3::from_array(object.position);
                            let previous = position.dot(axis) - zero;
                            if let Some(offset) = offset {
                                let next = position + axis * (offset - previous);
                                if next.is_finite() && next.abs().max_element() <= 1e6 {
                                    object.position = next.to_array();
                                }
                            }
                            DVec3::from_array(object.position).dot(axis) - zero
                        })
                        .speed(0.25)
                        .suffix(" mm"),
                    );
                    edit(response);
                    ui.end_row();
                }
                for (axis, value) in ["Rotate X", "Rotate Y", "Rotate Z"]
                    .into_iter()
                    .zip(&mut object.rotation)
                {
                    ui.label(axis);
                    edit(
                        ui.add(
                            egui::DragValue::new(value)
                                .speed(0.5)
                                .range(-3600.0..=3600.0)
                                .suffix("°"),
                        ),
                    );
                    ui.end_row();
                }
                if self.workplane.is_some() {
                    ui.label("Workplane angle");
                    edit(
                        ui.add(
                            egui::DragValue::from_get_set(|angle| {
                                let current = object.workplane_angle(plane.basis);
                                if let Some(angle) = angle.filter(|angle| angle.is_finite()) {
                                    object.turn(plane.normal(), angle - current);
                                }
                                object.workplane_angle(plane.basis)
                            })
                            .speed(1.)
                            .range(-180. ..=180.)
                            .suffix("°"),
                        )
                        .on_hover_text("Rotate within the workplane"),
                    );
                    ui.end_row();
                }
            });
        if self.workplane.is_some() && ui.button("Align axes to workplane").clicked() {
            object.align_to_plane(plane.basis);
            changed = true;
        }
        if changed {
            self.field_edit.get_or_insert(before);
            self.refresh_pose(i);
        }
        if !active && let Some(original) = self.field_edit.take() {
            self.checkpoint(original);
        }
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        let (rect, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        if self.fit {
            self.camera.fit(&self.meshes, rect);
            self.fit = false;
        }
        let ctx = ui.ctx();
        let (delta, hover, extend, space) = ctx.input(|i| {
            (
                i.pointer.delta(),
                i.pointer.interact_pos(),
                i.modifiers.shift,
                i.key_down(Key::Space),
            )
        });
        let grab = self.pan_mode || (space && !editing_text(ctx));
        if let Some(button) = self.pan_drag
            && !ctx.input(|i| i.pointer.button_down(button))
        {
            self.pan_drag = None;
        }
        if response.drag_started_by(PointerButton::Middle) {
            self.pan_drag = Some(PointerButton::Middle);
        } else if extend && response.drag_started_by(PointerButton::Secondary) {
            self.pan_drag = Some(PointerButton::Secondary);
        } else if grab && response.drag_started_by(PointerButton::Primary) {
            self.pan_drag = Some(PointerButton::Primary);
        }
        if let Some(button) = self.pan_drag {
            if response.dragged_by(button) {
                self.camera.pan(delta, rect.height());
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
        } else if response.dragged_by(PointerButton::Secondary) {
            self.camera.orbit(delta);
        }
        if response.hovered() {
            if grab && self.pan_drag.is_none() {
                ctx.set_cursor_icon(egui::CursorIcon::Grab);
            }
            if self.pan_mode {
                let scroll = ctx.input(|i| i.raw_scroll_delta);
                self.camera.pan(scroll, rect.height());
            } else {
                let zoom = ctx.input(|i| i.smooth_scroll_delta.y);
                self.camera.distance =
                    (self.camera.distance * (-zoom * 0.0025).exp()).clamp(5., 1e6);
            }
        }
        if (self.picking_workplane || self.picking_ruler || self.picking_die_face)
            && !grab
            && response.hovered()
        {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        let matrix = self.camera.matrix(rect);
        let hit = |p| viewport::ray(matrix, rect, p);
        let handles = self.handles(matrix, rect);
        let handle_at = |pointer: egui::Pos2| {
            let (index, handles) = handles.as_ref()?;
            handles
                .iter()
                .filter_map(|&(control, pos)| {
                    let distance = pointer.distance(pos);
                    (distance <= control.radius()).then_some((control, distance))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(control, _)| (*index, control))
        };
        let hovered_handle = hover.and_then(handle_at).map(|(_, control)| control);
        if response.hovered()
            && !grab
            && let Some(control) = hovered_handle
        {
            ctx.set_cursor_icon(match control {
                Handle::Height | Handle::Lift => egui::CursorIcon::ResizeVertical,
                Handle::Corner(_) | Handle::Edge { .. } | Handle::Turn => egui::CursorIcon::Grab,
            });
        }
        if !grab
            && response.clicked_by(PointerButton::Primary)
            && let Some(pointer) = hover
        {
            let ray = hit(pointer);
            if self.picking_workplane {
                self.pick_workplane(ray);
            } else if self.picking_ruler {
                self.pick_ruler(matrix, rect, pointer);
            } else if self.picking_die_face {
                self.pick_die_face(ray);
            } else if hovered_handle.is_none() || response.double_clicked() {
                let surface = viewport::pick_surface(&self.meshes, ray);
                let picked = surface.as_ref().map(|hit| hit.index);
                if !extend
                    && self.align_reference.is_none()
                    && response.double_clicked()
                    && let Some(face) = surface.as_ref().and_then(|hit| self.die_face_at(hit))
                {
                    self.select(picked, false);
                    self.edit_dice(face);
                } else if hovered_handle.is_none() {
                    if self.align_reference.is_some() && !extend {
                        if let Some(index) = picked.filter(|index| self.selection.contains(index)) {
                            self.align_reference = Some(index);
                        }
                    } else {
                        self.select(picked, extend);
                    }
                }
            }
        }
        if self.align_reference.is_none()
            && !self.picking_workplane
            && !self.picking_ruler
            && !self.picking_die_face
            && self.pan_drag.is_none()
            && response.drag_started_by(PointerButton::Primary)
            && let Some(pointer) = ctx.input(|i| i.pointer.press_origin())
        {
            if let Some((index, control)) = handle_at(pointer) {
                let mesh = self
                    .meshes
                    .iter()
                    .find(|mesh| mesh.index == index)
                    .expect("handle mesh");
                self.drag = Some(Drag {
                    start: pointer,
                    scene: self.scene.clone(),
                    gesture: Gesture::Handle {
                        index,
                        control,
                        bounds_min: mesh.bounds_min(),
                        dimensions: mesh.dimensions,
                        footprint: (control.footprint_directions().is_some()
                            || control == Handle::Turn)
                            .then(|| mesh.footprint(self.active_workplane())),
                    },
                });
            } else if let Some(index) = viewport::pick(&self.meshes, hit(pointer)) {
                if !self.selection.contains(&index) {
                    self.select(Some(index), extend);
                }
                if self.selection.contains(&index) {
                    self.drag = Some(Drag {
                        start: pointer,
                        scene: self.scene.clone(),
                        gesture: Gesture::Move {
                            plane: Workplane {
                                origin: DVec3::from_array(self.scene.objects[index].position),
                                ..self.active_workplane()
                            },
                        },
                    });
                }
            }
        }
        let transform_released = response.drag_stopped_by(PointerButton::Primary)
            && matches!(
                self.drag.as_ref().map(|drag| &drag.gesture),
                Some(Gesture::Move { .. })
                    | Some(Gesture::Handle {
                        control: Handle::Lift
                            | Handle::Height
                            | Handle::Turn
                            | Handle::Corner(_)
                            | Handle::Edge { .. },
                        ..
                    })
            );
        if (response.dragged_by(PointerButton::Primary) || transform_released)
            && let Some(pointer) = hover
        {
            self.update_drag(pointer, matrix, rect, extend);
        }
        if response.drag_stopped_by(PointerButton::Primary)
            && let Some(drag) = self.drag.take()
        {
            self.checkpoint(drag.scene);
        }
        let plane = self.active_workplane();
        if let Some(primitive) = response.dnd_release_payload::<Primitive>()
            && let Some(point) = hover.and_then(|pointer| plane.intersect(hit(pointer)))
        {
            self.place_primitive(*primitive, (point / self.snap).round() * self.snap);
        }

        ui.painter().rect_filled(rect, 0., BACKGROUND);
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            viewport::Viewport {
                matrix,
                workplane: self.workplane,
                geometry: Arc::clone(&self.geometry),
                transforms: Arc::clone(&self.transforms),
            },
        ));
        self.selection_guides(ui, matrix, rect);
        self.canvas_dimensions(ui, matrix, rect);
        self.draw_ruler(ui, matrix, rect);
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                rect.min + egui::vec2(14., 14.),
                egui::vec2(420., 32.),
            )),
            |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(self.pan_mode, "Pan")
                        .on_hover_text("Drag or two-finger scroll to pan · Space-drag · Shift-right-drag · Middle-drag")
                        .clicked()
                    {
                        self.pan_mode = !self.pan_mode;
                        if self.pan_mode {
                            self.picking_workplane = false;
                            self.picking_ruler = false;
                        }
                    }
                    if ui
                        .selectable_label(self.picking_workplane, "Workplane")
                        .on_hover_text("Pick a face · W")
                        .clicked()
                    {
                        self.toggle_workplane_picker();
                    }
                    if self.workplane.is_some()
                        && ui
                            .button("Ground")
                            .on_hover_text("Reset workplane")
                            .clicked()
                    {
                        self.set_workplane(None);
                    }
                    if ui.selectable_label(self.picking_ruler, "Ruler")
                        .on_hover_text("Set zero and measure offsets to the selected object's bounds · R")
                        .clicked()
                    {
                        self.toggle_ruler_picker();
                    }
                    if self.ruler.is_some() && ui.button("Clear ruler").clicked() {
                        self.ruler = None;
                        self.picking_ruler = false;
                        self.set_status("Ruler cleared");
                    }
                    let front_yaw = -std::f32::consts::FRAC_PI_2;
                    for (label, yaw, pitch) in [
                        ("Iso", -0.91, 0.62),
                        ("Top", front_yaw, 1.565),
                        ("Front", front_yaw, 0.04),
                        ("Bottom", front_yaw, -1.565),
                    ] {
                        if ui.button(label).clicked() {
                            self.set_preset_view(yaw, pitch);
                            ui.ctx().request_repaint();
                        }
                    }
                });
            },
        );
        if let Some(reference) = self.align_reference {
            self.align_controls(ui, rect, reference);
        }
    }

    fn set_preset_view(&mut self, yaw: f32, pitch: f32) {
        self.camera.yaw = yaw;
        self.camera.pitch = pitch;
        let bounds = self
            .meshes
            .iter()
            .filter(|mesh| self.selection.contains(&mesh.index))
            .map(|mesh| (mesh.min(), mesh.max()))
            .reduce(|(lo, hi), (min, max)| (lo.min(min), hi.max(max)));
        if let Some((min, max)) = bounds {
            self.camera.target = min.midpoint(max);
        }
    }

    fn draw_ruler(&self, ui: &egui::Ui, matrix: glam::Mat4, rect: egui::Rect) {
        let Some(datum) = self.ruler else { return };
        let plane = self.active_workplane();
        let origin = plane.point(datum);
        let project = |point: DVec3| viewport::project(matrix, rect, point.as_vec3());
        let painter = ui.painter().with_clip_rect(rect);
        if let Some(offset) = self.single().and_then(|index| self.ruler_offset(index)) {
            let points = [
                DVec3::ZERO,
                DVec3::new(offset.x, 0., 0.),
                offset.with_z(0.),
                offset,
            ]
            .map(|point| project(origin + plane.basis * point));
            let labels = if plane.normal() == DVec3::Z {
                ["X", "Y", "Z"]
            } else {
                ["U", "V", "N"]
            };
            for (axis, label) in labels.into_iter().enumerate() {
                if offset[axis].abs() < 0.0005 {
                    continue;
                }
                if let Some((a, b)) = points[axis].zip(points[axis + 1]) {
                    let stroke = egui::Stroke::new(1.5_f32, REFERENCE);
                    painter.line_segment([a, b], stroke);
                    painter.circle_filled(b, 2.5, REFERENCE);
                    if a.distance(b) >= 24. {
                        let label = format!("{label} {:+.2} mm", offset[axis]);
                        measurement_label(&painter, a.lerp(b, 0.5) - egui::vec2(0., 12.), &label);
                    }
                }
            }
        }
        if let Some(point) = project(origin) {
            painter.circle_filled(point, 4., REFERENCE);
            painter.circle_stroke(point, 10., egui::Stroke::new(1.5_f32, REFERENCE));
            painter.text(
                point + egui::vec2(12., -8.),
                egui::Align2::LEFT_BOTTOM,
                "0, 0",
                egui::FontId::proportional(13.),
                REFERENCE,
            );
        }
    }

    fn handles(
        &self,
        matrix: glam::Mat4,
        rect: egui::Rect,
    ) -> Option<(usize, Vec<(Handle, egui::Pos2)>)> {
        if self.pan_mode
            || self.picking_workplane
            || self.picking_ruler
            || self.picking_die_face
            || self
                .dice_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.preview)
        {
            return None;
        }
        let index = self.single()?;
        let mesh = self.meshes.iter().find(|m| m.index == index)?;
        let center = (mesh.min() + mesh.max()) * 0.5;
        let top = Vec3::new(center.x, center.y, mesh.max().z);
        let mut handles = Vec::new();
        if let Some(top) = viewport::project(matrix, rect, top) {
            handles.push((Handle::Lift, top - egui::vec2(0., 31.)));
            if mesh.dimensions.z > 0. {
                handles.push((Handle::Height, top + egui::vec2(32., 0.)));
            }
        }
        let footprint = mesh.footprint(self.active_workplane());
        let corner = footprint.point(DVec2::Y);
        let margin = (footprint.span.max_element() * 0.24).clamp(1.5, 6.);
        let turn = corner + footprint.basis * DVec3::new(-margin, margin, 0.);
        if let Some(position) = viewport::project(matrix, rect, turn.as_vec3()) {
            handles.push((Handle::Turn, position));
        }
        if footprint.span.min_element() > 0. {
            let corners = FOOTPRINT_CORNERS.map(Handle::Corner);
            let edges = [0, 1]
                .into_iter()
                .flat_map(|axis| [false, true].map(|high| Handle::Edge { axis, high }));
            handles.extend(corners.into_iter().chain(edges).filter_map(|control| {
                let direction = control.footprint_directions().expect("footprint handle");
                let point = footprint.point((DVec2::ONE + direction) * 0.5);
                viewport::project(matrix, rect, point.as_vec3()).map(|pos| (control, pos))
            }));
        }
        Some((index, handles))
    }

    fn update_drag(
        &mut self,
        pointer: egui::Pos2,
        matrix: glam::Mat4,
        rect: egui::Rect,
        shift: bool,
    ) {
        let Some(drag) = &self.drag else {
            return;
        };
        let ray = |p| viewport::ray(matrix, rect, p);
        let snap = |value: f64| (value / self.snap).round() * self.snap;
        match drag.gesture {
            Gesture::Move { plane } => {
                let (Some(start), Some(end)) = (
                    plane.intersect(ray(drag.start)),
                    plane.intersect(ray(pointer)),
                ) else {
                    return;
                };
                let delta = plane.vector(((end - start) / self.snap).round() * self.snap);
                let positions: Vec<_> = self
                    .selection
                    .iter()
                    .map(|&index| {
                        let start = DVec3::from_array(drag.scene.objects[index].position);
                        let next = (start + delta)
                            .clamp(DVec3::splat(-1e6), DVec3::splat(1e6))
                            .to_array();
                        (index, next)
                    })
                    .collect();
                self.move_objects(positions);
            }
            Gesture::Handle {
                index,
                control,
                bounds_min,
                dimensions,
                footprint,
            } => {
                let mut next = drag.scene.objects[index].clone();
                match control {
                    Handle::Corner(_) | Handle::Edge { .. } => {
                        let footprint = footprint.expect("footprint drag");
                        let plane = Workplane {
                            origin: footprint.min,
                            basis: footprint.basis,
                        };
                        let (Some(start), Some(end)) = (
                            plane.intersect(ray(drag.start)),
                            plane.intersect(ray(pointer)),
                        ) else {
                            return;
                        };
                        let directions = control
                            .footprint_directions()
                            .expect("footprint directions");
                        let centered = shift && matches!(control, Handle::Corner(_));
                        if let Err(error) = next.resize_footprint(
                            footprint,
                            directions,
                            end - start,
                            self.snap,
                            centered,
                        ) {
                            self.fail(error);
                            return;
                        }
                    }
                    Handle::Lift => {
                        let delta = snap(f64::from(
                            (drag.start.y - pointer.y) * self.camera.units_per_point(rect.height()),
                        ));
                        let position = DVec3::from_array(next.position)
                            + self.active_workplane().normal() * delta;
                        self.move_objects([(
                            index,
                            position
                                .clamp(DVec3::splat(-1e6), DVec3::splat(1e6))
                                .to_array(),
                        )]);
                        return;
                    }
                    Handle::Height => {
                        let delta = snap(f64::from(
                            (drag.start.y - pointer.y) * self.camera.units_per_point(rect.height()),
                        ));
                        let height = dimensions.z;
                        let target =
                            (height + delta).clamp(0.1_f64.min(height), 10_000_f64.max(height));
                        if let Err(error) = next.resize_height(bounds_min.z, height, target) {
                            self.fail(error);
                            return;
                        }
                        if matches!(next.shape, Shape::Die(_))
                            && next != self.scene.objects[index]
                            && let Ok(mesh) =
                                self.meshes.binary_search_by_key(&index, |mesh| mesh.index)
                        {
                            self.meshes[mesh]
                                .set_height_pose(DVec3::from_array(next.position), target);
                            self.scene.objects[index] = next;
                            self.update_transforms();
                            return;
                        }
                    }
                    Handle::Turn => {
                        let basis = footprint.expect("turn drag").basis;
                        let plane = Workplane {
                            origin: DVec3::from_array(next.position),
                            basis,
                        };
                        let (Some(a), Some(b)) = (
                            plane.intersect(ray(drag.start)),
                            plane.intersect(ray(pointer)),
                        ) else {
                            return;
                        };
                        if a.length_squared() < 1e-12 || b.length_squared() < 1e-12 {
                            return;
                        }
                        let delta = a.perp_dot(b).atan2(a.dot(b)).to_degrees();
                        let step = if shift { 15. } else { 1. };
                        next.turn(plane.normal(), (delta / step).round() * step);
                    }
                }
                if next != self.scene.objects[index] {
                    self.scene.objects[index] = next;
                    self.refresh_pose(index);
                }
            }
        }
    }

    fn selection_guides(&self, ui: &egui::Ui, matrix: glam::Mat4, rect: egui::Rect) {
        let painter = ui.painter().with_clip_rect(rect);
        for mesh in self
            .meshes
            .iter()
            .filter(|m| self.selection.contains(&m.index))
        {
            let footprint = mesh.footprint(self.active_workplane());
            let points: [_; 8] = std::array::from_fn(|index| {
                let fraction = DVec2::from_array(
                    FOOTPRINT_CORNERS[index % 4].map(|high| if high { 1. } else { 0. }),
                );
                let point = footprint.point(fraction)
                    + footprint.basis.z_axis * if index >= 4 { footprint.height } else { 0. };
                viewport::project(matrix, rect, point.as_vec3())
            });
            for (a, b) in [
                (0, 1),
                (1, 2),
                (2, 3),
                (3, 0),
                (4, 5),
                (5, 6),
                (6, 7),
                (7, 4),
                (0, 4),
                (1, 5),
                (2, 6),
                (3, 7),
            ] {
                if let (Some(a), Some(b)) = (points[a], points[b]) {
                    painter.line_segment(
                        [a, b],
                        if self.align_reference == Some(mesh.index) {
                            egui::Stroke::new(2_f32, REFERENCE)
                        } else {
                            egui::Stroke::new(1_f32, ACCENT.gamma_multiply(0.55))
                        },
                    );
                }
            }
        }
        if let Some((index, handles)) = self.handles(matrix, rect) {
            let Some(mesh) = self.meshes.iter().find(|mesh| mesh.index == index) else {
                return;
            };
            let hovering = ui.input(|input| input.pointer.hover_pos());
            for (control, p) in handles {
                match control {
                    Handle::Corner(high) => {
                        let active = matches!(self.drag.as_ref().map(|drag| &drag.gesture),
                            Some(Gesture::Handle { control: Handle::Corner(current), .. }) if *current == high);
                        let hovered =
                            hovering.is_some_and(|pointer| pointer.distance(p) <= control.radius());
                        let color = if active || hovered {
                            ACCENT
                        } else {
                            Color32::WHITE
                        };
                        let square = egui::Rect::from_center_size(p, egui::vec2(10., 10.));
                        painter.rect(
                            square,
                            2.,
                            color,
                            egui::Stroke::new(1.5_f32, BACKGROUND),
                            egui::StrokeKind::Inside,
                        );
                    }
                    Handle::Edge { .. } => {
                        let active = matches!(self.drag.as_ref().map(|drag| &drag.gesture),
                            Some(Gesture::Handle { control: current, .. }) if *current == control);
                        let hovered =
                            hovering.is_some_and(|pointer| pointer.distance(p) <= control.radius());
                        let color = if active || hovered { ACCENT } else { RULER };
                        let extent = 6.;
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                p + egui::vec2(0., -extent),
                                p + egui::vec2(extent, 0.),
                                p + egui::vec2(0., extent),
                                p + egui::vec2(-extent, 0.),
                            ],
                            color,
                            egui::Stroke::new(1.5_f32, BACKGROUND),
                        ));
                    }
                    Handle::Height => {
                        let active = matches!(
                            self.drag.as_ref().map(|drag| &drag.gesture),
                            Some(Gesture::Handle {
                                control: Handle::Height,
                                ..
                            })
                        );
                        let hovered =
                            hovering.is_some_and(|pointer| pointer.distance(p) <= control.radius());
                        let color = if active || hovered {
                            Color32::WHITE
                        } else {
                            REFERENCE
                        };
                        let bounds = egui::Rect::from_center_size(p, egui::vec2(24., 24.));
                        painter.rect(
                            bounds,
                            4.,
                            BACKGROUND,
                            egui::Stroke::new(1.5_f32, color),
                            egui::StrokeKind::Inside,
                        );
                        painter.text(
                            p,
                            egui::Align2::CENTER_CENTER,
                            "↕",
                            egui::FontId::proportional(17.),
                            color,
                        );
                        if active || hovered {
                            measurement_label(
                                &painter,
                                p + egui::vec2(70., 0.),
                                &format!("Height {:.2} mm", mesh.dimensions.z),
                            );
                        }
                    }
                    Handle::Lift => {
                        let active = matches!(
                            self.drag.as_ref().map(|drag| &drag.gesture),
                            Some(Gesture::Handle {
                                control: Handle::Lift,
                                ..
                            })
                        );
                        let hovered =
                            hovering.is_some_and(|pointer| pointer.distance(p) <= control.radius());
                        let icon = if active || hovered {
                            Color32::WHITE
                        } else {
                            ACCENT
                        };
                        painter.line_segment(
                            [p + egui::vec2(0., 12.), p + egui::vec2(0., 24.)],
                            egui::Stroke::new(1.5_f32, icon),
                        );
                        painter.circle(p, 12., BACKGROUND, egui::Stroke::new(1.5_f32, icon));
                        painter.arrow(
                            p + egui::vec2(0., 5.),
                            egui::vec2(0., -11.),
                            egui::Stroke::new(1.5_f32, icon),
                        );
                        if active || hovered {
                            measurement_label(
                                &painter,
                                p + egui::vec2(61., 0.),
                                &format!("Lift {:.2} mm", mesh.clearance(self.active_workplane())),
                            );
                        }
                    }
                    Handle::Turn => {
                        painter.circle_stroke(p, 5., egui::Stroke::new(1.5_f32, ACCENT));
                        if hovering.is_some_and(|pointer| pointer.distance(p) <= control.radius()) {
                            measurement_label(
                                &painter,
                                p + egui::vec2(0., -19.),
                                "Rotate on workplane",
                            );
                        }
                    }
                }
            }
        }
    }
}

fn measurement_label(painter: &egui::Painter, position: egui::Pos2, label: &str) {
    let galley = painter.layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(12.),
        Color32::WHITE,
    );
    let bounds = egui::Rect::from_center_size(position, galley.size());
    painter.rect_filled(bounds.expand2(egui::vec2(5., 3.)), 3., BACKGROUND);
    painter.galley(bounds.min, galley, Color32::WHITE);
}

fn transfer_button(ui: &mut egui::Ui, name: &str, format: &str, export: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(34., 30.), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    if ui.is_rect_visible(rect) {
        let visual = ui.style().interact(&response);
        let painter = ui.painter();
        painter.rect(
            rect,
            visual.corner_radius,
            visual.weak_bg_fill,
            visual.bg_stroke,
            egui::StrokeKind::Inside,
        );
        let stroke = egui::Stroke::new(1.25_f32, visual.fg_stroke.color);
        let center = rect.center();
        let point = |x, y| center + egui::vec2(x, y);
        let direction = if export { -1. } else { 1. };
        let tip = point(0., -5. + 4. * direction);
        painter.line_segment([point(0., -5. - 4. * direction), tip], stroke);
        painter.line_segment([tip + egui::vec2(-3.2, -3.2 * direction), tip], stroke);
        painter.line_segment([tip + egui::vec2(3.2, -3.2 * direction), tip], stroke);
        painter.add(egui::Shape::line(
            vec![
                point(-7., -0.5),
                point(-7., 2.5),
                point(7., 2.5),
                point(7., -0.5),
            ],
            stroke,
        ));
        painter.text(
            point(0., 8.),
            egui::Align2::CENTER_CENTER,
            format,
            egui::FontId::proportional(8.5),
            stroke.color,
        );
    }
    response.on_hover_text(name)
}

fn lettering_family(font: &TextFont) -> egui::FontFamily {
    egui::FontFamily::Name(font.name().into())
}

fn lettering_preview(ctx: &egui::Context, font: &TextFont) -> egui::FontFamily {
    let TextFont::Custom(font) = font else {
        return lettering_family(font);
    };
    let name = font.preview_name();
    let family = egui::FontFamily::Name(name.as_str().into());
    if ctx.fonts(|fonts| fonts.families().contains(&family)) {
        return family;
    }
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    ctx.add_font(FontInsert::new(
        &name,
        egui::FontData::from_owned(font.bytes().to_vec()),
        vec![InsertFontFamily {
            family,
            priority: FontPriority::Highest,
        }],
    ));
    egui::FontFamily::Proportional
}

fn dimension_label_positions(
    painter: &egui::Painter,
    rect: egui::Rect,
    points: [Option<egui::Pos2>; 8],
) -> [egui::Pos2; 3] {
    let stroke = egui::Stroke::new(1_f32, RULER);
    let axes: [&[(usize, usize)]; 3] = [
        &[(0, 1), (3, 2)],
        &[(0, 3), (1, 2)],
        &[(0, 4), (1, 5), (2, 6), (3, 7)],
    ];
    let center = points[0].zip(points[6]).map(|(a, b)| a.lerp(b, 0.5));
    let mut placed: [Option<egui::Pos2>; 3] = [None; 3];
    for (axis, edges) in axes.into_iter().enumerate() {
        let Some((center, (start, end))) = center.zip(
            edges
                .iter()
                .filter_map(|&(a, b)| points[a].zip(points[b]))
                .max_by(|(a, b), (c, d)| {
                    let score = |a: egui::Pos2, b: egui::Pos2| {
                        let mid = a.lerp(b, 0.5);
                        if axis == 2 { mid.x } else { mid.y }
                    };
                    score(*a, *b).total_cmp(&score(*c, *d))
                }),
        ) else {
            continue;
        };
        let direction = end - start;
        if direction.length_sq() < 18_f32.powi(2) {
            continue;
        }
        let mut normal = direction.normalized().rot90();
        if normal.dot(start.lerp(end, 0.5) - center) < 0. {
            normal = -normal;
        }
        let a = start + normal * 19.;
        let b = end + normal * 19.;
        let position = a.lerp(b, 0.5);
        if !rect.shrink2(egui::vec2(51., 13.)).contains(position)
            || placed
                .iter()
                .flatten()
                .any(|p| (p.x - position.x).abs() < 100. && (p.y - position.y).abs() < 24.)
        {
            continue;
        }
        painter.line_segment([start, a + normal * 4.], stroke);
        painter.line_segment([end, b + normal * 4.], stroke);
        painter.line_segment([a, b], stroke);
        placed[axis] = Some(position);
    }
    let mut row = 0.;
    placed.map(|position| {
        position.unwrap_or_else(|| {
            let position = rect.left_bottom() + egui::vec2(59., -17. - row * 26.);
            row += 1.;
            position
        })
    })
}

impl eframe::App for Editor {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.dice_dialog.is_none() {
            self.finish_stl_import();
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.confirm_discard() {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.shortcuts(ctx);
        self.toolbar(ctx);
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Snap");
                egui::ComboBox::from_id_salt("snap")
                    .selected_text(format!("{} mm", self.snap))
                    .show_ui(ui, |ui| {
                        for value in [0.1, 0.25, 0.5, 1., 2., 5.] {
                            ui.selectable_value(&mut self.snap, value, format!("{value} mm"));
                        }
                    });
                ui.separator();
                ui.weak("Right-drag orbit · Space-drag pan · Scroll zoom · Shift-click select");
                ui.separator();
                let color = if self.error {
                    Color32::LIGHT_RED
                } else {
                    ACCENT
                };
                ui.add(egui::Label::new(RichText::new(&self.status).color(color)).truncate())
                    .on_hover_text(&self.status);
            });
        });
        self.sidebar(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| self.viewport(ui));
        self.show_dimension_edit(ctx);
        self.show_svg_import(ctx);
        self.show_text_edit(ctx);
        self.show_dice_dialog(ctx);
        self.manage_fonts(ctx);
        if let Some(before) = &self.field_edit
            && !ctx.wants_keyboard_input()
            && !ctx.input(|i| i.pointer.primary_down())
        {
            self.checkpoint(before.clone());
            self.field_edit = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_projects_survive_reopening_and_track_successful_opens_and_saves() -> anyhow::Result<()>
    {
        let directory = tempfile::tempdir()?;
        let list = directory.path().join("recent.json");
        let first = directory.path().join("first.workplane");
        let second = directory.path().join("second.workplane");
        model::save(&Scene::default(), &first)?;
        model::save(&Scene::default(), &second)?;
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        editor.recent_projects = RecentProjects::default();
        editor.recent_projects.load(list.clone())?;
        editor.open(first.clone());
        editor.open(second.clone());
        editor.open(first.clone());
        let saved = directory.path().join("saved.workplane");
        editor.path = Some(saved.clone());
        editor.project_revision = None;
        assert!(editor.save(false));
        editor.open(directory.path().join("missing.workplane"));
        assert!(editor.error);

        let mut reopened = RecentProjects::default();
        reopened.load(list)?;
        assert_eq!(reopened.paths(), [saved, first, second]);
        Ok(())
    }

    #[test]
    fn preset_views_center_the_selection_at_the_current_zoom() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        editor.add(Primitive::Box.object([-80., 0., 0.]));
        editor.add(Primitive::EditableDie(DieKind::D6).object([20., 15., 4.]));
        let center = editor.meshes[1].min().midpoint(editor.meshes[1].max());
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
        let zoom = editor.camera.distance;
        for (yaw, pitch) in [
            (-0.91, 0.62),
            (-1.57, 1.565),
            (-1.57, 0.04),
            (-1.57, -1.565),
        ] {
            editor.camera.target = Vec3::ZERO;
            editor.set_preset_view(yaw, pitch);
            assert_eq!(editor.camera.target, center);
            assert_eq!(editor.camera.distance, zoom);
            let projected = viewport::project(editor.camera.matrix(rect), rect, center).unwrap();
            assert!(projected.distance(rect.center()) < 1e-3);
        }
        editor.select(None, false);
        editor.set_preset_view(-0.91, 0.62);
        assert_eq!(editor.camera.target, center);
    }

    #[test]
    fn numbered_die_height_drag_reuses_geometry_and_keeps_bounds_and_picking_exact() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        let mut die = Die::new(DieKind::D20);
        die.number_faces();
        let mut object = Object::new(Shape::Die(die), [7., -4., 3.]);
        object.rotation = [11., 23., 5.];
        editor.add(object);
        let scene = editor.scene.clone();
        let geometry = Arc::clone(&editor.geometry);
        let mesh = &editor.meshes[0];
        let facets = Arc::clone(&mesh.facets);
        let (bounds_min, dimensions) = (mesh.bounds_min(), mesh.dimensions);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
        let start = rect.center();
        editor.drag = Some(Drag {
            scene: scene.clone(),
            start,
            gesture: Gesture::Handle {
                index: 0,
                control: Handle::Height,
                bounds_min,
                dimensions,
                footprint: None,
            },
        });
        for delta in [3., 6., -2., 8.] {
            let offset = delta / editor.camera.units_per_point(rect.height());
            editor.update_drag(
                start - egui::vec2(0., offset),
                editor.camera.matrix(rect),
                rect,
                false,
            );
            let mesh = &editor.meshes[0];
            assert!(Arc::ptr_eq(&facets, &mesh.facets));
            assert!(Arc::ptr_eq(&geometry, &editor.geometry));
            assert!(mesh.bounds_min().abs_diff_eq(bounds_min, 1e-8));
            assert_eq!(mesh.dimensions.z, dimensions.z + f64::from(delta));
        }
        let object = &editor.scene.objects[0];
        let rebuilt = vec![DisplayMesh::new(
            0,
            &object.solid().unwrap(),
            DVec3::from_array(object.position),
        )];
        let center = editor.meshes[0].min().midpoint(editor.meshes[0].max());
        let ray = (center + Vec3::Z * 50., Vec3::NEG_Z);
        let measured = viewport::pick_surface(&editor.meshes, ray).unwrap();
        let expected = viewport::pick_surface(&rebuilt, ray).unwrap();
        assert!(
            measured
                .plane
                .origin
                .abs_diff_eq(expected.plane.origin, 1e-8)
        );
        assert!(
            measured
                .plane
                .normal()
                .abs_diff_eq(expected.plane.normal(), 1e-8)
        );
        let plane = Workplane::from_face(DVec3::ZERO, DVec3::new(0.5, 0., 0.75_f64.sqrt()));
        assert!(
            editor.meshes[0]
                .footprint(plane)
                .dimensions()
                .abs_diff_eq(rebuilt[0].footprint(plane).dimensions(), 1e-8)
        );
        let drag = editor.drag.take().unwrap();
        editor.checkpoint(drag.scene);
        editor.undo(false);
        assert_eq!(editor.scene, scene);
    }

    #[test]
    fn viewport_double_click_opens_the_editor_only_for_editable_dice() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
        for (primitive, should_open) in [
            (Primitive::EditableDie(DieKind::D6), true),
            (Primitive::Box, false),
        ] {
            let ctx = egui::Context::default();
            let mut editor = Editor::new(&ctx, None);
            editor.add(primitive.object([0.; 3]));
            editor.select(None, false);
            let mesh = &editor.meshes[0];
            let center = mesh.min().midpoint(mesh.max());
            let pointer = viewport::project(editor.camera.matrix(rect), rect, center).unwrap();
            let mouse = |pressed| egui::Event::PointerButton {
                pos: pointer,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let frame = |editor: &mut Editor, time, events| {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(rect),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(ctx, |ui| {
                                editor.viewport(ui);
                                editor.show_dice_dialog(ctx);
                            });
                    },
                );
            };
            frame(&mut editor, 0., vec![]);
            frame(
                &mut editor,
                0.02,
                vec![egui::Event::PointerMoved(pointer), mouse(true)],
            );
            frame(&mut editor, 0.04, vec![mouse(false)]);
            assert_eq!(editor.single(), Some(0));
            assert!(editor.dice_dialog.is_none());
            frame(&mut editor, 0.08, vec![mouse(true)]);
            frame(&mut editor, 0.1, vec![mouse(false)]);
            assert_eq!(editor.dice_dialog.is_some(), should_open);
        }
    }

    #[test]
    fn selected_stl_export_writes_only_the_selection_next_to_the_project() {
        let directory = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        editor.path = Some(directory.path().join("Dice set.workplane"));
        editor.add(Object::new(Shape::Box { size: [10.; 3] }, [0.; 3]));
        let mut selected = Object::new(Shape::Box { size: [5.; 3] }, [20., 0., 0.]);
        selected.name = "Small cube".into();
        editor.add(selected);

        editor.export();

        let stl = directory.path().join("Dice set-Small cube.stl");
        let solid = model::import(&stl).unwrap().solid().unwrap();
        assert!((solid.volume() - 125.).abs() < 1e-6);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
        assert!(!editor.error);
    }

    #[test]
    fn generate_die_blank_uses_the_draft_and_is_undoable() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        let mut die = Die::new(DieKind::D6);
        die.size = 50.;
        die.number_faces();
        editor.add(Object::new(Shape::Die(die), [0.; 3]));
        let before = editor.scene.clone();
        editor.edit_dice(0);
        let draft = &mut editor.dice_dialog.as_mut().unwrap().items[0].1;
        draft.size = 16.;
        draft.depth = 1.;

        editor.generate_die_blank();
        assert_eq!(editor.scene.objects[0], before.objects[0]);
        let blank = &editor.scene.objects[1];
        assert_eq!(blank.name, "D6 Blank");
        let blank = blank.solid().unwrap();
        assert!((blank.volume() - 14_f64.powi(3)).abs() < 1e-6);
        assert!(blank.bounding_box().min.x > 25.);
        assert_eq!(editor.selection, BTreeSet::from([0]));

        editor.undo(false);
        assert_eq!(editor.scene, before);
    }

    #[test]
    fn dice_batch_edit_is_one_undo_step_and_preserves_individual_marks() {
        use crate::dice::Mark;
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        for (kind, text) in [(DieKind::D6, "A"), (DieKind::D20, "8")] {
            let mut die = Die::new(kind);
            die.faces[1].mark = Mark::Text(text.into());
            editor.add(Object::new(Shape::Die(die), [0.; 3]));
        }
        editor.select(Some(0), true);
        let before = editor.scene.clone();
        editor.edit_dice(0);
        let mut edit = editor.dice_dialog.take().unwrap();
        assert_eq!(edit.items.len(), 2);
        for (_, die) in &mut edit.items {
            die.depth = 0.7;
            die.bumpers = true;
        }
        editor.commit_dice(edit.items);
        for (object, text) in editor.scene.objects.iter().zip(["A", "8"]) {
            let Shape::Die(die) = &object.shape else {
                panic!("expected die")
            };
            assert!(die.bumpers);
            assert_eq!(die.depth, 0.7);
            assert_eq!(die.faces[1].mark, Mark::Text(text.into()));
        }
        editor.undo(false);
        assert_eq!(editor.scene, before);
    }

    #[test]
    fn die_live_preview_updates_only_display_and_restores_original_mesh() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        editor.add(Primitive::EditableDie(DieKind::D6).object([0.; 3]));
        editor.edit_dice(0);
        let before = editor.scene.clone();
        let history = editor.undo.len();
        let original = Arc::clone(&editor.meshes[0].facets);
        let edit = editor.dice_dialog.as_mut().unwrap();
        edit.items[0].1.number_faces();
        edit.preview = true;
        editor.update_dice_preview(&ctx);
        editor.dice_preview.as_mut().unwrap().changed -= Duration::from_secs(1);
        editor.update_dice_preview(&ctx);
        let deadline = Instant::now() + Duration::from_secs(5);
        while editor.dice_preview.as_ref().unwrap().job.is_some() {
            assert!(Instant::now() < deadline, "preview worker did not finish");
            std::thread::sleep(Duration::from_millis(5));
            editor.update_dice_preview(&ctx);
        }
        let edit = editor.dice_dialog.as_ref().unwrap();
        assert_eq!(edit.preview_error, None);
        assert!(editor.meshes[0].facets.len() > original.len());
        assert_eq!(editor.scene, before);
        assert_eq!(editor.undo.len(), history);
        let preview_geometry = Arc::clone(&editor.geometry);
        editor.update_dice_preview(&ctx);
        assert!(editor.dice_preview.as_ref().unwrap().job.is_none());
        assert!(Arc::ptr_eq(&preview_geometry, &editor.geometry));

        editor.restore_dice_preview();
        assert!(Arc::ptr_eq(&original, &editor.meshes[0].facets));
        assert_eq!(editor.scene, before);
        assert_eq!(editor.undo.len(), history);
    }

    #[test]
    fn dragging_a_boolean_group_reuses_meshes_and_updates_picking_and_bounds() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        let solid = Object::new(
            Shape::Box {
                size: [40., 30., 10.],
            },
            [0.; 3],
        );
        let mut cutter = Primitive::Cylinder.object([0., 0., -1.]);
        cutter.hole = true;
        editor.add(model::group(vec![solid, cutter]).unwrap());
        editor.add(Primitive::Box.object([75., 0., 0.]));
        editor.select(Some(0), false);
        let initial = editor.scene.clone();
        let geometry = Arc::clone(&editor.geometry);
        let facets = editor.meshes[0].facets.as_ptr();
        let other_facets = editor.meshes[1].facets.as_ptr();
        let ground = Workplane::default();
        let before = editor.meshes[0].footprint(ground);
        let angled = Workplane::from_face(DVec3::ZERO, DVec3::new(0.5, 0., 0.75_f64.sqrt()));
        let before_angled = editor.meshes[0].footprint(angled);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
        let matrix = editor.camera.matrix(rect);
        let start = viewport::project(matrix, rect, Vec3::ZERO).unwrap();
        editor.drag = Some(Drag {
            start,
            scene: initial.clone(),
            gesture: Gesture::Move { plane: ground },
        });
        for distance in 1..=16 {
            let pointer =
                viewport::project(matrix, rect, Vec3::new(distance as f32, 0., 0.)).unwrap();
            editor.update_drag(pointer, matrix, rect, false);
            assert!(Arc::ptr_eq(&geometry, &editor.geometry));
            assert_eq!(facets, editor.meshes[0].facets.as_ptr());
            assert_eq!(other_facets, editor.meshes[1].facets.as_ptr());
            assert_eq!(editor.transforms[0].model[3], [distance as f32, 0., 0., 1.]);
        }
        let offset = DVec3::new(16., 0., 0.);
        let after = editor.meshes[0].footprint(ground);
        let after_angled = editor.meshes[0].footprint(angled);
        assert_eq!(after.min, before.min + offset);
        assert_eq!(after_angled.min, before_angled.min + offset);
        assert_eq!(after_angled.dimensions(), before_angled.dimensions());
        let hit =
            viewport::pick_surface(&editor.meshes, (Vec3::new(31., 0., 40.), Vec3::NEG_Z)).unwrap();
        assert_eq!(hit.index, 0);
        assert!(hit.plane.origin.distance(DVec3::new(31., 0., 10.)) < 1e-8);
        assert!(viewport::pick(&editor.meshes, (Vec3::new(16., 0., 40.), Vec3::NEG_Z)).is_none());

        let drag = editor.drag.take().unwrap();
        editor.checkpoint(drag.scene);
        editor.undo(false);
        assert_eq!(editor.scene, initial);
    }

    #[test]
    fn exact_canvas_dimensions_ignore_snap_and_hold_the_angled_base() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        let mut support = Object::new(
            Shape::Box {
                size: [80., 80., 10.],
            },
            [0.; 3],
        );
        support.rotation[1] = 30.;
        let normal = DQuat::from_rotation_y(30_f64.to_radians()) * DVec3::Z;
        editor.add(support);
        editor.pick_workplane(((normal * 50.).as_vec3(), -normal.as_vec3()));
        editor.add_primitive(Primitive::Box);
        let initial = editor.scene.clone();
        let plane = editor.active_workplane();
        let anchor = editor.meshes[1].footprint(plane).min;
        editor.snap = 5.;
        assert!(editor.set_canvas_dimension(1, 0, f64::NAN).is_err());
        assert_eq!(editor.scene, initial);

        editor.set_canvas_dimension(1, 0, 25.375).unwrap();
        let resized = editor.meshes[1].footprint(plane);
        assert!(resized.dimensions().distance(DVec3::new(25.375, 20., 20.)) < 1e-8);
        assert!(resized.min.distance(anchor) < 1e-8);
        editor.set_canvas_dimension(1, 2, 12.625).unwrap();
        let resized = editor.meshes[1].footprint(plane);
        assert!(
            resized
                .dimensions()
                .distance(DVec3::new(25.375, 20., 12.625))
                < 1e-8
        );
        assert!(resized.min.distance(anchor) < 1e-8);
        assert!(editor.meshes[1].clearance(plane).abs() < 1e-8);
        editor.undo(false);
        editor.undo(false);
        assert_eq!(editor.scene, initial);
    }

    #[test]
    fn edge_handles_resize_one_axis_on_a_thirty_degree_face() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
        let orientation = DQuat::from_rotation_y(30_f64.to_radians());
        let normal = orientation * DVec3::Z;
        for (axis, high) in [0, 1]
            .into_iter()
            .flat_map(|axis| [(axis, false), (axis, true)])
        {
            let ctx = egui::Context::default();
            let mut editor = Editor::new(&ctx, None);
            let mut support = Object::new(
                Shape::Box {
                    size: [80., 80., 10.],
                },
                [0.; 3],
            );
            support.rotation[1] = 30.;
            editor.add(support);
            editor.toggle_workplane_picker();
            editor.pick_workplane(((normal * 50.).as_vec3(), -normal.as_vec3()));
            let plane = editor.active_workplane();
            assert!(plane.normal().distance(normal) < 1e-8);
            editor.add_primitive(Primitive::Box);
            let initial = editor.scene.clone();
            let footprint = editor.meshes[1].footprint(plane);
            let matrix = editor.camera.matrix(rect);
            let (_, handles) = editor.handles(matrix, rect).unwrap();
            assert_eq!(
                handles
                    .iter()
                    .filter(|(control, _)| matches!(control, Handle::Edge { .. }))
                    .count(),
                4
            );
            let edge = Handle::Edge { axis, high };
            let (_, start) = handles
                .iter()
                .find(|(control, _)| *control == edge)
                .unwrap();
            let direction = edge.footprint_directions().unwrap();
            let handle = footprint.point((DVec2::ONE + direction) / 2.);
            let opposite = footprint.point((DVec2::ONE - direction) / 2.);
            let offset = direction * 5. + (DVec2::ONE - direction.abs()) * 3.;
            let end =
                viewport::project(matrix, rect, (handle + plane.vector(offset)).as_vec3()).unwrap();

            let mut frame = |events| {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(rect),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(ctx, |ui| editor.viewport(ui));
                    },
                );
            };
            let mouse = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![]);
            frame(vec![egui::Event::PointerMoved(*start), mouse(*start, true)]);
            frame(vec![egui::Event::PointerMoved(end)]);
            frame(vec![mouse(end, false)]);
            let mesh = &editor.meshes[1];
            let after = mesh.footprint(plane);
            assert!(after.span.distance(footprint.span + direction.abs() * 5.) < 1e-8);
            assert!(
                after
                    .point((DVec2::ONE - direction) / 2.)
                    .distance(opposite)
                    < 1e-8
            );
            assert!(mesh.clearance(plane).abs() < 1e-8);
            let top = mesh
                .facets
                .iter()
                .flatten()
                .map(|&v| plane.signed_distance(v))
                .reduce(f64::max)
                .unwrap();
            assert!((top - 20.).abs() < 1e-8);
            editor.undo(false);
            assert_eq!(editor.scene, initial);
        }
    }

    #[test]
    fn all_four_corners_resize_with_fixed_opposite_corner_or_center() {
        let cases = FOOTPRINT_CORNERS
            .into_iter()
            .flat_map(|high| [(high, false), (high, true)]);
        for (high, centered) in cases {
            let modifiers = if centered {
                egui::Modifiers::SHIFT
            } else {
                egui::Modifiers::NONE
            };
            let ctx = egui::Context::default();
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
            let mut editor = Editor::new(&ctx, None);
            editor.add(Object::new(
                Shape::Box {
                    size: [23., 24., 25.],
                },
                [3., 4., 5.],
            ));
            let initial = editor.scene.clone();
            let mesh = &editor.meshes[0];
            let matrix = editor.camera.matrix(rect);
            let (_, handles) = editor.handles(matrix, rect).unwrap();
            assert_eq!(
                handles
                    .iter()
                    .filter(|(control, _)| matches!(control, Handle::Corner(_)))
                    .count(),
                4
            );
            let (_, start) = handles
                .iter()
                .find(|(control, _)| *control == Handle::Corner(high))
                .unwrap();
            let corner = Vec3::new(
                if high[0] { mesh.max().x } else { mesh.min().x },
                if high[1] { mesh.max().y } else { mesh.min().y },
                mesh.min().z,
            );
            let direction = Vec3::new(
                if high[0] { 1. } else { -1. },
                if high[1] { 1. } else { -1. },
                0.,
            );
            let offset = direction
                * if centered {
                    Vec3::new(2.875, 3., 0.)
                } else {
                    Vec3::new(3., 2., 0.)
                };
            let end = viewport::project(matrix, rect, corner + offset).unwrap();

            let mut frame = |events| {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(rect),
                        events,
                        modifiers,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(ctx, |ui| editor.viewport(ui));
                    },
                );
            };
            let mouse = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            };
            frame(vec![]);
            frame(vec![egui::Event::PointerMoved(*start), mouse(*start, true)]);
            frame(vec![egui::Event::PointerMoved(end)]);
            frame(vec![mouse(end, false)]);
            let (expected_size, expected_translation) = if centered {
                (DVec3::new(28.75, 30., 25.), DVec3::ZERO)
            } else {
                (DVec3::new(26., 26., 25.), offset.as_dvec3() / 2.)
            };
            assert!(editor.meshes[0].dimensions.distance(expected_size) < 1e-8);
            let position = DVec3::from_array(editor.scene.objects[0].position);
            assert!(position.distance(DVec3::new(3., 4., 5.) + expected_translation) < 1e-8);
            editor.undo(false);
            assert_eq!(editor.scene, initial);
        }
    }

    #[test]
    fn shift_corner_drag_scales_an_imported_stl_in_all_three_dimensions() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("offset-box.stl");
        let mut scene = Scene::default();
        scene.objects.push(Object::new(
            Shape::Box {
                size: [24., 32., 20.],
            },
            [5., -3., 7.],
        ));
        model::export(&scene, &path)?;

        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
        let mut editor = Editor::new(&ctx, None);
        editor.add(model::import(&path)?);
        let initial = editor.scene.clone();
        let plane = editor.active_workplane();
        let before = editor.meshes[0].footprint(plane);
        let matrix = editor.camera.matrix(rect);
        let (_, handles) = editor.handles(matrix, rect).unwrap();
        let (_, start) = handles
            .into_iter()
            .find(|(control, _)| *control == Handle::Corner([true, true]))
            .unwrap();
        let end = viewport::project(
            matrix,
            rect,
            (before.point(DVec2::ONE) + DVec3::new(3., 4., 0.)).as_vec3(),
        )
        .unwrap();

        let mut frame = |modifiers, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| editor.viewport(ui));
                },
            );
            editor.meshes[0].footprint(plane)
        };
        let mouse = |pos, pressed, modifiers| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        };
        let plain = egui::Modifiers::NONE;
        let shift = egui::Modifiers::SHIFT;
        frame(plain, vec![]);
        frame(
            plain,
            vec![egui::Event::PointerMoved(start), mouse(start, true, plain)],
        );
        let unmodified = frame(plain, vec![egui::Event::PointerMoved(end)]);
        assert_eq!(unmodified.dimensions(), DVec3::new(27., 36., 20.));
        assert_eq!(unmodified.min, before.min);

        let scaled = frame(shift, vec![]);
        assert_eq!(scaled.dimensions(), DVec3::new(30., 40., 25.));
        assert_eq!(
            scaled.point(DVec2::splat(0.5)),
            before.point(DVec2::splat(0.5))
        );
        frame(shift, vec![mouse(end, false, shift)]);
        editor.undo(false);
        assert_eq!(editor.scene, initial);
        Ok(())
    }

    #[test]
    fn vertical_handles_resize_or_lift_in_iso_top_and_bottom_views() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
        for pitch in [0.62, 1.565, -1.565] {
            for handle in [Handle::Lift, Handle::Height] {
                let ctx = egui::Context::default();
                let mut editor = Editor::new(&ctx, None);
                editor.camera.pitch = pitch;
                editor.add(Object::new(
                    Shape::Box {
                        size: [23., 24., 25.],
                    },
                    [3., 4., 5.],
                ));
                let original = editor.scene.clone();
                for delta in [7., -4.] {
                    let (_, handles) = editor.handles(editor.camera.matrix(rect), rect).unwrap();
                    let (_, start) = handles
                        .iter()
                        .find(|(control, _)| *control == handle)
                        .unwrap();
                    let end = *start
                        - egui::vec2(0., delta / editor.camera.units_per_point(rect.height()));
                    let before = editor.scene.objects[0].position;
                    let height = editor.meshes[0].dimensions.z;
                    let mut frame = |events| {
                        let _ = ctx.run(
                            egui::RawInput {
                                screen_rect: Some(rect),
                                events,
                                ..Default::default()
                            },
                            |ctx| {
                                egui::CentralPanel::default()
                                    .frame(egui::Frame::NONE)
                                    .show(ctx, |ui| editor.viewport(ui));
                            },
                        );
                    };
                    let mouse = |pos, pressed| egui::Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    };
                    frame(vec![]);
                    frame(vec![egui::Event::PointerMoved(*start), mouse(*start, true)]);
                    frame(vec![egui::Event::PointerMoved(start.lerp(end, 0.6))]);
                    frame(vec![egui::Event::PointerMoved(end), mouse(end, false)]);
                    let (z, expected_height) = if matches!(handle, Handle::Lift) {
                        (before[2] + f64::from(delta), height)
                    } else {
                        (before[2], height + f64::from(delta))
                    };
                    assert_eq!(editor.scene.objects[0].position, [before[0], before[1], z]);
                    assert_eq!(
                        editor.meshes[0].dimensions,
                        DVec3::new(23., 24., expected_height)
                    );
                    assert_eq!(editor.selection, BTreeSet::from([0]));
                }
                editor.undo(false);
                editor.undo(false);
                assert_eq!(editor.scene, original);
            }
        }
    }

    #[test]
    fn turn_handle_rotates_svg_in_plane_and_preserves_depth_and_alignment() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mark.svg");
        std::fs::write(&path, r#"<svg xmlns="http://www.w3.org/2000/svg" width="12mm" height="4mm" viewBox="0 0 12 4"><rect width="12" height="4"/></svg>"#).unwrap();
        let art = svg::Svg::open(&path).unwrap();
        let plane = Workplane::from_face(
            DVec3::new(1., 2., 4.),
            DVec3::new(0.35, -0.5, 1.).normalize(),
        );
        editor.set_workplane(Some(plane));
        let object = art
            .object(&svg::Settings {
                height: 2.,
                ..Default::default()
            })
            .unwrap();
        editor.place_on_workplane(object, DVec2::ZERO);
        let original = editor.scene.clone();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
        let matrix = editor.camera.matrix(rect);
        let (_, handles) = editor.handles(matrix, rect).unwrap();
        let start = handles
            .into_iter()
            .find(|(kind, _)| *kind == Handle::Turn)
            .unwrap()
            .1;
        let point = plane.intersect(viewport::ray(matrix, rect, start)).unwrap();
        let end = viewport::project(
            matrix,
            rect,
            plane.point(DVec2::new(-point.y, point.x)).as_vec3(),
        )
        .unwrap();
        let mut frame = |events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| editor.viewport(ui));
                },
            );
        };
        let click = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(start), click(start, true)]);
        frame(vec![egui::Event::PointerMoved(start.lerp(end, 0.6))]);
        frame(vec![egui::Event::PointerMoved(end), click(end, false)]);
        let turned = &editor.scene.objects[0];
        assert!((turned.workplane_angle(plane.basis) - 90.).abs() < 1e-8);
        assert_eq!(turned.position, original.objects[0].position);
        assert!(editor.meshes[0].clearance(plane).abs() < 1e-8);
        assert!(
            editor.meshes[0]
                .footprint(plane)
                .dimensions()
                .distance(DVec3::new(4., 12., 2.))
                < 1e-6
        );
        editor.undo(false);
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn editable_text_engraves_on_a_sloped_face_and_survives_round_trip() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        let plane =
            Workplane::from_face(DVec3::new(0., 0., 3.), DVec3::new(0., -1., 2.).normalize());
        editor.set_workplane(Some(plane));
        editor.add_primitive(Primitive::Box);
        let face = Workplane {
            origin: plane.origin + plane.normal() * 20.,
            ..plane
        };
        editor.set_workplane(Some(face));
        let text = Text {
            content: "8".into(),
            size: 5.,
            depth: 1.5,
            font: TextFont::LibreBaskerville,
        };
        editor.place_on_workplane(Object::new(Shape::Text(text.clone()), [0.; 3]), DVec2::ZERO);
        let volume_before = editor.scene.objects[0].solid().unwrap().volume();
        let cut_position = face.origin - face.normal() * 0.9;
        editor.commit_positions(vec![(1, cut_position.to_array())]);
        editor.toggle_holes(true);
        editor.select(Some(0), true);
        editor.group();
        assert!(editor.scene.objects[0].solid().unwrap().volume() < volume_before - 1.);
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("engraved.workplane");
        let stl = dir.path().join("engraved.stl");
        model::save(&editor.scene, &project).unwrap();
        let reopened = model::open(&project).unwrap();
        let children = model::ungroup(&reopened.objects[0]).unwrap();
        assert!(children[1].hole);
        assert_eq!(children[1].shape, Shape::Text(text));
        model::export(&reopened, &stl).unwrap();
        model::import(&stl).unwrap();
    }

    #[test]
    fn bundled_dice_place_on_the_workplane_and_survive_save_and_export() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("dice.workplane");
        let stl = directory.path().join("dice.stl");
        let plane =
            Workplane::from_face(DVec3::new(0., 0., 7.), DVec3::new(0., 1., 1.).normalize());
        editor.set_workplane(Some(plane));
        for (index, ((primitive, _), name)) in PALETTE
            .iter()
            .skip(2)
            .zip(["D4", "D6", "D8", "D10", "D12", "D20"])
            .enumerate()
        {
            let center = DVec2::new(50. * index as f64, 8.);
            editor.place_primitive(*primitive, center);
            assert_eq!(editor.scene.objects[index].name, name);
            let mesh = &editor.meshes[index];
            assert!(mesh.clearance(plane).abs() < 1e-8, "{name}");
            let bounds = mesh.footprint(plane);
            assert!(
                (plane.coordinates(bounds.point(DVec2::splat(0.5))) - center).length() < 1e-5,
                "{name}"
            );
        }
        model::save(&editor.scene, &project).unwrap();
        let reopened = model::open(&project).unwrap();
        assert_eq!(reopened, editor.scene);
        model::export(&reopened, &stl).unwrap();
        model::import(&stl).unwrap();
    }

    #[test]
    fn ruler_measures_signed_bounds_and_height_relative_to_its_plane() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        editor.set_workplane(Some(Workplane::from_face(
            DVec3::new(0., 0., 10.),
            DVec3::Z,
        )));
        editor.add(Primitive::Box.object([20., 25., 10.]));
        editor.ruler = Some(DVec2::new(15., 10.));
        assert_eq!(editor.ruler_offset(0), Some(DVec3::new(-5., 5., 0.)));
        editor.move_objects([(0, [27., 25., 13.])]);
        assert_eq!(editor.ruler_offset(0), Some(DVec3::new(2., 5., 3.)));
        editor.set_workplane(Some(Workplane::from_face(
            DVec3::new(0., 0., 10.),
            DVec3::Y,
        )));
        editor.place_primitive(Primitive::Box, DVec2::new(20., 25.));
        editor.ruler = Some(DVec2::new(15., 10.));
        assert!(
            editor
                .ruler_offset(1)
                .unwrap()
                .distance(DVec3::new(-5., 5., 0.))
                < 1e-8
        );
    }

    #[test]
    fn ruler_snaps_to_exact_corner_and_resets_with_workplane() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        editor.add(Object::new(
            Shape::Box {
                size: [40., 30., 10.1],
            },
            [4.25, -2.13, 0.],
        ));
        let saved = editor.scene.clone();
        let history = editor.undo.len();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
        editor.set_workplane(Some(Workplane::from_face(
            DVec3::new(0.25, 0.25, 10.1),
            DVec3::Z,
        )));
        let matrix = editor.camera.matrix(rect);
        let corner = *editor.meshes[0]
            .facets
            .iter()
            .flatten()
            .find(|vertex| vertex.z == 10.1 && vertex.x < 0. && vertex.y < 0.)
            .unwrap();
        let pointer =
            viewport::project(matrix, rect, corner.as_vec3()).unwrap() + egui::vec2(2., -2.);
        editor.toggle_ruler_picker();
        editor.pick_ruler(matrix, rect, pointer);
        assert_eq!(
            editor.ruler,
            Some(editor.active_workplane().coordinates(corner))
        );
        assert!(!editor.picking_ruler);
        assert_eq!(editor.scene, saved);
        assert_eq!(editor.undo.len(), history);

        editor.set_workplane(None);
        assert!(editor.ruler.is_none());
        let pointer = viewport::project(matrix, rect, Vec3::new(1.1, 0.8, 0.)).unwrap();
        editor.toggle_ruler_picker();
        editor.pick_ruler(matrix, rect, pointer);
        assert_eq!(editor.ruler, Some(DVec2::ONE));
    }

    #[test]
    fn places_and_drops_on_vertical_angled_and_underside_faces() {
        let cases = [
            (0., DVec3::new(0., -15., 5.), DVec3::NEG_Y),
            (35., DVec3::new(0., 0., 10.), DVec3::Z),
            (0., DVec3::ZERO, DVec3::NEG_Z),
        ];
        let ctx = egui::Context::default();
        for (pitch, point, normal) in cases {
            let mut editor = Editor::new(&ctx, None);
            let mut support = Object::new(
                Shape::Box {
                    size: [40., 30., 10.],
                },
                [4., -2., 3.],
            );
            support.rotation[0] = pitch;
            let orientation = DQuat::from_rotation_x(pitch.to_radians());
            let point = orientation * point + DVec3::from_array(support.position);
            let normal = orientation * normal;
            editor.add(support);

            editor.toggle_workplane_picker();
            editor.pick_workplane(((point + 40. * normal).as_vec3(), -normal.as_vec3()));
            let plane = editor.active_workplane();
            assert!(plane.origin.distance(point) < 1e-5);
            assert!(plane.normal().distance(normal) < 1e-8);

            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
            let matrix = editor.camera.matrix(rect);
            let vertex = *editor.meshes[0]
                .facets
                .iter()
                .flatten()
                .find(|&&point| plane.signed_distance(point).abs() < 1e-8)
                .unwrap();
            let pointer = viewport::project(matrix, rect, vertex.as_vec3()).unwrap();
            editor.toggle_ruler_picker();
            editor.pick_ruler(matrix, rect, pointer);
            assert!(editor.ruler.unwrap().distance(plane.coordinates(vertex)) < 1e-8);

            let coordinates = DVec2::new(2., 3.);
            editor.place_primitive(Primitive::Cylinder, coordinates);
            let placed = editor.scene.objects[1].clone();
            assert!(DVec3::from_array(placed.position).distance(plane.point(coordinates)) < 1e-8);
            assert!(editor.meshes[1].clearance(plane).abs() < 1e-8);
            let top = editor.meshes[1]
                .facets
                .iter()
                .flatten()
                .map(|&v| plane.signed_distance(v))
                .reduce(f64::max)
                .unwrap();
            assert!((top - 20.).abs() < 1e-8);
            editor.change(|app| {
                app.scene.objects[1].position =
                    (DVec3::from_array(placed.position) + 12. * normal).to_array()
            });
            editor.drop_to_plane();
            assert!(
                DVec3::from_array(editor.scene.objects[1].position)
                    .distance(DVec3::from_array(placed.position))
                    < 1e-8
            );
            assert_eq!(editor.scene.objects[1].rotation, placed.rotation);
            let scene = editor.scene.clone();
            editor.set_workplane(None);
            assert_eq!(editor.scene, scene);
            assert!(editor.ruler.is_none());
        }
    }

    #[test]
    fn places_and_drops_shapes_on_a_horizontal_workplane() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        let height = 10.1;
        editor.add(Object::new(
            Shape::Box {
                size: [40., 30., height],
            },
            [4., -2., 0.],
        ));
        let initial_scene = editor.scene.clone();
        let undo_count = editor.undo.len();

        editor.toggle_workplane_picker();
        editor.pick_workplane((Vec3::new(4., -2., 30.), -Vec3::Z));
        assert!(!editor.picking_workplane);
        assert!(
            editor
                .active_workplane()
                .origin
                .distance(DVec3::new(4., -2., height))
                < 1e-8
        );
        assert_eq!(editor.scene, initial_scene);
        assert_eq!(editor.undo.len(), undo_count);

        editor.add_primitive(Primitive::Cylinder);
        assert_eq!(editor.scene.objects[1].position, [4., -2., height]);
        editor.change(|app| app.scene.objects[1].position[2] += 12.);
        editor.drop_to_plane();
        assert_eq!(editor.scene.objects[1].position, [4., -2., height]);
        editor.undo(false);
        assert!((editor.scene.objects[1].position[2] - (height + 12.)).abs() < 1e-8);
        editor.undo(true);
        assert_eq!(editor.scene.objects[1].position, [4., -2., height]);
        let stacked = editor.scene.clone();

        editor.toggle_workplane_picker();
        editor.pick_workplane((Vec3::new(100., 100., 30.), -Vec3::Z));
        assert!(editor.workplane.is_none());
        assert_eq!(editor.scene, stacked);
        editor.select(Some(1), false);
        editor.drop_to_plane();
        assert_eq!(editor.scene.objects[1].position[2], 0.);
    }

    #[test]
    fn pan_mode_scroll_translates_without_zooming() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(&ctx, None);
        editor.pan_mode = true;
        let target = editor.camera.target;
        let distance = editor.camera.distance;
        let mut frame = |events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(850., 600.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| editor.viewport(ui));
                },
            );
        };
        frame(vec![egui::Event::PointerMoved(egui::pos2(350., 300.))]);
        frame(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(20., -60.),
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_ne!(editor.camera.target, target);
        assert_eq!(editor.camera.distance, distance);
        assert!(editor.scene.objects.is_empty());
    }

    #[test]
    fn pan_gestures_move_only_the_camera() {
        let start = egui::pos2(350., 300.);
        let end = egui::pos2(460., 390.);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
        for (button, pan_mode, space, modifiers) in [
            (PointerButton::Primary, true, false, egui::Modifiers::NONE),
            (PointerButton::Primary, false, true, egui::Modifiers::NONE),
            (
                PointerButton::Secondary,
                false,
                false,
                egui::Modifiers::SHIFT,
            ),
            (PointerButton::Middle, false, false, egui::Modifiers::NONE),
        ] {
            let ctx = egui::Context::default();
            let mut editor = Editor::new(&ctx, None);
            editor.add(Primitive::Box.object([0.; 3]));
            editor.pan_mode = pan_mode;
            let scene = editor.scene.clone();
            let selection = editor.selection.clone();
            let history = editor.undo.len();
            let camera = editor.camera.target;
            let mut frame = |events| {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        modifiers,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| editor.viewport(ui));
                    },
                );
            };
            let mouse = |pos, pressed| egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            };
            frame(vec![]);
            let mut press = vec![egui::Event::PointerMoved(start), mouse(start, true)];
            if space {
                press.push(egui::Event::Key {
                    key: Key::Space,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                });
            }
            frame(press);
            frame(vec![egui::Event::PointerMoved(end)]);
            frame(vec![mouse(end, false)]);
            assert_ne!(
                editor.camera.target, camera,
                "failed to pan with {button:?}, pan mode {pan_mode}"
            );
            assert_eq!(editor.scene, scene);
            assert_eq!(editor.selection, selection);
            assert_eq!(editor.undo.len(), history);
        }
    }
}
