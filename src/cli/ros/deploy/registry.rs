//! What rbm has deployed, read back from the unit files themselves.
//!
//! Every unit file rbm writes says which `rbm.toml` it came from, so a look
//! through the unit directories is all the bookkeeping there is: see
//! [`super::unit`].

use std::path::{Path, PathBuf};

use super::unit;

/// A unit file that rbm wrote, and the file it was written from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Managed {
    /// The unit file, such as `talker.service`.
    pub unit: String,
    pub origin: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct Registry {
    managed: Vec<Managed>,
}

impl Registry {
    /// Every unit of rbm's in `directories`.
    pub fn read(directories: &[PathBuf]) -> Registry {
        let mut managed = Vec::new();
        for directory in directories {
            let Ok(entries) = std::fs::read_dir(directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if let Some(origin) = unit::inspect(&text).origin {
                    managed.push(Managed {
                        unit: entry.file_name().to_string_lossy().into_owned(),
                        origin,
                    });
                }
            }
        }
        managed.sort_by(|first, second| first.unit.cmp(&second.unit));
        Registry { managed }
    }

    pub fn all(&self) -> &[Managed] {
        &self.managed
    }

    /// The units written from the file at `origin`.
    pub fn from(&self, origin: &Path) -> Vec<String> {
        self.managed
            .iter()
            .filter(|managed| managed.origin == origin)
            .map(|managed| managed.unit.clone())
            .collect()
    }

    /// The units whose `rbm.toml` is gone: a directory that was moved or
    /// deleted leaves them behind, running.
    pub fn orphaned(&self) -> Vec<&Managed> {
        self.managed
            .iter()
            .filter(|managed| !managed.origin.is_file())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn the_registry_is_read_from_the_markers_of_the_unit_files() {
        let root = TempDir::new().unwrap();
        let units = root.path().join("units");
        std::fs::create_dir_all(&units).unwrap();
        std::fs::write(
            units.join("talker.service"),
            "[Unit]\nDescription=t\n\n# Managed by rbm from /gone/robot/rbm.toml\n# rbm checksum: 0000000000000000\n",
        )
        .unwrap();
        // One rbm wrote before the end was written.
        std::fs::write(
            units.join("old.service"),
            "# Managed by rbm from /gone/robot/rbm.toml\n[Unit]\nDescription=o\n",
        )
        .unwrap();
        std::fs::write(units.join("other.service"), "[Unit]\nDescription=o\n").unwrap();
        std::fs::write(units.join("notes.txt"), "not a unit\n").unwrap();

        let registry = Registry::read(&[units.clone(), root.path().join("missing")]);
        let origin = PathBuf::from("/gone/robot/rbm.toml");
        assert_eq!(
            vec![
                Managed {
                    unit: "old.service".to_string(),
                    origin: origin.clone(),
                },
                Managed {
                    unit: "talker.service".to_string(),
                    origin: origin.clone(),
                },
            ],
            registry.all()
        );
        assert_eq!(
            vec!["old.service".to_string(), "talker.service".to_string()],
            registry.from(Path::new("/gone/robot/rbm.toml"))
        );
        assert_eq!(2, registry.orphaned().len());
    }
}
