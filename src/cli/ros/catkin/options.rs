//! The keys of the configuration of catkin in a workspace, each with what it
//! takes and what catkin starts with. Tab offers them after `--option` of
//! `rbm set catkin`, which writes any of them in the shape catkin reads.

use crate::cli::ros::yaml::Value;

/// A key of the configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub name: &'static str,
    pub takes: Takes,
    /// What catkin starts with, as the file has it.
    pub default: &'static str,
    pub help: &'static str,
}

/// What a key takes, and what its line in the file looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    /// `true` or `false`.
    Flag,
    /// One of a few words.
    OneOf(&'static [&'static str]),
    /// One word: a path, or the name of a profile.
    Word,
    /// Packages of the workspace, as many as named.
    Packages,
    /// Anything, as many words as named: arguments, people, licenses.
    Words,
}

/// An entry of [`KEYS`], shortly.
macro_rules! key {
    ($name:literal, $takes:expr, $default:literal, $help:literal) => {
        Key {
            name: $name,
            takes: $takes,
            default: $default,
            help: $help,
        }
    };
}

/// The keys catkin keeps in the file of a profile, in the order it writes
/// them. `catkin config` writes each of them into a file of its own that has
/// nothing yet, and reads a missing one as what it starts with.
pub const KEYS: [Key; 21] = [
    key!(
        "authors",
        Takes::Words,
        "[]",
        "The authors of the workspace, each a name and an email"
    ),
    key!(
        "blacklist",
        Takes::Packages,
        "[]",
        "The packages catkin leaves out"
    ),
    key!(
        "build_space",
        Takes::Word,
        "build",
        "Where the build directories go"
    ),
    key!(
        "catkin_make_args",
        Takes::Words,
        "[]",
        "What catkin passes to make, as catkin_make does"
    ),
    key!(
        "cmake_args",
        Takes::Words,
        "[]",
        "What catkin passes to cmake"
    ),
    key!(
        "devel_layout",
        Takes::OneOf(&["linked", "merged", "isolated"]),
        "linked",
        "How the packages are laid out in the devel space"
    ),
    key!(
        "devel_space",
        Takes::Word,
        "devel",
        "Where the devel space goes"
    ),
    key!(
        "extend_path",
        Takes::Word,
        "null",
        "A workspace to build on top of, by its setup file, in place of the ROS installation"
    ),
    key!(
        "extends",
        Takes::Word,
        "null",
        "Another profile of the workspace, for what this one does not set"
    ),
    key!(
        "install",
        Takes::Flag,
        "false",
        "Install each package after building it"
    ),
    key!(
        "install_space",
        Takes::Word,
        "install",
        "Where the install space goes"
    ),
    key!(
        "isolate_install",
        Takes::Flag,
        "false",
        "An install space of its own for each package, as catkin_make_isolated does"
    ),
    key!(
        "jobs_args",
        Takes::Words,
        "[]",
        "What make is told about how much is built at once, as -j4"
    ),
    key!(
        "licenses",
        Takes::Words,
        "[TODO]",
        "The licenses of the workspace"
    ),
    key!("log_space", Takes::Word, "logs", "Where the logs go"),
    key!(
        "maintainers",
        Takes::Words,
        "[]",
        "The maintainers of the workspace, each a name and an email"
    ),
    key!(
        "make_args",
        Takes::Words,
        "[]",
        "What catkin passes to make"
    ),
    key!("source_space", Takes::Word, "src", "Where the packages are"),
    key!(
        "use_env_cache",
        Takes::Flag,
        "false",
        "Build the environment once and keep it as a script"
    ),
    key!(
        "use_internal_make_jobserver",
        Takes::Flag,
        "true",
        "Let make take the jobs of the jobserver catkin starts"
    ),
    key!(
        "whitelist",
        Takes::Packages,
        "[]",
        "The packages catkin builds, and no others"
    ),
];

/// The key called `word`, when it is one of them; a dash for an underscore
/// goes.
pub fn named(word: &str) -> Option<&'static Key> {
    let name = word.replace('-', "_");
    KEYS.iter().find(|key| key.name == name)
}

impl Key {
    /// What catkin starts with.
    pub fn default(&self) -> Value {
        Value::parse(self.default).expect("the default of a key reads as YAML")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_catkin_keeps_is_listed_once_in_the_order_it_writes_them() {
        let names: Vec<&str> = KEYS.iter().map(|key| key.name).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(sorted, names);
        assert_eq!(21, names.len());
        // What `catkin config` writes into a file of its own.
        assert_eq!(
            [
                "authors",
                "blacklist",
                "build_space",
                "catkin_make_args",
                "cmake_args",
                "devel_layout",
                "devel_space",
                "extend_path",
                "extends",
                "install",
                "install_space",
                "isolate_install",
                "jobs_args",
                "licenses",
                "log_space",
                "maintainers",
                "make_args",
                "source_space",
                "use_env_cache",
                "use_internal_make_jobserver",
                "whitelist"
            ],
            names.as_slice()
        );
        for key in KEYS {
            assert!(!key.help.is_empty(), "{}", key.name);
        }
    }

    #[test]
    fn what_catkin_starts_with_reads_as_the_file_has_it() {
        assert_eq!(Value::Bool(false), named("install").unwrap().default());
        assert_eq!(
            Value::Str("linked".to_string()),
            named("devel_layout").unwrap().default()
        );
        assert_eq!(Value::Null, named("extend_path").unwrap().default());
        assert_eq!(
            Value::Seq(Vec::new()),
            named("cmake_args").unwrap().default()
        );
        assert_eq!(
            Value::Seq(vec![Value::Str("TODO".to_string())]),
            named("licenses").unwrap().default()
        );
        // A dash for an underscore goes.
        assert_eq!("use_env_cache", named("use-env-cache").unwrap().name);
        assert!(named("no_such_key").is_none());
        assert_eq!(Takes::Packages, named("whitelist").unwrap().takes);
        assert_eq!(
            Takes::Flag,
            named("use_internal_make_jobserver").unwrap().takes
        );
    }
}
