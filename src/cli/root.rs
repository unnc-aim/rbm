//! Running as root, and getting there. A command that changes the system is
//! run again through `sudo` when it was started from a terminal, so that
//! `sudo` asks for the password where the command was typed.

use std::ffi::{OsStr, OsString};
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
/// a note says that root is needed, then `sudo` asks for the password, and
/// runs it as root. It asks on the controlling terminal, or on standard
/// input when that is a terminal and there is no controlling one; with
/// `SUDO_ASKPASS` set, that program asks instead, a terminal or not. In any
/// other case `refused` is the error, which says what needs root.
pub fn require(shell: &Shell, refused: CliError) -> CliResult<()> {
    elevate(shell, refused, &["needs root, elevating"], [])
}

/// [`require`], saying `notes` before `sudo` asks, in place of its one line:
/// what root is needed for, and how the password is spared for good.
pub fn require_saying(shell: &Shell, refused: CliError, notes: &[&str]) -> CliResult<()> {
    elevate(shell, refused, notes, [])
}

/// [`require`], with arguments for the run as root beyond those of this one:
/// for what the environment of this process holds and `sudo` hands on to
/// nothing.
pub fn require_with(
    shell: &Shell,
    refused: CliError,
    arguments: impl IntoIterator<Item = OsString>,
) -> CliResult<()> {
    elevate(shell, refused, &["needs root, elevating"], arguments)
}

/// A step of a command that needs root while the rest of it must run as this
/// user, as stopping the services before a build: `rbm` runs as root through
/// `sudo` with `arguments`, which name what it is to do, and this process
/// waits for it and passes its exit status on. The password is asked for as by
/// [`require`]; where it cannot be, `refused` is the error.
pub fn through(
    shell: &Shell,
    refused: CliError,
    notes: &[&str],
    arguments: impl IntoIterator<Item = OsString>,
) -> CliResult<()> {
    // `sudo` was used already and this is still not root, as `sudo -u` leaves
    // it: asked again, it would only ask for another password.
    let asked = std::env::var_os("SUDO_USER").is_some_and(|user| !user.is_empty());
    let channel = if asked { None } else { Channel::here() };
    let Some((sudo, channel)) = find("sudo").zip(channel) else {
        return Err(refused);
    };
    for note in notes {
        shell.note(note);
    }
    let status = Command::new(sudo)
        .args(channel.options())
        .arg("--")
        .arg(executable()?)
        .args(arguments)
        .status()
        .map_err(|error| CliError::from(anyhow::Error::new(error).context("could not run sudo")))?;
    let code = status.code().unwrap_or(1);
    if code == 0 {
        Ok(())
    } else {
        Err(CliError::reported(code))
    }
}

/// How the password of a command is spared for good: the line that says to
/// join `group`, for this user where the account database has them outside
/// of it. `None` for a member, who is asked for another reason, as a login
/// that was opened before they joined: the line would be wrong there.
pub fn spared_by_group(group: &str) -> Option<String> {
    let user = uzers::get_user_by_uid(uzers::get_effective_uid())?;
    (!in_group(&user, group)).then(|| {
        format!(
            "`sudo usermod -aG {group} {}` spares this password from the next login on",
            user.name().to_string_lossy()
        )
    })
}

/// Whether `user` is in `group`, as the account database has it: the groups
/// of a new login, not those of this process, which are those of the login
/// that started it.
fn in_group(user: &uzers::User, group: &str) -> bool {
    let Some(gid) = uzers::get_group_by_name(group).map(|group| group.gid()) else {
        return false;
    };
    let Ok(name) = std::ffi::CString::new(user.name().as_encoded_bytes()) else {
        return false;
    };
    // As many groups as a new login gives the user; the first call only counts them.
    let mut groups = vec![user.primary_group_id(); 1];
    let mut count = groups.len() as libc::c_int;
    // SAFETY: the name is read up to its end, and the array is written up to `count`, which says its room.
    if unsafe {
        libc::getgrouplist(
            name.as_ptr(),
            user.primary_group_id(),
            groups.as_mut_ptr(),
            &mut count,
        )
    } == -1
    {
        groups = vec![user.primary_group_id(); count.max(0) as usize];
        // SAFETY: as above, with the array as long as the count asked for.
        if unsafe {
            libc::getgrouplist(
                name.as_ptr(),
                user.primary_group_id(),
                groups.as_mut_ptr(),
                &mut count,
            )
        } == -1
        {
            return false;
        }
    }
    groups[..count.max(0) as usize].contains(&gid)
}

