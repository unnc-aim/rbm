//! One row of the panel: what the files have for a setting, what is to be
//! written in its place, and the question that changes it.

use crate::cli::args::CompletionShell;
use crate::cli::color::ColorText;
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::terminal::prompt::Typed;
use crate::cli::ros::terminal::{Row, Terminal};
use crate::cli::shell::Shell;

use super::super::{colcon::values::Rule, values};
use super::{DOMAIN, Start};

/// What a row says where the files have nothing of its setting.
const UNSET: &str = "unset";

/// The options of `colcon build` with a row, each with what it takes.
pub(super) use super::super::colcon::values::FLAGS as COLCON;

/// A row of the panel.
pub(super) enum Part {
    /// A heading over the rows after it.
    Heading(&'static str),
    /// A setting.
    Setting(Setting),
    /// Every setting at once.
    All(All),
    /// Writes what the settings say.
    Save,
}

/// One of the rows that set every setting at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::cli::ros::commands::set) enum All {
    Recommended,
    Defaults,
    Clear,
}

impl All {
    pub(super) fn name(self) -> &'static str {
        match self {
            All::Recommended => "all recommended",
            All::Defaults => "all defaults",
            All::Clear => "all clear",
        }
    }

    pub(super) fn about(self) -> &'static str {
        match self {
            All::Recommended => "the values rbm recommends, on every row",
            All::Defaults => "what ROS 2 and colcon start with, on every row",
            All::Clear => "nothing of rbm's left in the files",
        }
    }
}

impl Part {
    pub(super) fn row(&self, color: &ColorText) -> Row {
        let (name, value, about, heading) = match self {
            Part::Heading(title) => ((*title).to_string(), String::new(), String::new(), true),
            Part::Setting(setting) => return setting.row(color),
            Part::All(all) => (
                all.name().to_string(),
                String::new(),
                all.about().to_string(),
                false,
            ),
            Part::Save => (
                "save".to_string(),
                String::new(),
                "write the rows that changed".to_string(),
                false,
            ),
        };
        Row {
            name,
            value,
            about,
            heading,
            changed: false,
        }
    }
}

/// One setting of the panel.
pub(super) struct Setting {
    /// Where it is written when the panel is saved.
    pub(super) target: Target,
    pub(super) name: &'static str,
    /// Said under the panel, and in the question that changes it.
    about: String,
    /// What the files have now: `None` where they have nothing of it.
    now: Option<String>,
    /// What is to be written in place of that.
    pub(super) staged: Staged,
    /// How Enter changes it.
    edit: Edit,
    /// The value rbm recommends, where it recommends one.
    recommended: Staged,
    /// What ROS 2 or colcon starts with, where that is something.
    initial: Option<String>,
}

/// Where a setting is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    /// A variable of the shell.
    Variable(&'static str),
    /// An option of `colcon build`, by what it takes.
    Colcon(&'static str, Rule),
    /// The completion of a shell.
    Completion(CompletionShell),
    /// systemd in WSL, by `/etc/wsl.conf`; the row is there on WSL only.
    Wsl,
}

/// What a row says is to be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Staged {
    /// Nothing: the files are left as they are.
    AsIs,
    /// This value, or nothing, which takes the setting out of the files.
    Write(Option<String>),
}

impl Staged {
    /// The value it writes, where it writes one.
    fn value(&self) -> Option<String> {
        match self {
            Staged::AsIs => None,
            Staged::Write(value) => value.clone(),
        }
    }

    /// As it stands next to what the files have: a value they have already is
    /// nothing to write.
    fn settled(self, now: &Option<String>) -> Self {
        match self {
            Staged::Write(value) if value == *now => Staged::AsIs,
            staged => staged,
        }
    }
}

/// How Enter changes a setting.
pub(super) enum Edit {
    /// One of the answers, chosen as a list.
    Pick(Vec<Answer>),
    /// Text, checked by what it writes, with the answers under it.
    Type {
        check: fn(&str) -> CliResult<Option<String>>,
        answers: Vec<Answer>,
    },
}

/// One answer to a setting: the value it writes, and the words that say it.
pub(super) struct Answer {
    told: String,
    value: Option<String>,
}

impl Answer {
    /// A value, told by what it does.
    pub(super) fn set(value: &str, told: &str) -> Self {
        Self {
            told: format!("{value}: {told}"),
            value: Some(value.to_string()),
        }
    }

    /// Nothing in the files.
    pub(super) fn unset() -> Self {
        Self {
            told: format!("{UNSET}: nothing in the files"),
            value: None,
        }
    }
}

