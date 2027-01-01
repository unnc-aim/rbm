//! Health checks: what a service says in its `healthcheck` makes it healthy,
//! this module runs the `test`, and what was counted of the runs is kept
//! between commands, as rbm has no daemon.
//!
//! One run asks the `test` of a service, cut at `timeout`. A run that passes
//! makes the service healthy at once, a failed run counts once the start
//! period is over, and `retries` of them in a row make it unhealthy.
//! Where nothing was counted since the start, one failed run counts as
//! `retries` once the unit has been up for the start period and `retries`
//! intervals: a service that has been failing all along is not called
//! starting. A unit that is not running fails its run at once.
//!
//! What was counted is kept in `$XDG_CACHE_HOME/rbm/health/<unit>.json`. A
//! new start empties it, and a command shows the verdict without running the
//! checks while the last run is younger than `interval`.

pub(crate) mod checks;
mod ros;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::cli::ros::config::{Check, Generation, Health, Unit};
use crate::cli::ros::deploy::{self, Manager, UnitState};
use crate::cli::shell::StatusStyle;

use checks::Seen;
use ros::{Env, Kind, Ran, run};

/// Why a run of a unit that is not running fails.
pub const NOT_RUNNING: &str = "not running";

/// How far apart two datings of one start may be and still be one: the
/// manager is asked a moment apart.
const SAME_START: Duration = Duration::from_secs(2);

/// How much of a log file is read at most, from the end: what a service
/// writes over a start is looked for, not all it ever wrote.
const READ_AT_MOST: u64 = 8 * 1024 * 1024;

/// Where a service with a check stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Not healthy yet, and not enough failed runs in a row to be unhealthy.
    Starting,
    Healthy,
    Unhealthy,
}

impl State {
    /// As a column says it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Starting => "STARTING",
            Self::Healthy => "HEALTHY",
            Self::Unhealthy => "UNHEALTHY",
        }
    }

    pub fn style(self) -> StatusStyle {
        match self {
            Self::Starting => StatusStyle::Warning,
            Self::Healthy => StatusStyle::Success,
            Self::Unhealthy => StatusStyle::Error,
        }
    }
}

/// Where a service stands, and why, as a command sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// The unit the verdict is of.
    pub unit: String,
    pub state: State,
    /// Why the check of the last run failed: one line, or `not running`.
    pub failing: Vec<String>,
    /// How many runs failed in a row.
    pub failures: u32,
    /// When the last run was made.
    pub last: Option<SystemTime>,
    /// When the next run is due; `None` where none was made.
    pub next: Option<SystemTime>,
}

impl Verdict {
    /// Whether the unit runs, as its last run found it: a run that failed
    /// because it does not says so and nothing else.
    pub fn running(&self) -> bool {
        !(self.failing.len() == 1 && self.failing[0] == NOT_RUNNING)
    }

    /// Why the service is unhealthy, where it is and runs.
    pub fn unhealthy(&self) -> Option<String> {
        (self.state == State::Unhealthy && self.running())
            .then(|| self.said())
            .flatten()
    }

    /// Why the service is not healthy, in a sentence: `the check fails:
    /// port 8765 is closed`. `None` where the last run passed.
    pub fn said(&self) -> Option<String> {
        if self.failing.is_empty() {
            return None;
        }
        if self.failing.iter().all(|why| why == NOT_RUNNING) {
            return Some(format!("checks not run: {NOT_RUNNING}"));
        }
        Some(format!("the check fails: {}", self.failing.join(", ")))
    }
}

