//! `rbm upgrade`: a newer release in place of the rbm that runs, the latest
//! one or the latest beta.
//!
//! The installer of a release, `scripts/install.sh`, is built into the binary
//! and does the work: it takes the release from the index, checks its SHA-256
//! and puts the binary where the running one is, as it did when rbm was
//! installed. It runs with its questions answered and without the completion
//! files, which ask `rbm` for the candidates and need nothing themselves.
//! The index is the installer's: `--releases`, then `RBM_RELEASES_URL`, then
//! GitHub, reached through `curl` or `wget`. The latest release is where
//! `<index>/latest` leads; the latest beta is the first pre-release of the
//! feed of the index, `<index>.atom`, where GitHub lists the newest first.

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

/// What leads to the page of a release in the feed of an index.
const TAG: &str = "/releases/tag/";

/// What to do where the index cannot be reached, as the installer says it
/// under its errors. The domain is one that stands for any.
const MIRROR: &str = "set `RBM_RELEASES_URL` to an index that mirrors the releases, for example `RBM_RELEASES_URL=https://mirrors.example.org/rbm`, or name one with `--releases URL`";

pub fn run(
    given: Option<&str>,
    beta: bool,
    release: bool,
    dry_run: bool,
    shell: &Shell,
) -> CliResult<()> {
    let (scope, path) = Scope::here()?;
    let releases = Releases::new(given);
    shell.verbose_status("Releases", &releases.url);
    let channel = if beta {
        Channel::Beta
    } else {
        Channel::Release
    };
    shell.status(
        "Checking",
        format!("rbm {VERSION} against the latest {channel}"),
    );
    let tag = match channel {
        Channel::Beta => releases.latest_beta()?,
        Channel::Release => releases.latest()?,
    };
    let latest = Version::parse(&tag)
        .ok_or_else(|| CliError::failure(format!("{tag} is not a release of rbm")))?;
    // A plain upgrade stands back from a newer rbm, a beta or a build of the
    // sources; `--release` asks for the latest release anyway.
    match decision(Version::parse(VERSION), &latest, beta || release) {
        Decision::Latest => {
            shell.note(format!(
                "nothing to upgrade: rbm {VERSION} is the latest {channel}"
            ));
            return Ok(());
        }
        Decision::Newer => {
            shell.note(format!(
                "nothing to upgrade: rbm {VERSION} is newer than the latest release, {latest}"
            ));
            return Ok(());
        }
        Decision::Replace => {}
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

/// Which releases `rbm upgrade` goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    /// The pre-releases, `v0.1.0-beta.12`, which the Beta workflow publishes.
    Beta,
    Release,
}

impl std::fmt::Display for Channel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Beta => "beta",
            Self::Release => "release",
        })
    }
}

/// What an upgrade comes to, given the rbm that runs and the latest of the
/// channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decision {
    /// The one that runs is the latest of the channel.
    Latest,
    /// The one that runs is newer than the latest release: a plain upgrade
    /// leaves it, `--release` does not.
    Newer,
    /// The latest of the channel takes its place, whatever runs.
    Replace,
}

/// The decision for the version that runs, which is none where it does not
/// read as a version, and whether the channel was named.
fn decision(running: Option<Version>, latest: &Version, named: bool) -> Decision {
    if running.as_ref() == Some(latest) {
        Decision::Latest
    } else if !named && running.is_some_and(|running| &running > latest) {
        Decision::Newer
    } else {
        Decision::Replace
    }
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
/// and `v0.1.0-beta.12`, which comes before `0.1.0`, as a pre-release does.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    numbers: [u64; 3],
    /// The identifiers after the hyphen of a pre-release, `beta` and `12`.
    pre: Option<Vec<Identifier>>,
}

/// One identifier of a pre-release, ordered as semver orders them: a number
/// as a number, so `beta.2` comes before `beta.11`, and before any text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Identifier {
    Number(u64),
    Text(String),
}

impl Version {
    fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let (core, pre) = text
            .split_once('-')
            .map_or((text, None), |(core, pre)| (core, Some(pre)));
        let mut numbers = core.split('.').map(|number| number.parse::<u64>().ok());
        let version = Self {
            numbers: [numbers.next()??, numbers.next()??, numbers.next()??],
            pre: match pre {
                Some(pre) => Some(
                    pre.split('.')
                        .map(Identifier::parse)
                        .collect::<Option<Vec<_>>>()?,
                ),
                None => None,
            },
        };
        numbers.next().is_none().then_some(version)
    }

    /// Whether the version is a pre-release, `v0.1.0-beta.12`.
    fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }
}

