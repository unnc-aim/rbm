//! Managed blocks in shell startup files.
//!
//! `rbm` owns exactly one delimited block in every startup file it touches:
//!
//! ```sh
//! # >>> rbm >>>
//! # Add the rbm binary to PATH.
//! case ":$PATH:" in *":$HOME/.local/bin:"*) ;; *) export PATH="$HOME/.local/bin:$PATH" ;; esac
//! # <<< rbm <<<
//! ```
//!
//! Everything around the block belongs to the user and is left as it is:
//! reinstalling replaces the block in place, uninstalling removes it and deletes
//! the file when nothing of the user's is left. The shell code is idempotent, so
//! a block may run again on every shell start.
//!
//! All of this is plain text handling in Rust, so the installer needs no
//! `sed -i`, `stat -c`, or `getent`, which behave differently or are missing
//! on macOS.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use uzers::os::unix::UserExt;

use super::paths::xdg_directory;
use crate::cli::args::CompletionShell;

pub const BLOCK_BEGIN: &str = "# >>> rbm >>>";
pub const BLOCK_END: &str = "# <<< rbm <<<";

/// The user an installation belongs to, and how files written for them must look.
#[derive(Debug, Clone)]
pub struct Account {
    pub home: PathBuf,
    /// The shell the user logs into. It is the one that has to be asked what it
    /// searches, and the first whose startup files are configured.
    pub login_shell: PathBuf,
    /// `XDG_DATA_HOME` and `XDG_CONFIG_HOME` when they name absolute directories.
    /// They come from the environment of the current process, so they are
    /// unknown when root installs for another user.
    pub data_home: Option<PathBuf>,
    pub config_home: Option<PathBuf>,
    /// Set when root writes on behalf of the user: the files must end up owned
    /// by them, or their shell refuses to load them (zsh's `compinit` warns
    /// about completion files owned by someone else).
    pub owner: Option<Owner>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Owner {
    pub uid: u32,
    pub gid: u32,
}

/// The user to install for: whoever ran `sudo` when root is acting for them,
/// and the current user otherwise.
pub fn current_account() -> anyhow::Result<Account> {
    if uzers::get_effective_uid() == 0 {
        // sudo records the user who asked for root in SUDO_USER.
        let requested =
            std::env::var_os("SUDO_USER").and_then(|name| uzers::get_user_by_name(&name));
        if let Some(user) = requested.filter(|user| user.uid() != 0) {
            let home = PathBuf::from(user.home_dir());
            if !home.is_absolute() {
                anyhow::bail!(
                    "could not find the home directory of {}",
                    user.name().to_string_lossy()
                );
            }
            return Ok(Account {
                home,
                // sudo resets the environment, so the shell comes from the
                // password database here rather than from $SHELL.
                login_shell: login_shell(Some(PathBuf::from(user.shell()))),
                data_home: None,
                config_home: None,
                owner: Some(Owner {
                    uid: user.uid(),
                    gid: user.primary_group_id(),
                }),
            });
        }
    }

    // $HOME wins over the password database: it is what the shells themselves
    // use, and it lets a sandbox or a test redirect the user scope.
    let from_environment = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let from_database = uzers::get_user_by_uid(uzers::get_effective_uid())
        .map(|user| PathBuf::from(user.home_dir()))
        .filter(|path| path.is_absolute());
    let Some(home) = from_environment.or(from_database) else {
        anyhow::bail!("could not determine the home directory (HOME is not set)");
    };
    Ok(Account {
        home,
        login_shell: login_shell(None),
        data_home: xdg_directory("XDG_DATA_HOME"),
        config_home: xdg_directory("XDG_CONFIG_HOME"),
        owner: None,
    })
}

/// The shell a user logs into: the one recorded for them when there is one,
/// then `$SHELL` of this process, then the password database, and bash when
/// none of them names an absolute path.
fn login_shell(recorded: Option<PathBuf>) -> PathBuf {
    let is_absolute = |path: &PathBuf| path.is_absolute();
    recorded
        .filter(is_absolute)
        .or_else(|| {
            std::env::var_os("SHELL")
                .map(PathBuf::from)
                .filter(is_absolute)
        })
        .or_else(|| {
            uzers::get_user_by_uid(uzers::get_effective_uid())
                .map(|user| PathBuf::from(user.shell()))
                .filter(is_absolute)
        })
        .unwrap_or_else(|| PathBuf::from("/bin/bash"))
}

/// Whether the process runs as root and may write the system directories.
pub fn is_root() -> bool {
    uzers::get_effective_uid() == 0
}

/// Shell code that rbm keeps in a startup file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hook {
    /// What the code arranges, in one word, for status output.
    pub effect: &'static str,
    /// One sentence for the user reading the file; written as a comment above the code.
    pub summary: &'static str,
    /// Code for one shell; safe to run again on every start.
    pub code: String,
}

