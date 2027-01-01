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
    /// What makes the service healthy: `[services.healthcheck]`, with a
    /// `test` at the least.
    #[serde(default, rename = "healthcheck")]
    pub health: Option<Health>,
}

/// What makes a service healthy: one `test`, how often and for how long it
/// runs, and how many failed runs in a row make the service unhealthy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    /// `interval`: how often the test runs, in seconds; `None` where the file
    /// says nothing.
    pub interval_sec: Option<u32>,
    /// `timeout`: how long one run may take, in seconds.
    pub timeout_sec: Option<u32>,
    /// `retries`: how many runs failed in a row make the service unhealthy.
    pub retries: Option<u32>,
    /// `start_period`: failures this long after a start do not count, in
    /// seconds.
    pub start_period_sec: Option<u32>,
    /// What `test` says: one command.
    pub check: Check,
}

impl<'de> Deserialize<'de> for Health {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// A key of the table.
        #[derive(Deserialize)]
        #[serde(field_identifier, rename_all = "snake_case")]
        enum Key {
            Test,
            Interval,
            Timeout,
            Retries,
            StartPeriod,
        }

        /// A duration as written, before it is read: a number of seconds with
        /// its unit.
        struct Seconds(String);

        impl<'de> Deserialize<'de> for Seconds {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct Visitor;

                impl serde::de::Visitor<'_> for Visitor {
                    type Value = Seconds;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                        formatter.write_str(TAKES_DURATION)
                    }

                    fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Seconds, E> {
                        Ok(Seconds(text.to_string()))
                    }
                }

                deserializer.deserialize_any(Visitor)
            }
        }

        /// The value of `key` read as a number of seconds.
        fn seconds<'de, A: serde::de::MapAccess<'de>>(
            map: &mut A,
            key: &str,
        ) -> Result<u32, A::Error> {
            let Seconds(text) = map.next_value()?;
            duration_in(&text).map_err(|why| serde::de::Error::custom(format!("`{key}` {why}")))
        }

        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Health;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a table of a health check")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Health, A::Error> {
                let (
                    mut interval_sec,
                    mut timeout_sec,
                    mut retries,
                    mut start_period_sec,
                    mut check,
                ) = (None, None, None, None, None);
                while let Some(key) = map.next_key()? {
                    match key {
                        Key::Test => {
                            let tokens = map.next_value::<Vec<Token>>()?;
                            check = Some(
                                read(&tokens)
                                    .map_err(|fault| serde::de::Error::custom(fault.message))?,
                            );
                        }
                        Key::Interval => interval_sec = Some(seconds(&mut map, "interval")?),
                        Key::Timeout => timeout_sec = Some(seconds(&mut map, "timeout")?),
                        Key::Retries => retries = Some(map.next_value()?),
                        Key::StartPeriod => {
                            start_period_sec = Some(seconds(&mut map, "start_period")?);
                        }
                    }
                }
                Ok(Health {
                    interval_sec,
                    timeout_sec,
                    retries,
                    start_period_sec,
                    check: check.ok_or_else(|| serde::de::Error::missing_field("test"))?,
                })
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

/// One item of `test`, as written: a word, or a number where a port is one.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    Number(i64),
}

impl Token {
    fn text(&self) -> String {
        match self {
            Self::Word(word) => word.clone(),
            Self::Number(number) => number.to_string(),
        }
    }
}

impl<'de> Deserialize<'de> for Token {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl serde::de::Visitor<'_> for Visitor {
            type Value = Token;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a word or a number")
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Token, E> {
                Ok(Token::Word(text.to_string()))
            }

            fn visit_i64<E: serde::de::Error>(self, number: i64) -> Result<Token, E> {
                Ok(Token::Number(number))
            }

