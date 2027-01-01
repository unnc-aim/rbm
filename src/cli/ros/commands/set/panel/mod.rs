//! `rbm set` with no subcommand: a panel over what a shell needs for ROS 2.
//!
//! Every setting is a row with what the files have now: the three DDS
//! variables, the eight options of `colcon build` whose default rbm sets, and
//! the completion of each shell of the machine. Enter changes the row under
//! the cursor, and nothing is written until the panel is saved, on its row or
//! with Ctrl+S. Three rows set every setting at once: the values rbm
//! recommends, what ROS 2 and colcon start with written out, and nothing left
//! of rbm's in the files. Esc leaves, and asks first where a row was changed.
//! `--recommended` takes the recommended values without a panel, and so does a
//! process nobody can answer, as with `--force` or without a terminal.
//!
//! The files are this user's, or with `--global` those of the machine. What is
//! written where is [`super`]'s for the variables, [`super::colcon`]'s for
//! colcon, and [`crate::cli::completions`]'s for the completion.
mod setting;

use crate::cli::args::{CompletionShell, Options};
use crate::cli::completions::{self, Account, Environment, current_account};
use crate::cli::error::{CliError, CliResult};
use crate::cli::root;
use crate::cli::ros::colcon::defaults::key;
use crate::cli::ros::config::Workspace;
use crate::cli::ros::inspect::distro::{Distro, ROS_ROOT};
use crate::cli::ros::terminal::{Done, Row, Terminal, prompt};
use crate::cli::ros::yaml::Value;
use crate::cli::shell::Shell;

use super::{colcon, values, wsl};
use colcon::values::Rule;
use setting::{
    Answer, COLCON, Part, Setting, Staged, Target, about, answers, cmake_args, cmake_target,
    domain, domains, event_handlers, rmw, workers,
};
use wsl::Systemd;

pub(super) use setting::All;

const DOMAIN: &str = "ROS_DOMAIN_ID";
const RMW: &str = "RMW_IMPLEMENTATION";
const LOCALHOST: &str = "ROS_LOCALHOST_ONLY";
const CYCLONEDDS: &str = "rmw_cyclonedds_cpp";
const FASTRTPS: &str = "rmw_fastrtps_cpp";

/// The rows that set every setting at once, over the sections.
const ALL: [All; 3] = [All::Recommended, All::Defaults, All::Clear];

/// What the panel writes when it is saved: only the settings a row changed.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Setup {
    /// The ROS variables and the value of each; `None` takes the variable out
    /// of the files.
    pub(super) ros: Vec<(String, Option<String>)>,
    /// The options of `colcon build` and the value of each; `None` takes the
    /// option out.
    pub(super) colcon: Vec<(String, Option<Value>)>,
    /// The shells whose completion is put in place, or taken out.
    pub(super) completion: Vec<(CompletionShell, Completion)>,
    /// What is made of systemd in WSL; `None` where no row changed it.
    pub(super) wsl: Option<Systemd>,
}

/// What is done with the completion of a shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Completion {
    /// Put in place.
    Install,
    /// Taken out.
    Remove,
}

impl Setup {
    /// The values rbm recommends: the domain of the workspace, CycloneDDS
    /// where it is installed, the traffic of ROS on this machine alone, the
    /// sources of a workspace linked into its install, the completion in
    /// place for every shell, and systemd on where this is WSL.
    pub(super) fn recommended(domain: &str, cyclonedds: bool, shells: &[CompletionShell]) -> Self {
        let mut ros = vec![(DOMAIN.to_string(), Some(domain.to_string()))];
        if cyclonedds {
            ros.push((RMW.to_string(), Some(CYCLONEDDS.to_string())));
        }
        ros.push((LOCALHOST.to_string(), Some("1".to_string())));
        Self {
            ros,
            colcon: vec![(key("--symlink-install"), Some(Value::Bool(true)))],
            completion: shells
                .iter()
                .map(|shell| (*shell, Completion::Install))
                .collect(),
            wsl: wsl::is_wsl().then_some(Systemd::On),
        }
    }
}

/// What a file has of a setting: asked for by the name of it, `None` where
/// it has nothing.
type Read<T> = Box<dyn Fn(&str) -> Option<T>>;

