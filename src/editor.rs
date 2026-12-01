use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

use eframe::{
    egui::{self, Color32, Key, PointerButton, RichText},
    egui_wgpu,
};
use glam::{DVec2, DVec3, Vec3};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

use crate::{
    model::{self, AlignAxis, AlignPoint, Object, Scene, Shape},
    viewport::{self, Camera, DisplayMesh, Meshes, Vertex},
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
}

impl Primitive {
    fn object(self, position: [f64; 3]) -> Object {
        let shape = match self {
            Self::Box => Shape::Box {
                size: [20., 20., 20.],
            },
            Self::Cylinder => Shape::Cylinder {
                size: [20., 20., 20.],
                sides: 48,
            },
        };
        Object::new(shape, position)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Handle {
    Footprint,
    Height,
    Lift,
    Turn,
}

impl Handle {
    fn radius(self) -> f32 {
        if matches!(self, Self::Lift | Self::Height) {
            14.
        } else {
            9.
        }
    }
}

enum Gesture {
    Move {
        z: f32,
    },
    Handle {
        index: usize,
        control: Handle,
        bottom_z: f64,
        height: f64,
    },
}

struct Drag {
    start: egui::Pos2,
    scene: Scene,
    gesture: Gesture,
}

pub struct Editor {
    scene: Scene,
    saved: Scene,
    path: Option<PathBuf>,
    selection: BTreeSet<usize>,
    align_reference: Option<usize>,
    workplane: Option<DVec3>,
    picking_workplane: bool,
    ruler: Option<DVec2>,
    picking_ruler: bool,
    undo: Vec<Scene>,
    redo: Vec<Scene>,
    camera: Camera,
    pan_mode: bool,
    pan_drag: Option<PointerButton>,
    meshes: Meshes,
    vertices: Arc<Vec<Vertex>>,
    snap: f64,
    status: String,
    error: bool,
    drag: Option<Drag>,
    field_edit: Option<Scene>,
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
            vertices: Arc::new(Vec::new()),
            snap: 1.,
            status: "Ready".into(),
            error: false,
            drag: None,
            field_edit: None,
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
        self.vertices = viewport::vertices(&self.meshes, |i| {
            let selected = self.selection.contains(&i);
            match (self.scene.objects[i].hole, selected) {
                (true, true) => [0.82, 0.9, 0.94, 0.5],
                (true, false) => [0.64, 0.71, 0.77, 0.5],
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
                    let point = |p: manifold_rust::linalg::Vec3| {
                        Vec3::new(p.x as f32, p.y as f32, p.z as f32)
                    };
                    self.meshes.push(DisplayMesh {
                        index,
                        facets: model::triangles(&body).collect(),
                        bottom_z: bbox.min.z,
                        dimensions: DVec3::new(
                            bbox.max.x - bbox.min.x,
                            bbox.max.y - bbox.min.y,
                            bbox.max.z - bbox.min.z,
                        ),
                        min: point(bbox.min),
                        max: point(bbox.max),
                    });
                }
                Err(error) => {
                    self.status = format!("{error:#}");
                    self.error = true;
                }
            }
        }
        self.recolor();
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

    fn workplane_origin(&self) -> DVec3 {
        self.workplane.unwrap_or_default()
    }

    fn set_workplane(&mut self, origin: Option<DVec3>) {
        if self.workplane != origin {
            self.ruler = None;
        }
        self.workplane = origin;
        self.picking_workplane = false;
        self.picking_ruler = false;
        match origin {
            Some(origin) => self.set_status(format!("Workplane Z = {:.3} mm", origin.z)),
            None => self.set_status("Workplane reset to ground"),
        }
    }

    fn toggle_workplane_picker(&mut self) {
        self.picking_workplane = !self.picking_workplane;
        if self.picking_workplane {
            self.pan_mode = false;
            self.align_reference = None;
            self.picking_ruler = false;
            self.set_status("Click a horizontal solid face or empty space for ground");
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
            self.set_status("Click the workplane to place the ruler");
        } else {
            self.set_status("Ruler pick cancelled");
        }
    }

    fn pick_ruler(&mut self, matrix: glam::Mat4, rect: egui::Rect, pointer: egui::Pos2) {
        let origin = self.workplane_origin();
        let vertex = viewport::snap_vertex_on_plane(&self.meshes, matrix, rect, pointer, origin.z);
        let datum = vertex.map(|vertex| vertex.truncate()).or_else(|| {
            let hit = viewport::ray(matrix, rect, pointer);
            viewport::plane(hit, origin.z as f32).map(|point| {
                let origin = origin.truncate();
                origin + ((point.as_dvec3().truncate() - origin) / self.snap).round() * self.snap
            })
        });
        if let Some(datum) = datum {
            self.ruler = Some(datum);
            self.picking_ruler = false;
            self.set_status("Ruler set · X and Y offsets appear in Selection");
        } else {
            self.fail(anyhow::anyhow!("Point the camera toward the workplane"));
        }
    }

    fn pick_workplane(&mut self, ray: (Vec3, Vec3)) {
        match viewport::pick_surface(&self.meshes, ray) {
            Some(hit) => {
                if let Some(origin) = hit
                    .horizontal_origin
                    .filter(|_| !self.scene.objects[hit.index].hole)
                {
                    self.set_workplane(Some(origin));
                } else {
                    self.fail(anyhow::anyhow!("Choose a horizontal solid face"));
                }
            }
            None => self.set_workplane(None),
        }
    }

    fn place_primitive(&mut self, primitive: Primitive, position: DVec3) {
        if position
            .to_array()
            .iter()
            .all(|coordinate| coordinate.abs() <= 1e6)
        {
            self.add(primitive.object(position.to_array()));
        } else {
            self.fail(anyhow::anyhow!("Shape is outside the work area"));
        }
    }

    fn add_primitive(&mut self, primitive: Primitive) {
        if let Some(origin) = self.workplane {
            self.place_primitive(primitive, origin);
            return;
        }
        let x = self
            .meshes
            .iter()
            .map(|mesh| mesh.max.x as f64 + 14.)
            .reduce(f64::max)
            .unwrap_or(0.);
        self.add(primitive.object([x, 0., 0.]));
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
        let heights: Vec<_> = self
            .meshes
            .iter()
            .filter(|mesh| self.selection.contains(&mesh.index))
            .map(|mesh| (mesh.index, mesh.bottom_z))
            .collect();
        if let Some(bottom) = heights.iter().map(|(_, z)| *z).reduce(f64::min) {
            let offset = self.workplane_origin().z - bottom;
            if heights
                .iter()
                .any(|&(index, _)| (self.scene.objects[index].position[2] + offset).abs() > 1e6)
            {
                self.fail(anyhow::anyhow!("Dropped shape is outside the work area"));
                return;
            }
            self.change(|app| {
                for (i, _) in heights {
                    app.scene.objects[i].position[2] += offset;
                }
            });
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
        if editing_text(ctx) {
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
            self.change(|app| {
                for &i in &app.selection {
                    for (axis, delta) in offset.into_iter().enumerate() {
                        app.scene.objects[i].position[axis] +=
                            f64::from(delta) * app.snap * if shift { 10. } else { 1. };
                    }
                }
            });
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
                    ui.horizontal(|ui| {
                        for (label, primitive) in
                            [("Box", Primitive::Box), ("Cylinder", Primitive::Cylinder)]
                        {
                            let response = ui.add_sized(
                                [100., 40.],
                                egui::Button::new(label).sense(egui::Sense::click_and_drag()),
                            );
                            response.dnd_set_drag_payload(primitive);
                            if response.clicked() {
                                self.add_primitive(primitive);
                            }
                            response.on_hover_text("Drag to the workplane or click to add");
                        }
                    });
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
        let object = &mut self.scene.objects[i];
        let (labels, zeros) = match self.ruler {
            Some(datum) => (["X offset", "Y offset", "Lift Z"], [datum.x, datum.y, 0.]),
            None => (["X", "Y", "Lift Z"], [0.; 3]),
        };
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
                for ((axis, value), zero) in labels.into_iter().zip(&mut object.position).zip(zeros)
                {
                    ui.label(axis);
                    let response = ui.add(
                        egui::DragValue::from_get_set(|offset| {
                            if let Some(offset) = offset {
                                *value = offset + zero;
                            }
                            *value - zero
                        })
                        .speed(0.25)
                        .range((-1e6 - zero)..=(1e6 - zero))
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
        let over_vertical_handle = handles.as_ref().is_some_and(|(_, handles)| {
            handles.iter().any(|&(control, pos)| {
                matches!(control, Handle::Lift | Handle::Height)
                    && hover.is_some_and(|pointer| pointer.distance(pos) <= control.radius())
            })
        });
        if response.hovered() && over_vertical_handle && !grab {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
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
            } else if !over_vertical_handle {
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
            if let Some((index, handles)) = handles
                && let Some((control, _)) = handles
                    .into_iter()
                    .find(|&(control, point)| point.distance(pointer) <= control.radius())
            {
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
                        bottom_z: mesh.bottom_z,
                        height: mesh.dimensions.z,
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
                            z: self.scene.objects[index].position[2] as f32,
                        },
                    });
                }
            }
        }
        let vertical_handle_released = response.drag_stopped_by(PointerButton::Primary)
            && matches!(
                self.drag.as_ref().map(|drag| &drag.gesture),
                Some(Gesture::Handle {
                    control: Handle::Lift | Handle::Height,
                    ..
                })
            );
        if (response.dragged_by(PointerButton::Primary) || vertical_handle_released)
            && let Some(pointer) = hover
        {
            self.update_drag(pointer, matrix, rect);
        }
        if response.drag_stopped_by(PointerButton::Primary)
            && let Some(drag) = self.drag.take()
        {
            self.checkpoint(drag.scene);
        }
        let origin = self.workplane_origin();
        if let Some(primitive) = response.dnd_release_payload::<Primitive>()
            && let Some(point) =
                hover.and_then(|pointer| viewport::plane(hit(pointer), origin.z as f32))
        {
            let snap = |value: f32, origin: f64| {
                origin + ((f64::from(value) - origin) / self.snap).round() * self.snap
            };
            self.place_primitive(
                *primitive,
                DVec3::new(snap(point.x, origin.x), snap(point.y, origin.y), origin.z),
            );
        }

        ui.painter().rect_filled(rect, 0., BACKGROUND);
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            viewport::Viewport {
                matrix,
                workplane: self.workplane,
                vertices: Arc::clone(&self.vertices),
            },
        ));
        self.selection_guides(ui, matrix, rect);
        if let Some(datum) = self.ruler
            && let Some(point) = viewport::project(matrix, rect, datum.extend(origin.z).as_vec3())
        {
            let painter = ui.painter().with_clip_rect(rect);
            painter.circle_filled(point, 4., RULER);
            painter.circle_stroke(point, 10., egui::Stroke::new(1.5_f32, RULER));
            painter.text(
                point + egui::vec2(12., -8.),
                egui::Align2::LEFT_BOTTOM,
                "0, 0",
                egui::FontId::proportional(13.),
                RULER,
            );
        }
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
                        .on_hover_text("Pick a horizontal face · W")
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
                        .on_hover_text("Place a ruler datum · R")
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
        let center = (mesh.min + mesh.max) * 0.5;
        let top = Vec3::new(center.x, center.y, mesh.max.z);
        let mut handles = Vec::new();
        if let Some(top) = viewport::project(matrix, rect, top) {
            handles.push((Handle::Lift, top - egui::vec2(0., 31.)));
            if mesh.dimensions.z > 0. {
                handles.push((Handle::Height, top + egui::vec2(32., 0.)));
            }
        }
        let mut world_handles = vec![(
            Handle::Turn,
            Vec3::new(mesh.min.x - 6., mesh.max.y + 6., mesh.min.z),
        )];
        let object = &self.scene.objects[index];
        if object.can_resize_footprint() {
            world_handles.push((
                Handle::Footprint,
                Vec3::new(mesh.max.x, mesh.min.y, mesh.min.z),
            ));
        }
        handles.extend(world_handles.into_iter().filter_map(|(handle, point)| {
            viewport::project(matrix, rect, point).map(|pos| (handle, pos))
        }));
        Some((index, handles))
    }

