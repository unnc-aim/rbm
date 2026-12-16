//! Embedded, dynamic shell completion.
//!
//! `rbm` is its own completion engine. Each installed shell script is a small
//! registration stub that calls back into the binary with
//! `RBM_COMPLETE=<shell> rbm -- <words>`, so new subcommands, flags, and future
//! dynamic value completers (such as service names read from the workspace
//! configuration) take effect without regenerating any file.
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

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use clap_complete::env::{CompleteEnv, Shells};

use super::args::{self, CompletionShell, CompletionsCommand};
use super::error::{CliError, CliResult};
use super::shell::{Shell, StatusStyle};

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
    System,
    User,
}

/// Where completion files are written.
#[derive(Debug, Clone)]
struct InstallTarget {
    scope: InstallScope,
    /// Staging root prepended to system paths (DESTDIR-style packaging).
    root: Option<PathBuf>,
}

impl InstallTarget {
    fn new(scope: InstallScope, root: Option<PathBuf>) -> Self {
        Self { scope, root }
    }

    fn path(&self, shell: CompletionShell) -> CliResult<PathBuf> {
        let path = completion_path(self.scope, shell)?;
        let Some(root) = &self.root else {
            return Ok(path);
        };
        Ok(root.join(path.strip_prefix("/").unwrap_or(path.as_path())))
    }

    fn directory(&self, shell: CompletionShell) -> CliResult<PathBuf> {
        let file = self.path(shell)?;
        Ok(file.parent().map_or_else(PathBuf::new, Path::to_path_buf))
    }

    // Privilege is only required when writing straight into the system directories.
    fn require_privilege(&self, is_root: bool) -> CliResult<()> {
        if self.scope == InstallScope::System && self.root.is_none() && !is_root {
            return Err(CliError::failure(
                "installing system-wide completions requires root; rerun with sudo",
            ));
        }
        Ok(())
    }
}

