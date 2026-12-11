use std::{ops::RangeInclusive, sync::Arc};

use anyhow::{Context, Result};
use eframe::egui;
use glam::DVec2;
use rfd::FileDialog;

use crate::{
    dice::{
        AdditionalSvg, CRYSTAL_BODY_RANGE, CRYSTAL_POINT_RANGE, Die, FaceEditFrame, FacePreview,
        FaceSvgMode, Indicator, Kind, Mark,
    },
    lettering::{CustomFont, TextFont},
    model::Shape,
    svg,
};

pub struct DiceDialog {
    pub items: Vec<(usize, Die)>,
    original: Vec<(usize, Die)>,
    confirm_close: bool,
    face: usize,
    pub preview: bool,
    pub preview_error: Option<String>,
    error: Option<String>,
    face_preview: Option<(usize, Die, FacePreview)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Stay,
    Cancel,
    Apply,
    GenerateBlank,
}

impl DiceDialog {
    pub fn new(items: Vec<(usize, Die)>, face: usize) -> Self {
        Self {
            original: items.clone(),
            items,
            confirm_close: false,
            face,
            preview: false,
            preview_error: None,
            error: None,
            face_preview: None,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, fonts: &[Arc<CustomFont>]) -> Action {
        let mut action = Action::Stay;
        let id = egui::Id::new("dice_dialog");
        let mut modal = egui::Modal::new(id);
        if self.preview {
            modal = modal
                .area(
                    egui::Modal::default_area(id)
                        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-8., 48.)),
                )
                .backdrop_color(egui::Color32::TRANSPARENT);
        }
        let response = modal.show(ctx, |ui| {
            let side_by_side =
                !self.confirm_close && self.items.len() == 1 && ctx.screen_rect().width() >= 710.;
            ui.set_width(if side_by_side { 654. } else { 385. });
            if self.confirm_close {
                ui.heading("Save die changes?");
                ui.label("Apply these changes to the design?");
                ui.horizontal(|ui| {
                    if ui.button("Keep editing").clicked() {
                        self.confirm_close = false;
                    }
                    if ui.button("Discard").clicked() {
                        action = Action::Cancel;
                    }
                    if ui.button("Apply changes").clicked() {
                        self.confirm_close = false;
                        action = self.apply();
                    }
                });
                return;
            }
            let single = self.items.len() == 1;
            ui.heading(if single {
                format!("Edit die · {}", self.items[0].1.kind.name())
            } else {
                format!("Edit {} dice", self.items.len())
            });
            egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 150.).max(200.))
                .show(ui, |ui| {
                    ui.checkbox(&mut self.preview, "Live preview");
                    let shared = if side_by_side {
                        ui.columns(2, |columns| {
                            self.die_controls(&mut columns[0], fonts, &mut action);
                            shared_svg_fields(&mut columns[1], &mut self.items[0].1.shared_svg)
                        })
                    } else {
                        self.die_controls(ui, fonts, &mut action);
                        if single {
                            ui.separator();
                            shared_svg_fields(ui, &mut self.items[0].1.shared_svg)
                        } else {
                            Ok(false)
                        }
                    };
                    match shared {
                        Ok(true) => self.error = None,
                        Err(error) => self.error = Some(format!("{error:#}")),
                        Ok(false) => {}
                    }
                    if single {
                        ui.separator();
                        let die = &mut self.items[0].1;
                        let label = |index: usize| match die.kind {
                            Kind::D3 => format!("Face {} · Mark {}", index % 3 + 1, index / 3 + 1),
                            Kind::D4 => {
                                format!("Face {} · Corner {}", index % 4 + 1, index / 4 + 1)
                            }
                            _ => format!("Face {}", index + 1),
                        };
                        egui::ComboBox::from_id_salt("die_face")
                            .selected_text(label(self.face))
                            .show_ui(ui, |ui| {
                                for index in 0..die.faces.len() {
                                    ui.selectable_value(&mut self.face, index, label(index));
                                }
                            });
                        let before = die.faces[self.face].clone();
                        let frame = die.face_edit_frame(self.face);
                        let result = if side_by_side {
                            ui.columns(2, |columns| {
                                let first =
                                    primary_fields(&mut columns[0], die, self.face, frame, fonts);
                                let second = additional_fields(
                                    &mut columns[1],
                                    die,
                                    self.face,
                                    frame,
                                    &mut self.face_preview,
                                );
                                first.and(second)
                            })
                        } else {
                            let first = primary_fields(ui, die, self.face, frame, fonts);
                            ui.separator();
                            let second = additional_fields(
                                ui,
                                die,
                                self.face,
                                frame,
                                &mut self.face_preview,
                            );
                            first.and(second)
                        };
                        match result {
                            Err(error) => self.error = Some(format!("{error:#}")),
                            Ok(changed) if changed || before != die.faces[self.face] => {
                                self.error = None;
                            }
                            Ok(_) => {}
                        }
                    }
                });
            if let Some(error) = self.error.as_ref().or(self.preview_error.as_ref()) {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    action = Action::Cancel;
                }
                if ui.button("Apply").clicked() {
                    action = self.apply();
                }
            });
        });
        if action != Action::Stay {
            return action;
        }
        if response.backdrop_response.clicked() && response.any_popup_open {
            return Action::Stay;
        }
        if response.should_close() {
            if self.confirm_close {
                self.confirm_close = false;
            } else if self.preview
                && self.items != self.original
                && response.backdrop_response.clicked()
            {
                self.confirm_close = true;
            } else {
                return Action::Cancel;
            }
            ctx.request_repaint();
        }
        Action::Stay
    }

    fn apply(&mut self) -> Action {
        match self.validate() {
            Ok(()) => Action::Apply,
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                Action::Stay
            }
        }
    }

    pub fn set_blank_result(&mut self, result: Result<()>) {
        self.error = result.err().map(|error| format!("{error:#}"));
    }

    fn die_controls(&mut self, ui: &mut egui::Ui, fonts: &[Arc<CustomFont>], action: &mut Action) {
        self.settings(ui, fonts);
        ui.horizontal(|ui| {
            if ui
                .button("Auto-number")
                .on_hover_text("Use RPG layouts. D10 and D00 numbers point toward a tip.")
                .clicked()
            {
                for (_, die) in &mut self.items {
                    die.number_faces();
                }
                self.error = None;
            }
            if self.items.len() == 1 && ui.button("Generate Blank").clicked() {
                *action = Action::GenerateBlank;
            }
        });
    }

    fn settings(&mut self, ui: &mut egui::Ui, fonts: &[Arc<CustomFont>]) {
        egui::Grid::new("dice_settings")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label("Size").on_hover_text(
                    "D6 edge length · D10/D00 long edge · D20 distance between opposite faces",
                );
                shared_value(ui, &mut self.items, |die| &mut die.size, 4. ..=150., " mm");
                let min_size = self
                    .items
                    .iter()
                    .map(|(_, die)| die.size)
                    .reduce(f64::min)
                    .unwrap();
                if self
                    .items
                    .iter()
                    .all(|(_, die)| die.kind == Kind::D4Crystal)
                {
                    ui.label("Body length")
                        .on_hover_text("Straight section as a multiple of die size.");
                    shared_value(
                        ui,
                        &mut self.items,
                        |die| &mut die.crystal_body_length,
                        CRYSTAL_BODY_RANGE,
                        "×",
                    );
                    ui.label("Point length")
                        .on_hover_text("Each tip as a multiple of die size.");
                    shared_value(
                        ui,
                        &mut self.items,
                        |die| &mut die.crystal_point_length,
                        CRYSTAL_POINT_RANGE,
                        "×",
                    );
                }
                if self
                    .items
                    .iter()
                    .all(|(_, die)| die.kind.has_length_modifier())
                {
                    ui.label("Length modifier").on_hover_text(
                        "A larger value lengthens the tips while keeping the long edge fixed.",
                    );
                    let value = self.items[0].1.length_modifier();
                    let mixed = self
                        .items
                        .iter()
                        .any(|(_, die)| die.length_modifier() != value);
                    if let Some(value) = shared_drag(
                        ui,
                        value,
                        mixed,
                        Die::length_modifier_range(min_size),
                        " mm²",
                    ) {
                        for (_, die) in &mut self.items {
                            die.length_modifier = Some(value);
                        }
                    }
                }
                ui.label("Edge rounding");
                shared_value(
                    ui,
                    &mut self.items,
                    |die| &mut die.rounding,
                    0. ..=min_size * 0.15,
                    " mm",
                );
                ui.label("Mark size");
                shared_value(
                    ui,
                    &mut self.items,
                    |die| &mut die.mark_size,
                    5. ..=100.,
                    " %",
                );
                ui.label("Mark depth / height");
                shared_value(
                    ui,
                    &mut self.items,
                    |die| &mut die.depth,
                    0.1..=min_size * 0.2,
                    " mm",
                );
                ui.label("Font for all text faces");
                let first = &self.items[0].1.font;
                let mixed = self.items.iter().any(|(_, die)| &die.font != first);
                let mut selected = None;
                egui::ComboBox::from_id_salt("die_font")
                    .selected_text(if mixed { "Mixed" } else { first.name() })
                    .show_ui(ui, |ui| {
                        for font in font_choices(fonts, Some(first)) {
                            if ui
                                .selectable_label(!mixed && &font == first, font.name())
                                .clicked()
                            {
                                selected = Some(font);
                            }
                        }
                    })
                    .response
                    .on_hover_text(
                        "Choosing a font updates all text faces and clears their font overrides.",
                    );
                if let Some(font) = selected {
                    for (_, die) in &mut self.items {
                        die.set_font(font.clone());
                    }
                }
                ui.end_row();
                if self
                    .items
                    .iter()
                    .any(|(_, die)| die.faces.iter().any(|face| disambiguates(&face.mark)))
                {
                    ui.label("6 / 9 marks");
                    let mut selected = None;
                    egui::ComboBox::from_id_salt("die_indicators")
                        .selected_text("Set all…")
                        .show_ui(ui, |ui| {
                            for (kind, label) in INDICATORS {
                                if ui.selectable_label(false, label).clicked() {
                                    selected = Some(kind);
                                }
                            }
                        });
                    if let Some(kind) = selected {
                        for (_, die) in &mut self.items {
                            for face in die
                                .faces
                                .iter_mut()
                                .filter(|face| disambiguates(&face.mark))
                            {
                                face.orientation.kind = kind;
                            }
                        }
                    }
                    ui.end_row();
                }
                ui.label("Bumpers");
                ui.horizontal(|ui| {
                    for (value, label) in [(false, "Off"), (true, "On")] {
                        if ui
                            .selectable_label(
                                self.items.iter().all(|(_, die)| die.bumpers == value),
                                label,
                            )
                            .clicked()
                        {
                            for (_, die) in &mut self.items {
                                die.bumpers = value;
                            }
                        }
                    }
                });
                ui.end_row();
                if self.items.iter().any(|(_, die)| die.bumpers) {
                    ui.label("Bumper width");
                    shared_value(
                        ui,
                        &mut self.items,
                        |die| &mut die.bumper_width,
                        0.1..=min_size * 0.25,
                        " mm",
                    );
                    if self
                        .items
                        .iter()
                        .any(|(_, die)| die.bumpers && die.rounding > 0.)
                    {
                        ui.weak("Bumpers appear on sharp edges only.");
                        ui.end_row();
                    }
                }
            });
    }

    fn validate(&self) -> Result<()> {
        for (index, die) in &self.items {
            let body = die
                .solid()
                .with_context(|| format!("{} object {}", die.kind.name(), index + 1))?;
            anyhow::ensure!(
                !body.is_empty() && body.status() == manifold_rust::types::Error::NoError,
                "{} could not be built",
                die.kind.name()
            );
        }
        Ok(())
    }
}

