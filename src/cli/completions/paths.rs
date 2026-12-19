//! Where completion files live and which directories each shell searches.
//!
//! Three layouts are involved:
//!
//! - **User scope** follows the XDG base directory layout. bash-completion and
//!   fish use it on every platform, macOS included, so these paths are computed
//!   from `XDG_*` and `HOME` directly: generic "platform directories" map them
//!   into `~/Library` on macOS, where no shell looks.
//! - **System scope** (what `install.sh` uses) is the local-software layout
//!   under `/usr/local/share`, plus `/etc/fish/completions`. Every
//!   bash-completion and zsh searches those by default, on Linux and macOS
//!   alike, and they stay writable on macOS, whose `/usr/share` is a read-only
//!   system volume.
//! - **Distribution packages** follow each distribution's own conventions
//!   instead; see `packaging/nfpm.yaml`.
//!
//! zsh and fish are also asked for their real search paths, because those
//! depend on how the shell was built: Homebrew installs into its own prefix
//! rather than `/etc` or `/usr/local/share`.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::args::CompletionShell;

/// Where a user-scope binary goes, relative to the home directory.
pub const USER_BIN_DIR: &str = ".local/bin";

const BASH_SYSTEM_DIR: &str = "/usr/local/share/bash-completion/completions";
const ZSH_SYSTEM_DIR: &str = "/usr/local/share/zsh/site-functions";
/// fish's documented directory for completions installed by the administrator.
const FISH_SYSTEM_DIR: &str = "/etc/fish/completions";

const HOME_PREFIXES: [&str; 4] = ["/home/", "/Users/", "/root/", "/var/root/"];

/// What the shells on this machine look like.
#[derive(Debug, Clone, Default)]
pub struct Environment {
    /// Supported shells that are installed, the login shell first.
    pub installed: Vec<CompletionShell>,
    /// `$fpath` as zsh reports it; `None` when zsh is missing or did not answer.
    pub zsh_fpath: Option<Vec<PathBuf>>,
    /// `fish_complete_path` as fish reports it; `None` when fish is missing.
    pub fish_complete_path: Option<Vec<PathBuf>>,
    /// Whether the bash-completion framework, which loads bash completion
    /// files, is installed. Apple's bash ships without it.
    pub bash_completion: bool,
}

impl Environment {
    /// Ask the installed shells where they look for completion files.
    pub fn probe(login_shell: &Path) -> Self {
        let bash = shell_program(CompletionShell::Bash, login_shell);
        let zsh = shell_program(CompletionShell::Zsh, login_shell);
        let fish = shell_program(CompletionShell::Fish, login_shell);

        let mut installed = Vec::new();
        for (shell, program) in [
            (CompletionShell::Bash, &bash),
            (CompletionShell::Zsh, &zsh),
            (CompletionShell::Fish, &fish),
        ] {
            if program.is_some() {
                installed.push(shell);
            }
        }
        // Startup files are configured for the shell the user opens first.
        if let Some(position) = installed
            .iter()
            .position(|shell| is_login_shell(*shell, login_shell))
        {
            let login = installed.remove(position);
            installed.insert(0, login);
        }

        Self {
            zsh_fpath: zsh.as_deref().and_then(zsh_fpath),
            fish_complete_path: fish.as_deref().and_then(fish_complete_path),
            bash_completion: bash_completion_is_installed(),
            installed,
        }
    }

    /// Whether the default configuration of `shell` loads the completion file in
    /// `directory`, so that no startup file needs to be touched.
    ///
    /// A shell that is not installed cannot be asked; its upstream defaults are
    /// assumed, and they all include the system directories used here.
    pub fn searches_by_default(&self, shell: CompletionShell, directory: &Path) -> bool {
        let reported = match shell {
            // bash-completion searches the XDG data directories, /usr/local/share first.
            CompletionShell::Bash => return true,
            CompletionShell::Zsh => &self.zsh_fpath,
            CompletionShell::Fish => &self.fish_complete_path,
        };
        reported
            .as_deref()
            .is_none_or(|paths| paths.iter().any(|path| path == directory))
    }
}

