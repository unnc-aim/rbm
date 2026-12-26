//! `rbm set` with no subcommand: the wizard over what a shell needs for ROS 2.
//!
//! It asks for the three DDS variables, the default of `colcon build` rbm
//! recommends, and the shell completion, and writes them all. Under every
//! question stand three rows that answer all of them at once: the values rbm
//! recommends, the defaults of ROS 2 and colcon written out, and nothing left
//! of rbm's in the files. `--recommended` takes the first without a question,
//! and where nobody can answer, as with `--force` or on a dry run, every
//! question takes its default, which is the value rbm recommends.
//!
//! The files are this user's, or with `--global` those of the machine. What is
//! written where is [`super`]'s for the variables, [`super::build`]'s for
//! colcon, and [`crate::cli::completions`]'s for the completion.

use std::path::Path;

use crate::cli::args::{CompletionShell, Options};
use crate::cli::completions::{self, Account, Environment, current_account};
use crate::cli::error::{CliError, CliResult};
use crate::cli::root;
use crate::cli::ros::colcon::defaults::{Value, key};
use crate::cli::ros::config::Workspace;
use crate::cli::ros::inspect::distro::{Distro, ROS_ROOT};
use crate::cli::ros::terminal::prompt;
use crate::cli::shell::Shell;

use super::{build, values};

const DOMAIN: &str = "ROS_DOMAIN_ID";
const RMW: &str = "RMW_IMPLEMENTATION";
const LOCALHOST: &str = "ROS_LOCALHOST_ONLY";
const SYMLINK: &str = "--symlink-install";
const CYCLONEDDS: &str = "rmw_cyclonedds_cpp";
const FASTRTPS: &str = "rmw_fastrtps_cpp";

/// Every option `rbm set build` knows, to take them all out.
const COLCON: [&str; 7] = [
    "--symlink-install",
    "--merge-install",
    "--continue-on-error",
    "--executor",
    "--parallel-workers",
    "--cmake-args",
    "--cmake-target",
];

/// The rows under every question, each answering all of them at once.
const ALL: [(&str, All); 3] = [
    (
        "all recommended: the values rbm recommends",
        All::Recommended,
    ),
    (
        "all defaults: what ROS 2 and colcon start with",
        All::Defaults,
    ),
    ("all clear: take out everything rbm wrote", All::Clear),
];

/// How often an answer that makes no sense is followed by the question again.
const TRIES: usize = 3;

/// What the wizard writes.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Setup {
    /// The ROS variables and the value of each; `None` takes the variable out
    /// of the files. One left out is left as it is.
    pub(super) ros: Vec<(String, Option<String>)>,
    /// The options of `colcon build` and the value of each; `None` takes the
    /// option out.
    pub(super) colcon: Vec<(String, Option<Value>)>,
    /// The shell completion.
    pub(super) completion: Completion,
}

/// What is done with the shell completion.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Completion {
    /// Left as it is.
    #[default]
    Leave,
    /// Put in place where it is not.
    Install,
    /// Taken out.
    Remove,
}

impl Setup {
    /// The values rbm recommends: the domain of the workspace, CycloneDDS
    /// where it is installed, the traffic of ROS on this machine alone, the
    /// sources of a workspace linked into its install, and the completion in
    /// place.
    pub(super) fn recommended(domain: &str, cyclonedds: bool) -> Self {
        let mut ros = vec![(DOMAIN.to_string(), Some(domain.to_string()))];
        if cyclonedds {
            ros.push((RMW.to_string(), Some(CYCLONEDDS.to_string())));
        }
        ros.push((LOCALHOST.to_string(), Some("1".to_string())));
        Self {
            ros,
            colcon: vec![(key(SYMLINK), Some(Value::Bool(true)))],
            completion: Completion::Install,
        }
    }

    /// What ROS 2 and colcon start with, written out: the network too, domain
    /// 0, the middleware ROS 2 picks by itself, no default of colcon. The
    /// completion is left as it is.
    pub(super) fn defaults() -> Self {
        Self {
            ros: vec![
                (DOMAIN.to_string(), Some("0".to_string())),
                (RMW.to_string(), None),
                (LOCALHOST.to_string(), Some("0".to_string())),
            ],
            colcon: taken_out(),
            completion: Completion::Leave,
        }
    }