impl Hook {
    /// Put a directory on `PATH`.
    pub fn path(shell: CompletionShell, directory: &Path, home: &Path) -> Self {
        let directory = directory_expression(directory, home);
        let (summary, code) = match shell {
            // fish_add_path keeps the directory across sessions and skips it when it is there already.
            CompletionShell::Fish => (
                "Add the rbm binary to PATH.",
                format!("fish_add_path \"{directory}\""),
            ),
            // Plain POSIX, so ~/.profile may be read by dash or sh.
            _ => (
                "Add the rbm binary to PATH.",
                format!(
                    "case \":$PATH:\" in *\":{directory}:\"*) ;; *) export PATH=\"{directory}:$PATH\" ;; esac"
                ),
            ),
        };
        Self {
            effect: "PATH",
            summary,
            code,
        }
    }

    /// Add a directory to zsh's `fpath`, the list scanned for completion functions.
    pub fn zsh_fpath(directory: &Path, home: &Path) -> Self {
        let directory = directory_expression(directory, home);
        Self {
            effect: "fpath",
            summary: "Let zsh find the rbm completion file.",
            code: format!(
                "case \" $fpath \" in *\" {directory} \"*) ;; *) fpath=(\"{directory}\" $fpath) ;; esac"
            ),
        }
    }
}

/// A directory as shell text, quoted separately by the caller: relative to
/// `$HOME` when it is inside the home directory, so the code keeps working
/// whatever the home directory is called.
fn directory_expression(directory: &Path, home: &Path) -> String {
    if !home.as_os_str().is_empty()
        && let Ok(relative) = directory.strip_prefix(home)
    {
        return format!("$HOME/{}", escape(&relative.to_string_lossy()));
    }
    escape(&directory.to_string_lossy())
}

/// Escape everything a shell expands inside double quotes.
fn escape(text: &str) -> String {
    text.chars().fold(String::new(), |mut escaped, character| {
        if matches!(character, '\\' | '"' | '$' | '`') {
            escaped.push('\\');
        }
        escaped.push(character);
        escaped
    })
}

/// The startup files a hook for `shell` has to be in to take effect.
pub fn startup_files(shell: CompletionShell, home: &Path) -> Vec<PathBuf> {
    match shell {
        // Read by every zsh, before .zshrc and therefore before any compinit.
        CompletionShell::Zsh => vec![home.join(".zshenv")],
        CompletionShell::Fish => vec![home.join(".config/fish/config.fish")],
        // Desktop terminals open non-login shells, which read .bashrc; macOS
        // Terminal and console logins open login shells, which read the first
        // existing one of the other files.
        CompletionShell::Bash => {
            let login = [".bash_profile", ".bash_login", ".profile"]
                .into_iter()
                .map(|name| home.join(name))
                .find(|file| file.is_file())
                .unwrap_or_else(|| home.join(".profile"));
            let mut files = vec![home.join(".bashrc")];
            if !files.contains(&login) {
                files.push(login);
            }
            files
        }
    }
}

/// Every startup file a managed block for `shell` was ever written to. Removal
/// goes through all of them: the login file bash uses may have appeared after
/// the block was written, and the shell itself may have been removed since.
pub fn every_startup_file(shell: CompletionShell, home: &Path) -> Vec<PathBuf> {
    match shell {
        CompletionShell::Zsh => vec![home.join(".zshenv")],
        CompletionShell::Fish => vec![home.join(".config/fish/config.fish")],
        CompletionShell::Bash => [".bashrc", ".bash_profile", ".bash_login", ".profile"]
            .into_iter()
            .map(|name| home.join(name))
            .collect(),
    }
}

/// What removing a managed block did to its startup file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// The file has no managed block.
    NotFound,
    /// The block was taken out; the rest of the file is still there.
    Updated,
    /// Nothing but the block was in the file, so the file is gone.
    Deleted,
}