fn shared_value(
    ui: &mut egui::Ui,
    items: &mut [(usize, Die)],
    field: fn(&mut Die) -> &mut f64,
    range: RangeInclusive<f64>,
    suffix: &str,
) {
    let value = *field(&mut items[0].1);
    let mixed = items.iter_mut().any(|(_, die)| *field(die) != value);
    if let Some(value) = shared_drag(ui, value, mixed, range, suffix) {
        for (_, die) in items {
            *field(die) = value;
        }
    }
}

fn shared_drag(
    ui: &mut egui::Ui,
    mut value: f64,
    mixed: bool,
    range: RangeInclusive<f64>,
    suffix: &str,
) -> Option<f64> {
    let changed = ui
        .horizontal(|ui| {
            let changed = ui
                .add(
                    egui::DragValue::new(&mut value)
                        .range(range)
                        .clamp_existing_to_range(false)
                        .speed(0.1)
                        .suffix(suffix),
                )
                .changed();
            if mixed {
                ui.weak("Mixed");
            }
            changed
        })
        .inner;
    ui.end_row();
    changed.then_some(value)
}

const INDICATORS: [(Indicator, &str); 3] = [
    (Indicator::None, "None"),
    (Indicator::Dot, "Dot"),
    (Indicator::Underline, "Underline"),
];

