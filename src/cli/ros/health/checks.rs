//! One function per check, its decision on values apart from what it reads.
//! Each takes what the machine gave and says whether the check passes; the
//! machine is read in [`super`], so the decisions are tested without one. A
//! check that fails says why in a few words: `topic /joint_states is not
//! there`, what it looks at and then what is the matter.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::cli::ros::config::{Check, Port};

use super::ros::{Env, Ran, run};

/// What one check came to: `Ok` where it passes, else why it does not.
pub(super) type Came = Result<(), String>;

/// Why something the check needed could not be had.
type Why = String;

/// What the machine gave for the checks of a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Seen {
    /// The lines of the log since the start that hold a needle; `Err` says
    /// why the log could not be read.
    Log(Result<Vec<String>, Why>),
    /// What ROS lists of a kind, a name a line; `Err` says why it could not
    /// be asked.
    Listed(Result<Vec<String>, Why>),
    /// Whether the port answered, or why not.
    Port(Result<(), Why>),
    /// The status of the answer to a GET, or why none came.
    Answered(Result<u16, Why>),
    /// How the command ended.
    Command(Ran),
}

/// Whether the check passes on what the machine gave: `Err` says why not.
pub(super) fn passes(check: &Check, seen: &Seen, until: Duration) -> Came {
    match (check, seen) {
        (Check::Log(words), Seen::Log(lines)) => log(lines, &words.0, false),
        (Check::LogUnhealthy(words), Seen::Log(lines)) => log(lines, &words.0, true),
        (
            Check::Node(words) | Check::Topic(words) | Check::Service(words) | Check::Action(words),
            Seen::Listed(listed),
        ) => ros(listed, &words.0, missing(check)),
        (Check::Port(_), Seen::Port(connected)) => connected.clone(),
        (Check::Url(_), Seen::Answered(answered)) => url(answered),
        (Check::Command(_), Seen::Command(ran)) => command(ran, until),
        _ => Err("was not run".to_string()),
    }
}

/// What a `log_unhealthy` check fails on: the line was written.
pub(super) const WRITTEN: &str = "was written";

/// Whether the log says the service is healthy: a line that holds one of
/// `needles` is what a `log` check wants, and what a `log_unhealthy` check
/// cannot have.
pub(super) fn log(lines: &Result<Vec<String>, Why>, needles: &[String], unhealthy: bool) -> Came {
    let lines = lines
        .as_ref()
        .map_err(|why| format!("could not be looked for: {why}"))?;
    match (written(lines, needles), unhealthy) {
        (true, false) | (false, true) => Ok(()),
        (false, false) => Err("was not written".to_string()),
        (true, true) => Err(WRITTEN.to_string()),
    }
}

/// Whether ROS has one of the names wanted; `missing` says what is the matter
/// where it has none: `is not up` for a node, `is not there` for the rest.
pub(super) fn ros(names: &Result<Vec<String>, Why>, wanted: &[String], missing: &str) -> Came {
    let names = names
        .as_ref()
        .map_err(|why| format!("could not be asked: {why}"))?;
    if named(names, wanted) {
        Ok(())
    } else {
        Err(missing.to_string())
    }
}

/// Whether the answer to a GET passes: 200 to 399.
pub(super) fn url(answered: &Result<u16, Why>) -> Came {
    let code = *answered.as_ref().map_err(Clone::clone)?;
    if code_passes(code) {
        Ok(())
    } else {
        Err(format!("answered {code}"))
    }
}

/// Whether the command exited with 0.
pub(super) fn command(ran: &Ran, until: Duration) -> Came {
    match ran {
        ran if ran.passed() => Ok(()),
        Ran::TooLong(..) => Err(format!(
            "did not end in {}s and was killed",
            until.as_secs()
        )),
        ran => Err(ran.why()),
    }
}

/// What is the matter with a name ROS does not have.
fn missing(check: &Check) -> &'static str {
    match check {
        Check::Node(_) => "is not up",
        _ => "is not there",
    }
}

/// Whether a line of the log holds one of `needles`, as written: the case
/// matters, and a needle is a substring of the line.
pub fn written(lines: &[String], needles: &[String]) -> bool {
    needles
        .iter()
        .any(|needle| lines.iter().any(|line| line.contains(needle)))
}

/// Whether one of `names` is `wanted`, with or without the slash in front.
pub fn named(names: &[String], wanted: &[String]) -> bool {
    fn bare(name: &str) -> &str {
        name.trim_start_matches('/')
    }
    wanted
        .iter()
        .any(|wanted| names.iter().any(|name| bare(name) == bare(wanted)))
}

/// Whether the code of an answer passes: 200 to 399, a redirect included.
pub fn code_passes(code: u16) -> bool {
    (200..400).contains(&code)
}

/// The lines of a log, as they were written.
pub(super) fn lines(said: &str) -> Vec<String> {
    said.lines().map(str::to_string).collect()
}