/// A startup file that may carry a managed block.
#[derive(Debug, Clone)]
pub struct StartupFile {
    path: PathBuf,
    owner: Option<Owner>,
}

impl StartupFile {
    pub fn new(path: PathBuf, owner: Option<Owner>) -> Self {
        Self { path, owner }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Make the file carry exactly `hooks`. Returns whether anything changed.
    pub fn upsert(&self, hooks: &[Hook]) -> io::Result<bool> {
        let current = read(&self.path)?;
        let updated = with_block(&current, &body(hooks));
        if updated == current {
            return Ok(false);
        }
        write_text(&self.path, &updated, self.owner)?;
        Ok(true)
    }

    /// Take the managed block out again.
    pub fn remove(&self) -> io::Result<Removal> {
        let current = read(&self.path)?;
        if !contains_block(&current) {
            return Ok(Removal::NotFound);
        }
        let kept = without_block(&current);
        if kept.trim().is_empty() {
            fs::remove_file(&self.path)?;
            Ok(Removal::Deleted)
        } else {
            let mut text = kept;
            if !text.ends_with('\n') {
                text.push('\n');
            }
            write_text(&self.path, &text, self.owner)?;
            Ok(Removal::Updated)
        }
    }
}

/// `content` with exactly one managed block holding `body` at its end.
pub fn with_block(content: &str, body: &str) -> String {
    let kept = without_block(content);
    let mut updated = String::new();
    if !kept.is_empty() {
        updated.push_str(&kept);
        if !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push('\n');
    }
    updated.push_str(BLOCK_BEGIN);
    updated.push('\n');
    if !body.is_empty() {
        updated.push_str(body);
        updated.push('\n');
    }
    updated.push_str(BLOCK_END);
    updated.push('\n');
    updated
}

/// `content` without its managed block, and without the blank lines a block
/// that used to sit at the end leaves behind. Lines are kept exactly as they
/// were, whatever their ending.
pub fn without_block(content: &str) -> String {
    let mut kept = Vec::new();
    let mut inside = false;
    for line in content.split_inclusive('\n') {
        let text = line.trim_end_matches('\n');
        let is = |marker: &str| text.trim_end_matches('\r') == marker;
        if is(BLOCK_BEGIN) {
            inside = true;
        } else if is(BLOCK_END) {
            inside = false;
        } else if !inside {
            kept.push(line);
        }
    }
    while kept.last().is_some_and(|line| line.trim().is_empty()) {
        kept.pop();
    }
    kept.concat()
}

fn contains_block(content: &str) -> bool {
    content
        .lines()
        .any(|line| line.trim_end_matches('\r') == BLOCK_BEGIN)
}

fn body(hooks: &[Hook]) -> String {
    hooks
        .iter()
        .map(|hook| format!("# {}\n{}", hook.summary, hook.code))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The file's text, or an empty string when it does not exist yet.
fn read(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error),
    }
}

/// Write a text file the way an installed file should look: readable by
/// everyone (0644), inside directories that can be traversed (0755), and
/// owned by `owner` when root writes for a user.
///
/// An existing file is rewritten in place, which keeps its permissions and
/// follows a symbolic link to its target, so a startup file kept in a dotfiles
/// repository is fixed where it lives.
pub fn write_text(path: &Path, content: &str, owner: Option<Owner>) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        create_directories(parent, owner)?;
    }
    let is_new = !path.exists();
    fs::write(path, content)?;
    if is_new {
        fs::set_permissions(path, fs::Permissions::from_mode(0o644))?;
    }
    if let Some(owner) = owner {
        std::os::unix::fs::chown(path, Some(owner.uid), Some(owner.gid))?;
    }
    Ok(())
}

