//! `rbm.toml`: what a directory wants the service manager to run, systemd on
//! Linux and launchd on macOS.
//!
//! One file sits at the root of a workspace, and every command works on the
//! nearest one, in the current directory or the nearest directory above it.
//!
//! A file may point at directories below it that have a file of their own:
//!
//! ```toml
//! submodules = ["perception", "driver_ws"]
//! ```
//!
//! A command that takes no service names then covers those too, and from inside
//! such a directory every service of the family, the files above included, can
//! still be named. See [`Workspace::tree`] and [`Family`].
//!
//! [`edit`] changes a file in place, keeping what its author wrote around the
//! change: comments, order and quoting all survive.
//!
//! A file is for one manager, its [`Flavour`]: the one its `[systemd]` or
//! `[launchd]` section names, and the one of the machine where neither does.

pub(super) mod edit;

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use uzers::os::unix::UserExt;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::cli::error::{CliError, CliResult};

/// The conventional file name, looked for in the current directory and above.
pub const FILE_NAME: &str = "rbm.toml";
/// The file of the whole machine, which `--global` selects: in a directory of
/// its own under `/etc`.
pub const SYSTEM_FILE: &str = "/etc/rbm/rbm.toml";
/// Where systemd keeps units, unless a file names another directory.
pub const DEFAULT_UNIT_DIR: &str = "/etc/systemd/system";
/// Where launchd keeps the plists of its daemons, unless a file names another
/// directory.
pub const DEFAULT_PLIST_DIR: &str = "/Library/LaunchDaemons";
/// Where the services write their logs under launchd, which has no journal,
/// unless a file names another directory.
pub const DEFAULT_LOG_DIR: &str = "/Library/Logs/rbm";
/// The shell a service runs with when its account says nothing usable, or
/// says `nologin`.
pub(crate) const BASH: &str = "/bin/bash";
/// The unit type every service becomes.
const SUFFIX: &str = ".service";

/// Which service manager runs the services of a file, and so which file is
/// written for each: a unit for systemd, a plist for launchd.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavour {
    Systemd,
    Launchd,
}

impl Flavour {
    /// The manager of the machine rbm was built for.
    pub fn machine() -> Self {
        if cfg!(target_os = "macos") {
            Self::Launchd
        } else {
            Self::Systemd
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Systemd => "systemd",
            Self::Launchd => "launchd",
        }
    }

    /// What a service is called by its manager: `talker.service` for systemd,
    /// and `talker` for launchd, where the suffix means nothing.
    pub fn identity(self, name: &str) -> String {
        match self {
            Self::Systemd => unit_file_name(name),
            Self::Launchd => stem(name).to_string(),
        }
    }

    /// The file of a service, by the name its manager knows it under.
    pub fn file_name(self, unit: &str) -> String {
        match self {
            Self::Systemd => unit.to_string(),
            Self::Launchd => format!("{unit}.plist"),
        }
    }

    /// The program the manager is talked to.
    pub fn program(self) -> &'static str {
        match self {
            Self::Systemd => "systemctl",
            Self::Launchd => "launchctl",
        }
    }

    /// The environment variable that names a stand-in for that program, as
    /// the tests have one.
    pub fn stand_in(self) -> &'static str {
        match self {
            Self::Systemd => "RBM_SYSTEMCTL",
            Self::Launchd => "RBM_LAUNCHCTL",
        }
    }
}

impl std::fmt::Display for Flavour {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name())
    }
}

/// One `rbm.toml`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    /// Directories below this one that have an `rbm.toml` of their own, at
    /// any depth.
    #[serde(default)]
    pub submodules: Vec<PathBuf>,
    #[serde(default)]
    pub systemd: Systemd,
    /// For launchd instead, on macOS: where the plists go, and the logs.
    #[serde(default)]
    pub launchd: Launchd,
    /// What `rbm apply` waits for after it starts a service.
    #[serde(default)]
    pub apply: Apply,
    /// What every service of the file takes, its variables included, unless
    /// the service says otherwise.
    #[serde(default)]
    pub default: Defaults,
    /// The services of the file, a `[[services]]` table each.
    #[serde(default)]
    pub services: Vec<Service>,
}

/// What `rbm apply` waits for after it starts a service.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Apply {
    /// How long apply waits to see that a service it started stays up; the
    /// key is `confirm_sec`, and `None` where the file does not say.
    #[serde(rename = "confirm_sec", deserialize_with = "seconds")]
    pub confirm_sec: Option<u32>,
}

impl Apply {
    /// How long apply waits, as the file says it, or 2 seconds.
    pub fn confirm(&self) -> Duration {
        Duration::from_secs(u64::from(self.confirm_sec.unwrap_or(DEFAULT_CONFIRM_SEC)))
    }
}

/// How long apply waits for a service to stay up where the file says nothing.
pub const DEFAULT_CONFIRM_SEC: u32 = 2;

/// The most apply waits, in seconds: longer than a boot, shorter than a day.
const MOST_CONFIRM_SEC: u32 = 600;

/// `confirm_sec`: a whole number of seconds from 0 to [`MOST_CONFIRM_SEC`],
/// refused with the place of the value where it is not.
fn seconds<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<u32>::deserialize(deserializer)?;
    match value {
        Some(value) if value > MOST_CONFIRM_SEC => Err(serde::de::Error::custom(format!(
            "`confirm_sec` is {value}, and at most {MOST_CONFIRM_SEC}"
        ))),
        _ => Ok(value),
    }
}

/// Where the unit files go and what brings them up at boot.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Systemd {
    pub unit_dir: Option<PathBuf>,
    pub wanted_by: Option<String>,
}

/// Where launchd keeps the services of a file, and where they write their
/// logs. A file has this section or `[systemd]`, not both.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Launchd {
    pub plist_dir: Option<PathBuf>,
    pub log_dir: Option<PathBuf>,
}

/// The identity, the restart policy, the source scripts and the variables the
/// services of a file share, until one of them says otherwise.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Defaults {
    pub user: Option<String>,
    pub group: Option<String>,
    pub home: Option<PathBuf>,
    pub shell: Option<PathBuf>,
    pub restart: Option<String>,
    pub restart_sec: Option<Variable>,
    /// Scripts a shell sources before it runs the command.
    pub source_scripts: Option<Vec<String>>,
    /// Variables for every service, as `environment = { KEY = "value" }` or
    /// as `environment.KEY = "value"` on lines of their own.
    pub environment: IndexMap<String, Variable>,
}

