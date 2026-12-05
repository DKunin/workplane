use std::{
    fs::{self, File},
    io::{BufReader, ErrorKind},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use crate::model::atomic_write;

pub fn user_directory() -> Result<PathBuf> {
    #[cfg(windows)]
    let support = std::env::var_os("APPDATA")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .context("Could not find the Windows application data directory")?;
    #[cfg(not(windows))]
    let support = std::env::home_dir()
        .context("Could not find the user directory")?
        .join("Library/Application Support");
    Ok(support.join("Workplane"))
}

#[derive(Default)]
pub struct RecentProjects {
    file: Option<PathBuf>,
    paths: Vec<PathBuf>,
}

impl RecentProjects {
    const LIMIT: usize = 10;

    pub fn load(&mut self, file: PathBuf) -> Result<()> {
        self.file = Some(file.clone());
        match File::open(file) {
            Ok(reader) => {
                self.paths = serde_json::from_reader(BufReader::new(reader))
                    .context("Could not read recent projects")?;
                self.paths.truncate(Self::LIMIT);
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("Could not open recent projects"),
        }
        Ok(())
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    pub fn remember(&mut self, path: &Path) -> Result<()> {
        let path = std::path::absolute(path)?;
        if self.paths.first() == Some(&path) {
            return Ok(());
        }
        let mut paths = self.paths.clone();
        paths.retain(|entry| entry != &path);
        paths.insert(0, path);
        paths.truncate(Self::LIMIT);
        if let Some(file) = &self.file {
            if let Some(directory) = file.parent() {
                fs::create_dir_all(directory)
                    .context("Could not create Workplane's data directory")?;
            }
            atomic_write(file, |writer| {
                serde_json::to_writer(writer, &paths)?;
                Ok(())
            })
            .context("Could not save recent projects")?;
        }
        self.paths = paths;
        Ok(())
    }
}
