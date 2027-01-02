//! The `add` wizard: finding what a workspace can run, and writing it into
//! its `rbm.toml`.
//!
//! The packages of the workspace are those that its source scripts bring in,
//! read off the filesystem the way ROS reads them; only what `--show-args`
//! says is asked of ROS itself. With `--external`, what the scripts bring in
//! from outside the workspace follows after them, the packages that came with
//! ROS above all. A source script that is not there, as in a workspace that was
//! never built, is looked past. Offered are the packages with something to
//! run, a launch file or an executable. For each package the person at the
//! terminal is asked straight into how to run it, with what arguments, and
//! under what name; under every question that has a default stands the choice
//! of every default instead, for that package alone or for it and all that
//! follow. The last question names the file the services go to by its path,
//! and where other configs are that this user may write, the files above it,
//! the one in the home directory and the one of the whole machine, it chooses
//! between them. The result is appended to the file, around whatever comments
//! and services are already there.
//!
//! A tool with an interface of its own, such as an editor, has the wizard's
//! answers said for it. `--list` prints what would be offered as JSON, and
//! says whether the workspace is built. What the command line gives takes the
//! place of the question it answers, and with `--yes` nothing is asked at all:
//! what is left out takes its default, and what has none, as a launch argument
//! without one, is refused.
//!
//! A workspace with sources and none of them installed is not built. On a
//! terminal the wizard offers to run `rbm build` for it, and goes on with what
//! that installs; where nobody could answer, or under `--yes`, the way forward
//! is said instead. `--list` only reports, and `--external` goes on as it is.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::cli::args::{Choices, Options};
use crate::cli::completions::engine::matching::closest;
use crate::cli::completions::{Account, current_account};
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::colcon::sources::{self, package_name};
use crate::cli::ros::config::edit::{self, Entry};
use crate::cli::ros::config::{FILE_NAME, Flavour, SYSTEM_FILE, Workspace, is_unit_name};
use crate::cli::ros::inspect::distro::Generation;
use crate::cli::ros::inspect::introspect::{self, Argument, Package};
use crate::cli::ros::terminal::Terminal;
use crate::cli::ros::terminal::prompt::{self, Prompts};
use crate::cli::shell::Shell;

/// What the command line asked of `rbm add`.
pub(in crate::cli) struct Order<'a> {
    pub target: Option<&'a str>,
    pub all_packages: bool,
    pub external: bool,
    pub apply: bool,
    pub list: bool,
    pub choices: &'a Choices,
}

/// What the workspace can run, and through which source scripts.
pub(in crate::cli) struct Found {
    /// Every package found, those of the workspace first.
    pub packages: Vec<Package>,
    /// The source scripts that are there.
    pub present: Vec<PathBuf>,
    /// Those that are not, by path.
    pub missing: Vec<String>,
}

/// The packages of the workspace, and with `external` what its source scripts
/// bring in from elsewhere, after them. A script that is not there, as in a
/// workspace that was never built, is looked past; only when there is none
/// at all is nothing to be found.
pub(in crate::cli) fn found(workspace: &Workspace, external: bool) -> CliResult<Found> {
    let scripts = workspace.source_scripts();
    let present: Vec<PathBuf> = scripts
        .iter()
        .filter(|script| script.is_file())
        .cloned()
        .collect();
    let missing = introspect::missing(&scripts);
    if !scripts.is_empty() && missing.len() == scripts.len() {
        return Err(CliError::failure(introspect::not_found(&missing)));
    }
    let (own, elsewhere): (Vec<Package>, Vec<Package>) = introspect::packages(&present)
        .map_err(|error| CliError::failure(error.message))?
        .into_iter()
        .partition(|package| package.is_under(&workspace.directory));
    let mut packages = own;
    if external {
        packages.extend(elsewhere);
    }
    Ok(Found {
        packages,
        present,
        missing,
    })
}

impl Found {
    /// The packages that have something to run, a launch file or an
    /// executable: the ones offered, as the wizard could do nothing with the
    /// others.
    pub fn runnable(&self) -> Vec<Package> {
        self.packages
            .iter()
            .filter(|package| runs(&self.present, package))
            .cloned()
            .collect()
    }
}

/// Whether the workspace is built, as far as `rbm add` cares: its packages
/// are in what the source scripts bring in, or it has no sources to build.
pub(in crate::cli) fn built(workspace: &Workspace, found: &Found) -> bool {
    // The packages in the sources are what a build would install; a workspace
    // without any is built as far as a build could make it.
    sources::packages(&workspace.directory).is_empty()
        || found
            .packages
            .iter()
            .any(|package| package.is_under(&workspace.directory))
}

/// What is said when the workspace is not built, with the way forward.
fn unbuilt() -> CliError {
    CliError::with_help(
        "the workspace is not built",
        "run `rbm build`, then `rbm add`",
    )
}

/// Whether a question would reach a person: there is a terminal to ask on.
fn somebody_there() -> bool {
    Terminal::open().is_some()
}

/// A workspace that is not built yet: on a terminal, and with nobody having
/// said no, `rbm build` runs over `tree` as `rbm build` would; otherwise the
/// way forward is said. With `--dry-run` nothing runs and the build is only
/// listed.
fn build_first(
    shell: &Shell,
    options: &Options,
    tree: &[Workspace],
    choices: &Choices,
) -> CliResult<()> {
    if choices.yes || !somebody_there() {
        return Err(unbuilt());
    }
    let prompts = Prompts::new(shell, false, options.dry_run);
    if !prompts.yes_no(
        "This workspace is not built yet. Build it now with `rbm build`?",
        true,
    )? {
        return Err(unbuilt());
    }
    super::build::whole_tree(shell, options, tree)
}

fn runs(scripts: &[PathBuf], package: &Package) -> bool {
    !package.launch_files().is_empty()
        || introspect::executables(scripts, package).is_ok_and(|names| !names.is_empty())
}

/// How a package is run.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Way {
    /// The file as `ros2 launch` names it.
    Launch(String),
    Run(String),
}

impl Way {
    /// `launch` or `run`: what the choice of it says.
    fn how(&self) -> &'static str {
        match self {
            Way::Launch(_) => "launch",
            Way::Run(_) => "run",
        }
    }

    /// The launch file as `ros2 launch` names it, or the executable.
    fn target(&self) -> &str {
        match self {
            Way::Launch(file) => file,
            Way::Run(executable) => executable,
        }
    }

    /// How the choice of it reads.
    fn label(&self) -> String {
        format!("{}: {}", self.how(), self.target())
    }
}

/// A service worked out, ready to be written.
struct Planned {
    entry: Entry,
    /// The file has a service of that name already.
    exists: bool,
}

/// A service as one way of a package runs it.
struct Draft {
    command: String,
    /// What the service is named and described by when nothing else is said.
    name: String,
    description: String,
}