fn disambiguates(mark: &Mark) -> bool {
    matches!(mark, Mark::Text(number) if number == "6" || number == "9")
}

fn font_choices(fonts: &[Arc<CustomFont>], current: Option<&TextFont>) -> Vec<TextFont> {
    let mut choices: Vec<_> = TextFont::ALL
        .into_iter()
        .chain(fonts.iter().map(|font| TextFont::Custom(Arc::clone(font))))
        .collect();
    if let Some(font) = current
        && !choices.contains(font)
    {
        choices.push(font.clone());
    }
    choices
}

fn primary_fields(
    ui: &mut egui::Ui,
    die: &mut Die,
    index: usize,
    frame: FaceEditFrame,
    fonts: &[Arc<CustomFont>],
) -> Result<()> {
    let has_additional = die.face_has_additional_svg(index);
    let result = face_fields(ui, die, index, frame, has_additional, fonts);
    let mut bumper = die.faces[index].bumper;
    if ui
        .checkbox(&mut bumper, "Bumper around this face")
        .on_hover_text("A shared edge stays raised if either adjoining face has a bumper.")
        .changed()
    {
        die.set_face_bumper(index, bumper);
    }
    result
}

fn load_face_svg() -> Result<Option<AdditionalSvg>> {
    let Some(path) = FileDialog::new()
        .add_filter("SVG vector drawing", &["svg"])
        .pick_file()
    else {
        return Ok(None);
    };
    let art = svg::Svg::open(&path).context("Could not load face artwork")?;
    let [width, depth] = art.dimensions(100.);
    let shape = art.object(&svg::Settings {
        height: 1.,
        center_on_art: true,
        scale_percent: (2500. / width.max(depth)).clamp(0.001, 100_000.),
        ..Default::default()
    })?;
    let Shape::Mesh(mesh) = shape.shape else {
        anyhow::bail!("Face artwork could not be converted to a mesh");
    };
    Ok(Some(AdditionalSvg::new(shape.name, mesh)))
}

