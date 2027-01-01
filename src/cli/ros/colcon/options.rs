//! The options of `colcon build` that rbm knows, each with what it does and
//! what it takes. Tab offers them after the `--` of `rbm build`, where
//! everything goes to colcon, and after `--option` of `rbm set colcon`, which
//! writes any of them into the defaults of colcon, in the shape colcon reads.

/// An option of `colcon build`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    pub name: &'static str,
    pub takes: Takes,
    pub help: &'static str,
}

/// What comes after an option on the command line of colcon, and what its
/// key gets in the defaults file of colcon: the file refuses a list where
/// colcon takes one word, and one word where it takes a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    /// Nothing: the option is a flag, and the file gets `true`.
    Nothing,
    /// One of a few words.
    OneOf(&'static [&'static str]),
    /// The event handlers of colcon, as many as named, each with `+` or `-`
    /// at its end.
    Handlers,
    /// A whole number.
    Number,
    /// One word: a path, a target, a package.
    Word,
    /// Packages of the workspace, as many as named.
    Packages,
    /// Anything, as many words as named: patterns, paths, arguments.
    Words,
}

impl Takes {
    /// Whether one word is all the option takes, so that the word after it is
    /// an option again.
    pub fn one(self) -> bool {
        matches!(self, Takes::OneOf(_) | Takes::Number | Takes::Word)
    }
}

/// An entry of [`BUILD`], shortly: an option that takes nothing, or one that
/// takes what is said.
macro_rules! setting {
    ($name:literal, $help:literal) => {
        Setting {
            name: $name,
            takes: Takes::Nothing,
            help: $help,
        }
    };
    ($name:literal, $takes:expr, $help:literal) => {
        Setting {
            name: $name,
            takes: $takes,
            help: $help,
        }
    };
}

/// The event handlers of colcon on a machine with ROS 2, each with what it
/// does and whether colcon starts with it on. A name with `+` switches one on
/// for a run, with `-` off.
pub const HANDLERS: [(&str, &str, bool); 14] = [
    (
        "compile_commands",
        "a compile_commands.json for each package",
        false,
    ),
    (
        "console_cohesion",
        "the output of a package kept together until it ends",
        true,
    ),
    (
        "console_direct",
        "the output of a package as it comes",
        false,
    ),
    (
        "console_package_list",
        "the packages to be built, listed before and after",
        true,
    ),
    (
        "console_start_end",
        "a line when a package starts and when it ends",
        true,
    ),
    (
        "console_stderr",
        "the errors of the shell around a package, on the console",
        true,
    ),
    (
        "desktop_notification",
        "a desktop notification at the end",
        false,
    ),
    (
        "event_log",
        "a log of the events, in the log directory",
        true,
    ),
    ("log", "the output of a package in its log file", true),
    ("log_command", "the command lines in the log", true),
    ("status", "a status line while the packages are built", true),
    (
        "store_result",
        "the result of each package, kept for the next runs",
        true,
    ),
    ("summary", "a summary at the end", true),
    (
        "terminal_title",
        "the status in the title of the terminal",
        false,
    ),
];

