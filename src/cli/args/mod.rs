use std::ffi::OsString;
use std::io::IsTerminal;
use std::path::PathBuf;

use clap::{Args, Command, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};

use super::error::{CliError, CliResult};
use super::ros::config::FILE_NAME;
use super::shell::ColorChoice;
use super::{LONG_VERSION, VERSION};

/// Where a help page lists an option, after the common ones, which come first
/// as they do in Cargo: the command's own, then its switches, then the file
/// it acts on. Tab offers the same three as blocks of their own, the first
/// of them first; see [`block`]. Every option has a place on a page: one
/// without is listed with help, at 999.
const OWN: usize = 10;
const SWITCHES: usize = 40;
const SCOPE: usize = 50;
const COMMON: usize = 0;

/// A block of the options Tab offers, the first of them first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::cli) enum Block {
    /// What the command sets.
    Own,
    /// Its switches, and the file it acts on.
    Switches,
    /// What every command takes.
    Common,
    /// Help, and version.
    Last,
}

/// The block an option is offered in: what the command sets first, on its
/// own, then its switches and the file it acts on, then what every command
/// takes, and help last. The option's place on its help page says which it
/// is; `id` is the name clap knows it by.
pub(in crate::cli) fn block(id: &str, place: usize) -> Block {
    match id {
        "help" | "version" => Block::Last,
        _ if place >= SWITCHES => Block::Switches,
        _ if place >= OWN => Block::Own,
        _ => Block::Common,
    }
}

/// What rbm is, in one line: the `about` of the command, and the line under
/// the picture over its help page.
const ABOUT: &str = "Boot Manager for ROS projects";

#[derive(Debug, Parser)]
#[command(name = "rbm")]
#[command(about = ABOUT)]
#[command(
    version = VERSION,
    long_version = std::sync::LazyLock::force(&LONG_VERSION).as_str(),
    long_about = None,
    after_help = "See 'rbm help <command>' for more information on a specific command.",
    arg_required_else_help = true
)]
pub struct Cli {
    /// Coloring policy for terminal output
    #[arg(
        long,
        global = true,
        value_enum,
        default_value_t,
        display_order = COMMON
    )]
    pub color: ColorChoice,

    /// Show diagnostic details
    #[arg(
        short,
        long,
        global = true,
        action = clap::ArgAction::Count,
        conflicts_with = "quiet",
        display_order = COMMON + 1
    )]
    pub verbose: u8,

    /// Hide normal human-facing status output
    #[arg(
        short,
        long,
        global = true,
        conflicts_with = "verbose",
        display_order = COMMON + 2
    )]
    pub quiet: bool,

    /// Which rbm.toml to act on; the commands that work on one take the same
    /// options after their name.
    #[command(flatten)]
    pub scope: Scope,

    #[command(subcommand)]
    pub command: Commands,
}

/// Which `rbm.toml` a command acts on.
#[derive(Debug, Clone, Default, Args)]
pub struct Scope {
    /// Config file to act on, and nothing above it (default: rbm.toml, here or above)
    #[arg(
        short,
        long,
        value_name = "FILE",
        add = super::completions::config_file_completer(),
        conflicts_with_all = ["user", "global"],
        display_order = SCOPE
    )]
    pub config: Option<PathBuf>,

    /// Act on the rbm.toml in the home directory
    #[arg(
        long,
        conflicts_with_all = ["config", "global"],
        display_order = SCOPE + 1
    )]
    pub user: bool,

    /// Act on the rbm.toml of the whole machine, /etc/rbm/rbm.toml
    #[arg(
        long,
        conflicts_with_all = ["config", "user"],
        display_order = SCOPE + 2
    )]
    pub global: bool,
}

impl Scope {
    /// Whether one of the three was given.
    fn given(&self) -> bool {
        self.config.is_some() || self.user || self.global
    }
}

/// The switches of the commands that change what the service manager runs.
#[derive(Debug, Clone, Default, Args)]
pub struct Switches {
    /// Include services with start or stop set to manual
    #[arg(short, long, display_order = SWITCHES)]
    pub all: bool,

    /// Skip confirmation prompts, taking yes for an answer
    #[arg(short, long, display_order = SWITCHES + 1)]
    pub force: bool,

    /// List what would be done without changing anything
    #[arg(short, long, display_order = SWITCHES + 2)]
    pub dry_run: bool,
}

/// What `install`, `apply`, `start` and `restart` build before their own work.
#[derive(Debug, Clone, Default, Args)]
pub struct Build {
    /// Build what the services run first, as `rbm build` does
    #[arg(short, long, display_order = OWN)]
    pub build: bool,

    /// Not taken: the build was done by the run before `sudo`, which builds nothing again
    #[arg(long, hide = true, requires = "build")]
    pub built: bool,

    /// Stop the services that run what is built first, without asking; after `=`, those only, apart by commas
    #[arg(
        long,
        value_name = "SERVICES",
        require_equals = true,
        num_args = 0..=1,
        default_missing_value = "",
        value_delimiter = ',',
        requires = "build",
        conflicts_with = "no_stop",
        add = super::completions::service_completer(),
        display_order = OWN + 2
    )]
    pub stop: Option<Vec<String>>,

    /// Build as the services run, and ask nothing
    #[arg(
        long,
        requires = "build",
        conflicts_with = "stop",
        display_order = OWN + 3
    )]
    pub no_stop: bool,

    /// Not taken: what the run before `sudo` stopped for the build, which starts them again
    #[arg(long, hide = true, requires = "built", num_args = 1.., value_name = "UNIT")]
    pub stopped: Vec<String>,
}

impl Build {
    /// Whether the build is to run now: asked for, and not done by the run
    /// before `sudo`. The build runs as the user who started the command, and
    /// only what needs root is run again as root.
    pub fn asked(&self) -> bool {
        self.build && !self.built
    }