fn shared_svg_fields(ui: &mut egui::Ui, artwork: &mut Option<AdditionalSvg>) -> Result<bool> {
    ui.heading("SVG for all faces");
    let before = artwork.clone();
    ui.push_id("shared_svg", |ui| {
        svg_fields(ui, artwork, FaceEditFrame { degrees: 0. }, true)
    })
    .inner?;
    Ok(*artwork != before)
}

fn svg_fields(
    ui: &mut egui::Ui,
    artwork: &mut Option<AdditionalSvg>,
    frame: FaceEditFrame,
    removable: bool,
) -> Result<bool> {
    let mut load = false;
    let mut remove = false;
    ui.horizontal(|ui| {
        if let Some(artwork) = artwork {
            let name = format!("{}.svg", artwork.name);
            let button_width = if removable { 150. } else { 82. };
            let filename_width = (ui.available_width() - button_width).max(60.);
            ui.add_sized([filename_width, 0.], egui::Label::new(&name).truncate())
                .on_hover_text(&name);
            load = ui.button("Replace…").clicked();
            remove = removable && ui.button("Remove").clicked();
        } else {
            load = ui.button("Load SVG…").clicked();
        }
    });
    let import = if load { load_face_svg() } else { Ok(None) };
    if remove {
        *artwork = None;
    }
    let result = import.map(|replacement| {
        let Some(mut replacement) = replacement else {
            return false;
        };
        if let Some(previous) = artwork {
            previous.name = replacement.name;
            previous.mesh = replacement.mesh;
        } else {
            replacement.degrees = frame.degrees;
            *artwork = Some(replacement);
        }
        true
    });
    if let Some(artwork) = artwork {
        egui::Grid::new("additional_svg_transform")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label("Scale");
                svg_scale_field(ui, &mut artwork.scale);
                ui.end_row();
                ui.label("Rotation");
                face_rotation_field(ui, &mut artwork.degrees, frame.degrees);
                ui.end_row();
            });
        let mut offset = frame.to_editor(artwork.offset.into()).to_array();
        let mut changed = false;
        ui.columns(2, |columns| {
            for ((column, axis), value) in columns
                .iter_mut()
                .zip(["X offset", "Y offset"])
                .zip(&mut offset)
            {
                column.label(axis);
                changed |= column.add(face_offset_drag(value, 600.)).changed();
            }
        });
        if changed {
            artwork.offset = frame.to_model(offset.into()).to_array();
        }
    }
    result
}