/// Milliseconds since the epoch, as the cache keeps times.
fn milliseconds(at: SystemTime) -> i64 {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

fn moment(at: i64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(at.max(0) as u64)
}

/// What was counted of the runs of a service since its start.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    /// When the unit was started, in milliseconds since the epoch; from the
    /// first sighting where the manager dates no start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<i64>,
    /// What tells the run apart where the manager dates no start: the process
    /// launchd started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
    /// When a run last passed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passed: Option<i64>,
    /// How many runs failed in a row.
    #[serde(default)]
    pub failures: u32,
    /// When the last run was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<i64>,
    /// Why the checks of the last run failed.
    #[serde(default)]
    pub failing: Vec<String>,
    /// From what byte of its log file the lines are read, where the service
    /// writes one.
    #[serde(default)]
    pub log_from: u64,
    /// To what byte of its log file was read.
    #[serde(default)]
    pub log_seen: u64,
}

impl History {
    /// Count from the start the manager dates now: `mark` tells the run
    /// apart where it dates none, as the process of launchd does, and the
    /// start stays that of the first sighting. Another start empties what was
    /// counted, keeping where the log file was read to, and so does the first
    /// sighting of a unit running where it was not before. Whether it was
    /// emptied.
    pub fn from(&mut self, mark: Option<&str>, started: Option<SystemTime>) -> bool {
        let started = started.map(milliseconds);
        let same_run =
            matches!((self.mark.as_deref(), mark), (Some(before), Some(now)) if before == now);
        let (before, started) = if same_run {
            (self.started, self.started)
        } else {
            (self.started, started)
        };
        let again = matches!((before, started), (Some(before), Some(started)) if (before - started).abs() > SAME_START.as_millis() as i64);
        // A unit that was not running whenever it was seen counts from its
        // start now: what was said of it then is no count of its checks.
        let came = before.is_none() && started.is_some();
        if !again && !came && self.mark.as_deref() == mark {
            self.mark = mark.map(String::from);
            if started.is_some() {
                self.started = started;
            }
            return false;
        }
        *self = Self {
            mark: mark.map(String::from),
            started,
            log_from: self.log_seen,
            log_seen: self.log_seen,
            ..Self::default()
        };
        true
    }

    /// How long the unit has been up at `now`, from the start these runs
    /// count from; `None` where it was never dated.
    pub fn up_for(&self, now: SystemTime) -> Option<Duration> {
        self.started
            .map(moment)
            .and_then(|started| now.duration_since(started).ok())
    }

    /// Note a run made at `now`, of a unit up for `up_for`: `None` where it
    /// is not running, which is unhealthy at once. `failing` says why the
    /// check failed, and nothing where it passed.
    pub fn record(
        &mut self,
        health: &Health,
        now: SystemTime,
        up_for: Option<Duration>,
        failing: &[String],
    ) {
        let not_running = up_for.is_none();
        let fresh = self.passed.is_none() && self.failures == 0;
        let inside = up_for.is_some_and(|up| up < health.start_period());
        if failing.is_empty() {
            self.failures = 0;
            self.passed = Some(milliseconds(now));
        } else if not_running || !inside {
            self.failures = self.failures.saturating_add(1);
            // Where nothing was counted since the start, a service that had
            // the time to get ready and fails now has been failing all along.
            let had_time = up_for.is_none_or(|up| {
                up >= health.start_period() + health.interval() * health.retries()
            });
            if not_running || (fresh && had_time) {
                self.failures = self.failures.max(health.retries());
            }
        }
        self.last = Some(milliseconds(now));
        self.failing = failing.to_vec();
    }

    /// Where the service stands on what was counted.
    pub fn stands(&self, health: &Health) -> State {
        if self.failures >= health.retries() {
            State::Unhealthy
        } else if self.passed.is_some() {
            State::Healthy
        } else {
            State::Starting
        }
    }

    /// When the next run is due, as the interval counts from the last;
    /// `None` where none was made.
    pub fn next(&self, health: &Health) -> Option<SystemTime> {
        self.last.map(|last| moment(last) + health.interval())
    }

    /// How long until a run is due; `None` where one is due now, or none was made.
    pub fn until_due(&self, health: &Health, now: SystemTime) -> Option<Duration> {
        self.next(health)?
            .duration_since(now)
            .ok()
            .filter(|left| !left.is_zero())
    }