pub fn run(order: Order<'_>, options: &Options, shell: &Shell) -> CliResult<()> {
    let Order {
        target,
        all_packages,
        external,
        apply,
        list,
        choices,
    } = order;
    // The wizard ends in `rbm apply`, which is root's business: settled before
    // the first question, since it would have to start over as root.
    if apply {
        super::require_root(
            options,
            shell,
            "add --apply",
            Flavour::machine(),
            Vec::new(),
        )?;
    }
    // Nothing is asked under `--yes`, so nobody would say which package.
    if choices.yes && target.is_none() && !all_packages {
        return Err(CliError::failure(
            "`--yes` needs a package: `rbm add PACKAGE --yes`, or `--all-packages`",
        ));
    }
    // A name is asked for again until it is one; given on the command line,
    // it is refused instead.
    if let Some(name) = &choices.name
        && !is_unit_name(name)
    {
        return Err(CliError::failure(format!(
            "`{name}` is not a name for a unit: letters, digits, ., _, @ and -, not starting with a symbol"
        )));
    }
    let family = super::locate(options, shell)?;
    let workspace = family.own;
    let path = workspace.path.clone();
    // A file that only root may write asks before the first question, as the
    // services go into it; `--list` only reads.
    if !list {
        super::require_writable(options, shell, &path)?;
    }
    let original = std::fs::read_to_string(&path).map_err(|error| {
        anyhow::Error::new(error).context(format!("could not read {}", path.display()))
    })?;

    shell.status(
        "Discovering",
        format!("the packages of {}", workspace.directory.display()),
    );
    let mut found = found(&workspace, external)?;
    for script in &found.missing {
        shell.warning(format!(
            "source script not found: {script}; looking into the rest without it"
        ));
    }
    if list {
        return listing(shell, &workspace, &found, target, external);
    }
    // A workspace with sources and nothing of them installed is not built:
    // on a terminal `rbm build` is offered for it, and the wizard goes on
    // with what that installs. A dry run lists the build and stops there.
    if !external && !built(&workspace, &found) {
        build_first(shell, options, &family.tree, choices)?;
        if options.dry_run {
            return Ok(());
        }
        shell.status(
            "Discovering",
            format!("the packages of {}", workspace.directory.display()),
        );
        found = self::found(&workspace, external)?;
        for script in &found.missing {
            shell.warning(format!(
                "source script not found: {script}; looking into the rest without it"
            ));
        }
    }
    let scripts = &found.present;

    let targets = targets(shell, &workspace, &found, target, all_packages, external)?;
    let mut planned: Vec<Planned> = Vec::new();
    // What to do about a name that is taken: the first answer holds.
    let mut taken: Option<bool> = None;
    // Whether every package from here on takes its defaults.
    let mut rest = choices.yes;
    for (position, package) in targets.iter().enumerate() {
        // A package starts with the defaults when every package from here on
        // takes them; at any of its questions the person can turn them on.
        let mut defaults = Defaults::of_package(rest, position + 1 == targets.len());
        // One service for every way of it that was chosen.
        let ways = how_to_run(shell, scripts, package, &mut defaults, choices)?;
        // A package with several launch files tells their services apart by
        // them.
        let several = package.launch_files().len() > 1;
        for way in ways {
            let Some(draft) = service(
                shell,
                scripts,
                package,
                &way,
                several,
                &mut defaults,
                choices,
            )?
            else {
                continue;
            };
            let Draft {
                command,
                name: default_name,
                description: default_description,
            } = draft;
            let mut name = match &choices.name {
                Some(name) => name.clone(),
                None if defaults.on => default_name.clone(),
                None => unit_name(shell, &default_name, &defaults.rows(), &mut defaults)?,
            };
            // Two services of one name would be a file nobody could read: a
            // name that another service of this run has is asked for again,
            // and under `--yes` refused.
            while planned
                .iter()
                .any(|service| same_unit(&service.entry.name, &name))
            {
                if choices.yes {
                    return Err(CliError::with_help(
                        format!("`{name}` is a service of this run already"),
                        "add one of the packages by name, with `--name`".to_string(),
                    ));
                }
                shell.warning(format!("{name} is a service of this run already"));
                // The default name is the one that is taken: the defaults
                // have nothing to give here.
                name = unit_name(shell, &default_name, &[], &mut defaults)?;
            }
            let description = match &choices.description {
                Some(description) => description.clone(),
                None if defaults.on => default_description.clone(),
                None => answer(
                    shell,
                    "description",
                    Some(&default_description),
                    false,
                    &defaults.rows(),
                    &mut defaults,
                )?
                .unwrap_or_else(|| default_description.clone()),
            };
            let exists = workspace
                .services()
                .iter()
                .any(|service| same_unit(&service.name, &name));
            let replace = if !exists {
                false
            } else if choices.yes {
                // Nothing is asked: a package named is refused, as nobody said
                // to overwrite what is there; of every package, one that is in
                // the file already is passed over.
                if choices.replace {
                    true
                } else if all_packages {
                    shell.note(format!("skipping {name}, which is in the file already"));
                    continue;
                } else {
                    return Err(CliError::with_help(
                        format!("`{name}` is in the file already"),
                        "pass `--replace` to overwrite it, or `--name` another".to_string(),
                    ));
                }
            } else {
                overwrite(shell, &name, &mut taken)?
            };
            if exists && !replace {
                shell.note(format!("skipping {name}, which is in the file already"));
                continue;
            }
            planned.push(Planned {
                entry: Entry {
                    name,
                    command,
                    description: (!description.is_empty()).then_some(description),
                    source_scripts: own_scripts(&workspace, &found, package),
                },
                exists,
            });
        }
        rest = defaults.from_here_on;
    }

    if planned.is_empty() {
        shell.note("nothing to add");
        return Ok(());
    }
    shell.human("Services to write:");
    for service in &planned {
        let replaces = if service.exists {
            ", replacing what the file has"
        } else {
            ""
        };
        shell.human(format!("  {}{replaces}", service.entry.name));
        shell.human(format!("      {}", service.entry.command));
        if let Some(scripts) = &service.entry.source_scripts {
            let quoted: Vec<String> = scripts
                .iter()
                .map(|script| format!("\"{script}\""))
                .collect();
            shell.human(format!("      source_scripts = [{}]", quoted.join(", ")));
        }
    }
    // Where the services go: the file they were planned for, and under it
    // the other configs there are, chosen here.
    let others = other_configs(options, &family.others, &workspace)?;
    let target = if choices.yes {
        Some(path.clone())
    } else if others.is_empty() {
        Prompts::new(shell, false, false)
            .yes_no(&format!("Write them to {}?", path.display()), true)?
            .then(|| path.clone())
    } else {
        let labels: Vec<String> = std::iter::once(path.display().to_string())
            .chain(
                others
                    .iter()
                    .map(|other| format!("{}{}", other.path.display(), other.remark)),
            )
            .chain(std::iter::once("write nothing".to_string()))
            .collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        // The last row writes nothing.
        let at = prompt::or_cancel(prompt::select(
            shell,
            "Write them to which config?",
            &labels,
            0,
        ))?;
        if at == 0 {
            Some(path.clone())
        } else {
            others.get(at - 1).map(|other| other.path.clone())
        }
    };
    let Some(target) = target else {
        shell.note("nothing was written");
        return Ok(());
    };
    // Into another file, a service is one of that file's.
    let entries: Vec<(Entry, bool)> = if target == path {
        planned
            .iter()
            .map(|service| (service.entry.clone(), service.exists))
            .collect()
    } else {
        elsewhere(shell, &target, &planned, &found.present, &mut taken)?
    };
    if entries.is_empty() {
        shell.note("nothing was written");
        return Ok(());
    }
    // Another file is read as it is chosen: the services were settled against
    // what it says now.
    let original = if target == path {
        original
    } else {
        std::fs::read_to_string(&target).map_err(|error| {
            anyhow::Error::new(error).context(format!("could not read {}", target.display()))
        })?
    };
    if std::fs::read_to_string(&target).is_ok_and(|now| now != original) {
        return Err(CliError::failure(format!(
            "{} changed while the wizard was open; run `rbm add` again",
            target.display()
        )));
    }
    edit::write_services(&target, &entries)
        .map_err(|error| CliError::failure(error.to_string()))?;
    shell.status(
        "Finished",
        format!("wrote {} service(s) to {}", entries.len(), target.display()),
    );
    if apply {
        let scoped = pointing_at(options, &target)?;
        return super::units::apply(&scoped, shell, &[]);
    }
    shell.note("`rbm apply` brings the services online");
    Ok(())
}

/// A config the services may go to besides the one they were planned for.
struct Other {
    path: PathBuf,
    /// What tells it apart under its path, as a choice says it.
    remark: &'static str,
}

/// The other configs the services may go to, where the command line named no
/// file and this user may write them: the files above the workspace's, the
/// nearest first; then the one in the home directory and the one of the whole
/// machine, where they are there.
fn other_configs(
    options: &Options,
    around: &[Workspace],
    own: &Workspace,
) -> CliResult<Vec<Other>> {
    let mut others: Vec<Other> = Vec::new();
    if options.config.is_none() && !options.user && !options.global {
        // Only what is above it, not what the files above register beside it.
        others.extend(
            around
                .iter()
                .filter(|workspace| {
                    own.directory.starts_with(&workspace.directory)
                        && !same_file(&own.path, &workspace.path)
                })
                .map(|workspace| Other {
                    path: workspace.path.clone(),
                    remark: ", above",
                }),
        );
    }
    let Account { home, .. } = current_account()?;
    let named = [
        (home.join(FILE_NAME), ", in the home directory"),
        (PathBuf::from(SYSTEM_FILE), ", of the whole machine"),
    ];
    for (path, remark) in named {
        // One that cannot be read is not offered.
        if path.is_file()
            && Workspace::open(&path).is_ok()
            && !same_file(&path, &own.path)
            && !others.iter().any(|other| same_file(&path, &other.path))
        {
            others.push(Other { path, remark });
        }
    }
    // A file only root may write would have to ask for root here, after every
    // answer: it is root's to choose, as root.
    others.retain(|other| super::may_write(&other.path));
    Ok(others)
}

