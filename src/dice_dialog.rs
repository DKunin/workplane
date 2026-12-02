use std::{ops::RangeInclusive, sync::Arc};

use anyhow::{Context, Result};
use eframe::egui;
use rfd::FileDialog;

use crate::{
    dice::{CRYSTAL_BODY_RANGE, CRYSTAL_POINT_RANGE, Die, FaceSettings, Indicator, Kind, Mark},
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
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Stay,
    Cancel,
    Apply,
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
            ui.set_width(385.);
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
                    self.settings(ui, fonts);
                    ui.horizontal(|ui| {
                        if ui
                            .button("Auto-number")
                            .on_hover_text(
                                "Use RPG layouts. D10 and D00 numbers point toward a tip.",
                            )
                            .clicked()
                        {
                            for (_, die) in &mut self.items {
                                die.number_faces();
                            }
                            self.error = None;
                        }
                    });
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
                        self.error = face_fields(
                            ui,
                            &mut die.faces[self.face],
                            &die.font,
                            die.depth,
                            die.size,
                            fonts,
                        )
                        .err()
                        .map(|error| format!("{error:#}"))
                        .or(self.error.take());
                        let mut bumper = die.faces[self.face].bumper;
                        if ui
                            .checkbox(&mut bumper, "Bumper around this face")
                            .on_hover_text(
                                "A shared edge stays raised if either adjoining face has a bumper.",
                            )
                            .changed()
                        {
                            die.set_face_bumper(self.face, bumper);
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

fn face_fields(
    ui: &mut egui::Ui,
    face: &mut FaceSettings,
    die_font: &TextFont,
    die_depth: f64,
    die_size: f64,
    fonts: &[Arc<CustomFont>],
) -> Result<()> {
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
    if import
        && let Some(path) = FileDialog::new()
            .add_filter("SVG vector drawing", &["svg"])
            .pick_file()
    {
        let art = svg::Svg::open(&path).context("Could not load face artwork")?;
        let [width, depth] = art.dimensions(100.);
        let shape = art.object(&svg::Settings {
            height: 1.,
            center_on_art: true,
            scale_percent: (2500. / width.max(depth)).clamp(0.001, 100_000.),
            ..Default::default()
        })?;
        if let Shape::Mesh(mesh) = shape.shape {
            face.mark = Mark::Svg {
                name: shape.name,
                mesh,
            };
        }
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
    if !matches!(face.mark, Mark::Blank) {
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
            for (label, value, range, suffix) in [
                ("Face scale", &mut face.scale, 10. ..=200., " %"),
                (
                    if face.align_to_tip {
                        "Rotation offset"
                    } else {
                        "Rotation"
                    },
                    &mut face.degrees,
                    -180. ..=180.,
                    "°",
                ),
            ] {
                ui.label(label);
                ui.add(
                    egui::DragValue::new(value)
                        .range(range)
                        .speed(0.5)
                        .suffix(suffix),
                );
                ui.end_row();
            }
            for (label, value) in ["Horizontal offset", "Vertical offset"]
                .into_iter()
                .zip(&mut face.offset)
            {
                ui.label(label);
                ui.add(
                    egui::DragValue::new(value)
                        .range(-150. ..=150.)
                        .speed(0.05)
                        .suffix(" mm"),
                );
                ui.end_row();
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