/// One service. It runs where its file is.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    /// The systemd unit under systemd, `name.service`, and the label under
    /// launchd, `name`: the name it is called by.
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Units that must be up first; services of the same file.
    #[serde(default)]
    pub requires: Vec<String>,
    /// Settings of the `[Service]` section of the unit, as systemd takes
    /// them: a line each, in the order written.
    #[serde(default)]
    pub options: IndexMap<String, Variable>,
    /// Keys of the `[Unit]` section, as systemd names them: `unit.After =
    /// "a.service"`, a `Key=` line each, in the order written.
    #[serde(default)]
    pub unit: IndexMap<String, Words>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub home: Option<PathBuf>,
    /// Replaces the `source_scripts` of `[default]` for this service.
    #[serde(default)]
    pub source_scripts: Option<Vec<String>>,
    /// Variables in addition to those of `[default]`, or in place of their
    /// values.
    #[serde(default)]
    pub environment: IndexMap<String, Variable>,
    /// `Restart=` of this unit, in place of what `[default]` says.
    #[serde(default)]
    pub restart: Option<String>,
    /// `RestartSec=` of this unit, in place of what `[default]` says.
    #[serde(default)]
    pub restart_sec: Option<Variable>,
    /// `manual`: started only when named, and not on boot.
    #[serde(default)]
    pub start: Policy,
    /// `manual`: stopped, disabled or removed only when named, and left
    /// running by `apply` unless its unit file changed.
    #[serde(default)]
    pub stop: Policy,
    #[serde(default = "yes")]
    pub enable: bool,
    /// What makes the service healthy: `[services.health]`, with a check at
    /// the least.
    #[serde(default)]
    pub health: Option<Health>,
}

/// What makes a service healthy, in the way of Docker's HEALTHCHECK: the
/// checks it runs, how often and for how long, and how many failed runs in a
/// row make it unhealthy.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Health {
    /// How often the checks run; `None` where the file says nothing.
    #[serde(default)]
    pub interval_sec: Option<u32>,
    /// How long one run may take.
    #[serde(default)]
    pub timeout_sec: Option<u32>,
    /// How many runs failed in a row make the service unhealthy.
    #[serde(default)]
    pub retries: Option<u32>,
    /// Failures this long after a start do not count.
    #[serde(rename = "start_period_sec", default)]
    pub start_period_sec: Option<u32>,
    /// What the service is asked, a table each with one key; every one has to
    /// pass.
    pub checks: Vec<Check>,
}

impl Health {
    /// How often the checks run, as the file says, or every 10 seconds.
    pub fn interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.interval_sec.unwrap_or(DEFAULT_INTERVAL_SEC)))
    }

    /// How long one run may take, as the file says, or 5 seconds.
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(u64::from(self.timeout_sec.unwrap_or(DEFAULT_TIMEOUT_SEC)))
    }

    /// How many runs failed in a row make the service unhealthy, as the file
    /// says, or 3.
    pub fn retries(&self) -> u32 {
        self.retries.unwrap_or(DEFAULT_RETRIES)
    }

    /// Failures this long after a start do not count: nothing unless the file
    /// says so.
    pub fn start_period(&self) -> Duration {
        Duration::from_secs(u64::from(
            self.start_period_sec.unwrap_or(DEFAULT_START_PERIOD_SEC),
        ))
    }

    /// How long the service has to become healthy: the start period, and
    /// `retries` intervals after it.
    pub fn budget(&self) -> Duration {
        self.start_period() + self.interval() * self.retries()
    }
}

/// Where `[services.health]` stops saying nothing.
pub const DEFAULT_INTERVAL_SEC: u32 = 10;
pub const DEFAULT_TIMEOUT_SEC: u32 = 5;
pub const DEFAULT_RETRIES: u32 = 3;
pub const DEFAULT_START_PERIOD_SEC: u32 = 0;

/// The keys of `[services.health]` that take seconds, with the least and the
/// most each takes.
const SECONDS: [(&str, u32, u32); 3] = [
    ("interval_sec", 1, 3600),
    ("timeout_sec", 1, 300),
    ("start_period_sec", 0, 3600),
];
/// The least and the most `retries` takes.
const RETRIES: (u32, u32) = (1, 100);

/// One check of a service, by the one key its table is written with. A check
/// of names takes one, or an array of which any one passes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// `log`: a line of the service's log since it was started holds one of
    /// these.
    Log(Words),
    /// `log_unhealthy`: a line like this makes the service unhealthy at once.
    LogUnhealthy(Words),
    /// `node`: a ROS node that is up.
    Node(Words),
    /// `topic`: a topic that is there.
    Topic(Words),
    /// `service`: a ROS service that is there.
    Service(Words),
    /// `action`: a ROS 2 action that is there.
    Action(Words),
    /// `port`: a TCP port that answers.
    Port(Port),
    /// `url`: an address a GET answers with 200 to 399.
    Url(String),
    /// `command`: a line that exits with 0.
    Command(String),
}

impl Check {
    /// What the check looks at, as a sentence names it: `topic /joint_states`,
    /// `port 8765`, `log "EtherCAT connected"`. Names come in the order
    /// written, `or` between them, as any one passes.
    pub fn said(&self) -> String {
        let names = |names: &[String], quoted: bool| {
            names
                .iter()
                .map(|name| {
                    if quoted {
                        format!("\"{name}\"")
                    } else {
                        name.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(" or ")
        };
        match self {
            Self::Log(words) => format!("log {}", names(&words.0, true)),
            Self::LogUnhealthy(words) => format!("log {}", names(&words.0, true)),
            Self::Node(words) => format!("node {}", names(&words.0, false)),
            Self::Topic(words) => format!("topic {}", names(&words.0, false)),
            Self::Service(words) => format!("service {}", names(&words.0, false)),
            Self::Action(words) => format!("action {}", names(&words.0, false)),
            Self::Port(Port::Local(port)) => format!("port {port}"),
            Self::Port(Port::At { host, port }) => format!("port {host}:{port}"),
            Self::Url(url) => format!("url {url}"),
            Self::Command(command) => format!("command `{command}`"),
        }
    }
}

/// The keys a check is written with, one of them.
pub const CHECK_KEYS: [&str; 9] = [
    "log",
    "log_unhealthy",
    "node",
    "topic",
    "service",
    "action",
    "port",
    "url",
    "command",
];

impl<'de> Deserialize<'de> for Check {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// A check as written, whichever key it has.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Written {
            log: Option<Words>,
            log_unhealthy: Option<Words>,
            node: Option<Words>,
            topic: Option<Words>,
            service: Option<Words>,
            action: Option<Words>,
            port: Option<Port>,
            url: Option<String>,
            command: Option<String>,
        }
        let written = Written::deserialize(deserializer)?;
        // That exactly one key is written is said by the file's check, at the
        // place of the key; here the first is taken.
        [
            written.log.map(Self::Log),
            written.log_unhealthy.map(Self::LogUnhealthy),
            written.node.map(Self::Node),
            written.topic.map(Self::Topic),
            written.service.map(Self::Service),
            written.action.map(Self::Action),
            written.port.map(Self::Port),
            written.url.map(Self::Url),
            written.command.map(Self::Command),
        ]
        .into_iter()
        .find_map(|key| key)
        .ok_or_else(|| serde::de::Error::custom("a check has one key"))
    }
}

/// A TCP port: a number, a port of localhost; or `HOST:PORT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Port {
    Local(u16),
    At { host: String, port: u16 },
}