    /// What the run as root is given beyond the arguments of this one: that
    /// the build was done, and what it stopped, which is started again there.
    pub fn carried(&self, stopped: &[String]) -> Vec<OsString> {
        if !self.asked() {
            return Vec::new();
        }
        let mut carried: Vec<OsString> = vec!["--built".into()];
        if !stopped.is_empty() {
            carried.push("--stopped".into());
            carried.extend(stopped.iter().map(OsString::from));
        }
        carried
    }
}

/// What a build does with the services that run what it builds: asked where
/// `--stop` and `--no-stop` were both left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Stopping {
    /// Ask whether to stop them first, where there is a terminal to ask on.
    #[default]
    Ask,
    /// Stop them all first.
    All,
    /// Stop those named after `--stop=` first.
    Only(Vec<String>),
    /// Stop none, and build as they run.
    None,
}

impl Stopping {
    /// What `--stop` and `--no-stop` say, `stop` as the option was given and
    /// nothing where it was not: bare, all of them; with `=`, those named.
    fn given(stop: &[String], no_stop: bool) -> Self {
        if no_stop {
            return Self::None;
        }
        let named: Vec<String> = stop
            .iter()
            .filter(|name| !name.is_empty())
            .cloned()
            .collect();
        if !named.is_empty() {
            Self::Only(named)
        } else if stop.is_empty() {
            Self::Ask
        } else {
            Self::All
        }
    }
}

/// The switches of the commands that change files rather than services.
#[derive(Debug, Clone, Default, Args)]
pub struct Confirmation {
    /// Skip confirmation prompts, taking yes for an answer
    #[arg(short, long, display_order = SWITCHES)]
    pub force: bool,

    /// List what would be done without changing anything
    #[arg(short, long, display_order = SWITCHES + 1)]
    pub dry_run: bool,
}

impl From<&Confirmation> for Switches {
    fn from(confirmation: &Confirmation) -> Self {
        Switches {
            all: false,
            force: confirmation.force,
            dry_run: confirmation.dry_run,
        }
    }
}

/// The switches of `start`, `stop`, `restart`, `enable` and `disable`, which
/// ask nothing that `--force` could answer.
#[derive(Debug, Clone, Default, Args)]
pub struct Selection {
    /// Include services with start or stop set to manual
    #[arg(short, long, display_order = SWITCHES)]
    pub all: bool,

    /// List what would be done without changing anything
    #[arg(short, long, display_order = SWITCHES + 2)]
    pub dry_run: bool,
}

impl From<&Selection> for Switches {
    fn from(selection: &Selection) -> Self {
        Switches {
            all: selection.all,
            force: false,
            dry_run: selection.dry_run,
        }
    }
}

/// The switch of `build`, `set colcon` and `set catkin`: the first runs colcon
/// as it is, the others write a file, and none asks anything.
#[derive(Debug, Clone, Default, Args)]
pub struct Plan {
    /// List what would be done without changing anything
    #[arg(short, long, display_order = SWITCHES + 2)]
    pub dry_run: bool,
}

impl From<&Plan> for Switches {
    fn from(plan: &Plan) -> Self {
        Switches {
            all: false,
            force: false,
            dry_run: plan.dry_run,
        }
    }
}

