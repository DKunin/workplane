use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

use eframe::{
    egui::{self, Color32, Key, PointerButton, RichText},
    egui_wgpu,
};
use glam::Vec3;
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

use crate::{
    model::{self, Object, Scene, Shape},
    viewport::{self, Camera, DisplayMesh, Meshes, Vertex},
};

const BACKGROUND: Color32 = Color32::from_rgb(25, 34, 41);
const ACCENT: Color32 = Color32::from_rgb(113, 227, 193);
const HISTORY: usize = 60;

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

#[derive(Clone, Copy)]
enum Handle {
    Footprint,
    Height,
    Lift,
    Turn,
}

enum Gesture {
    Move { z: f32 },
    Handle { index: usize, control: Handle },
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
    undo: Vec<Scene>,
    redo: Vec<Scene>,
    camera: Camera,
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
    pub fn new(cc: &eframe::CreationContext<'_>, path: Option<PathBuf>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(31, 40, 47);
        visuals.selection.bg_fill = Color32::from_rgb(46, 83, 78);
        cc.egui_ctx.set_visuals(visuals);
        cc.egui_ctx.style_mut(|style| {
            style.spacing.item_spacing = egui::vec2(8., 7.);
            style.spacing.button_padding = egui::vec2(10., 5.);
        });
        let mut app = Self {
            scene: Scene::default(),
            saved: Scene::default(),
            path: None,
            selection: BTreeSet::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            camera: Camera::default(),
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
        change(self);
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

    fn add_primitive(&mut self, primitive: Primitive) {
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
            .map(|mesh| (mesh.index, f64::from(mesh.min.z)))
            .collect();
        if let Some(bottom) = heights.iter().map(|(_, z)| *z).reduce(f64::min) {
            self.change(|app| {
                for (i, _) in heights {
                    app.scene.objects[i].position[2] -= bottom;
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
        self.undo.clear();
        self.redo.clear();
        self.camera = Camera::default();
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
        let text_editing = ctx
            .memory(|m| m.focused())
            .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some());
        if text_editing {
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
            self.select(None, false);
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
                for (axis, value) in ["X", "Y", "Lift Z"].into_iter().zip(&mut object.position) {
                    ui.label(axis);
                    edit(
                        ui.add(
                            egui::DragValue::new(value)
                                .speed(0.25)
                                .range(-1e6..=1e6)
                                .suffix(" mm"),
                        ),
                    );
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
        let delta = ctx.input(|i| i.pointer.delta());
        let hover = ctx.input(|i| i.pointer.interact_pos());
        if response.dragged_by(PointerButton::Secondary) {
            self.camera.yaw -= delta.x * 0.008;
            self.camera.pitch = (self.camera.pitch + delta.y * 0.008).clamp(0.04, 1.565);
        }
        if response.dragged_by(PointerButton::Middle) {
            let right = Vec3::new(-self.camera.yaw.sin(), self.camera.yaw.cos(), 0.);
            let forward = Vec3::new(self.camera.yaw.cos(), self.camera.yaw.sin(), 0.);
            self.camera.target += (-right * delta.x - forward * delta.y) * self.camera.distance
                / rect.height().max(1.);
        }
        if response.hovered() {
            let zoom = ctx.input(|i| i.smooth_scroll_delta.y);
            self.camera.distance = (self.camera.distance * (-zoom * 0.0025).exp()).clamp(5., 1e6);
        }
        let matrix = self.camera.matrix(rect);
        let hit = |p| viewport::ray(matrix, rect, p);
        let extend = ctx.input(|i| i.modifiers.shift);
        if response.clicked_by(PointerButton::Primary)
            && let Some(pointer) = hover
        {
            self.select(viewport::pick(&self.meshes, hit(pointer)), extend);
        }
        let handles = self.handles();
        if response.drag_started_by(PointerButton::Primary)
            && let Some(pointer) = ctx.input(|i| i.pointer.press_origin())
        {
            if let Some((index, handles)) = handles
                && let Some((control, _)) = handles.into_iter().find(|&(_, point)| {
                    viewport::project(matrix, rect, point)
                        .is_some_and(|p| p.distance(pointer) <= 9.)
                })
            {
                self.drag = Some(Drag {
                    start: pointer,
                    scene: self.scene.clone(),
                    gesture: Gesture::Handle { index, control },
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
        if response.dragged_by(PointerButton::Primary)
            && let Some(pointer) = hover
        {
            self.update_drag(pointer, matrix, rect);
        }
        if response.drag_stopped_by(PointerButton::Primary)
            && let Some(drag) = self.drag.take()
        {
            self.checkpoint(drag.scene);
        }
        if let Some(primitive) = response.dnd_release_payload::<Primitive>()
            && let Some(point) = hover.and_then(|pointer| viewport::plane(hit(pointer), 0.))
        {
            let snap = |value: f32| (f64::from(value) / self.snap).round() * self.snap;
            self.add(primitive.object([snap(point.x), snap(point.y), 0.]));
        }

        ui.painter().rect_filled(rect, 0., BACKGROUND);
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            viewport::Viewport {
                matrix,
                vertices: Arc::clone(&self.vertices),
            },
        ));
        self.selection_guides(ui, matrix, rect);
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                rect.min + egui::vec2(14., 14.),
                egui::vec2(190., 32.),
            )),
            |ui| {
                ui.horizontal(|ui| {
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
                });
            },
        );
    }

    fn handles(&self) -> Option<(usize, Vec<(Handle, Vec3)>)> {
        let index = self.single()?;
        let mesh = self.meshes.iter().find(|m| m.index == index)?;
        let center = (mesh.min + mesh.max) * 0.5;
        let mut handles = vec![
            (Handle::Lift, Vec3::new(center.x, center.y, mesh.max.z + 5.)),
            (
                Handle::Turn,
                Vec3::new(mesh.min.x - 6., mesh.max.y + 6., mesh.min.z),
            ),
        ];
        let object = &self.scene.objects[index];
        if matches!(object.shape, Shape::Box { .. } | Shape::Cylinder { .. })
            && object.rotation == [0.; 3]
        {
            handles.push((
                Handle::Footprint,
                Vec3::new(mesh.max.x, mesh.min.y, mesh.min.z),
            ));
            handles.push((Handle::Height, Vec3::new(center.x, center.y, mesh.max.z)));
        }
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
            Gesture::Handle { index, control } => {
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
                    Handle::Height | Handle::Lift => {
                        let (Some(a), Some(b)) = (
                            viewport::project(matrix, rect, pivot),
                            viewport::project(matrix, rect, pivot + Vec3::Z),
                        ) else {
                            return;
                        };
                        let vertical = b - a;
                        if vertical.length_sq() < 0.002 {
                            return;
                        }
                        let delta = snap(f64::from(
                            (pointer - drag.start).dot(vertical) / vertical.length_sq(),
                        ));
                        if matches!(control, Handle::Height) {
                            let size = next.dimensions_mut().expect("primitive height");
                            size[2] = (size[2] + delta).clamp(0.1, 10000.);
                        } else {
                            next.position[2] = (next.position[2] + delta).clamp(-1e6, 1e6);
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
                        egui::Stroke::new(1_f32, ACCENT.gamma_multiply(0.55)),
                    );
                }
            }
        }
        if let Some((_, handles)) = self.handles() {
            for (control, point) in handles {
                if let Some(p) = viewport::project(matrix, rect, point) {
                    match control {
                        Handle::Footprint | Handle::Height => {
                            painter.rect_filled(
                                egui::Rect::from_center_size(p, egui::vec2(8., 8.)),
                                1.,
                                ACCENT,
                            );
                        }
                        Handle::Lift => {
                            painter.text(
                                p,
                                egui::Align2::CENTER_CENTER,
                                "▲",
                                egui::FontId::proportional(17.),
                                ACCENT,
                            );
                        }
                        Handle::Turn => {
                            painter.circle_stroke(p, 5., egui::Stroke::new(1.5_f32, ACCENT));
                        }
                    }
                }
            }
        }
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
                ui.weak("Right-drag orbit · Middle-drag pan · Scroll zoom · Shift-click select");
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
