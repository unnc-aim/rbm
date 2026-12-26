//! What rbm has deployed, read back from the unit files themselves.
//!
//! Every file rbm writes, a unit or a plist, says which `rbm.toml` it came
//! from, so a look through the directories is all the bookkeeping there is:
//! see [`super::unit`] and [`super::plist`].

use std::path::{Path, PathBuf};

use super::{Flavour, inspect};
use crate::cli::ros::config::unit_file_name;

/// A file that rbm wrote for a service, and the file it was written from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Managed {
    /// The service as rbm names it throughout, `talker.service`, from a unit
    /// file or a plist alike.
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
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                // A plist is named by its label, a unit file as rbm names the service.
                let (flavour, unit) = match name.strip_suffix(".plist") {
                    Some(label) => (Flavour::Launchd, unit_file_name(label)),
                    None => (Flavour::Systemd, name.to_string()),
                };
                if let Some(origin) = inspect(&text, flavour).origin {
                    managed.push(Managed { unit, origin });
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
        // A plist for launchd: known by its label, named as a service of rbm.
        std::fs::write(
            units.join("listener.plist"),
            "<?xml version=\"1.0\"?>\n<plist version=\"1.0\">\n<dict>\n\t<!-- Managed by rbm from /gone/robot/rbm.toml\n\t     rbm checksum: 0000000000000000 -->\n</dict>\n</plist>\n",
        )
        .unwrap();
        std::fs::write(
            units.join("foreign.plist"),
            "<?xml version=\"1.0\"?>\n<plist version=\"1.0\">\n<dict>\n</dict>\n</plist>\n",
        )
        .unwrap();
        std::fs::write(units.join("notes.txt"), "not a unit\n").unwrap();

        let registry = Registry::read(&[units.clone(), root.path().join("missing")]);
        let origin = PathBuf::from("/gone/robot/rbm.toml");
        assert_eq!(
            vec![
                Managed {
                    unit: "listener.service".to_string(),
                    origin: origin.clone(),
                },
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
            ["listener.service", "old.service", "talker.service"]
                .map(String::from)
                .to_vec(),
            registry.from(Path::new("/gone/robot/rbm.toml"))
        );
        assert_eq!(3, registry.orphaned().len());
    }
}