fn additional_fields(
    ui: &mut egui::Ui,
    die: &mut Die,
    index: usize,
    frame: FaceEditFrame,
    cache: &mut Option<(usize, Die, FacePreview)>,
) -> Result<bool> {
    ui.heading("Additional SVG");
    let previous_mode = die.face_svg_mode(index);
    let mut mode = previous_mode;
    ui.horizontal(|ui| {
        ui.selectable_value(&mut mode, FaceSvgMode::UseShared, "Use shared");
        ui.selectable_value(&mut mode, FaceSvgMode::Override, "Override");
        ui.selectable_value(&mut mode, FaceSvgMode::Hide, "Hide");
    });
    let mut changed = mode != previous_mode;
    if changed {
        die.set_face_svg_mode(index, mode);
    }
    let override_index = die.face_svg_override_index(index);
    let result = ui
        .push_id("face_svg", |ui| match mode {
            FaceSvgMode::UseShared => {
                if let Some(shared) = &die.shared_svg {
                    let name = format!("{}.svg", shared.name);
                    ui.add(egui::Label::new(&name).truncate())
                        .on_hover_text(&name);
                    Ok(false)
                } else if override_index.is_none() {
                    let mut artwork = None;
                    let result = svg_fields(ui, &mut artwork, frame, false);
                    if artwork.is_some() {
                        die.set_face_svg_mode(index, FaceSvgMode::Override);
                        die.faces[index].additional_svg = artwork;
                        changed = true;
                    }
                    result
                } else {
                    Ok(false)
                }
            }
            FaceSvgMode::Override => {
                let artwork = &mut die.faces[override_index.unwrap_or(index)].additional_svg;
                let before = artwork.clone();
                let result = svg_fields(ui, artwork, frame, false);
                changed |= *artwork != before;
                result
            }
            FaceSvgMode::Hide => Ok(false),
        })
        .inner;
    let imported = matches!(result, Ok(true));
    ui.label("Face preview");
    let entering_face = cache.as_ref().is_none_or(|(face, _, _)| *face != index);
    if cache
        .as_ref()
        .is_none_or(|(face, previous, _)| *face != index || previous != die)
    {
        *cache = Some((index, die.clone(), die.face_preview(index)));
    }
    if let Some((_, _, preview)) = cache {
        draw_face_preview(ui, preview);
        let origin = ui.weak("(0, 0) is the face center");
        if preview.additional_offset.is_some()
            && (imported || entering_face && mode == FaceSvgMode::Override)
        {
            origin.scroll_to_me(Some(egui::Align::BOTTOM));
        }
        if let Some(error) = &preview.error {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        }
    }
    result.map(|_| changed)
}