    /// What was kept of a unit, or nothing.
    fn kept(cache: Option<&Path>, unit: &str) -> Self {
        cache
            .and_then(|cache| fs::read(cache.join(format!("{unit}.json"))).ok())
            .and_then(|kept| serde_json::from_slice(&kept).ok())
            .unwrap_or_default()
    }

    /// Keep it for the commands that follow; what cannot be written is not
    /// kept, and nothing is said.
    fn keep(&self, cache: Option<&Path>, unit: &str) {
        let Some(cache) = cache else {
            return;
        };
        let _ = fs::create_dir_all(cache);
        let path = cache.join(format!("{unit}.json"));
        let beside = cache.join(format!(".{unit}.json"));
        let kept = serde_json::to_vec(self)
            .map_err(std::io::Error::other)
            .and_then(|kept| fs::write(&beside, kept))
            .and_then(|()| fs::rename(&beside, &path));
        if let Err(error) = kept {
            let _ = fs::remove_file(&beside);
            let _ = error;
        }
    }
}

/// Where what was counted is kept between commands: `$XDG_CACHE_HOME/rbm/health`
/// or `~/.cache/rbm/health`; `None` without a home to keep it in.
pub fn cache() -> Option<PathBuf> {
    let absolute = |path: PathBuf| path.is_absolute().then_some(path);
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .and_then(absolute)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .and_then(absolute)
        .map(|cache| cache.join("rbm").join("health"))
}

/// What reading the log of a service came to: the lines that match, and how
/// far its file was read to.
type Lines = Result<(Vec<String>, u64), String>;

/// A service with checks, as one run sees it.
struct One {
    unit: String,
    health: Health,
    env: Env,
    /// The log file of the service, where it writes one.
    file: Option<PathBuf>,
    /// Whether the unit is running now.
    active: bool,
    history: History,
}