/// What the wizard of `rbm add` would ask, answered on the command line
/// instead, for a package that is named. What is left out is asked for, unless
/// `--yes` takes the default.
#[derive(Debug, Clone, Default, Args)]
pub struct Choices {
    /// Run the package by this launch file, as `--list` names it
    #[arg(
        long,
        value_name = "FILE",
        requires = "target",
        conflicts_with = "run",
        display_order = OWN + 4
    )]
    pub launch: Option<String>,
    /// Run the package by this executable, as `--list` names it
    #[arg(
        long,
        value_name = "EXECUTABLE",
        requires = "target",
        display_order = OWN + 5
    )]
    pub run: Option<String>,
    /// A value for a launch argument, as ROS takes it on its command line
    #[arg(
        long,
        value_name = "NAME:=VALUE",
        action = clap::ArgAction::Append,
        requires = "target",
        conflicts_with = "run",
        display_order = OWN + 6
    )]
    pub argument: Vec<String>,
    /// A parameter for the node, as ROS 2 takes it on its command line
    #[arg(
        long,
        value_name = "KEY:=VALUE",
        action = clap::ArgAction::Append,
        requires = "run",
        display_order = OWN + 7
    )]
    pub param: Vec<String>,
    /// A parameter file of the package, for the node
    #[arg(
        long,
        value_name = "FILE",
        requires = "run",
        display_order = OWN + 8
    )]
    pub params_file: Option<String>,
    /// The name of the unit, in place of the one rbm works out
    #[arg(
        long,
        value_name = "NAME",
        requires = "target",
        display_order = OWN + 9
    )]
    pub name: Option<String>,
    /// What the service does, as `rbm status` shows it
    #[arg(
        long,
        value_name = "TEXT",
        requires = "target",
        display_order = OWN + 10
    )]
    pub description: Option<String>,
    /// Overwrite a service of that name that is in the file already
    #[arg(long, display_order = OWN + 11)]
    pub replace: bool,
    /// Ask nothing: the first way to run it, and the defaults for the rest
    #[arg(short, long, display_order = SWITCHES)]
    pub yes: bool,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Create rbm.toml for the workspace in the current directory
    Init {
        /// Write a short file: the commands, one example service and the sections
        #[arg(long, display_order = OWN)]
        minimal: bool,
        /// Fill the file with the two demo nodes of ROS 2, talker and listener
        #[arg(long, conflicts_with = "minimal", display_order = OWN + 1)]
        demo: bool,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        confirm: Confirmation,
    },

    /// Put the service files in place without starting them
    #[command(visible_alias = "i")]
    Install {
        /// Services to install, by unit name or without the suffix
        #[arg(value_name = "SERVICE", add = super::completions::service_completer())]
        services: Vec<String>,
        #[command(flatten)]
        build: Build,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        switches: Switches,
    },

    /// Put the service files in place and bring the services up, and take down what the file no longer has
    Apply {
        /// Services to apply, by unit name or without the suffix
        #[arg(value_name = "SERVICE", add = super::completions::service_completer())]
        services: Vec<String>,
        #[command(flatten)]
        build: Build,
        /// How long to wait for a started service to stay up and become healthy, in seconds, instead of the file's `confirm_sec` and the time its checks give it
        #[arg(long, value_name = "SEC", display_order = OWN + 1)]
        wait: Option<u32>,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        switches: Switches,
    },

    /// Stop, disable, and remove the services
    Uninstall {
        /// Services to uninstall, by unit name or without the suffix
        #[arg(value_name = "SERVICE", add = super::completions::service_completer())]
        services: Vec<String>,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        switches: Switches,
    },

    /// Start services (default: all that start on their own)
    Start {
        /// Services to start, by unit name or without the suffix
        #[arg(value_name = "SERVICE", add = super::completions::service_completer())]
        services: Vec<String>,
        #[command(flatten)]
        build: Build,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        selection: Selection,
    },

    /// Stop services (default: all that are not kept running)
    Stop {
        /// Services to stop, by unit name or without the suffix
        #[arg(value_name = "SERVICE", add = super::completions::service_completer())]
        services: Vec<String>,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        selection: Selection,
    },

    /// Restart services (default: all that are neither on demand nor kept running)
    Restart {
        /// Services to restart, by unit name or without the suffix
        #[arg(value_name = "SERVICE", add = super::completions::service_completer())]
        services: Vec<String>,
        #[command(flatten)]
        build: Build,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        selection: Selection,
    },

    /// Enable services to start on boot
    Enable {
        /// Services to enable, by unit name or without the suffix
        #[arg(value_name = "SERVICE", add = super::completions::service_completer())]
        services: Vec<String>,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        selection: Selection,
    },

    /// Disable services from starting on boot
    Disable {
        /// Services to disable, by unit name or without the suffix
        #[arg(value_name = "SERVICE", add = super::completions::service_completer())]
        services: Vec<String>,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        selection: Selection,
    },

    /// Show what the services are doing
    #[command(visible_alias = "st")]
    Status {
        /// Services to show (default: every service of this workspace, then of those above it)
        #[arg(value_name = "SERVICE", add = super::completions::service_completer())]
        services: Vec<String>,
        /// Show the full status from the service manager, with the last log lines
        #[arg(short, long, display_order = OWN)]
        long: bool,
        /// Show every unit rbm manages on this machine, whichever file declares it
        #[arg(long, display_order = OWN + 1)]
        machine: bool,
        /// Print the services as one JSON document, for a tool to read
        #[arg(long, conflicts_with = "long", display_order = OWN + 2)]
        json: bool,
        /// Draw the table again every second until Ctrl+C; with `--json`, one document each time
        #[arg(long, conflicts_with = "long", display_order = OWN + 3)]
        watch: bool,
        /// Exit with code 1 where `rbm apply` would change something, as a script asks
        #[arg(
            long,
            conflicts_with = "long",
            conflicts_with = "machine",
            display_order = OWN + 4
        )]
        check: bool,
        #[command(flatten)]
        scope: Scope,
    },

    /// Follow the logs of the services: a viewer on a terminal, plain lines otherwise
    #[command(visible_alias = "log")]
    Logs {
        /// Services to show (default: every service of this workspace and its submodules)
        #[arg(value_name = "SERVICE", add = super::completions::service_completer())]
        services: Vec<String>,
        /// Print the last lines and exit, without the viewer
        #[arg(short, long, display_order = OWN)]
        recent: bool,
        /// How many lines of the past to show first
        #[arg(
            long,
            value_name = "N",
            default_value_t = 100,
            display_order = OWN + 1
        )]
        lines: usize,
        #[command(flatten)]
        scope: Scope,
    },

    /// Print the unit names, one per line
    #[command(visible_alias = "ls")]
    List {
        /// Show every unit rbm manages on this machine, whichever file declares it
        #[arg(long, display_order = OWN)]
        machine: bool,
        #[command(flatten)]
        scope: Scope,
    },

    /// Stop, disable and remove the units whose rbm.toml is gone
    Prune {
        /// Also look through the unit directory this file chose
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        confirm: Confirmation,
    },

    /// Add services by looking into the packages of the workspace
    Add {
        /// A package by name, or a path in the workspace
        #[arg(
            value_name = "TARGET",
            add = super::completions::package_completer()
        )]
        target: Option<String>,
        /// Add every package that is offered
        #[arg(long, display_order = OWN)]
        all_packages: bool,
        /// Also offer the packages from outside the workspace, after its own
        #[arg(short, long, display_order = OWN + 1)]
        external: bool,
        /// Run `rbm apply` afterwards
        #[arg(short, long, display_order = OWN + 2)]
        apply: bool,
        /// Print what could be added, with the launch files, executables and arguments of each package, as JSON
        #[arg(
            long,
            conflicts_with_all = [
                "all_packages", "apply", "launch", "run", "argument", "param", "params_file",
                "name", "description", "replace", "yes"
            ],
            display_order = OWN + 3
        )]
        list: bool,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        choices: Choices,
    },

    /// Build the packages the named services run, or the whole workspace, with colcon or with catkin
    Build {
        /// Services whose packages to build, by unit name or without the suffix
        #[arg(value_name = "SERVICE", add = super::completions::service_completer())]
        services: Vec<String>,
        /// What `colcon build` or `catkin build` takes, after `--`
        #[arg(last = true, value_name = "OPTIONS")]
        colcon: Vec<OsString>,
        /// Stop the services that run what is built first, without asking; after `=`, those only, apart by commas
        #[arg(
            long,
            value_name = "SERVICES",
            require_equals = true,
            num_args = 0..=1,
            default_missing_value = "",
            value_delimiter = ',',
            conflicts_with = "no_stop",
            add = super::completions::service_completer(),
            display_order = OWN
        )]
        stop: Option<Vec<String>>,
        /// Build as the services run, and ask nothing
        #[arg(long, conflicts_with = "stop", display_order = OWN + 1)]
        no_stop: bool,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        plan: Plan,
    },

    /// Show the directories registered below a workspace, register one, or take one out
    Submodule {
        #[command(flatten)]
        scope: Scope,
        #[command(subcommand)]
        command: Option<SubmoduleCommand>,
    },

    /// Set up the shell for ROS: the DDS variables, the defaults of colcon and of catkin, and the shell completion
    Set {
        /// None for the panel, which asks; `ros2`, `completion`, `colcon`, `catkin` and `wsl` do one of them each
        #[command(subcommand)]
        command: Option<SetCommand>,
        /// Take the values rbm recommends for everything, and ask nothing
        #[arg(long, display_order = OWN)]
        recommended: bool,
        /// For every user of the machine, in /etc, instead of this user
        #[arg(long, display_order = SCOPE)]
        global: bool,
        /// Ask nothing: the values rbm recommends, without the panel
        #[arg(short, long, display_order = SWITCHES)]
        force: bool,
        /// List what would be written and write nothing; saving the panel only lists
        #[arg(short, long, display_order = SWITCHES + 1)]
        dry_run: bool,
    },

    /// Replace the rbm that runs with the latest release
    Upgrade {
        /// Take the release from this index, in place of GitHub
        #[arg(long, value_name = "URL", display_order = OWN)]
        releases: Option<String>,
        /// Take the latest beta in place of the latest release
        #[arg(long, display_order = OWN + 1, conflicts_with = "release")]
        beta: bool,
        /// Take the latest release from a beta, or from a newer rbm, too
        #[arg(long, display_order = OWN + 2)]
        release: bool,
        #[command(flatten)]
        plan: Plan,
    },

    /// Check this machine and the workspace, and say what to do about what is wrong
    Doctor {
        /// Print the checks as one JSON document, for a tool to read
        #[arg(long, display_order = OWN)]
        json: bool,
        #[command(flatten)]
        scope: Scope,
    },
}

