//! The shell of a service, as its unit runs it: a login shell that sources
//! its scripts, in its directory, with its variables. The checks that look at
//! ROS run its command line there, and a `command` check runs its line there.
//! Every run is cut at a deadline, and what came out of it is read as it
//! comes, so that a chatty program holds nothing up.

use std::io::Read;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::cli::ros::config::{Check, Dialect, Unit, dialect_of};
use crate::cli::ros::deploy::unit::words;

/// What a service keeps of the environment of whoever runs rbm: what a shell
/// needs to source the scripts at all.
const KEPT: [&str; 6] = ["PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL"];

/// How often a run is looked at, to see whether it ended.
const POLL: Duration = Duration::from_millis(20);

/// The shell of a service: what two of them share when they are run alike,
/// so that one look at ROS serves the checks of both.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Env {
    shell: PathBuf,
    scripts: Vec<PathBuf>,
    variables: Vec<(String, String)>,
    directory: PathBuf,
    home: Option<PathBuf>,
}

impl Env {
    pub(super) fn of(unit: &Unit) -> Self {
        Self {
            shell: unit.shell.clone(),
            scripts: unit.source_scripts.clone(),
            variables: unit.environment.clone(),
            directory: unit.directory.clone(),
            home: unit.home.clone(),
        }
    }

    /// A command run as the unit runs its own: the shell of the service as a
    /// login shell, the scripts sourced and then `line` read, in its directory
    /// and with its variables.
    pub(super) fn command(&self, line: &str) -> Command {
        let dialect = dialect_of(&self.shell).unwrap_or(Dialect::Dot);
        let (source, word) = words(&self.scripts, line, dialect);
        let mut command = Command::new(&self.shell);
        command.arg("-lc").arg(source);
        if let Some(word) = word {
            command.arg("rbm").arg(word);
        }
        command.env_clear();
        for variable in KEPT {
            if let Some(value) = std::env::var_os(variable) {
                command.env(variable, value);
            }
        }
        if let Some(home) = &self.home {
            command.env("HOME", home);
        }
        command.envs(self.variables.iter().map(|(key, value)| (key, value)));
        command.current_dir(&self.directory);
        command
    }
}

/// What came out of a run: what it wrote to standard output, and to standard
/// error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ran {
    /// It ended, with this status.
    Ended(ExitStatus, String, String),
    /// It was still running when the time was up, and was killed.
    TooLong(String, String),
    /// It could not be started, and why.
    NotRun(String),
}

impl Ran {
    /// What it wrote to standard output.
    pub(super) fn said(&self) -> &str {
        match self {
            Self::Ended(_, said, _) | Self::TooLong(said, _) => said,
            Self::NotRun(_) => "",
        }
    }

    /// What it wrote to standard error, its first line.
    pub(super) fn complained(&self) -> String {
        let said = match self {
            Self::Ended(_, _, said) | Self::TooLong(_, said) => said,
            Self::NotRun(_) => "",
        };
        said.lines().next().unwrap_or_default().trim().to_string()
    }

    /// Whether it ended well.
    pub(super) fn passed(&self) -> bool {
        matches!(self, Self::Ended(status, _, _) if status.success())
    }

    /// Why it did not end well, in a few words.
    pub(super) fn why(&self) -> String {
        match self {
            Self::Ended(status, _, _) => match status.code() {
                Some(code) => format!("exited with status {code}"),
                None => format!("was ended by signal {}", status.signal().unwrap_or(0)),
            },
            Self::TooLong(_, _) => "took longer than it may and was killed".to_string(),
            Self::NotRun(why) => format!("could not run: {why}"),
        }
    }
}

/// Run `command` and give it `until`: a process group of its own, so that
/// what it starts ends with it when the time is up.
pub(super) fn run(mut command: Command, until: Duration) -> Ran {
    use std::os::unix::process::CommandExt;

    // A group of its own: killing it ends what the command started as well.
    command.process_group(0);
    let mut child = match command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => return Ran::NotRun(error.to_string()),
    };
    // What it writes is read as it comes, on the side, so that a full pipe
    // holds nothing up; each sender end is dropped once it is all in.
    let (out, written) = std::sync::mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        let sent = out.clone();
        std::thread::spawn(move || sent.send(read(stdout)));
    }
    drop(out);
    let (err, complained) = std::sync::mpsc::channel();
    if let Some(stderr) = child.stderr.take() {
        let sent = err.clone();
        std::thread::spawn(move || sent.send(read(stderr)));
    }
    drop(err);
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < until => std::thread::sleep(POLL),
            Ok(None) => {
                // SAFETY: the pid is the child's own, alive until it is waited for below.
                unsafe {
                    libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
                }
                let _ = child.wait();
                return Ran::TooLong(taken(&written), taken(&complained));
            }
            Err(error) => return Ran::NotRun(error.to_string()),
        }
    };
    Ran::Ended(status, taken(&written), taken(&complained))
}