    /// Nothing of rbm's left: the variables, the defaults of colcon and the
    /// completion taken out.
    pub(super) fn clear() -> Self {
        Self {
            ros: [DOMAIN, RMW, LOCALHOST]
                .iter()
                .map(|variable| ((*variable).to_string(), None))
                .collect(),
            colcon: taken_out(),
            completion: Completion::Remove,
        }
    }

    /// What a question answered, put where it belongs.
    fn take(&mut self, setting: Setting, value: &str) {
        let set = || Some(value.to_string());
        match setting {
            Setting::Domain => self.ros.push((DOMAIN.to_string(), set())),
            Setting::Rmw => self.ros.push((RMW.to_string(), set())),
            Setting::Localhost => self.ros.push((LOCALHOST.to_string(), set())),
            // Off takes the option out: what is not in the file is no default.
            Setting::Symlink => self
                .colcon
                .push((key(SYMLINK), (value == "on").then(|| Value::Bool(true)))),
            Setting::Completion => {
                self.completion = match value {
                    "remove" => Completion::Remove,
                    "leave" => Completion::Leave,
                    _ => Completion::Install,
                }
            }
        }
    }
}

/// Every option of `colcon build`, taken out.
fn taken_out() -> Vec<(String, Option<Value>)> {
    COLCON.iter().map(|option| (key(option), None)).collect()
}

/// One of the rows under a question that answers all of them at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum All {
    Recommended,
    Defaults,
    Clear,
}

impl All {
    fn setup(self, start: &Start) -> Setup {
        match self {
            All::Recommended => Setup::recommended(&start.domain, start.cyclonedds),
            All::Defaults => Setup::defaults(),
            All::Clear => Setup::clear(),
        }
    }
}

/// What a question of the wizard sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    Domain,
    Rmw,
    Localhost,
    Symlink,
    Completion,
}

/// A question of the wizard.
#[derive(Debug)]
struct Question {
    setting: Setting,
    /// Its subject, for a message.
    name: &'static str,
    label: String,
    default: String,
    /// The other answers, each a value with what tells it apart.
    rows: Vec<(String, String)>,
    /// What is typed, checked and put in its canonical form.
    check: fn(&str) -> CliResult<String>,
}

/// What a question gave: its value, or all of the setup, a row under it
/// having been taken for everything.
enum Given {
    One(String),
    Everything(Setup),
}

/// What the questions start from.
struct Start {
    /// The domain offered: the one the nearest `rbm.toml` gives its services,
    /// else the one of this shell, else `0`.
    domain: String,
    /// Where the domain comes from, for its question to say.
    domain_from: &'static str,
    /// CycloneDDS is installed under `/opt/ros`, or in the distribution the
    /// shell uses.
    cyclonedds: bool,
}

impl Start {
    fn of() -> Self {
        let of_workspace = std::env::current_dir()
            .ok()
            .and_then(|directory| Workspace::above(&directory).ok().flatten())
            .and_then(|workspace| {
                workspace
                    .file
                    .default
                    .environment
                    .get(DOMAIN)
                    .and_then(|variable| values::domain_id(&variable.0).ok())
            });
        let of_shell = std::env::var(DOMAIN)
            .ok()
            .and_then(|value| values::domain_id(&value).ok());
        let (domain, domain_from) = match (of_workspace, of_shell) {
            (Some(domain), _) => (domain, "from the nearest rbm.toml"),
            (None, Some(domain)) => (domain, "as in this shell"),
            (None, None) => ("0".to_string(), "the default of ROS 2"),
        };
        let root = Path::new(ROS_ROOT);
        let cyclonedds = Distro::from_environment(root)
            .is_some_and(|distro| distro.has_cyclonedds())
            || Distro::installed(root).iter().any(Distro::has_cyclonedds);
        Self {
            domain,
            domain_from,
            cyclonedds,
        }
    }
}