/// What the files of the scope have now.
pub(super) struct Current {
    /// A variable, as the startup files have it.
    pub(super) variable: Read<String>,
    /// An option of `colcon build`, as the file of defaults has it.
    pub(super) option: Read<Value>,
    /// Whether the completion of a shell is in place.
    pub(super) completion: Box<dyn Fn(CompletionShell) -> bool>,
    /// What `/etc/wsl.conf` says of systemd, as its row spells it; `None`
    /// where it says nothing.
    pub(super) systemd: Box<dyn Fn() -> Option<String>>,
}

/// The panel over the settings: what each has in the files now, and what is
/// to be written in place of it.
pub(super) struct Panel<'a> {
    shell: &'a Shell,
    parts: Vec<Part>,
}

impl<'a> Panel<'a> {
    /// The panel over the files of the scope: those of this user, or with
    /// `--global` those of the machine.
    fn of(
        shell: &'a Shell,
        options: &Options,
        start: &Start,
        shells: &[CompletionShell],
    ) -> CliResult<Self> {
        let files = super::files(options)?;
        let colcon = colcon::set_now(options)?;
        let conf = wsl::wsl_conf();
        Ok(Self::with(
            shell,
            start,
            shells,
            Current {
                variable: Box::new(move |variable| super::current(variable, &files)),
                option: Box::new(move |option| colcon.get(&key(option)).cloned()),
                completion: Box::new(completions::in_place),
                systemd: Box::new(move || {
                    let text = std::fs::read_to_string(&conf).unwrap_or_default();
                    Some(wsl::state(&text).name().to_string())
                }),
            },
        ))
    }

    /// The panel over what `current` says the files have.
    pub(super) fn with(
        shell: &'a Shell,
        start: &Start,
        shells: &[CompletionShell],
        current: Current,
    ) -> Self {
        let now = |variable: &'static str| (current.variable)(variable);
        let mut parts = vec![Part::Heading("ROS 2")];
        parts.push(Part::Setting(
            Setting::typed(
                Target::Variable(DOMAIN),
                DOMAIN,
                "the network ROS talks in",
                now(DOMAIN),
                domain,
                domains(start),
            )
            .recommending(Some(&start.domain))
            .starting_with("0"),
        ));
        parts.push(Part::Setting(
            Setting::typed(
                Target::Variable(RMW),
                RMW,
                "the middleware ROS 2 talks with",
                now(RMW),
                rmw,
                vec![
                    Answer::set(CYCLONEDDS, "CycloneDDS"),
                    Answer::set(FASTRTPS, "the one ROS 2 starts with"),
                    Answer::unset(),
                ],
            )
            // Asked for by rbm only where CycloneDDS is installed.
            .recommending(start.cyclonedds.then_some(CYCLONEDDS)),
        ));
        parts.push(Part::Setting(
            Setting::picked(
                Target::Variable(LOCALHOST),
                LOCALHOST,
                "1 keeps the traffic of ROS on this machine",
                now(LOCALHOST),
                vec![
                    Answer::set("1", "this machine only"),
                    Answer::set("0", "the network too"),
                    Answer::unset(),
                ],
            )
            .recommending(Some("1"))
            .starting_with("0"),
        ));

        parts.push(Part::Heading("colcon build"));
        for (option, rule) in COLCON {
            let (target, about) = (Target::Colcon(option, rule), about(option));
            let now = rule.shown((current.option)(option).as_ref());
            // A flag and the executor are chosen; what takes more is typed
            // too, with the answers under it.
            let setting = match rule {
                Rule::Flag | Rule::OneOf(_) => {
                    Setting::picked(target, option, about, now, answers(option))
                }
                Rule::Workers => {
                    Setting::typed(target, option, about, now, workers, answers(option))
                }
                Rule::Handlers => {
                    Setting::typed(target, option, about, now, event_handlers, answers(option))
                }
                Rule::Words => {
                    Setting::typed(target, option, about, now, cmake_args, answers(option))
                }
                Rule::Word => {
                    Setting::typed(target, option, about, now, cmake_target, answers(option))
                }
            };
            // rbm recommends the sources of a workspace linked into its install.
            let setting = if option == "--symlink-install" {
                setting.recommending(Some("on"))
            } else {
                setting
            };
            parts.push(Part::Setting(setting));
        }

        parts.push(Part::Heading("Shell completion"));
        for shell in shells {
            parts.push(Part::Setting(
                Setting::picked(
                    Target::Completion(*shell),
                    shell.as_str(),
                    "Tab completes the commands of rbm and its services",
                    (current.completion)(*shell).then(|| "installed".to_string()),
                    vec![Answer::set("installed", "put it in place"), Answer::unset()],
                )
                .recommending(Some("installed")),
            ));
        }

        // On WSL, and only there: without systemd there is nothing to run the services.
        if wsl::is_wsl() {
            parts.push(Part::Heading("WSL"));
            parts.push(Part::Setting(
                Setting::picked(
                    Target::Wsl,
                    "systemd",
                    "on starts systemd with WSL, which runs the services",
                    (current.systemd)(),
                    vec![
                        Answer::set("on", "systemd starts with WSL"),
                        Answer::set("off", "it does not start"),
                        Answer::unset(),
                    ],
                )
                .recommending(Some("on")),
            ));
        }

        parts.push(Part::Heading(""));
        parts.extend(ALL.into_iter().map(Part::All));
        parts.push(Part::Save);
        Self { shell, parts }
    }