            fn visit_u64<E: serde::de::Error>(self, number: u64) -> Result<Token, E> {
                Ok(Token::Number(i64::try_from(number).unwrap_or(i64::MAX)))
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

/// What is wrong with a `test`, and the item that says it from the first.
struct Fault {
    message: String,
    at: Option<usize>,
}

/// That `key` of a `healthcheck` names no `test`.
const NO_TEST: &str = "`[services.healthcheck]` names no `test`";
/// What `test` takes.
const TAKES: &str =
    "`test` takes a list of words, as `[\"CMD\", \"curl\", \"-f\", \"http://localhost\"]`";
/// What a duration looks like.
const TAKES_DURATION: &str = "a duration, as `30s`, `5m`, `1m30s` or `2h`";
/// Why an https address is not checked by `URL`.
const HTTPS: &str = "an https address is checked with a `CMD` check and curl";
/// The words a shell joins commands with: `test` takes one command, and in
/// the items of `CMD` they are an argument to no program.
const JOINS: [&str; 2] = ["&&", "||"];
/// Why a `CMD` takes none of them.
const ONE_COMMAND: &str = "joins commands in a `CMD-SHELL` line; `test` takes one command";
/// Why `ROS1-ACTION` is no command: ROS 1 lists none from the command line.
const ACTIONS: &str = "`ROS1-ACTION` is no command: ROS 1 lists no actions";
/// Every command of `test`, for the word that names none of them.
const COMMANDS: [&str; 12] = [
    "CMD",
    "CMD-SHELL",
    "LOG",
    "PORT",
    "URL",
    "ROS1-NODE",
    "ROS1-TOPIC",
    "ROS1-SERVICE",
    "ROS2-NODE",
    "ROS2-TOPIC",
    "ROS2-SERVICE",
    "ROS2-ACTION",
];
/// The most a duration is.
const DAY: u32 = 24 * 60 * 60;
/// The keys of `healthcheck` that take a duration, and the least each takes.
const DURATIONS: [(&str, u32); 3] = [("interval", 1), ("timeout", 1), ("start_period", 0)];
/// Every key of a `healthcheck`.
const KEYS: [&str; 5] = ["test", "interval", "timeout", "retries", "start_period"];

/// What `test` says, from its items: one command; `Err` says what is wrong
/// and which item says it.
fn read(tokens: &[Token]) -> Result<Check, Fault> {
    if tokens.is_empty() {
        return Err(Fault {
            message: TAKES.to_string(),
            at: None,
        });
    }
    command(tokens, 0)
}

/// The command of `test`: its items from the first, the word that names it
/// and its arguments; `from` is where the first is among the items of `test`.
fn command(tokens: &[Token], from: usize) -> Result<Check, Fault> {
    let fault = |message: String, at: usize| {
        Err(Fault {
            message,
            at: Some(from + at),
        })
    };
    let word = tokens[0].text();
    let arity = |message: String| fault(format!("`{word}` takes {message}"), 0);
    let names_nothing = |at: usize| fault(format!("`{word}` names nothing"), at);
    match word.as_str() {
        "CMD" => match tokens {
            [] | [_] => arity("a program and its arguments, as `[\"CMD\", \"curl\", \"-f\", \"http://localhost\"]`".to_string()),
            [_, arguments @ ..] => match arguments.iter().position(is_join) {
                Some(at) => fault(format!("`{}` {ONE_COMMAND}", tokens[at + 1].text()), at + 1),
                None => Ok(Check::Cmd(arguments.iter().map(Token::text).collect())),
            },
        },
        "CMD-SHELL" => match tokens {
            [_, line] if !line.text().trim().is_empty() => Ok(Check::Shell(line.text())),
            [_, _] => names_nothing(1),
            _ => arity("one line, as `[\"CMD-SHELL\", \"curl -f http://localhost\"]`".to_string()),
        },
        "LOG" => match tokens {
            [_, line] if !line.text().trim().is_empty() => Ok(Check::Log(line.text())),
            [_, _] => names_nothing(1),
            _ => arity("one line, as `[\"LOG\", \"EtherCAT connected\"]`".to_string()),
        },
        "PORT" => match tokens {
            [_, port] if port.text().trim().is_empty() => names_nothing(1),
            [_, port] => {
                let port = match port {
                    Token::Number(number) => {
                        Port::numbered(u64::try_from(*number).unwrap_or(u64::MAX))
                    }
                    Token::Word(text) => Port::parse(text),
                };
                match port {
                    Ok(port) => Ok(Check::Port(port)),
                    Err(why) => fault(why, 1),
                }
            }
            _ => arity("one port, as `[\"PORT\", 8765]`".to_string()),
        },
        "URL" => match tokens {
            [_, address] => {
                let address = address.text();
                if address.trim().is_empty() {
                    names_nothing(1)
                } else if address.starts_with("https://") {
                    fault(HTTPS.to_string(), 1)
                } else if !address.starts_with("http://") {
                    fault(
                        "`URL` takes an http address, as `http://localhost:8765/`".to_string(),
                        1,
                    )
                } else {
                    Ok(Check::Url(address))
                }
            }
            _ => arity("one address, as `[\"URL\", \"http://localhost:8765/\"]`".to_string()),
        },
        // A command of ROS is one word, as `CMD-SHELL` is: the ROS, a hyphen,
        // and what it asks.
        "ROS1-NODE" | "ROS1-TOPIC" | "ROS1-SERVICE" | "ROS1-ACTION" | "ROS2-NODE" | "ROS2-TOPIC"
        | "ROS2-SERVICE" | "ROS2-ACTION" => {
            let (generation, one): (Generation, fn(Ros) -> Check) = match word.as_str() {
                "ROS1-NODE" => (Generation::Ros1, Check::Node),
                "ROS1-TOPIC" => (Generation::Ros1, Check::Topic),
                "ROS1-SERVICE" => (Generation::Ros1, Check::Service),
                // ROS 1 lists no actions: the command cannot pass, so it is refused.
                "ROS1-ACTION" => return fault(ACTIONS.to_string(), 0),
                "ROS2-NODE" => (Generation::Ros2, Check::Node),
                "ROS2-TOPIC" => (Generation::Ros2, Check::Topic),
                "ROS2-SERVICE" => (Generation::Ros2, Check::Service),
                _ => (Generation::Ros2, Check::Action),
            };
            match tokens {
                [_, named] if named.text().trim().is_empty() => names_nothing(1),
                [_, named] => Ok(one(Ros {
                    generation,
                    name: named.text(),
                })),
                _ => arity(format!("a name, as `[\"{word}\", \"/joint_states\"]`")),
            }
        }
        _ => {
            let known = COMMANDS
                .iter()
                .map(|command| format!("`{command}`"))
                .collect::<Vec<_>>()
                .join(", ");
            fault(
                format!("unknown command `{word}`, expected one of {known}"),
                0,
            )
        }
    }
}

/// A duration as written, in whole seconds: `30s`, `5m`, `1m30s` or `2h`;
/// `Err` says what is wrong with it, for a key to name.
fn duration_in(text: &str) -> Result<u32, String> {
    let wrong = || format!("is `{text}`, and a duration is `30s`, `5m`, `1m30s` or `2h`");
    let mut rest = text;
    let mut total = 0u64;
    while !rest.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let Ok(number) = rest[..digits].parse::<u64>() else {
            return Err(wrong());
        };
        rest = &rest[digits..];
        let letters = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
        let scale = match &rest[..letters] {
            "h" => 3600,
            "m" => 60,
            "s" => 1,
            _ => return Err(wrong()),
        };
        rest = &rest[letters..];
        total = match number
            .checked_mul(scale)
            .and_then(|more| total.checked_add(more))
        {
            Some(total) => total,
            None => return Err(format!("is `{text}`, and at most `{}`", written(DAY))),
        };
    }
    match u32::try_from(total) {
        Ok(seconds) if seconds <= DAY => Ok(seconds),
        _ => Err(format!("is `{text}`, and at most `{}`", written(DAY))),
    }
}

/// A number of seconds as a duration is written: `24h`.
fn written(seconds: u32) -> String {
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (hours, 0, 0) if hours > 0 => format!("{hours}h"),
        (_, minutes, 0) => format!("{minutes}m"),
        (_, minutes, rest) if minutes > 0 => format!("{minutes}m{rest}s"),
        (_, _, rest) => format!("{rest}s"),
    }
}