impl Commands {
    /// The file and the switches the command takes, as it was given. `None`
    /// for a command that has no file to act on.
    fn options(&self) -> (Option<Scope>, Switches) {
        match self {
            Commands::Init { scope, confirm, .. } => (Some(scope.clone()), Switches::from(confirm)),
            Commands::Install {
                scope, switches, ..
            }
            | Commands::Apply {
                scope, switches, ..
            }
            | Commands::Uninstall {
                scope, switches, ..
            } => (Some(scope.clone()), switches.clone()),
            Commands::Start {
                scope, selection, ..
            }
            | Commands::Stop {
                scope, selection, ..
            }
            | Commands::Restart {
                scope, selection, ..
            }
            | Commands::Enable {
                scope, selection, ..
            }
            | Commands::Disable {
                scope, selection, ..
            } => (Some(scope.clone()), Switches::from(selection)),
            Commands::Status { scope, .. } | Commands::Logs { scope, .. } => {
                (Some(scope.clone()), Switches::default())
            }
            Commands::List { scope, .. } | Commands::Add { scope, .. } => {
                (Some(scope.clone()), Switches::default())
            }
            Commands::Prune { scope, confirm } => (Some(scope.clone()), Switches::from(confirm)),
            Commands::Build { scope, plan, .. } => (Some(scope.clone()), Switches::from(plan)),
            Commands::Submodule { scope, command } => {
                // The file options go before or after the subcommand, as
                // before any command; the one after it wins.
                let (inner, switches) = match command {
                    None => (None, Switches::default()),
                    Some(SubmoduleCommand::Status { scope, .. }) => {
                        (Some(scope.clone()), Switches::default())
                    }
                    Some(
                        SubmoduleCommand::Add { scope, confirm, .. }
                        | SubmoduleCommand::Remove { scope, confirm, .. },
                    ) => (Some(scope.clone()), Switches::from(confirm)),
                };
                (
                    inner
                        .filter(|inner| inner.given())
                        .or_else(|| Some(scope.clone())),
                    switches,
                )
            }
            // It works on no file of a workspace; its subcommands have options
            // of their own, but the catkin of a workspace is one.
            Commands::Set {
                command,
                force,
                dry_run,
                ..
            } => {
                let mut switches = Switches {
                    all: false,
                    force: *force,
                    dry_run: *dry_run,
                };
                let scope = match command {
                    Some(SetCommand::Catkin { config, plan, .. }) => {
                        switches.dry_run |= plan.dry_run;
                        Some(Scope {
                            config: config.clone(),
                            user: false,
                            global: false,
                        })
                    }
                    _ => None,
                };
                (scope, switches)
            }
            // No file of a workspace is worked on.
            Commands::Upgrade { plan, .. } => (None, Switches::from(plan)),
            // It reads the file, and the machine, and changes nothing.
            Commands::Doctor { scope, .. } => (Some(scope.clone()), Switches::default()),
        }
    }

    /// What a command that builds is told about the services that run what it
    /// builds: `--build` is theirs, and with it `--stop` and `--no-stop`;
    /// asking, for the others.
    fn stopping(&self) -> Stopping {
        match self {
            Commands::Build { stop, no_stop, .. } => {
                Stopping::given(stop.as_deref().unwrap_or_default(), *no_stop)
            }
            Commands::Install { build, .. }
            | Commands::Apply { build, .. }
            | Commands::Start { build, .. }
            | Commands::Restart { build, .. } => {
                Stopping::given(build.stop.as_deref().unwrap_or_default(), build.no_stop)
            }
            _ => Stopping::Ask,
        }
    }
}

