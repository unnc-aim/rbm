//! Embedded, dynamic shell completion.
//!
//! `rbm` is its own completion engine. Each installed shell script is a small
//! registration stub that calls back into the binary with
//! `RBM_COMPLETE=<shell> rbm -- <words>`, so new subcommands, flags and values
//! take effect without regenerating any file: the services of the nearest
//! `rbm.toml` among them, matched loosely and ranked best first.
//!
//! - [`engine`] answers a request, as [`engine::values`] reads the workspace
//!   and [`engine::matching`] ranks what was typed.
//! - [`engine::scripts`] holds what the shells load.
//! - [`install`] puts those files where each shell looks, which
//!   [`install::paths`] knows, and adds the startup-file hook some shells need,
//!   which [`install::startup`] writes. Both work the same on Linux
//!   distributions and on macOS.
//! - [`run`] is `rbm set completion`: print the script of a shell, or install
//!   and remove the files.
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

pub(crate) mod engine;
mod install;

pub(crate) use engine::values::package_completer;
pub(crate) use engine::values::service_completer;
pub(crate) use engine::values::submodule_completer;
pub use engine::{config_file_completer, directory_completer, handle_complete_env};
pub(crate) use install::paths::Environment;
pub(crate) use install::startup::{Account, current_account, fish_config_file};

use super::args::{CompletionCommand, CompletionShell};
use super::error::CliResult;
use super::shell::Shell;

/// Whether the completion of `shell` is in place already, in the files of
/// this user or in those of the machine: there for the wizard of `rbm set`.
pub(crate) fn in_place(shell: CompletionShell) -> bool {
    install::in_place(install::resolve_scope(false, true), shell)
        || install::in_place(install::resolve_scope(true, false), shell)
}

/// Install the completion of `shells` for this user, or with `global` for
/// the machine.
pub(crate) fn install_for(
    global: bool,
    shells: &[CompletionShell],
    shell: &Shell,
) -> CliResult<()> {
    install::install_command(
        install::resolve_scope(global, !global),
        None,
        shells,
        false,
        shell,
    )
}

/// Take the completion of `shells` out again, for this user or for the machine.
pub(crate) fn uninstall_for(
    global: bool,
    shells: &[CompletionShell],
    shell: &Shell,
) -> CliResult<()> {
    install::uninstall_command(
        install::resolve_scope(global, !global),
        None,
        shells,
        false,
        shell,
    )
}

pub fn run(command: &CompletionCommand, shell: &Shell) -> CliResult<()> {
    match command {
        CompletionCommand::Generate { shell: target } => {
            shell.result_raw(&engine::scripts::generate_registration(*target)?);
            Ok(())
        }
        CompletionCommand::Install {
            shell: shells,
            global,
            user,
            no_rc,
            root,
        } => install::install_command(
            install::resolve_scope(*global, *user),
            root.clone(),
            shells,
            *no_rc,
            shell,
        ),
        CompletionCommand::Uninstall {
            shell: shells,
            global,
            user,
            no_rc,
            root,
        } => install::uninstall_command(
            install::resolve_scope(*global, *user),
            root.clone(),
            shells,
            *no_rc,
            shell,
        ),
    }
}