impl Health {
    /// How often the check runs, as the file says, or every 10 seconds.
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

/// Where `[services.healthcheck]` stops saying nothing.
pub const DEFAULT_INTERVAL_SEC: u32 = 10;
pub const DEFAULT_TIMEOUT_SEC: u32 = 5;
pub const DEFAULT_RETRIES: u32 = 3;
pub const DEFAULT_START_PERIOD_SEC: u32 = 0;

/// Which ROS is asked, as the command says: the `ROS1-` or the `ROS2-` of its word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Generation {
    Ros1,
    Ros2,
}

impl Generation {
    /// As the check names it in a sentence.
    pub fn key(self) -> &'static str {
        match self {
            Self::Ros1 => "ros1",
            Self::Ros2 => "ros2",
        }
    }
}

/// What a command of ROS asks: the name, and which ROS, as the command said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ros {
    pub generation: Generation,
    pub name: String,
}

/// The check of a service: the one command of its `test`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// `CMD`: a program and its arguments, run in the environment of the
    /// service; it exits with 0.
    Cmd(Vec<String>),
    /// `CMD-SHELL`: a line the shell of the service reads; it exits with 0.
    Shell(String),
    /// `LOG`: a line of the service's log since it was started holds this.
    Log(String),
    /// `ROS1-NODE` or `ROS2-NODE`: a ROS node that is up.
    Node(Ros),
    /// `ROS1-TOPIC` or `ROS2-TOPIC`: a ROS topic a message of which comes.
    Topic(Ros),
    /// `ROS1-SERVICE` or `ROS2-SERVICE`: a ROS service that is there.
    Service(Ros),
    /// `ROS2-ACTION`: a ROS 2 action that is there.
    Action(Ros),
    /// `PORT`: a TCP port that answers.
    Port(Port),
    /// `URL`: an address a GET answers with 200 to 399.
    Url(String),
}

