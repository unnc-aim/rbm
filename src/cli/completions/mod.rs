//! Embedded, dynamic shell completion.
//!
//! `rbm` is its own completion engine. Each installed shell script is a small
//! registration stub that calls back into the binary with
//! `RBM_COMPLETE=<shell> rbm -- <words>`, so new subcommands, flags, and future
//! dynamic value completers (such as service names read from the workspace
//! configuration) take effect without regenerating any file.
//!
//! `rbm` places those files itself and, where a shell only reads a directory
//! after being told so, adds a managed block to the startup file that tells it.
//! Where files go is decided in [`paths`], startup files are handled in
//! [`startup`]; both work the same on Linux distributions and on macOS.
//!
//! Dynamic values are completed by attaching a custom completer to an argument.
//! This example is compiled by `cargo test`, so it cannot drift from the
//! `clap_complete` API:
//!
//! ```
//! use clap::Parser;
//! use clap_complete::engine::{ArgValueCompleter, CompletionCandidate};
//!
//! fn complete_services(current: &std::ffi::OsStr) -> Vec<CompletionCandidate> {
//!     let current = current.to_string_lossy();
//!     ["chassis", "vision-autoaim"]
//!         .into_iter()
//!         .filter(|name| name.starts_with(current.as_ref()))
//!         .map(CompletionCandidate::new)
//!         .collect()
//! }
//!
//! #[derive(Parser)]
//! struct Cli {
//!     #[arg(add = ArgValueCompleter::new(complete_services))]
//!     service: String,
//! }
//!
//! let cli = Cli::try_parse_from(["rbm", "chassis"]).unwrap();
//! assert_eq!(cli.service, "chassis");
//! assert_eq!(1, complete_services("vi".as_ref()).len());
//! ```

mod paths;
mod startup;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::Context;
use clap_complete::env::{CompleteEnv, Shells};

use super::args::{self, CompletionShell, CompletionsCommand};
use super::error::{CliError, CliResult};
use super::shell::{Shell, StatusStyle};
use paths::Environment;
use startup::{Account, Hook, Removal, StartupFile};

/// Environment variable that switches `rbm` into completion mode.
const COMPLETE_ENV_VAR: &str = "RBM_COMPLETE";

/// Name of the completed command and of the completer process.
///
/// The completer is always looked up on `PATH` so generated scripts stay
/// independent of the build machine and of the install location.
const BIN_NAME: &str = "rbm";