/// The questions of the wizard, in the order they are asked. The completion
/// is asked for only where it is not in place already.
fn questions(start: &Start, pending: &[CompletionShell]) -> Vec<Question> {
    let mut questions = vec![Question {
        setting: Setting::Domain,
        name: "ROS_DOMAIN_ID",
        label: format!("ROS_DOMAIN_ID, {} {}", start.domain, start.domain_from),
        default: start.domain.clone(),
        rows: domain_rows(&start.domain),
        check: values::domain_id,
    }];
    // Asked only where there is a CycloneDDS to pick.
    if start.cyclonedds {
        questions.push(Question {
            setting: Setting::Rmw,
            name: "RMW_IMPLEMENTATION",
            label: "RMW_IMPLEMENTATION, the middleware ROS 2 talks with".to_string(),
            default: CYCLONEDDS.to_string(),
            rows: vec![(
                FASTRTPS.to_string(),
                format!("{FASTRTPS}: the one ROS 2 starts with"),
            )],
            check: values::resolve_rmw,
        });
    }
    questions.push(Question {
        setting: Setting::Localhost,
        name: "ROS_LOCALHOST_ONLY",
        label: "ROS_LOCALHOST_ONLY, 1 keeps the traffic of ROS on this machine".to_string(),
        default: "1".to_string(),
        rows: vec![("0".to_string(), "0: the network too".to_string())],
        check: values::localhost_only,
    });
    questions.push(Question {
        setting: Setting::Symlink,
        name: "--symlink-install",
        label: "colcon build --symlink-install: on links the sources into the install".to_string(),
        default: "on".to_string(),
        rows: vec![(
            "off".to_string(),
            "off: colcon copies them, as it always did".to_string(),
        )],
        check: on_off,
    });
    if !pending.is_empty() {
        questions.push(Question {
            setting: Setting::Completion,
            name: "the shell completion",
            label: format!("Shell completion for {}", named(pending)),
            default: "install".to_string(),
            rows: vec![
                ("leave".to_string(), "leave: as it is".to_string()),
                ("remove".to_string(), "remove: taken out".to_string()),
            ],
            check: completion_state,
        });
    }
    questions
}

/// The domain of this shell, as a row to take, when it is another one.
fn domain_rows(default: &str) -> Vec<(String, String)> {
    std::env::var(DOMAIN)
        .ok()
        .filter(|value| value != default && values::domain_id(value).is_ok())
        .map(|value| vec![(value.clone(), format!("{value}: as in this shell"))])
        .unwrap_or_default()
}

/// `on` or `off`.
fn on_off(value: &str) -> CliResult<String> {
    match value.to_ascii_lowercase().as_str() {
        word @ ("on" | "off") => Ok(word.to_string()),
        _ => Err(CliError::failure(format!(
            "'{}' is not on or off",
            value.trim()
        ))),
    }
}

/// `install`, `leave` or `remove`.
fn completion_state(value: &str) -> CliResult<String> {
    match value.to_ascii_lowercase().as_str() {
        word @ ("install" | "leave" | "remove") => Ok(word.to_string()),
        _ => Err(CliError::failure(format!(
            "'{}' is not one of: install, leave, remove",
            value.trim()
        ))),
    }
}