/// The services as they go into a file other than the one they were planned
/// for: with the source scripts they were found through, of their own, as
/// that file says nothing of the workspace. A name the file has already is
/// asked about as before.
fn elsewhere(
    shell: &Shell,
    path: &Path,
    planned: &[Planned],
    scripts: &[PathBuf],
    taken: &mut Option<bool>,
) -> CliResult<Vec<(Entry, bool)>> {
    let file = Workspace::open(path)?;
    let mut entries = Vec::new();
    for service in planned {
        let name = &service.entry.name;
        let exists = file
            .services()
            .iter()
            .any(|known| same_unit(&known.name, name));
        if exists && !overwrite(shell, name, taken)? {
            shell.note(format!(
                "skipping {name}, which is in {} already",
                path.display()
            ));
            continue;
        }
        let mut entry = service.entry.clone();
        entry.source_scripts = Some(spelled(scripts));
        entries.push((entry, exists));
    }
    Ok(entries)
}

/// The options of the `rbm apply` that follows, for the file the services
/// went to: selected as `--global` and `--user` select the two of theirs, and
/// by its path any other.
fn pointing_at(options: &Options, path: &Path) -> CliResult<Options> {
    let mut scoped = Options {
        config: None,
        user: false,
        global: false,
        ..options.clone()
    };
    if same_file(path, Path::new(SYSTEM_FILE)) {
        scoped.global = true;
    } else if same_file(path, &current_account()?.home.join(FILE_NAME)) {
        scoped.user = true;
    } else {
        scoped.config = Some(path.to_path_buf());
    }
    Ok(scoped)
}

/// Whether two paths are the same file, as far as can be told.
fn same_file(first: &Path, second: &Path) -> bool {
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    real(first) == real(second)
}

/// What to do about a name that the file has already: overwrite it, or skip
/// it. An answer that says so holds for the rest.
fn overwrite(shell: &Shell, name: &str, taken: &mut Option<bool>) -> CliResult<bool> {
    if let Some(replace) = *taken {
        return Ok(replace);
    }
    let answer = prompt::or_cancel(prompt::select(
        shell,
        &format!("'{name}' is in the file already. What now?"),
        &[
            "Overwrite it",
            "Overwrite, and the ones that follow",
            "Skip it",
            "Skip it, and the ones that follow",
        ],
        0,
    ))?;
    match answer {
        1 => *taken = Some(true),
        3 => *taken = Some(false),
        _ => {}
    }
    Ok(answer < 2)
}

/// What the wizard would offer, as one JSON document for a tool to read: every
/// package with something to run, or the one named, and whether the workspace
/// is built. Nothing is asked for, and nothing written.
fn listing(
    shell: &Shell,
    workspace: &Workspace,
    found: &Found,
    target: Option<&str>,
    external: bool,
) -> CliResult<()> {
    let packages = match target {
        Some(target) => vec![named(workspace, found, target, external)?],
        None => found.runnable(),
    };
    let packages: Vec<Listed> = packages
        .iter()
        .map(|package| Listed::of(shell, workspace, found, package))
        .collect();
    shell.result_json(&Listing {
        workspace: workspace.directory.clone(),
        file: workspace.path.clone(),
        missing: found.missing.clone(),
        built: built(workspace, found),
        packages,
    });
    Ok(())
}

/// The packages to add: the one named, every one, or the ones picked.
fn targets(
    shell: &Shell,
    workspace: &Workspace,
    found: &Found,
    target: Option<&str>,
    all_packages: bool,
    external: bool,
) -> CliResult<Vec<Package>> {
    let packages = found.runnable();
    if let Some(target) = target {
        return Ok(vec![named(workspace, found, target, external)?]);
    }
    if all_packages {
        return Ok(packages.to_vec());
    }
    if packages.is_empty() {
        if found.packages.is_empty() {
            if external {
                shell.note("no package was found through the source scripts of this file");
            } else {
                shell.note("no package of this workspace is installed; build it first (`colcon build`), or pass `--external` for the packages from outside the workspace");
            }
        } else {
            shell.note("no package has a launch file or an executable to run");
        }
        return Ok(Vec::new());
    }
    let names: Vec<&str> = packages
        .iter()
        .map(|package| package.name.as_str())
        .collect();
    Ok(
        prompt::or_cancel(prompt::select_many(shell, "Packages to add", &names, &[]))?
            .into_iter()
            .filter_map(|index| packages.get(index).cloned())
            .collect(),
    )
}

/// The package a name or a path of the workspace names, among the ones offered.
fn named(workspace: &Workspace, found: &Found, target: &str, external: bool) -> CliResult<Package> {
    let path = expand(target);
    if target.contains('/') || path.exists() {
        return package_at(workspace, found, &path);
    }
    let packages = found.runnable();
    match packages.iter().find(|package| package.name == target) {
        Some(package) => Ok(package.clone()),
        // Found, but with nothing that could be run.
        None if found.packages.iter().any(|package| package.name == target) => {
            Err(CliError::failure(format!(
                "package '{target}' has no launch file or executable to run"
            )))
        }
        None => Err(CliError::with_help(
            format!("package '{target}' is not installed in this workspace"),
            if external {
                "build the workspace first (`colcon build`)".to_string()
            } else {
                "for a package from outside the workspace, rerun with `--external`".to_string()
            },
        )),
    }
}

/// The source scripts a service is written with of its own, or `None` to leave
/// it to `[default]`.
fn own_scripts(workspace: &Workspace, found: &Found, package: &Package) -> Option<Vec<String>> {
    // With a script of the file missing, as in a workspace that was never
    // built, the service gets the ones that are there: the package was found
    // through them, and at deploy time it would be skipped over the one that
    // is not.
    if !found.missing.is_empty() {
        return Some(spelled(&found.present));
    }
    // A package from outside the workspace needs nothing of it, and should not
    // depend on its being built: it gets the scripts from outside the
    // workspace, as the example configuration does.
    if package.is_under(&workspace.directory) {
        return None;
    }
    let outside: Vec<PathBuf> = found
        .present
        .iter()
        .filter(|script| !script.starts_with(&workspace.directory))
        .cloned()
        .collect();
    (!outside.is_empty()).then(|| spelled(&outside))
}

fn spelled(scripts: &[PathBuf]) -> Vec<String> {
    scripts
        .iter()
        .map(|script| script.display().to_string())
        .collect()
}

/// The package a path of the workspace belongs to: the nearest `package.xml`
/// above it names it, among the packages that have something to run.
fn package_at(workspace: &Workspace, found: &Found, path: &Path) -> CliResult<Package> {
    if !path.exists() {
        return Err(CliError::failure(format!(
            "path does not exist: {}",
            path.display()
        )));
    }
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = real(path);
    if !path.starts_with(real(&workspace.directory)) {
        return Err(CliError::failure(format!(
            "'{}' is not inside this workspace",
            path.display()
        )));
    }
    let offered = found.runnable();
    let mut directory = Some(path.as_path());
    while let Some(current) = directory {
        if let Ok(text) = std::fs::read_to_string(current.join("package.xml"))
            && let Some(name) = package_name(&text)
        {
            if let Some(package) = offered.iter().find(|package| package.name == name) {
                return Ok(package.clone());
            }
            // Installed, but with nothing that could be run.
            if found.packages.iter().any(|package| package.name == name) {
                return Err(CliError::failure(format!(
                    "package '{name}' has no launch file or executable to run"
                )));
            }
        }
        directory = current.parent();
    }
    Err(CliError::failure(format!(
        "could not find the package of '{}': it is not installed in this workspace",
        path.display()
    )))
}

/// `~/` as the home directory.
fn expand(target: &str) -> PathBuf {
    if let Some(rest) = target.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return Path::new(&home).join(rest);
    }
    PathBuf::from(target)
}

