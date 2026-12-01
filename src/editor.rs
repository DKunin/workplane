use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

use eframe::{
    egui::{self, Color32, Key, PointerButton, RichText},
    egui_wgpu,
};
use glam::{DMat3, DQuat, DVec2, DVec3, Vec3};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

use crate::{
    model::{self, AlignAxis, AlignPoint, Footprint, Object, Scene, Shape},
    viewport::{self, Camera, DisplayMesh, Meshes, RenderGeometry, Workplane},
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

#[derive(Clone, Copy)]
enum Primitive {
    Box,
    Cylinder,
    Dice(&'static str, &'static [u8]),
}

const PALETTE: [(Primitive, &[u8]); 8] = [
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
];

impl Primitive {
    fn name(self) -> &'static str {
        match self {
            Self::Box => "Box",
            Self::Cylinder => "Cylinder",
            Self::Dice(name, _) => name,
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

pub struct Editor {
    thumbnails: [egui::TextureHandle; PALETTE.len()],
    scene: Scene,
    saved: Scene,
    path: Option<PathBuf>,
    selection: BTreeSet<usize>,
    align_reference: Option<usize>,
    workplane: Option<Workplane>,
    picking_workplane: bool,
    ruler: Option<DVec2>,
    picking_ruler: bool,
    undo: Vec<Scene>,
    redo: Vec<Scene>,
    camera: Camera,
    pan_mode: bool,
    pan_drag: Option<PointerButton>,
    meshes: Meshes,
    geometry: Arc<RenderGeometry>,
    translations: Arc<Vec<[f32; 4]>>,
    snap: f64,
    status: String,
    error: bool,
    drag: Option<Drag>,
    field_edit: Option<Scene>,
    dimension_edit: Option<DimensionEdit>,
    allow_close: bool,
    fit: bool,
}

impl Editor {
    pub fn new(ctx: &egui::Context, path: Option<PathBuf>) -> Self {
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
            selection: BTreeSet::new(),
            align_reference: None,
            workplane: None,
            picking_workplane: false,
            ruler: None,
            picking_ruler: false,
            undo: Vec::new(),
            redo: Vec::new(),
            camera: Camera::default(),
            pan_mode: false,
            pan_drag: None,
            meshes: Vec::new(),
            geometry: Arc::new(RenderGeometry::default()),
            translations: Arc::new(Vec::new()),
            snap: 1.,
            status: "Ready".into(),
            error: false,
            drag: None,
            field_edit: None,
            dimension_edit: None,
            allow_close: false,
            fit: false,
        };
        if let Some(path) = path {
            app.open(path);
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
        self.meshes.clear();
        for (index, object) in self.scene.objects.iter().enumerate() {
            match object.solid() {
                Ok(body) => {
                    let bbox = body.bounding_box();
                    let point = |p: manifold_rust::linalg::Vec3| DVec3::new(p.x, p.y, p.z);
                    self.meshes.push(DisplayMesh::new(
                        index,
                        model::triangles(&body).collect(),
                        point(bbox.min),
                        point(bbox.max),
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
        self.update_translations();
    }

    fn update_translations(&mut self) {
        let translations = Arc::make_mut(&mut self.translations);
        translations.resize(self.scene.objects.len(), [0.; 4]);
        for mesh in &self.meshes {
            translations[mesh.index] = mesh.translation().as_vec3().extend(0.).to_array();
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
            self.update_translations();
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
        let plane = self.active_workplane();
        let position = plane.point(coordinates);
        if position.is_finite() && position.abs().max_element() <= 1e6 {
            let mut object = primitive.object(position.to_array());
            if plane.basis != DMat3::IDENTITY {
                let rotation = DQuat::from_mat3(&plane.basis);
                let (z, y, x) = rotation.to_euler(glam::EulerRot::ZYX);
                object.rotation = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
            }
            self.add(object);
        } else {
            self.fail(anyhow::anyhow!("Shape is outside the work area"));
        }
    }

    fn add_primitive(&mut self, primitive: Primitive) {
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
            _ => 10.,
        };
        object.position[0] = self
            .meshes
            .iter()
            .map(|mesh| f64::from(mesh.max().x) + left_extent + 4.)
            .reduce(f64::max)
            .unwrap_or(0.);
        self.add(object);
        self.fit = true;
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
        self.scene = scene;
        self.saved = self.scene.clone();
        self.path = path;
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
        match model::open(&path) {
            Ok(scene) => {
                self.set_status(format!(
                    "Opened {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
                self.reset(scene, Some(path));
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
        match model::save(&self.scene, &path) {
            Ok(()) => {
                self.set_status(format!(
                    "Saved {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
                self.path = Some(path);
                self.saved = self.scene.clone();
                true
            }
            Err(error) => {
                self.fail(error.context("Could not save project"));
                false
            }
        }
    }

    fn import(&mut self) {
        if let Some(path) = FileDialog::new()
            .add_filter("STL mesh", &["stl"])
            .pick_file()
        {
            match model::import(&path) {
                Ok(object) => {
                    self.add(object);
                    self.fit = true;
                }
                Err(error) => self.fail(error.context("Could not import STL")),
            }
        }
    }

    fn export(&mut self) {
        if let Some(path) = FileDialog::new()
            .add_filter("STL mesh", &["stl"])
            .set_file_name("Model.stl")
            .save_file()
        {
            match model::export(&self.scene, &path) {
                Ok(()) => self.set_status(format!(
                    "Exported {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )),
                Err(error) => self.fail(error.context("Could not export STL")),
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.dimension_edit.is_some() || editing_text(ctx) {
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
            if self.picking_workplane {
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
                    if ui.button("Open…     ⌘O").clicked() {
                        ui.close();
                        self.open_dialog();
                    }
                    if ui.button("Save     ⌘S").clicked() {
                        ui.close();
                        self.save(false);
                    }
                    if ui.button("Save As…     ⇧⌘S").clicked() {
                        ui.close();
                        self.save(true);
                    }
                    ui.separator();
                    if ui.button("Import STL…").clicked() {
                        ui.close();
                        self.import();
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
                ui.label(format!(
                    "{title}{}",
                    if self.scene == self.saved { "" } else { " •" }
                ));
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
                    .on_hover_text("⌘G")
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
                    .on_hover_text("⇧⌘G")
                    .clicked()
                {
                    self.ungroup();
                }
                if ui.button("Fit").on_hover_text("F").clicked() {
                    self.fit = true;
                }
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
                    ui.heading("Shapes");
                    for (row, entries) in PALETTE.chunks(4).enumerate() {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().button_padding = egui::vec2(4., 4.);
                            for (column, &(primitive, _)) in entries.iter().enumerate() {
                                let texture = self.thumbnails[row * 4 + column].id();
                                let image = egui::Image::new((texture, egui::vec2(36., 36.)));
                                let response = ui.add_sized(
                                    [47., 46.],
                                    egui::Button::image(image).sense(egui::Sense::click_and_drag()),
                                );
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
                    if let Some(i) = self.single() {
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
                        if ui.button("Duplicate").on_hover_text("⌘D").clicked() {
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
            });
        if changed {
            self.field_edit.get_or_insert(before);
            self.rebuild();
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
        if (self.picking_workplane || self.picking_ruler) && !grab && response.hovered() {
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
            } else if hovered_handle.is_none() {
                let picked = viewport::pick(&self.meshes, ray);
                if self.align_reference.is_some() && !extend {
                    if let Some(index) = picked.filter(|index| self.selection.contains(index)) {
                        self.align_reference = Some(index);
                    }
                } else {
                    self.select(picked, extend);
                }
            }
        }
        if self.align_reference.is_none()
            && !self.picking_workplane
            && !self.picking_ruler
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
                        footprint: control
                            .footprint_directions()
                            .map(|_| mesh.footprint(self.active_workplane())),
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
                translations: Arc::clone(&self.translations),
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
                    if ui.button("Iso").clicked() {
                        self.camera.yaw = -0.91;
                        self.camera.pitch = 0.62;
                    }
                    if ui.button("Top").clicked() {
                        self.camera.yaw = -std::f32::consts::FRAC_PI_2;
                        self.camera.pitch = 1.565;
                    }
                    if ui.button("Front").clicked() {
                        self.camera.yaw = -std::f32::consts::FRAC_PI_2;
                        self.camera.pitch = 0.04;
                    }
                    if ui.button("Bottom").clicked() {
                        self.camera.yaw = -std::f32::consts::FRAC_PI_2;
                        self.camera.pitch = -1.565;
                    }
                });
            },
        );
        if let Some(reference) = self.align_reference {
            self.align_controls(ui, rect, reference);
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
        if self.pan_mode || self.picking_workplane || self.picking_ruler {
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
        let turn = Vec3::new(mesh.min().x - 6., mesh.max().y + 6., mesh.min().z);
        if let Some(position) = viewport::project(matrix, rect, turn) {
            handles.push((Handle::Turn, position));
        }
        let footprint = mesh.footprint(self.active_workplane());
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
        let changed;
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
                return;
            }
            Gesture::Handle {
                index,
                control,
                bounds_min,
                dimensions,
                footprint,
            } => {
                let mut next = drag.scene.objects[index].clone();
                let pivot = Vec3::from_array(next.position.map(|p| p as f32));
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
                    }
                    Handle::Turn => {
                        let (Some(a), Some(b)) = (
                            viewport::plane(ray(drag.start), pivot.z),
                            viewport::plane(ray(pointer), pivot.z),
                        ) else {
                            return;
                        };
                        let angle = |p: Vec3| (p.y - pivot.y).atan2(p.x - pivot.x);
                        let delta = f64::from((angle(b) - angle(a)).to_degrees());
                        next.rotation[2] =
                            (next.rotation[2] + delta.round() + 180.).rem_euclid(360.) - 180.;
                    }
                }
                changed = next != self.scene.objects[index];
                self.scene.objects[index] = next;
            }
        }
        if changed {
            self.rebuild();
        }
    }

    fn selection_guides(&self, ui: &egui::Ui, matrix: glam::Mat4, rect: egui::Rect) {
        let painter = ui.painter().with_clip_rect(rect);
        for mesh in self
            .meshes
            .iter()
            .filter(|m| self.selection.contains(&m.index))
        {
            let [x0, y0, z0] = mesh.min().to_array();
            let [x1, y1, z1] = mesh.max().to_array();
            let corners = [
                [x0, y0, z0],
                [x1, y0, z0],
                [x1, y1, z0],
                [x0, y1, z0],
                [x0, y0, z1],
                [x1, y0, z1],
                [x1, y1, z1],
                [x0, y1, z1],
            ];
            let points = corners.map(|p| viewport::project(matrix, rect, Vec3::from_array(p)));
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
            assert_eq!(editor.translations[0], [distance as f32, 0., 0., 0.]);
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