/// These options select and scope; they are read by every command.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub config: Option<PathBuf>,
    pub user: bool,
    pub global: bool,
    /// Include the services kept out of the group by `start` or `stop`.
    pub all: bool,
    pub force: bool,
    pub dry_run: bool,
    pub verbose: bool,
    /// What a build does with the services that run what it builds.
    pub stopping: Stopping,
    /// Whether to hide the normal output, and how to color it: said again to
    /// the commands rbm runs as root through `sudo`.
    pub quiet: bool,
    pub color: ColorChoice,
}

impl Options {
    pub fn from(cli: &Cli) -> CliResult<Options> {
        // A command's own choice wins over one given before its name.
        let (scope, switches) = cli.command.options();
        let scope = match scope {
            Some(scope) if scope.given() => scope,
            Some(_) => cli.scope.clone(),
            None if cli.scope.given() => {
                return Err(CliError::with_help(
                    format!(
                        "`rbm {}` does not act on a {FILE_NAME}",
                        cli.command.name()
                    ),
                    "leave the file options out, or name a command that has one, such as `rbm list --user`".to_string(),
                ));
            }
            None => cli.scope.clone(),
        };
        Ok(Options {
            config: scope.config.clone(),
            user: scope.user,
            global: scope.global,
            all: switches.all,
            force: switches.force,
            dry_run: switches.dry_run,
            verbose: cli.verbose > 0,
            stopping: cli.command.stopping(),
            quiet: cli.quiet,
            color: cli.color,
        })
    }
}

impl Commands {
    /// What the command is called on the command line.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Commands::Init { .. } => "init",
            Commands::Install { .. } => "install",
            Commands::Apply { .. } => "apply",
            Commands::Uninstall { .. } => "uninstall",
            Commands::Start { .. } => "start",
            Commands::Stop { .. } => "stop",
            Commands::Restart { .. } => "restart",
            Commands::Enable { .. } => "enable",
            Commands::Disable { .. } => "disable",
            Commands::Status { .. } => "status",
            Commands::Logs { .. } => "logs",
            Commands::List { .. } => "list",
            Commands::Prune { .. } => "prune",
            Commands::Build { .. } => "build",
            Commands::Add { .. } => "add",
            Commands::Submodule { .. } => "submodule",
            Commands::Set { .. } => "set",
            Commands::Upgrade { .. } => "upgrade",
            Commands::Doctor { .. } => "doctor",
        }
    }
}

/// What a `set` option was given as: a value, or nothing at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Given {
    Value(String),
    Bare,
}

impl Given {
    /// `None` when the option was left out, `Bare` when it stands alone.
    pub fn parse(option: Option<String>) -> Option<Given> {
        option.map(|value| {
            if value == "?" {
                Given::Bare
            } else {
                Given::Value(value)
            }
        })
    }
}

/// What `rbm submodule` does: look, register, or take out.
#[derive(Debug, Subcommand)]
pub enum SubmoduleCommand {
    /// Show every registered directory, and what each registers in turn
    Status {
        /// Registered directories to show, by their path from this workspace
        #[arg(value_name = "PATH", add = super::completions::submodule_completer())]
        paths: Vec<String>,
        /// Print the directories as one JSON document, nested as they are registered, for a tool to read
        #[arg(long, display_order = OWN)]
        json: bool,
        #[command(flatten)]
        scope: Scope,
    },
    /// Register a directory below the workspace that has an rbm.toml of its own
    Add {
        /// Directories to register (default: pick from those below that are not registered)
        #[arg(value_name = "PATH", add = super::completions::submodule_completer())]
        paths: Vec<String>,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        confirm: Confirmation,
    },
    /// Take directories out of the list again; nothing is uninstalled
    Remove {
        /// Registered directories to take out
        #[arg(
            value_name = "PATH",
            required = true,
            add = super::completions::submodule_completer()
        )]
        paths: Vec<String>,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        confirm: Confirmation,
    },
}

/// What `rbm set` writes. Each subcommand takes its own options, after its name.
#[derive(Debug, Subcommand)]
pub enum SetCommand {
    /// Write ROS_DOMAIN_ID, RMW_IMPLEMENTATION and ROS_LOCALHOST_ONLY into the startup files of the shells
    Ros2 {
        /// ROS_DOMAIN_ID; given without a value, the default of 0 is confirmed first
        #[arg(
            long,
            value_name = "N",
            num_args = 0..=1,
            default_missing_value = "?",
            add = super::ros::commands::set::values::domain_id_completer(),
            display_order = OWN
        )]
        domain_id: Option<String>,
        /// RMW_IMPLEMENTATION, as cyclonedds, fastrtps or an rmw_* name
        #[arg(
            long,
            value_name = "NAME",
            num_args = 0..=1,
            default_missing_value = "?",
            add = super::ros::commands::set::values::rmw_completer(),
            display_order = OWN + 1
        )]
        rmw: Option<String>,
        /// ROS_LOCALHOST_ONLY, 0 or 1
        #[arg(
            long,
            value_name = "0|1",
            num_args = 0..=1,
            default_missing_value = "?",
            add = super::ros::commands::set::values::localhost_only_completer(),
            display_order = OWN + 2
        )]
        localhost_only: Option<String>,
        /// Write into /etc for every user instead of the files of this user
        #[arg(long, display_order = SCOPE)]
        global: bool,
        #[command(flatten)]
        confirm: Confirmation,
    },
    /// Generate, install, or remove the dynamic shell completion
    Completion {
        #[command(subcommand)]
        command: CompletionCommand,
    },
    /// Set the defaults of `colcon build`: ~/.colcon/defaults.yaml, or the whole machine
    Colcon {
        #[command(flatten)]
        settings: ColconSettings,
        /// Write /etc/colcon/defaults.yaml, and point every shell of the machine at it
        #[arg(long, display_order = SCOPE)]
        global: bool,
        #[command(flatten)]
        plan: Plan,
    },
    /// Set the defaults of `catkin build` for the workspace of the nearest rbm.toml
    Catkin {
        #[command(flatten)]
        settings: CatkinSettings,
        /// The rbm.toml of the workspace to configure
        #[arg(
            short,
            long,
            value_name = "FILE",
            add = super::completions::config_file_completer(),
            display_order = SCOPE
        )]
        config: Option<PathBuf>,
        /// Not taken: catkin has no file for a user, so it is refused by name
        #[arg(long, hide = true)]
        user: bool,
        /// Not taken: catkin has no file for the whole machine, so it is refused by name
        #[arg(long, hide = true)]
        global: bool,
        #[command(flatten)]
        plan: Plan,
    },
    /// Turn systemd on in WSL: `systemd=true` under `[boot]` in /etc/wsl.conf
    Wsl {
        #[command(flatten)]
        confirm: Confirmation,
    },
}