/// The options of `colcon build`, as its help page lists them with ROS 2
/// installed: colcon-core, and what its cmake, ament_cmake, catkin and mixin
/// extensions add. colcon itself refuses the ones of an extension that is not
/// on the machine.
pub const BUILD: [Setting; 45] = [
    setting!(
        "--build-base",
        Takes::Word,
        "The base path for all build directories (default: build)"
    ),
    setting!(
        "--install-base",
        Takes::Word,
        "The base path for all install prefixes (default: install)"
    ),
    setting!(
        "--merge-install",
        "Merge all install prefixes into a single location"
    ),
    setting!(
        "--symlink-install",
        "Use symlinks instead of copying files where possible"
    ),
    setting!(
        "--test-result-base",
        Takes::Word,
        "The base path for all test results (default: --build-base)"
    ),
    setting!(
        "--continue-on-error",
        "Go on with the other packages when one fails to build"
    ),
    setting!(
        "--executor",
        Takes::OneOf(&["parallel", "sequential"]),
        "How to process the packages (default: parallel)"
    ),
    setting!(
        "--parallel-workers",
        Takes::Number,
        "The most packages to process in parallel, 0 for no limit"
    ),
    setting!(
        "--event-handlers",
        Takes::Handlers,
        "Event handlers to switch on (+) or off (-), as console_cohesion+"
    ),
    setting!(
        "--ignore-user-meta",
        "Ignore the *.meta files in the colcon config directory of the user"
    ),
    setting!(
        "--metas",
        Takes::Words,
        "The directories with a colcon.meta, or files like it (default: ./colcon.meta)"
    ),
    setting!(
        "--base-paths",
        Takes::Words,
        "The base paths to crawl for packages (default: .)"
    ),
    setting!(
        "--packages-ignore",
        Takes::Packages,
        "Ignore packages as if they were not discovered"
    ),
    setting!(
        "--packages-ignore-regex",
        Takes::Words,
        "Ignore the packages whose name matches a pattern"
    ),
    setting!(
        "--paths",
        Takes::Words,
        "The paths to check for a package, shell wildcards allowed"
    ),
    setting!(
        "--packages-up-to",
        Takes::Packages,
        "Only these packages and their recursive dependencies"
    ),
    setting!(
        "--packages-up-to-regex",
        Takes::Words,
        "Only packages matching a pattern, and their recursive dependencies"
    ),
    setting!(
        "--packages-above",
        Takes::Packages,
        "Only these packages and what recursively depends on them"
    ),
    setting!(
        "--packages-above-and-dependencies",
        Takes::Packages,
        "As --packages-above, with all their dependencies"
    ),
    setting!(
        "--packages-above-depth",
        Takes::Words,
        "As --packages-above, up to a given depth"
    ),
    setting!(
        "--packages-select-by-dep",
        Takes::Packages,
        "Only the packages that recursively depend on these"
    ),
    setting!(
        "--packages-skip-by-dep",
        Takes::Packages,
        "Skip the packages that recursively depend on these"
    ),
    setting!(
        "--packages-skip-up-to",
        Takes::Packages,
        "Skip these packages and their recursive dependencies"
    ),
    setting!(
        "--packages-select-build-failed",
        "Only the packages that failed to build before"
    ),
    setting!(
        "--packages-skip-build-finished",
        "Skip the packages that finished building before"
    ),
    setting!(
        "--packages-select-test-failures",
        "Only the packages that had test failures before"
    ),
    setting!(
        "--packages-skip-test-passed",
        "Skip the packages that had no test failures before"
    ),
    setting!("--packages-select", Takes::Packages, "Only these packages"),
    setting!(
        "--packages-skip",
        Takes::Packages,
        "These packages left out"
    ),
    setting!(
        "--packages-select-regex",
        Takes::Words,
        "Only the packages whose name matches a pattern"
    ),
    setting!(
        "--packages-skip-regex",
        Takes::Words,
        "Leave out the packages whose name matches a pattern"
    ),
    setting!(
        "--packages-start",
        Takes::Word,
        "Skip the packages before this one in build order"
    ),
    setting!(
        "--packages-end",
        Takes::Word,
        "Skip the packages after this one in build order"
    ),
    setting!(
        "--allow-overriding",
        Takes::Packages,
        "Build packages that an underlay workspace has as well"
    ),
    setting!(
        "--cmake-args",
        Takes::Words,
        "Arguments for the CMake projects"
    ),
    setting!(
        "--cmake-target",
        Takes::Word,
        "This target instead of the default target"
    ),
    setting!(
        "--cmake-target-skip-unavailable",
        "Skip the packages that lack the target of --cmake-target"
    ),
    setting!(
        "--cmake-clean-cache",
        "Remove the CMake cache before the build"
    ),
    setting!("--cmake-clean-first", "Build the target clean first"),
    setting!("--cmake-force-configure", "Configure every package again"),
    setting!(
        "--ament-cmake-args",
        Takes::Words,
        "Arguments for the ament_cmake packages"
    ),
    setting!(
        "--catkin-cmake-args",
        Takes::Words,
        "Arguments for the catkin packages"
    ),
    setting!(
        "--catkin-skip-building-tests",
        "Do not build the tests of catkin packages"
    ),
    setting!("--mixin-files", Takes::Words, "More files providing mixins"),
    setting!(
        "--mixin",
        Takes::Words,
        "A mixin: a named set of these options"
    ),
];

