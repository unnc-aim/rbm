//! `rbm upgrade`: the latest release in place of the rbm that runs.
//!
//! The installer of a release, `scripts/install.sh`, is built into the binary
//! and does the work: it takes the release from the index, checks its SHA-256
//! and puts the binary where the running one is, as it did when rbm was
//! installed. It runs with its questions answered and without the completion
//! files, which ask `rbm` for the candidates and need nothing themselves.
//! The index is the installer's: `--releases`, then `RBM_RELEASES_URL`, then
//! GitHub, reached through `curl` or `wget`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::VERSION;
use super::completions::current_account;
use super::error::{CliError, CliResult};
use super::root;
use super::shell::Shell;

/// The installer, as it ships in every release.
const INSTALLER: &str = include_str!("../../scripts/install.sh");

/// Where the releases are published, as in the installer.
const REPOSITORY: &str = "unnc-aim/rbm";

/// Where the installer puts rbm for all users; for one user it is
/// `.local/bin` in their home.
const SYSTEM_BIN: &str = "/usr/local/bin/rbm";

pub fn run(given: Option<&str>, dry_run: bool, shell: &Shell) -> CliResult<()> {
    let (scope, path) = Scope::here()?;
    let releases = Releases::new(given);
    shell.verbose_status("Releases", &releases.url);
    shell.status(
        "Checking",
        format!("rbm {VERSION} against the latest release"),
    );
    let tag = releases.latest()?;
    let latest = Version::parse(&tag)
        .ok_or_else(|| CliError::failure(format!("{tag} is not a release of rbm")))?;
    let running = Version::parse(VERSION);
    if running == Some(latest) {
        shell.note(format!(
            "nothing to upgrade: rbm {VERSION} is the latest release"
        ));
        return Ok(());
    }
    if running.is_some_and(|running| running > latest) {
        shell.note(format!(
            "nothing to upgrade: rbm {VERSION} is newer than the latest release, {latest}"
        ));
        return Ok(());
    }

    let at = path.display();
    if dry_run {
        shell.status(
            "Planned",
            format!("update of rbm {VERSION} to {latest} at {at}"),
        );
        return Ok(());
    }
    if scope == Scope::System {
        root::require_with(
            shell,
            CliError::with_help(format!("replacing {at} needs root"), "rerun it with sudo"),
            releases.carried(),
        )?;
    }
    shell.status("Updating", format!("rbm {VERSION} to {latest} at {at}"));
    // `$0` names no file, so the installer finds no release beside it and
    // takes the one from the index; the release's own installer places it.
    let status = Command::new("bash")
        .arg("-c")
        .arg(INSTALLER)
        .arg("rbm-upgrade")
        .args(["--yes", "--no-completions", "--version", &tag])
        .args(scope.arguments())
        .env("RBM_RELEASES_URL", &releases.url)
        .status()
        .map_err(|error| CliError::failure(format!("could not run bash: {error}")))?;
    super::ros::commands::pass_on(status.code().unwrap_or(1))
}

/// Where the rbm that runs was put: for all users, or for this one. Anywhere
/// else, it was not the installer that put rbm there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    System,
    User,
}

impl Scope {
    /// The scope of the rbm that runs, and where it is.
    fn here() -> CliResult<(Self, PathBuf)> {
        // Both through their symlinks, as `/var` on macOS: one path may be
        // given through one and the other not.
        let through = |path: std::io::Result<PathBuf>| {
            path.and_then(|path| path.canonicalize()).map_err(|error| {
                CliError::failure(format!("could not find where rbm runs from: {error}"))
            })
        };
        let exe = through(std::env::current_exe())?;
        let home = current_account()?.home;
        let user = home.join(".local/bin/rbm");
        let user = user.canonicalize().unwrap_or(user);
        Self::of(&exe, &user).ok_or_else(|| {
            CliError::with_help(
                format!("{} is not where the installer of rbm puts it", exe.display()),
                "upgrade it as it was installed: by its package manager, or by running install.sh again",
            )
        })
    }

    /// Of the rbm at `exe`, with where the installer puts one for a user,
    /// `installed`: nowhere else does it put one.
    fn of(exe: &Path, installed: &Path) -> Option<(Self, PathBuf)> {
        if exe == Path::new(SYSTEM_BIN) {
            Some((Self::System, PathBuf::from(SYSTEM_BIN)))
        } else if exe == installed {
            Some((Self::User, installed.to_path_buf()))
        } else {
            None
        }
    }

    /// What tells the installer the scope.
    fn arguments(self) -> [&'static str; 1] {
        match self {
            Self::System => ["--system"],
            Self::User => ["--user"],
        }
    }
}