fn draw_face_preview(ui: &mut egui::Ui, preview: &FacePreview) {
    let (rect, painter) =
        ui.allocate_painter(egui::vec2(ui.available_width(), 196.), egui::Sense::hover());
    let visuals = ui.visuals();
    painter.rect_filled(rect.rect, 5., visuals.extreme_bg_color);
    let area = rect.rect.shrink2(egui::vec2(23., 20.));
    let extent = preview
        .outline
        .iter()
        .fold(DVec2::ZERO, |max, p| max.max(p.abs()));
    let scale = (f64::from(area.width()) / extent.x).min(f64::from(area.height()) / extent.y) * 0.5;
    let point = |p: DVec2| area.center() + egui::vec2((p.x * scale) as f32, (-p.y * scale) as f32);
    painter.add(egui::Shape::convex_polygon(
        preview.outline.iter().copied().map(point).collect(),
        visuals.faint_bg_color,
        visuals.widgets.noninteractive.bg_stroke,
    ));
    let weak = visuals.weak_text_color();
    let axis = egui::Stroke::new(0.8_f32, weak);
    let center = area.center();
    for (line, tip, label, align) in [
        (
            [
                egui::pos2(area.left(), center.y),
                egui::pos2(area.right(), center.y),
            ],
            egui::pos2(area.right() + 4., center.y),
            "X",
            egui::Align2::LEFT_CENTER,
        ),
        (
            [
                egui::pos2(center.x, area.bottom()),
                egui::pos2(center.x, area.top()),
            ],
            egui::pos2(center.x, area.top() - 3.),
            "Y",
            egui::Align2::LEFT_BOTTOM,
        ),
    ] {
        painter.extend(egui::Shape::dashed_line(&line, axis, 3., 4.));
        painter.text(tip, align, label, egui::FontId::monospace(11.), weak);
    }
    let accent = egui::Color32::from_rgb(79, 181, 149);
    if let Some(offset) = preview
        .additional_offset
        .filter(|offset| offset.is_finite())
        && area.contains(point(offset))
    {
        let target = point(offset);
        let guide = egui::Stroke::new(0.8_f32, accent);
        for projection in [
            egui::pos2(center.x, target.y),
            egui::pos2(target.x, center.y),
        ] {
            if projection != target {
                painter.extend(egui::Shape::dashed_line(
                    &[projection, target],
                    guide,
                    3.,
                    3.,
                ));
            }
        }
    }
    let mut mesh = egui::Mesh::default();
    for (triangles, color) in [
        (&preview.primary, visuals.text_color()),
        (&preview.additional, accent),
    ] {
        for triangle in triangles {
            let first = mesh.vertices.len() as u32;
            for p in triangle {
                mesh.colored_vertex(point(*p), color);
            }
            mesh.add_triangle(first, first + 1, first + 2);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn svg_scale_slider(scale: &mut f64) -> egui::Slider<'_> {
    egui::Slider::new(scale, 10. ..=200.)
        .clamping(egui::SliderClamping::Never)
        // The slider track handles dragging. The number beside it is for typing.
        .drag_value_speed(0.)
        .max_decimals(3)
        .custom_parser(|text| {
            text.trim()
                .trim_end_matches('%')
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite() && *value >= 10.)
        })
        .suffix(" %")
}

fn svg_scale_field(ui: &mut egui::Ui, scale: &mut f64) {
    ui.add(svg_scale_slider(scale))
        .on_hover_text("Drag up to 200% or click the number to type a larger value.");
}

fn face_rotation_field(ui: &mut egui::Ui, degrees: &mut f64, initial: f64) {
    let mut relative = (*degrees - initial) % 360.;
    if relative.abs() > 180. {
        relative -= 360. * relative.signum();
    }
    if ui
        .add(
            egui::DragValue::new(&mut relative)
                .range(-180. ..=180.)
                .speed(0.5)
                .suffix("°"),
        )
        .changed()
    {
        *degrees = initial + relative;
    }
}

fn face_offset_drag(value: &mut f64, limit: f64) -> egui::DragValue<'_> {
    egui::DragValue::new(value)
        .range(-limit..=limit)
        .clamp_existing_to_range(false)
        .speed(0.05)
        .suffix(" mm")
}