/// Read a pipe to its end.
fn read(mut pipe: impl Read) -> String {
    let mut said = Vec::new();
    let _ = pipe.read_to_end(&mut said);
    String::from_utf8_lossy(&said).into_owned()
}

/// What a pipe gave, or what had come of it in a moment: a process that
/// started another may leave its pipe open for longer.
fn taken(received: &std::sync::mpsc::Receiver<String>) -> String {
    received
        .recv_timeout(Duration::from_millis(100))
        .unwrap_or_default()
}

/// The names a tool of ROS lists, one a line.
pub(super) fn names(said: &str) -> Vec<String> {
    said.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect()
}

/// Which ROS a shell has, by what its `PATH` holds after the scripts are
/// sourced: ROS 2 has `ros2`, ROS 1 has `rosnode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Generation {
    Ros2,
    Ros1,
}

impl Generation {
    /// Which one the shell of `env` has, cut at `until`; `Err` says why
    /// neither is there to be seen.
    pub(super) fn of(env: &Env, until: Duration) -> Result<Self, String> {
        const ASK: &str = "command -v ros2 >/dev/null 2>&1 && printf '2\\n'; command -v rosnode >/dev/null 2>&1 && printf '1\\n'; true";
        let ran = run(env.command(ASK), until);
        match &ran {
            Ran::Ended(status, _, _) if status.success() => {
                if ran.said().lines().any(|line| line.trim() == "2") {
                    Ok(Self::Ros2)
                } else if ran.said().lines().any(|line| line.trim() == "1") {
                    Ok(Self::Ros1)
                } else {
                    Err(
                        "neither `ros2` nor `rosnode` is on the PATH after the source scripts"
                            .to_string(),
                    )
                }
            }
            _ => Err(format!("the shell of the service {}", ran.why())),
        }
    }

    /// The call that lists the `kind` of thing, as this ROS spells it: the
    /// program and its arguments; `None` where it has no such list.
    pub(super) fn listing(self, kind: Kind) -> Option<(&'static str, &'static str)> {
        match (self, kind) {
            (Self::Ros2, Kind::Node) => Some(("ros2", "node list")),
            (Self::Ros2, Kind::Topic) => Some(("ros2", "topic list")),
            (Self::Ros2, Kind::Service) => Some(("ros2", "service list")),
            (Self::Ros2, Kind::Action) => Some(("ros2", "action list")),
            (Self::Ros1, Kind::Node) => Some(("rosnode", "list")),
            (Self::Ros1, Kind::Topic) => Some(("rostopic", "list")),
            (Self::Ros1, Kind::Service) => Some(("rosservice", "list")),
            // ROS 1 has no actions to list from the command line.
            (Self::Ros1, Kind::Action) => None,
        }
    }
}

/// What a check of ROS looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Node,
    Topic,
    Service,
    Action,
}

impl Kind {
    /// Whether the check asks ROS for something.
    pub(super) fn is(check: &Check) -> bool {
        matches!(
            check,
            Check::Node(_) | Check::Topic(_) | Check::Service(_) | Check::Action(_)
        )
    }

    /// What the check asks ROS for.
    pub(super) fn of(check: &Check) -> Self {
        match check {
            Check::Node(_) => Self::Node,
            Check::Topic(_) => Self::Topic,
            Check::Service(_) => Self::Service,
            Check::Action(_) => Self::Action,
            _ => unreachable!("a check of ROS asks for a node, a topic, a service or an action"),
        }
    }
}

/// The names of the `kind` of thing ROS has, read in the shell of `env`;
/// `Err` says why they could not be had.
pub(super) fn listing(
    env: &Env,
    generation: Generation,
    kind: Kind,
    until: Duration,
) -> Result<Vec<String>, String> {
    let Some((program, arguments)) = generation.listing(kind) else {
        return Err("ROS 1 lists no actions".to_string());
    };
    let ran = run(env.command(&format!("{program} {arguments}")), until);
    match &ran {
        Ran::Ended(status, _, _) if status.success() => Ok(names(ran.said())),
        ran => Err(format!("`{program} {arguments}` {}", ran.why())),
    }
}