impl Setting {
    fn new(
        target: Target,
        name: &'static str,
        about: &str,
        now: Option<String>,
        edit: Edit,
    ) -> Self {
        Self {
            target,
            name,
            about: about.to_string(),
            now,
            staged: Staged::AsIs,
            edit,
            recommended: Staged::AsIs,
            initial: None,
        }
    }

    /// A setting chosen from `answers`, as a list.
    pub(super) fn picked(
        target: Target,
        name: &'static str,
        about: &str,
        now: Option<String>,
        answers: Vec<Answer>,
    ) -> Self {
        Self::new(target, name, about, now, Edit::Pick(answers))
    }

    /// A setting typed on a line, checked by `check`, with `answers` under it.
    pub(super) fn typed(
        target: Target,
        name: &'static str,
        about: &str,
        now: Option<String>,
        check: fn(&str) -> CliResult<Option<String>>,
        answers: Vec<Answer>,
    ) -> Self {
        Self::new(target, name, about, now, Edit::Type { check, answers })
    }

    /// With the value rbm recommends for it, or with none: what it recommends
    /// nothing for is left as it is by the rows that set every setting.
    pub(super) fn recommending(mut self, value: Option<&str>) -> Self {
        self.recommended = match value {
            Some(value) => Staged::Write(Some(value.to_string())),
            None => Staged::AsIs,
        };
        self
    }

    /// With what ROS 2 or colcon starts with.
    pub(super) fn starting_with(mut self, value: &str) -> Self {
        self.initial = Some(value.to_string());
        self
    }

    /// The setting as its row: what the files have, or what is to be written
    /// in place of it, with what they have after it.
    pub(super) fn row(&self, color: &ColorText) -> Row {
        let unset = color.dim(UNSET);
        let value = match &self.staged {
            Staged::AsIs => self.now.clone().unwrap_or(unset),
            Staged::Write(value) => format!(
                "{} {}",
                value.clone().unwrap_or(unset),
                color.dim(&format!("(was {})", self.now.as_deref().unwrap_or(UNSET)))
            ),
        };
        Row {
            name: self.name.to_string(),
            value,
            about: self.about.clone(),
            heading: false,
            changed: matches!(self.staged, Staged::Write(_)),
        }
    }

    /// What the setting has on the panel: what is to be written, else what
    /// the files have.
    fn standing(&self) -> Option<String> {
        match &self.staged {
            Staged::AsIs => self.now.clone(),
            Staged::Write(_) => self.staged.value(),
        }
    }

    /// To be written as `value` says, or taken out; what the files have
    /// already is no change.
    pub(super) fn stage(&mut self, value: Option<String>) {
        self.staged = Staged::Write(value).settled(&self.now);
    }

    /// What one of the rows for every setting at once sets it to.
    pub(super) fn every(&mut self, all: All) {
        self.staged = match (all, &self.recommended) {
            // What rbm recommends nothing for is left as it is.
            (All::Recommended, Staged::AsIs) => Staged::AsIs,
            (All::Recommended, Staged::Write(value)) => Staged::Write(value.clone()),
            // The completion is left as it is, and so is systemd in WSL: neither is ROS 2's or colcon's.
            (All::Defaults, _) if matches!(self.target, Target::Completion(_) | Target::Wsl) => {
                Staged::AsIs
            }
            (All::Defaults, _) => Staged::Write(self.initial.clone()),
            (All::Clear, _) => Staged::Write(None),
        }
        .settled(&self.now);
    }

    /// Ask for the setting on the terminal: a list of its answers, or a line
    /// to type with them under it. What makes no sense is said there and
    /// asked again; a question cancelled changes nothing.
    pub(super) fn change(&mut self, shell: &Shell, terminal: &mut Terminal) -> CliResult<()> {
        let label = format!("{}, {}", self.name, self.about);
        let (answers, typed) = match &self.edit {
            Edit::Pick(answers) => (answers, None),
            Edit::Type { check, answers } => (answers, Some(*check)),
        };
        let told: Vec<&str> = answers.iter().map(|answer| answer.told.as_str()).collect();
        let standing = self.standing();
        // The answer that stands is the one the cursor starts on.
        let on = answers
            .iter()
            .position(|answer| answer.value == standing)
            .unwrap_or(0);
        let Some(check) = typed else {
            // A terminal that cannot be asked on is one nobody can answer.
            let picked = terminal
                .pick(shell, &label, &told, on)
                .map_err(|_| CliError::cancelled())?;
            if let Some(index) = picked {
                self.stage(answers[index].value.clone());
            }
            return Ok(());
        };
        let mut complaint: Option<String> = None;
        loop {
            // Enter on nothing takes what stands, where that is something
            // the line would take; else what rbm recommends.
            let default = standing
                .as_deref()
                .filter(|text| check(text).is_ok())
                .map(str::to_string)
                .or_else(|| self.recommended.value());
            let answer = terminal
                .enter(
                    shell,
                    &label,
                    default.as_deref(),
                    false,
                    &told,
                    complaint.as_deref(),
                )
                .map_err(|_| CliError::cancelled())?;
            let value = match answer {
                None => return Ok(()),
                Some(Typed::Row(row)) => answers[row].value.clone(),
                // Nothing typed, with nothing to take for it.
                Some(Typed::Text(text)) if text.is_empty() => return Ok(()),
                Some(Typed::Text(text)) if text.eq_ignore_ascii_case(UNSET) => None,
                Some(Typed::Text(text)) => match check(&text) {
                    Ok(value) => value,
                    Err(error) => {
                        complaint = Some(error.message());
                        continue;
                    }
                },
            };
            self.stage(value);
            return Ok(());
        }
    }
}