impl<'de> Deserialize<'de> for Port {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl serde::de::Visitor<'_> for Visitor {
            type Value = Port;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a port number or `HOST:PORT`")
            }

            fn visit_i64<E: serde::de::Error>(self, number: i64) -> Result<Port, E> {
                self.visit_u64(u64::try_from(number).unwrap_or(u64::MAX))
            }

            fn visit_u64<E: serde::de::Error>(self, number: u64) -> Result<Port, E> {
                let port = u16::try_from(number)
                    .ok()
                    .filter(|port| *port > 0)
                    .ok_or_else(|| E::custom("a port is from 1 to 65535"))?;
                Ok(Port::Local(port))
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Port, E> {
                let port = |port: &str| {
                    port.parse::<u16>()
                        .ok()
                        .filter(|port| *port > 0)
                        .ok_or_else(|| E::custom(format!("`{text}` is no port")))
                };
                // A bare number is a port of localhost; an address in
                // brackets is IPv6, as `[::1]:8765`.
                match text.rsplit_once(':') {
                    None => port(text).map(Port::Local),
                    Some((host, port_text)) => {
                        let host = host.trim_start_matches('[').trim_end_matches(']');
                        if host.is_empty() {
                            return Err(E::custom(format!("`{text}` names no host: HOST:PORT")));
                        }
                        Ok(Port::At {
                            host: host.to_string(),
                            port: port(port_text)?,
                        })
                    }
                }
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

/// Whether a service takes part in the commands that take no service names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Policy {
    #[default]
    Auto,
    Manual,
}

/// A variable or a setting as written: a string, an integer or a boolean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable(pub String);

impl<'de> Deserialize<'de> for Variable {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Variable;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a string, an integer or a boolean")
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Variable, E> {
                Ok(Variable(text.to_string()))
            }

            fn visit_i64<E: serde::de::Error>(self, number: i64) -> Result<Variable, E> {
                Ok(Variable(number.to_string()))
            }

            fn visit_u64<E: serde::de::Error>(self, number: u64) -> Result<Variable, E> {
                Ok(Variable(number.to_string()))
            }

            fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Variable, E> {
                Ok(Variable(value.to_string()))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

/// Names as written: a string, or an array of strings. The value of a key of
/// the `[Unit]` section holds the words of one `Key=` line, a space between
/// them; a check of a service holds names of which any one passes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words(pub Vec<String>);

impl<'de> Deserialize<'de> for Words {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Words;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a string or an array of strings")
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Words, E> {
                Ok(Words(vec![text.to_string()]))
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> Result<Words, A::Error> {
                let mut words = Vec::with_capacity(sequence.size_hint().unwrap_or(0));
                while let Some(word) = sequence.next_element::<String>()? {
                    words.push(word);
                }
                Ok(Words(words))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

/// The keys of the `[Unit]` section rbm writes itself, and what becomes of
/// each: a service cannot say them under `unit`, as no key is written twice.
const OWN_KEYS: [(&str, &str); 2] = [
    (
        "Description",
        "`description` of the service is written as `Description=`",
    ),
    (
        "Requires",
        "`requires` of the service is written as `Requires=`, and its names land in `After=`",
    ),
];

/// Whether `key` can name a key of the `[Unit]` section, as systemd names
/// them: letters and digits, starting with a capital letter.
fn is_unit_key(key: &str) -> bool {
    let mut characters = key.chars();
    characters
        .next()
        .is_some_and(|character| character.is_ascii_uppercase())
        && characters.all(|character| character.is_ascii_alphanumeric())
}

fn yes() -> bool {
    true
}

/// A service with everything filled in: the defaults of its file, and every
/// path absolute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// The unit file, `name.service`.
    pub unit: String,
    /// The name the service is called by on the command line.
    pub name: String,
    pub command: String,
    pub description: Option<String>,
    /// Where the service runs: the directory of its file.
    pub directory: PathBuf,
    pub requires: Vec<String>,
    /// The settings of the `[Service]` section, each a `Key=value` line.
    pub options: Vec<(String, String)>,
    /// The keys of the `[Unit]` section the service names under `unit`, in
    /// the order written: each a `Key=` line after those of rbm, except that
    /// the names of `After` and `Wants` join the lines of rbm.
    pub unit_keys: Vec<(String, Vec<String>)>,
    pub user: String,
    pub group: Option<String>,
    pub home: Option<PathBuf>,
    pub shell: PathBuf,
    pub source_scripts: Vec<PathBuf>,
    pub environment: Vec<(String, String)>,
    pub restart: String,
    pub restart_sec: String,
    pub wanted_by: String,
    pub start: Policy,
    pub stop: Policy,
    pub enable: bool,
    /// The manager of the service, and so the file that is written for it.
    pub flavour: Flavour,
    /// The directory of the unit files, or of the plists: a setting of the
    /// declaring file.
    pub unit_dir: PathBuf,
    /// Where the service writes its log under launchd.
    pub log_dir: PathBuf,
    /// The file that declares the service.
    pub origin: PathBuf,
    /// What makes the service healthy, where its file says: `[services.health]`.
    pub health: Option<Health>,
}

impl Unit {
    /// What the unit says of itself.
    pub fn summary(&self) -> &str {
        self.description.as_deref().unwrap_or(&self.unit)
    }
}

/// A file and the directory it is in.
#[derive(Debug, Clone)]
pub struct Workspace {
    pub directory: PathBuf,
    pub path: PathBuf,
    pub file: File,
}

/// Why a file was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub message: String,
    /// Where in the file, the offset of the first byte concerned.
    pub offset: Option<usize>,
    pub length: usize,
    /// What to do instead, when the refusal has something to say.
    pub help: Option<String>,
}

impl Workspace {
    /// Read and check the file at `path`; the error names it.
    pub fn open(path: &Path) -> CliResult<Workspace> {
        let text = std::fs::read_to_string(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CliError::with_help(
                    format!("there is no config at {}", path.display()),
                    "run `rbm init` there, or point at a config with `--config FILE`".to_string(),
                )
            } else {
                anyhow::Error::new(error)
                    .context(format!("could not read {}", path.display()))
                    .into()
            }
        })?;
        // The file as systemd and the unit files will name it, whatever
        // symlinks are on the way.
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let directory = path.parent().map(Path::to_path_buf).unwrap_or_default();
        Self::parse(&directory, &path, &text).map_err(|error| {
            let shown = path.display().to_string();
            let help = error.help.clone();
            let error = match error.offset {
                Some(offset) => {
                    let (line, column) = line_and_column(&text, offset);
                    CliError::with_details(
                        format!("{shown}:{}:{}: {}", line + 1, column + 1, error.message),
                        excerpt(&text, offset, error.length),
                    )
                }
                None => {
                    CliError::with_details(format!("{shown}: {}", error.message), String::new())
                }
            };
            // A refusal that says what to do instead keeps saying it.
            match help {
                Some(help) => error.help(help),
                None => error,
            }
        })
    }

    pub fn parse(directory: &Path, path: &Path, text: &str) -> Result<Workspace, ConfigError> {
        // With the place of every key and value, so that an error of the reader
        // points at the one it stops at.
        let document = toml_edit::Document::parse(text.to_owned())
            .map_err(|error: toml_edit::TomlError| refused(error.message(), error.span()))?;
        // The keys under `unit` are read off the document, which knows where
        // each of them is written.
        check_unit_keys(&document)?;
        check_health(&document)?;
        let file: File = toml_edit::de::from_document::<File>(document)
            .map_err(|error: toml_edit::de::Error| refused(error.message(), error.span()))?;
        let mut workspace = Workspace {
            directory: directory.to_path_buf(),
            path: path.to_path_buf(),
            file,
        };
        workspace.file.check(path)?;
        workspace.check_services()?;
        Ok(workspace)
    }

    fn check_services(&mut self) -> Result<(), ConfigError> {
        // What `requires` may name, settled before anything is rewritten.
        let declared: Vec<String> = self
            .file
            .services
            .iter()
            .map(|service| unit_file_name(&service.name))
            .collect();
        let mut seen = Vec::new();
        for service in &mut self.file.services {
            if service.name.trim().is_empty()
                || !service
                    .name
                    .starts_with(|character: char| character.is_ascii_alphanumeric())
                || !service.name.chars().all(|character| {
                    character.is_ascii_alphanumeric() || "_.@-".contains(character)
                })
            {
                return Err(ConfigError {
                    message: format!(
                        "`{}` is not a unit name: letters, digits, ., _, @ and -, not starting with a symbol",
                        service.name
                    ),
                    offset: None,
                    length: 0,
                    help: None,
                });
            }
            if Path::new(&service.name)
                .extension()
                .is_some_and(|extension| extension != "service")
            {
                return Err(ConfigError {
                    message: format!("{} is not a service unit", service.name),
                    offset: None,
                    length: 0,
                    help: None,
                });
            }
            if service.command.trim().is_empty() {
                return Err(ConfigError {
                    message: format!("{}: command must not be empty", service.name),
                    offset: None,
                    length: 0,
                    help: None,
                });
            }
            if service
                .description
                .as_ref()
                .is_some_and(|text| text.contains('\n'))
            {
                return Err(ConfigError {
                    message: format!("{}: description must fit on one line", service.name),
                    offset: None,
                    length: 0,
                    help: None,
                });
            }
            if let Some(key) = service.options.keys().find(|key| !is_setting_name(key)) {
                return Err(ConfigError {
                    message: format!("{key} is not the name of a setting"),
                    offset: None,
                    length: 0,
                    help: None,
                });
            }
            if let Some((key, _)) = service
                .options
                .iter()
                .find(|(_, value)| value.0.contains('\n'))
            {
                return Err(ConfigError {
                    message: format!(
                        "{}: the value of `{key}` must fit on one line",
                        service.name
                    ),
                    offset: None,
                    length: 0,
                    help: None,
                });
            }
            for (key, words) in &service.unit {
                let wrong = if words.0.iter().any(|word| word.contains('\n')) {
                    Some(format!(
                        "{}: the value of `unit.{key}` must fit on one line",
                        service.name
                    ))
                } else if words.0.is_empty() || words.0.iter().any(|word| word.trim().is_empty()) {
                    Some(format!("{}: `unit.{key}` must not be empty", service.name))
                } else {
                    None
                };
                if let Some(message) = wrong {
                    return Err(ConfigError {
                        message,
                        offset: None,
                        length: 0,
                        help: None,
                    });
                }
            }
            for script in service.source_scripts.iter().flatten() {
                if script.trim().is_empty() {
                    return Err(ConfigError {
                        message: format!("{}: source scripts must not be empty", service.name),
                        offset: None,
                        length: 0,
                        help: None,
                    });
                }
            }
            let invalid = service
                .environment
                .keys()
                .find(|key| !is_variable_name(key));
            if let Some(key) = invalid {
                return Err(ConfigError {
                    message: format!("{key} is not a variable name"),
                    offset: None,
                    length: 0,
                    help: None,
                });
            }
            let name = unit_file_name(&service.name);
            for dependency in &mut service.requires {
                if service.name == *dependency || name == *dependency {
                    return Err(ConfigError {
                        message: format!("{name} cannot require itself"),
                        offset: None,
                        length: 0,
                        help: None,
                    });
                }
                if !declared.contains(&unit_file_name(dependency)) {
                    return Err(ConfigError {
                        message: format!("{name} requires {dependency}, which is not defined"),
                        offset: None,
                        length: 0,
                        help: None,
                    });
                }
                *dependency = unit_file_name(dependency);
            }
            if seen.contains(&name) {
                return Err(ConfigError {
                    message: format!("{name} is defined twice"),
                    offset: None,
                    length: 0,
                    help: None,
                });
            }
            seen.push(name);
        }
        Ok(())
    }
}

/// Every key under `unit` is a key of the `[Unit]` section as systemd names
/// it, and none that rbm writes itself. The error points at the key and says
/// what to do instead.
fn check_unit_keys(document: &toml_edit::Document<String>) -> Result<(), ConfigError> {
    for service in service_tables(document) {
        let Some(unit) = service.get("unit").and_then(toml_edit::Item::as_table_like) else {
            continue;
        };
        for (name, _) in unit.iter() {
            let (message, help) = match OWN_KEYS.iter().find(|(own, _)| *own == name) {
                Some((_, becomes)) => (
                    format!("`unit.{name}` is written by rbm itself"),
                    (*becomes).to_string(),
                ),
                None if !is_unit_key(name) => (
                    format!("`{name}` is not the name of a key of the `[Unit]` section"),
                    "systemd names its keys with a capital letter first, as `After` and `BindsTo`"
                        .to_string(),
                ),
                None => continue,
            };
            let mut error = refused(&message, unit.key(name).and_then(toml_edit::Key::span));
            error.help = Some(help);
            return Err(error);
        }
    }
    Ok(())
}

/// The services of the document, as tables: written as `[[services]]` or as
/// inline tables of an array.
fn service_tables(document: &toml_edit::Document<String>) -> Vec<&dyn toml_edit::TableLike> {
    match document.get("services") {
        Some(toml_edit::Item::ArrayOfTables(services)) => services
            .iter()
            .map(|service| service as &dyn toml_edit::TableLike)
            .collect(),
        Some(toml_edit::Item::Value(toml_edit::Value::Array(services))) => services
            .iter()
            .filter_map(toml_edit::Value::as_inline_table)
            .map(|service| service as &dyn toml_edit::TableLike)
            .collect(),
        _ => Vec::new(),
    }
}

/// Why an https address is not checked by `url`.
const HTTPS: &str = "an https address is checked with a `command` check and curl";

/// What `[services.health]` says is read off the document, which knows where
/// each of its keys is written: a table without a check, a check with none or
/// two keys, a check that names nothing, an https address and a value out of
/// its range are refused at their place. What a wrong key or a wrong type is
/// the reader says, as it does anywhere else.
fn check_health(document: &toml_edit::Document<String>) -> Result<(), ConfigError> {
    for service in service_tables(document) {
        let Some(health) = service
            .get("health")
            .and_then(toml_edit::Item::as_table_like)
        else {
            continue;
        };
        let table = service.key("health").and_then(toml_edit::Key::span);
        for (key, least, most) in SECONDS {
            within(health, key, least, most)?;
        }
        within(health, "retries", RETRIES.0, RETRIES.1)?;
        let checks = health.get("checks");
        let none = match checks {
            None => true,
            Some(toml_edit::Item::ArrayOfTables(tables)) => tables.is_empty(),
            Some(toml_edit::Item::Value(toml_edit::Value::Array(values))) => values.is_empty(),
            Some(_) => false,
        };
        if none {
            return Err(refused("`[services.health]` names no check", table));
        }
        for (check, span) in checks.into_iter().flat_map(check_tables) {
            let keys: Vec<&str> = check.iter().map(|(key, _)| key).collect();
            let place = |key: &str| check.key(key).and_then(toml_edit::Key::span);
            match keys.as_slice() {
                [] => {
                    return Err(refused(
                        &format!(
                            "a check names none of {}",
                            CHECK_KEYS
                                .iter()
                                .map(|key| format!("`{key}`"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        span,
                    ));
                }
                [key] => {
                    let key = *key;
                    let Some(value) = check.get(key).and_then(toml_edit::Item::as_value) else {
                        continue;
                    };
                    let names = |text: &str| format!("`{key}` {text}");
                    if key == "url"
                        && let Some(url) = value.as_str()
                        && url.starts_with("https://")
                    {
                        return Err(refused(HTTPS, value.span()));
                    }
                    if key == "url"
                        && let Some(url) = value.as_str()
                        && !url.starts_with("http://")
                    {
                        return Err(refused(
                            &names("takes an http address, as `http://localhost:8765/`"),
                            value.span(),
                        ));
                    }
                    // A string that is nothing, or an array of nothing.
                    let empty = |text: &str| text.trim().is_empty();
                    let nothing = match value.as_str() {
                        Some(text) => empty(text),
                        None => value.as_array().is_some_and(|values| {
                            values.is_empty()
                                || values.iter().all(|value| value.as_str().is_some_and(empty))
                        }),
                    };
                    if nothing {
                        return Err(refused(&names("names nothing"), value.span()));
                    }
                }
                _ => {
                    return Err(refused(
                        &format!(
                            "`{}` and `{}` name two checks; a check has one key",
                            keys[0], keys[1]
                        ),
                        place(keys[1]),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The checks of a `[services.health]` table, each with the span of its
/// table: written as `[[services.health.checks]]` or as inline tables.
fn check_tables(
    checks: &toml_edit::Item,
) -> Vec<(&dyn toml_edit::TableLike, Option<std::ops::Range<usize>>)> {
    match checks {
        toml_edit::Item::ArrayOfTables(tables) => tables
            .iter()
            .map(|table| (table as &dyn toml_edit::TableLike, table.span()))
            .collect(),
        toml_edit::Item::Value(toml_edit::Value::Array(values)) => values
            .iter()
            .filter_map(|value| {
                value
                    .as_inline_table()
                    .map(|table| (table as &dyn toml_edit::TableLike, table.span()))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// That the whole number `key` of `table` is from `least` to `most`, refused
/// at the value where it is not.
fn within(
    table: &dyn toml_edit::TableLike,
    key: &str,
    least: u32,
    most: u32,
) -> Result<(), ConfigError> {
    let Some(value) = table.get(key).and_then(toml_edit::Item::as_value) else {
        return Ok(());
    };
    match value.as_integer() {
        Some(number) if number < i64::from(least) || number > i64::from(most) => {
            let from = if least > 0 {
                format!("from {least} to {most}")
            } else {
                format!("at most {most}")
            };
            Err(refused(
                &format!("`{key}` is {number}, and {from}"),
                value.span(),
            ))
        }
        _ => Ok(()),
    }
}

impl Systemd {
    /// Whether the file has a `[systemd]` section that says anything.
    fn given(&self) -> bool {
        self.unit_dir.is_some() || self.wanted_by.is_some()
    }

    fn unit_dir_or_default(&self) -> PathBuf {
        self.unit_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from(DEFAULT_UNIT_DIR))
    }
}

impl Launchd {
    /// Whether the file has a `[launchd]` section that says anything.
    fn given(&self) -> bool {
        self.plist_dir.is_some() || self.log_dir.is_some()
    }

    fn plist_dir_or_default(&self) -> PathBuf {
        self.plist_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from(DEFAULT_PLIST_DIR))
    }

    fn log_dir_or_default(&self) -> PathBuf {
        self.log_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from(DEFAULT_LOG_DIR))
    }
}

impl File {
    /// What only shows when the file is read as a whole.
    fn check(&self, path: &Path) -> Result<(), ConfigError> {
        for script in self.default.source_scripts.iter().flatten() {
            if script.trim().is_empty() {
                return Err(ConfigError {
                    message: "source scripts must not be empty".to_string(),
                    offset: None,
                    length: 0,
                    help: None,
                });
            }
        }
        if let Some(key) = self
            .default
            .environment
            .keys()
            .find(|key| !is_variable_name(key))
        {
            return Err(ConfigError {
                message: format!("{key} is not a variable name"),
                offset: None,
                length: 0,
                help: None,
            });
        }
        // A submodule is named by its path below the file, at any depth: as
        // `perception` or as `src/driver_ws`. A leading `./` is harmless.
        let outside = self.submodules.iter().find(|submodule| {
            let mut components = directories_of(submodule);
            !matches!(components.next(), Some(std::path::Component::Normal(_)))
                || components.any(|component| !matches!(component, std::path::Component::Normal(_)))
        });
        if let Some(submodule) = outside {
            return Err(ConfigError {
                message: format!(
                    "submodule `{}` is not a directory below {}",
                    submodule.display(),
                    path.parent().unwrap_or(path).display()
                ),
                offset: None,
                length: 0,
                help: None,
            });
        }
        if self.systemd.given() && self.launchd.given() {
            return Err(ConfigError {
                message: "the file has a `[systemd]` section and a `[launchd]` one: it is for one manager".to_string(),
                offset: None,
                length: 0,
                help: None,
            });
        }
        // A file for launchd by what it says, or by the machine it is on.
        if self.launchd.given() || (!self.systemd.given() && Flavour::machine() == Flavour::Launchd)
        {
            self.check_for_launchd(path)?;
        }
        Ok(())
    }

    /// What a file for launchd cannot say: launchd has no settings to pass
    /// on, the two restart policies it knows, a plain number of seconds, and
    /// no `--` in the note rbm writes, as an XML comment holds none.
    fn check_for_launchd(&self, path: &Path) -> Result<(), ConfigError> {
        let refused = |message: String| ConfigError {
            message,
            offset: None,
            length: 0,
            help: None,
        };
        if path.display().to_string().contains("--") {
            return Err(refused(format!(
                "{} has `--` in its path, which the note rbm writes into a plist cannot hold",
                path.display()
            )));
        }
        for service in &self.services {
            let of = |message: String| refused(format!("{}: {message}", service.name));
            if let Some(key) = service.options.keys().next() {
                return Err(of(format!(
                    "`options` are settings of systemd; launchd has none, `{key}` included"
                )));
            }
            if let Some(key) = service.unit.keys().next() {
                return Err(of(format!(
                    "`unit.{key}` is a key of systemd's `[Unit]` section; launchd has none"
                )));
            }
            let restart = filled(service.restart.as_deref(), "on-failure");
            if !matches!(restart.as_str(), "always" | "on-failure" | "never" | "no") {
                return Err(of(format!(
                    "`restart = \"{restart}\"` is a policy of systemd; under launchd it is always, on-failure or never"
                )));
            }
            let seconds = service
                .restart_sec
                .as_ref()
                .or(self.default.restart_sec.as_ref())
                .map_or("3", |value| value.0.as_str());
            if seconds.trim().parse::<u32>().is_err() {
                return Err(of(format!(
                    "`restart_sec = \"{seconds}\"` is a time of systemd; under launchd it is a number of seconds"
                )));
            }
        }
        Ok(())
    }
}

impl Workspace {
    /// The file in `start` or in the nearest directory above it; the error
    /// says how to get one when there is none.
    pub fn nearest(start: &Path) -> CliResult<Workspace> {
        Self::above(start)?.ok_or_else(|| {
            CliError::with_help(
                format!(
                    "no {FILE_NAME} was found in {} or any directory above it",
                    start.display()
                ),
                "run `rbm init` here to create one, or select one with `--config FILE`, `--user` or `--global`"
                    .to_string(),
            )
        })
    }

    /// The nearest file at `start` or above it, when there is one; the walk
    /// stops once the filesystem changes.
    pub fn above(start: &Path) -> CliResult<Option<Workspace>> {
        let start = std::fs::canonicalize(start).unwrap_or_else(|_| start.to_path_buf());
        let mut directory = Some(start.as_path());
        while let Some(current) = directory {
            let candidate = current.join(FILE_NAME);
            if candidate.is_file() {
                return Workspace::open(&candidate).map(Some);
            }
            directory = parent_on_the_same_filesystem(current);
        }
        Ok(None)
    }

    /// The identity of the file, the same whichever way it is reached.
    pub fn key(&self) -> PathBuf {
        std::fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone())
    }

    /// The manager the file is for: the one its sections name, else the one
    /// of the machine.
    pub fn flavour(&self) -> Flavour {
        match (self.file.systemd.given(), self.file.launchd.given()) {
            (_, true) => Flavour::Launchd,
            (true, false) => Flavour::Systemd,
            (false, false) => Flavour::machine(),
        }
    }

    /// The directory of the unit files under systemd, and of the plists under
    /// launchd: what the file says, else the default.
    pub fn unit_dir(&self) -> PathBuf {
        match self.flavour() {
            Flavour::Systemd => self.file.systemd.unit_dir_or_default(),
            Flavour::Launchd => self.file.launchd.plist_dir_or_default(),
        }
    }

    /// Where the services write their logs under launchd: what the file says,
    /// else the default.
    pub fn log_dir(&self) -> PathBuf {
        self.file.launchd.log_dir_or_default()
    }

    pub fn services(&self) -> &[Service] {
        &self.file.services
    }

    /// The scripts every service of the file sources by default, absolute.
    pub fn source_scripts(&self) -> Vec<PathBuf> {
        self.file
            .default
            .source_scripts
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|script| self.directory.join(script))
            .collect()
    }

    /// The service called `selector`, with or without the suffix.
    pub fn find(&self, selector: &str) -> Option<&Service> {
        self.file
            .services
            .iter()
            .find(|service| unit_file_name(&service.name) == unit_file_name(selector))
    }

    /// Every service, filled in.
    pub fn units(&self) -> Vec<Unit> {
        self.file
            .services
            .iter()
            .map(|service| self.resolve(service))
            .collect()
    }

    /// Fill a service in from the defaults of the file and the machine. It
    /// runs where its file is, and its account is the one named, or whoever
    /// runs rbm: the user who asked for root when root runs it.
    pub fn resolve(&self, service: &Service) -> Unit {
        let defaults = &self.file.default;
        let user = service
            .user
            .as_deref()
            .or(defaults.user.as_deref())
            .map_or_else(invoking_user, String::from);
        let account = uzers::get_user_by_name(&user);
        let mut environment: IndexMap<String, String> = defaults
            .environment
            .iter()
            .map(|(key, value)| (key.clone(), value.0.clone()))
            .collect();
        environment.extend(
            service
                .environment
                .iter()
                .map(|(key, value)| (key.clone(), value.0.clone())),
        );
        Unit {
            unit: unit_file_name(&service.name),
            name: stem(&service.name).to_string(),
            command: service.command.clone(),
            description: service.description.clone(),
            directory: self.directory.clone(),
            requires: service
                .requires
                .iter()
                .map(|required| self.flavour().identity(required))
                .collect(),
            options: service
                .options
                .iter()
                .map(|(key, value)| (key.clone(), value.0.clone()))
                .collect(),
            unit_keys: service
                .unit
                .iter()
                .map(|(key, words)| (key.clone(), words.0.clone()))
                .collect(),
            group: service
                .group
                .as_deref()
                .or(defaults.group.as_deref())
                .map(String::from)
                .or_else(|| account.as_ref().and_then(group_of)),
            home: service
                .home
                .clone()
                .or_else(|| defaults.home.clone())
                .or_else(|| account.as_ref().map(|user| PathBuf::from(user.home_dir()))),
            shell: defaults.shell.clone().unwrap_or_else(|| {
                shell_of(account.as_ref().map(|user| PathBuf::from(user.shell())))
            }),
            source_scripts: service
                .source_scripts
                .as_deref()
                .or(defaults.source_scripts.as_deref())
                .unwrap_or(&[])
                .iter()
                .map(|script| self.directory.join(script))
                .collect(),
            environment: environment.into_iter().collect(),
            restart: filled(
                service.restart.as_deref().or(defaults.restart.as_deref()),
                "on-failure",
            ),
            restart_sec: filled(
                service
                    .restart_sec
                    .as_ref()
                    .or(defaults.restart_sec.as_ref())
                    .map(|value| value.0.as_str()),
                "3",
            ),
            wanted_by: self
                .file
                .systemd
                .wanted_by
                .clone()
                .unwrap_or_else(|| "multi-user.target".to_string()),
            start: service.start,
            stop: service.stop,
            enable: service.enable,
            flavour: self.flavour(),
            unit_dir: self.unit_dir(),
            log_dir: self.log_dir(),
            origin: self.key(),
            user,
            health: service.health.clone(),
        }
    }

    /// This workspace and, below it, every registered one that has a file, in
    /// the order they are registered. What is wrong with one of them goes to
    /// `notes`: the rest is still returned.
    pub fn tree(&self, notes: &mut Vec<String>) -> CliResult<Vec<Workspace>> {
        let mut members = Vec::new();
        collect(self, notes, &mut HashSet::new(), 0, &mut members)?;
        Ok(members)
    }
}

/// `workspace`, then what it registers, each one taken once. What is wrong
/// with one of them goes to `notes`: the rest is still collected.
fn collect(
    workspace: &Workspace,
    notes: &mut Vec<String>,
    seen: &mut HashSet<PathBuf>,
    depth: usize,
    members: &mut Vec<Workspace>,
) -> CliResult<()> {
    if !seen.insert(workspace.key()) {
        return Ok(());
    }
    members.push(workspace.clone());
    // Symlinks can lead back up; a workspace is only taken once anyway.
    if depth >= 32 {
        notes.push(format!(
            "stopped following submodules below {}",
            workspace.directory.display()
        ));
        return Ok(());
    }
    for submodule in &workspace.file.submodules {
        let directory = workspace.directory.join(submodule);
        let path = directory.join(FILE_NAME);
        if !path.is_file() {
            notes.push(format!(
                "submodule `{}` has no {FILE_NAME} in {}",
                submodule.display(),
                directory.display()
            ));
            continue;
        }
        match Workspace::open(&path) {
            Ok(registered) => collect(&registered, notes, seen, depth + 1, members)?,
            Err(error) => notes.push(format!(
                "submodule `{}` was skipped: {}",
                submodule.display(),
                error.message()
            )),
        }
    }
    Ok(())
}

impl Family {
    /// The family of a workspace: itself with the submodules it registers,
    /// then every file above it with what those register.
    pub fn from(own: Workspace) -> CliResult<Family> {
        let mut notes = Vec::new();
        let tree = own.tree(&mut notes)?;
        let mut seen: HashSet<PathBuf> = tree.iter().map(Workspace::key).collect();
        let mut others = Vec::new();
        let mut directory = parent_on_the_same_filesystem(own.directory.as_path());
        while let Some(current) = directory {
            let path = current.join(FILE_NAME);
            if path.is_file() {
                match Workspace::open(&path) {
                    Ok(above) => {
                        let mut extended = Vec::new();
                        collect(&above, &mut notes, &mut seen, 0, &mut extended)?;
                        others.extend(extended);
                    }
                    Err(error) => notes.push(format!(
                        "{} was skipped: {}",
                        path.display(),
                        error.message()
                    )),
                }
            }
            directory = parent_on_the_same_filesystem(current);
        }
        Ok(Family {
            own,
            tree,
            others,
            notes,
        })
    }

    /// A workspace on its own, as `--config FILE` selects one: nothing is
    /// registered below it, and nothing is taken from above.
    pub fn alone(own: Workspace) -> Family {
        Family {
            tree: vec![own.clone()],
            own,
            others: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Every workspace of the family, the ones commands act on first.
    pub fn members(&self) -> impl Iterator<Item = &Workspace> {
        self.tree.iter().chain(self.others.iter())
    }

    /// The workspace declaring the service called `selector`. A name that
    /// more than one of them uses is refused: running `rbm` in one of their
    /// directories says which is meant.
    pub fn find(&self, selector: &str) -> CliResult<(&Workspace, &Service)> {
        let mut found = self
            .members()
            .filter_map(|workspace| workspace.find(selector).map(|service| (workspace, service)));
        let Some(first) = found.next() else {
            let names: Vec<&str> = self
                .members()
                .flat_map(|workspace| {
                    workspace
                        .file
                        .services
                        .iter()
                        .map(|service| stem(&service.name))
                })
                .collect();
            let suggestion = match crate::cli::completions::engine::matching::closest(
                names.iter().copied(),
                selector,
            ) {
                Some(closest) => format!("did you mean `{closest}`? "),
                None => String::new(),
            };
            return Err(CliError::with_help(
                format!(
                    "there is no service '{selector}' in {} or above it",
                    self.own.path.display()
                ),
                format!("{suggestion}the services are: {}", names.join(", ")),
            ));
        };
        match found.next() {
            Some(second) => Err(CliError::with_help(
                format!(
                    "'{selector}' is declared twice: in {} and {}",
                    first.0.path.display(),
                    second.0.path.display()
                ),
                "run the command in one of those directories".to_string(),
            )),
            None => Ok(first),
        }
    }

    /// Every directory the family writes unit files to.
    pub fn unit_dirs(&self) -> Vec<PathBuf> {
        let mut directories: Vec<PathBuf> = self.members().map(Workspace::unit_dir).collect();
        directories.sort();
        directories.dedup();
        directories
    }

    /// The manager of the whole family. Its files are for one, as a command
    /// takes the services of several together.
    pub fn flavour(&self) -> CliResult<Flavour> {
        let own = self.own.flavour();
        let other = self
            .members()
            .skip(1)
            .find(|workspace| workspace.flavour() != own);
        if let Some(other) = other {
            return Err(CliError::with_help(
                format!(
                    "{} is for {} and {} for {}",
                    self.own.path.display(),
                    own,
                    other.path.display(),
                    other.flavour()
                ),
                "a workspace and the ones it registers run under one manager".to_string(),
            ));
        }
        Ok(own)
    }
}

/// The directories a submodule's path names, with a leading `./` left out.
fn directories_of(submodule: &Path) -> impl Iterator<Item = std::path::Component<'_>> {
    submodule
        .components()
        .filter(|component| !matches!(component, std::path::Component::CurDir))
}

/// `setting`, or `default` when it was left out or empty.
fn filled(setting: Option<&str>, default: &str) -> String {
    setting
        .filter(|setting| !setting.trim().is_empty())
        .unwrap_or(default)
        .to_string()
}

/// The account a service runs as when neither it nor `[default]` names one:
/// whoever runs rbm, and the user who asked for root when root runs it.
fn invoking_user() -> String {
    std::env::var_os("SUDO_USER")
        .filter(|_| uzers::get_effective_uid() == 0)
        .and_then(|name| uzers::get_user_by_name(&name))
        .or_else(|| uzers::get_user_by_uid(uzers::get_effective_uid()))
        .map(|user| user.name().to_string_lossy().into_owned())
        .unwrap_or_else(|| uzers::get_effective_uid().to_string())
}

/// The primary group of an account, by name.
fn group_of(user: &uzers::User) -> Option<String> {
    uzers::get_group_by_gid(user.primary_group_id())
        .map(|group| group.name().to_string_lossy().into_owned())
}

/// The shell that runs the command of a service when neither it nor
/// `[default]` names one: the login shell of its account when the line of a
/// unit can be written for it, and bash otherwise.
fn shell_of(login: Option<PathBuf>) -> PathBuf {
    login
        .filter(|shell| dialect_of(shell).is_some())
        .unwrap_or_else(|| PathBuf::from(BASH))
}

/// How a shell reads the line a unit runs, by the name of its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    /// Bash and Zsh, which read `source`.
    Source,
    /// The POSIX shells, Dash as `/bin/sh` among them, which read `.` only.
    Dot,
    /// Fish: `source` too, and no parameter to hand a command on with.
    Fish,
}

/// The dialect of a shell, by the name of its file; `None` for a shell the
/// line cannot be written for, as a C shell is, or for no shell at all, as
/// `nologin` is.
pub(crate) fn dialect_of(shell: &Path) -> Option<Dialect> {
    match shell.file_name().and_then(|name| name.to_str())? {
        "bash" | "zsh" => Some(Dialect::Source),
        "sh" | "dash" | "ash" | "ksh" | "ksh93" | "mksh" | "posh" | "yash" => Some(Dialect::Dot),
        "fish" => Some(Dialect::Fish),
        _ => None,
    }
}

/// A workspace, the submodules it registers and the files above it.
#[derive(Debug, Clone)]
pub struct Family {
    /// The workspace the command runs in.
    pub own: Workspace,
    /// What a command that takes no service names acts on: `own`, then the
    /// submodules it registers.
    pub tree: Vec<Workspace>,
    /// The rest: every file above `own` and what those register.
    pub others: Vec<Workspace>,
    /// What kept a member out, in the order it was found.
    pub notes: Vec<String>,
}

/// The unit file of a service: its name with the suffix when it has none.
pub fn unit_file_name(name: &str) -> String {
    if name.ends_with(SUFFIX) {
        name.to_string()
    } else {
        format!("{name}{SUFFIX}")
    }
}

/// Whether `name` can be the name of a unit: letters, digits, `.`, `_`, `@`
/// and `-`, not starting with a symbol.
pub fn is_unit_name(name: &str) -> bool {
    !name.is_empty()
        && name.starts_with(|character: char| character.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_.@-".contains(character))
        && Path::new(name)
            .extension()
            .is_none_or(|extension| extension == "service")
}

/// The name of a service without its unit suffix.
pub fn stem(name: &str) -> &str {
    name.strip_suffix(SUFFIX).unwrap_or(name)
}

fn is_variable_name(key: &str) -> bool {
    let mut characters = key.chars();
    characters
        .next()
        .is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// Whether `key` can name a setting of a unit, as systemd names them:
/// letters and digits, starting with a letter.
fn is_setting_name(key: &str) -> bool {
    let mut characters = key.chars();
    characters
        .next()
        .is_some_and(|character| character.is_ascii_alphabetic())
        && characters.all(|character| character.is_ascii_alphanumeric())
}

/// The directory above `directory`, unless it is on another filesystem: a
/// workspace does not continue onto a drive that is not mounted.
fn parent_on_the_same_filesystem(directory: &Path) -> Option<&Path> {
    let parent = directory.parent()?;
    let device = |path: &Path| std::fs::metadata(path).ok().map(|metadata| metadata.dev());
    (device(directory).is_none_or(|current| device(parent) == Some(current))).then_some(parent)
}

/// An error of the parser or of the reader, with the place in the file it is
/// about: the key or the value it stops at, the header of a service that lacks
/// a field.
fn refused(message: &str, span: Option<std::ops::Range<usize>>) -> ConfigError {
    ConfigError {
        message: first_line(message),
        offset: span.as_ref().map(|span| span.start),
        length: span.as_ref().map_or(0, |span| span.end - span.start),
        help: None,
    }
}

fn first_line(message: &str) -> String {
    message.lines().next().unwrap_or_default().to_string()
}

fn line_and_column(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset.min(text.len())];
    let line = before.matches('\n').count();
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count());
    (line, column)
}

/// The line around an offset, with a caret under the part concerned.
fn excerpt(text: &str, offset: usize, length: usize) -> String {
    let (line, column) = line_and_column(text, offset);
    let source = text.lines().nth(line).unwrap_or_default();
    let number = (line + 1).to_string();
    let pad = " ".repeat(number.len());
    format!(
        "{pad} |\n{number} | {source}\n{pad} | {}{}",
        " ".repeat(column),
        "^".repeat(length.max(1))
    )
}

/// Whether root may run what the file at `path` says. Under sudo a file is
/// only taken from root or from the user who asked for root: anyone else could
/// put a service in a shared directory and wait for it to be started. Without
/// root the user of the moment is the one about to ask, as before a dry run or
/// a password: the file is judged by the same rule, and refused first.
pub fn trusted(path: &Path) -> CliResult<()> {
    // Root on its own takes any file.
    let Some((uid, name)) = asking_user(uzers::get_effective_uid()) else {
        return Ok(());
    };
    let owner = std::fs::metadata(path).ok().map(|metadata| metadata.uid());
    if owner.is_none_or(|owner| owner == 0 || owner == uid) {
        return Ok(());
    }
    let owner = owner.and_then(|uid| {
        uzers::get_user_by_uid(uid).map(|user| user.name().to_string_lossy().into_owned())
    });
    Err(CliError::with_help(
        format!(
            "{} belongs to {}, and rbm runs what it says as root",
            path.display(),
            owner.as_deref().unwrap_or("another user")
        ),
        format!("make the file root's or {name}'s to use it"),
    ))
}

/// The user a file has to belong to besides root: whoever ran `sudo` where
/// root is acting for them, and anyone else themselves, as they are the one
/// about to ask for root. `None` for root on its own, or where the password
/// database has no name.
fn asking_user(me: u32) -> Option<(u32, String)> {
    let user = if me == 0 {
        uzers::get_user_by_name(&std::env::var_os("SUDO_USER")?)
    } else {
        uzers::get_user_by_uid(me)
    }?;
    Some((user.uid(), user.name().to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests;
