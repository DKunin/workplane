// The desktop model also exposes desktop-only editing helpers.
#![allow(dead_code)]

#[path = "../../../src/dice.rs"]
mod dice;
#[path = "../../../src/font_library.rs"]
mod font_library;
#[path = "../../../src/lettering.rs"]
mod lettering;
#[path = "../../../src/model.rs"]
mod model;
#[path = "../../../src/svg.rs"]
mod svg;

use std::{
    ffi::{CStr, CString, c_char},
    path::Path,
    ptr,
};

use anyhow::{Context, Result, ensure};
use dice::{Die, Indicator, Kind, Mark};
use font_library::FontLibrary;
use glam::DVec3;
use lettering::TextFont;
use model::{Object, Scene, Shape};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Command {
    State,
    FontLibrary {
        path: String,
    },
    ImportFont {
        path: String,
    },
    New,
    Open {
        path: String,
    },
    Save {
        path: String,
    },
    Export {
        path: String,
    },
    Add {
        kind: Kind,
    },
    Delete,
    Select {
        index: usize,
    },
    Face {
        face: usize,
    },
    Pick {
        index: usize,
        point: [f64; 3],
    },
    Number,
    EditDie {
        settings: DieSettings,
    },
    EditFace {
        settings: FaceSettings,
        preview: bool,
    },
    ImportSvg {
        path: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DieSettings {
    size: f64,
    rounding: f64,
    depth: f64,
    mark_size: f64,
    bumpers: bool,
    bumper_width: f64,
    length_modifier: Option<f64>,
    body_length: f64,
    point_length: f64,
    font: Option<String>,
    x: f64,
    y: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FaceSettings {
    content: String,
    mode: String,
    raised: bool,
    font: Option<String>,
    depth: Option<f64>,
    scale: f64,
    degrees: f64,
    x: f64,
    y: f64,
    indicator: Indicator,
    indicator_size: f64,
    indicator_x: f64,
    indicator_y: f64,
    bumper: bool,
}

#[derive(Default)]
pub struct Workshop {
    scene: Scene,
    selected: Option<usize>,
    face: usize,
    fonts: Option<FontLibrary>,
}

impl Workshop {
    fn select(&mut self, index: usize) -> Result<()> {
        ensure!(index < self.scene.objects.len(), "Object no longer exists");
        self.selected = Some(index);
        self.face = 0;
        Ok(())
    }

    fn edit(
        &mut self,
        preview: bool,
        update: impl FnOnce(&mut Object, &mut Die) -> Result<()>,
    ) -> Result<Value> {
        let index = self.selected.context("Select a die first")?;
        let mut object = self.scene.objects[index].clone();
        let Shape::Die(mut die) = object.shape.clone() else {
            anyhow::bail!("Select an editable die")
        };
        update(&mut object, &mut die)?;
        object.shape = Shape::Die(die);
        let mesh = mesh_for(&object, index)?;
        if !preview {
            self.scene.objects[index] = object;
        }
        Ok(self.describe(Some(vec![mesh]), false))
    }

    fn execute(&mut self, command: Command) -> Result<Value> {
        match command {
            Command::State => self.full_state(),
            Command::FontLibrary { path } => {
                self.fonts = Some(FontLibrary::open(path.into())?);
                Ok(self.describe(None, false))
            }
            Command::ImportFont { path } => {
                self.fonts
                    .as_mut()
                    .context("Could not open the font library")?
                    .add(Path::new(&path))?;
                Ok(self.describe(None, false))
            }
            Command::New => {
                self.scene = Scene::default();
                self.selected = None;
                self.face = 0;
                self.full_state()
            }
            Command::Open { path } => {
                let scene = model::open(Path::new(&path))?;
                let meshes = all_meshes(&scene)?;
                self.scene = scene;
                self.selected = (!self.scene.objects.is_empty()).then_some(0);
                self.face = 0;
                Ok(self.describe(Some(meshes), true))
            }
            Command::Save { path } => {
                model::save(&self.scene, Path::new(&path))?;
                Ok(self.describe(None, false))
            }
            Command::Export { path } => {
                model::export(&self.scene, Path::new(&path))?;
                Ok(self.describe(None, false))
            }
            Command::Add { kind } => {
                let mut die = Die::new(kind);
                die.number_faces();
                let x = self
                    .scene
                    .objects
                    .last()
                    .map_or(0., |object| object.position[0] + 36.);
                let object = Object::new(Shape::Die(die), [x, 0., 0.]);
                let index = self.scene.objects.len();
                let mesh = mesh_for(&object, index)?;
                self.scene.objects.push(object);
                self.select(index)?;
                Ok(self.describe(Some(vec![mesh]), false))
            }
            Command::Delete => {
                if let Some(index) = self.selected {
                    self.scene.objects.remove(index);
                    self.selected = (!self.scene.objects.is_empty())
                        .then_some(index.min(self.scene.objects.len().saturating_sub(1)));
                    self.face = 0;
                }
                self.full_state()
            }
            Command::Select { index } => {
                self.select(index)?;
                Ok(self.describe(None, false))
            }
            Command::Face { face } => {
                let die = self.current_die().context("Select a die first")?;
                ensure!(face < die.faces.len(), "Face does not exist");
                self.face = face;
                Ok(self.describe(None, false))
            }
            Command::Pick { index, point } => {
                self.select(index)?;
                let object = &self.scene.objects[index];
                if let Shape::Die(die) = &object.shape {
                    let local = object.linear_transform().inverse()
                        * (DVec3::from_array(point) - DVec3::from_array(object.position));
                    self.face = die.face_at(local);
                }
                Ok(self.describe(None, false))
            }
            Command::Number => self.edit(false, |_, die| {
                die.number_faces();
                Ok(())
            }),
            Command::EditDie { settings } => {
                let font = settings
                    .font
                    .as_deref()
                    .map(|key| self.resolve_font(key))
                    .transpose()?;
                self.edit(false, |object, die| {
                    die.size = settings.size;
                    die.rounding = settings.rounding;
                    die.depth = settings.depth;
                    die.mark_size = settings.mark_size;
                    die.bumpers = settings.bumpers;
                    die.bumper_width = settings.bumper_width;
                    die.length_modifier = settings.length_modifier;
                    die.crystal_body_length = settings.body_length;
                    die.crystal_point_length = settings.point_length;
                    if let Some(font) = font {
                        die.set_font(font);
                    }
                    object.position[0] = settings.x;
                    object.position[1] = settings.y;
                    Ok(())
                })
            }
            Command::EditFace { settings, preview } => {
                let font = settings
                    .font
                    .as_deref()
                    .map(|key| self.resolve_font(key))
                    .transpose()?;
                let index = self.face;
                self.edit(preview, |_, die| {
                    let face = &mut die.faces[index];
                    face.mark = match settings.mode.as_str() {
                        "text" if !settings.content.trim().is_empty() => {
                            Mark::Text(settings.content)
                        }
                        "svg" if matches!(face.mark, Mark::Svg { .. }) => face.mark.clone(),
                        "blank" | "text" => Mark::Blank,
                        _ => anyhow::bail!("Choose SVG artwork from Files"),
                    };
                    face.raised = settings.raised;
                    face.font = font;
                    face.depth = settings.depth;
                    face.scale = settings.scale;
                    face.degrees = settings.degrees;
                    face.offset = [settings.x, settings.y];
                    face.orientation.kind = settings.indicator;
                    face.orientation.size = settings.indicator_size;
                    face.orientation.offset = [settings.indicator_x, settings.indicator_y];
                    die.set_face_bumper(index, settings.bumper);
                    Ok(())
                })
            }
            Command::ImportSvg { path } => {
                let index = self.face;
                self.edit(false, |_, die| {
                    let art = svg::Svg::open(Path::new(&path))?;
                    let [width, height] = art.dimensions(100.);
                    let object = art.object(&svg::Settings {
                        height: 1.,
                        center_on_art: true,
                        scale_percent: (2500. / width.max(height)).clamp(0.001, 100_000.),
                        ..Default::default()
                    })?;
                    let Shape::Mesh(mesh) = object.shape else {
                        anyhow::bail!("SVG is empty")
                    };
                    die.faces[index].mark = Mark::Svg {
                        name: object.name,
                        mesh,
                    };
                    Ok(())
                })
            }
        }
    }

    fn current_die(&self) -> Option<&Die> {
        match &self.scene.objects.get(self.selected?)?.shape {
            Shape::Die(die) => Some(die),
            _ => None,
        }
    }

    fn resolve_font(&self, key: &str) -> Result<TextFont> {
        self.available_fonts()
            .into_iter()
            .find(|font| font_key(font) == key)
            .context("Font is unavailable")
    }

    fn available_fonts(&self) -> Vec<TextFont> {
        let mut choices = TextFont::ALL.to_vec();
        if let Some(library) = &self.fonts {
            choices.extend(library.fonts().iter().cloned().map(TextFont::Custom));
        }
        if let Some(die) = self.current_die() {
            for font in std::iter::once(&die.font)
                .chain(die.faces.iter().filter_map(|face| face.font.as_ref()))
            {
                if !choices.contains(font) {
                    choices.push(font.clone());
                }
            }
        }
        choices
    }

    fn full_state(&self) -> Result<Value> {
        Ok(self.describe(Some(all_meshes(&self.scene)?), true))
    }

    fn describe(&self, meshes: Option<Vec<Value>>, replace: bool) -> Value {
        let edited = self.current_die().map(|die| {
            let face = &die.faces[self.face];
            let (mode, content) = match &face.mark {
                Mark::Blank => ("blank", ""),
                Mark::Text(text) => ("text", text.as_str()),
                Mark::Svg { name, .. } => ("svg", name.as_str()),
            };
            let position = self.scene.objects[self.selected.unwrap()].position;
            json!({
                "kind": die.kind, "name": die.kind.name(), "size": die.size, "rounding": die.rounding,
                "depth": die.depth, "markSize": die.mark_size, "bumpers": die.bumpers, "bumperWidth": die.bumper_width,
                "lengthModifier": die.kind.has_length_modifier().then(|| die.length_modifier()),
                "lengthModifierOverride": die.length_modifier,
                "bodyLength": die.crystal_body_length, "pointLength": die.crystal_point_length,
                "x": position[0], "y": position[1], "font": font_key(&die.font),
                "faceCount": die.faces.len(), "face": self.face,
                "mark": {
                    "mode": mode, "content": content, "raised": face.raised,
                    "font": face.font.as_ref().map(font_key), "depth": face.depth,
                    "scale": face.scale, "degrees": face.degrees, "x": face.offset[0], "y": face.offset[1],
                    "indicator": face.orientation.kind, "indicatorSize": face.orientation.size,
                    "indicatorX": face.orientation.offset[0], "indicatorY": face.orientation.offset[1],
                    "bumper": face.bumper,
                },
            })
        });
        #[cfg(target_os = "ios")]
        let outline = self
            .current_die()
            .and_then(|die| die.face_outline(self.face))
            .map(|points| {
                let object = &self.scene.objects[self.selected.unwrap()];
                points
                    .into_iter()
                    .map(|point| {
                        (object.linear_transform() * point + DVec3::from_array(object.position))
                            .to_array()
                    })
                    .collect::<Vec<_>>()
            });
        #[cfg(not(target_os = "ios"))]
        let outline: Option<Vec<[f64; 3]>> = None;
        json!({
            "selected": self.selected,
            "objects": self.scene.objects.iter().map(|object| object.name.as_str()).collect::<Vec<_>>(),
            "die": edited, "meshes": meshes, "replace": replace, "outline": outline,
            "fonts": self.available_fonts().iter().map(|font| json!({"id":font_key(font), "name":font.name()})).collect::<Vec<_>>(),
        })
    }
}

fn font_key(font: &TextFont) -> String {
    match font {
        TextFont::Hack => "Hack".into(),
        TextFont::UbuntuLight => "UbuntuLight".into(),
        TextFont::LibreBaskerville => "LibreBaskerville".into(),
        TextFont::Custom(font) => font.preview_name(),
    }
}

fn mesh_for(object: &Object, index: usize) -> Result<Value> {
    let body = object.solid()?;
    let mesh = body.get_mesh_gl64(-1);
    let vertices: Vec<_> = (0..mesh.num_vert())
        .flat_map(|i| mesh.get_vert_pos(i).map(|value| value as f32))
        .collect();
    let triangles: Vec<_> = (0..mesh.num_tri())
        .flat_map(|i| mesh.get_tri_verts(i).map(|index| index as u32))
        .collect();
    Ok(json!({ "index": index, "vertices": vertices, "triangles": triangles }))
}

fn all_meshes(scene: &Scene) -> Result<Vec<Value>> {
    scene
        .objects
        .iter()
        .enumerate()
        .map(|(index, object)| mesh_for(object, index))
        .collect()
}

#[unsafe(no_mangle)]
pub extern "C" fn workplane_create() -> *mut Workshop {
    Box::into_raw(Box::new(Workshop::default()))
}

/// Execute one JSON command and return an owned JSON response.
///
/// # Safety
/// The workshop must come from `workplane_create` and be exclusively accessible for
/// this call. The request must be a readable, NUL-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn workplane_send(
    workshop: *mut Workshop,
    request: *const c_char,
) -> *mut c_char {
    if workshop.is_null() || request.is_null() {
        return ptr::null_mut();
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let command = serde_json::from_slice(unsafe { CStr::from_ptr(request) }.to_bytes())?;
        unsafe { &mut *workshop }.execute(command)
    }));
    let response = match result {
        Ok(Ok(value)) => json!({ "state": value }),
        Ok(Err(error)) => json!({ "error": format!("{error:#}") }),
        Err(_) => json!({ "error": "Geometry calculation failed" }),
    };
    CString::new(response.to_string()).map_or(ptr::null_mut(), CString::into_raw)
}

