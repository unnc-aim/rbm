//! The file of one profile of a catkin workspace, `config.yaml` under
//! `.catkin_tools/profiles/<profile>/`: where it is, and how it is read and
//! written, as `catkin config` writes it: every key catkin keeps, in the order
//! it writes them, each list as a block.

use std::path::{Path, PathBuf};

use indexmap::IndexMap;

use super::options::{self, Key};
use crate::cli::ros::yaml::{Broken, Value, quoted};

/// The directory catkin keeps in the root of a workspace.
pub const DIRECTORY: &str = ".catkin_tools";
/// What keeps the package crawlers out of that directory.
pub const IGNORE: &str = "CATKIN_IGNORE";
/// The directory of a profile's files under it, one per profile.
pub const PROFILES: &str = "profiles";
/// The file that names the active profile of a workspace.
pub const ACTIVE: &str = "profiles.yaml";
/// The configuration of a profile.
pub const FILE: &str = "config.yaml";
/// The profile catkin uses where none is named.
const DEFAULT_PROFILE: &str = "default";

/// Whether catkin builds `directory`: a workspace catkin_tools initialized
/// keeps `.catkin_tools` there, as `catkin config` and `rbm set catkin` make
/// it, and colcon keeps nothing of its own to say the same.
pub fn is_workspace(directory: &Path) -> bool {
    directory.join(DIRECTORY).is_dir()
}

/// Why the configuration of a workspace cannot be read.
#[derive(Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// Not YAML: what the parser says of it.
    Broken(String),
    /// Not a mapping of keys.
    NotAConfig,
}

impl From<Broken> for Unreadable {
    fn from(broken: Broken) -> Self {
        Unreadable::Broken(broken.0)
    }
}

/// The configuration of the active profile of a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The root of the workspace.
    pub directory: PathBuf,
    /// The profile whose file is read and written.
    pub profile: String,
}

impl Config {
    /// The configuration of the workspace whose root is `directory`: that of
    /// the profile `profiles.yaml` names, or of `default` where none is named.
    pub fn at(directory: &Path) -> Result<Self, Unreadable> {
        let map = read(&directory.join(DIRECTORY).join(PROFILES).join(ACTIVE))?;
        let profile = match map.get("active") {
            Some(Value::Str(name)) => name.clone(),
            None => DEFAULT_PROFILE.to_string(),
            Some(_) => return Err(Unreadable::NotAConfig),
        };
        Ok(Self {
            directory: directory.to_path_buf(),
            profile,
        })
    }

    /// The file of the configuration.
    pub fn path(&self) -> PathBuf {
        self.directory
            .join(DIRECTORY)
            .join("profiles")
            .join(&self.profile)
            .join(FILE)
    }

    /// The document of the file as it is; no file yet has nothing in it.
    pub fn read(&self) -> Result<IndexMap<String, Value>, Unreadable> {
        read(&self.path())
    }

    /// The other profiles of the workspace, by name.
    pub fn others(&self) -> Vec<String> {
        let mut others = std::fs::read_dir(self.directory.join(DIRECTORY).join("profiles"))
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.path().is_dir())
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .filter(|name| name != &self.profile)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        others.sort();
        others
    }

    /// The file with each key of `wanted` set to its value: the whole
    /// document as catkin writes it, and the keys whose value changes.
    pub fn updated(
        &self,
        wanted: &[(String, Value)],
    ) -> Result<(String, Vec<(String, Value)>), Unreadable> {
        let mut map = self.read()?;
        let mut changes = Vec::new();
        for (key, value) in wanted {
            // What the file has, or what catkin starts with where it has
            // nothing: a key set to that is no change.
            let now = map
                .get(key)
                .cloned()
                .or_else(|| options::named(key).map(Key::default));
            if now.as_ref() != Some(value) {
                map.insert(key.clone(), value.clone());
                changes.push((key.clone(), value.clone()));
            }
        }
        // Every key catkin keeps, and what the file has besides, in the order
        // catkin writes them; what the file has nothing of is what it starts with.
        let mut names: Vec<String> = map.keys().cloned().collect();
        names.extend(options::KEYS.iter().map(|key| key.name.to_string()));
        names.sort();
        names.dedup();
        let whole = names
            .into_iter()
            .map(|name| {
                let value = map
                    .shift_remove(&name)
                    .unwrap_or_else(|| options::named(&name).map_or(Value::Null, Key::default));
                (name, value)
            })
            .collect::<IndexMap<String, Value>>();
        Ok((written(&whole), changes))
    }
}

/// The document as catkin writes it: a key on a line with what it takes, a
/// list as a block with its items at the margin of the key, an empty list in
/// brackets.
fn written(map: &IndexMap<String, Value>) -> String {
    let mut text = String::new();
    for (key, value) in map {
        let Value::Seq(items) = value else {
            text.push_str(&Value::line(key, value));
            text.push('\n');
            continue;
        };
        if items.is_empty() {
            text.push_str(&Value::line(key, value));
            text.push('\n');
            continue;
        }
        text.push_str(&format!("{}:\n", quoted(key)));
        for item in items {
            text.push_str(&format!("- {}\n", item.shown()));
        }
    }
    text
}