fn elevate(
    shell: &Shell,
    refused: CliError,
    notes: &[&str],
    arguments: impl IntoIterator<Item = OsString>,
) -> CliResult<()> {
    if is_root() {
        return Ok(());
    }
    // `sudo` was used already and this is still not root, as `sudo -u` leaves
    // it: asked again, it would only ask for another password.
    let asked = std::env::var_os("SUDO_USER").is_some_and(|user| !user.is_empty());
    let channel = if asked { None } else { Channel::here() };
    let Some((sudo, channel)) = find("sudo").zip(channel) else {
        return Err(refused);
    };
    // The same few words for every command: what needs root, and why, is
    // said by `refused`, where the password cannot be asked for.
    for note in notes {
        shell.note(note);
    }
    let error = Command::new(sudo)
        .args(channel.options())
        .arg("--")
        .arg(executable()?)
        .args(std::env::args_os().skip(1))
        .args(arguments)
        .exec();
    Err(CliError::from(
        anyhow::Error::new(error).context("could not run sudo"),
    ))
}

/// Where `sudo` asks for the password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    /// On the controlling terminal.
    Terminal,
    /// On standard input, a terminal that is not the controlling one: there
    /// `sudo` reads the password only when told to.
    StandardInput,
    /// By the program `SUDO_ASKPASS` names, which `sudo` uses only when told to.
    AskPass,
}

impl Channel {
    /// Where the password can be asked for, given whether there is a
    /// controlling terminal, whether standard input is a terminal, and
    /// whether a program is named to ask with. Without any of them, `None`.
    fn between(terminal: bool, input: bool, askpass: bool) -> Option<Self> {
        if input {
            Some(if terminal {
                Self::Terminal
            } else {
                Self::StandardInput
            })
        } else if askpass {
            Some(Self::AskPass)
        } else {
            None
        }
    }

    /// In this process.
    fn here() -> Option<Self> {
        Self::between(
            controlling_terminal(),
            std::io::stdin().is_terminal(),
            std::env::var_os("SUDO_ASKPASS").is_some_and(|program| !program.is_empty()),
        )
    }

    /// What makes `sudo` ask there.
    fn options(self) -> &'static [&'static str] {
        match self {
            Self::Terminal => &[],
            Self::StandardInput => &["--stdin"],
            Self::AskPass => &["--askpass"],
        }
    }
}

/// Whether the process has a controlling terminal: the one `sudo` opens as
/// `/dev/tty` to ask on, and what there is to open fails without one.
fn controlling_terminal() -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .is_ok()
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

    #[test]
    fn the_password_is_asked_where_there_is_one_to_ask_on() {
        use Channel::{AskPass, StandardInput, Terminal};

        // A terminal on standard input: the controlling one when there is
        // one, standard input itself otherwise, as `sudo` reads it only when
        // told to.
        assert_eq!(Some(Terminal), Channel::between(true, true, false));
        assert_eq!(Some(Terminal), Channel::between(true, true, true));
        assert_eq!(Some(StandardInput), Channel::between(false, true, false));
        // Without one, by the program that is named to ask, and by nothing.
        assert_eq!(Some(AskPass), Channel::between(true, false, true));
        assert_eq!(Some(AskPass), Channel::between(false, false, true));
        assert_eq!(None, Channel::between(true, false, false));
        assert_eq!(None, Channel::between(false, false, false));

        assert!(Terminal.options().is_empty());
        assert_eq!(["--stdin"], StandardInput.options());
        assert_eq!(["--askpass"], AskPass.options());
    }

    /// The user of this process, and its primary group by name: a group the
    /// user is in on any machine, and the only one that is sure to be.
    fn me() -> (uzers::User, String) {
        let user = uzers::get_user_by_uid(uzers::get_effective_uid()).expect("this user is known");
        let group = uzers::get_group_by_gid(user.primary_group_id()).expect("its primary group");
        let name = group.name().to_string_lossy().into_owned();
        (user, name)
    }

    #[test]
    fn a_user_is_in_a_group_as_a_new_login_would_have_it() {
        let (user, primary) = me();
        assert!(in_group(&user, &primary), "the primary group, {primary}");
        // A group that is not there has nobody in it.
        assert!(!in_group(&user, "no-group-of-rbm"));
        // root, by the same account database.
        let root = uzers::get_user_by_uid(0).expect("root is known");
        let root_group = uzers::get_group_by_gid(root.primary_group_id()).expect("root's group");
        assert!(in_group(&root, &root_group.name().to_string_lossy()));
        assert!(!in_group(&root, "no-group-of-rbm"));
    }

    #[test]
    fn the_line_that_spares_the_password_is_said_to_who_is_outside_the_group() {
        let (user, primary) = me();
        let name = user.name().to_string_lossy().into_owned();
        // A member is told nothing: asked for all the same, the reason is another one.
        assert_eq!(None, spared_by_group(&primary));
        // Outside the group: the command, in the words of a note.
        let told = spared_by_group("no-group-of-rbm").expect("a line for the one outside");
        assert_eq!(
            format!(
                "`sudo usermod -aG no-group-of-rbm {name}` spares this password from the next login on"
            ),
            told
        );
        // The journal's group, as the journal asks for it: this user is in it or is not, and the line follows.
        assert_eq!(
            !in_group(&user, "systemd-journal"),
            spared_by_group("systemd-journal").is_some()
        );
    }
}
