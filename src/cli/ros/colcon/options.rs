//! The options of `colcon build` that rbm knows, each with what it does and
//! what it takes. Tab offers them after the `--` of `rbm build`, where
//! everything goes to colcon; `rbm set colcon` writes some of them into the
//! defaults of colcon.

/// An option of `colcon build`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    pub name: &'static str,
    pub takes: Takes,
    pub help: &'static str,
}

/// What comes after an option on the command line of colcon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    /// Nothing.
    Nothing,
    /// One of a few words.
    OneOf(&'static [&'static str]),
    /// Packages of the workspace, as many as named, until the next option.
    Packages,
    /// Something else, that Tab has nothing to offer for.
    Text,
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

/// The options of `colcon build`, as its help page lists them with ROS 2
/// installed: colcon-core, and what its cmake, ament_cmake, catkin and mixin
/// extensions add. colcon itself refuses the ones of an extension that is not
/// on the machine.
pub const BUILD: [Setting; 45] = [
    setting!(
        "--build-base",
        Takes::Text,
        "The base path for all build directories (default: build)"
    ),
    setting!(
        "--install-base",
        Takes::Text,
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
        Takes::Text,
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
        Takes::Text,
        "The most packages to process in parallel, 0 for no limit"
    ),
    setting!(
        "--event-handlers",
        Takes::Text,
        "Event handlers to switch on (+) or off (-), as console_cohesion+"
    ),
    setting!(
        "--ignore-user-meta",
        "Ignore the *.meta files in the colcon config directory of the user"
    ),
    setting!(
        "--metas",
        Takes::Text,
        "The directories with a colcon.meta, or files like it (default: ./colcon.meta)"
    ),
    setting!(
        "--base-paths",
        Takes::Text,
        "The base paths to crawl for packages (default: .)"
    ),
    setting!(
        "--packages-ignore",
        Takes::Packages,
        "Ignore packages as if they were not discovered"
    ),
    setting!(
        "--packages-ignore-regex",
        Takes::Text,
        "Ignore the packages whose name matches a pattern"
    ),
    setting!(
        "--paths",
        Takes::Text,
        "The paths to check for a package, shell wildcards allowed"
    ),
    setting!(
        "--packages-up-to",
        Takes::Packages,
        "Only these packages and their recursive dependencies"
    ),
    setting!(
        "--packages-up-to-regex",
        Takes::Text,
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
        Takes::Text,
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
        Takes::Text,
        "Only the packages whose name matches a pattern"
    ),
    setting!(
        "--packages-skip-regex",
        Takes::Text,
        "Leave out the packages whose name matches a pattern"
    ),
    setting!(
        "--packages-start",
        Takes::Packages,
        "Skip the packages before this one in build order"
    ),
    setting!(
        "--packages-end",
        Takes::Packages,
        "Skip the packages after this one in build order"
    ),
    setting!(
        "--allow-overriding",
        Takes::Packages,
        "Build packages that an underlay workspace has as well"
    ),
    setting!(
        "--cmake-args",
        Takes::Text,
        "Arguments for the CMake projects"
    ),
    setting!(
        "--cmake-target",
        Takes::Text,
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
        Takes::Text,
        "Arguments for the ament_cmake packages"
    ),
    setting!(
        "--catkin-cmake-args",
        Takes::Text,
        "Arguments for the catkin packages"
    ),
    setting!(
        "--catkin-skip-building-tests",
        "Do not build the tests of catkin packages"
    ),
    setting!("--mixin-files", Takes::Text, "More files providing mixins"),
    setting!(
        "--mixin",
        Takes::Text,
        "A mixin: a named set of these options"
    ),
];

/// The option called `word`, when it is one of them.
pub fn named(word: &str) -> Option<&'static Setting> {
    BUILD.iter().find(|setting| setting.name == word)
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
        assert_eq!(Takes::Text, named("--cmake-target").unwrap().takes);
        assert_eq!(Takes::Text, named("--cmake-args").unwrap().takes);
    }
}