/// What an option of `colcon build` does, as its row says.
pub(super) fn about(option: &str) -> &'static str {
    match option {
        "--symlink-install" => "on links the sources into the install",
        "--merge-install" => "on puts every package into one install",
        "--continue-on-error" => "on builds the other packages after one fails",
        "--executor" => "how many packages colcon builds at once",
        "--parallel-workers" => "how many packages are built at once, 0 for no limit",
        "--event-handlers" => "what colcon prints during a build, each handler with + or -",
        "--cmake-args" => "what colcon passes to cmake, as on the command line",
        "--cmake-target" => "what cmake is asked to build, in place of all",
        _ => "",
    }
}

/// The answers to an option of `colcon build`: what it takes, then nothing.
pub(super) fn answers(option: &str) -> Vec<Answer> {
    match option {
        "--symlink-install" | "--merge-install" | "--continue-on-error" => {
            vec![
                Answer::set("on", "a default of every build"),
                Answer::unset(),
            ]
        }
        "--executor" => vec![
            Answer::set("parallel", "every package that can be built at once"),
            Answer::set("sequential", "one package at a time"),
            Answer::unset(),
        ],
        "--parallel-workers" => {
            let cores = std::thread::available_parallelism().map_or(0, |cores| cores.get());
            vec![
                Answer::set(&cores.to_string(), "one worker per core of this machine"),
                Answer::set("0", "no limit"),
                Answer::unset(),
            ]
        }
        "--event-handlers" => vec![
            Answer::set("console_direct+", "the output of a package as it comes"),
            Answer::set(
                "console_cohesion- console_direct+",
                "the output as it comes, not kept together until the package ends",
            ),
            Answer::unset(),
        ],
        _ => vec![Answer::unset()],
    }
}

/// The domains to take in place of a typed one: the one offered, by where it
/// comes from when it is not that of ROS 2, then the one of this shell where
/// it is another, then nothing.
pub(super) fn domains(start: &Start) -> Vec<Answer> {
    let mut answers = Vec::new();
    if start.domain != "0" || start.domain_from != "the default of ROS 2" {
        answers.push(Answer::set(&start.domain, start.domain_from));
    }
    if let Some(value) = std::env::var(DOMAIN)
        .ok()
        .filter(|value| *value != start.domain && values::domain_id(value).is_ok())
    {
        answers.push(Answer::set(&value, "as in this shell"));
    }
    answers.push(Answer::unset());
    answers
}

pub(super) fn domain(text: &str) -> CliResult<Option<String>> {
    values::domain_id(text).map(Some)
}

pub(super) fn rmw(text: &str) -> CliResult<Option<String>> {
    values::resolve_rmw(text).map(Some)
}

pub(super) fn workers(text: &str) -> CliResult<Option<String>> {
    of_colcon(Rule::Workers, text)
}

pub(super) fn event_handlers(text: &str) -> CliResult<Option<String>> {
    of_colcon(Rule::Handlers, text)
}

pub(super) fn cmake_args(text: &str) -> CliResult<Option<String>> {
    of_colcon(Rule::Words, text)
}

pub(super) fn cmake_target(text: &str) -> CliResult<Option<String>> {
    of_colcon(Rule::Word, text)
}

/// What is typed for an option of `colcon build`, checked as `rbm set colcon`
/// checks it, and as the file will have it.
fn of_colcon(rule: Rule, text: &str) -> CliResult<Option<String>> {
    let value = rule.taken(text)?;
    Ok(rule.shown(value.as_ref()))
}