/// Every directory a system-wide completion file for `shell` may live in, the
/// preferred one first. fish is built with different configuration directories
/// (Homebrew uses its own prefix), and it may have been rebuilt since the file
/// was installed, so removal looks in all of them.
pub fn system_completion_directories(
    shell: CompletionShell,
    environment: &Environment,
) -> Vec<PathBuf> {
    match shell {
        CompletionShell::Bash => vec![PathBuf::from(BASH_SYSTEM_DIR)],
        CompletionShell::Zsh => vec![PathBuf::from(ZSH_SYSTEM_DIR)],
        CompletionShell::Fish => {
            let mut directories = Vec::new();
            if let Some(directory) = environment
                .fish_complete_path
                .as_deref()
                .and_then(fish_system_directory)
            {
                directories.push(directory);
            }
            directories.push(PathBuf::from(FISH_SYSTEM_DIR));
            directories.dedup();
            directories
        }
    }
}

/// The first directory in fish's search path that is not private to a user.
/// `/etc/fish/completions` on a stock installation.
fn fish_system_directory(paths: &[PathBuf]) -> Option<PathBuf> {
    paths
        .iter()
        .find(|path| {
            let name = path.file_name().and_then(|name| name.to_str());
            let is_completion_dir = matches!(name, Some("completions" | "vendor_completions.d"));
            // The directory holding the completions fish ships with is not one for adding to.
            let is_builtin = path.ends_with("share/fish/completions");
            path.is_absolute() && is_completion_dir && !is_builtin && !is_private_directory(path)
        })
        .cloned()
}

/// Whether `path` belongs to one user rather than to the system: it is below a
/// home directory, or it is a hidden directory such as `~/.config/fish` looked
/// up through a `$HOME` that does not look like one.
fn is_private_directory(path: &Path) -> bool {
    let text = path.to_string_lossy();
    path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|part| part.starts_with('.') && part != ".")
    }) || HOME_PREFIXES.iter().any(|prefix| text.starts_with(prefix))
}

/// Every directory a user-scope completion file for `shell` may live in, the
/// XDG directory first and the default second. `XDG_*` variables may have
/// changed between install and removal, so removal looks in both.
pub fn user_completion_directories(
    shell: CompletionShell,
    home: &Path,
    data_home: Option<&Path>,
    config_home: Option<&Path>,
) -> Vec<PathBuf> {
    let data = || {
        let mut directories = Vec::new();
        if let Some(directory) = data_home {
            directories.push(directory.to_path_buf());
        }
        directories.push(home.join(".local/share"));
        directories.dedup();
        directories
    };
    let config = || {
        let mut directories = Vec::new();
        if let Some(directory) = config_home {
            directories.push(directory.to_path_buf());
        }
        directories.push(home.join(".config"));
        directories.dedup();
        directories
    };
    match shell {
        CompletionShell::Bash => data()
            .into_iter()
            .map(|directory| directory.join("bash-completion/completions"))
            .collect(),
        CompletionShell::Zsh => data()
            .into_iter()
            .map(|directory| directory.join("zsh/site-functions"))
            .collect(),
        CompletionShell::Fish => config()
            .into_iter()
            .map(|directory| directory.join("fish/completions"))
            .collect(),
    }
}

/// `XDG_DATA_HOME` or `XDG_CONFIG_HOME` when it names an absolute directory.
pub fn xdg_directory(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The directory zsh has to scan for the completion file in `scope`. In user
/// scope it is not on any default `$fpath`, so the startup hook adds it.
pub fn zsh_completion_directory(
    scope: super::InstallScope,
    home: &Path,
    data_home: Option<&Path>,
) -> PathBuf {
    match scope {
        super::InstallScope::System => PathBuf::from(ZSH_SYSTEM_DIR),
        super::InstallScope::User => {
            user_completion_directories(CompletionShell::Zsh, home, data_home, None)[0].clone()
        }
    }
}

/// Name of the completion file a shell autoloads for `rbm`.
pub fn file_name(shell: CompletionShell) -> &'static str {
    match shell {
        // bash-completion accepts `<name>` or `<name>.bash`.
        CompletionShell::Bash => "rbm",
        CompletionShell::Zsh => "_rbm",
        CompletionShell::Fish => "rbm.fish",
    }
}

fn file_stem(shell: CompletionShell) -> &'static str {
    match shell {
        CompletionShell::Bash => "bash",
        CompletionShell::Zsh => "zsh",
        CompletionShell::Fish => "fish",
    }
}