pub fn run(command: &CompletionsCommand, shell: &Shell) -> CliResult {
    match command {
        CompletionsCommand::Generate {
            shell: target_shell,
        } => {
            shell.result_raw(&generate_registration(*target_shell)?);
        }
        CompletionsCommand::Install {
            shell: target_shell,
            system,
            user,
            root,
        } => {
            let target = InstallTarget::new(resolve_scope(*system, *user), root.clone());
            target.require_privilege(running_as_root())?;
            for shell_kind in target_shells(*target_shell) {
                install(&target, shell_kind, shell)?;
            }
        }
        CompletionsCommand::Uninstall {
            shell: target_shell,
            system,
            user,
            root,
        } => {
            let target = InstallTarget::new(resolve_scope(*system, *user), root.clone());
            target.require_privilege(running_as_root())?;
            for shell_kind in target_shells(*target_shell) {
                uninstall(&target, shell_kind, shell)?;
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

fn target_shells(selected: Option<CompletionShell>) -> Vec<CompletionShell> {
    match selected {
        Some(shell) => vec![shell],
        None => CompletionShell::ALL.to_vec(),
    }
}

fn resolve_scope(system: bool, user: bool) -> InstallScope {
    if system {
        return InstallScope::System;
    }
    if user {
        return InstallScope::User;
    }
    if running_as_root() {
        InstallScope::System
    } else {
        InstallScope::User
    }
}

fn running_as_root() -> bool {
    #[cfg(target_os = "linux")]
    {
        // The effective uid is the second column of the "Uid:" line.
        fs::read_to_string("/proc/self/status").is_ok_and(|status| {
            status.lines().any(|line| {
                line.strip_prefix("Uid:")
                    .is_some_and(|rest| rest.split_whitespace().nth(1) == Some("0"))
            })
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

fn install(target: &InstallTarget, shell_kind: CompletionShell, shell: &Shell) -> CliResult {
    let destination = target.path(shell_kind)?;
    let script = generate_registration(shell_kind)?;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!("failed to create completion directory {}", parent.display())
        })?;
    }
    fs::write(&destination, script)
        .with_context(|| format!("failed to write {}", destination.display()))?;
    shell.status(
        "Installed",
        format!(
            "{} completion {}",
            shell_kind.as_str(),
            destination.display()
        ),
    );
    activation_hint(target, shell_kind, shell);
    Ok(())
}

fn uninstall(target: &InstallTarget, shell_kind: CompletionShell, shell: &Shell) -> CliResult {
    let destination = target.path(shell_kind)?;
    if !destination.exists() {
        shell.status_with_style(
            "Skipped",
            format!("{} completion is not installed", shell_kind.as_str()),
            StatusStyle::Muted,
        );
        return Ok(());
    }
    fs::remove_file(&destination)
        .with_context(|| format!("failed to remove {}", destination.display()))?;
    shell.status("Removed", format!("{} completion", shell_kind.as_str()));
    Ok(())
}

fn activation_hint(target: &InstallTarget, shell_kind: CompletionShell, shell: &Shell) {
    match (target.scope, shell_kind) {
        // bash-completion loads a new file on the next Tab, so nothing else is needed.
        (_, CompletionShell::Bash) => {}
        (InstallScope::User, CompletionShell::Zsh) => {
            let Ok(directory) = target.directory(shell_kind) else {
                return;
            };
            shell.help(format!(
                "add {} to `fpath` before `compinit` in ~/.zshrc, then restart zsh",
                directory.display()
            ));
        }
        _ => shell.help(format!(
            "restart {} to load the new completion file",
            shell_kind.as_str()
        )),
    }
}

/// Standard autoload location for `scope` and `shell`.
///
/// Every directory is searched automatically by its shell, so a system-wide
/// install needs no startup file edits:
///
/// - bash loads `/usr/share/bash-completion/completions/<name>` on first use
/// - fish loads `vendor_completions.d` at startup
/// - zsh loads `site-functions` / `vendor-completions` through the default `$fpath`
pub fn completion_path(scope: InstallScope, shell: CompletionShell) -> CliResult<PathBuf> {
    if scope == InstallScope::System {
        return Ok(match shell {
            CompletionShell::Bash => PathBuf::from("/usr/share/bash-completion/completions/rbm"),
            CompletionShell::Zsh => system_zsh_directory().join("_rbm"),
            CompletionShell::Fish => PathBuf::from("/usr/share/fish/vendor_completions.d/rbm.fish"),
        });
    }

    let user_data = || {
        dirs::data_local_dir().ok_or_else(|| {
            CliError::failure("could not resolve the user data directory (XDG_DATA_HOME or HOME)")
        })
    };
    Ok(match shell {
        CompletionShell::Bash => user_data()?.join("bash-completion/completions/rbm"),
        CompletionShell::Zsh => user_data()?.join("zsh/site-functions/_rbm"),
        CompletionShell::Fish => dirs::config_dir()
            .ok_or_else(|| {
                CliError::failure(
                    "could not resolve the user config directory (XDG_CONFIG_HOME or HOME)",
                )
            })?
            .join("fish/completions/rbm.fish"),
    })
}

/// Debian-family distributions put `/usr/share/zsh/vendor-completions` on the
/// default `$fpath`; other distributions use zsh's own site directory.
fn system_zsh_directory() -> &'static Path {
    if is_debian_family() {
        Path::new("/usr/share/zsh/vendor-completions")
    } else {
        Path::new("/usr/share/zsh/site-functions")
    }
}

fn is_debian_family() -> bool {
    fs::read_to_string("/etc/os-release")
        .map(|content| is_debian_family_release(&content))
        .unwrap_or(false)
}

fn is_debian_family_release(os_release: &str) -> bool {
    os_release
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| matches!(*key, "ID" | "ID_LIKE"))
        .flat_map(|(_, value)| value.trim_matches('"').split_whitespace())
        .any(|id| id == "debian")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::cli::test_support::text_shell;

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
    fn system_paths_follow_distribution_conventions() {
        assert_eq!(
            PathBuf::from("/usr/share/bash-completion/completions/rbm"),
            completion_path(InstallScope::System, CompletionShell::Bash).unwrap()
        );
        assert_eq!(
            PathBuf::from("/usr/share/fish/vendor_completions.d/rbm.fish"),
            completion_path(InstallScope::System, CompletionShell::Fish).unwrap()
        );
        let zsh = completion_path(InstallScope::System, CompletionShell::Zsh).unwrap();
        assert!(
            zsh == Path::new("/usr/share/zsh/vendor-completions/_rbm")
                || zsh == Path::new("/usr/share/zsh/site-functions/_rbm"),
            "unexpected zsh path {zsh:?}"
        );
        assert!(zsh.file_name().is_some_and(|name| name == "_rbm"));
    }

    #[test]
    fn user_paths_follow_xdg_conventions() {
        for (shell, expected) in [
            (CompletionShell::Bash, "bash-completion/completions/rbm"),
            (CompletionShell::Zsh, "zsh/site-functions/_rbm"),
            (CompletionShell::Fish, "fish/completions/rbm.fish"),
        ] {
            let path = completion_path(InstallScope::User, shell).unwrap();
            assert!(path.is_absolute(), "{} must be absolute", path.display());
            assert!(
                path.ends_with(expected),
                "{} must end with {expected}",
                path.display()
            );
        }
    }

    #[test]
    fn debian_family_is_detected_from_id_and_id_like() {
        // Ubuntu, like every Debian derivative, declares the parent in ID_LIKE.
        assert!(is_debian_family_release("ID=ubuntu\nID_LIKE=debian\n"));
        assert!(is_debian_family_release(
            "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"
        ));
        assert!(is_debian_family_release("ID=debian\nVERSION_ID=\"12\"\n"));
        assert!(!is_debian_family_release("ID=arch\n"));
        assert!(!is_debian_family_release(
            "ID=fedora\nID_LIKE=\"rhel fedora\"\n"
        ));
        assert!(!is_debian_family_release(
            "ID=raspbian\nPRETTY_NAME=\"Debian GNU/Linux\"\n"
        ));
    }

    #[test]
    fn staged_system_install_and_uninstall_round_trip() {
        let stage = TempDir::new().unwrap();
        let target = InstallTarget::new(InstallScope::System, Some(stage.path().to_path_buf()));
        let (shell, human) = text_shell();

        install(&target, CompletionShell::Bash, &shell).unwrap();
        let expected = stage
            .path()
            .join("usr/share/bash-completion/completions/rbm");
        let script = fs::read_to_string(&expected).unwrap();
        assert!(script.contains("RBM_COMPLETE=\"bash\""));
        assert!(human.text().contains("Installed bash completion"));
        assert!(
            !human.text().contains("help:"),
            "bash needs no activation hint"
        );

        uninstall(&target, CompletionShell::Bash, &shell).unwrap();
        assert!(!expected.exists());
    }

    #[test]
    fn user_zsh_install_points_at_the_fpath_directory() {
        // Stage under a temporary root so the test never writes into the real home.
        let stage = TempDir::new().unwrap();
        let target = InstallTarget::new(InstallScope::User, Some(stage.path().to_path_buf()));
        let (shell, human) = text_shell();
        install(&target, CompletionShell::Zsh, &shell).unwrap();

        let directory = target.directory(CompletionShell::Zsh).unwrap();
        assert!(directory.starts_with(stage.path()));
        assert!(
            human
                .text()
                .contains(&format!("help: add {} to `fpath`", directory.display())),
            "hint was missing from:\n{}",
            human.text()
        );
    }

    #[test]
    fn uninstall_reports_missing_files_without_failing() {
        let stage = TempDir::new().unwrap();
        let target = InstallTarget::new(InstallScope::System, Some(stage.path().to_path_buf()));
        let (shell, human) = text_shell();
        uninstall(&target, CompletionShell::Fish, &shell).unwrap();
        assert_eq!(
            "     Skipped fish completion is not installed\n",
            human.text()
        );
    }

    #[test]
    fn system_scope_needs_root_unless_staged() {
        let unstaged = InstallTarget::new(InstallScope::System, None);
        assert!(unstaged.require_privilege(false).is_err());
        assert!(unstaged.require_privilege(true).is_ok());

        let staged = InstallTarget::new(InstallScope::System, Some(PathBuf::from("/tmp/stage")));
        assert!(staged.require_privilege(false).is_ok());

        let user = InstallTarget::new(InstallScope::User, None);
        assert!(user.require_privilege(false).is_ok());
    }

    #[test]
    fn explicit_scope_flags_win_over_the_effective_user() {
        assert_eq!(InstallScope::System, resolve_scope(true, false));
        assert_eq!(InstallScope::User, resolve_scope(false, true));
    }
}