/// On or off, as the flags of `rbm set colcon` and `rbm set catkin` take them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Switch {
    /// Write the option into the defaults
    On,
    /// Take the option out of them
    Off,
}

/// What `colcon build --executor` takes, and `off`, which takes the option
/// out of the defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Executor {
    /// The default of colcon: every package that can be built at once
    Parallel,
    /// One package at a time
    Sequential,
    /// Take the option out of the defaults
    #[value(hide = true)]
    Off,
}

/// The options of `colcon build` that `rbm set colcon` writes as defaults. A
/// flag given without a value is on; each of them takes `off` to be taken out
/// of the file again.
#[derive(Debug, Clone, Default, Args)]
pub struct ColconSettings {
    /// `--symlink-install` of colcon build: link the sources instead of copying them
    #[arg(
        long,
        value_name = "ON|OFF",
        num_args = 0..=1,
        default_missing_value = "on",
        add = super::ros::commands::set::colcon::values::switch_completer("symlink-install"),
        display_order = OWN
    )]
    pub symlink_install: Option<Switch>,

    /// `--merge-install` of colcon build: one install prefix for every package
    #[arg(
        long,
        value_name = "ON|OFF",
        num_args = 0..=1,
        default_missing_value = "on",
        add = super::ros::commands::set::colcon::values::switch_completer("merge-install"),
        display_order = OWN + 1
    )]
    pub merge_install: Option<Switch>,

    /// `--continue-on-error` of colcon build: go on with the other packages when one fails
    #[arg(
        long,
        value_name = "ON|OFF",
        num_args = 0..=1,
        default_missing_value = "on",
        add = super::ros::commands::set::colcon::values::switch_completer("continue-on-error"),
        display_order = OWN + 2
    )]
    pub continue_on_error: Option<Switch>,

    /// `--executor` of colcon build: parallel, the default of colcon, or sequential
    #[arg(
        long,
        value_name = "EXECUTOR|OFF",
        value_enum,
        add = super::ros::commands::set::colcon::values::executor_completer(),
        display_order = OWN + 3
    )]
    pub executor: Option<Executor>,

    /// `--parallel-workers` of colcon build: the most packages at once, 0 for no limit
    #[arg(
        long,
        value_name = "N|OFF",
        add = super::ros::commands::set::colcon::values::parallel_workers_completer(),
        display_order = OWN + 4
    )]
    pub parallel_workers: Option<String>,

    /// `--event-handlers` of colcon build: what it prints during a build, each handler switched on with `+` at its end or off with `-`
    #[arg(
        long,
        value_name = "HANDLER",
        num_args = 1..,
        action = clap::ArgAction::Append,
        add = super::ros::commands::set::colcon::values::handlers_completer(),
        display_order = OWN + 5
    )]
    pub event_handlers: Vec<String>,

    /// `--cmake-args` of colcon build, in one line; it takes what follows, so it goes last
    #[arg(
        long,
        value_name = "ARGS|OFF",
        allow_hyphen_values = true,
        add = super::ros::commands::set::colcon::values::off_completer(),
        display_order = OWN + 6
    )]
    pub cmake_args: Option<String>,

    /// `--cmake-target` of colcon build: this target instead of the default one
    #[arg(
        long,
        value_name = "TARGET|OFF",
        add = super::ros::commands::set::colcon::values::off_completer(),
        display_order = OWN + 7
    )]
    pub cmake_target: Option<String>,

    /// Any other option of colcon build, by the name its key has in the file of defaults, with the value to set it to, or off; may be repeated
    #[arg(
        long,
        value_names = ["OPTION", "VALUE"],
        num_args = 2,
        action = clap::ArgAction::Append,
        allow_hyphen_values = true,
        add = super::ros::commands::set::colcon::values::option_completer(),
        display_order = OWN + 8
    )]
    pub option: Vec<String>,
}