    fn update_drag(&mut self, pointer: egui::Pos2, matrix: glam::Mat4, rect: egui::Rect) {
        let Some(drag) = &self.drag else {
            return;
        };
        let ray = |p| viewport::ray(matrix, rect, p);
        let plane_delta =
            |z| Some(viewport::plane(ray(pointer), z)? - viewport::plane(ray(drag.start), z)?);
        let snap = |value: f64| (value / self.snap).round() * self.snap;
        let mut changed = false;
        match drag.gesture {
            Gesture::Move { z } => {
                let Some(delta) = plane_delta(z) else {
                    return;
                };
                for &index in &self.selection {
                    for (axis, value) in delta.to_array().into_iter().take(2).enumerate() {
                        let next = (drag.scene.objects[index].position[axis]
                            + snap(f64::from(value)))
                        .clamp(-1e6, 1e6);
                        changed |= next != self.scene.objects[index].position[axis];
                        self.scene.objects[index].position[axis] = next;
                    }
                }
            }
            Gesture::Handle {
                index,
                control,
                bottom_z,
                height,
            } => {
                let mut next = drag.scene.objects[index].clone();
                let pivot = Vec3::from_array(next.position.map(|p| p as f32));
                match control {
                    Handle::Footprint => {
                        let Some(delta) = plane_delta(pivot.z) else {
                            return;
                        };
                        let size = next.dimensions_mut().expect("primitive footprint");
                        size[0] = (size[0] + snap(f64::from(2. * delta.x))).clamp(0.1, 10000.);
                        size[1] = (size[1] - snap(f64::from(2. * delta.y))).clamp(0.1, 10000.);
                    }
                    Handle::Lift => {
                        let delta = snap(f64::from(
                            (drag.start.y - pointer.y) * self.camera.units_per_point(rect.height()),
                        ));
                        next.position[2] = (next.position[2] + delta).clamp(-1e6, 1e6);
                    }
                    Handle::Height => {
                        let delta = snap(f64::from(
                            (drag.start.y - pointer.y) * self.camera.units_per_point(rect.height()),
                        ));
                        let target =
                            (height + delta).clamp(0.1_f64.min(height), 10_000_f64.max(height));
                        if let Err(error) = next.resize_height(bottom_z, height, target) {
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
            let [x0, y0, z0] = mesh.min.to_array();
            let [x1, y1, z1] = mesh.max.to_array();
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
            if self.single() == Some(mesh.index) {
                draw_dimensions(&painter, rect, points, mesh.dimensions);
            }
        }
        if let Some((index, handles)) = self.handles(matrix, rect) {
            let Some(mesh) = self.meshes.iter().find(|mesh| mesh.index == index) else {
                return;
            };
            let hovering = ui.input(|input| input.pointer.hover_pos());
            for (control, p) in handles {
                match control {
                    Handle::Footprint => {
                        painter.rect_filled(
                            egui::Rect::from_center_size(p, egui::vec2(8., 8.)),
                            1.,
                            ACCENT,
                        );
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
                                &format!(
                                    "Lift {:.2} mm",
                                    mesh.bottom_z - self.workplane_origin().z
                                ),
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

fn draw_dimensions(
    painter: &egui::Painter,
    rect: egui::Rect,
    points: [Option<egui::Pos2>; 8],
    dimensions: DVec3,
) {
    let stroke = egui::Stroke::new(1_f32, RULER);
    let axes: [&[(usize, usize)]; 3] = [
        &[(0, 1), (3, 2)],
        &[(0, 3), (1, 2)],
        &[(0, 4), (1, 5), (2, 6), (3, 7)],
    ];
    let center = points[0].zip(points[6]).map(|(a, b)| a.lerp(b, 0.5));
    let mut placed = Vec::<egui::Pos2>::new();
    let mut fallback = Vec::new();
    for (axis, edges) in axes.into_iter().enumerate() {
        let label = format!("{} {:.2} mm", ["W", "D", "H"][axis], dimensions[axis]);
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
            fallback.push(label);
            continue;
        };
        let direction = end - start;
        if direction.length_sq() < 18_f32.powi(2) {
            fallback.push(label);
            continue;
        }
        let mut normal = direction.normalized().rot90();
        if normal.dot(start.lerp(end, 0.5) - center) < 0. {
            normal = -normal;
        }
        let a = start + normal * 19.;
        let b = end + normal * 19.;
        let position = a.lerp(b, 0.5);
        if !rect.shrink2(egui::vec2(44., 12.)).contains(position)
            || placed
                .iter()
                .any(|p| (p.x - position.x).abs() < 84. && (p.y - position.y).abs() < 22.)
        {
            fallback.push(label);
            continue;
        }
        painter.line_segment([start, a + normal * 4.], stroke);
        painter.line_segment([end, b + normal * 4.], stroke);
        painter.line_segment([a, b], stroke);
        measurement_label(painter, position, &label);
        placed.push(position);
    }
    for (row, label) in fallback.into_iter().enumerate() {
        measurement_label(
            painter,
            rect.left_bottom() + egui::vec2(59., -17. - row as f32 * 23.),
            &label,
        );
    }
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
    fn corner_resize_updates_only_footprint_and_can_be_undone() {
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
        let corner = Vec3::new(mesh.max.x, mesh.min.y, mesh.min.z);
        let matrix = editor.camera.matrix(rect);
        let start = viewport::project(matrix, rect, corner).unwrap();
        let end = viewport::project(matrix, rect, corner + Vec3::new(3., -2., 0.)).unwrap();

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
        frame(vec![egui::Event::PointerMoved(start), mouse(start, true)]);
        frame(vec![egui::Event::PointerMoved(end)]);
        frame(vec![mouse(end, false)]);
        assert_eq!(editor.meshes[0].dimensions, DVec3::new(29., 28., 25.));
        assert_eq!(editor.scene.objects[0].position, [3., 4., 5.]);
        editor.undo(false);
        assert_eq!(editor.scene, initial);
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
        editor.set_workplane(Some(DVec3::new(0.25, 0.25, 10.1)));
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
        assert_eq!(editor.ruler, Some(corner.truncate()));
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
        editor.pick_workplane((Vec3::new(4., -50., 5.), Vec3::Y));
        assert!(editor.picking_workplane);
        assert!(editor.workplane.is_none());
        editor.pick_workplane((Vec3::new(4., -2., 30.), -Vec3::Z));
        assert!(!editor.picking_workplane);
        assert_eq!(editor.workplane_origin(), DVec3::new(4., -2., height));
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