/// A version as `Cargo.toml` names it and as a tag does: `0.1.0`, `v0.1.0`
/// and `v0.1.0-rc.1` are all one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version(u64, u64, u64);

impl Version {
    fn parse(text: &str) -> Option<Self> {
        let core = text.strip_prefix('v').unwrap_or(text);
        let core = core.split('-').next()?;
        let mut numbers = core.split('.').map(|number| number.parse::<u64>().ok());
        let version = Self(numbers.next()??, numbers.next()??, numbers.next()??);
        numbers.next().is_none().then_some(version)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The index of the releases, as the installer reads it.
struct Releases {
    url: String,
    /// Whether the environment named it, which `sudo` does not hand on.
    from_environment: bool,
}

impl Releases {
    /// From `--releases`, then from `RBM_RELEASES_URL`, then GitHub.
    fn new(given: Option<&str>) -> Self {
        let (url, from_environment) = match given {
            Some(url) => (url.to_string(), false),
            None => match std::env::var("RBM_RELEASES_URL") {
                Ok(url) if !url.is_empty() => (url, true),
                _ => (format!("https://github.com/{REPOSITORY}/releases"), false),
            },
        };
        Self {
            url,
            from_environment,
        }
    }

    /// What the run as root needs beyond the arguments of this one: the index
    /// the environment named, which `sudo` does not hand on.
    fn carried(&self) -> Vec<OsString> {
        self.from_environment
            .then(|| {
                [
                    OsString::from("--releases"),
                    OsString::from(self.url.as_str()),
                ]
            })
            .into_iter()
            .flatten()
            .collect()
    }

    /// The tag of the latest release: where `<index>/latest` leads, followed
    /// as the installer follows it, with `curl` or with `wget`.
    fn latest(&self) -> CliResult<String> {
        let latest = format!("{}/latest", self.url);
        let final_url = if let Some(curl) = root::find("curl") {
            let output = Command::new(curl)
                .args([
                    "--fail",
                    "--location",
                    "--silent",
                    "--show-error",
                    "--retry",
                    "3",
                    "--retry-delay",
                    "1",
                    "--user-agent",
                    "rbm-installer",
                    "--output",
                    "/dev/null",
                    "--write-out",
                    "%{url_effective}",
                ])
                .arg(&latest)
                .output()
                .map_err(|error| CliError::failure(format!("could not run curl: {error}")))?;
            if !output.status.success() {
                return Err(CliError::with_details(
                    format!("could not find the latest rbm release at {latest}"),
                    String::from_utf8_lossy(&output.stderr).trim(),
                ));
            }
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        } else if let Some(wget) = root::find("wget") {
            let output = Command::new(wget)
                .args([
                    "--server-response",
                    "--max-redirect=10",
                    "--tries=3",
                    "--timeout=30",
                    "--user-agent=rbm-installer",
                    "--output-document=/dev/null",
                ])
                .arg(&latest)
                .output()
                .map_err(|error| CliError::failure(format!("could not run wget: {error}")))?;
            let response = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            if !output.status.success() {
                return Err(CliError::with_details(
                    format!("could not find the latest rbm release at {latest}"),
                    response.trim(),
                ));
            }
            wget_location(&response).unwrap_or_default()
        } else {
            return Err(CliError::with_help(
                "curl or wget is required to find the latest rbm release",
                format!(
                    "or download a release from {} and run its install.sh",
                    self.url
                ),
            ));
        };
        self.tag_leading_from(&final_url)
    }

    /// The tag at the end of where `latest` led: a release under `/tag/`.
    fn tag_leading_from(&self, final_url: &str) -> CliResult<String> {
        let final_url = final_url.strip_suffix('/').unwrap_or(final_url);
        // Without a release, the index answers with its list of releases.
        if final_url == self.url.strip_suffix('/').unwrap_or(&self.url) {
            return Err(CliError::failure(format!(
                "no rbm release has been published at {}",
                self.url
            )));
        }
        final_url
            .strip_prefix(&format!("{}/tag/", self.url))
            .filter(|tag| !tag.is_empty() && !tag.contains('/'))
            .map(str::to_string)
            .ok_or_else(|| {
                CliError::with_help(
                    format!("the release index led to {final_url}, where no release is"),
                    format!(
                        "it should lead from {}/latest to a release under /tag/",
                        self.url
                    ),
                )
            })
    }
}

/// The address the last `Location:` of wget's report names.
fn wget_location(response: &str) -> Option<String> {
    response
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some((fields.next()?, fields.next()?))
        })
        .find(|(field, _)| field.eq_ignore_ascii_case("location:"))
        .map(|(_, url)| url.trim_end_matches('\r').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_reads_as_a_tag_does_and_orders_by_its_numbers() {
        assert_eq!(Version::parse("0.1.0"), Version::parse("v0.1.0-rc.1"));
        assert!(Version::parse("0.1.10") > Version::parse("0.1.9"));
        assert!(Version::parse("v1.0.0") > Version::parse("v0.99.99"));
        for text in ["", "v1", "0.1", "0.1.0.1", "0.1.x", "v0.1.0 "] {
            assert_eq!(None, Version::parse(text), "{text:?}");
        }
        assert_eq!("0.2.0", Version::parse("v0.2.0-rc.1").unwrap().to_string());
    }

    #[test]
    fn the_installer_puts_rbm_in_two_places_only() {
        let installed = Path::new("/home/ros/.local/bin/rbm");
        assert_eq!(
            Some((Scope::System, PathBuf::from("/usr/local/bin/rbm"))),
            Scope::of(Path::new("/usr/local/bin/rbm"), installed)
        );
        assert_eq!(
            Some((Scope::User, PathBuf::from("/home/ros/.local/bin/rbm"))),
            Scope::of(installed, installed)
        );
        // A package, another package manager, a build of the sources.
        for exe in [
            "/usr/bin/rbm",
            "/opt/homebrew/bin/rbm",
            "/home/ros/.cargo/bin/rbm",
            "/usr/local/bin/rbm-old",
            "/home/other/.local/bin/rbm",
        ] {
            assert_eq!(None, Scope::of(Path::new(exe), installed), "{exe}");
        }
        assert_eq!(["--system"], Scope::System.arguments());
        assert_eq!(["--user"], Scope::User.arguments());
    }

    /// An index as the tests see it, with the tag it leads to.
    fn index(final_url: &str) -> CliResult<String> {
        Releases {
            url: "https://example.com/rbm/releases".to_string(),
            from_environment: false,
        }
        .tag_leading_from(final_url)
    }

    #[test]
    fn the_latest_tag_is_where_the_index_leads() {
        assert_eq!(
            Some("v0.2.0".to_string()),
            index("https://example.com/rbm/releases/tag/v0.2.0").ok()
        );
        assert_eq!(
            Some("v0.2.0".to_string()),
            index("https://example.com/rbm/releases/tag/v0.2.0/").ok()
        );
        let none = index("https://example.com/rbm/releases").unwrap_err();
        assert_eq!(
            "no rbm release has been published at https://example.com/rbm/releases",
            none.message()
        );
        let elsewhere = index("https://example.com/other").unwrap_err();
        assert_eq!(
            "the release index led to https://example.com/other, where no release is",
            elsewhere.message()
        );
        assert!(index("").is_err());
        assert!(index("https://example.com/rbm/releases/tag/").is_err());
        assert!(index("https://example.com/rbm/releases/tag/v0.2.0/notes").is_err());
    }

    #[test]
    fn the_location_of_wget_is_the_last_one_named() {
        let response = "\n  HTTP/1.1 302 Found\r\n  Location: https://example.com/rbm/releases/tag/v0.2.0\r\n  Content-Length: 0\r\n\n  HTTP/1.1 200 OK\r\n";
        assert_eq!(
            Some("https://example.com/rbm/releases/tag/v0.2.0".to_string()),
            wget_location(response)
        );
        assert_eq!(
            Some("https://example.com/rbm/releases".to_string()),
            wget_location("Location: https://example.com/rbm/releases\nHTTP/1.1 200 OK\n")
        );
        assert_eq!(None, wget_location("HTTP/1.1 200 OK\n"));
    }

    #[test]
    fn only_the_index_of_the_environment_is_carried_to_the_run_as_root() {
        let given = Releases {
            url: "https://mirror.example.com/rbm/releases".to_string(),
            from_environment: false,
        };
        assert!(given.carried().is_empty());
        let named = Releases {
            url: "https://mirror.example.com/rbm/releases".to_string(),
            from_environment: true,
        };
        let carried = named
            .carried()
            .iter()
            .map(|argument| argument.to_string_lossy().to_string())
            .collect::<Vec<String>>();
        assert_eq!(
            ["--releases", "https://mirror.example.com/rbm/releases"],
            carried.as_slice()
        );
    }

    #[test]
    fn the_installer_is_built_in_and_names_the_release_index() {
        assert!(INSTALLER.starts_with("#!/usr/bin/env bash\n"));
        assert!(INSTALLER.contains("RBM_RELEASES_URL"));
        assert!(INSTALLER.contains(REPOSITORY));
    }
}