/// # Safety
/// A non-null pointer must be an unfreed response from `workplane_send`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn workplane_free_string(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}

/// # Safety
/// A non-null pointer must come from `workplane_create` and must have no other users.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn workplane_destroy(workshop: *mut Workshop) {
    if !workshop.is_null() {
        drop(unsafe { Box::from_raw(workshop) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(workshop: &mut Workshop, data: Value) -> Result<Value> {
        workshop.execute(serde_json::from_value(data)?)
    }

    #[test]
    fn mobile_face_preview_commit_project_roundtrip_and_export() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("Sample.workplane");
        let mesh = directory.path().join("Sample.stl");
        let mut workshop = Workshop::default();
        let added = command(&mut workshop, json!({ "op": "add", "kind": "D6" })).unwrap();
        assert_eq!(added["die"]["mark"]["content"], "1");
        assert!(
            !added["meshes"][0]["triangles"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        let mut draft = added["die"]["mark"].clone();
        draft["content"] = json!("9");
        draft["font"] = json!("LibreBaskerville");
        draft["depth"] = json!(0.7);
        draft["indicator"] = json!("Underline");
        let preview = command(
            &mut workshop,
            json!({
                "op": "editFace", "preview": true, "settings": draft
            }),
        )
        .unwrap();
        assert_ne!(preview["meshes"], added["meshes"]);
        assert_eq!(
            workshop.describe(None, false)["die"]["mark"]["content"],
            "1"
        );

        let applied = command(
            &mut workshop,
            json!({
                "op": "editFace", "preview": false, "settings": draft
            }),
        )
        .unwrap();
        assert_eq!(applied["die"]["mark"], draft);
        command(&mut workshop, json!({ "op": "save", "path": project })).unwrap();

        let mut reopened = Workshop::default();
        let restored = command(&mut reopened, json!({ "op": "open", "path": project })).unwrap();
        assert_eq!(restored["die"]["mark"], draft);
        command(&mut reopened, json!({ "op": "export", "path": mesh })).unwrap();
        assert!(!model::import(&mesh).unwrap().solid().unwrap().is_empty());

        let mut invalid = draft;
        invalid["depth"] = json!(1000);
        assert!(
            command(
                &mut reopened,
                json!({
                    "op": "editFace", "preview": false, "settings": invalid
                })
            )
            .is_err()
        );
        assert_eq!(reopened.describe(None, false)["die"]["mark"]["depth"], 0.7);
    }

    #[test]
    fn mobile_font_import_is_persistent_and_the_project_embeds_the_font() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Custom.ttf");
        let project = dir.path().join("Dice.workplane");
        let library = dir.path().join("Fonts.json");
        std::fs::write(&file, TextFont::LIBRE_BASKERVILLE).unwrap();
        let mut workshop = Workshop::default();
        command(&mut workshop, json!({"op":"fontLibrary","path":library})).unwrap();
        let listed = command(&mut workshop, json!({"op":"importFont","path":file})).unwrap();
        let key = listed["fonts"][3]["id"].as_str().unwrap();
        assert_ne!(key, "LibreBaskerville");
        assert!(command(&mut workshop, json!({"op":"importFont","path":file})).is_err());

        let mut reopened = Workshop::default();
        assert_eq!(
            command(&mut reopened, json!({"op":"fontLibrary","path":library})).unwrap()["fonts"],
            listed["fonts"]
        );
        let added = command(&mut reopened, json!({"op":"add","kind":"D6"})).unwrap();
        let mut face = added["die"]["mark"].clone();
        face["font"] = json!(key);
        command(
            &mut reopened,
            json!({"op":"editFace","preview":false,"settings":face}),
        )
        .unwrap();
        command(&mut reopened, json!({"op":"save","path":project})).unwrap();
        let mut without_library = Workshop::default();
        let opened = command(&mut without_library, json!({"op":"open","path":project})).unwrap();
        assert_eq!(opened["die"]["mark"]["font"], key);
        assert!(without_library.resolve_font(key).is_ok());
    }

    #[test]
    fn face_svg_is_embedded_in_shared_project_format() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("icon.svg");
        let design = dir.path().join("Dice.workplane");
        std::fs::write(&file, r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M1 1H9V9H1Z"/></svg>"#).unwrap();

        let mut workshop = Workshop::default();
        command(&mut workshop, json!({ "op": "add", "kind": "D6" })).unwrap();
        let artwork = command(&mut workshop, json!({ "op": "importSvg", "path": file })).unwrap();
        assert_eq!(artwork["die"]["mark"]["mode"], "svg");
        command(&mut workshop, json!({ "op": "save", "path": design })).unwrap();

        let desktop = model::open(&design).unwrap();
        let Shape::Die(die) = &desktop.objects[0].shape else {
            panic!("expected a die")
        };
        assert!(matches!(die.faces[0].mark, Mark::Svg { .. }));
    }
}