/// The options of `catkin build` that `rbm set catkin` writes into the
/// configuration of the workspace. A flag given without a value is on; each
/// of them takes `off` to go back to what catkin starts with.
#[derive(Debug, Clone, Default, Args)]
pub struct CatkinSettings {
    /// `--install` of catkin config: install each package after building it, as a catkin_make workspace does
    #[arg(
        long,
        value_name = "ON|OFF",
        num_args = 0..=1,
        default_missing_value = "on",
        hide_possible_values = true,
        add = super::ros::commands::set::catkin::values::switch_completer("install"),
        display_order = OWN
    )]
    pub install: Option<Switch>,

    /// `--isolate-install` of catkin config: an install space of its own for each package, as catkin_make_isolated does
    #[arg(
        long,
        value_name = "ON|OFF",
        num_args = 0..=1,
        default_missing_value = "on",
        hide_possible_values = true,
        add = super::ros::commands::set::catkin::values::switch_completer("isolate-install"),
        display_order = OWN + 1
    )]
    pub isolate_install: Option<Switch>,

    /// `--jobs` of catkin config: the packages to build at once, 0 for no limit
    #[arg(
        long,
        value_name = "N|OFF",
        add = super::ros::commands::set::catkin::values::jobs_completer(),
        display_order = OWN + 2
    )]
    pub jobs: Option<String>,

    /// `--buildlist` of catkin config: only these packages, as many as named
    #[arg(
        long,
        value_name = "PKG",
        num_args = 1..,
        action = clap::ArgAction::Append,
        add = super::ros::commands::set::catkin::values::packages_completer("whitelist"),
        display_order = OWN + 3
    )]
    pub buildlist: Vec<String>,

    /// `--skiplist` of catkin config: these packages left out, as many as named
    #[arg(
        long,
        value_name = "PKG",
        num_args = 1..,
        action = clap::ArgAction::Append,
        add = super::ros::commands::set::catkin::values::packages_completer("blacklist"),
        display_order = OWN + 4
    )]
    pub skiplist: Vec<String>,

    /// `--cmake-args` of catkin config, in one line; it takes what follows, so it goes last
    #[arg(
        long,
        value_name = "ARGS|OFF",
        allow_hyphen_values = true,
        add = super::ros::commands::set::catkin::values::off_completer(),
        display_order = OWN + 5
    )]
    pub cmake_args: Option<String>,

    /// `--make-args` of catkin config, in one line
    #[arg(
        long,
        value_name = "ARGS|OFF",
        allow_hyphen_values = true,
        add = super::ros::commands::set::catkin::values::off_completer(),
        display_order = OWN + 6
    )]
    pub make_args: Option<String>,

    /// `--catkin-make-args` of catkin config, in one line
    #[arg(
        long,
        value_name = "ARGS|OFF",
        allow_hyphen_values = true,
        add = super::ros::commands::set::catkin::values::off_completer(),
        display_order = OWN + 7
    )]
    pub catkin_make_args: Option<String>,

    /// Any other key of the configuration, by its name, with the value to set it to, or off; may be repeated
    #[arg(
        long,
        value_names = ["KEY", "VALUE"],
        num_args = 2,
        action = clap::ArgAction::Append,
        allow_hyphen_values = true,
        add = super::ros::commands::set::catkin::values::option_completer(),
        display_order = OWN + 8
    )]
    pub option: Vec<String>,
}

#[derive(Debug, Clone, Subcommand)]
pub enum CompletionCommand {
    /// Print the dynamic completion registration script for a shell
    Generate {
        /// Target shell
        #[arg(value_enum)]
        shell: CompletionShell,
    },
    /// Install dynamic shell completion files so Tab completion works automatically
    Install {
        /// Install only for this shell; may be repeated (defaults to bash, zsh, and fish)
        #[arg(
            short,
            long,
            value_enum,
            action = clap::ArgAction::Append,
            display_order = OWN
        )]
        shell: Vec<CompletionShell>,
        /// Install into system-wide completion directories (default when running as root)
        #[arg(long, conflicts_with = "user", display_order = SCOPE)]
        global: bool,
        /// Install into the current user's completion directories
        #[arg(long, conflicts_with = "global", display_order = SCOPE + 1)]
        user: bool,
        /// Leave shell startup files alone, even where a shell needs a hook to load its completion
        #[arg(long, display_order = SWITCHES)]
        no_rc: bool,
        /// Stage files under this directory instead of the real root (for packaging and testing)
        #[arg(
            long,
            value_name = "DIR",
            add = super::completions::directory_completer(),
            display_order = SCOPE + 2
        )]
        root: Option<PathBuf>,
    },
    /// Remove previously installed shell completion files and startup-file hooks
    Uninstall {
        /// Remove only for this shell; may be repeated (defaults to bash, zsh, and fish)
        #[arg(
            short,
            long,
            value_enum,
            action = clap::ArgAction::Append,
            display_order = OWN
        )]
        shell: Vec<CompletionShell>,
        /// Remove from system-wide completion directories (default when running as root)
        #[arg(long, conflicts_with = "user", display_order = SCOPE)]
        global: bool,
        /// Remove from the current user's completion directories
        #[arg(long, conflicts_with = "global", display_order = SCOPE + 1)]
        user: bool,
        /// Leave shell startup files alone and only remove the completion files
        #[arg(long, display_order = SWITCHES)]
        no_rc: bool,
        /// Stage files under this directory instead of the real root (for packaging and testing)
        #[arg(
            long,
            value_name = "DIR",
            add = super::completions::directory_completer(),
            display_order = SCOPE + 2
        )]
        root: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CompletionShell {
    /// GNU Bash (auto-loaded by bash-completion)
    Bash,
    /// Zsh (auto-loaded from $fpath)
    Zsh,
    /// Fish (auto-loaded from the completions directory)
    Fish,
}

impl CompletionShell {
    pub const ALL: [Self; 3] = [Self::Bash, Self::Zsh, Self::Fish];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::Zsh => "zsh",
            Self::Fish => "fish",
        }
    }
}

pub fn parse() -> Result<Cli, clap::Error> {
    parse_from(std::env::args_os())
}

pub fn parse_from<I, T>(args: I) -> Result<Cli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let args = args.into_iter().map(Into::into).collect::<Vec<OsString>>();
    let mut command = command_with_color(clap_color_choice(&args));
    let matches = match command.try_get_matches_from_mut(args) {
        Ok(matches) => matches,
        Err(mut error) => {
            misplaced(&mut error, &mut command);
            return Err(error);
        }
    };
    Cli::from_arg_matches(&matches)
}