fn is_login_shell(shell: CompletionShell, login_shell: &Path) -> bool {
    login_shell
        .file_name()
        .is_some_and(|name| name == file_stem(shell))
}

/// The program to ask when a shell is installed: the login shell when it is
/// that shell (it is the one the user runs and needs no lookup), otherwise a
/// well-known location or the first hit on `PATH`.
fn shell_program(shell: CompletionShell, login_shell: &Path) -> Option<PathBuf> {
    if is_login_shell(shell, login_shell) && is_executable(login_shell) {
        return Some(login_shell.to_path_buf());
    }
    let name = file_stem(shell);
    // sudo resets PATH, so package manager prefixes are checked by absolute location.
    [
        "/bin",
        "/usr/bin",
        "/usr/local/bin",
        "/opt/homebrew/bin",
        "/opt/local/bin",
    ]
    .into_iter()
    .map(|directory| Path::new(directory).join(name))
    .find(|path| is_executable(path))
    .or_else(|| find_on_path(name))
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join(name))
            .find(|path| is_executable(path))
    })
}

fn is_executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// `$fpath` of `zsh` itself. `-f` skips every startup file but `/etc/zshenv`,
/// so the answer is the compiled-in default rather than the user's setup.
/// `print -l` gives one directory per line; without it zsh joins them.
fn zsh_fpath(zsh: &Path) -> Option<Vec<PathBuf>> {
    let output = Command::new(zsh)
        .args(["-f", "-c", "print -rl -- $fpath"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", std::env::var_os("HOME").unwrap_or_default())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| parse_paths(&output.stdout))
        .flatten()
}

/// `fish_complete_path` of `fish` itself. fish only builds the variable while
/// loading its configuration (`--no-config` leaves it empty), so the user's own
/// files are pointed at a directory that does not exist: banners and prompts
/// from a personal `config.fish` must not end up in the output.
fn fish_complete_path(fish: &Path) -> Option<Vec<PathBuf>> {
    let scratch = std::env::temp_dir().join("rbm-shell-probe");
    let output = Command::new(fish)
        .args(["-c", "printf '%s\\n' $fish_complete_path"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", &scratch)
        .env("XDG_CONFIG_HOME", scratch.join(".config"))
        .env("XDG_DATA_HOME", scratch.join(".local/share"))
        .output()
        .ok()?;
    let paths = output
        .status
        .success()
        .then(|| parse_paths(&output.stdout))
        .flatten()?;
    Some(
        paths
            .into_iter()
            .filter(|path| !path.starts_with(&scratch))
            .collect(),
    )
}

fn parse_paths(output: &[u8]) -> Option<Vec<PathBuf>> {
    let paths = String::from_utf8_lossy(output)
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('/'))
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    (!paths.is_empty()).then_some(paths)
}

fn bash_completion_is_installed() -> bool {
    const KNOWN_FILES: [&str; 9] = [
        "/etc/bash_completion",
        "/etc/profile.d/bash_completion.sh",
        "/usr/share/bash-completion/bash_completion",
        "/usr/local/share/bash-completion/bash_completion",
        "/usr/local/etc/profile.d/bash_completion.sh",
        "/usr/local/etc/bash_completion",
        // Homebrew, Apple Silicon and Intel prefixes.
        "/opt/homebrew/etc/profile.d/bash_completion.sh",
        "/opt/homebrew/share/bash-completion/bash_completion",
        "/opt/homebrew/etc/bash_completion",
    ];
    KNOWN_FILES.iter().any(|file| Path::new(file).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::completions::InstallScope;

    fn environment(fish_complete_path: Option<&[&str]>) -> Environment {
        Environment {
            fish_complete_path: fish_complete_path
                .map(|paths| paths.iter().map(PathBuf::from).collect::<Vec<_>>()),
            ..Environment::default()
        }
    }

    fn system_file(shell: CompletionShell, environment: &Environment) -> PathBuf {
        system_completion_directories(shell, environment)[0].join(file_name(shell))
    }

    fn user_file(
        shell: CompletionShell,
        data_home: Option<&Path>,
        config_home: Option<&Path>,
    ) -> PathBuf {
        user_completion_directories(shell, Path::new("/home/ros"), data_home, config_home)[0]
            .join(file_name(shell))
    }

    #[test]
    fn system_directories_are_the_same_on_every_platform() {
        // No distribution detection: these directories are searched by default
        // on every Linux distribution and on macOS.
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
                system_file(shell, &Environment::default()),
                "{shell:?}"
            );
        }
    }

    #[test]
    fn fish_follows_its_own_search_path_when_it_is_not_the_stock_layout() {
        // Homebrew builds fish with its own configuration directory.
        let homebrew = environment(Some(&[
            "/opt/homebrew/etc/fish/completions",
            "/opt/homebrew/share/fish/vendor_completions.d",
        ]));
        assert_eq!(
            PathBuf::from("/opt/homebrew/etc/fish/completions/rbm.fish"),
            system_file(CompletionShell::Fish, &homebrew)
        );
        // The stock directory is still searched when the file has to be removed.
        assert_eq!(
            vec![
                PathBuf::from("/opt/homebrew/etc/fish/completions"),
                PathBuf::from("/etc/fish/completions"),
            ],
            system_completion_directories(CompletionShell::Fish, &homebrew)
        );
        assert!(
            !homebrew
                .searches_by_default(CompletionShell::Fish, Path::new("/etc/fish/completions"))
        );
    }

    #[test]
    fn fish_skips_user_directories_and_its_builtin_completions() {
        let stock = environment(Some(&[
            "/tmp/probe/.config/fish/completions",
            "/etc/fish/completions",
            "/tmp/probe/.local/share/fish/vendor_completions.d",
            "/usr/share/fish/vendor_completions.d",
            "/usr/share/fish/completions",
        ]));
        assert_eq!(
            PathBuf::from("/etc/fish/completions/rbm.fish"),
            system_file(CompletionShell::Fish, &stock)
        );

        let vendor_only = environment(Some(&[
            "/Users/someone/.config/fish/completions",
            "/usr/local/share/fish/vendor_completions.d",
            "/usr/share/fish/completions",
        ]));
        assert_eq!(
            PathBuf::from("/usr/local/share/fish/vendor_completions.d/rbm.fish"),
            system_file(CompletionShell::Fish, &vendor_only)
        );
    }

    #[test]
    fn a_missing_shell_is_assumed_to_search_its_default_directories() {
        // Nothing can be configured for a shell that is not installed, and the
        // upstream defaults all include the system directories used here.
        let environment = Environment::default();
        for shell in CompletionShell::ALL {
            let directory = system_completion_directories(shell, &environment).remove(0);
            assert!(
                environment.searches_by_default(shell, &directory),
                "{shell:?}"
            );
        }

        // Homebrew's zsh was built with another site directory.
        let homebrew = Environment {
            zsh_fpath: Some(vec![PathBuf::from(
                "/opt/homebrew/share/zsh/site-functions",
            )]),
            ..Environment::default()
        };
        assert!(!homebrew.searches_by_default(
            CompletionShell::Zsh,
            Path::new("/usr/local/share/zsh/site-functions")
        ));
        assert!(homebrew.searches_by_default(
            CompletionShell::Zsh,
            Path::new("/opt/homebrew/share/zsh/site-functions")
        ));
    }

    #[test]
    fn user_directories_follow_xdg_on_every_platform() {
        // No ~/Library: bash-completion and fish read the same XDG directories on macOS.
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
                user_file(shell, None, None),
                "{shell:?}"
            );
        }
        // fish reads XDG_CONFIG_HOME; the other two read XDG_DATA_HOME.
        let data = Some(Path::new("/data"));
        let config = Some(Path::new("/config"));
        assert_eq!(
            PathBuf::from("/data/zsh/site-functions/_rbm"),
            user_file(CompletionShell::Zsh, data, config)
        );
        assert_eq!(
            PathBuf::from("/data/bash-completion/completions/rbm"),
            user_file(CompletionShell::Bash, data, config)
        );
        assert_eq!(
            PathBuf::from("/config/fish/completions/rbm.fish"),
            user_file(CompletionShell::Fish, data, config)
        );
    }

    #[test]
    fn user_removal_covers_both_the_xdg_and_the_default_directory() {
        let data = Some(Path::new("/data"));
        assert_eq!(
            vec![
                PathBuf::from("/data/bash-completion/completions"),
                PathBuf::from("/home/ros/.local/share/bash-completion/completions"),
            ],
            user_completion_directories(CompletionShell::Bash, Path::new("/home/ros"), data, None)
        );
        // An XDG directory equal to the default is not listed twice.
        assert_eq!(
            vec![PathBuf::from(
                "/home/ros/.local/share/bash-completion/completions"
            )],
            user_completion_directories(
                CompletionShell::Bash,
                Path::new("/home/ros"),
                Some(Path::new("/home/ros/.local/share")),
                None,
            )
        );
    }

    #[test]
    fn zsh_completion_directory_matches_the_scope() {
        assert_eq!(
            PathBuf::from("/usr/local/share/zsh/site-functions"),
            zsh_completion_directory(InstallScope::System, Path::new("/home/ros"), None)
        );
        assert_eq!(
            PathBuf::from("/home/ros/.local/share/zsh/site-functions"),
            zsh_completion_directory(InstallScope::User, Path::new("/home/ros"), None)
        );
        assert_eq!(
            PathBuf::from("/data/zsh/site-functions"),
            zsh_completion_directory(
                InstallScope::User,
                Path::new("/home/ros"),
                Some(Path::new("/data")),
            )
        );
    }

    #[test]
    fn private_directories_are_recognized() {
        for private in [
            "/home/ros/.config/fish/completions",
            "/Users/ros/x",
            "/root/x",
            "/var/root/x",
            // $HOME pointing somewhere unusual, as it does while fish is asked.
            "/tmp/probe/.config/fish/completions",
            "/tmp/probe/.local/share/fish/vendor_completions.d",
        ] {
            assert!(is_private_directory(Path::new(private)), "{private}");
        }
        assert!(!is_private_directory(Path::new("/etc/fish/completions")));
        assert!(!is_private_directory(Path::new("/opt/homebrew/etc/fish")));
        assert!(!is_private_directory(Path::new("/rootless/x")));
    }

    #[test]
    fn installed_shells_put_the_login_shell_first() {
        let login_shell = crate::cli::completions::startup::current_account()
            .unwrap()
            .login_shell;
        let probe = Environment::probe(&login_shell);
        for shell in &probe.installed {
            assert!(
                shell_program(*shell, &login_shell).is_some(),
                "{shell:?} is listed but not installed"
            );
        }
        // Every CI image and desktop has bash; nothing else can be assumed.
        assert!(probe.installed.contains(&CompletionShell::Bash));
        if let Some(login) = probe
            .installed
            .iter()
            .find(|shell| is_login_shell(**shell, &login_shell))
        {
            assert_eq!(probe.installed.first(), Some(login));
        }
    }

    #[test]
    fn zsh_is_asked_for_one_directory_per_line() {
        let Some(zsh) = shell_program(CompletionShell::Zsh, Path::new("/nonexistent")) else {
            eprintln!("skipped: zsh is not installed");
            return;
        };
        let fpath = zsh_fpath(&zsh).expect("zsh answers");
        // Joined output would arrive as one entry with spaces in it.
        assert!(fpath.len() > 1, "{fpath:?}");
        assert!(
            fpath
                .iter()
                .all(|path| path.is_absolute() && !path.to_string_lossy().contains(' ')),
            "{fpath:?}"
        );
    }

    #[test]
    fn fish_is_asked_without_its_user_configuration() {
        let Some(fish) = shell_program(CompletionShell::Fish, Path::new("/nonexistent")) else {
            eprintln!("skipped: fish is not installed");
            return;
        };
        let paths = fish_complete_path(&fish).expect("fish answers");
        assert!(
            paths
                .iter()
                .all(|path| !is_private_directory(path))
                .then_some(())
                .is_some(),
            "user directories leaked in: {paths:?}"
        );
        assert!(
            fish_system_directory(&paths).is_some_and(|directory| directory.is_absolute()),
            "{paths:?}"
        );
    }

    #[test]
    fn a_shell_that_reports_nothing_is_treated_as_missing() {
        assert_eq!(None, parse_paths(b""));
        assert_eq!(None, parse_paths(b"banner from config.fish\n"));
        assert_eq!(
            Some(vec![PathBuf::from("/a"), PathBuf::from("/b")]),
            parse_paths(b"/a\r\nrelative\n/b\n")
        );
    }
}