/// The defaults of a package in place of answers: the first way to run it,
/// every argument left to the launch file, no parameter, and the name and the
/// description its service would be given anyway; an argument that has no
/// default is asked for all the same. They are taken under any question that
/// has a default, for the rest of the package, and from its last row for
/// every package that follows.
struct Defaults {
    /// On for the rest of this package: a question that has a default is not
    /// asked, and the default stands.
    on: bool,
    /// On for every package from here on: each one after this starts with it.
    from_here_on: bool,
    /// This is the last package of the run, which has no package after it
    /// for the second row to say anything of.
    last: bool,
}

/// The rows under a question, by which the defaults are taken in place of an
/// answer.
const THIS_PACKAGE: &str = "all defaults of this package";
const ALL_THAT_FOLLOW: &str = "all defaults, this package and all that follow";

impl Defaults {
    /// How a package starts: with the defaults on when every package from
    /// here on takes them.
    fn of_package(from_here_on: bool, last: bool) -> Self {
        Self {
            on: from_here_on,
            from_here_on,
            last,
        }
    }

    /// The rows under a question that has a default to take. The last package
    /// of the run is offered the first alone: there is nobody to follow it.
    fn rows(&self) -> Vec<&'static str> {
        let mut rows = vec![THIS_PACKAGE];
        if !self.last {
            rows.push(ALL_THAT_FOLLOW);
        }
        rows
    }

    /// A row was taken under a question: the defaults hold for the rest of
    /// this package, and from the second row for every package that follows.
    fn take(&mut self, row: usize) {
        self.on = true;
        self.from_here_on |= !self.last && row == 1;
    }
}

/// A question of the wizard answered with text. One that has a default to
/// take has `rows` under it, as [`Defaults::rows`] gives them: a row taken
/// turns the defaults on and gives `None`, for the default of the question to
/// stand. `None` means that alone; a cancelled question ends the command.
fn answer(
    shell: &Shell,
    question: &str,
    default: Option<&str>,
    required: bool,
    rows: &[&str],
    defaults: &mut Defaults,
) -> CliResult<Option<String>> {
    Ok(
        match prompt::or_cancel(prompt::text_or(shell, question, default, required, rows))? {
            prompt::Typed::Row(row) => {
                defaults.take(row);
                None
            }
            prompt::Typed::Text(entered) => Some(entered),
        },
    )
}

/// Every way a package can be run, its launch files first and then its
/// executables: what the wizard offers for it.
fn offered(shell: &Shell, scripts: &[PathBuf], package: &Package) -> Vec<Way> {
    let launch = package.launch_files();
    let executables = match introspect::executables(scripts, package) {
        Ok(executables) => executables,
        Err(error) => {
            shell.warning(format!(
                "could not list the executables of {}: {}",
                package.name, error.message
            ));
            Vec::new()
        }
    };
    let mut ways: Vec<Way> = launch
        .iter()
        .map(|file| Way::Launch(package.launch_name(file, &launch)))
        .collect();
    ways.extend(executables.into_iter().map(Way::Run));
    ways
}

/// The ways a package is chosen to be run, a service for each of them;
/// nothing, to skip the package. The way the command line names is the one,
/// and how to run it is not asked. Asked only with the defaults off:
/// otherwise the first way there is to run it. The first way is ticked from
/// the start, so that Enter alone runs the package as it always did. Under
/// the ways stand the rows that take the defaults, ticked as a way is: one of
/// them ticked wins over whatever else is, and the package runs its first
/// way with every default.
fn how_to_run(
    shell: &Shell,
    scripts: &[PathBuf],
    package: &Package,
    defaults: &mut Defaults,
    choices: &Choices,
) -> CliResult<Vec<Way>> {
    let ways = offered(shell, scripts, package);
    if ways.is_empty() {
        shell.warning(format!(
            "package {} has no launch files or executables; skipping it",
            package.name
        ));
        return Ok(Vec::new());
    }
    if let Some((how, target)) = choices.wanted() {
        return chosen(package, &ways, how, target);
    }
    if defaults.on {
        return Ok(ways.first().cloned().into_iter().collect());
    }
    let labels: Vec<String> = ways.iter().map(Way::label).collect();
    let mut labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let rows = defaults.rows();
    // Where the ways end and the rows begin.
    let under = labels.len();
    labels.extend(rows.iter().copied());
    let ticked = prompt::or_cancel(prompt::select_many(
        shell,
        &format!("[{}] choose how to run it", package.name),
        &labels,
        &[0],
    ))?;
    // The last row ticked says the most: of the two, the one for every
    // package that follows.
    if let Some(row) = ticked.iter().rev().find(|index| **index >= under) {
        defaults.take(*row - under);
        return Ok(ways.first().cloned().into_iter().collect());
    }
    let ticked: Vec<usize> = ticked.into_iter().filter(|index| *index < under).collect();
    if ticked.is_empty() {
        shell.note(format!(
            "skipping {}: nothing was chosen to run it",
            package.name
        ));
    }
    Ok(ticked
        .into_iter()
        .filter_map(|index| ways.get(index).cloned())
        .collect())
}

/// The way the command line names, when it is one of the package's; a refusal
/// that says what there is otherwise.
fn chosen(package: &Package, ways: &[Way], how: &str, target: &str) -> CliResult<Vec<Way>> {
    if let Some(way) = ways
        .iter()
        .find(|way| way.how() == how && way.target() == target)
    {
        return Ok(vec![way.clone()]);
    }
    let (what, plural): (&str, &str) = match how {
        "launch" => ("launch file", "launch files"),
        _ => ("executable", "executables"),
    };
    let names: Vec<&str> = ways
        .iter()
        .filter(|way| way.how() == how)
        .map(Way::target)
        .collect();
    let suggestion = closest(names.iter().copied(), target).map_or(String::new(), |closest| {
        format!("did you mean `{closest}`? ")
    });
    let help = if names.is_empty() {
        format!("{} has none", package.name)
    } else {
        format!("the {plural} are: {}", names.join(", "))
    };
    Err(CliError::with_help(
        format!("there is no {what} '{target}' in {}", package.name),
        format!("{suggestion}{help}"),
    ))
}