/// The file as it is; no file yet is a file with nothing in it.
fn read(path: &Path) -> Result<IndexMap<String, Value>, Unreadable> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(IndexMap::new()),
        Err(error) => {
            return Err(Unreadable::Broken(format!(
                "could not read {}: {error}",
                path.display()
            )));
        }
    };
    match Value::parse(&text).map_err(Unreadable::from)? {
        Value::Map(map) => Ok(map),
        _ => Err(Unreadable::NotAConfig),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(key: &str, value: Value) -> (String, Value) {
        (key.to_string(), value)
    }

    fn word(text: &str) -> Value {
        Value::Str(text.to_string())
    }

    fn words(values: &[&str]) -> Value {
        Value::Seq(values.iter().map(|value| word(value)).collect())
    }

    #[test]
    fn the_active_profile_is_taken_from_the_file_that_names_it() {
        let root = tempfile::tempdir().unwrap();
        // Nothing yet: the profile catkin uses where none is named.
        let config = Config::at(root.path()).unwrap();
        assert_eq!("default", config.profile);
        assert_eq!(
            root.path()
                .join(".catkin_tools/profiles/default/config.yaml"),
            config.path()
        );
        assert_eq!(IndexMap::<String, Value>::new(), config.read().unwrap());
        assert!(config.others().is_empty());

        let profiles = root.path().join(".catkin_tools/profiles");
        std::fs::create_dir_all(profiles.join("robot")).unwrap();
        std::fs::create_dir_all(profiles.join("default")).unwrap();
        std::fs::write(profiles.join(ACTIVE), "active: robot\n").unwrap();
        let config = Config::at(root.path()).unwrap();
        assert_eq!("robot", config.profile);
        assert_eq!(vec!["default".to_string()], config.others());

        // What is not a mapping of keys is refused.
        std::fs::write(profiles.join(ACTIVE), "- default\n").unwrap();
        assert_eq!(Err(Unreadable::NotAConfig), Config::at(root.path()));
        std::fs::write(profiles.join(ACTIVE), "active: true: false\n").unwrap();
        assert!(matches!(
            Config::at(root.path()),
            Err(Unreadable::Broken(_))
        ));
    }

    #[test]
    fn the_file_is_written_as_catkin_writes_it() {
        let root = tempfile::tempdir().unwrap();
        let config = Config::at(root.path()).unwrap();
        // Nothing in the file yet: every key catkin keeps, in its order.
        let (text, changes) = config
            .updated(&[
                set("install", Value::Bool(true)),
                set("jobs_args", words(&["-j4"])),
                set("cmake_args", words(&["-DCMAKE_BUILD_TYPE=Release"])),
            ])
            .unwrap();
        assert_eq!(
            "authors: []\n\
             blacklist: []\n\
             build_space: build\n\
             catkin_make_args: []\n\
             cmake_args:\n\
             - -DCMAKE_BUILD_TYPE=Release\n\
             devel_layout: linked\n\
             devel_space: devel\n\
             extend_path: null\n\
             extends: null\n\
             install: true\n\
             install_space: install\n\
             isolate_install: false\n\
             jobs_args:\n\
             - -j4\n\
             licenses:\n\
             - TODO\n\
             log_space: logs\n\
             maintainers: []\n\
             make_args: []\n\
             source_space: src\n\
             use_env_cache: false\n\
             use_internal_make_jobserver: true\n\
             whitelist: []\n",
            text
        );
        assert_eq!(
            vec![
                set("install", Value::Bool(true)),
                set("jobs_args", words(&["-j4"])),
                set("cmake_args", words(&["-DCMAKE_BUILD_TYPE=Release"])),
            ],
            changes
        );
        // What is written reads back as what was meant.
        let Value::Map(read) = Value::parse(&text).unwrap() else {
            panic!("a mapping")
        };
        assert_eq!(Some(&Value::Bool(true)), read.get("install"));
        assert_eq!(Some(&words(&["-j4"])), read.get("jobs_args"));
        assert_eq!(Some(&words(&["TODO"])), read.get("licenses"));
        assert_eq!(Some(&Value::Null), read.get("extend_path"));

        // What the file has is kept, with a key of its own, and only what
        // changes is a change: written by hand, comments and all, it comes
        // out as catkin writes it.
        std::fs::create_dir_all(config.path().parent().unwrap()).unwrap();
        std::fs::write(
            config.path(),
            "# mine\ninstall: false\nwhitelist: [a, b]\nsomething_else: 1\n",
        )
        .unwrap();
        let (text, changes) = config
            .updated(&[
                set("install", Value::Bool(true)),
                set("blacklist", Value::Seq(Vec::new())),
            ])
            .unwrap();
        assert!(text.starts_with("authors: []\nblacklist: []\nbuild_space: build\n"));
        assert!(!text.contains("# mine"), "{text}");
        assert!(text.contains("install: true\n"));
        assert!(text.contains("something_else: 1\n"));
        assert!(text.contains("whitelist:\n- a\n- b\n"));
        assert_eq!(vec![set("install", Value::Bool(true))], changes);
    }

    #[test]
    fn a_file_that_is_not_a_mapping_of_keys_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let config = Config::at(root.path()).unwrap();
        std::fs::create_dir_all(config.path().parent().unwrap()).unwrap();
        std::fs::write(config.path(), "- install\n").unwrap();
        assert_eq!(Err(Unreadable::NotAConfig), config.read());
        std::fs::write(config.path(), "install: true: false\n").unwrap();
        assert!(matches!(config.read(), Err(Unreadable::Broken(_))));
    }
}