impl Check {
    /// What the check looks at, in a sentence: `ros2 topic /joint_states`,
    /// `port 8765`, `log "EtherCAT connected"`.
    pub fn said(&self) -> String {
        match self {
            Self::Cmd(argv) => format!("command `{}`", argv.join(" ")),
            Self::Shell(line) => format!("command `{line}`"),
            Self::Log(text) => format!("log \"{text}\""),
            Self::Node(Ros { generation, name }) => format!("{} node {name}", generation.key()),
            Self::Topic(Ros { generation, name }) => format!("{} topic {name}", generation.key()),
            Self::Service(Ros { generation, name }) => {
                format!("{} service {name}", generation.key())
            }
            Self::Action(Ros { generation, name }) => format!("{} action {name}", generation.key()),
            Self::Port(Port::Local(port)) => format!("port {port}"),
            Self::Port(Port::At { host, port }) => format!("port {host}:{port}"),
            Self::Url(address) => format!("url {address}"),
        }
    }
}

/// Whether an item of `test` is a word that joins commands.
fn is_join(token: &Token) -> bool {
    matches!(token, Token::Word(word) if JOINS.contains(&word.as_str()))
}

/// A TCP port: a number, a port of localhost; or `HOST:PORT`, an address in
/// brackets being IPv6.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Port {
    Local(u16),
    At { host: String, port: u16 },
}

impl Port {
    /// A port as a number is written: a port of localhost.
    fn numbered(number: u64) -> Result<Self, String> {
        u16::try_from(number)
            .ok()
            .filter(|port| *port > 0)
            .map(Self::Local)
            .ok_or_else(|| "a port is from 1 to 65535".to_string())
    }

