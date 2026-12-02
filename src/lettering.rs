use std::{
    fs::File,
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    path::Path,
    sync::{Arc, OnceLock},
};

use anyhow::{Context, Result, ensure};
use kurbo::{BezPath, Point, Rect, Shape as _};
use manifold_rust::manifold::Manifold;
use serde::{Deserialize, Serialize};
use ttf_parser::{Face, OutlineBuilder};

use crate::svg::{Profile, extrude, filled_section};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextFont {
    #[default]
    Hack,
    UbuntuLight,
    LibreBaskerville,
    Custom(Arc<CustomFont>),
}

impl TextFont {
    pub const ALL: [Self; 3] = [Self::Hack, Self::UbuntuLight, Self::LibreBaskerville];
    pub const LIBRE_BASKERVILLE: &'static [u8] =
        include_bytes!("../assets/fonts/LibreBaskerville.ttf");

    pub fn name(&self) -> &str {
        match self {
            Self::Hack => "Hack",
            Self::UbuntuLight => "Ubuntu Light",
            Self::LibreBaskerville => "Libre Baskerville",
            Self::Custom(font) => &font.name,
        }
    }

    fn face(&self) -> Result<Face<'_>> {
        static HACK: OnceLock<Face<'static>> = OnceLock::new();
        static UBUNTU: OnceLock<Face<'static>> = OnceLock::new();
        static BASKERVILLE: OnceLock<Face<'static>> = OnceLock::new();
        let (cache, data) = match self {
            Self::Hack => (&HACK, epaint_default_fonts::HACK_REGULAR),
            Self::UbuntuLight => (&UBUNTU, epaint_default_fonts::UBUNTU_LIGHT),
            Self::LibreBaskerville => (&BASKERVILLE, Self::LIBRE_BASKERVILLE),
            Self::Custom(font) => return font.face(),
        };
        Ok(cache
            .get_or_init(|| Face::parse(data, 0).expect("bundled lettering font"))
            .clone())
    }
}

const MAX_FONT_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub struct CustomFont {
    name: String,
    #[serde(with = "font_bytes")]
    data: Vec<u8>,
    #[serde(skip)]
    preview_id: OnceLock<u64>,
}

impl PartialEq for CustomFont {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.data == other.data
    }
}

impl Eq for CustomFont {}

impl CustomFont {
    pub fn open(path: &Path) -> Result<Self> {
        let mut data = Vec::new();
        File::open(path)?
            .take(MAX_FONT_BYTES + 1)
            .read_to_end(&mut data)?;
        let mut font = Self {
            name: path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            data,
            preview_id: OnceLock::new(),
        };
        let face = font.face()?;
        if let Some(name) = face
            .names()
            .into_iter()
            .filter(|name| name.name_id == ttf_parser::name_id::FULL_NAME)
            .filter_map(|name| name.to_string())
            .find(|name| !name.trim().is_empty())
        {
            font.name = name;
        }
        Ok(font)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    pub fn preview_name(&self) -> String {
        let id = self.preview_id.get_or_init(|| {
            let mut hash = DefaultHasher::new();
            self.data.hash(&mut hash);
            hash.finish()
        });
        format!("Workplane font {id:016x}")
    }

    pub fn face(&self) -> Result<Face<'_>> {
        ensure!(
            self.data.len() as u64 <= MAX_FONT_BYTES,
            "Font exceeds 32 MiB"
        );
        ensure!(
            ttf_parser::fonts_in_collection(&self.data).is_none(),
            "Choose a single .ttf or .otf font"
        );
        let face =
            Face::parse(&self.data, 0).map_err(|error| anyhow::anyhow!("Invalid font: {error}"))?;
        let tables = face.tables();
        ensure!(
            tables.glyf.is_some() || tables.cff.is_some() || tables.cff2.is_some(),
            "The font has no vector outlines"
        );
        Ok(face)
    }
}