/// The option called `word`, when it is one of them; the dashes in front of
/// it are optional.
pub fn named(word: &str) -> Option<&'static Setting> {
    let name = word.trim_start_matches('-');
    BUILD
        .iter()
        .find(|setting| setting.name.trim_start_matches('-') == name)
}

/// The event handler a word names, with `+` or `-` at its end allowed.
pub fn handler(word: &str) -> Option<&'static str> {
    let name = word.trim_end_matches(['+', '-']);
    HANDLERS
        .iter()
        .find(|(handler, _, _)| *handler == name)
        .map(|(handler, _, _)| *handler)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_option_is_listed_once_as_colcon_spells_it() {
        let mut names: Vec<&str> = Vec::new();
        for setting in BUILD {
            // A long option, not a short one, and one not listed twice.
            assert!(setting.name.starts_with("--"), "{}", setting.name);
            assert!(!names.contains(&setting.name), "{}", setting.name);
            names.push(setting.name);
        }
        // What `rbm build` builds with, and what `rbm set colcon` writes, is among them.
        for name in [
            "--packages-select",
            "--symlink-install",
            "--executor",
            "--cmake-args",
        ] {
            assert!(named(name).is_some(), "{name}");
        }
        assert_eq!(Takes::Packages, named("--packages-select").unwrap().takes);
        assert_eq!(Takes::Word, named("--cmake-target").unwrap().takes);
        assert_eq!(Takes::Words, named("--cmake-args").unwrap().takes);
    }

    #[test]
    fn the_file_gets_each_option_in_the_shape_colcon_reads_it() {
        // Flags are booleans, what takes one word a string, what takes many a
        // list: the defaults file of colcon refuses any other shape.
        for (name, takes) in [
            ("--symlink-install", Takes::Nothing),
            ("--cmake-force-configure", Takes::Nothing),
            ("--executor", Takes::OneOf(&["parallel", "sequential"])),
            ("--parallel-workers", Takes::Number),
            ("--event-handlers", Takes::Handlers),
            ("--cmake-target", Takes::Word),
            ("--build-base", Takes::Word),
            ("--packages-start", Takes::Word),
            ("--packages-select", Takes::Packages),
            ("--allow-overriding", Takes::Packages),
            ("--cmake-args", Takes::Words),
            ("--packages-skip-regex", Takes::Words),
        ] {
            assert_eq!(takes, named(name).unwrap().takes, "{name}");
        }
        // The dashes in front of the name are optional.
        assert_eq!("--cmake-target", named("cmake-target").unwrap().name);
    }

    #[test]
    fn an_event_handler_is_named_with_a_plus_or_a_minus_at_its_end() {
        assert_eq!(Some("console_direct"), handler("console_direct+"));
        assert_eq!(Some("console_cohesion"), handler("console_cohesion-"));
        assert_eq!(Some("summary"), handler("summary"));
        assert_eq!(None, handler("console_std+"));
        assert_eq!(None, handler("+console_direct"));
        // Every one of them has what it does.
        assert!(HANDLERS.iter().all(|(_, help, _)| !help.is_empty()));
    }
}