fn face_fields(
    ui: &mut egui::Ui,
    die: &mut Die,
    index: usize,
    frame: FaceEditFrame,
    has_additional: bool,
    fonts: &[Arc<CustomFont>],
) -> Result<()> {
    let (die_font, die_depth, die_size) = (&die.font, die.depth, die.size);
    let face = &mut die.faces[index];
    let was_blank = matches!(face.mark, Mark::Blank);
    let initial = if face.align_to_tip { 0. } else { frame.degrees };
    let mut import = false;
    ui.horizontal(|ui| {
        if ui
            .selectable_label(matches!(face.mark, Mark::Blank), "Blank")
            .clicked()
        {
            face.mark = Mark::Blank;
        }
        if ui
            .selectable_label(matches!(face.mark, Mark::Text(_)), "Text")
            .clicked()
            && !matches!(face.mark, Mark::Text(_))
        {
            face.mark = Mark::Text(String::new());
        }
        import = ui.button("Load SVG…").clicked();
    });
    if import && let Some(art) = load_face_svg()? {
        face.mark = Mark::Svg {
            name: art.name,
            mesh: art.mesh,
        };
    }
    if was_blank && !matches!(face.mark, Mark::Blank) {
        face.degrees = initial;
    }
    match &mut face.mark {
        Mark::Text(text) => {
            ui.add(
                egui::TextEdit::singleline(text)
                    .hint_text("Number or label")
                    .char_limit(128),
            );
        }
        Mark::Svg { name, .. } => {
            ui.label(name.as_str());
        }
        Mark::Blank => {}
    }
    let has_primary = !matches!(face.mark, Mark::Blank);
    if has_primary || has_additional {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut face.raised, false, "Engraved");
            ui.selectable_value(&mut face.raised, true, "Raised");
        });
        egui::Grid::new("mark_size").num_columns(2).show(ui, |ui| {
            if matches!(face.mark, Mark::Text(_)) {
                ui.label("Face font");
                egui::ComboBox::from_id_salt("face_font")
                    .selected_text(face.font.as_ref().map_or_else(
                        || format!("Die font ({})", die_font.name()),
                        |font| font.name().to_owned(),
                    ))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut face.font, None, "Use die font");
                        for font in font_choices(fonts, face.font.as_ref()) {
                            let name = font.name().to_owned();
                            ui.selectable_value(&mut face.font, Some(font), name);
                        }
                    });
                ui.end_row();
            }
            ui.label("Face depth / height");
            ui.horizontal(|ui| {
                let mut override_depth = face.depth.is_some();
                if ui.checkbox(&mut override_depth, "Override").changed() {
                    face.depth = override_depth.then_some(die_depth);
                }
                if let Some(depth) = &mut face.depth {
                    ui.add(
                        egui::DragValue::new(depth)
                            .range(0.1..=die_size * 0.2)
                            .clamp_existing_to_range(false)
                            .speed(0.05)
                            .suffix(" mm"),
                    );
                } else {
                    ui.weak(format!("{die_depth:.2} mm"));
                }
            });
            ui.end_row();
            if disambiguates(&face.mark) {
                ui.label("6 / 9 mark");
                let mark = &mut face.orientation;
                egui::ComboBox::from_id_salt("face_indicator")
                    .selected_text(
                        INDICATORS
                            .iter()
                            .find(|(kind, _)| *kind == mark.kind)
                            .unwrap()
                            .1,
                    )
                    .show_ui(ui, |ui| {
                        for (kind, name) in INDICATORS {
                            ui.selectable_value(&mut mark.kind, kind, name);
                        }
                    });
                ui.end_row();
                if mark.kind != Indicator::None {
                    ui.label("6 / 9 mark size");
                    ui.add(
                        egui::DragValue::new(&mut mark.size)
                            .range(25. ..=200.)
                            .speed(1.)
                            .suffix(" %"),
                    );
                    ui.end_row();
                    for (axis, value) in ["6 / 9 mark X", "6 / 9 mark Y"]
                        .into_iter()
                        .zip(&mut mark.offset)
                    {
                        ui.label(axis);
                        ui.add(
                            egui::DragValue::new(value)
                                .range(-die_size..=die_size)
                                .speed(0.05)
                                .suffix(" mm"),
                        );
                        ui.end_row();
                    }
                }
            }
            if has_primary {
                ui.label("Face scale");
                if matches!(face.mark, Mark::Svg { .. }) {
                    svg_scale_field(ui, &mut face.scale);
                } else {
                    ui.add(
                        egui::DragValue::new(&mut face.scale)
                            .range(10. ..=200.)
                            .speed(0.5)
                            .suffix(" %"),
                    );
                }
                ui.end_row();
                ui.label("Rotation");
                face_rotation_field(ui, &mut face.degrees, initial);
                ui.end_row();
                let mut offset = frame.to_editor(face.offset.into()).to_array();
                let mut changed = false;
                for (label, value) in ["Horizontal offset", "Vertical offset"]
                    .into_iter()
                    .zip(&mut offset)
                {
                    ui.label(label);
                    changed |= ui.add(face_offset_drag(value, 150.)).changed();
                    ui.end_row();
                }
                if changed {
                    face.offset = frame.to_model(offset.into()).to_array();
                }
            }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton, RawInput, Rect, pos2};

    fn frame(ctx: &egui::Context, dialog: &mut DiceDialog, events: Vec<Event>) -> Action {
        let mut action = Action::Stay;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_max(pos2(0., 0.), pos2(1100., 800.))),
                events,
                ..Default::default()
            },
            |ctx| action = dialog.show(ctx, &[]),
        );
        action
    }

    fn click_outside(ctx: &egui::Context, dialog: &mut DiceDialog) -> Action {
        let pos = pos2(25., 450.);
        for pressed in [true, false] {
            let action = frame(
                ctx,
                dialog,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
            if !pressed {
                return action;
            }
        }
        unreachable!()
    }

    #[test]
    fn svg_scale_accepts_typed_values_above_the_slider_limit() {
        let ctx = egui::Context::default();
        let mut scale = 100.;
        let frame = |scale: &mut f64, events| {
            let mut rect = Rect::NOTHING;
            let _ = ctx.run(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        rect = ui.add(svg_scale_slider(scale)).rect;
                    });
                },
            );
            rect
        };
        let click = |pos, pressed| {
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]
        };
        let rect = frame(&mut scale, vec![]);
        let number = rect.right_center() - egui::vec2(12., 0.);
        frame(&mut scale, click(number, true));
        frame(&mut scale, click(number, false));
        frame(&mut scale, vec![Event::Text("250%".into())]);
        let rect = frame(&mut scale, vec![]);
        assert_eq!(scale, 250.);

        let start = rect.left_center() + egui::vec2(40., 0.);
        let beyond = rect.right_center() + egui::vec2(30., 0.);
        frame(&mut scale, click(start, true));
        frame(&mut scale, vec![Event::PointerMoved(beyond)]);
        frame(&mut scale, click(beyond, false));
        assert_eq!(scale, 200.);
    }

    #[test]
    fn dirty_live_preview_confirms_click_away_and_escape_keeps_the_draft() {
        let ctx = egui::Context::default();
        let mut dialog = DiceDialog::new(vec![(0, Die::new(Kind::D6))], 0);
        dialog.preview = true;
        dialog.items[0].1.depth = 0.8;
        frame(&ctx, &mut dialog, vec![]);
        frame(&ctx, &mut dialog, vec![]);
        assert_eq!(click_outside(&ctx, &mut dialog), Action::Stay);
        assert!(dialog.confirm_close);
        frame(&ctx, &mut dialog, vec![]);
        assert_eq!(
            frame(
                &ctx,
                &mut dialog,
                vec![Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            ),
            Action::Stay
        );
        assert!(!dialog.confirm_close);
        assert_eq!(dialog.items[0].1.depth, 0.8);
        assert!(dialog.preview);
    }

    #[test]
    fn clean_live_preview_closes_on_click_away() {
        let ctx = egui::Context::default();
        let mut dialog = DiceDialog::new(vec![(0, Die::new(Kind::D6))], 0);
        dialog.preview = true;
        frame(&ctx, &mut dialog, vec![]);
        frame(&ctx, &mut dialog, vec![]);
        assert_eq!(click_outside(&ctx, &mut dialog), Action::Cancel);
        assert!(!dialog.confirm_close);
    }
}