/// Serve shell completion requests (`RBM_COMPLETE=<shell> rbm -- <words>`).
///
/// Runs before normal argument parsing; when the variable is set the request is
/// answered on stdout and the process exits.
pub fn handle_complete_env() {
    CompleteEnv::with_factory(args::command)
        .var(COMPLETE_ENV_VAR)
        .bin(BIN_NAME)
        .completer(BIN_NAME)
        .complete();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallScope {
    /// Every user of the machine; the layout of a local, hand-installed system package.
    System,
    /// One user's home directory.
    User,
}

/// Everything an install or uninstall needs to know about the machine.
#[derive(Debug, Clone)]
struct InstallTarget {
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
    fn resolve(scope: InstallScope, root: Option<PathBuf>) -> CliResult<Self> {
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

    /// The startup-file hooks an install of this scope needs for `shell`.
    fn hooks(&self, shell: CompletionShell) -> Vec<Hook> {
        let home = &self.account.home;
        match self.scope {
            // The binary sits in ~/.local/bin, which is on PATH on few systems,
            // and the completion file is in a directory no zsh scans by default.
            InstallScope::User => {
                let mut hooks = vec![Hook::path(shell, &home.join(paths::USER_BIN_DIR), home)];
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
        let files = if every_file {
            startup::every_startup_file(shell, &self.account.home)
        } else {
            startup::startup_files(shell, &self.account.home)
        };
        files
            .into_iter()
            .map(|path| StartupFile::new(self.staged(&path), self.home_owner()))
            .collect()
    }
}

pub fn run(command: &CompletionsCommand, shell: &Shell) -> CliResult<()> {
    match command {
        CompletionsCommand::Generate {
            shell: target_shell,
        } => {
            shell.result_raw(&generate_registration(*target_shell)?);
        }
        CompletionsCommand::Install {
            shell: shells,
            system,
            user,
            no_rc,
            root,
        } => {
            let target = InstallTarget::resolve(resolve_scope(*system, *user), root.clone())?;
            let hooks = hook_shells(&target, shells, *no_rc);
            for shell_kind in selected_or_all(shells) {
                install(&target, shell_kind, hooks.contains(&shell_kind), shell)?;
            }
            install_hooks(&target, &hooks, shell)?;
        }
        CompletionsCommand::Uninstall {
            shell: shells,
            system,
            user,
            no_rc,
            root,
        } => {
            let target = InstallTarget::resolve(resolve_scope(*system, *user), root.clone())?;
            for shell_kind in selected_or_all(shells) {
                uninstall(&target, shell_kind, shell)?;
            }
            if !*no_rc {
                uninstall_hooks(&target, shells, shell)?;
            }
        }
    }
    Ok(())
}

/// Render the shell-native completion registration script for `shell`.
///
/// The script is architecture-independent and invokes `rbm` through `PATH`.
pub fn generate_registration(shell: CompletionShell) -> CliResult<String> {
    let shells = Shells::builtins();
    let Some(completer) = shells.completer(shell.as_str()) else {
        return Err(CliError::failure(format!(
            "unsupported completion shell '{}'",
            shell.as_str()
        )));
    };

    let mut buffer = Vec::new();
    completer
        .write_registration(COMPLETE_ENV_VAR, BIN_NAME, BIN_NAME, BIN_NAME, &mut buffer)
        .with_context(|| format!("failed to generate {} completion script", shell.as_str()))?;

    let script = String::from_utf8(buffer).with_context(|| {
        format!(
            "generated {} completion script was not valid UTF-8",
            shell.as_str()
        )
    })?;
    Ok(script)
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
fn hook_shells(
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

fn resolve_scope(system: bool, user: bool) -> InstallScope {
    if system {
        return InstallScope::System;
    }
    if user {
        return InstallScope::User;
    }
    if startup::is_root() {
        InstallScope::System
    } else {
        InstallScope::User
    }
}

/// `hooked` says whether a startup-file hook for the same shell is about to be
/// written, which is what makes the file reachable when its directory is not
/// on a default search path.
fn install(
    target: &InstallTarget,
    shell_kind: CompletionShell,
    hooked: bool,
    shell: &Shell,
) -> CliResult<()> {
    let destination = target.staged(&target.completion_path(shell_kind));
    let script = generate_registration(shell_kind)?;
    startup::write_text(&destination, &script, target.completion_owner())
        .map_err(|error| write_failure(target, &destination, error))?;
    shell.status(
        "Installed",
        format!(
            "{} completion {}",
            shell_kind.as_str(),
            destination.display()
        ),
    );
    activation_hint(target, shell_kind, hooked, shell);
    Ok(())
}

fn uninstall(target: &InstallTarget, shell_kind: CompletionShell, shell: &Shell) -> CliResult<()> {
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
                    "rerun with sudo, or install for the current user only: `rbm completions install --user`",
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
                shell.note(
                    "bash completion needs the bash-completion package \
                     (on macOS: `brew install bash-completion@2`)",
                );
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
                         `rbm completions install` to add its startup-file hook",
                    );
                }
            }
        }
    }
}

/// Write the startup-file hooks for `shells`, which come from `hook_shells`.
fn install_hooks(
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
        for file in target.startup_files(*shell_kind, false) {
            let changed = file
                .upsert(&hooks)
                .with_context(|| format!("failed to update {}", file.path().display()))?;
            if changed {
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
        shell.note(format!(
            "open a new {} to load the startup file changes",
            shell_kind.as_str()
        ));
    }
    Ok(())
}

/// Startup files of every shell are cleaned, installed or not: the shell may
/// have been removed since the block was written.
fn uninstall_hooks(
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
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::cli::test_support::text_shell;

    fn account(home: PathBuf) -> Account {
        Account {
            home,
            login_shell: PathBuf::from("/bin/bash"),
            data_home: None,
            config_home: None,
            owner: None,
        }
    }

    fn target(scope: InstallScope, root: Option<&Path>) -> InstallTarget {
        InstallTarget::new(
            scope,
            root.map(Path::to_path_buf),
            account(PathBuf::from("/home/ros")),
            Environment::default(),
        )
    }

    #[test]
    fn registration_scripts_call_the_completer_by_name() {
        for (shell, marker) in [
            (CompletionShell::Bash, "RBM_COMPLETE=\"bash\""),
            (CompletionShell::Zsh, "RBM_COMPLETE=\"zsh\""),
            (CompletionShell::Fish, "RBM_COMPLETE=fish"),
        ] {
            let script = generate_registration(shell).expect("registration script");
            assert!(
                script.contains(marker),
                "{shell:?} lacks {marker}:\n{script}"
            );
            // The stub must call back into `rbm` by name, never through a path.
            assert!(
                script.contains("\"rbm\" -- ") || script.contains(" rbm -- "),
                "{shell:?} must call rbm:\n{script}"
            );
            // Never bake the build machine's layout into a distributed file.
            assert!(
                !script.contains("/target/"),
                "{shell:?} leaked build path:\n{script}"
            );
        }
        assert!(
            generate_registration(CompletionShell::Zsh)
                .expect("zsh registration")
                .starts_with("#compdef rbm")
        );
    }

    #[test]
    fn system_files_use_one_layout_on_every_platform() {
        let target = target(InstallScope::System, None);
        for (shell, expected) in [
            (
                CompletionShell::Bash,
                "/usr/local/share/bash-completion/completions/rbm",
            ),
            (
                CompletionShell::Zsh,
                "/usr/local/share/zsh/site-functions/_rbm",
            ),
            (CompletionShell::Fish, "/etc/fish/completions/rbm.fish"),
        ] {
            assert_eq!(
                PathBuf::from(expected),
                target.completion_path(shell),
                "{shell:?}"
            );
        }
    }

    #[test]
    fn user_files_follow_the_xdg_directories() {
        let target = target(InstallScope::User, None);
        for (shell, expected) in [
            (
                CompletionShell::Bash,
                "/home/ros/.local/share/bash-completion/completions/rbm",
            ),
            (
                CompletionShell::Zsh,
                "/home/ros/.local/share/zsh/site-functions/_rbm",
            ),
            (
                CompletionShell::Fish,
                "/home/ros/.config/fish/completions/rbm.fish",
            ),
        ] {
            assert_eq!(
                PathBuf::from(expected),
                target.completion_path(shell),
                "{shell:?}"
            );
        }
    }

    #[test]
    fn user_hooks_put_the_binary_on_path_and_the_completion_on_fpath() {
        let target = target(InstallScope::User, None);
        for shell in [CompletionShell::Bash, CompletionShell::Fish] {
            assert_eq!(vec!["PATH"], effects(&target.hooks(shell)), "{shell:?}");
        }
        assert_eq!(
            vec!["PATH", "fpath"],
            effects(&target.hooks(CompletionShell::Zsh))
        );
    }

    fn effects(hooks: &[Hook]) -> Vec<&str> {
        hooks.iter().map(|hook| hook.effect).collect()
    }

    #[test]
    fn system_hooks_are_only_needed_when_zsh_does_not_look_in_site_functions() {
        // Stock zsh everywhere, and a machine without zsh: nothing to configure.
        for shell in CompletionShell::ALL {
            assert!(
                target(InstallScope::System, None).hooks(shell).is_empty(),
                "{shell:?}"
            );
        }

        // Homebrew's zsh is built with its own site directory.
        let homebrew = Environment {
            zsh_fpath: Some(vec![PathBuf::from(
                "/opt/homebrew/share/zsh/site-functions",
            )]),
            ..Environment::default()
        };
        let target = InstallTarget::new(
            InstallScope::System,
            None,
            account(PathBuf::from("/home/ros")),
            homebrew,
        );
        assert!(target.hooks(CompletionShell::Bash).is_empty());
        assert!(target.hooks(CompletionShell::Fish).is_empty());
        let hook = &target.hooks(CompletionShell::Zsh)[0];
        assert_eq!("fpath", hook.effect);
        assert!(
            hook.code
                .starts_with("case \" $fpath \" in *\" /usr/local/share/zsh/site-functions \"*"),
            "{}",
            hook.code
        );
    }

    #[test]
    fn staged_system_install_and_uninstall_round_trip() {
        let stage = TempDir::new().unwrap();
        let target = target(InstallScope::System, Some(stage.path()));
        let (shell, human) = text_shell();

        install(&target, CompletionShell::Bash, false, &shell).unwrap();
        let expected = stage
            .path()
            .join("usr/local/share/bash-completion/completions/rbm");
        let script = fs::read_to_string(&expected).unwrap();
        assert!(script.contains("RBM_COMPLETE=\"bash\""));
        assert!(human.text().contains("Installed bash completion"));
        assert!(
            !human.text().contains("note:"),
            "a staged file activates nothing, so there is no advice:\n{}",
            human.text()
        );

        uninstall(&target, CompletionShell::Bash, &shell).unwrap();
        assert!(!expected.exists());
    }

    #[test]
    fn staged_user_install_never_touches_startup_files() {
        let stage = TempDir::new().unwrap();
        let target = target(InstallScope::User, Some(stage.path()));
        let (shell, human) = text_shell();

        install(&target, CompletionShell::Zsh, false, &shell).unwrap();
        assert_eq!(
            None,
            target.completion_owner(),
            "a staged tree is nobody's home"
        );
        assert!(
            stage
                .path()
                .join("home/ros/.local/share/zsh/site-functions/_rbm")
                .is_file()
        );

        // Startup files are only ever edited in place, so staging reports nothing about them.
        install_hooks(&target, &[CompletionShell::Zsh], &shell).unwrap();
        assert!(hook_shells(&target, &[CompletionShell::Zsh], false).is_empty());
        uninstall_hooks(&target, &[], &shell).unwrap();
        let text = human.text();
        assert!(
            !text.contains("Updated") && !text.contains("Removed"),
            "staging must leave startup files alone:\n{text}"
        );

        uninstall(&target, CompletionShell::Zsh, &shell).unwrap();
        assert!(
            !stage
                .path()
                .join("home/ros/.local/share/zsh/site-functions/_rbm")
                .exists()
        );
    }

    #[test]
    fn uninstall_reports_missing_files_without_failing() {
        let stage = TempDir::new().unwrap();
        let target = target(InstallScope::System, Some(stage.path()));
        let (shell, human) = text_shell();
        uninstall(&target, CompletionShell::Fish, &shell).unwrap();
        assert_eq!(
            "     Skipped fish completion is not installed\n",
            human.text()
        );
    }

    #[test]
    fn hooks_are_written_once_and_removed_with_the_install() {
        let home = TempDir::new().unwrap();
        let target = InstallTarget::new(
            InstallScope::User,
            None,
            account(home.path().to_path_buf()),
            Environment::default(),
        );
        let (shell, human) = text_shell();
        let selected = CompletionShell::ALL.to_vec();
        assert_eq!(selected, hook_shells(&target, &selected, false));

        install_hooks(&target, &selected, &shell).unwrap();
        for file in [".zshenv", ".bashrc", ".profile", ".config/fish/config.fish"] {
            let text = fs::read_to_string(home.path().join(file)).unwrap();
            assert!(text.contains(startup::BLOCK_BEGIN), "{file}:\n{text}");
            assert!(text.contains("PATH"), "{file}:\n{text}");
        }
        assert!(
            human.text().contains(&format!(
                "Updated {} (zsh: PATH, fpath)",
                home.path().join(".zshenv").display()
            )),
            "{}",
            human.text()
        );
        let updated = human
            .text()
            .lines()
            .filter(|line| line.contains("Updated"))
            .count();
        assert_eq!(4, updated);

        // Running the install again changes nothing and says nothing about it.
        human.clear();
        install_hooks(&target, &selected, &shell).unwrap();
        assert!(
            !human.text().contains("Updated"),
            "a second run must be silent:\n{}",
            human.text()
        );

        uninstall_hooks(&target, &selected, &shell).unwrap();
        for file in [".zshenv", ".bashrc", ".profile", ".config/fish/config.fish"] {
            assert!(
                !home.path().join(file).exists(),
                "{file} only held the rbm block and should be gone"
            );
        }
    }

    #[test]
    fn hooks_follow_the_installed_shells_and_skip_what_needs_none() {
        let environment = Environment {
            installed: vec![CompletionShell::Fish],
            ..Environment::default()
        };
        let user = InstallTarget::new(
            InstallScope::User,
            None,
            account(PathBuf::from("/home/ros")),
            environment,
        );
        assert_eq!(vec![CompletionShell::Fish], hook_shells(&user, &[], false));
        assert_eq!(
            vec![CompletionShell::Zsh],
            hook_shells(&user, &[CompletionShell::Zsh], false)
        );
        // A system install on a stock machine needs no hook for any shell.
        let system = target(InstallScope::System, None);
        assert!(hook_shells(&system, &CompletionShell::ALL, false).is_empty());
        // Never on request, and never in a staged tree.
        assert!(hook_shells(&user, &[CompletionShell::Zsh], true).is_empty());
        let staged = target(InstallScope::User, Some(Path::new("/tmp/stage")));
        assert!(hook_shells(&staged, &[], false).is_empty());
    }

    #[test]
    fn a_file_outside_every_default_search_path_is_reported_when_no_hook_follows() {
        let (shell, human) = text_shell();
        let with_zsh = Environment {
            installed: vec![CompletionShell::Zsh],
            ..Environment::default()
        };
        let user = InstallTarget::new(
            InstallScope::User,
            None,
            account(PathBuf::from("/home/ros")),
            with_zsh,
        );

        // The user's zsh directory is on no default fpath. With the hook written
        // for it, the hook's own report is the only advice needed.
        activation_hint(&user, CompletionShell::Zsh, true, &shell);
        assert!(human.text().is_empty(), "{}", human.text());

        // zsh is installed but was not among the configured shells.
        activation_hint(&user, CompletionShell::Zsh, false, &shell);
        assert!(
            human
                .text()
                .contains("rerun with `--shell zsh` to add a startup-file hook"),
            "{}",
            human.text()
        );

        // Without zsh on the machine the file is ready, and only the hook is pending.
        human.clear();
        let without_zsh = target(InstallScope::User, None);
        activation_hint(&without_zsh, CompletionShell::Zsh, false, &shell);
        assert!(
            human.text().contains("zsh is not installed here"),
            "{}",
            human.text()
        );

        // A file on a default search path just needs a new session, as long as
        // the shell is there; for a shell that is missing there is nothing to advise.
        human.clear();
        let system = target(InstallScope::System, None);
        for shell_kind in [CompletionShell::Zsh, CompletionShell::Fish] {
            activation_hint(&system, shell_kind, false, &shell);
        }
        assert!(human.text().is_empty(), "{}", human.text());

        let with_shells = InstallTarget::new(
            InstallScope::System,
            None,
            account(PathBuf::from("/home/ros")),
            Environment {
                installed: CompletionShell::ALL.to_vec(),
                ..Environment::default()
            },
        );
        for shell_kind in [CompletionShell::Zsh, CompletionShell::Fish] {
            activation_hint(&with_shells, shell_kind, false, &shell);
        }
        assert!(
            human
                .text()
                .contains("restart zsh to load the new completion file"),
            "{}",
            human.text()
        );
        assert!(
            human
                .text()
                .contains("restart fish to load the new completion file"),
            "{}",
            human.text()
        );
    }

    #[test]
    fn a_refused_system_write_explains_the_privilege_problem() {
        let denied = io::Error::new(io::ErrorKind::PermissionDenied, "denied");
        let message = |scope, root: Option<&Path>, error: io::Error| {
            let error = write_failure(&target(scope, root), Path::new("/x"), error);
            let (shell, human) = text_shell();
            error.render(&shell);
            human.text()
        };

        let system = message(InstallScope::System, None, denied);
        assert!(system.contains("requires root"), "{system}");
        assert!(system.contains("sudo"), "{system}");
        assert!(system.contains("--user"), "{system}");

        let read_only = message(
            InstallScope::System,
            None,
            io::Error::new(io::ErrorKind::ReadOnlyFilesystem, "erofs"),
        );
        assert!(read_only.contains("read-only"), "{read_only}");

        // Staged trees and user directories are ordinary I/O errors.
        let staged = message(
            InstallScope::System,
            Some(Path::new("/tmp/stage")),
            io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        );
        assert!(staged.contains("failed to write /x"), "{staged}");
        let user = message(
            InstallScope::User,
            None,
            io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        );
        assert!(user.contains("failed to write /x"), "{user}");
        assert!(!user.contains("sudo"), "{user}");
    }

    #[test]
    fn files_in_a_home_belong_to_the_user_but_system_files_to_root() {
        // Root acting for a user through sudo: everything in that user's home
        // is handed to them, including the startup files of any scope.
        let sudo = Account {
            home: PathBuf::from("/home/ros"),
            login_shell: PathBuf::from("/bin/bash"),
            data_home: None,
            config_home: None,
            owner: Some(startup::Owner {
                uid: 1000,
                gid: 1000,
            }),
        };
        let owner = Some(startup::Owner {
            uid: 1000,
            gid: 1000,
        });
        for scope in [InstallScope::User, InstallScope::System] {
            let target = InstallTarget::new(scope, None, sudo.clone(), Environment::default());
            assert_eq!(owner, target.home_owner(), "{scope:?}");
        }

        // The system layout is root's, whoever asked for the install.
        let system = InstallTarget::new(
            InstallScope::System,
            None,
            sudo.clone(),
            Environment::default(),
        );
        assert_eq!(None, system.completion_owner());
        let user = InstallTarget::new(InstallScope::User, None, sudo, Environment::default());
        assert_eq!(owner, user.completion_owner());

        // A plain user owns their own files already, and a staged tree is nobody's home.
        assert_eq!(None, target(InstallScope::User, None).completion_owner());
        assert_eq!(
            None,
            target(InstallScope::User, Some(Path::new("/tmp/stage"))).home_owner()
        );
    }

    #[test]
    fn explicit_scope_flags_win_over_the_effective_user() {
        assert_eq!(InstallScope::System, resolve_scope(true, false));
        assert_eq!(InstallScope::User, resolve_scope(false, true));
    }
}
