//! Running as root, and getting there. A command that changes the system is
//! run again through `sudo` when it was started from a terminal, so that the
//! password is asked for where the command was typed.

use std::ffi::OsStr;
use std::io::IsTerminal;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::error::{CliError, CliResult};
use super::shell::Shell;

/// Whether the process runs as root and may write the system directories.
pub fn is_root() -> bool {
    uzers::get_effective_uid() == 0
}

/// A command that needs root. As root it goes on. Otherwise, when rbm was
/// started from a terminal and there is `sudo`, the command runs again
/// through it with the same arguments, and this process does not come back:
/// `sudo` asks for the password, and runs it as root. In any other case
/// `refused` is the error.
pub fn require(shell: &Shell, refused: CliError) -> CliResult<()> {
    if is_root() {
        return Ok(());
    }
    // `sudo` was used already and this is still not root, as `sudo -u` leaves
    // it: asked again, it would only ask for another password. And without a
    // terminal there is nobody to ask.
    let asked = std::env::var_os("SUDO_USER").is_some_and(|user| !user.is_empty());
    if asked || !std::io::stdin().is_terminal() {
        return Err(refused);
    }
    let Some(sudo) = find("sudo") else {
        return Err(refused);
    };
    shell.note(format!(
        "{}: running it again through sudo",
        refused.message()
    ));
    let error = Command::new(sudo)
        .arg("--")
        .arg(executable()?)
        .args(std::env::args_os().skip(1))
        .exec();
    Err(CliError::from(
        anyhow::Error::new(error).context("could not run sudo"),
    ))
}

/// Where a program is on the `PATH`, when it is there.
pub fn find(program: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| on(&path, program))
}

/// Where a program is on a `PATH`, when it is there: the directories in
/// order, and a directory that is not absolute is skipped.
fn on(path: &OsStr, program: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(program))
        .find(|candidate| runnable(candidate))
}

/// This program by its absolute path: `sudo` looks programs up in a `PATH` of
/// its own, which may not have a directory of the user.
fn executable() -> CliResult<PathBuf> {
    std::env::current_exe().map_err(|error| {
        CliError::from(anyhow::Error::new(error).context("could not find the path of this program"))
    })
}

fn runnable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(path: &Path, mode: u32) {
        std::fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_program_is_found_on_the_path_where_it_can_be_run() {
        let directory = tempfile::tempdir().unwrap();
        program(&directory.path().join("systemctl"), 0o755);
        program(&directory.path().join("sudo"), 0o644);
        let path = std::env::join_paths([
            directory.path(),
            Path::new("/a/directory/that/is/not/there"),
            Path::new("relative"),
        ])
        .unwrap();
        assert_eq!(
            on(&path, "systemctl"),
            Some(directory.path().join("systemctl"))
        );
        assert_eq!(on(&path, "sudo"), None, "a file nobody may run");
        assert_eq!(on(&path, "systemd"), None);
        assert_eq!(on(OsStr::new(""), "systemctl"), None, "without a PATH");
    }
}