    /// A port as written: a number, a port of localhost; or `HOST:PORT`, an
    /// address in brackets being IPv6, as `[::1]:8765`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let port = |port: &str| {
            port.parse::<u16>()
                .ok()
                .filter(|port| *port > 0)
                .ok_or_else(|| format!("`{text}` is no port"))
        };
        match text.rsplit_once(':') {
            None => port(text).map(Self::Local),
            Some((host, number)) => {
                let host = host.trim_start_matches('[').trim_end_matches(']');
                if host.is_empty() {
                    return Err(format!("`{text}` names no host: HOST:PORT"));
                }
                Ok(Self::At {
                    host: host.to_string(),
                    port: port(number)?,
                })
            }
        }
    }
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
                Port::numbered(number).map_err(E::custom)
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Port, E> {
                Port::parse(text).map_err(E::custom)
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
/// them.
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
    /// What makes the service healthy, where its file says:
    /// `[services.healthcheck]`.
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

/// What `[services.healthcheck]` says is read off the document, which knows
/// where each of its items is written: a table without a `test`, a `test`
/// that is no list of words or says what would not work, a duration out of
/// its range and `retries` of nothing are refused at their place. What a
/// wrong key or a wrong type is the reader says, as it does anywhere else.
fn check_health(document: &toml_edit::Document<String>) -> Result<(), ConfigError> {
    for service in service_tables(document) {
        let Some(healthcheck) = service
            .get("healthcheck")
            .and_then(toml_edit::Item::as_table_like)
        else {
            continue;
        };
        if unknown(healthcheck) {
            continue;
        }
        let Some(test) = healthcheck.get("test") else {
            let table = service.key("healthcheck").and_then(toml_edit::Key::span);
            return Err(refused(NO_TEST, table));
        };
        check_test(test)?;
        for (key, least) in DURATIONS {
            duration(healthcheck, key, least)?;
        }
        if let Some(value) = healthcheck
            .get("retries")
            .and_then(toml_edit::Item::as_value)
            && let Some(number) = value.as_integer()
            && number < 1
        {
            return Err(refused(
                &format!("`retries` is {number}, and at least 1"),
                value.span(),
            ));
        }
    }
    Ok(())
}

/// Whether a key of the table is none it knows: the reader says so where it
/// is, and nothing else of the table is looked at.
fn unknown(table: &dyn toml_edit::TableLike) -> bool {
    table.iter().any(|(key, _)| !KEYS.contains(&key))
}

/// The `test` of a `healthcheck`: a list of words, saying commands that work.
fn check_test(test: &toml_edit::Item) -> Result<(), ConfigError> {
    let toml_edit::Item::Value(toml_edit::Value::Array(items)) = test else {
        return Err(refused(TAKES, test.span()));
    };
    let mut tokens = Vec::with_capacity(items.len());
    for item in items.iter() {
        // A word, or a number where a port is written as one.
        let token = match (item.as_str(), item.as_integer()) {
            (Some(word), _) => Token::Word(word.to_string()),
            (None, Some(number)) => Token::Number(number),
            (None, None) => return Err(refused(TAKES, item.span())),
        };
        tokens.push(token);
    }
    // Said at the item that says it, or at the list where it is the list.
    if let Err(fault) = read(&tokens) {
        let span = fault
            .at
            .and_then(|at| items.get(at))
            .and_then(toml_edit::Value::span)
            .or_else(|| items.span());
        return Err(refused(&fault.message, span));
    }
    Ok(())
}

/// That the duration `key` of `table`, where it is written as a string, is
/// one and at least `least` seconds long, refused at the value where it is
/// not; what is no string the reader says.
fn duration(table: &dyn toml_edit::TableLike, key: &str, least: u32) -> Result<(), ConfigError> {
    let Some(value) = table.get(key).and_then(toml_edit::Item::as_value) else {
        return Ok(());
    };
    let Some(text) = value.as_str() else {
        return Ok(());
    };
    let said = match duration_in(text) {
        Err(why) => why,
        Ok(seconds) if seconds < least => {
            format!("is `{text}`, and at least `{}`", written(least))
        }
        Ok(_) => return Ok(()),
    };
    Err(refused(&format!("`{key}` {said}"), value.span()))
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
