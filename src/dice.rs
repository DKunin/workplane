use std::{collections::BTreeSet, sync::Arc};

use anyhow::{Context, Result, ensure};
use glam::{DMat3, DQuat, DVec2, DVec3};
use manifold_rust::{
    linalg::{Mat3x4, Vec3},
    manifold::Manifold,
    types::OpType,
};
use serde::{Deserialize, Serialize};

#[cfg(not(target_os = "ios"))]
use crate::model::triangles;
use crate::{
    lettering::{Text, TextFont},
    model::Mesh,
};

#[path = "dice_presets.rs"]
mod presets;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    D2,
    D3,
    D4,
    D4Crystal,
    D4Infinity,
    D4Pyramid,
    D6,
    D8,
    D10,
    D00,
    D12,
    D12Rhombic,
    D16,
    D20,
}

impl Kind {
    pub const ALL: [Self; 14] = [
        Self::D2,
        Self::D3,
        Self::D4,
        Self::D4Crystal,
        Self::D4Infinity,
        Self::D4Pyramid,
        Self::D6,
        Self::D8,
        Self::D10,
        Self::D00,
        Self::D12,
        Self::D12Rhombic,
        Self::D16,
        Self::D20,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::D2 => "D2",
            Self::D3 => "D3",
            Self::D4 => "D4",
            Self::D4Crystal => "D4 Crystal",
            Self::D4Infinity => "D4 Infinity",
            Self::D4Pyramid => "D4 Pyramid",
            Self::D6 => "D6",
            Self::D8 => "D8",
            Self::D10 => "D10",
            Self::D00 => "D00",
            Self::D12 => "D12",
            Self::D12Rhombic => "D12 Rhombic",
            Self::D16 => "D16",
            Self::D20 => "D20",
        }
    }

    fn default_size(self) -> f64 {
        match self {
            Self::D2 | Self::D20 => 24.,
            Self::D3 | Self::D10 | Self::D00 | Self::D16 => 16.,
            Self::D4 => 20.,
            Self::D4Crystal => 13.,
            Self::D4Infinity | Self::D4Pyramid => 14.,
            Self::D6 | Self::D8 => 15.,
            Self::D12 | Self::D12Rhombic => 18.,
        }
    }

    pub fn face_count(self) -> usize {
        match self {
            Self::D2 => 2,
            Self::D3 | Self::D6 => 6,
            Self::D4 | Self::D12 | Self::D12Rhombic => 12,
            Self::D4Crystal | Self::D4Infinity | Self::D4Pyramid => 4,
            Self::D8 => 8,
            Self::D10 | Self::D00 => 10,
            Self::D16 => 16,
            Self::D20 => 20,
        }
    }

    pub fn has_length_modifier(self) -> bool {
        matches!(self, Self::D10 | Self::D00)
    }

    fn physical_face_count(self) -> usize {
        match self {
            Self::D3 => 3,
            Self::D4 => 4,
            _ => self.face_count(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Indicator {
    #[default]
    None,
    Dot,
    Underline,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OrientationMark {
    pub kind: Indicator,
    pub size: f64,
    pub offset: [f64; 2],
}

impl Default for OrientationMark {
    fn default() -> Self {
        Self {
            kind: Indicator::None,
            size: 100.,
            offset: [0.; 2],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Mark {
    Blank,
    Text(String),
    Svg { name: String, mesh: Arc<Mesh> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdditionalSvg {
    pub name: String,
    pub mesh: Arc<Mesh>,
    pub offset: [f64; 2],
    #[serde(default = "default_additional_svg_scale")]
    pub scale: f64,
    #[serde(default)]
    pub degrees: f64,
}

fn default_additional_svg_scale() -> f64 {
    25.
}

impl AdditionalSvg {
    pub fn new(name: String, mesh: Arc<Mesh>) -> Self {
        Self {
            name,
            mesh,
            offset: [0.; 2],
            scale: default_additional_svg_scale(),
            degrees: 0.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FaceSvgMode {
    UseShared,
    Override,
    Hide,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaceSettings {
    pub mark: Mark,
    pub degrees: f64,
    #[serde(default)]
    pub align_to_tip: bool,
    pub offset: [f64; 2],
    pub scale: f64,
    pub raised: bool,
    pub bumper: bool,
    #[serde(default)]
    pub font: Option<TextFont>,
    #[serde(default)]
    pub depth: Option<f64>,
    #[serde(default)]
    pub orientation: OrientationMark,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_svg: Option<AdditionalSvg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    additional_svg_mode: Option<FaceSvgMode>,
}

impl Default for FaceSettings {
    fn default() -> Self {
        Self {
            mark: Mark::Blank,
            degrees: 0.,
            align_to_tip: false,
            offset: [0.; 2],
            scale: 100.,
            raised: false,
            bumper: true,
            font: None,
            depth: None,
            orientation: OrientationMark::default(),
            additional_svg: None,
            additional_svg_mode: None,
        }
    }
}

impl FaceSettings {
    fn additional_mark(&self, art: &AdditionalSvg) -> Self {
        Self {
            mark: Mark::Svg {
                name: art.name.clone(),
                mesh: Arc::clone(&art.mesh),
            },
            offset: art.offset,
            scale: art.scale,
            degrees: art.degrees,
            raised: self.raised,
            depth: self.depth,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Die {
    pub kind: Kind,
    pub size: f64,
    pub rounding: f64,
    pub font: TextFont,
    pub depth: f64,
    pub mark_size: f64,
    pub bumpers: bool,
    pub bumper_width: f64,
    #[serde(default = "default_body_length")]
    pub crystal_body_length: f64,
    #[serde(default = "default_point_length")]
    pub crystal_point_length: f64,
    #[serde(default)]
    pub length_modifier: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_svg: Option<AdditionalSvg>,
    pub faces: Vec<FaceSettings>,
}

pub const CRYSTAL_BODY_RANGE: std::ops::RangeInclusive<f64> = 0.25..=8.;
pub const CRYSTAL_POINT_RANGE: std::ops::RangeInclusive<f64> = 0.05..=4.;

fn default_body_length() -> f64 {
    1.4
}

fn default_point_length() -> f64 {
    0.4
}

#[derive(Clone)]
struct Face {
    indices: Vec<usize>,
    center: DVec3,
    normal: DVec3,
    radius: f64,
    number_angle: f64,
    reference_number_angle: Option<f64>,
    text_scale: f64,
}

struct Blank {
    vertices: Vec<DVec3>,
    faces: Vec<Face>,
    center: DVec3,
}

#[cfg(not(target_os = "ios"))]
pub struct FacePreview {
    pub outline: Vec<DVec2>,
    pub primary: Vec<[DVec2; 3]>,
    pub additional: Vec<[DVec2; 3]>,
    pub additional_offset: Option<DVec2>,
    pub error: Option<String>,
}

#[derive(Clone, Copy)]
pub struct FaceEditFrame {
    pub degrees: f64,
}

impl FaceEditFrame {
    #[cfg(not(target_os = "ios"))]
    pub fn to_editor(self, point: DVec2) -> DVec2 {
        point.rotate(DVec2::from_angle(-self.degrees.to_radians()))
    }

    pub fn to_model(self, point: DVec2) -> DVec2 {
        point.rotate(DVec2::from_angle(self.degrees.to_radians()))
    }

    fn place(self, degrees: &mut f64, offset: &mut [f64; 2]) {
        *degrees += self.degrees;
        *offset = self.to_model((*offset).into()).to_array();
    }
}

const MARK_OVERLAP: f64 = 0.035;

impl Die {
    pub fn new(kind: Kind) -> Self {
        let size = kind.default_size();
        Self {
            kind,
            size,
            rounding: 0.,
            font: TextFont::default(),
            depth: 0.5,
            mark_size: 38.,
            bumpers: false,
            bumper_width: 0.5,
            crystal_body_length: default_body_length(),
            crystal_point_length: default_point_length(),
            length_modifier: None,
            shared_svg: None,
            faces: vec![FaceSettings::default(); kind.face_count()],
        }
    }

    pub fn length_modifier(&self) -> f64 {
        // Stored before this control existed, the D10 preset scaled uniformly with Size.
        self.length_modifier.unwrap_or_else(|| {
            if self.kind == Kind::D10 {
                10. * (self.size / self.kind.default_size()).powi(2)
            } else {
                0.
            }
        })
    }

    pub fn length_modifier_range(size: f64) -> std::ops::RangeInclusive<f64> {
        let baseline = (5_f64.sqrt() - 2.).sqrt();
        // Keep the short edge between 5% and 60% of the long edge to avoid degenerate tips.
        (baseline - 0.60) * size.powi(2)..=(baseline - 0.05) * size.powi(2)
    }

    pub fn set_face_bumper(&mut self, index: usize, enabled: bool) {
        let count = self.kind.physical_face_count();
        for face in self.faces.iter_mut().skip(index % count).step_by(count) {
            face.bumper = enabled;
        }
    }

    pub fn face_svg_override_index(&self, index: usize) -> Option<usize> {
        let count = self.kind.physical_face_count();
        if self.faces[index].additional_svg.is_some() {
            return Some(index);
        }
        (index % count..self.faces.len())
            .step_by(count)
            .find(|&slot| self.faces[slot].additional_svg.is_some())
    }

    pub fn face_svg_mode(&self, index: usize) -> FaceSvgMode {
        let first = index % self.kind.physical_face_count();
        // Older projects only store slot artwork. Any such artwork overrides the shared SVG.
        self.faces[first].additional_svg_mode.unwrap_or_else(|| {
            if self.face_svg_override_index(index).is_some() {
                FaceSvgMode::Override
            } else {
                FaceSvgMode::UseShared
            }
        })
    }

    #[cfg(not(target_os = "ios"))]
    pub fn set_face_svg_mode(&mut self, index: usize, mode: FaceSvgMode) {
        let first = index % self.kind.physical_face_count();
        if mode == FaceSvgMode::Override
            && self.face_svg_override_index(index).is_none()
            && let Some(mut artwork) = self.shared_svg.clone()
        {
            self.blank().faces[first]
                .edit_frame(false)
                .place(&mut artwork.degrees, &mut artwork.offset);
            self.faces[index].additional_svg = Some(artwork);
        }
        self.faces[first].additional_svg_mode = Some(mode);
    }

    fn additional_mark(&self, index: usize, face: &Face) -> Option<FaceSettings> {
        let settings = &self.faces[index];
        match self.face_svg_mode(index) {
            FaceSvgMode::UseShared if index < self.kind.physical_face_count() => {
                let mut mark = settings.additional_mark(self.shared_svg.as_ref()?);
                face.edit_frame(false)
                    .place(&mut mark.degrees, &mut mark.offset);
                Some(mark)
            }
            FaceSvgMode::Override => {
                Some(settings.additional_mark(settings.additional_svg.as_ref()?))
            }
            _ => None,
        }
    }

    #[cfg(not(target_os = "ios"))]
    pub fn face_has_additional_svg(&self, index: usize) -> bool {
        match self.face_svg_mode(index) {
            FaceSvgMode::UseShared => {
                index < self.kind.physical_face_count() && self.shared_svg.is_some()
            }
            FaceSvgMode::Override => self.faces[index].additional_svg.is_some(),
            FaceSvgMode::Hide => false,
        }
    }

    pub fn set_font(&mut self, font: TextFont) {
        self.font = font;
        for face in &mut self.faces {
            face.font = None;
        }
    }

    pub fn number_faces(&mut self) {
        let blank = self.blank();
        let labels = presets::numbers(self.kind);
        for ((settings, face), number) in self
            .faces
            .iter_mut()
            .zip(blank.faces)
            .zip(labels.split_whitespace())
        {
            settings.mark = Mark::Text(number.into());
            settings.align_to_tip =
                self.kind.has_length_modifier() || face.reference_number_angle.is_some();
            settings.degrees = if self.kind == Kind::D00 {
                90.
            } else if settings.align_to_tip {
                0.
            } else {
                face.number_angle
            };
            settings.offset = [0.; 2];
        }
    }

    pub fn left_extent(&self) -> f64 {
        self.blank()
            .vertices
            .iter()
            .map(|vertex| -vertex.x)
            .fold(0., f64::max)
    }

    pub fn face_at(&self, point: DVec3) -> usize {
        let blank = self.blank();
        let score = |face: &Face| face.normal.dot(point - face.center);
        blank
            .faces
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                if a.normal.dot(b.normal) > 0.999_999 {
                    b.center
                        .distance_squared(point)
                        .total_cmp(&a.center.distance_squared(point))
                } else {
                    score(a).total_cmp(&score(b))
                }
            })
            .map(|(index, _)| index)
            .expect("die has faces")
    }

    #[cfg(target_os = "ios")]
    pub fn face_outline(&self, index: usize) -> Option<Vec<DVec3>> {
        let blank = self.blank();
        let face = blank.faces.get(index)?;
        Some(
            face.indices
                .iter()
                .map(|&vertex| blank.vertices[vertex] + face.normal * 0.06)
                .collect(),
        )
    }

    #[cfg(not(target_os = "ios"))]
    pub fn face_edit_frame(&self, index: usize) -> FaceEditFrame {
        self.blank().faces[index].edit_frame(self.faces[index].align_to_tip)
    }

    #[cfg(not(target_os = "ios"))]
    pub fn face_preview(&self, index: usize) -> FacePreview {
        let blank = self.blank();
        let face = blank.faces[index].centered(&blank.vertices);
        let frame = face.edit_frame(self.faces[index].align_to_tip);
        let basis = face.basis().transpose();
        let local = |point: DVec3| frame.to_editor((basis * (point - face.center)).truncate());
        let mut preview = FacePreview {
            outline: face
                .indices
                .iter()
                .map(|&i| local(blank.vertices[i]))
                .collect(),
            primary: Vec::new(),
            additional: Vec::new(),
            additional_offset: None,
            error: None,
        };
        let mut add = |face: &Face, settings: &FaceSettings, mesh: &mut Vec<_>| match self
            .mark_profile(face, settings, &blank.vertices)
        {
            Ok(profile) => {
                let top = profile.bounding_box().max.z;
                let angle =
                    DVec2::from_angle((face.mark_angle(settings) - frame.degrees).to_radians());
                let position = local(face.center) + frame.to_editor(settings.offset.into());
                mesh.extend(
                    triangles(&profile)
                        .filter(|tri| tri.iter().all(|p| (p.z - top).abs() < 1e-8))
                        .map(|tri| tri.map(|p| position + p.truncate().rotate(angle))),
                );
            }
            Err(error) => {
                preview.error.get_or_insert_with(|| format!("{error:#}"));
            }
        };
        let count = self.kind.physical_face_count();
        let guide = match self.face_svg_mode(index) {
            FaceSvgMode::Override => self.face_svg_override_index(index),
            FaceSvgMode::UseShared => Some(index % count),
            FaceSvgMode::Hide => None,
        };
        for i in (index % count..self.faces.len()).step_by(count) {
            let settings = &self.faces[i];
            if !matches!(settings.mark, Mark::Blank) {
                add(&blank.faces[i], settings, &mut preview.primary);
            }
            if let Some(art) = self.additional_mark(i, &blank.faces[i]) {
                if guide == Some(i) {
                    preview.additional_offset = Some(frame.to_editor(art.offset.into()));
                }
                add(&face, &art, &mut preview.additional);
            }
        }
        preview
    }

    fn validate_geometry(&self) -> Result<()> {
        ensure!(
            self.faces.len() == self.kind.face_count(),
            "Incorrect number of die faces"
        );
        ensure!(
            (4. ..=150.).contains(&self.size),
            "Die size must be 4–150 mm"
        );
        ensure!(
            (0. ..=self.size * 0.15).contains(&self.rounding),
            "Rounding must be at most 15% of die size"
        );
        ensure!(
            (0.1..=self.size * 0.2).contains(&self.depth),
            "Mark depth must be 0.1 mm to 20% of die size"
        );
        ensure!(
            (5. ..=100.).contains(&self.mark_size),
            "Mark size must be 5–100% of the face"
        );
        ensure!(
            (0.1..=self.size * 0.25).contains(&self.bumper_width),
            "Bumper width must be 0.1 mm to 25% of die size"
        );
        if self.kind == Kind::D4Crystal {
            ensure!(
                CRYSTAL_BODY_RANGE.contains(&self.crystal_body_length),
                "Crystal body length must be 0.25–8× die size"
            );
            ensure!(
                CRYSTAL_POINT_RANGE.contains(&self.crystal_point_length),
                "Crystal point length must be 0.05–4× die size"
            );
        } else if self.kind.has_length_modifier() {
            ensure!(
                Self::length_modifier_range(self.size).contains(&self.length_modifier()),
                "Length modifier is out of range for this die size"
            );
        }
        Ok(())
    }

    fn unmarked_body(&self, blank: &Blank) -> Manifold {
        if self.rounding > 0. {
            let scale = 1. - self.rounding / (self.size * 0.5);
            let mut offsets = sphere_points(self.rounding, 20);
            offsets.extend(blank.faces.iter().map(|face| face.normal * self.rounding));
            let samples: Vec<_> = blank
                .vertices
                .iter()
                .flat_map(|&vertex| {
                    let inset = blank.center + (vertex - blank.center) * scale;
                    offsets.iter().map(move |offset| kernel(inset + *offset))
                })
                .collect();
            Manifold::hull(&samples)
        } else {
            Manifold::hull(
                &blank
                    .vertices
                    .iter()
                    .copied()
                    .map(kernel)
                    .collect::<Vec<_>>(),
            )
        }
    }

    pub fn fitted_blank(&self) -> Result<Manifold> {
        self.validate_geometry()?;
        let blank = self.blank();
        let body = self.unmarked_body(&blank);
        let mesh = body.get_mesh_gl64(-1);
        let points: Vec<_> = (0..mesh.num_vert())
            .map(|index| DVec3::from_array(mesh.get_vert_pos(index)))
            .collect();
        ensure!(!points.is_empty(), "Die body is empty");
        let center = points.iter().sum::<DVec3>() / points.len() as f64;
        let mut scale: f64 = 1.;
        for (index, (face, settings)) in blank.faces.iter().zip(&self.faces).enumerate() {
            if settings.raised
                || (matches!(settings.mark, Mark::Blank)
                    && self.additional_mark(index, face).is_none())
            {
                continue;
            }
            // Engraving extends outward from this plane. Keep the entire blank behind it.
            let floor =
                face.normal.dot(face.center - center) - settings.depth.unwrap_or(self.depth);
            let extent = points
                .iter()
                .map(|&point| face.normal.dot(point - center))
                .fold(0., f64::max);
            ensure!(
                floor.is_finite() && floor > 0.,
                "Engraving is too deep for a fitted blank"
            );
            scale = scale.min(floor / extent);
        }
        Ok(body
            .scale(Vec3::new(scale, scale, scale))
            .translate(kernel(center * (1. - scale))))
    }

    pub fn solid(&self) -> Result<Manifold> {
        self.validate_geometry()?;
        let blank = self.blank();
        let edges = self.bumper_edges(&blank);
        let mut body = self.unmarked_body(&blank);
        if !edges.is_empty() {
            let radius = self.bumper_width / 2.;
            let mut offsets = sphere_points(radius, 12);
            offsets.push(DVec3::NEG_Z * radius);
            let mut parts = vec![body];
            for &[a, b] in &edges {
                let points = [blank.vertices[a], blank.vertices[b]]
                    .into_iter()
                    .flat_map(|vertex| offsets.iter().map(move |offset| kernel(vertex + *offset)))
                    .collect::<Vec<_>>();
                parts.push(Manifold::hull(&points));
            }
            body = Manifold::batch_boolean(&parts, OpType::Add);
        }
        let mut raised = vec![body];
        let mut cutters = Vec::new();
        let mut add_mark = |face: &Face, settings: &FaceSettings| -> Result<()> {
            let mark = self.mark_solid(&blank, face, settings, &edges)?;
            if settings.raised {
                raised.push(mark);
            } else {
                cutters.push(mark);
            }
            Ok(())
        };
        for (index, (face, settings)) in blank.faces.iter().zip(&self.faces).enumerate() {
            if !matches!(settings.mark, Mark::Blank) {
                add_mark(face, settings)
                    .with_context(|| format!("{} face {}", self.kind.name(), index + 1))?;
            }
            if let Some(art) = self.additional_mark(index, face) {
                add_mark(&face.centered(&blank.vertices), &art).with_context(|| {
                    format!("{} face {} additional SVG", self.kind.name(), index + 1)
                })?;
            }
        }
        let body = Manifold::batch_boolean(&raised, OpType::Add);
        let body = if cutters.is_empty() {
            body
        } else {
            body.difference(&Manifold::batch_boolean(&cutters, OpType::Add))
        };
        Ok(body)
    }

    fn mark_profile(
        &self,
        face: &Face,
        settings: &FaceSettings,
        vertices: &[DVec3],
    ) -> Result<Manifold> {
        ensure!(
            settings.scale.is_finite()
                && settings.scale >= 10.
                && (settings.scale <= 200. || matches!(settings.mark, Mark::Svg { .. }))
                && settings.degrees.is_finite(),
            "Invalid face mark size or rotation"
        );
        ensure!(
            DVec2::from_array(settings.offset).is_finite(),
            "Invalid face offset"
        );
        let size = 2. * face.radius * face.text_scale * self.mark_size * settings.scale / 10_000.;
        let depth = settings.depth.unwrap_or(self.depth);
        ensure!(
            (0.1..=self.size * 0.2).contains(&depth),
            "Mark depth must be 0.1 mm to 20% of die size"
        );
        let height = depth + MARK_OVERLAP;
        let font = settings.font.as_ref().unwrap_or(&self.font);
        let mut mark = match &settings.mark {
            Mark::Text(content) => Text {
                content: content.clone(),
                font: font.clone(),
                size,
                depth: height,
            }
            .solid()?,
            Mark::Svg { mesh, .. } => {
                let max_span = 2.
                    * face
                        .indices
                        .iter()
                        .map(|&index| vertices[index].distance(face.center))
                        .fold(0., f64::max);
                ensure!(
                    size <= max_span,
                    "Mark crosses the edge. Reduce its size or offset."
                );
                let source = mesh.solid()?;
                let bounds = source.bounding_box();
                let min = DVec3::new(bounds.min.x, bounds.min.y, bounds.min.z);
                let max = DVec3::new(bounds.max.x, bounds.max.y, bounds.max.z);
                let span = max - min;
                let scale = size / span.x.max(span.y);
                source
                    .translate(kernel(-min.midpoint(max).with_z(min.z)))
                    .scale(Vec3::new(scale, scale, height / span.z))
            }
            Mark::Blank => unreachable!("blank marks are skipped"),
        };
        if matches!(&settings.mark, Mark::Text(number) if number == "6" || number == "9")
            && settings.orientation.kind != Indicator::None
        {
            let orientation = &settings.orientation;
            let [x, y] = orientation.offset;
            ensure!(
                (25. ..=200.).contains(&orientation.size) && x.is_finite() && y.is_finite(),
                "Invalid orientation mark size or offset"
            );
            let bounds = mark.bounding_box();
            let scale = size * orientation.size / 100.;
            let indicator = match orientation.kind {
                Indicator::Dot => {
                    let radius = scale * 0.075;
                    Manifold::cylinder(height, radius, radius, 24)
                }
                Indicator::Underline => {
                    let glyph = Text {
                        content: "_".into(),
                        font: font.clone(),
                        size,
                        depth: height,
                    }
                    .solid()?;
                    let glyph_bounds = glyph.bounding_box();
                    let width = (bounds.max.x - bounds.min.x) * orientation.size / 100.;
                    let factor = width / (glyph_bounds.max.x - glyph_bounds.min.x);
                    glyph.scale(Vec3::new(factor, factor, 1.))
                }
                Indicator::None => unreachable!(),
            };
            let indicator = indicator.translate(Vec3::new(
                x,
                bounds.min.y - size * 0.10 - indicator.bounding_box().max.y + y,
                0.,
            ));
            mark = mark.union(&indicator);
        }
        Ok(mark)
    }

    fn mark_solid(
        &self,
        blank: &Blank,
        face: &Face,
        settings: &FaceSettings,
        edges: &BTreeSet<[usize; 2]>,
    ) -> Result<Manifold> {
        let mark = self.mark_profile(face, settings, &blank.vertices)?;
        let basis = face.basis();
        let rotated = basis * DMat3::from_rotation_z(face.mark_angle(settings).to_radians());
        let center = face.center + basis * DVec2::from_array(settings.offset).extend(0.);
        let mesh = mark.get_mesh_gl64(-1);
        let footprint: Vec<_> = (0..mesh.num_vert())
            .map(|index| {
                let [x, y, _] = mesh.get_vert_pos(index);
                center + rotated * DVec3::new(x, y, 0.)
            })
            .collect();
        ensure!(!footprint.is_empty(), "Mark has no geometry");
        for edge in Face::edges(&face.indices) {
            let [a, b] = edge.map(|index| blank.vertices[index]);
            let side = b - a;
            let margin = self.rounding.max(if edges.contains(&sorted(edge)) {
                self.bumper_width / 2.
            } else {
                0.
            });
            let inward = face.normal.cross(side);
            let clearance = (margin + 0.01) * side.length();
            // The distance from an edge is linear across each triangle.
            ensure!(
                footprint
                    .iter()
                    .all(|&point| inward.dot(point - a) >= clearance),
                "Mark crosses the edge. Reduce its size or offset."
            );
        }
        let inset = if settings.raised {
            MARK_OVERLAP
        } else {
            settings.depth.unwrap_or(self.depth)
        };
        let position = center - face.normal * inset;
        Ok(mark.transform(&Mat3x4::from_cols(
            kernel(rotated.x_axis),
            kernel(rotated.y_axis),
            kernel(rotated.z_axis),
            kernel(position),
        )))
    }

    fn bumper_edges(&self, blank: &Blank) -> BTreeSet<[usize; 2]> {
        if !self.bumpers || self.rounding > 0. {
            return BTreeSet::new();
        }
        blank
            .faces
            .iter()
            .zip(&self.faces)
            .take(self.kind.physical_face_count())
            .filter(|(_, settings)| settings.bumper)
            .flat_map(|(face, _)| Face::edges(&face.indices).map(sorted))
            .collect()
    }

    fn blank(&self) -> Blank {
        let (mut vertices, indices) = match self.kind {
            Kind::D6 => cube(),
            Kind::D20 => icosahedron(),
            Kind::D2 => coin(),
            Kind::D3 | Kind::D4Infinity => presets::curved(self.kind),
            Kind::D4Crystal => crystal(self.crystal_body_length, self.crystal_point_length),
            Kind::D10 | Kind::D00 => {
                let range = Self::length_modifier_range(self.size);
                let modifier = self.length_modifier().clamp(*range.start(), *range.end());
                let scale = self.kind.default_size() / self.size;
                presets::pentagonal_trapezohedron(
                    self.kind.default_size(),
                    modifier * scale.powi(2),
                )
            }
            Kind::D4Pyramid => pyramid(),
            _ => presets::polyhedron(self.kind),
        };
        let bottom = Face::new(indices[0].clone(), &vertices);
        let (orientation, scale) = if matches!(self.kind, Kind::D6 | Kind::D20) {
            (
                DQuat::from_rotation_arc(bottom.normal, DVec3::NEG_Z),
                self.size / (2. * bottom.center.dot(bottom.normal)),
            )
        } else {
            (
                DQuat::from_rotation_arc(bottom.normal, DVec3::NEG_Z),
                self.size / self.kind.default_size(),
            )
        };
        for vertex in &mut vertices {
            *vertex = orientation * *vertex * scale;
        }
        let mut faces: Vec<_> = indices
            .into_iter()
            .map(|indices| Face::new(indices, &vertices))
            .collect();
        if let Some(tips) = presets::number_tips(self.kind) {
            for (face, &tip) in faces.iter_mut().zip(tips) {
                face.set_number_reference(vertices[tip] - face.center);
            }
        } else if self.kind == Kind::D6 {
            for (face, turn) in faces.iter_mut().zip([-90., 180., -90., 180., 90., 0.]) {
                face.reference_number_angle = Some(face.number_angle + turn);
            }
        } else if self.kind == Kind::D4Pyramid {
            for face in &mut faces {
                face.set_number_reference(face.center - vertices[4]);
            }
        } else if matches!(self.kind, Kind::D4Crystal | Kind::D4Infinity) {
            let directions = if self.kind == Kind::D4Crystal {
                [-1.; 4]
            } else {
                [1., -1., 1., -1.]
            };
            for (face, direction) in faces.iter_mut().zip(directions) {
                face.set_number_reference(orientation * (direction * DVec3::Y));
            }
        } else if self.kind.has_length_modifier() {
            for face in &mut faces {
                let tip = face
                    .indices
                    .iter()
                    .copied()
                    .find(|&index| index < 2)
                    .unwrap();
                let up = vertices[tip] - face.center;
                face.number_angle = face.angle(up.cross(face.normal));
            }
        } else if self.kind == Kind::D3 {
            faces = [false, true]
                .into_iter()
                .flat_map(|flipped| {
                    faces.iter().cloned().map(move |mut face| {
                        let along = DVec3::X;
                        let vertical = face.normal.cross(along);
                        let sign = if flipped { -1. } else { 1. };
                        face.center += vertical * (sign * face.radius * 0.42);
                        if flipped {
                            face.number_angle = (face.number_angle + 360.).rem_euclid(360.) - 180.;
                        }
                        face.text_scale = 0.7;
                        face
                    })
                })
                .collect();
        } else if self.kind == Kind::D4 {
            // Every corner repeats the same value on all three incident faces.
            let labels = presets::numbers(self.kind).split_whitespace();
            let mut corners = [""; 4];
            for (face, missing) in faces.iter().zip(["4", "3", "2", "1"]) {
                let vertex = (0..4).find(|index| !face.indices.contains(index)).unwrap();
                corners[vertex] = missing;
            }
            faces = labels
                .enumerate()
                .map(|(index, label)| {
                    let mut face = faces[index % 4].clone();
                    let corner = face
                        .indices
                        .iter()
                        .copied()
                        .find(|&index| corners[index] == label)
                        .unwrap();
                    let [a, b] = Face::edges(&face.indices)
                        .find(|edge| !edge.contains(&corner))
                        .unwrap();
                    face.number_angle = face.angle(vertices[b] - vertices[a]);
                    face.center = face.center.lerp(vertices[corner], 0.44);
                    face.text_scale = 0.65;
                    face
                })
                .collect();
        }
        let mut blank = Blank {
            vertices,
            faces,
            center: DVec3::ZERO,
        };
        let mut min_z = blank
            .vertices
            .iter()
            .map(|point| point.z)
            .fold(f64::INFINITY, f64::min);
        for edge in self.bumper_edges(&blank) {
            for index in edge {
                min_z = min_z.min(blank.vertices[index].z - self.bumper_width / 2.);
            }
        }
        blank.center.z = -min_z;
        for vertex in &mut blank.vertices {
            vertex.z -= min_z;
        }
        for face in &mut blank.faces {
            face.center.z -= min_z;
        }
        blank
    }
}

impl Face {
    fn new(mut indices: Vec<usize>, vertices: &[DVec3]) -> Self {
        let center =
            indices.iter().map(|&index| vertices[index]).sum::<DVec3>() / indices.len() as f64;
        let mut normal = Self::edges(&indices)
            .map(|[a, b]| (vertices[a] - center).cross(vertices[b] - center))
            .sum::<DVec3>()
            .normalize();
        if normal.dot(center) < 0. {
            normal = -normal;
            indices.reverse();
        }
        let radius = Self::edges(&indices)
            .map(|[a, b]| {
                let delta = vertices[b] - vertices[a];
                delta.normalize().cross(center - vertices[a]).dot(normal)
            })
            .fold(f64::INFINITY, f64::min);
        let mut face = Self {
            indices,
            center,
            normal,
            radius,
            number_angle: 0.,
            reference_number_angle: None,
            text_scale: 1.,
        };
        let right = face.basis().x_axis;
        let edge = Self::edges(&face.indices)
            .map(|[a, b]| (vertices[b] - vertices[a]).normalize())
            .max_by(|a, b| a.dot(right).total_cmp(&b.dot(right)))
            .unwrap();
        face.number_angle = face.angle(edge);
        face
    }

    fn mark_angle(&self, settings: &FaceSettings) -> f64 {
        settings.degrees
            + if settings.align_to_tip {
                self.edit_frame(true).degrees
            } else {
                0.
            }
    }

    fn set_number_reference(&mut self, up: DVec3) {
        self.reference_number_angle = Some(self.angle(up.cross(self.normal)));
    }

    fn edit_frame(&self, align_to_tip: bool) -> FaceEditFrame {
        FaceEditFrame {
            degrees: if align_to_tip {
                self.reference_number_angle.unwrap_or(self.number_angle)
            } else {
                self.number_angle
            },
        }
    }

    fn centered(&self, vertices: &[DVec3]) -> Self {
        Self {
            center: self.indices.iter().map(|&i| vertices[i]).sum::<DVec3>()
                / self.indices.len() as f64,
            text_scale: 1.,
            ..self.clone()
        }
    }

    fn basis(&self) -> DMat3 {
        let up = if self.normal.z.abs() < 0.98 {
            DVec3::Z
        } else {
            DVec3::Y
        };
        let right = up.cross(self.normal).normalize();
        DMat3::from_cols(right, self.normal.cross(right), self.normal)
    }

    fn angle(&self, edge: DVec3) -> f64 {
        let basis = self.basis();
        edge.dot(basis.y_axis)
            .atan2(edge.dot(basis.x_axis))
            .to_degrees()
    }

    fn edges(indices: &[usize]) -> impl Iterator<Item = [usize; 2]> + '_ {
        indices
            .iter()
            .copied()
            .zip(indices.iter().copied().cycle().skip(1))
            .map(|(a, b)| [a, b])
    }
}

fn coin() -> presets::Geometry {
    const SIDES: usize = 64;
    let vertices = [-1.5, 1.5]
        .into_iter()
        .flat_map(|z| {
            (0..SIDES).map(move |i| {
                let (y, x) = (std::f64::consts::TAU * i as f64 / SIDES as f64).sin_cos();
                DVec3::new(12. * x, 12. * y, z)
            })
        })
        .collect();
    (
        vertices,
        vec![(0..SIDES).collect(), (SIDES..SIDES * 2).collect()],
    )
}

fn crystal(body_length: f64, point_length: f64) -> presets::Geometry {
    let edge = 13.;
    let (mut vertices, _) = cube();
    for vertex in &mut vertices {
        *vertex *= DVec3::new(0.5, body_length / 2., 0.5) * edge;
    }
    let tip = (body_length / 2. + point_length) * edge;
    vertices.extend([DVec3::NEG_Y * tip, DVec3::Y * tip]);
    (
        vertices,
        vec![
            vec![0, 3, 2, 1],
            vec![1, 2, 6, 5],
            vec![4, 5, 6, 7],
            vec![3, 0, 4, 7],
        ],
    )
}

fn pyramid() -> presets::Geometry {
    let edge = 14.;
    let vertices = vec![
        DVec3::new(-0.5, -0.5, 0.),
        DVec3::new(0.5, -0.5, 0.),
        DVec3::new(0.5, 0.5, 0.),
        DVec3::new(-0.5, 0.5, 0.),
        DVec3::Z * 1.75,
        DVec3::NEG_Z * 0.48,
    ]
    .into_iter()
    .map(|p| p * edge)
    .collect();
    (vertices, (0..4).map(|i| vec![i, (i + 1) % 4, 4]).collect())
}

fn cube() -> (Vec<DVec3>, Vec<Vec<usize>>) {
    let vertices = vec![
        DVec3::new(-1., -1., -1.),
        DVec3::new(1., -1., -1.),
        DVec3::new(1., 1., -1.),
        DVec3::new(-1., 1., -1.),
        DVec3::new(-1., -1., 1.),
        DVec3::new(1., -1., 1.),
        DVec3::new(1., 1., 1.),
        DVec3::new(-1., 1., 1.),
    ];
    let faces = vec![
        vec![0, 3, 2, 1],
        vec![4, 5, 6, 7],
        vec![1, 2, 6, 5],
        vec![3, 0, 4, 7],
        vec![2, 3, 7, 6],
        vec![0, 1, 5, 4],
    ];
    (vertices, faces)
}

fn icosahedron() -> (Vec<DVec3>, Vec<Vec<usize>>) {
    let phi = (1. + 5_f64.sqrt()) / 2.;
    let mut vertices = Vec::new();
    for a in [-1., 1.] {
        for b in [-phi, phi] {
            vertices.extend([
                DVec3::new(0., a, b),
                DVec3::new(a, b, 0.),
                DVec3::new(b, 0., a),
            ]);
        }
    }
    let neighbor =
        |a: usize, b: usize| (vertices[a].distance_squared(vertices[b]) - 4.).abs() < 1e-10;
    let mut faces = Vec::new();
    for a in 0..vertices.len() {
        for b in a + 1..vertices.len() {
            if !neighbor(a, b) {
                continue;
            }
            for c in b + 1..vertices.len() {
                if neighbor(a, c) && neighbor(b, c) {
                    faces.push(vec![a, b, c]);
                }
            }
        }
    }
    (vertices, faces)
}

fn sphere_points(radius: f64, segments: i32) -> Vec<DVec3> {
    let mesh = Manifold::sphere(radius, segments).get_mesh_gl64(-1);
    (0..mesh.num_vert())
        .map(|index| DVec3::from_array(mesh.get_vert_pos(index)))
        .collect()
}

fn kernel(point: DVec3) -> Vec3 {
    Vec3::new(point.x, point.y, point.z)
}

fn sorted(mut edge: [usize; 2]) -> [usize; 2] {
    edge.sort_unstable();
    edge
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{self, Object, Scene, Shape},
        svg,
    };

    #[test]
    fn every_rpg_preset_numbers_and_exports_as_a_watertight_solid() {
        let directory = tempfile::tempdir().unwrap();
        for kind in Kind::ALL {
            let mut die = Die::new(kind);
            let blank = die
                .solid()
                .unwrap_or_else(|error| panic!("{kind:?}: {error:#}"));
            die.number_faces();
            assert!(
                die.faces
                    .iter()
                    .all(|face| matches!(face.mark, Mark::Text(_)))
            );
            let blank_faces = die.blank();
            for (index, (face, settings)) in blank_faces.faces.iter().zip(&die.faces).enumerate() {
                let orientation =
                    face.basis() * DMat3::from_rotation_z(face.mark_angle(settings).to_radians());
                if kind.has_length_modifier() {
                    let tip = face
                        .indices
                        .iter()
                        .copied()
                        .find(|&index| index < 2)
                        .unwrap();
                    let direction = (blank_faces.vertices[tip] - face.center).normalize();
                    let tip_axis = if kind == Kind::D00 {
                        orientation.x_axis
                    } else {
                        orientation.y_axis
                    };
                    assert!(
                        direction.dot(tip_axis) > 0.999_999,
                        "{kind:?} face {}",
                        index + 1
                    );
                } else if !matches!(kind, Kind::D4Infinity | Kind::D12Rhombic) {
                    assert!(
                        Face::edges(&face.indices).any(|[a, b]| {
                            let edge =
                                (blank_faces.vertices[b] - blank_faces.vertices[a]).normalize();
                            edge.dot(orientation.x_axis).abs() > 0.999
                        }),
                        "{kind:?} face {}",
                        index + 1
                    );
                }
            }
            let numbered = die
                .solid()
                .unwrap_or_else(|error| panic!("{kind:?}: {error:#}"));
            assert!(numbered.volume() < blank.volume(), "{kind:?}");
            let fitted = die.fitted_blank().unwrap();
            assert!(
                fitted.volume() > 0. && fitted.volume() < numbered.volume(),
                "{kind:?}"
            );
            assert!(
                fitted.difference(&numbered).volume().abs() < 1e-6,
                "{kind:?}"
            );
            for indicator in [Indicator::Dot, Indicator::Underline] {
                let mut has_indicator = false;
                for face in &mut die.faces {
                    if matches!(&face.mark, Mark::Text(number) if number == "6" || number == "9") {
                        face.orientation.kind = indicator;
                        has_indicator = true;
                    }
                }
                if has_indicator {
                    let marked = die
                        .solid()
                        .unwrap_or_else(|error| panic!("{kind:?} {indicator:?}: {error:#}"));
                    assert!(
                        marked.volume() < numbered.volume(),
                        "{kind:?} {indicator:?}"
                    );
                }
            }
            let mut scene = Scene::default();
            scene.objects.push(Object::new(Shape::Die(die), [0.; 3]));
            let stl = directory.path().join(format!("{}.stl", kind.name()));
            model::export(&scene, &stl).unwrap_or_else(|error| panic!("{kind:?}: {error:#}"));
            model::import(&stl).unwrap_or_else(|error| panic!("{kind:?}: {error:#}"));
        }
    }

    #[test]
    fn fitted_blank_clears_the_deepest_engraving_and_ignores_relief() {
        let mut die = Die::new(Kind::D6);
        die.number_faces();
        die.bumpers = true;
        die.faces[0].depth = Some(2.);
        die.faces[0].raised = true;
        die.faces[1].depth = Some(1.);
        die.faces[1].mark = Mark::Blank;
        let svg = model::mesh_object("dot", Manifold::cylinder(1., 1., 1., 16)).unwrap();
        let Shape::Mesh(mesh) = svg.shape else {
            panic!("expected mesh")
        };
        die.faces[1].additional_svg = Some(AdditionalSvg::new(svg.name, mesh));
        die.faces[2].depth = Some(3.);
        die.faces[2].mark = Mark::Blank;

        let fitted = die.fitted_blank().unwrap();
        assert!((fitted.volume() - (die.size - 2.).powi(3)).abs() < 1e-8);
        assert!(fitted.difference(&die.solid().unwrap()).volume().abs() < 1e-6);
    }

    #[test]
    fn fitted_blank_uses_the_rounded_die_with_its_custom_length() {
        let mut die = Die::new(Kind::D10);
        die.rounding = 0.35;
        die.length_modifier = Some(32.);
        die.number_faces();
        die.faces[2].depth = Some(0.9);
        let fitted = die.fitted_blank().unwrap();
        let source = die.solid().unwrap();
        let original = die.unmarked_body(&die.blank());
        let fitted_bounds = fitted.bounding_box();
        let original_bounds = original.bounding_box();
        let scale = (fitted_bounds.max.x - fitted_bounds.min.x)
            / (original_bounds.max.x - original_bounds.min.x);
        assert!(scale > 0. && scale < 1.);
        assert!((fitted.volume() - original.volume() * scale.powi(3)).abs() < 1e-6);
        assert!(fitted.difference(&source).volume().abs() < 1e-6);
    }

    #[test]
    fn crystal_lengths_and_trapezohedron_modifier_change_only_the_intended_dimensions() {
        let mut crystal = Die::new(Kind::D4Crystal);
        let blank = crystal.blank();
        assert!((blank.vertices[8].distance(blank.vertices[9]) - 28.6).abs() < 1e-8);
        crystal.crystal_body_length = 1.8;
        crystal.crystal_point_length = 0.6;
        let blank = crystal.blank();
        assert!((blank.vertices[8].distance(blank.vertices[9]) - 39.).abs() < 1e-8);
        assert!((blank.vertices[0].distance(blank.vertices[3]) - 23.4).abs() < 1e-8);
        crystal.number_faces();
        assert!(crystal.solid().is_ok());

        for kind in [Kind::D10, Kind::D00] {
            let mut die = Die::new(kind);
            let blank = die.blank();
            let expected = if kind == Kind::D10 {
                26.74653707
            } else {
                23.92558049
            };
            assert!((blank.vertices[0].distance(blank.vertices[1]) - expected).abs() < 1e-7);
            die.number_faces();
            die.length_modifier = Some(die.length_modifier() + 8.);
            let modified = die.blank();
            assert!(modified.vertices[0].distance(modified.vertices[1]) > expected);
            assert!((modified.vertices[0].distance(modified.vertices[2]) - die.size).abs() < 1e-8);
            for (face, settings) in modified.faces.iter().zip(&die.faces) {
                let tip = face
                    .indices
                    .iter()
                    .copied()
                    .find(|&index| index < 2)
                    .unwrap();
                let direction = (modified.vertices[tip] - face.center).normalize();
                let orientation =
                    face.basis() * DMat3::from_rotation_z(face.mark_angle(settings).to_radians());
                let tip_axis = if kind == Kind::D00 {
                    orientation.x_axis
                } else {
                    orientation.y_axis
                };
                assert!(direction.dot(tip_axis) > 0.999_999);
            }
            assert!(die.solid().is_ok());
            let json = serde_json::to_string(&die).unwrap();
            assert_eq!(die, serde_json::from_str(&json).unwrap());
            die.length_modifier = Some(1_000_000.);
            assert!(die.solid().is_err());
        }
    }

    #[test]
    fn numbers_point_away_from_the_reference_base_edges() {
        // For each number in ascending order, the neighbor across its baseline in the STL.
        let cases: &[(Kind, &[usize])] = &[
            (Kind::D6, &[2, 3, 1, 5, 6, 4]),
            (Kind::D8, &[4, 3, 2, 1, 8, 7, 6, 5]),
            (Kind::D12, &[4, 1, 12, 1, 1, 1, 12, 12, 12, 1, 12, 9]),
            (
                Kind::D20,
                &[
                    13, 20, 19, 14, 13, 14, 1, 20, 19, 8, 13, 2, 1, 20, 7, 8, 7, 2, 1, 8,
                ],
            ),
        ];
        for &(kind, below) in cases {
            let mut die = Die::new(kind);
            let blank = die.blank();
            let vertices = &blank.vertices;
            die.number_faces();
            for (face, settings) in blank.faces.iter().zip(&die.faces) {
                let Mark::Text(number) = &settings.mark else {
                    panic!("expected an auto-numbered face");
                };
                let neighbor = below[number.parse::<usize>().unwrap() - 1].to_string();
                let neighbor_index = die
                    .faces
                    .iter()
                    .position(
                        |settings| matches!(&settings.mark, Mark::Text(text) if text == &neighbor),
                    )
                    .unwrap();
                let edge: Vec<_> = face
                    .indices
                    .iter()
                    .copied()
                    .filter(|corner| blank.faces[neighbor_index].indices.contains(corner))
                    .collect();
                assert_eq!(
                    edge.len(),
                    2,
                    "{kind:?} face {number} should border {neighbor}"
                );
                let expected_up =
                    (face.center - vertices[edge[0]].midpoint(vertices[edge[1]])).normalize();
                let actual_up = number_up(face, settings);
                assert!(
                    actual_up.dot(expected_up) > 0.999_999,
                    "{kind:?} face {number}"
                );
            }
        }
    }

    fn number_up(face: &Face, settings: &FaceSettings) -> DVec3 {
        face.basis() * DMat3::from_rotation_z(face.mark_angle(settings).to_radians()) * DVec3::Y
    }

    #[test]
    fn alternate_presets_follow_the_reference_number_directions() {
        let rhombic_up = [
            DVec3::Y,
            DVec3::NEG_X + DVec3::Z,
            DVec3::NEG_X - DVec3::Z,
            DVec3::X - DVec3::Z,
            DVec3::Y,
            DVec3::X + DVec3::Z,
            DVec3::X + DVec3::Z,
            DVec3::NEG_Y,
            DVec3::X - DVec3::Z,
            DVec3::NEG_X - DVec3::Z,
            DVec3::NEG_X + DVec3::Z,
            DVec3::Y,
        ];
        for kind in [
            Kind::D4Crystal,
            Kind::D4Infinity,
            Kind::D4Pyramid,
            Kind::D12Rhombic,
        ] {
            let mut die = Die::new(kind);
            let blank = die.blank();
            die.number_faces();
            for (face, settings) in blank.faces.iter().zip(&die.faces) {
                let Mark::Text(number) = &settings.mark else {
                    panic!("expected an auto-numbered face");
                };
                let up = match kind {
                    Kind::D4Crystal => DVec3::NEG_Y,
                    Kind::D4Infinity if matches!(number.as_str(), "1" | "4") => DVec3::Y,
                    Kind::D4Infinity => DVec3::NEG_Y,
                    Kind::D4Pyramid => {
                        let [a, b] = Face::edges(&face.indices)
                            .min_by(|a, b| {
                                let lengths = [a, b].map(|edge| {
                                    blank.vertices[edge[0]]
                                        .distance_squared(blank.vertices[edge[1]])
                                });
                                lengths[0].total_cmp(&lengths[1])
                            })
                            .unwrap();
                        blank.vertices[a].midpoint(blank.vertices[b]) - face.center
                    }
                    Kind::D12Rhombic => rhombic_up[number.parse::<usize>().unwrap() - 1],
                    _ => unreachable!(),
                };
                assert!(
                    number_up(face, settings).dot(up.normalize()) > 0.999_999,
                    "{kind:?} face {number}"
                );
            }
        }
    }

    #[test]
    fn older_dice_keep_their_shape_and_manual_number_rotation() {
        for kind in [Kind::D4Crystal, Kind::D10, Kind::D00, Kind::D20] {
            let mut die = Die::new(kind);
            die.size *= 1.25;
            die.faces[0].degrees = 32.;
            let mut data = serde_json::to_value(&die).unwrap();
            for key in [
                "crystal_body_length",
                "crystal_point_length",
                "length_modifier",
            ] {
                data.as_object_mut().unwrap().remove(key);
            }
            for face in data["faces"].as_array_mut().unwrap() {
                face.as_object_mut().unwrap().remove("align_to_tip");
            }
            let reopened: Die = serde_json::from_value(data).unwrap();
            assert_eq!(reopened, die);
            assert_eq!(
                reopened.blank().faces[0].mark_angle(&reopened.faces[0]),
                32.
            );
        }
    }

    #[test]
    fn numbered_faces_support_font_depth_and_both_orientation_marks() {
        let mut die = Die::new(Kind::D20);
        die.number_faces();
        let geometry = die.blank();
        let six = die
            .faces
            .iter()
            .position(|face| face.mark == Mark::Text("6".into()))
            .unwrap();
        let number = die.faces[six].mark.clone();
        let volume = die.solid().unwrap().volume();
        die.faces[six].depth = Some(0.9);
        let deeper = die.solid().unwrap().volume();
        assert!(deeper < volume);
        die.faces[six].orientation.kind = Indicator::Dot;
        let dot = die.solid().unwrap().volume();
        assert!(dot < deeper);
        die.faces[six].orientation.kind = Indicator::Underline;
        assert!(die.solid().unwrap().volume() < deeper);
        die.faces[six].font = Some(TextFont::Hack);
        assert!(die.solid().is_ok());
        die.set_font(TextFont::LibreBaskerville);
        assert!(die.faces.iter().all(|face| face.font.is_none()));
        assert_eq!(die.faces[six].mark, number);

        let one = &geometry.faces[0];
        let adjacent_values: BTreeSet<_> = geometry
            .faces
            .iter()
            .zip(&die.faces)
            .filter(|(face, _)| {
                face.indices
                    .iter()
                    .filter(|index| one.indices.contains(index))
                    .count()
                    == 2
            })
            .filter_map(|(_, face)| match &face.mark {
                Mark::Text(value) => Some(value.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(adjacent_values, BTreeSet::from(["13", "19", "7"]));
    }

    #[test]
    fn underline_uses_the_effective_fonts_glyph() {
        let die = Die::new(Kind::D6);
        let blank = die.blank();
        let face = &blank.faces[0];
        let size = 2. * face.radius * die.mark_size / 100.;
        let height = die.depth + 0.035;
        for font_override in [None, Some(TextFont::LibreBaskerville)] {
            let font = font_override.as_ref().unwrap_or(&die.font);
            let mut settings = FaceSettings {
                mark: Mark::Text("6".into()),
                font: font_override.clone(),
                ..Default::default()
            };
            let plain = die
                .mark_solid(&blank, face, &settings, &BTreeSet::new())
                .unwrap();
            let digit_width = Text {
                content: "6".into(),
                font: font.clone(),
                size,
                depth: height,
            }
            .solid()
            .unwrap()
            .bounding_box();
            let underscore = Text {
                content: "_".into(),
                font: font.clone(),
                size,
                depth: height,
            }
            .solid()
            .unwrap();
            let glyph_bounds = underscore.bounding_box();
            let factor =
                (digit_width.max.x - digit_width.min.x) / (glyph_bounds.max.x - glyph_bounds.min.x);
            settings.orientation.kind = Indicator::Underline;
            let with_underline = die
                .mark_solid(&blank, face, &settings, &BTreeSet::new())
                .unwrap();
            let expected = underscore.volume() * factor.powi(2);
            assert!(
                (with_underline.volume() - plain.volume() - expected).abs() < 1e-8,
                "{}",
                font.name()
            );
        }
    }

    #[test]
    fn bumper_setting_is_shared_by_the_marks_on_each_face() {
        for kind in [Kind::D3, Kind::D4] {
            let count = kind.physical_face_count();
            let mut die = Die::new(kind);
            die.bumpers = true;
            die.faces.iter_mut().for_each(|face| face.bumper = false);
            die.set_face_bumper(count, true);
            assert!(die.faces.iter().step_by(count).all(|face| face.bumper));
            assert_eq!(
                die.bumper_edges(&die.blank()).len(),
                die.blank().faces[0].indices.len()
            );
            die.set_face_bumper(count, false);
            assert!(die.bumper_edges(&die.blank()).is_empty());
        }
    }

    #[test]
    fn older_face_settings_use_the_dies_font_depth_and_have_no_indicator() {
        let face: FaceSettings = serde_json::from_str(r#"{"mark":{"Text":"9"},"degrees":0,"offset":[0,0],"scale":100,"raised":false,"bumper":true}"#).unwrap();
        assert_eq!(face.mark, Mark::Text("9".into()));
        assert_eq!(face.depth, None);
        assert_eq!(face.font, None);
        assert_eq!(face.orientation.kind, Indicator::None);
    }

    #[test]
    fn numbered_d6_and_d20_keep_numbering_and_toggle_bumpers() {
        for (kind, expected_edges) in [(Kind::D6, 12), (Kind::D20, 30)] {
            let mut die = Die::new(kind);
            let blank = die.blank();
            assert_eq!(blank.faces.len(), kind.face_count());
            let original = die.solid().unwrap();
            assert!(original.bounding_box().min.z.abs() < 1e-8);
            assert!((original.bounding_box().max.z - die.size).abs() < 1e-8);
            die.bumpers = true;
            assert_eq!(die.bumper_edges(&die.blank()).len(), expected_edges);
            let bumped = die.solid().unwrap();
            assert_eq!(bumped.status(), manifold_rust::types::Error::NoError);
            assert!(bumped.volume() > original.volume());
            assert!(bumped.bounding_box().min.z.abs() < 1e-8);
            die.number_faces();
            for (i, face) in die.blank().faces.iter().enumerate() {
                assert_eq!(die.face_at(face.center), i);
                let other = blank
                    .faces
                    .iter()
                    .position(|f| f.normal.dot(face.normal) < -0.999_999)
                    .unwrap();
                let number = |j: usize| match &die.faces[j].mark {
                    Mark::Text(n) => n.parse::<usize>().unwrap(),
                    _ => panic!("expected number"),
                };
                assert_eq!(number(i) + number(other), kind.face_count() + 1);
            }
            let engraved = die.solid().unwrap();
            assert_eq!(engraved.status(), manifold_rust::types::Error::NoError);
            assert!(engraved.volume() < bumped.volume());
            let directory = tempfile::tempdir().unwrap();
            let stl = directory.path().join("numbered.stl");
            let mut scene = Scene::default();
            scene
                .objects
                .push(Object::new(Shape::Die(die.clone()), [0.; 3]));
            model::export(&scene, &stl).unwrap();
            model::import(&stl).unwrap();
            die.faces.iter_mut().for_each(|face| face.bumper = false);
            die.faces[0].bumper = true;
            assert_eq!(
                die.bumper_edges(&die.blank()).len(),
                blank.faces[0].indices.len()
            );
            let one_face = die.solid().unwrap();
            assert!(one_face.volume() < engraved.volume());
            die.rounding = 0.6;
            assert!(die.bumper_edges(&die.blank()).is_empty());
            let rounded = die.solid().unwrap();
            assert_eq!(rounded.status(), manifold_rust::types::Error::NoError);
            assert!(rounded.volume() < original.volume());
        }
    }

    #[test]
    fn raised_svg_icon_stays_editable_and_exports_watertight() {
        let dir = tempfile::tempdir().unwrap();
        let svg_path = dir.path().join("badge.svg");
        std::fs::write(&svg_path, r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path fill-rule="evenodd" d="M0 0h10v10H0zM3 3h4v4H3z"/></svg>"#).unwrap();
        let art = svg::Svg::open(&svg_path).unwrap();
        let Shape::Mesh(mesh) = art
            .object(&svg::Settings {
                height: 1.,
                center_on_art: true,
                ..Default::default()
            })
            .unwrap()
            .shape
        else {
            panic!("expected SVG mesh")
        };
        let mut die = Die::new(Kind::D6);
        let plain = die.solid().unwrap();
        die.faces[1].mark = Mark::Svg {
            name: "badge".into(),
            mesh,
        };
        die.faces[1].degrees = 32.;
        die.faces[1].offset = [0.5, 0.2];
        die.faces[1].raised = true;
        die.mark_size = 24.;
        die.faces[1].scale = 250.;
        let detailed = die.solid().unwrap();
        assert!(detailed.volume() > plain.volume());
        assert!((detailed.bounding_box().max.z - die.size - die.depth).abs() < 1e-8);
        let mut oversized = die.clone();
        oversized.faces[1].scale = 1e100;
        assert!(
            format!("{:#}", oversized.solid().err().unwrap()).contains("Mark crosses the edge")
        );
        let project = dir.path().join("dice.workplane");
        let stl = dir.path().join("dice.stl");
        let mut scene = Scene::default();
        scene.objects.push(Object::new(Shape::Die(die), [0.; 3]));
        model::save(&scene, &project).unwrap();
        let reopened = model::open(&project).unwrap();
        assert_eq!(reopened, scene);
        model::export(&reopened, &stl).unwrap();
        model::import(&stl).unwrap();
    }

    #[test]
    fn triangular_engraving_fits_d20_face_with_bumpers() {
        let dir = tempfile::tempdir().unwrap();
        let svg_path = dir.path().join("triangle.svg");
        std::fs::write(&svg_path, r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 87"><path d="M0 87 50 0 100 87Z"/></svg>"#).unwrap();
        let Shape::Mesh(mesh) = svg::Svg::open(&svg_path)
            .unwrap()
            .object(&svg::Settings::default())
            .unwrap()
            .shape
        else {
            panic!("expected SVG mesh")
        };
        let mut die = Die::new(Kind::D20);
        die.bumpers = true;
        let blank = die.solid().unwrap().volume();
        let face = &mut die.faces[19];
        face.mark = Mark::Svg {
            name: "triangle".into(),
            mesh,
        };
        face.scale = 320.;
        face.degrees = -22.76;
        face.offset = [0.7, 1.5];
        let engraved = die.solid().unwrap();
        assert_eq!(engraved.status(), manifold_rust::types::Error::NoError);
        assert!(engraved.volume() < blank);

        die.faces[19].offset[0] = 4.;
        let error = format!("{:#}", die.solid().err().unwrap());
        assert!(error.contains("D20 face 20: Mark crosses the edge"));
    }

    #[test]
    #[cfg(not(target_os = "ios"))]
    fn face_preview_and_offsets_follow_the_upright_face() {
        let mut die = Die::new(Kind::D20);
        die.number_faces();
        let blank = die.blank();
        let index = 19;
        let face = &blank.faces[index];
        let frame = die.face_edit_frame(index);
        assert!(frame.degrees.abs() > 10.);
        let before = die.face_preview(index);
        assert!(
            before
                .outline
                .iter()
                .zip(before.outline.iter().cycle().skip(1))
                .any(|(a, b)| (a.y - b.y).abs() < 1e-8)
        );

        let move_primary = DVec2::new(0.75, -0.5);
        die.faces[index].offset = frame.to_model(move_primary).to_array();
        let profile = Manifold::cube(Vec3::new(2., 1., 1.), true);
        let object = model::mesh_object("badge", profile).unwrap();
        let Shape::Mesh(mesh) = object.shape else {
            panic!("expected mesh");
        };
        let move_artwork = DVec2::new(-1.25, 0.75);
        let mut artwork = AdditionalSvg::new(object.name, mesh);
        artwork.offset = frame.to_model(move_artwork).to_array();
        artwork.degrees = frame.degrees;
        artwork.scale = 40.;
        die.faces[index].additional_svg = Some(artwork);

        let after = die.face_preview(index);
        assert!(after.error.is_none());
        assert_eq!(after.outline, before.outline);
        let original = before.primary.iter().flatten();
        let moved = after.primary.iter().flatten();
        assert_ne!(before.primary.len(), 0);
        assert_eq!(before.primary.len(), after.primary.len());
        for (a, b) in original.zip(moved) {
            assert!((*b - *a).abs_diff_eq(move_primary, 1e-8));
        }

        let span = 2. * face.radius * die.mark_size * 40. / 10_000.;
        let half_extent = DVec2::new(span / 2., span / 4.);
        let empty = (DVec2::splat(f64::INFINITY), DVec2::splat(f64::NEG_INFINITY));
        let extend = |(min, max): (DVec2, DVec2), point| (min.min(point), max.max(point));
        let check_bounds = |(min, max): (DVec2, DVec2)| {
            assert!(min.abs_diff_eq(move_artwork - half_extent, 1e-8));
            assert!(max.abs_diff_eq(move_artwork + half_extent, 1e-8));
        };
        check_bounds(after.additional.into_iter().flatten().fold(empty, extend));

        let solid = die
            .mark_solid(
                &blank,
                face,
                &die.additional_mark(index, face).unwrap(),
                &BTreeSet::new(),
            )
            .unwrap();
        let basis = face.basis().transpose();
        let solid_points = triangles(&solid)
            .flatten()
            .map(|point| frame.to_editor((basis * (point - face.center)).truncate()));
        check_bounds(solid_points.fold(empty, extend));
    }

    #[test]
    fn additional_svg_transforms_independently_and_round_trips() {
        let mut die = Die::new(Kind::D6);
        let face = 1;
        die.faces[face].mark = Mark::Text("2".into());
        let before = die.solid().unwrap().volume();
        let profile = Manifold::cube(Vec3::new(2., 1., 1.), true);
        let object = model::mesh_object("badge", profile).unwrap();
        let Shape::Mesh(mesh) = object.shape else {
            panic!("expected mesh")
        };
        let mut artwork = AdditionalSvg::new(object.name, mesh);
        artwork.offset = [3.5, 2.5];
        let mut legacy = serde_json::to_value(&artwork).unwrap();
        let fields = legacy.as_object_mut().unwrap();
        fields.remove("scale");
        fields.remove("degrees");
        let mut restored: AdditionalSvg = serde_json::from_value(legacy).unwrap();
        assert_eq!(restored, artwork);
        assert_eq!(restored.scale, 25.);
        assert_eq!(restored.degrees, 0.);

        restored.scale = 40.;
        restored.degrees = 90.;
        die.faces[face].additional_svg = Some(restored);
        assert!(die.solid().unwrap().volume() < before);
        let span = die.size * die.mark_size * 40. / 10_000.;

        #[cfg(not(target_os = "ios"))]
        {
            let preview = die.face_preview(face);
            assert!(preview.error.is_none());
            assert!(!preview.primary.is_empty());
            let points = preview.additional.iter().flatten().copied();
            let min = points.clone().fold(DVec2::splat(f64::INFINITY), DVec2::min);
            let max = points.fold(DVec2::splat(f64::NEG_INFINITY), DVec2::max);
            assert!(min.midpoint(max).abs_diff_eq(DVec2::new(3.5, 2.5), 1e-8));
            assert!((max - min).abs_diff_eq(DVec2::new(span / 2., span), 1e-8));
        }

        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("additional.workplane");
        let stl = dir.path().join("additional.stl");
        let mut scene = Scene::default();
        scene
            .objects
            .push(Object::new(Shape::Die(die.clone()), [0.; 3]));
        model::save(&scene, &project).unwrap();
        let reopened = model::open(&project).unwrap();
        assert_eq!(reopened, scene);
        model::export(&reopened, &stl).unwrap();
        model::import(&stl).unwrap();

        die.faces[face].mark = Mark::Blank;
        die.faces[face].raised = true;
        die.faces[face].additional_svg.as_mut().unwrap().offset =
            [die.size / 2. - span * 0.375, 0.];
        let raised_volume = die.solid().unwrap().volume() - die.size.powi(3);
        assert!((raised_volume - span * span / 2. * die.depth).abs() < 1e-8);
        die.faces[face].additional_svg.as_mut().unwrap().degrees = 0.;
        let error = format!("{:#}", die.solid().err().unwrap());
        assert!(error.contains("additional SVG") && error.contains("crosses the edge"));
    }

    #[test]
    #[cfg(not(target_os = "ios"))]
    fn shared_svg_round_trips_with_legacy_overrides_and_hidden_faces() {
        let mut die = Die::new(Kind::D20);
        let shape = model::mesh_object("linework", Manifold::cube(Vec3::new(2., 1., 1.), true))
            .unwrap()
            .shape;
        let Shape::Mesh(mesh) = shape else {
            panic!("expected mesh");
        };
        let mut legacy = AdditionalSvg::new("legacy".into(), Arc::clone(&mesh));
        legacy.degrees = 14.;
        legacy.offset = [0.2, 0.1];
        die.faces[0].additional_svg = Some(legacy.clone());
        let saved = serde_json::to_value(&die).unwrap();
        assert!(saved.get("shared_svg").is_none());
        assert!(saved["faces"][0].get("additional_svg_mode").is_none());
        let mut die: Die = serde_json::from_value(saved).unwrap();
        assert_eq!(die.face_svg_mode(0), FaceSvgMode::Override);
        assert_eq!(die.faces[0].additional_svg.as_ref(), Some(&legacy));

        let mut shared = AdditionalSvg::new("shared".into(), mesh);
        shared.degrees = 12.;
        shared.offset = [-0.5, 0.25];
        die.shared_svg = Some(shared.clone());
        let blank = die.blank();
        let preview = die.face_preview(1);
        for (index, face) in blank.faces.iter().enumerate().skip(1) {
            let mark = die.additional_mark(index, face).unwrap();
            assert!((mark.degrees - face.number_angle - shared.degrees).abs() < 1e-8);
            assert!(
                face.edit_frame(false)
                    .to_editor(mark.offset.into())
                    .abs_diff_eq(shared.offset.into(), 1e-8)
            );
        }
        assert_eq!(
            die.additional_mark(0, &blank.faces[0]).unwrap().offset,
            legacy.offset
        );
        die.set_face_svg_mode(1, FaceSvgMode::Override);
        assert_eq!(die.face_preview(1).additional, preview.additional);
        die.faces[1].additional_svg.as_mut().unwrap().scale = 40.;
        die.faces[2].mark = Mark::Text("3".into());
        die.set_face_svg_mode(2, FaceSvgMode::Hide);
        die.set_face_svg_mode(0, FaceSvgMode::UseShared);
        die.set_face_svg_mode(0, FaceSvgMode::Override);
        assert_eq!(die.faces[0].additional_svg.as_ref(), Some(&legacy));
        let hidden = die.face_preview(2);
        assert!(hidden.additional.is_empty());
        assert!(!hidden.primary.is_empty());
        assert_eq!(die.additional_mark(1, &blank.faces[1]).unwrap().scale, 40.);
        assert_eq!(
            die.additional_mark(3, &blank.faces[3]).unwrap().scale,
            shared.scale
        );
        assert!(die.fitted_blank().unwrap().volume() < die.unmarked_body(&blank).volume());

        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("shared.workplane");
        let stl = dir.path().join("shared.stl");
        let mut scene = Scene::default();
        scene.objects.push(Object::new(Shape::Die(die), [0.; 3]));
        model::save(&scene, &project).unwrap();
        let reopened = model::open(&project).unwrap();
        assert_eq!(scene, reopened);
        model::export(&reopened, &stl).unwrap();
        model::import(&stl).unwrap();
    }

    #[test]
    #[cfg(not(target_os = "ios"))]
    fn shared_svg_is_placed_once_per_physical_face() {
        for kind in [Kind::D3, Kind::D4] {
            let mut die = Die::new(kind);
            let object =
                model::mesh_object("badge", Manifold::cube(Vec3::new(2., 1., 1.), true)).unwrap();
            let Shape::Mesh(mesh) = object.shape else {
                panic!("expected mesh");
            };
            die.shared_svg = Some(AdditionalSvg::new(object.name, mesh));
            let count = kind.physical_face_count();
            let blank = die.blank();
            for (index, face) in blank.faces.iter().enumerate() {
                assert_eq!(die.additional_mark(index, face).is_some(), index < count);
                assert_eq!(die.face_preview(index).additional.len(), 2);
            }
            assert!(die.solid().is_ok());

            die.set_face_svg_mode(count, FaceSvgMode::Hide);
            assert!(die.face_preview(0).additional.is_empty());
            assert!(die.face_preview(count).additional.is_empty());
            assert_eq!(die.face_preview(1).additional.len(), 2);
        }
    }
}