/// The command line of a service that runs the package by `way`, with the
/// name and the description it is given by default. What the wizard would ask
/// for, the choices on the command line say instead; under `--yes` what is
/// left out takes its default, and what has none is refused. `None` for a
/// launch file whose arguments could not be read, which the wizard passes by.
fn service(
    shell: &Shell,
    scripts: &[PathBuf],
    package: &Package,
    way: &Way,
    several: bool,
    defaults: &mut Defaults,
    choices: &Choices,
) -> CliResult<Option<Draft>> {
    match way {
        Way::Launch(file) => {
            let arguments = match introspect::launch_arguments(scripts, package, file) {
                Ok(arguments) => arguments,
                // Nobody is there to see a service passed over under `--yes`:
                // the run stops here, with the file as it was.
                Err(error) if choices.yes => {
                    return Err(CliError::failure(format!(
                        "could not read the arguments of {file}: {}",
                        error.message
                    )));
                }
                Err(error) => {
                    shell.warning(format!(
                        "could not read the arguments of {file}, skipping {}: {}",
                        package.name, error.message
                    ));
                    return Ok(None);
                }
            };
            let mut tokens = launch_command(package, file);
            let given = pairs("argument", &choices.argument)?;
            for argument in &arguments {
                let value = match given.iter().find(|(name, _)| name == &argument.name) {
                    // Said on the command line: passed as it is.
                    Some((_, value)) => Some(value.clone()),
                    // Left to the launch file, with the defaults: an argument
                    // that has one.
                    None if defaults.on && !argument.required() => None,
                    None if choices.yes => {
                        return Err(CliError::with_help(
                            format!("argument `{}` of {file} has no default", argument.name),
                            format!("give it with `--argument {}:=value`", argument.name),
                        ));
                    }
                    None => {
                        let value = match argument.default.as_deref() {
                            // One that has a default has the rows under the
                            // question, to take every default.
                            Some(default) => answer(
                                shell,
                                &argument.label(),
                                Some(default),
                                false,
                                &defaults.rows(),
                                defaults,
                            )?,
                            // One that has none has nothing to take, and is
                            // asked for as it is, under the defaults as well.
                            None => Some(prompt::or_cancel(prompt::text(
                                shell,
                                &argument.label(),
                                None,
                                true,
                            ))?),
                        };
                        match value {
                            // One with an empty default is passed when left
                            // empty: it is how a launch file is told to leave
                            // something out.
                            Some(value)
                                if !value.is_empty() || argument.default.as_deref() == Some("") =>
                            {
                                Some(value)
                            }
                            // Empty, or a row of the defaults: left to the
                            // launch file.
                            _ => None,
                        }
                    }
                };
                if let Some(value) = value {
                    tokens.push(format!("{}:={value}", argument.name));
                }
            }
            // Given for an argument the file does not declare: passed on all
            // the same, as the wizard would type it.
            for (name, value) in &given {
                if !arguments.iter().any(|argument| &argument.name == name) {
                    shell.warning(format!(
                        "`{name}` is not an argument {file} declares; it is passed all the same"
                    ));
                    tokens.push(format!("{name}:={value}"));
                }
            }
            let (name, description) = launch_defaults(package, file, several);
            Ok(Some(Draft {
                command: join(&tokens),
                name,
                description,
            }))
        }
        Way::Run(executable) => {
            // ROS 1 takes no parameters on the command line of a node.
            if package.generation == Generation::Ros1 && choices.gives_parameters() {
                return Err(CliError::failure(
                    "`rosrun` takes no parameters: a ROS 1 node takes them from the parameter server",
                ));
            }
            let mut tokens = match package.generation {
                Generation::Ros1 => vec![
                    "rosrun".to_string(),
                    package.name.clone(),
                    executable.clone(),
                ],
                Generation::Ros2 => vec![
                    "ros2".to_string(),
                    "run".to_string(),
                    package.name.clone(),
                    executable.clone(),
                ],
            };
            if package.generation == Generation::Ros2 {
                let parameters = if choices.param.is_empty() {
                    if defaults.on {
                        Vec::new()
                    } else {
                        parameters(shell, defaults)?
                    }
                } else {
                    pairs("param", &choices.param)?
                        .into_iter()
                        .map(|(name, value)| format!("{name}:={value}"))
                        .collect()
                };
                let config = match &choices.params_file {
                    Some(file) => Some(params_file(package, file)?),
                    None if defaults.on => None,
                    None => config_file(shell, package, defaults)?,
                };
                if !parameters.is_empty() || config.is_some() {
                    tokens.push("--ros-args".to_string());
                    for parameter in &parameters {
                        tokens.push("-p".to_string());
                        tokens.push(parameter.clone());
                    }
                    if let Some(config) = config {
                        tokens.push("--params-file".to_string());
                        tokens.push(config);
                    }
                }
            }
            Ok(Some(Draft {
                command: join(&tokens),
                name: hyphenate(&format!("{}-{executable}", package.name)),
                description: format!("{} ({executable})", package.name),
            }))
        }
    }
}

impl Choices {
    /// How to run the package, when that was said: `launch` with the file as
    /// `--list` names it, or `run` with the executable.
    fn wanted(&self) -> Option<(&'static str, &str)> {
        self.launch
            .as_deref()
            .map(|target| ("launch", target))
            .or_else(|| self.run.as_deref().map(|target| ("run", target)))
    }

    /// Whether a parameter or a parameter file was given for the node.
    fn gives_parameters(&self) -> bool {
        !self.param.is_empty() || self.params_file.is_some()
    }
}

/// What a service is named and described by when it runs a launch file: after
/// the package, or after the file too when the package has `several`, which
/// would all be named the same. `file` is what the file is run by: its name,
/// or its path where another of the package has that name; the directories of
/// the path stay in the name, so that the two are told apart there as well.
fn launch_defaults(package: &Package, file: &str, several: bool) -> (String, String) {
    if !several {
        return (hyphenate(&package.name), package.name.clone());
    }
    // The file as it stands below the package's `launch` directory, without its
    // extensions; a file run by its path keeps the directories above it.
    let below = Path::new(file)
        .strip_prefix(package.share.join("launch"))
        .unwrap_or(Path::new(file))
        .to_string_lossy()
        .into_owned();
    let (directories, name) = below.rsplit_once('/').unwrap_or(("", below.as_str()));
    let stem = name.split('.').next().unwrap_or(name);
    let joined = |separator: &str| {
        if directories.is_empty() {
            stem.to_string()
        } else {
            format!("{}{separator}{stem}", directories.replace('/', separator))
        }
    };
    (
        hyphenate(&format!("{}-{}", package.name, joined("-"))),
        format!("{} ({})", package.name, joined("/")),
    )
}

/// The command line that runs a launch file: by package and name; a file run
/// by its path is given by the path alone, as ROS 2 refuses a package with it.
fn launch_command(package: &Package, file: &str) -> Vec<String> {
    match (package.generation, file.contains('/')) {
        (Generation::Ros1, true) => vec!["roslaunch".to_string(), file.to_string()],
        (Generation::Ros1, false) => vec![
            "roslaunch".to_string(),
            package.name.clone(),
            file.to_string(),
        ],
        (Generation::Ros2, true) => {
            vec!["ros2".to_string(), "launch".to_string(), file.to_string()]
        }
        (Generation::Ros2, false) => vec![
            "ros2".to_string(),
            "launch".to_string(),
            package.name.clone(),
            file.to_string(),
        ],
    }
}

/// What was given as `name:=value`, as ROS takes an argument or a parameter
/// on its command line, each split where `:=` does.
fn pairs(kind: &str, given: &[String]) -> CliResult<Vec<(String, String)>> {
    given
        .iter()
        .map(|given| {
            given
                .split_once(":=")
                .filter(|(name, _)| !name.is_empty())
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .ok_or_else(|| {
                    CliError::failure(format!("`--{kind} {given}` is not `name:=value`"))
                })
        })
        .collect()
}

/// Parameters typed as `key:=value`, until an empty line. No parameter is the
/// default, so the question has the rows under it to take every default.
fn parameters(shell: &Shell, defaults: &mut Defaults) -> CliResult<Vec<String>> {
    shell.human("Parameters as key:=value, one per line; an empty line ends them.");
    let mut parameters = Vec::new();
    loop {
        let Some(typed) = answer(shell, "param", None, false, &defaults.rows(), defaults)? else {
            return Ok(parameters);
        };
        if typed.is_empty() {
            return Ok(parameters);
        }
        if typed.contains(":=") {
            parameters.push(typed);
        } else {
            shell.warning("expected key:=value; the line was left out".to_string());
        }
    }
}

/// How the parameter files of the package are named to the person, each by
/// its name when no other has the same, and by its path under the package's
/// share otherwise, which tells the two apart.
fn config_labels(package: &Package, files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|file| {
            let unique = files
                .iter()
                .all(|other| other == file || other.file_name() != file.file_name());
            if unique {
                file.file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
            } else {
                file.strip_prefix(&package.share)
                    .unwrap_or(file)
                    .to_string_lossy()
                    .into_owned()
            }
        })
        .collect()
}

/// A parameter file of the package, when one is wanted. `none` is the
/// default, so the question has the rows under it to take every default.
fn config_file(
    shell: &Shell,
    package: &Package,
    defaults: &mut Defaults,
) -> CliResult<Option<String>> {
    let files = package.config_files();
    if files.is_empty() {
        return Ok(None);
    }
    let mut choices = vec!["none".to_string()];
    choices.extend(config_labels(package, &files));
    let mut choices: Vec<&str> = choices.iter().map(String::as_str).collect();
    let rows = defaults.rows();
    // Where the files end and the rows begin.
    let under = choices.len();
    choices.extend(rows.iter().copied());
    Ok(
        match prompt::or_cancel(prompt::select(
            shell,
            &format!("[{}] a parameter file for it?", package.name),
            &choices,
            0,
        ))? {
            index if index >= under => {
                defaults.take(index - under);
                None
            }
            index if index > 0 => Some(files[index - 1].to_string_lossy().into_owned()),
            _ => None,
        },
    )
}

/// The parameter file the command line names, as one of the package's: by its
/// path, by the name it is labelled by, or by its name alone when it is the
/// only one to have it; a name that two share names neither, and the labels
/// are said instead.
fn params_file(package: &Package, given: &str) -> CliResult<String> {
    let files = package.config_files();
    params_file_in(package, &files, given)
}