/// An option given before the name of the subcommand that takes it, as
/// `rbm set --domain-id 42`: clap can only say it is unexpected, so a tip
/// says which subcommand it is an option of.
fn misplaced(error: &mut clap::Error, command: &mut Command) {
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    if error.kind() != ErrorKind::UnknownArgument {
        return;
    }
    let invalid = match error.get(ContextKind::InvalidArg) {
        Some(ContextValue::String(argument)) => argument.clone(),
        _ => return,
    };
    // The usage, `rbm set [OPTIONS] <COMMAND>`, names the command that
    // refused it; only a command of its own has subcommands to point at.
    let path = match error.get(ContextKind::Usage) {
        Some(ContextValue::StyledStr(usage)) => usage
            .to_string()
            .split_whitespace()
            .skip(1)
            .filter(|word| !word.starts_with(['[', '<']))
            .skip(1)
            .map(str::to_string)
            .collect::<Vec<String>>(),
        _ => return,
    };
    if path.is_empty() {
        return;
    }
    let Some(at) = path.iter().try_fold(&mut *command, |at, name| {
        at.find_subcommand_mut(name.as_str())
    }) else {
        return;
    };
    let short = invalid
        .strip_prefix('-')
        .filter(|rest| !rest.starts_with('-'));
    let takes = |argument: &clap::Arg| {
        if let Some(short) = short {
            argument.get_short() == short.chars().next()
        } else {
            argument.get_long()
                == Some(
                    invalid
                        .trim_start_matches('-')
                        .split('=')
                        .next()
                        .unwrap_or_default(),
                )
        }
    };
    let takers = at
        .get_subcommands()
        .filter(|sub| sub.get_arguments().any(takes))
        .map(Command::get_name)
        .collect::<Vec<&str>>();
    if takers.is_empty() {
        return;
    }
    let mut of = String::new();
    for (index, taker) in takers.iter().enumerate() {
        of.push_str(if index == 0 {
            ""
        } else if index + 1 == takers.len() {
            " and "
        } else {
            ", "
        });
        of.push_str(&format!("`rbm {} {taker}`", path.join(" ")));
    }
    let tips = match error.remove(ContextKind::Suggested) {
        Some(ContextValue::StyledStrs(mut tips)) => {
            tips.push(
                format!(
                    "`{invalid}` is an option of {of}, and goes after the name of the subcommand"
                )
                .into(),
            );
            tips
        }
        _ => vec![
            format!("`{invalid}` is an option of {of}, and goes after the name of the subcommand")
                .into(),
        ],
    };
    error.insert(ContextKind::Suggested, ContextValue::StyledStrs(tips));
}

pub fn command() -> Command {
    command_with_color(clap::ColorChoice::Auto)
}

/// The sections of the main help page in Cargo's order: options before
/// commands, and over them the name of rbm as a picture. Subcommands keep
/// clap's default page.
fn top_level_help(color: clap::ColorChoice) -> String {
    // clap's template language cannot style a title of its own, so the heading
    // is styled here; clap drops the escapes when color is off.
    let heading = if color == clap::ColorChoice::Never {
        String::new()
    } else {
        format!("{}", super::style::HEADER.render())
    };
    let reset = if color == clap::ColorChoice::Never {
        String::new()
    } else {
        format!("{}", super::style::HEADER.render_reset())
    };
    let logo = super::logo::over(ABOUT, color);
    // A blank line over the picture and under its line. clap takes one empty
    // line off the top of a page, as what a section left unused, so two make
    // the one over the picture.
    format!(
        "\n\n{logo}\n\n{{usage-heading}} {{usage}}\n\n{heading}Options:{reset}\n{{options}}\n\n{heading}Commands:{reset}\n{{subcommands}}{{after-help}}"
    )
}

fn command_with_color(color: clap::ColorChoice) -> Command {
    Cli::command()
        .color(color)
        .help_template(top_level_help(color))
        .styles(
            clap::builder::styling::Styles::styled()
                .header(super::style::HEADER)
                .usage(super::style::USAGE)
                .literal(super::style::LITERAL)
                .placeholder(super::style::PLACEHOLDER)
                .error(super::style::ERROR)
                .valid(super::style::VALID)
                .invalid(super::style::INVALID),
        )
}

fn clap_color_choice(args: &[OsString]) -> clap::ColorChoice {
    clap_color_choice_for_streams(
        args,
        std::io::stdout().is_terminal(),
        std::io::stderr().is_terminal(),
    )
}

fn clap_color_choice_for_streams(
    args: &[OsString],
    stdout_is_terminal: bool,
    stderr_is_terminal: bool,
) -> clap::ColorChoice {
    let mut requested = ColorChoice::Auto;
    let mut index = 1;
    while index < args.len() {
        let argument = args[index].to_string_lossy();
        let value = if let Some(value) = argument.strip_prefix("--color=") {
            Some(value.to_string())
        } else if argument == "--color" {
            index += 1;
            args.get(index)
                .map(|value| value.to_string_lossy().into_owned())
        } else {
            None
        };

        if let Some(value) = value.as_deref() {
            requested = match value {
                "always" => ColorChoice::Always,
                "never" => ColorChoice::Never,
                _ => ColorChoice::Auto,
            };
        }
        index += 1;
    }

    match requested {
        ColorChoice::Always => clap::ColorChoice::Always,
        ColorChoice::Never => clap::ColorChoice::Never,
        ColorChoice::Auto => {
            let help_uses_stdout = args
                .iter()
                .skip(1)
                .any(|argument| matches!(argument.to_str(), Some("--help" | "-h" | "help")));
            if (help_uses_stdout && stdout_is_terminal) || (!help_uses_stdout && stderr_is_terminal)
            {
                clap::ColorChoice::Always
            } else {
                clap::ColorChoice::Never
            }
        }
    }
}

#[cfg(test)]
mod tests;
