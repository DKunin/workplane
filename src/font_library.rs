use std::{
    fs::{self, File},
    io::{BufReader, ErrorKind},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};

use crate::{lettering::CustomFont, model::atomic_write};

pub struct FontLibrary {
    path: PathBuf,
    fonts: Vec<Arc<CustomFont>>,
}

impl FontLibrary {
    pub fn user() -> Result<Self> {
        #[cfg(windows)]
        let support = std::env::var_os("APPDATA")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .context("Could not find the Windows application data directory")?;
        #[cfg(not(windows))]
        let support = std::env::home_dir()
            .context("Could not find the user directory")?
            .join("Library/Application Support");
        Self::open(support.join("Workplane").join("fonts.json"))
    }

    pub(crate) fn open(path: PathBuf) -> Result<Self> {
        let fonts: Vec<Arc<CustomFont>> = match File::open(&path) {
            Ok(file) => serde_json::from_reader(BufReader::new(file))
                .context("Could not read the font library")?,
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error).context("Could not open the font library"),
        };
        for font in &fonts {
            font.face()
                .with_context(|| format!("Invalid saved font {}", font.name()))?;
        }
        Ok(Self { path, fonts })
    }

    pub fn fonts(&self) -> &[Arc<CustomFont>] {
        &self.fonts
    }

    pub fn add(&mut self, path: &Path) -> Result<()> {
        let font = CustomFont::open(path)?;
        ensure!(
            self.fonts.iter().all(|other| other.bytes() != font.bytes()),
            "This font is already in the library"
        );
        let mut fonts = self.fonts.clone();
        fonts.push(Arc::new(font));
        fonts.sort_by(|a, b| a.name().cmp(b.name()));
        self.save(fonts)
    }

    pub fn remove(&mut self, index: usize) -> Result<()> {
        let mut fonts = self.fonts.clone();
        fonts.remove(index);
        self.save(fonts)
    }

    fn save(&mut self, fonts: Vec<Arc<CustomFont>>) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        atomic_write(&self.path, |writer| {
            serde_json::to_writer(writer, &fonts)?;
            Ok(())
        })
        .context("Could not save the font library")?;
        self.fonts = fonts;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        lettering::{Text, TextFont},
        model::{self, Object, Scene, Shape},
    };

    #[test]
    fn custom_fonts_persist_and_removing_one_preserves_project_text() {
        let directory = tempfile::tempdir().unwrap();
        let library_path = directory.path().join("settings/fonts.json");
        let font_path = directory.path().join("serif.ttf");
        fs::write(&font_path, TextFont::LIBRE_BASKERVILLE).unwrap();
        let invalid = directory.path().join("invalid.ttf");
        fs::write(&invalid, b"not a font").unwrap();
        let mut library = FontLibrary::open(library_path.clone()).unwrap();
        assert!(library.add(&invalid).is_err());
        assert!(!library_path.exists());
        library.add(&font_path).unwrap();
        assert!(library.add(&font_path).is_err());
        let mut library = FontLibrary::open(library_path.clone()).unwrap();
        assert_eq!(library.fonts().len(), 1);
        assert!(library.fonts()[0].name().starts_with("Libre Baskerville"));
        let mut scene = Scene::default();
        scene.objects.push(Object::new(
            Shape::Text(Text {
                font: TextFont::Custom(Arc::clone(&library.fonts()[0])),
                ..Default::default()
            }),
            [0.; 3],
        ));
        let path = directory.path().join("lettering.workplane");
        model::save(&scene, &path).unwrap();
        library.remove(0).unwrap();
        assert!(FontLibrary::open(library_path).unwrap().fonts().is_empty());
        let reopened = model::open(&path).unwrap();
        assert_eq!(reopened, scene);
        assert!(reopened.objects[0].solid().unwrap().volume() > 0.);
    }
}