fn create_directories(directory: &Path, owner: Option<Owner>) -> io::Result<()> {
    if directory.symlink_metadata().is_ok() {
        return Ok(());
    }
    if let Some(parent) = directory.parent() {
        create_directories(parent, owner)?;
    }
    match fs::create_dir(directory) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
        result => result?,
    }
    // create_dir leaves the mode to the umask; root often runs with 077.
    fs::set_permissions(directory, fs::Permissions::from_mode(0o755))?;
    if let Some(owner) = owner {
        std::os::unix::fs::chown(directory, Some(owner.uid), Some(owner.gid))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use tempfile::TempDir;

    use super::*;

    fn path_hook(shell: CompletionShell, directory: &str, home: &Path) -> Hook {
        Hook::path(shell, Path::new(directory), Path::new(home))
    }

    #[test]
    fn block_is_added_after_the_users_content_and_replaces_an_older_block() {
        let first = with_block("export EDITOR=vim", "code one");
        assert_eq!(
            "export EDITOR=vim\n\n# >>> rbm >>>\ncode one\n# <<< rbm <<<\n",
            first
        );
        // A missing final newline is fixed, and reinstalling does not pile up blocks.
        let again = with_block(&first, "code two");
        assert_eq!(
            "export EDITOR=vim\n\n# >>> rbm >>>\ncode two\n# <<< rbm <<<\n",
            again
        );
        assert_eq!(again, with_block(&again, "code two"));
        // A file that held nothing else is not given a leading blank line.
        assert_eq!(
            "# >>> rbm >>>\ncode two\n# <<< rbm <<<\n",
            with_block("# >>> rbm >>>\ncode one\n# <<< rbm <<<\n", "code two")
        );
    }

    #[test]
    fn block_removal_restores_the_original_text() {
        let original = "export EDITOR=vim\nalias ll='ls -l'\n";
        assert_eq!(original, without_block(&with_block(original, "code")));
        // A block that once followed the user's lines leaves no blank lines behind,
        // and a block in the middle of the file is cut out cleanly.
        assert_eq!(
            "before\n",
            without_block("before\n\n\n# >>> rbm >>>\nx\n# <<< rbm <<<\n")
        );
        assert_eq!(
            "before\nafter\n",
            without_block("before\n# >>> rbm >>>\nx\n# <<< rbm <<<\nafter\n")
        );
        // A file that did not end with a newline gets one when it is edited.
        assert_eq!(
            "before\n",
            without_block("before\n# >>> rbm >>>\nx\n# <<< rbm <<<")
        );
        // Line endings other than LF survive.
        let dos = "set EDITOR=vim\r\n# >>> rbm >>>\r\nx\r\n# <<< rbm <<<\r\n";
        assert_eq!("set EDITOR=vim\r\n", without_block(dos));
        // Text that merely mentions the markers is kept.
        let intact = "# >>> rbm >>> is managed elsewhere\n";
        assert!(!contains_block(intact));
        assert_eq!(intact, without_block(intact));
    }

    #[test]
    fn startup_files_follow_where_each_shell_reads_them() {
        let home = Path::new("/home/ros");
        assert_eq!(
            vec![PathBuf::from("/home/ros/.zshenv")],
            startup_files(CompletionShell::Zsh, home)
        );
        assert_eq!(
            vec![PathBuf::from("/home/ros/.config/fish/config.fish")],
            startup_files(CompletionShell::Fish, home)
        );
        // No login file yet: .profile is the one that will be created.
        let files = startup_files(CompletionShell::Bash, home);
        assert_eq!(
            vec![
                PathBuf::from("/home/ros/.bashrc"),
                PathBuf::from("/home/ros/.profile"),
            ],
            files
        );
        assert!(!files.contains(&PathBuf::from("/home/ros/.zshrc")));
    }

    #[test]
    fn bash_hook_prefers_the_login_file_that_exists() {
        let home = TempDir::new().unwrap();
        fs::write(home.path().join(".bash_profile"), "echo hi\n").unwrap();
        let files = startup_files(CompletionShell::Bash, home.path());
        assert_eq!(
            vec![
                home.path().join(".bashrc"),
                home.path().join(".bash_profile"),
            ],
            files
        );
    }

    #[test]
    fn hooks_are_home_relative_and_quote_what_the_shell_would_expand() {
        let home = Path::new("/home/ros");
        let user = path_hook(CompletionShell::Bash, "/home/ros/.local/bin", home);
        assert_eq!(
            "case \":$PATH:\" in *\":$HOME/.local/bin:\"*) ;; *) export PATH=\"$HOME/.local/bin:$PATH\" ;; esac",
            user.code
        );
        assert_eq!("PATH", user.effect);

        let elsewhere = path_hook(CompletionShell::Bash, "/opt/tools/$bin \"x\"", home);
        assert_eq!(
            "case \":$PATH:\" in *\":/opt/tools/\\$bin \\\"x\\\":\"*) ;; *) export PATH=\"/opt/tools/\\$bin \\\"x\\\":$PATH\" ;; esac",
            elsewhere.code
        );
        // Outside the home directory nothing may be spelled relative to it.
        assert!(!elsewhere.code.contains("$HOME/"));

        let fish = path_hook(CompletionShell::Fish, "/home/ros/.local/bin", home);
        assert_eq!("fish_add_path \"$HOME/.local/bin\"", fish.code);

        let fpath = Hook::zsh_fpath(Path::new("/home/ros/.local/share/zsh/site-functions"), home);
        assert_eq!(
            "case \" $fpath \" in *\" $HOME/.local/share/zsh/site-functions \"*) ;; *) fpath=(\"$HOME/.local/share/zsh/site-functions\" $fpath) ;; esac",
            fpath.code
        );
        assert_eq!("fpath", fpath.effect);
    }

    #[test]
    fn startup_file_round_trip_keeps_the_rest_of_the_file() {
        let home = TempDir::new().unwrap();
        let zshenv = StartupFile::new(home.path().join(".zshenv"), None);
        let hooks = [Hook::zsh_fpath(Path::new("/tmp/completions"), home.path())];
        fs::write(zshenv.path(), "export EDITOR=vim\n").unwrap();
        fs::set_permissions(zshenv.path(), fs::Permissions::from_mode(0o640)).unwrap();

        assert!(zshenv.upsert(&hooks).unwrap());
        assert!(
            !zshenv.upsert(&hooks).unwrap(),
            "a second run changes nothing"
        );
        let text = fs::read_to_string(zshenv.path()).unwrap();
        assert!(
            text.starts_with(
                "export EDITOR=vim\n\n# >>> rbm >>>\n# Let zsh find the rbm completion file.\n"
            ),
            "{text}"
        );
        assert!(text.ends_with("# <<< rbm <<<\n"));
        // Existing permissions are kept, whatever the umask is.
        assert_eq!(
            0o640,
            fs::metadata(zshenv.path()).unwrap().permissions().mode() & 0o777
        );

        assert_eq!(Removal::Updated, zshenv.remove().unwrap());
        assert_eq!(
            "export EDITOR=vim\n",
            fs::read_to_string(zshenv.path()).unwrap()
        );
        assert_eq!(Removal::NotFound, zshenv.remove().unwrap());
    }

    #[test]
    fn a_file_that_only_held_the_block_is_deleted_on_removal() {
        let home = TempDir::new().unwrap();
        let config = StartupFile::new(home.path().join(".config/fish/config.fish"), None);

        assert!(
            config
                .upsert(&[path_hook(
                    CompletionShell::Fish,
                    "/home/ros/.local/bin",
                    Path::new("/home/ros")
                )])
                .unwrap()
        );
        // Directories created on the way are traversable and the file readable.
        assert_eq!(
            0o755,
            fs::metadata(home.path().join(".config/fish"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        );
        assert_eq!(
            0o644,
            fs::metadata(config.path()).unwrap().permissions().mode() & 0o777
        );

        assert_eq!(Removal::Deleted, config.remove().unwrap());
        assert!(!config.path().exists());
        assert_eq!(Removal::NotFound, config.remove().unwrap());
    }

    #[test]
    fn a_startup_file_behind_a_symlink_is_edited_at_its_target() {
        let home = TempDir::new().unwrap();
        let dotfiles = home.path().join("dotfiles");
        fs::create_dir(&dotfiles).unwrap();
        fs::write(dotfiles.join("zshenv"), "# mine\n").unwrap();
        std::os::unix::fs::symlink(dotfiles.join("zshenv"), home.path().join(".zshenv")).unwrap();

        StartupFile::new(home.path().join(".zshenv"), None)
            .upsert(&[Hook::zsh_fpath(Path::new("/tmp/completions"), home.path())])
            .unwrap();

        assert!(
            fs::read_to_string(dotfiles.join("zshenv"))
                .unwrap()
                .contains(BLOCK_BEGIN)
        );
        assert!(
            home.path()
                .join(".zshenv")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn current_account_resolves_to_a_real_home() {
        let account = current_account().unwrap();
        assert!(account.home.is_absolute(), "{}", account.home.display());
        assert!(
            account.login_shell.is_absolute(),
            "{}",
            account.login_shell.display()
        );
        if uzers::get_effective_uid() != 0 {
            // Running as a plain user, files belong to that user already.
            assert_eq!(None, account.owner);
        }
    }
}