/// Whether the port answers before `until` runs out: connected to `127.0.0.1`
/// and then `::1` for a number, to the host named for an address.
pub(super) fn port(port: &Port, until: Duration) -> Result<(), Why> {
    let started = Instant::now();
    let addresses = addresses(port)?;
    let mut refused = false;
    let mut last: Option<std::io::Error> = None;
    for address in addresses {
        let Some(left) = until.checked_sub(started.elapsed()) else {
            break;
        };
        match TcpStream::connect_timeout(&address, left) {
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::TimedOut => break,
            Err(error) if error.kind() == ErrorKind::ConnectionRefused => refused = true,
            Err(error) => last = Some(error),
        }
    }
    Err(match (refused, last) {
        (true, _) => "is closed".to_string(),
        (false, Some(error)) => format!("could not be reached: {error}"),
        (false, None) => format!("did not answer in {}s", until.as_secs()),
    })
}

/// The addresses a port is at.
fn addresses(port: &Port) -> Result<Vec<SocketAddr>, Why> {
    match port {
        Port::Local(port) => Ok(vec![
            SocketAddr::from((Ipv4Addr::LOCALHOST, *port)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, *port)),
        ]),
        Port::At { host, port } => (host.as_str(), *port)
            .to_socket_addrs()
            .map(|found| found.collect())
            .map_err(|error| format!("could not be reached: {error}")),
    }
}

/// The status of what `address` answers to a GET before `until` runs out, as
/// `HTTP/1.1 200 OK` says it on the first line of the answer; a redirect is
/// not followed.
pub(super) fn get(address: &str, until: Duration) -> Result<u16, Why> {
    let (authority, host, port, target) = parts(address)?;
    let started = Instant::now();
    let found = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|error| format!("could not be reached: {error}"))?;
    let left = |started: Instant| {
        until
            .checked_sub(started.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| format!("did not answer in {}s", until.as_secs()))
    };
    let mut stream = None;
    let mut why = None;
    for address in found {
        match TcpStream::connect_timeout(&address, left(started)?) {
            Ok(connected) => {
                stream = Some(connected);
                break;
            }
            Err(error) if error.kind() == ErrorKind::TimedOut => {
                return Err(format!("did not answer in {}s", until.as_secs()));
            }
            Err(error) if error.kind() == ErrorKind::ConnectionRefused => {
                why = Some("is closed".to_string());
            }
            Err(error) => why = Some(format!("could not be reached: {error}")),
        }
    }
    let mut stream = stream
        .ok_or_else(|| why.unwrap_or_else(|| format!("did not answer in {}s", until.as_secs())))?;
    let ask = format!(
        "GET {target} HTTP/1.1\r\nHost: {authority}\r\nUser-Agent: rbm\r\nConnection: close\r\n\r\n"
    );
    let ask = stream
        .set_write_timeout(Some(left(started)?))
        .and_then(|()| stream.write_all(ask.as_bytes()));
    if let Err(error) = ask {
        return Err(format!("could not be asked: {error}"));
    }
    // The status line: read a byte at a time, as little as that is, until the
    // end of the first line.
    let mut head = Vec::new();
    let mut byte = [0];
    loop {
        let unread = stream.set_read_timeout(Some(left(started)?));
        if let Err(error) = unread {
            return Err(format!("could not be read: {error}"));
        }
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                head.push(byte[0]);
                if head.ends_with(b"\n") {
                    break;
                }
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return Err(format!("did not answer in {}s", until.as_secs()));
            }
            Err(error) => return Err(format!("could not be read: {error}")),
        }
    }
    let status = String::from_utf8_lossy(&head);
    let status = status.lines().next().unwrap_or_default().trim();
    let code = status
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok());
    code.ok_or_else(|| format!("answered nothing that reads as HTTP: {status}"))
}

/// An http address in its parts: the authority as written, the host, the
/// port, and the path asked for.
pub(super) fn parts(address: &str) -> Result<(String, String, u16, String), Why> {
    let rest = address
        .strip_prefix("http://")
        .ok_or_else(|| "is not an http address".to_string())?;
    let (authority, target) = match rest.split_once('/') {
        Some((authority, rest)) => (authority, format!("/{rest}")),
        None => (rest, "/".to_string()),
    };
    let port = |text: &str| {
        text.parse::<u16>()
            .map_err(|_| "names a port that is none".to_string())
    };
    // An address in brackets is IPv6, and its port follows the bracket.
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let (host, after) = bracketed
            .split_once(']')
            .ok_or_else(|| "is not an http address".to_string())?;
        let port = match after.strip_prefix(':') {
            Some(text) => port(text)?,
            None => 80,
        };
        (host, port)
    } else if let Some((host, text)) = authority.rsplit_once(':') {
        (host, port(text)?)
    } else {
        (authority, 80)
    };
    Ok((authority.to_string(), host.to_string(), port, target))
}

/// The line of a `command` check, run in the shell of the service as its unit
/// runs its own command.
pub(super) fn run_line(env: &Env, line: &str, until: Duration) -> Ran {
    run(env.command(line), until)
}