    /// The panel as its rows, a row per part.
    pub(super) fn rows(&self) -> Vec<Row> {
        let color = self.shell.human_color();
        self.parts.iter().map(|part| part.row(color)).collect()
    }

    /// What one of the rows for every setting at once does.
    pub(super) fn every(&mut self, all: All) {
        for setting in self.settings() {
            setting.every(all);
        }
    }

    /// The row named, staged as a change on it would stage it.
    #[cfg(test)]
    pub(super) fn staged(mut self, name: &str, value: Option<&str>) -> Self {
        for setting in self.settings() {
            if setting.name == name {
                setting.stage(value.map(str::to_string));
            }
        }
        self
    }

    fn settings(&mut self) -> impl Iterator<Item = &mut Setting> {
        self.parts.iter_mut().filter_map(|part| match part {
            Part::Setting(setting) => Some(setting),
            _ => None,
        })
    }

    /// What Enter does on the row: change it, or every setting, or save.
    fn enter(&mut self, index: usize, terminal: &mut Terminal) -> CliResult<(Done, Vec<Row>)> {
        let done = match &mut self.parts[index] {
            // The cursor never stops on a heading.
            Part::Heading(_) => Done::Again,
            Part::Setting(setting) => {
                setting.change(self.shell, terminal)?;
                Done::Again
            }
            Part::All(all) => {
                let all = *all;
                self.every(all);
                Done::Again
            }
            Part::Save => Done::Saved,
        };
        Ok((done, self.rows()))
    }

    /// What the panel writes: the settings a row changed.
    pub(super) fn setup(&self) -> CliResult<Setup> {
        let mut setup = Setup::default();
        for part in &self.parts {
            let Part::Setting(setting) = part else {
                continue;
            };
            let Staged::Write(value) = &setting.staged else {
                continue;
            };
            match &setting.target {
                Target::Variable(variable) => {
                    setup.ros.push(((*variable).to_string(), value.clone()))
                }
                Target::Colcon(option, rule) => {
                    let written = match value {
                        None => None,
                        Some(text) => rule.taken(text)?,
                    };
                    setup.colcon.push((key(option), written));
                }
                Target::Completion(shell) => setup.completion.push((
                    *shell,
                    if value.is_some() {
                        Completion::Install
                    } else {
                        Completion::Remove
                    },
                )),
                Target::Wsl => {
                    setup.wsl = Systemd::named(value.as_deref());
                }
            }
        }
        Ok(setup)
    }
}