impl Identifier {
    /// The identifier of letters, digits and hyphens, as semver spells one.
    fn parse(text: &str) -> Option<Self> {
        if text.is_empty()
            || !text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return None;
        }
        Some(if text.bytes().all(|byte| byte.is_ascii_digit()) {
            Self::Number(text.parse().ok()?)
        } else {
            Self::Text(text.to_string())
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.numbers
            .cmp(&other.numbers)
            .then_with(|| match (&self.pre, &other.pre) {
                // A pre-release comes before the release of the same numbers;
                // two of them are compared identifier by identifier.
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some(own), Some(other)) => own.cmp(other),
            })
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [major, minor, patch] = self.numbers;
        write!(f, "{major}.{minor}.{patch}")?;
        for (position, identifier) in self.pre.iter().flatten().enumerate() {
            write!(f, "{}{identifier}", if position == 0 { "-" } else { "." })?;
        }
        Ok(())
    }
}

impl std::fmt::Display for Identifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Number(number) => write!(f, "{number}"),
            Self::Text(text) => f.write_str(text),
        }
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
                )
                .help(MIRROR));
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
                )
                .help(MIRROR));
            }
            wget_location(&response).unwrap_or_default()
        } else {
            return Err(CliError::with_help(
                "curl or wget is required to find the latest rbm release",
                format!(
                    "or download a release from {} and run its install.sh; {MIRROR}",
                    self.url
                ),
            ));
        };
        self.tag_leading_from(&final_url)
    }

    /// The tag of the latest beta: the first pre-release that the feed of the
    /// index names, `<index>.atom`, where GitHub lists the newest first.
    fn latest_beta(&self) -> CliResult<String> {
        let feed = format!("{}.atom", self.url.strip_suffix('/').unwrap_or(&self.url));
        if let Some(curl) = root::find("curl") {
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
                ])
                .arg(&feed)
                .output()
                .map_err(|error| CliError::failure(format!("could not run curl: {error}")))?;
            if !output.status.success() {
                return Err(CliError::with_details(
                    format!("could not read the releases at {feed}"),
                    String::from_utf8_lossy(&output.stderr).trim(),
                )
                .help(MIRROR));
            }
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else if let Some(wget) = root::find("wget") {
            let output = Command::new(wget)
                .args([
                    "--max-redirect=10",
                    "--tries=3",
                    "--timeout=30",
                    "--user-agent=rbm-installer",
                    "--output-document=-",
                ])
                .arg(&feed)
                .output()
                .map_err(|error| CliError::failure(format!("could not run wget: {error}")))?;
            if !output.status.success() {
                return Err(CliError::with_details(
                    format!("could not read the releases at {feed}"),
                    String::from_utf8_lossy(&output.stderr).trim(),
                )
                .help(MIRROR));
            }
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else {
            Err(CliError::with_help(
                "curl or wget is required to find the latest rbm beta",
                format!(
                    "or download a release from {} and run its install.sh; {MIRROR}",
                    self.url
                ),
            ))
        }
        .and_then(|body| {
            tags_in(&body)
                .find(|tag| Version::parse(tag).is_some_and(|version| version.is_prerelease()))
                .map(str::to_string)
                .ok_or_else(|| {
                    CliError::failure(format!("no rbm beta has been published at {}", self.url))
                })
        })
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

/// The tags a feed names, in its order: each entry links to the page of its
/// release under `/releases/tag/`.
fn tags_in(feed: &str) -> impl Iterator<Item = &str> {
    feed.match_indices(TAG)
        .map(|(at, _)| &feed[at + TAG.len()..])
        .filter_map(|rest| rest.split(['"', '<']).next().filter(|tag| !tag.is_empty()))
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
    fn a_version_reads_as_a_tag_does_and_orders_a_pre_release_first() {
        assert_eq!(Version::parse("0.1.0"), Version::parse("v0.1.0"));
        assert!(Version::parse("0.1.0") > Version::parse("v0.1.0-rc.1"));
        assert!(Version::parse("0.1.10") > Version::parse("0.1.9"));
        assert!(Version::parse("v1.0.0") > Version::parse("v0.99.99"));
        // The order of semver: a pre-release comes before its release, and
        // its identifiers are compared one by one.
        let ordered = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
        ];
        for pair in ordered.windows(2) {
            assert!(
                Version::parse(pair[0]) < Version::parse(pair[1]),
                "{} before {}",
                pair[0],
                pair[1]
            );
        }
        for text in [
            "",
            "v1",
            "0.1",
            "0.1.0.1",
            "0.1.x",
            "v0.1.0 ",
            "0.1.0-",
            "0.1.0-beta..1",
            "0.1.0-rc!",
        ] {
            assert_eq!(None, Version::parse(text), "{text:?}");
        }
        assert_eq!("0.2.0", Version::parse("v0.2.0").unwrap().to_string());
        assert_eq!(
            "0.1.0-beta.12",
            Version::parse("v0.1.0-beta.12").unwrap().to_string()
        );
        assert!(Version::parse("v0.1.0-beta.12").unwrap().is_prerelease());
        assert!(!Version::parse("v0.1.0").unwrap().is_prerelease());
    }

    #[test]
    fn a_named_channel_installs_what_is_latest_in_it_whatever_runs() {
        let version = |text: &str| Version::parse(text);
        let release = version("v9.9.9").unwrap();
        assert_eq!(
            Decision::Replace,
            decision(version("0.1.0"), &release, false)
        );
        assert_eq!(Decision::Replace, decision(None, &release, false));
        assert_eq!(
            Decision::Latest,
            decision(version("v9.9.9"), &release, false)
        );
        // A newer rbm, a beta of a newer version or a build of the sources, is
        // left by a plain upgrade and replaced by a named one.
        assert_eq!(
            Decision::Newer,
            decision(version("9.9.10"), &release, false)
        );
        assert_eq!(
            Decision::Newer,
            decision(version("9.9.10-beta.2"), &release, false)
        );
        assert_eq!(
            Decision::Replace,
            decision(version("9.9.10"), &release, true)
        );
        assert_eq!(
            Decision::Replace,
            decision(version("9.9.10-beta.2"), &release, true)
        );
        // A beta of the same numbers is older than the release: a plain
        // upgrade replaces it.
        assert_eq!(
            Decision::Replace,
            decision(version("9.9.9-beta.2"), &release, false)
        );
        let beta = version("v9.9.9-beta.2").unwrap();
        assert_eq!(
            Decision::Latest,
            decision(version("9.9.9-beta.2"), &beta, true)
        );
        assert_eq!(Decision::Replace, decision(version("9.9.9"), &beta, true));
        assert_eq!(Decision::Replace, decision(version("10.0.0"), &beta, true));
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

    /// A feed as GitHub writes one: the newest first, a link to the page of
    /// the release in every entry.
    const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>tag:github.com,2008:Repository/1000000/v0.1.0</id>
    <updated>2026-12-27T12:00:00Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/unnc-aim/rbm/releases/tag/v0.1.0"/>
    <title>rbm v0.1.0</title>
  </entry>
  <entry>
    <id>tag:github.com,2008:Repository/1000000/v0.1.0-beta.12</id>
    <updated>2026-12-27T11:00:00Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/unnc-aim/rbm/releases/tag/v0.1.0-beta.12"/>
    <title>rbm v0.1.0-beta.12</title>
  </entry>
  <entry>
    <id>tag:github.com,2008:Repository/1000000/nightly-20261227</id>
    <link rel="alternate" type="text/html" href="https://github.com/unnc-aim/rbm/releases/tag/nightly-20261227"/>
    <title>rbm nightly-20261227</title>
  </entry>
</feed>
"#;

    #[test]
    fn the_latest_beta_is_the_first_pre_release_of_the_feed() {
        assert_eq!(
            tags_in(FEED).collect::<Vec<_>>(),
            ["v0.1.0", "v0.1.0-beta.12", "nightly-20261227"]
        );
        let beta = tags_in(FEED)
            .find(|tag| Version::parse(tag).is_some_and(|version| version.is_prerelease()));
        assert_eq!(Some("v0.1.0-beta.12"), beta);
        assert_eq!(None, tags_in("<feed></feed>").next());
        assert_eq!(None, tags_in(TAG).next());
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
