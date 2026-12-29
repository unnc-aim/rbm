//! Where the lines of [`super`] come from: the journal of the units under
//! systemd, a file per service under launchd. One child process per source,
//! read on a thread of its own, and each line turned into the time, the
//! service and the message.
//!
//! The journal is asked of `journalctl` as JSON, one object per entry, which
//! carries when it was written, with what priority, and by which unit. A file
//! under launchd says none of that: its time is when the line was read, and
//! it has no priority. Whatever control sequences a message carries are taken
//! out here, so that nothing a service printed reaches a terminal raw.

use std::io::{BufRead, BufReader, Read};
use std::process::Child;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::viewer::{Line, Priority, safe, stem};

/// What a source has to say as it is read.
pub(super) enum News {
    /// A line came.
    Line(Line),
    /// The source ended, and this is what it wrote on its error output.
    Ended { source: usize, said: String },
}

/// The sources of a run: their child processes, and where what they say
/// comes together in the order it was read. The children are ended when this
/// is dropped, however the viewer ends.
pub(super) struct Sources {
    children: Vec<Child>,
    news: Receiver<News>,
}

impl Sources {
    /// Read each of the `children` on a thread of its own, with `unit` the
    /// service its lines are of where one process is one service; `known`
    /// are the services by name, which an entry of the journal is told by.
    pub(super) fn start(children: Vec<(Child, Option<String>)>, known: &[String]) -> Self {
        let (sent, news) = mpsc::channel();
        let children: Vec<Child> = children
            .into_iter()
            .enumerate()
            .map(|(source, (mut child, unit))| {
                let stdout = child.stdout.take().expect("the output is piped");
                let stderr = child.stderr.take().expect("the errors are piped");
                let sent = sent.clone();
                let unit = unit.clone();
                let known = known.to_vec();
                std::thread::spawn(move || {
                    read(source, stdout, stderr, unit.as_deref(), &known, &sent);
                });
                child
            })
            .collect();
        // The one kept here goes with the last of the threads.
        drop(sent);
        Self { children, news }
    }

    /// What the sources say, as it comes.
    pub(super) fn news(&self) -> &Receiver<News> {
        &self.news
    }

    /// How a source ended that has ended: its exit code, where it has one.
    pub(super) fn status(&mut self, source: usize) -> Option<i32> {
        self.children
            .get_mut(source)?
            .wait()
            .ok()
            .and_then(|status| status.code())
    }

    /// How the sources ended once every one has: the exit code of the first
    /// that did not succeed, as the programs of the manager ran as they are.
    pub(super) fn finish(&mut self) -> Option<i32> {
        self.children
            .iter_mut()
            .filter_map(|child| child.wait().ok())
            .map(|status| status.code().unwrap_or(1))
            .find(|code| *code != 0)
    }
}

impl Drop for Sources {
    fn drop(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// What one source writes, line by line, until it ends or nobody reads: its
/// lines, and then what it said on its error output, which is read apart so
/// that a source never waits on it.
fn read(
    source: usize,
    stdout: impl Read + Send,
    mut stderr: impl Read + Send + 'static,
    service: Option<&str>,
    known: &[String],
    sent: &Sender<News>,
) {
    let errors = Arc::new(Mutex::new(String::new()));
    let collected = {
        let errors = Arc::clone(&errors);
        std::thread::spawn(move || {
            let mut said = String::new();
            let _ = stderr.read_to_string(&mut said);
            *errors.lock().unwrap() = said;
        })
    };
    let mut reader = BufReader::new(stdout);
    let mut bytes = Vec::new();
    while reader
        .read_until(b'\n', &mut bytes)
        .is_ok_and(|read| read > 0)
    {
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<Line> = match service {
            Some(service) => vec![file(&text, service)],
            None => journal(&text, known),
        };
        for line in lines {
            // Nobody reads any more: the viewer is closed.
            if sent.send(News::Line(line)).is_err() {
                return;
            }
        }
        bytes.clear();
    }
    let _ = collected.join();
    let said = errors
        .lock()
        .map_or_else(|_| String::new(), |said| said.trim().to_string());
    let _ = sent.send(News::Ended { source, said });
}

/// One entry of the journal, as `journalctl --output=json` writes it: when
/// it was written, with what priority, by which unit, and what it says. A
/// message that runs over several lines is one line of the screen each.
pub(super) fn journal(text: &str, known: &[String]) -> Vec<Line> {
    let Ok(entry) = serde_json::from_str::<serde_json::Value>(text.trim()) else {
        return Vec::new();
    };
    let field = |name: &str| entry.get(name).and_then(serde_json::Value::as_str);
    let message = match entry.get("MESSAGE") {
        Some(serde_json::Value::String(message)) => message.clone().into_bytes(),
        Some(serde_json::Value::Array(bytes)) => bytes
            .iter()
            .filter_map(serde_json::Value::as_u64)
            .map(|byte| byte as u8)
            .collect::<Vec<u8>>(),
        _ => Vec::new(),
    };
    let message = String::from_utf8_lossy(&message);
    let priority = match field("PRIORITY").and_then(|priority| priority.parse::<u8>().ok()) {
        Some(0..=3) => Priority::Error,
        Some(4) => Priority::Warning,
        _ => Priority::Plain,
    };
    // The unit the entry is of: the one that wrote it, or the one it is
    // about, as systemd's own messages about a service are; of the units
    // named, the first that is one of the services, else the first at all.
    let units = [
        "_SYSTEMD_UNIT",
        "UNIT",
        "COREDUMP_UNIT",
        "_SYSTEMD_USER_UNIT",
        "USER_UNIT",
    ]
    .iter()
    .filter_map(|name| field(name))
    .collect::<Vec<_>>();
    let unit = units
        .iter()
        .find(|unit| known.iter().any(|known| known.as_str() == stem(unit)))
        .or(units.first())
        .copied()
        .unwrap_or("journal");
    let time = field("__REALTIME_TIMESTAMP")
        .and_then(|stamp| stamp.parse::<u64>().ok())
        .map_or_else(SystemTime::now, |micros| {
            UNIX_EPOCH + Duration::from_micros(micros)
        });
    message
        .split('\n')
        .map(|message| Line {
            time: clock(time),
            service: stem(unit).to_string(),
            priority,
            message: safe(message),
        })
        .collect()
}

/// One line of a log file under launchd: read now, by `service`.
pub(super) fn file(text: &str, service: &str) -> Line {
    Line {
        time: clock(SystemTime::now()),
        service: stem(service).to_string(),
        priority: Priority::Plain,
        message: safe(text.trim_end_matches(['\n', '\r'])),
    }
}

/// `HH:MM:SS` of `time`, in the zone of the machine. Asked of the C library
/// itself: the `time` crate refuses the zone of a machine once the process
/// has more than one thread, and the sources are read on threads of their
/// own.
pub(super) fn clock(time: SystemTime) -> String {
    let seconds: i64 = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs().try_into().unwrap_or(i64::MAX));
    // SAFETY: `localtime_r` writes the struct it is given and nothing else,
    // and reads the seconds; neither is touched by another thread meanwhile.
    let broken = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        // The type of the seconds is the one the call takes, `time_t`.
        if libc::localtime_r(&seconds, &mut tm).is_null() {
            return String::new();
        }
        tm
    };
    format!(
        "{:02}:{:02}:{:02}",
        broken.tm_hour, broken.tm_min, broken.tm_sec
    )
}