mod font_bytes {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&base64::display::Base64Display::new(bytes, &STANDARD))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let data = String::deserialize(deserializer)?;
        if data.len() as u64 > super::MAX_FONT_BYTES.div_ceil(3) * 4 {
            return Err(D::Error::custom("Font exceeds 32 MiB"));
        }
        STANDARD.decode(data).map_err(D::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub content: String,
    pub size: f64,
    pub depth: f64,
    #[serde(default)]
    pub font: TextFont,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            content: "Text".into(),
            size: 5.,
            depth: 1.,
            font: TextFont::default(),
        }
    }
}

impl Text {
    pub fn solid(&self) -> Result<Manifold> {
        ensure!(
            (0.1..=1_000.).contains(&self.size),
            "Letter height must be 0.1–1,000 mm"
        );
        ensure!(
            (0.1..=10_000.).contains(&self.depth),
            "Depth must be 0.1–10,000 mm"
        );
        ensure!(
            self.content.chars().count() <= 128,
            "Use up to 128 characters"
        );
        let font = self.font.face()?;
        let mut advance = 0.;
        let mut bounds: Option<Rect> = None;
        let mut profiles = Vec::new();
        for character in self.content.trim().chars() {
            let glyph = font
                .glyph_index(character)
                .with_context(|| format!("{} has no glyph for {character:?}", self.font.name()))?;
            let mut outline = GlyphOutline {
                advance,
                path: BezPath::new(),
            };
            if font.outline_glyph(glyph, &mut outline).is_some() {
                let glyph_bounds = outline.path.bounding_box();
                bounds = Some(bounds.map_or(glyph_bounds, |bounds| bounds.union(glyph_bounds)));
                profiles.push(Profile::nonzero(outline.path));
            }
            advance += f64::from(font.glyph_hor_advance(glyph).unwrap_or_default());
        }
        let bounds = bounds.context("Enter at least one visible character")?;
        let scale = self.size / bounds.height();
        ensure!(
            bounds.width() * scale <= 10_000.,
            "Text is wider than 10,000 mm"
        );
        let section = filled_section(&profiles, bounds.center(), scale)?;
        ensure!(
            !section.is_empty(),
            "Text is too small to create an outline"
        );
        Ok(extrude(&section, self.depth))
    }
}

struct GlyphOutline {
    advance: f64,
    path: BezPath,
}

impl GlyphOutline {
    fn point(&self, x: f32, y: f32) -> Point {
        Point::new(self.advance + f64::from(x), f64::from(y))
    }
}

impl OutlineBuilder for GlyphOutline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.point(x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.point(x, y));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.path.quad_to(self.point(x1, y1), self.point(x, y));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.path
            .curve_to(self.point(x1, y1), self.point(x2, y2), self.point(x, y));
    }

    fn close(&mut self) {
        self.path.close_path();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fonts_change_the_outline_and_legacy_text_uses_hack() {
        let legacy: Text =
            serde_json::from_str(r#"{"content":"Aa8","size":5.0,"depth":1.0}"#).unwrap();
        assert_eq!(legacy.font, TextFont::Hack);
        let mut widths = Vec::new();
        for font in TextFont::ALL {
            let text = Text {
                font,
                ..legacy.clone()
            };
            let reopened: Text =
                serde_json::from_str(&serde_json::to_string(&text).unwrap()).unwrap();
            assert_eq!(reopened, text);
            let solid = reopened.solid().unwrap();
            assert!(solid.volume() > 0.);
            let bounds = solid.bounding_box();
            assert!((bounds.max.y - bounds.min.y - 5.).abs() < 0.001);
            widths.push(bounds.max.x - bounds.min.x);
        }
        assert!((widths[0] - widths[1]).abs() > 0.02);
        assert!((widths[1] - widths[2]).abs() > 0.02);
        assert!((widths[0] - widths[2]).abs() > 0.02);
    }
}