/// The shells by name, as one list.
fn named(shells: &[CompletionShell]) -> String {
    shells
        .iter()
        .map(|shell| shell.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The shells the completion is seen to: those installed, the login shell
/// first; bash where none is.
fn shells_of(account: &Account) -> Vec<CompletionShell> {
    let mut shells = Environment::probe(&account.login_shell).installed;
    if shells.is_empty() {
        shells.push(CompletionShell::Bash);
    }
    shells
}

/// `rbm set`: the wizard, or with `recommended` what it recommends, without a
/// question.
pub(in crate::cli) fn run(recommended: bool, options: &Options, shell: &Shell) -> CliResult<()> {
    // Before the first question: the answer would be asked for again as root.
    if options.global && !options.dry_run {
        root::require(
            shell,
            CliError::with_help(
                "`rbm set --global` writes into /etc, which needs root",
                "rerun it with sudo",
            ),
        )?;
    }
    build::check(options, shell)?;
    super::check(options, shell)?;

    let start = Start::of();
    let setup = if recommended || options.force || options.dry_run {
        Setup::recommended(&start.domain, start.cyclonedds)
    } else {
        ask(&start, shell)?
    };
    apply(&setup, options, shell)
}

/// The questions, one after the other, until one of the rows under them
/// answers all at once.
fn ask(start: &Start, shell: &Shell) -> CliResult<Setup> {
    let account = current_account()?;
    // In place in the files of this user or in those of the machine already:
    // not asked for, as there is nothing to install.
    let mut pending = shells_of(&account);
    pending.retain(|shell| !completions::in_place(*shell));
    let mut setup = Setup::default();
    for question in questions(start, &pending) {
        match answer(shell, &question, start)? {
            Given::Everything(setup) => return Ok(setup),
            Given::One(value) => setup.take(question.setting, &value),
        }
    }
    Ok(setup)
}

/// One question. What is typed and makes no sense is said, and the question
/// comes again.
fn answer(shell: &Shell, question: &Question, start: &Start) -> CliResult<Given> {
    let own = question.rows.len();
    let labels: Vec<&str> = question
        .rows
        .iter()
        .map(|(_, told)| told.as_str())
        .chain(ALL.iter().map(|(label, _)| *label))
        .collect();
    for _ in 0..TRIES {
        match prompt::or_cancel(prompt::text_or(
            shell,
            &question.label,
            Some(&question.default),
            false,
            &labels,
        ))? {
            // The rows of the question stand over those for everything.
            prompt::Typed::Row(row) => {
                return Ok(match question.rows.get(row) {
                    Some((value, _)) => Given::One(value.clone()),
                    None => Given::Everything(ALL[row - own].1.setup(start)),
                });
            }
            prompt::Typed::Text(entered) => match (question.check)(&entered) {
                Ok(value) => return Ok(Given::One(value)),
                Err(error) => shell.warning(error.message()),
            },
        }
    }
    Err(CliError::failure(format!(
        "{} was not answered with a value that makes sense",
        question.name
    )))
}

/// Write it all: the variables, the defaults of colcon, the completion. Where
/// nothing was asked for and nothing changed, that is said.
fn apply(setup: &Setup, options: &Options, shell: &Shell) -> CliResult<()> {
    let mut changed = false;
    if !setup.ros.is_empty() {
        changed |= super::write(&setup.ros, options, shell)?;
    }
    if !setup.colcon.is_empty() {
        changed |= build::write(&setup.colcon, options, shell)?;
    }
    changed |= completion(setup.completion, options, shell)?;
    if changed {
        if !options.dry_run {
            shell.note("open a new terminal for the change to take effect");
        }
    } else if options.dry_run {
        shell.status("Finished", "nothing would change");
    } else {
        shell.status("Unchanged", "everything is as asked for already");
    }
    Ok(())
}

/// The completion, where it is to be installed or taken out; whether anything
/// was done, or would be.
fn completion(wanted: Completion, options: &Options, shell: &Shell) -> CliResult<bool> {
    if wanted == Completion::Leave {
        return Ok(false);
    }
    let all = shells_of(&current_account()?);
    let mut shells = all.clone();
    if wanted == Completion::Install {
        // In place in the files of this user or in those of the machine
        // already: left as it is.
        shells.retain(|shell| !completions::in_place(*shell));
        if shells.is_empty() {
            return Ok(false);
        }
    }
    if options.dry_run {
        let verb = if wanted == Completion::Remove {
            "take out"
        } else {
            "install"
        };
        shell.status(
            "Planned",
            format!("{verb} the completion of {}", named(&shells)),
        );
        return Ok(true);
    }
    match wanted {
        Completion::Install => completions::install_for(options.global, &shells, shell),
        Completion::Remove => completions::uninstall_for(options.global, &shells, shell),
        Completion::Leave => Ok(()),
    }?;
    Ok(true)
}
