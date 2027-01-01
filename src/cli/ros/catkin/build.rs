//! The options of `catkin build` that rbm knows, each with what it takes and
//! what it does. Tab offers them after the `--` of `rbm build` in a workspace
//! that catkin builds, where everything goes to catkin.

/// An option of `catkin build`: the name offered first, then its aliases,
/// which catkin takes the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    pub names: &'static [&'static str],
    pub takes: Takes,
    pub help: &'static str,
}

/// What comes after an option on the command line of catkin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    /// Nothing: the option is a flag.
    Nothing,
    /// A whole number.
    Number,
    /// One word: a path, or the name of a profile.
    Word,
    /// A package of the workspace.
    Package,
    /// Anything, as many words as named, up to a `--`: what goes to CMake or
    /// to make.
    Words,
}

impl Takes {
    /// Whether one word is all the option takes, so that the word after it is
    /// an option again.
    pub fn one(self) -> bool {
        matches!(self, Takes::Number | Takes::Word | Takes::Package)
    }
}

/// An entry of [`BUILD`], shortly: its names, then what it takes where it
/// takes anything, then what it does.
macro_rules! setting {
    ($names:expr, $help:literal) => {
        Setting {
            names: &$names,
            takes: Takes::Nothing,
            help: $help,
        }
    };
    ($names:expr, $takes:expr, $help:literal) => {
        Setting {
            names: &$names,
            takes: $takes,
            help: $help,
        }
    };
}

/// The options of `catkin build`, in the order of its help page, `--help`
/// left out. The packages it builds are named without an option.
pub const BUILD: [Setting; 35] = [
    setting!(
        ["--workspace", "-w"],
        Takes::Word,
        "The workspace to build, or a directory in it"
    ),
    setting!(
        ["--profile"],
        Takes::Word,
        "The profile whose configuration to use"
    ),
    setting!(
        ["--dry-run", "-n"],
        "List the packages to be built, and build nothing"
    ),
    setting!(
        ["--get-env"],
        Takes::Package,
        "Print the environment a package is built in"
    ),
    setting!(["--this"], "Build the package of the current directory"),
    setting!(
        ["--no-deps"],
        "Only the packages named, not their dependencies"
    ),
    setting!(["--unbuilt"], "Build the packages not built yet"),
    setting!(
        ["--start-with"],
        Takes::Package,
        "Build a package and those which depend on it, skipping any before it"
    ),
    setting!(
        ["--start-with-this"],
        "As `--start-with`, from the package of the current directory"
    ),
    setting!(
        ["--continue-on-failure", "-c"],
        "Go on with the packages whose dependencies built when one fails"
    ),
    setting!(
        ["--force-cmake"],
        "Run cmake for every package, whatever changed"
    ),
    setting!(["--pre-clean"], "Run `make clean` before each package"),
    setting!(
        ["--no-install-lock"],
        "Let the install steps of the packages run at the same time"
    ),
    setting!(
        ["--save-config"],
        "Keep these options in the profile for the next build"
    ),
    setting!(
        ["--jobs", "-j"],
        Takes::Number,
        "The most build jobs at once, over all the packages"
    ),
    setting!(
        ["--parallel-packages", "-p"],
        Takes::Number,
        "The most packages built at once"
    ),
    setting!(
        ["--load-average", "-l"],
        Takes::Number,
        "The load average past which no job starts"
    ),
    setting!(
        ["--jobserver"],
        "Limit the jobs of make over all the packages with catkin's job server"
    ),
    setting!(
        ["--no-jobserver"],
        "Use an external job server instead, as distcc"
    ),
    setting!(
        ["--env-cache"],
        "Reuse the environment of a resultspace sourced before"
    ),
    setting!(
        ["--no-env-cache"],
        "Source a resultspace again for its environment"
    ),
    setting!(
        ["--cmake-args"],
        Takes::Words,
        "What to pass to CMake: everything up to a `--`"
    ),
    setting!(["--no-cmake-args"], "Pass nothing to CMake"),
    setting!(
        ["--make-args"],
        Takes::Words,
        "What to pass to make: everything up to a `--`"
    ),
    setting!(["--no-make-args"], "Pass nothing to make"),
    setting!(
        ["--catkin-make-args"],
        Takes::Words,
        "What to pass to make for catkin packages only: everything up to a `--`"
    ),
    setting!(
        ["--no-catkin-make-args"],
        "Pass nothing to make for catkin packages"
    ),
    setting!(
        ["--verbose", "-v"],
        "Print the output of each command in a block of its own once it ends"
    ),
    setting!(
        ["--interleave-output", "-i"],
        "Print the output of the commands as it comes, together"
    ),
    setting!(["--no-status"], "Print no status line"),
    setting!(
        ["--summarize", "--summary", "-s"],
        "Add a summary at the end of the build"
    ),
    setting!(
        ["--no-summarize", "--no-summary"],
        "Add no summary at the end of the build"
    ),
    setting!(
        ["--override-build-tool-check"],
        "Build in a workspace that another tool built before"
    ),
    setting!(
        ["--limit-status-rate", "--status-rate"],
        Takes::Number,
        "The updates of the status bar per second; 0 for no limit"
    ),
    setting!(["--no-notify"], "Show no pop-up notification at the end"),
];

/// The option a word names, by its name or by an alias.
pub fn named(word: &str) -> Option<&'static Setting> {
    BUILD.iter().find(|setting| setting.names.contains(&word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_option_is_found_by_its_name_and_by_its_aliases() {
        for name in ["--jobs", "-j"] {
            assert_eq!(Takes::Number, named(name).unwrap().takes);
        }
        assert_eq!("--summarize", named("--summary").unwrap().names[0]);
        assert_eq!("--summarize", named("-s").unwrap().names[0]);
        assert_eq!(
            "--limit-status-rate",
            named("--status-rate").unwrap().names[0]
        );
        // A short name is not a long one with its dashes off.
        assert!(named("j").is_none());
        assert!(named("--no-such-option").is_none());
    }

    #[test]
    fn the_options_offered_are_long_and_distinct() {
        let offered = BUILD
            .iter()
            .map(|setting| setting.names[0])
            .collect::<Vec<_>>();
        assert!(
            offered.iter().all(|name| name.starts_with("--")),
            "{offered:?}"
        );
        let mut sorted = offered.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(offered.len(), sorted.len());
    }
}