/// [`params_file`] over `files`, the list as the package gives it.
fn params_file_in(package: &Package, files: &[PathBuf], given: &str) -> CliResult<String> {
    let labels = config_labels(package, files);
    let found = files
        .iter()
        .zip(&labels)
        .find(|(file, label)| file.as_path() == Path::new(given) || label.as_str() == given);
    let Some((file, _)) = found else {
        let help = if labels.is_empty() {
            format!("{} has none", package.name)
        } else {
            format!("the parameter files are: {}", labels.join(", "))
        };
        return Err(CliError::with_help(
            format!("`{given}` is not a parameter file of {}", package.name),
            help,
        ));
    };
    Ok(file.to_string_lossy().into_owned())
}

/// The name of the unit, until it can be one. `rows` are the choices under
/// the question that give it the default name instead; `defaults` is what a
/// row of them turns on.
fn unit_name(
    shell: &Shell,
    default: &str,
    rows: &[&str],
    defaults: &mut Defaults,
) -> CliResult<String> {
    for _ in 0..5 {
        // A row of the defaults gives the name the service would be given
        // anyway.
        let Some(name) = answer(shell, "unit_name", Some(default), false, rows, defaults)? else {
            return Ok(default.to_string());
        };
        if is_unit_name(&name) {
            return Ok(name);
        }
        shell.warning(
            "enter a unit name: letters, digits, ., _, @ and -, not starting with a symbol"
                .to_string(),
        );
    }
    Ok(default.to_string())
}

/// A package name as a unit is named, with hyphens where it has underscores.
fn hyphenate(name: &str) -> String {
    name.replace('_', "-")
}

/// Whether two names are the same unit, with or without the suffix.
fn same_unit(first: &str, second: &str) -> bool {
    crate::cli::ros::config::unit_file_name(first)
        == crate::cli::ros::config::unit_file_name(second)
}

