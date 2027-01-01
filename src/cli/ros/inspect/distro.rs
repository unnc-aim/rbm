//! The ROS installations on this machine.
//!
//! ROS 1 and ROS 2 live the same way: every distribution has a prefix of its
//! own, `/opt/ros/<name>` for the ones from the packages, with a `setup.bash`
//! to source. That script is all a workspace needs from a distribution. Which
//! generation it is only matters once rbm looks into packages or at what a
//! service says makes it healthy, so the two are one type, `Generation`, that
//! the file's keys name too.

use std::path::{Path, PathBuf};

/// Where the ROS packages install their distributions.
pub const ROS_ROOT: &str = "/opt/ros";

/// The generation of a ROS distribution, as the `ROS1-` or `ROS2-` of a `test` names it.
pub use crate::cli::ros::config::Generation;

/// One installed ROS distribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distro {
    pub name: String,
    pub prefix: PathBuf,
    pub generation: Generation,
}

impl Distro {
    /// The script a shell sources to use this distribution.
    pub fn setup_script(&self) -> PathBuf {
        self.prefix.join("setup.bash")
    }

    /// Whether the middleware of CycloneDDS is installed in this distribution:
    /// its library, or what the package has under `share`.
    pub fn has_cyclonedds(&self) -> bool {
        ["librmw_cyclonedds_cpp.so", "librmw_cyclonedds_cpp.dylib"]
            .iter()
            .any(|library| self.prefix.join("lib").join(library).is_file())
            || self.prefix.join("share/rmw_cyclonedds_cpp").is_dir()
    }

    /// The distribution in `prefix`, when there is one: it has a setup script.
    pub fn in_prefix(name: &str, prefix: &Path) -> Option<Distro> {
        if !prefix.join("setup.bash").is_file() {
            return None;
        }
        let has = |path: &str| prefix.join(path).exists();
        let generation = if has("share/ament_index") || has("bin/ros2") {
            Generation::Ros2
        } else if has("bin/roslaunch") || has("bin/roscore") || has("share/ros") {
            Generation::Ros1
        } else {
            // A prefix with a setup script and neither mark: ROS 2 is what is
            // still installed these days.
            Generation::Ros2
        };
        Some(Distro {
            name: name.to_string(),
            prefix: prefix.to_path_buf(),
            generation,
        })
    }

    /// The distributions installed under `root`, by name.
    pub fn installed(root: &Path) -> Vec<Distro> {
        let Ok(entries) = std::fs::read_dir(root) else {
            return Vec::new();
        };
        let mut found: Vec<Distro> = entries
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| {
                Distro::in_prefix(&entry.file_name().to_string_lossy(), &entry.path())
            })
            .collect();
        found.sort_by(|first, second| second.name.cmp(&first.name));
        found
    }

    /// The distribution the shell already uses: sourcing a setup script sets
    /// `ROS_DISTRO`, and for ROS 2 where the distribution is.
    pub fn from_environment(root: &Path) -> Option<Distro> {
        let name = std::env::var("ROS_DISTRO").ok()?;
        let prefix = std::env::var("AMENT_PREFIX_PATH")
            .ok()
            .and_then(|paths| {
                paths
                    .split(':')
                    .find(|path| path.ends_with(&name))
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| root.join(&name));
        Distro::in_prefix(&name, &prefix)
    }

    /// The one a new config is written for.
    pub fn pick(
        installed: &[Distro],
        preferred: Option<&str>,
        environment: Option<Distro>,
    ) -> Option<Distro> {
        if let Some(preferred) = preferred {
            return installed
                .iter()
                .find(|distro| distro.name == preferred)
                .cloned()
                .or_else(|| Distro::in_prefix(preferred, &Path::new(ROS_ROOT).join(preferred)));
        }
        environment.or_else(|| (installed.len() == 1).then(|| installed[0].clone()))
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    /// A distribution under its own temporary root.
    fn distro(name: &str, marker: &[&str]) -> (TempDir, Distro) {
        let root = TempDir::new().unwrap();
        let prefix = root.path().join(name);
        std::fs::create_dir_all(&prefix).unwrap();
        std::fs::write(prefix.join("setup.bash"), "# sourced\n").unwrap();
        for path in marker {
            std::fs::create_dir_all(prefix.join(path)).unwrap();
        }
        let distro = Distro::in_prefix(name, &prefix).unwrap();
        (root, distro)
    }

    #[test]
    fn the_two_generations_are_told_apart_by_what_the_prefix_holds() {
        assert_eq!(
            Generation::Ros2,
            distro("jazzy", &["bin/ros2"]).1.generation
        );
        assert_eq!(
            Generation::Ros2,
            distro("humble", &["share/ament_index/resource_index/packages"])
                .1
                .generation
        );
        assert_eq!(
            Generation::Ros1,
            distro("noetic", &["bin/roslaunch"]).1.generation
        );
        // A prefix without a setup script is no distribution.
        assert!(Distro::in_prefix("empty", TempDir::new().unwrap().path()).is_none());
    }

    #[test]
    fn cyclonedds_is_found_by_its_library_or_its_package() {
        let (root, plain) = distro("jazzy", &["bin/ros2"]);
        assert!(!plain.has_cyclonedds());
        std::fs::create_dir_all(root.path().join("jazzy/lib")).unwrap();
        std::fs::write(root.path().join("jazzy/lib/librmw_cyclonedds_cpp.so"), "").unwrap();
        assert!(plain.has_cyclonedds());
        let (_root, humble) = distro("humble", &["share/rmw_cyclonedds_cpp/package.xml"]);
        assert!(humble.has_cyclonedds());
    }

    #[test]
    fn the_distribution_of_the_shell_wins() {
        let (_root, jazzy) = distro("jazzy", &["bin/ros2"]);
        let (_root, humble) = distro("humble", &["bin/ros2"]);
        let both = || [jazzy.clone(), humble.clone()];
        // Several installed and nothing said: no guess.
        assert_eq!(None, Distro::pick(&both(), None, None));
        // One installed: that one.
        assert_eq!(
            "humble",
            Distro::pick(std::slice::from_ref(&humble), None, None)
                .unwrap()
                .name
        );
        // The one the shell uses.
        assert_eq!(
            "humble",
            Distro::pick(&both(), None, Some(humble.clone()))
                .unwrap()
                .name
        );
        // A name that is not installed gives nothing.
        assert_eq!(None, Distro::pick(&both(), Some("noetic"), None));
    }

    #[test]
    fn the_installed_ones_are_found_under_the_ros_root() {
        let root = TempDir::new().unwrap();
        assert!(Distro::installed(root.path()).is_empty());
        let prefix = root.path().join("jazzy");
        std::fs::create_dir_all(prefix.join("bin")).unwrap();
        std::fs::write(prefix.join("setup.bash"), "# sourced\n").unwrap();
        std::fs::write(prefix.join("bin/ros2"), "#!/bin/sh\n").unwrap();
        // A directory without a setup script is no distribution.
        std::fs::create_dir_all(root.path().join("broken")).unwrap();

        let found = Distro::installed(root.path());
        assert_eq!(1, found.len());
        assert_eq!("jazzy", found[0].name);
        assert_eq!(Generation::Ros2, found[0].generation);
        assert_eq!(
            Some(prefix.join("setup.bash")),
            Some(found[0].setup_script())
        );
    }
}
