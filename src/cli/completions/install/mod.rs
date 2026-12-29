//! Putting the registration scripts where each shell looks for them, and
//! writing the startup-file hooks some shells need to get there: [`paths`]
//! knows where each shell looks, and [`startup`] writes the hooks.

pub(super) mod paths;
pub(super) mod startup;

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::cli::args::CompletionShell;
use crate::cli::completions::{Account, Environment};
use crate::cli::error::{CliError, CliResult};
use crate::cli::root::{self, is_root};
use crate::cli::shell::{Shell, StatusStyle};

use super::engine::scripts::generate_registration;
use paths::InstallScope;
use startup::{Hook, Removal, StartupFile};

/// `rbm set completion install`: the scripts written for the shells selected,
/// then the startup-file hooks. A script that is in place as this install
/// would write it is left as it is and said to be unchanged.
pub(super) fn install_command(
    scope: InstallScope,
    root: Option<PathBuf>,
    shells: &[CompletionShell],
    no_rc: bool,
    shell: &Shell,
) -> CliResult<()> {
    let target = InstallTarget::resolve(scope, root)?;
    let hooks = hook_shells(&target, shells, no_rc);
    let selected = selected_or_all(shells);
    // Root is for the completion files alone, and only for those not in place
    // already: a startup file is the user's own, whoever writes it.
    let mut to_write = false;
    for shell_kind in &selected {
        to_write |= !target.holds(*shell_kind)?;
    }
    if to_write {
        need_root(
            scope,
            target.root.as_ref(),
            shell,
            "install",
            "rerun it with sudo, or install for the current user only: `rbm set completion install --user`",
        )?;
    }
    for shell_kind in &selected {
        install(&target, *shell_kind, hooks.contains(shell_kind), shell)?;
    }
    install_hooks(&target, &hooks, shell)
}

/// `rbm set completion uninstall`.
pub(super) fn uninstall_command(
    scope: InstallScope,
    root: Option<PathBuf>,
    shells: &[CompletionShell],
    no_rc: bool,
    shell: &Shell,
) -> CliResult<()> {
    need_root(
        scope,
        root.as_ref(),
        shell,
        "uninstall",
        "rerun it with sudo",
    )?;
    let target = InstallTarget::resolve(scope, root)?;
    for shell_kind in selected_or_all(shells) {
        uninstall(&target, shell_kind, shell)?;
    }
    if !no_rc {
        uninstall_hooks(&target, shells, shell)?;
    }
    Ok(())
}

/// Everything an install or uninstall needs to know about the machine.
#[derive(Debug, Clone)]
pub(super) struct InstallTarget {
    scope: InstallScope,
    /// Staging root prepended to every absolute path (DESTDIR-style packaging
    /// and tests). A staged tree is never anyone's home, so startup files are
    /// left alone and no ownership is changed.
    root: Option<PathBuf>,
    account: Account,
    environment: Environment,
}

impl InstallTarget {
    fn new(
        scope: InstallScope,
        root: Option<PathBuf>,
        account: Account,
        environment: Environment,
    ) -> Self {
        Self {
            scope,
            root,
            account,
            environment,
        }
    }

    /// Look at the machine: who is installing, which shells are there, and
    /// where those shells look for completion files.
    pub(super) fn resolve(scope: InstallScope, root: Option<PathBuf>) -> CliResult<Self> {
        let account = startup::current_account()?;
        let environment = Environment::probe(&account.login_shell);
        Ok(Self::new(scope, root, account, environment))
    }

    /// The absolute path, translated into the staging root when there is one.
    fn staged(&self, path: &Path) -> PathBuf {
        let Some(root) = &self.root else {
            return path.to_path_buf();
        };
        root.join(path.strip_prefix("/").unwrap_or(path))
    }

    /// Who files inside the user's home must belong to: the user, when root
    /// is acting for them through sudo.
    fn home_owner(&self) -> Option<startup::Owner> {
        if self.root.is_some() {
            None
        } else {
            self.account.owner
        }
    }

    /// Who a completion file must belong to. In the system layout that is
    /// root, whoever asked for the install: a system-wide file owned by an
    /// ordinary user would let them put code into every other user's shell.
    fn completion_owner(&self) -> Option<startup::Owner> {
        if self.scope == InstallScope::System {
            None
        } else {
            self.home_owner()
        }
    }