/// A command line as it could be typed: a word is quoted only where a shell
/// would read something into it, so that `name:=value` stays as it is.
fn join(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|token| {
            let plain = !token.is_empty()
                && token.chars().all(|character| {
                    !character.is_control() && !"|\"'`$;&<>()*?[]{}#~%! 	".contains(character)
                });
            if plain {
                token.clone()
            } else {
                shlex::try_quote(token)
                    .unwrap_or(Cow::Borrowed(token.as_str()))
                    .into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Argument {
    /// How an argument is asked for by name.
    fn label(&self) -> String {
        match (&self.description, &self.default) {
            (description, _) if !description.is_empty() => {
                format!("{}  ({description})", self.name)
            }
            _ => self.name.clone(),
        }
    }

    /// Whether it has to be given: there is no default for it.
    fn required(&self) -> bool {
        self.default.is_none()
    }
}

/// What `--list` says of what a workspace can run.
#[derive(Serialize)]
struct Listing {
    workspace: PathBuf,
    file: PathBuf,
    /// The source scripts that are not there, by path.
    missing: Vec<String>,
    /// Whether a package of the workspace is installed: the wizard would go
    /// on as it is, where `false` says that it is not built yet.
    built: bool,
    /// The packages with something to run, those of the workspace first.
    packages: Vec<Listed>,
}

/// What `--list` says of a package.
#[derive(Serialize)]
struct Listed {
    name: String,
    /// Whether it was installed outside the workspace.
    external: bool,
    /// One for each launch file and executable, in the order the wizard
    /// offers them.
    ways: Vec<Offered>,
}

/// A way to run a package, as `--list` says it.
#[derive(Serialize)]
struct Offered {
    /// `launch` or `run`.
    how: &'static str,
    /// The launch file as `ros2 launch` names it, or the executable.
    target: String,
    /// The command line of the service, before any argument or parameter.
    command: String,
    /// What the service is named and described by when nothing else is said.
    name: String,
    description: String,
    /// Whether a service of that name is in the file already.
    in_file: bool,
    /// Source scripts of the service's own, or `None` to leave it to
    /// `[default]`.
    source_scripts: Option<Vec<String>>,
    /// The arguments of a launch file, each with the default it has.
    arguments: Vec<OfferedArgument>,
    /// Why the arguments of a launch file could not be read, when they could
    /// not.
    error: Option<String>,
    /// The parameter files of the package, for a ROS 2 executable.
    config_files: Vec<String>,
}

#[derive(Serialize)]
struct OfferedArgument {
    name: String,
    /// `None` when the argument has to be given.
    default: Option<String>,
    description: String,
}

impl Listed {
    fn of(shell: &Shell, workspace: &Workspace, found: &Found, package: &Package) -> Self {
        let scripts = &found.present;
        let several = package.launch_files().len() > 1;
        let in_file = |name: &str| {
            workspace
                .services()
                .iter()
                .any(|service| same_unit(&service.name, name))
        };
        let source_scripts = own_scripts(workspace, found, package);
        let ways = offered(shell, scripts, package)
            .into_iter()
            .map(|way| match &way {
                Way::Launch(file) => {
                    let (name, description) = launch_defaults(package, file, several);
                    let (arguments, error) =
                        match introspect::launch_arguments(scripts, package, file) {
                            Ok(arguments) => (
                                arguments
                                    .into_iter()
                                    .map(|argument| OfferedArgument {
                                        name: argument.name,
                                        default: argument.default,
                                        description: argument.description,
                                    })
                                    .collect(),
                                None,
                            ),
                            Err(error) => (Vec::new(), Some(error.message)),
                        };
                    let taken = in_file(&name);
                    Offered {
                        how: "launch",
                        target: file.clone(),
                        command: join(&launch_command(package, file)),
                        name,
                        description,
                        in_file: taken,
                        source_scripts: source_scripts.clone(),
                        arguments,
                        error,
                        config_files: Vec::new(),
                    }
                }
                Way::Run(executable) => {
                    let (program, flags): (&str, &[&str]) = match package.generation {
                        Generation::Ros1 => ("rosrun", &[]),
                        Generation::Ros2 => ("ros2", &["run"]),
                    };
                    let name = hyphenate(&format!("{}-{executable}", package.name));
                    let taken = in_file(&name);
                    Offered {
                        how: "run",
                        target: executable.clone(),
                        command: join(
                            &[program.to_string()]
                                .into_iter()
                                .chain(flags.iter().map(|flag| flag.to_string()))
                                .chain([package.name.clone(), executable.clone()])
                                .collect::<Vec<_>>(),
                        ),
                        in_file: taken,
                        name,
                        description: format!("{} ({executable})", package.name),
                        source_scripts: source_scripts.clone(),
                        arguments: Vec::new(),
                        error: None,
                        config_files: spelled(&package.config_files()),
                    }
                }
            })
            .collect();
        Listed {
            name: package.name.clone(),
            external: !package.is_under(&workspace.directory),
            ways,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use tempfile::TempDir;

    use crate::cli::test_support::captured_shell;

    use super::*;

    /// A package as a build leaves it under `install/demo`: a launch file, a
    /// parameter file and an executable. The source script of the workspace
    /// finds no ROS, so that the arguments of the launch file cannot be read.
    fn installed() -> (TempDir, Workspace, Package, Found) {
        let temp = TempDir::new().unwrap();
        let ws = temp.path().join("ws");
        let demo = ws.join("install/demo");
        for directory in ["share/demo/launch", "share/demo/config", "lib/demo"] {
            std::fs::create_dir_all(demo.join(directory)).unwrap();
        }
        std::fs::write(
            demo.join("share/demo/launch/talker.launch.xml"),
            "<launch/>\n",
        )
        .unwrap();
        std::fs::write(demo.join("share/demo/config/params.yaml"), "node:\n").unwrap();
        let listener = demo.join("lib/demo/listener");
        std::fs::write(&listener, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&listener, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = ws.join("rbm.toml");
        std::fs::write(
            &path,
            "[[services]]\nname = \"demo-listener\"\ncommand = \"old\"\n",
        )
        .unwrap();
        let setup = temp.path().join("setup.bash");
        std::fs::write(&setup, "export PATH=/nonexistent\n").unwrap();
        let workspace = Workspace::open(&path).unwrap();
        let package = Package {
            name: "demo".to_string(),
            share: demo.join("share/demo"),
            generation: Generation::Ros2,
        };
        let found = Found {
            packages: vec![package.clone()],
            present: vec![setup],
            missing: Vec::new(),
        };
        (temp, workspace, package, found)
    }

    #[test]
    fn the_listing_says_what_the_wizard_would_offer() {
        let (_temp, workspace, _package, found) = installed();
        let (shell, _human, result) = captured_shell();
        let ws = workspace.directory.display();
        let file = workspace.path.display();
        let params = workspace
            .directory
            .join("install/demo/share/demo/config/params.yaml")
            .display()
            .to_string();

        listing(&shell, &workspace, &found, None, false).unwrap();
        assert_eq!(
            format!(
                r#"{{
  "workspace": "{ws}",
  "file": "{file}",
  "missing": [],
  "built": true,
  "packages": [
    {{
      "name": "demo",
      "external": false,
      "ways": [
        {{
          "how": "launch",
          "target": "talker.launch.xml",
          "command": "ros2 launch demo talker.launch.xml",
          "name": "demo",
          "description": "demo",
          "in_file": false,
          "source_scripts": null,
          "arguments": [],
          "error": "`ros2` was not found after sourcing the workspace setup. Is ROS installed and the workspace built?",
          "config_files": []
        }},
        {{
          "how": "run",
          "target": "listener",
          "command": "ros2 run demo listener",
          "name": "demo-listener",
          "description": "demo (listener)",
          "in_file": true,
          "source_scripts": null,
          "arguments": [],
          "error": null,
          "config_files": [
            "{params}"
          ]
        }}
      ]
    }}
  ]
}}
"#
            ),
            result.text()
        );

        // A package named: that one alone; one that is not there, as the
        // wizard refuses it.
        result.clear();
        listing(&shell, &workspace, &found, Some("demo"), false).unwrap();
        assert!(
            result.text().contains(r#""name": "demo""#),
            "{}",
            result.text()
        );
        let error = listing(&shell, &workspace, &found, Some("nope"), false).unwrap_err();
        assert_eq!(
            "package 'nope' is not installed in this workspace",
            error.message()
        );
    }

    #[test]
    fn a_workspace_is_built_once_one_of_its_packages_is_installed() {
        let temp = tempfile::TempDir::new().unwrap();
        let ws = temp.path().join("ws");
        std::fs::create_dir_all(ws.join("src/demo")).unwrap();
        std::fs::write(ws.join("rbm.toml"), "[default]\n").unwrap();
        let workspace = Workspace::open(&ws.join("rbm.toml")).unwrap();
        let jazzy = PathBuf::from("/opt/ros/jazzy/setup.bash");
        // A package that came with ROS: found through the scripts, but not
        // the workspace's own.
        let theirs = Package {
            name: "demo_nodes_cpp".to_string(),
            share: PathBuf::from("/opt/ros/jazzy/share/demo_nodes_cpp"),
            generation: Generation::Ros2,
        };
        let ours = Package {
            share: ws.join("install/demo/share/demo"),
            ..theirs.clone()
        };
        let found = |packages: Vec<Package>| Found {
            packages,
            present: vec![jazzy.clone()],
            missing: Vec::new(),
        };

        // No sources: nothing a build could install, so not unbuilt.
        assert!(built(&workspace, &found(vec![theirs.clone()])));
        // Sources, and nothing of them installed: unbuilt, whether ROS brings
        // in its own packages or nothing at all.
        std::fs::write(
            ws.join("src/demo/package.xml"),
            "<package><name>demo</name></package>",
        )
        .unwrap();
        assert!(!built(&workspace, &found(vec![theirs.clone()])));
        assert!(!built(&workspace, &found(Vec::new())));
        // One package of the workspace among the installed ones.
        assert!(built(&workspace, &found(vec![theirs, ours])));
    }

    #[test]
    fn an_unbuilt_workspace_is_refused_with_the_way_forward() {
        let error = unbuilt();
        assert_eq!("the workspace is not built", error.message());
        assert_eq!(Some("run `rbm build`, then `rbm add`"), error.help_text());
        assert_eq!(101, error.exit_code());
    }

    #[test]
    fn the_listing_says_whether_the_workspace_is_built() {
        let (_temp, workspace, _package, found) = installed();
        let (shell, _human, result) = captured_shell();
        // Built: the one package of the fixture is under the workspace.
        listing(&shell, &workspace, &found, None, false).unwrap();
        assert!(
            result.text().contains("  \"built\": true,\n"),
            "{}",
            result.text()
        );
        // Sources, and nothing of them installed: not built, whether ROS
        // brings in its own packages or nothing at all.
        std::fs::create_dir_all(workspace.directory.join("src/demo")).unwrap();
        std::fs::write(
            workspace.directory.join("src/demo/package.xml"),
            "<package><name>demo</name></package>",
        )
        .unwrap();
        let theirs = Package {
            name: "demo_nodes_cpp".to_string(),
            share: PathBuf::from("/opt/ros/jazzy/share/demo_nodes_cpp"),
            generation: Generation::Ros2,
        };
        let without = |packages| Found {
            packages,
            present: found.present.clone(),
            missing: found.missing.clone(),
        };
        for found in [without(vec![theirs]), without(Vec::new())] {
            result.clear();
            listing(&shell, &workspace, &found, None, false).unwrap();
            assert!(
                result.text().contains("  \"built\": false,\n"),
                "{}",
                result.text()
            );
        }
    }

    #[test]
    fn a_way_given_on_the_command_line_is_one_of_the_package_s() {
        let (_temp, _workspace, package, found) = installed();
        let (shell, _human, _result) = captured_shell();
        let ways = offered(&shell, &found.present, &package);

        assert_eq!(
            vec![Way::Launch("talker.launch.xml".to_string())],
            chosen(&package, &ways, "launch", "talker.launch.xml").unwrap()
        );
        assert_eq!(
            vec![Way::Run("listener".to_string())],
            chosen(&package, &ways, "run", "listener").unwrap()
        );
        let error = chosen(&package, &ways, "launch", "other.launch.xml").unwrap_err();
        assert_eq!(
            "there is no launch file 'other.launch.xml' in demo",
            error.message()
        );
        assert_eq!(
            Some("the launch files are: talker.launch.xml"),
            error.help_text()
        );
        let error = chosen(&package, &ways, "run", "lister").unwrap_err();
        assert_eq!("there is no executable 'lister' in demo", error.message());
        assert_eq!(
            Some("did you mean `listener`? the executables are: listener"),
            error.help_text()
        );
        // A ROS 1 package has no executables to choose: `rosrun` finds them
        // its own way.
        let ros1 = Package {
            generation: Generation::Ros1,
            ..package.clone()
        };
        let ways = offered(&shell, &found.present, &ros1);
        let error = chosen(&ros1, &ways, "run", "listener").unwrap_err();
        assert_eq!(Some("demo has none"), error.help_text());
    }

    #[test]
    fn what_is_given_as_a_value_splits_where_ros_does() {
        assert_eq!(
            vec![
                ("period".to_string(), "2".to_string()),
                ("config".to_string(), "{x:=1}".to_string()),
                ("empty".to_string(), String::new()),
            ],
            pairs(
                "argument",
                &[
                    "period:=2".to_string(),
                    "config:={x:=1}".to_string(),
                    "empty:=".to_string()
                ]
            )
            .unwrap()
        );
        let error = pairs("argument", &["period".to_string()]).unwrap_err();
        assert_eq!("`--argument period` is not `name:=value`", error.message());
        let error = pairs("param", &[":=1".to_string()]).unwrap_err();
        assert_eq!("`--param :=1` is not `name:=value`", error.message());
    }

    #[test]
    fn a_parameter_file_is_named_by_its_path_or_by_its_name() {
        let (_temp, _workspace, package, _found) = installed();
        let params = package.share.join("config/params.yaml");
        let params = params.display().to_string();
        assert_eq!(params.clone(), params_file(&package, &params).unwrap());
        assert_eq!(params, params_file(&package, "params.yaml").unwrap());

        let error = params_file(&package, "other.yaml").unwrap_err();
        assert_eq!(
            "`other.yaml` is not a parameter file of demo",
            error.message()
        );
        assert_eq!(
            Some("the parameter files are: params.yaml"),
            error.help_text()
        );
    }

    #[test]
    fn a_package_is_named_by_its_package_xml() {
        assert_eq!(
            Some("chassis_controller".to_string()),
            package_name(
                "<?xml version=\"1.0\"?>\n<package format=\"3\">\n  <name>\n    chassis_controller\n  </name>\n</package>\n"
            )
        );
        assert_eq!(
            None,
            package_name("<package format=\"3\"><version>1.0</version></package>")
        );
    }

    #[test]
    fn names_are_hyphenated_and_commands_quoted() {
        assert_eq!("foxglove-bridge", hyphenate("foxglove_bridge"));
        assert_eq!("demo-talker", hyphenate("demo-talker"));
        assert_eq!(
            "ros2 launch vision vision.launch.py robot_name:=anymal_c 'period:=\"a b\"'",
            join(
                &[
                    "ros2",
                    "launch",
                    "vision",
                    "vision.launch.py",
                    "robot_name:=anymal_c",
                    "period:=\"a b\"",
                ]
                .map(str::to_string),
            )
        );
        assert_eq!("''", join(&["".to_string()]));
        assert!(same_unit("bringup", "bringup.service"));
        assert!(!same_unit("bringup", "bring"));
    }

    #[test]
    fn a_service_gets_source_scripts_of_its_own_only_where_it_needs_one() {
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("ws/rbm.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            "[default]\nsource_scripts = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]\n",
        )
        .unwrap();
        let workspace = Workspace::open(&path).unwrap();
        let jazzy = PathBuf::from("/opt/ros/jazzy/setup.bash");
        let own_script = workspace.directory.join("install/setup.bash");
        let package = |under: bool| Package {
            name: "demo".to_string(),
            share: if under {
                workspace.directory.join("install/demo/share/demo")
            } else {
                PathBuf::from("/opt/ros/jazzy/share/demo")
            },
            generation: Generation::Ros2,
        };
        let found = |present: Vec<PathBuf>, missing: Vec<String>| Found {
            packages: Vec::new(),
            present,
            missing,
        };

        let of_ros = spelled(std::slice::from_ref(&jazzy));

        // Built: a package of the workspace leaves it to [default]; one that
        // came with ROS takes the scripts from outside the workspace, and
        // does not depend on the workspace.
        let built = found(vec![jazzy.clone(), own_script.clone()], Vec::new());
        assert_eq!(None, own_scripts(&workspace, &built, &package(true)));
        assert_eq!(
            Some(of_ros.clone()),
            own_scripts(&workspace, &built, &package(false))
        );

        // Never built: the service gets the scripts that are there, since it
        // would be skipped at deploy time over the one that is not.
        let never_built = found(vec![jazzy.clone()], vec![own_script.display().to_string()]);
        for under in [true, false] {
            assert_eq!(
                Some(of_ros.clone()),
                own_scripts(&workspace, &never_built, &package(under))
            );
        }

        // Nothing from outside to give: [default] it is.
        let inside = found(vec![own_script], Vec::new());
        assert_eq!(None, own_scripts(&workspace, &inside, &package(false)));
    }

    #[test]
    fn a_launch_file_is_named_after_its_package_or_after_itself_when_there_are_several() {
        let package = Package {
            name: "demo_nodes_cpp".to_string(),
            share: PathBuf::from("/opt/ros/jazzy/share/demo_nodes_cpp"),
            generation: Generation::Ros2,
        };
        assert_eq!(
            ("demo-nodes-cpp".to_string(), "demo_nodes_cpp".to_string()),
            launch_defaults(&package, "talker.launch.py", false)
        );
        // With several launch files, by the file: its name as it is run by,
        // without its extensions; a directory stays, as it runs by it.
        assert_eq!(
            (
                "demo-nodes-cpp-sub-talk".to_string(),
                "demo_nodes_cpp (sub/talk)".to_string()
            ),
            launch_defaults(&package, "sub/talk.launch.xml", true)
        );
        // A file run by its absolute path, where another has its name: the
        // directories under `launch` stay in the name, and it is run by the
        // path alone.
        let path = "/opt/ros/jazzy/share/demo_nodes_cpp/launch/robots/talk.launch.py";
        assert_eq!(
            (
                "demo-nodes-cpp-robots-talk".to_string(),
                "demo_nodes_cpp (robots/talk)".to_string()
            ),
            launch_defaults(&package, path, true)
        );
        assert_eq!(
            vec!["ros2".to_string(), "launch".to_string(), path.to_string()],
            launch_command(&package, path)
        );
    }

    #[test]
    fn files_that_share_a_name_are_told_apart_by_their_directories() {
        let (_temp, _workspace, package, _found) = installed();
        // A second `params.yaml`, below another directory of `config`, as the
        // package lists both once its parameter files may be nested.
        let nested = package.share.join("config/robot/params.yaml");
        std::fs::create_dir_all(nested.parent().unwrap()).unwrap();
        std::fs::write(&nested, "node:\n").unwrap();
        let plain = package.share.join("config/params.yaml");
        let files = vec![plain.clone(), nested.clone()];
        assert_eq!(
            ["config/params.yaml", "config/robot/params.yaml"],
            config_labels(&package, &files).as_slice()
        );
        // A bare name that two share names neither: the labels are said.
        let error = params_file_in(&package, &files, "params.yaml").unwrap_err();
        assert_eq!(
            "`params.yaml` is not a parameter file of demo",
            error.message()
        );
        assert_eq!(
            Some("the parameter files are: config/params.yaml, config/robot/params.yaml"),
            error.help_text()
        );
        // By its label, or by its path.
        assert_eq!(
            plain.display().to_string(),
            params_file_in(&package, &files, "config/params.yaml").unwrap()
        );
        assert_eq!(
            nested.display().to_string(),
            params_file_in(&package, &files, "config/robot/params.yaml").unwrap()
        );
        assert_eq!(
            nested.display().to_string(),
            params_file_in(&package, &files, &nested.display().to_string()).unwrap()
        );
        // One file of a name is still had by its name alone.
        assert_eq!(
            plain.display().to_string(),
            params_file_in(&package, std::slice::from_ref(&plain), "params.yaml").unwrap()
        );

        // Two launch files of one name, in two directories: their services are
        // named after the directory too, and each is run by its path.
        let twin = package.share.join("launch/other/talker.launch.xml");
        std::fs::create_dir_all(twin.parent().unwrap()).unwrap();
        std::fs::write(&twin, "<launch version=\"other\"/>\n").unwrap();
        let all = package.launch_files();
        let top = package.share.join("launch/talker.launch.xml");
        let names: Vec<String> = [&top, &twin]
            .iter()
            .map(|file| launch_defaults(&package, &package.launch_name(file, &all), true).0)
            .collect();
        assert_eq!(["demo-talker", "demo-other-talker"], names.as_slice());
        assert_eq!(
            vec![
                "ros2".to_string(),
                "launch".to_string(),
                twin.display().to_string()
            ],
            launch_command(&package, &package.launch_name(&twin, &all))
        );
    }

    #[test]
    fn an_argument_is_asked_for_by_name_with_what_it_is_about() {
        let argument = Argument {
            name: "robot_name".to_string(),
            default: Some("anymal_c".to_string()),
            description: "the name of the robot".to_string(),
        };
        assert_eq!("robot_name  (the name of the robot)", argument.label());
        assert!(!argument.required());
        let argument = Argument {
            name: "period".to_string(),
            default: None,
            description: String::new(),
        };
        assert_eq!("period", argument.label());
        assert!(argument.required());
    }

    #[test]
    fn the_defaults_hold_from_the_row_taken_under_a_question() {
        // A package with one after it is offered both rows; the last one, the
        // first alone.
        let mut defaults = Defaults::of_package(false, false);
        assert!(!defaults.on);
        assert_eq!(vec![THIS_PACKAGE, ALL_THAT_FOLLOW], defaults.rows());
        // The first row is for this package alone: the next starts as before.
        defaults.take(0);
        assert!(defaults.on && !defaults.from_here_on);
        assert!(!Defaults::of_package(defaults.from_here_on, true).on);
        // The second row is for every package from here on.
        defaults.take(1);
        assert!(defaults.on && defaults.from_here_on);
        assert!(Defaults::of_package(defaults.from_here_on, false).on);

        let mut last = Defaults::of_package(false, true);
        assert_eq!(vec![THIS_PACKAGE], last.rows());
        last.take(0);
        assert!(last.on && !last.from_here_on);
    }
}