/// Look at the services with checks: run the checks of those whose last run
/// is older than `interval`, with what the manager says of them, and say
/// where each stands. Units without checks are left out, and so is a unit
/// whose file is not there: there is no health to speak of. What was counted
/// is kept in `cache` where there is one.
pub fn look(
    units: &[&Unit],
    states: &[UnitState],
    manager: &dyn Manager,
    cache: Option<&Path>,
) -> HashMap<String, Verdict> {
    let now = SystemTime::now();
    let reader = manager.reader();
    let mut ones: Vec<One> = Vec::new();
    for unit in units {
        let Some(health) = &unit.health else {
            continue;
        };
        let Some(state) = states.iter().find(|state| state.id == unit.unit) else {
            continue;
        };
        if state.load_state == "not-found" {
            continue;
        }
        let active = state.active_state == "active";
        let mut history = History::kept(cache, &unit.unit);
        // launchd dates no start: the process tells the run apart, and the
        // first sighting dates it.
        let mark = match (active, state.active_for) {
            (true, None) => Some(
                manager
                    .process(&unit.unit)
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
            ),
            _ => history.mark.clone(),
        };
        let started = active.then(|| state.active_for.map_or(now, |up| now - up));
        history.from(mark.as_deref(), started);
        ones.push(One {
            unit: unit.unit.clone(),
            health: health.clone(),
            env: Env::of(unit),
            file: reader.is_none().then(|| deploy::log_file(unit)),
            active,
            history,
        });
    }
    let due = |one: &One| one.history.until_due(&one.health, now).is_none();
    // Those whose checks run now, each with its place among the services, as
    // what the machine gives them is told apart by it.
    let running: Vec<(usize, &One)> = ones
        .iter()
        .enumerate()
        .filter(|(_, one)| due(one) && one.active)
        .collect();
    let timeout = |env: &Env| {
        running
            .iter()
            .filter(|(_, one)| &one.env == env)
            .map(|(_, one)| one.health.timeout())
            .max()
            .unwrap_or_default()
    };

    // What each shell is asked to list of ROS, and of which ROS, as the
    // commands said.
    let wanted: Vec<(Env, Generation, Kind)> = running
        .iter()
        .filter_map(|(_, one)| {
            let check = &one.health.check;
            Kind::is(check).then(|| (one.env.clone(), Generation::of(check), Kind::of(check)))
        })
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    // Everything the machine is asked at once: what each shell lists of each
    // ROS, the lines of each log, and what each check of its own reads.
    let (lists, logs, rest) = std::thread::scope(|scope| {
        let lists: HashMap<(Env, Generation, Kind), Result<Vec<String>, String>> = wanted
            .iter()
            .map(|(env, generation, kind)| {
                let until = timeout(env);
                scope.spawn(move || {
                    (
                        (env.clone(), *generation, *kind),
                        ros::listing(env, *generation, *kind, until),
                    )
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|listed| listed.join().expect("ROS was asked"))
            .collect();
        let logs: Vec<(usize, Lines)> = running
            .iter()
            .filter(|(_, one)| looks_at_log(&one.health.check))
            .map(|(at, one)| {
                let until = one.health.timeout();
                let needle = needle(&one.health.check);
                let read = match (&reader, &one.file) {
                    (Some(reader), _) => {
                        let since = one.history.started.map_or(0, |started| started / 1000 - 1);
                        journal(reader, &one.unit, since, needle, until).map(|lines| (lines, 0))
                    }
                    (None, Some(path)) => log_file(path, one.history.log_from, needle),
                    _ => Err("the log of the service is not there to be read".to_string()),
                };
                scope.spawn(move || (*at, read))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|read| read.join().expect("the log was read"))
            .collect();
        // Each port, address, command and topic is asked in a thread of its
        // own, each with its place among the services.
        let rest: Vec<(usize, Seen)> = running
            .iter()
            .filter_map(|(at, one)| {
                let until = one.health.timeout();
                match &one.health.check {
                    Check::Port(port) => {
                        Some(scope.spawn(move || (*at, Seen::Port(checks::port(port, until)))))
                    }
                    Check::Url(address) => Some(
                        scope.spawn(move || (*at, Seen::Answered(checks::get(address, until)))),
                    ),
                    Check::Cmd(argv) => {
                        Some(scope.spawn(move || (*at, Seen::Run(run(one.env.argv(argv), until)))))
                    }
                    Check::Shell(line) => Some(
                        scope.spawn(move || (*at, Seen::Run(run(one.env.command(line), until)))),
                    ),
                    Check::Topic(asked) => Some(scope.spawn(move || {
                        (
                            *at,
                            Seen::Topic(ros::reading(
                                &one.env,
                                asked.generation,
                                &asked.name,
                                until,
                            )),
                        )
                    })),
                    _ => None,
                }
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|seen| seen.join().expect("the check was run"))
            .collect();
        (lists, logs, rest)
    });

    let mut verdicts = HashMap::new();
    for (at, one) in ones.iter().enumerate() {
        let mut history = one.history.clone();
        if due(one) {
            let read = logs
                .iter()
                .find(|(index, _)| *index == at)
                .map(|(_, read)| read);
            let check = &one.health.check;
            let until = one.health.timeout();
            let failing: Vec<String> = if one.active {
                // What the machine gave the check, or why it could not.
                let seen = match check {
                    Check::Log(_) => Seen::Log(
                        read.map(|read| {
                            read.as_ref()
                                .map(|(lines, _)| lines.clone())
                                .map_err(String::clone)
                        })
                        .unwrap_or(Err("the log was not read".to_string())),
                    ),
                    Check::Node(_) | Check::Service(_) | Check::Action(_) => Seen::Listed(
                        lists
                            .get(&(one.env.clone(), Generation::of(check), Kind::of(check)))
                            .cloned()
                            .unwrap_or(Err("ROS was not asked".to_string())),
                    ),
                    Check::Topic(_)
                    | Check::Port(_)
                    | Check::Url(_)
                    | Check::Cmd(_)
                    | Check::Shell(_) => rest
                        .iter()
                        .find(|(index, _)| *index == at)
                        .map(|(_, seen)| seen.clone())
                        .unwrap_or(Seen::Run(Ran::NotRun("was not run".to_string()))),
                };
                if let Some(Ok((_, seen_to))) = read {
                    history.log_seen = *seen_to;
                }
                checks::passes(check, &seen, until)
                    .err()
                    .map(|why| format!("{} {why}", check.said()))
                    .into_iter()
                    .collect()
            } else {
                vec![NOT_RUNNING.to_string()]
            };
            let up_for = one.active.then(|| one.history.up_for(now)).flatten();
            history.record(&one.health, now, up_for, &failing);
            history.keep(cache, &one.unit);
        }
        verdicts.insert(
            one.unit.clone(),
            Verdict {
                unit: one.unit.clone(),
                state: history.stands(&one.health),
                failing: history.failing.clone(),
                failures: history.failures,
                last: history.last.map(moment),
                next: history.next(&one.health),
            },
        );
    }
    verdicts
}

/// Whether the check reads the log of the service.
fn looks_at_log(check: &Check) -> bool {
    matches!(check, Check::Log(_))
}

/// The line a check of the log looks for.
fn needle(check: &Check) -> &str {
    match check {
        Check::Log(text) => text,
        _ => unreachable!("only a check of the log looks for a line"),
    }
}

/// The lines of the unit's journal since `since` that hold `needle`, as
/// `rbm logs` reads it: through `journalctl`, cut at `until` like any check.
/// Nothing matching is no error, and an unreadable journal is.
fn journal(
    reader: &Path,
    unit: &str,
    since: i64,
    needle: &str,
    until: Duration,
) -> Result<Vec<String>, String> {
    let mut command = Command::new(reader);
    command
        .arg(format!("--unit={unit}"))
        .arg(format!("--since=@{since}"))
        .arg(format!("--grep={}", pattern(needle)))
        .args(["--lines=500", "--output=cat", "--no-pager", "--quiet"]);
    match run(command, until) {
        Ran::Ended(status, said, complained)
            if status.success() || (status.code() == Some(1) && complained.trim().is_empty()) =>
        {
            Ok(checks::lines(&said)
                .into_iter()
                .filter(|line| line.contains(needle))
                .collect())
        }
        ran => {
            let complained = ran.complained();
            Err(match complained.is_empty() {
                true => format!("the journal could not be read: {}", ran.why()),
                false => format!("the journal could not be read: {complained}"),
            })
        }
    }
}

/// The line looked for as a pattern `journalctl` takes literally: every
/// character that is not a letter, a digit or an underscore is escaped.
fn pattern(needle: &str) -> String {
    needle
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' || !character.is_ascii() {
                character.to_string()
            } else {
                format!("\\{character}")
            }
        })
        .collect()
}

/// The lines of a log file from byte `from` that hold `needle`, and how long
/// the file is now.
fn log_file(path: &Path, from: u64, needle: &str) -> Result<(Vec<String>, u64), String> {
    let unread = |error: std::io::Error| format!("the log file could not be read: {error}");
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        // A service that wrote nothing yet has nothing to say.
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok((Vec::new(), 0)),
        Err(error) => return Err(unread(error)),
    };
    let size = file.metadata().map_err(unread)?.len();
    // A file shorter than what was read was written from the start again.
    let from = from.min(size);
    let start = from.max(size.saturating_sub(READ_AT_MOST));
    file.seek(SeekFrom::Start(start)).map_err(unread)?;
    let mut bytes = Vec::new();
    file.take(size - start)
        .read_to_end(&mut bytes)
        .map_err(unread)?;
    let text = String::from_utf8_lossy(&bytes);
    let lines = text
        .lines()
        .skip(usize::from(start > from))
        .filter(|line| line.contains(needle))
        .map(String::from)
        .collect();
    Ok((lines, size))
}