/// What the questions of the domain start from.
pub(super) struct Start {
    /// The domain offered: the one the nearest `rbm.toml` gives its services,
    /// else the one of this shell, else `0`.
    pub(super) domain: String,
    /// Where the domain comes from, for its answers to say.
    pub(super) domain_from: &'static str,
    /// CycloneDDS is installed under `/opt/ros`, or in the distribution the
    /// shell uses.
    pub(super) cyclonedds: bool,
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
        let root = std::path::Path::new(ROS_ROOT);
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

/// The shells the completion is seen to: those installed, the login shell
/// first; bash where none is.
fn shells_of(account: &Account) -> Vec<CompletionShell> {
    let mut shells = Environment::probe(&account.login_shell).installed;
    if shells.is_empty() {
        shells.push(CompletionShell::Bash);
    }
    shells
}

/// The shells by name, as one list.
fn named(shells: &[CompletionShell]) -> String {
    shells
        .iter()
        .map(|shell| shell.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// `rbm set`: the panel, or with `recommended` what it recommends, without a
/// question.
pub(in crate::cli) fn run(recommended: bool, options: &Options, shell: &Shell) -> CliResult<()> {
    // Before the panel: the answer would be asked for again as root.
    if options.global && !options.dry_run {
        root::require(
            shell,
            CliError::with_help(
                "`rbm set --global` writes into /etc, which needs root",
                "rerun it with sudo",
            ),
        )?;
    }
    colcon::check(options, shell)?;
    super::check(options, shell)?;
    // The row is there on WSL only, and the file of WSL is root's.
    if wsl::is_wsl() {
        wsl::check(options, shell)?;
    }

    let start = Start::of();
    let shells = shells_of(&current_account()?);
    let setup = if recommended || options.force {
        Setup::recommended(&start.domain, start.cyclonedds, &shells)
    } else {
        match Terminal::open() {
            None => {
                // No terminal to ask on.
                shell.note("no terminal to ask on, taking the recommended");
                Setup::recommended(&start.domain, start.cyclonedds, &shells)
            }
            Some(mut terminal) => {
                let mut panel = Panel::of(shell, options, &start, &shells)?;
                let saved =
                    terminal.panel(shell, "rbm set", panel.rows(), &mut |index, terminal| {
                        panel.enter(index, terminal)
                    })?;
                // Esc: left without saving, as a question cancelled.
                if !prompt::or_cancel(saved)? {
                    return Err(CliError::cancelled());
                }
                panel.setup()?
            }
        }
    };
    apply(&setup, options, shell)
}

/// Write it all: the variables, the defaults of colcon, the completion, and
/// systemd in WSL. Where nothing was asked for and nothing changed, that is
/// said.
fn apply(setup: &Setup, options: &Options, shell: &Shell) -> CliResult<()> {
    let mut changed = false;
    if !setup.ros.is_empty() {
        changed |= super::write(&setup.ros, options, shell)?;
    }
    if !setup.colcon.is_empty() {
        changed |= colcon::write(&setup.colcon, options, shell)?;
    }
    changed |= completion(&setup.completion, options, shell)?;
    // Systemd turned on: WSL has to be started again for it, which opens a new shell too.
    let mut restart = false;
    if let Some(wanted) = setup.wsl
        && wsl::write(wanted, options, shell)?
    {
        restart = wanted == Systemd::On;
        changed = true;
        if !options.dry_run {
            shell.status("Updated", wsl::wsl_conf().display());
        }
    }
    if changed {
        if !options.dry_run {
            shell.note(if restart {
                wsl::RESTART
            } else {
                "open a new terminal for the change to take effect"
            });
        }
    } else if options.dry_run {
        shell.status("Finished", "nothing would change");
    } else {
        shell.status("Unchanged", "everything is as asked for already");
    }
    Ok(())
}

/// The completion of each shell, where it is to be put in place or taken out;
/// whether anything was done, or would be.
fn completion(
    states: &[(CompletionShell, Completion)],
    options: &Options,
    shell: &Shell,
) -> CliResult<bool> {
    let of = |wanted: Completion| -> Vec<CompletionShell> {
        states
            .iter()
            .filter(|(_, state)| *state == wanted)
            .map(|(shell, _)| *shell)
            .collect()
    };
    let mut changed = false;
    // In place already: left as it is, as there is nothing to install.
    let mut install = of(Completion::Install);
    install.retain(|shell| !completions::in_place(*shell));
    let remove = of(Completion::Remove);
    for (wanted, shells) in [(Completion::Install, install), (Completion::Remove, remove)] {
        if shells.is_empty() {
            continue;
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
            changed = true;
            continue;
        }
        match wanted {
            Completion::Install => completions::install_for(options.global, &shells, shell),
            Completion::Remove => completions::uninstall_for(options.global, &shells, shell),
        }?;
        changed = true;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests;