    /// Directories that may hold the completion file of `shell`, preferred first.
    fn completion_directories(&self, shell: CompletionShell) -> Vec<PathBuf> {
        match self.scope {
            InstallScope::System => paths::system_completion_directories(shell, &self.environment),
            InstallScope::User => paths::user_completion_directories(
                shell,
                &self.account.home,
                self.account.data_home.as_deref(),
                self.account.config_home.as_deref(),
            ),
        }
    }

    fn completion_path(&self, shell: CompletionShell) -> PathBuf {
        self.completion_directories(shell)[0].join(paths::file_name(shell))
    }

    /// Whether the completion file of `shell` is in place as this install would
    /// write it.
    pub(super) fn holds(&self, shell: CompletionShell) -> CliResult<bool> {
        let script = generate_registration(shell)?;
        Ok(startup::holds(
            &self.staged(&self.completion_path(shell)),
            &script,
            self.completion_owner(),
        ))
    }

    /// The startup-file hooks an install of this scope needs for `shell`.
    fn hooks(&self, shell: CompletionShell) -> Vec<Hook> {
        let home = &self.account.home;
        match self.scope {
            // The binary sits in ~/.local/bin, which is on PATH on few systems,
            // and the completion file is in a directory no zsh scans by default.
            InstallScope::User => {
                let mut hooks = vec![Hook::path(shell, &home.join(paths::USER_BIN_DIR), home)];
                if shell == CompletionShell::Bash {
                    hooks.push(Hook::bash_completion_loader());
                }
                if shell == CompletionShell::Zsh {
                    hooks.push(Hook::zsh_fpath(
                        &paths::zsh_completion_directory(
                            self.scope,
                            home,
                            self.account.data_home.as_deref(),
                        ),
                        home,
                    ));
                }
                hooks
            }
            // /usr/local/bin is on PATH everywhere; the completion files are on
            // every default search path, except zsh's when zsh was built with
            // another site directory, as Homebrew does.
            InstallScope::System => {
                let directory = paths::zsh_completion_directory(InstallScope::System, home, None);
                if shell == CompletionShell::Zsh
                    && !self.environment.searches_by_default(shell, &directory)
                {
                    vec![Hook::zsh_fpath(&directory, home)]
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn startup_files(&self, shell: CompletionShell, every_file: bool) -> Vec<StartupFile> {
        let config_home = self.account.config_home.as_deref();
        let files = if every_file {
            startup::every_startup_file(shell, &self.account.home, config_home)
        } else {
            startup::startup_files(shell, &self.account.home, config_home)
        };
        files
            .into_iter()
            .map(|path| StartupFile::new(self.staged(&path), self.home_owner()))
            .collect()
    }
}

fn selected_or_all(selected: &[CompletionShell]) -> Vec<CompletionShell> {
    if selected.is_empty() {
        CompletionShell::ALL.to_vec()
    } else {
        selected.to_vec()
    }
}

/// The shells whose startup files get a hook: those that were selected, or,
/// when none was, those that are installed. Only shells that need one are
/// listed, and never for a staged tree or with `--no-rc`.
pub(super) fn hook_shells(
    target: &InstallTarget,
    selected: &[CompletionShell],
    no_rc: bool,
) -> Vec<CompletionShell> {
    if no_rc || target.root.is_some() {
        return Vec::new();
    }
    let shells = if selected.is_empty() {
        target.environment.installed.clone()
    } else {
        selected.to_vec()
    };
    shells
        .into_iter()
        .filter(|shell| !target.hooks(*shell).is_empty())
        .collect()
}

/// The directories of the system are root's to change, unless the tree is
/// staged for a package. `help` says what to do instead.
fn need_root(
    scope: InstallScope,
    staged: Option<&PathBuf>,
    shell: &Shell,
    action: &str,
    help: &str,
) -> CliResult<()> {
    if scope == InstallScope::System && staged.is_none() {
        root::require(
            shell,
            CliError::with_help(
                format!(
                    "`rbm set completion {action} --global` changes the system directories, which needs root"
                ),
                help,
            ),
        )
    } else {
        Ok(())
    }
}

/// Whether the completion file of `shell` is in place in the files of
/// `scope`, as an install leaves it.
pub(super) fn in_place(scope: InstallScope, shell: CompletionShell) -> bool {
    InstallTarget::resolve(scope, None).is_ok_and(|target| target.holds(shell).unwrap_or(false))
}

pub(super) fn resolve_scope(global: bool, user: bool) -> InstallScope {
    if global {
        return InstallScope::System;
    }
    if user {
        return InstallScope::User;
    }
    if is_root() {
        InstallScope::System
    } else {
        InstallScope::User
    }
}

/// `hooked` says whether a startup-file hook for the same shell is about to be
/// written, which is what makes the file reachable when its directory is not
/// on a default search path.
pub(super) fn install(
    target: &InstallTarget,
    shell_kind: CompletionShell,
    hooked: bool,
    shell: &Shell,
) -> CliResult<()> {
    let destination = target.staged(&target.completion_path(shell_kind));
    let script = generate_registration(shell_kind)?;
    let line = format!(
        "{} completion {}",
        shell_kind.as_str(),
        destination.display()
    );
    if startup::holds(&destination, &script, target.completion_owner()) {
        shell.status("Unchanged", line);
    } else {
        startup::write_text(&destination, &script, target.completion_owner())
            .map_err(|error| write_failure(target, &destination, error))?;
        shell.status("Installed", line);
    }
    activation_hint(target, shell_kind, hooked, shell);
    Ok(())
}

pub(super) fn uninstall(
    target: &InstallTarget,
    shell_kind: CompletionShell,
    shell: &Shell,
) -> CliResult<()> {
    let file_name = paths::file_name(shell_kind);
    let mut removed = false;
    for directory in target.completion_directories(shell_kind) {
        let path = target.staged(&directory.join(file_name));
        if !path.exists() {
            continue;
        }
        fs::remove_file(&path).with_context(|| format!("failed to remove {}", path.display()))?;
        shell.status(
            "Removed",
            format!("{} completion {}", shell_kind.as_str(), path.display()),
        );
        removed = true;
    }
    if !removed {
        shell.status_with_style(
            "Skipped",
            format!("{} completion is not installed", shell_kind.as_str()),
            StatusStyle::Muted,
        );
    }
    Ok(())
}

/// A refused write in the system directories is a privilege problem almost
/// always; say so, and what to do about it.
fn write_failure(target: &InstallTarget, path: &Path, error: io::Error) -> CliError {
    if target.scope == InstallScope::System && target.root.is_none() {
        match error.kind() {
            io::ErrorKind::PermissionDenied => {
                return CliError::with_help(
                    format!(
                        "writing {} was denied; installing system-wide completions requires root",
                        path.display()
                    ),
                    "rerun with sudo, or install for the current user only: `rbm set completion install --user`",
                );
            }
            io::ErrorKind::ReadOnlyFilesystem => {
                return CliError::with_help(
                    format!("{} is on a read-only filesystem", path.display()),
                    "immutable distributions such as NixOS and Fedora Silverblue keep /usr read-only; install with `--user` instead",
                );
            }
            _ => {}
        }
    }
    CliError::from(anyhow::Error::new(error).context(format!("failed to write {}", path.display())))
}

/// Tell the user what is left to do before the new file is in use. A staged
/// file activates nothing, so it gets no advice.
fn activation_hint(
    target: &InstallTarget,
    shell_kind: CompletionShell,
    hooked: bool,
    shell: &Shell,
) {
    if target.root.is_some() {
        return;
    }
    match shell_kind {
        // bash-completion loads a new file on the next Tab.
        CompletionShell::Bash => {
            if !target.environment.bash_completion {
                shell.note(bash_completion_note(std::env::var_os("PATH").as_deref()));
            }
        }
        // zsh and fish read their completion directories at startup.
        CompletionShell::Zsh | CompletionShell::Fish => {
            let directory = target.completion_directories(shell_kind).remove(0);
            // A user-scope zsh file is on no default fpath, whatever zsh reports.
            let may_be_on_a_default_path =
                target.scope == InstallScope::System || shell_kind == CompletionShell::Fish;
            if may_be_on_a_default_path
                && target
                    .environment
                    .searches_by_default(shell_kind, &directory)
            {
                // A shell that is not installed yet finds the file by itself.
                if target.environment.installed.contains(&shell_kind) {
                    shell.note(format!(
                        "restart {} to load the new completion file",
                        shell_kind.as_str()
                    ));
                }
            } else if !hooked {
                if target.environment.installed.contains(&shell_kind) {
                    // Installed, but not among the configured shells.
                    shell.note(format!(
                        "{} does not look in {} by default; rerun with `--shell {}` to add a startup-file hook",
                        shell_kind.as_str(),
                        directory.display(),
                        shell_kind.as_str()
                    ));
                } else if shell_kind == CompletionShell::Zsh {
                    // The file is in place for later; only the hook is missing.
                    shell.note(
                        "zsh is not installed here; after installing it, rerun \
                         `rbm set completion install` to add its startup-file hook",
                    );
                }
            }
        }
    }
}

/// The package managers the note knows by their program, each with the
/// command that installs bash-completion through it: among those of one
/// directory, the first of this list is named.
const BASH_COMPLETION_PACKAGES: [(&str, &str); 6] = [
    ("apt-get", "sudo apt install bash-completion"),
    ("dnf", "sudo dnf install bash-completion"),
    ("yum", "sudo yum install bash-completion"),
    ("zypper", "sudo zypper install bash-completion"),
    ("pacman", "sudo pacman -S bash-completion"),
    ("apk", "sudo apk add bash-completion"),
];

/// What a bash without bash-completion is told to install: the command of
/// the package manager on the `PATH`, the first directory by the first. Where
/// none of them is there, the package is the distribution's own. Apple's bash
/// has none behind it: Homebrew's formula is named there, as `brew` is on
/// the `PATH` of a login shell only.
fn bash_completion_note(path: Option<&OsStr>) -> String {
    if cfg!(target_os = "macos") {
        return "bash completion needs the bash-completion package \
                (on macOS: `brew install bash-completion@2`)"
            .to_string();
    }
    match package_manager_command(path) {
        Some(command) => {
            format!("bash completion needs the bash-completion package: `{command}`")
        }
        None => {
            "bash completion needs the package `bash-completion` of your distribution".to_string()
        }
    }
}

/// The command of the first package manager on the `PATH` that may be run
/// there: the directories in order, a relative one skipped.
fn package_manager_command(path: Option<&OsStr>) -> Option<&'static str> {
    std::env::split_paths(path?)
        .filter(|directory| directory.is_absolute())
        .find_map(|directory| {
            BASH_COMPLETION_PACKAGES
                .iter()
                .find(|(program, _)| runnable(&directory.join(program)))
                .map(|(_, command)| *command)
        })
}

/// Whether `path` is a file that may be run; `root` asks the same of `sudo`.
fn runnable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// Write the startup-file hooks for `shells`, which come from `hook_shells`.
pub(super) fn install_hooks(
    target: &InstallTarget,
    shells: &[CompletionShell],
    shell: &Shell,
) -> CliResult<()> {
    if target.root.is_some() {
        return Ok(());
    }
    for shell_kind in shells {
        let hooks = target.hooks(*shell_kind);
        let effects = hooks
            .iter()
            .map(|hook| hook.effect)
            .collect::<Vec<_>>()
            .join(", ");
        let mut changed = false;
        for file in target.startup_files(*shell_kind, false) {
            let updated = file
                .upsert(&hooks)
                .with_context(|| format!("failed to update {}", file.path().display()))?;
            changed |= updated;
            if updated {
                shell.status(
                    "Updated",
                    format!(
                        "{} ({}: {effects})",
                        file.path().display(),
                        shell_kind.as_str()
                    ),
                );
            }
        }
        // What was left as it is asks for no new shell.
        if changed {
            shell.note(format!(
                "open a new {} to load the startup file changes",
                shell_kind.as_str()
            ));
        }
    }
    Ok(())
}

/// Startup files of every shell are cleaned, installed or not: the shell may
/// have been removed since the block was written.
pub(super) fn uninstall_hooks(
    target: &InstallTarget,
    selected: &[CompletionShell],
    shell: &Shell,
) -> CliResult<()> {
    if target.root.is_some() {
        return Ok(());
    }
    for shell_kind in selected_or_all(selected) {
        for file in target.startup_files(shell_kind, true) {
            let path = file.path().display();
            match file
                .remove()
                .with_context(|| format!("failed to update {path}"))?
            {
                Removal::NotFound => {}
                Removal::Updated => {
                    shell.status("Removed", format!("the rbm block from {path}"));
                }
                Removal::Deleted => {
                    shell.status("Removed", format!("{path}, which only held the rbm block"));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
