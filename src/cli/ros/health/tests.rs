//! The counting of runs on times made up, and each check against what the
//! machine gives: a log file, a port, an http answer, a command, and ROS
//! through stand-ins on a `PATH` of their own.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

use tempfile::TempDir;

use super::*;
use crate::cli::ros::config::{Check, Port, Words, Workspace};
use crate::cli::ros::deploy::launchd::Launchd;
use crate::cli::shell::{ColorChoice, Shell, ShellOptions, Verbosity};
use crate::cli::test_support::SharedWriter;

const SEC: Duration = Duration::from_secs(1);

/// Where the made-up times start.
fn t0() -> SystemTime {
    SystemTime::UNIX_EPOCH + 1000 * SEC
}

/// The checks of a service as its file says them.
fn health(text: &str) -> Health {
    let file = format!("[[services]]\nname = \"driver\"\ncommand = \"a\"\n{text}");
    let units = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), &file)
        .unwrap()
        .units();
    units[0].health.clone().expect("the service has checks")
}

fn failed() -> Found {
    Found {
        failing: vec!["port 8765 is closed".to_string()],
        at_once: false,
    }
}

#[test]
fn a_passing_run_makes_a_service_healthy_at_once() {
    let health = health("[services.health]\n[[services.health.checks]]\nport = 8765\n");
    let mut history = History::default();
    assert_eq!(State::Starting, history.stands(&health), "nothing was run");
    history.record(&health, t0(), Some(Duration::ZERO), &Found::default());
    assert_eq!(State::Healthy, history.stands(&health));
    assert_eq!(Some(milliseconds(t0())), history.passed);
}

#[test]
fn retries_failed_runs_in_a_row_make_a_service_unhealthy_once_the_start_period_is_over() {
    let health = health(
        "[services.health]\nstart_period_sec = 30\nretries = 2\n[[services.health.checks]]\nport = 8765\n",
    );
    let mut history = History::default();
    history.record(&health, t0(), Some(10 * SEC), &failed());
    assert_eq!(State::Starting, history.stands(&health));
    assert_eq!(
        0, history.failures,
        "a failure inside the start period is not counted"
    );
    history.record(&health, t0(), Some(31 * SEC), &failed());
    assert_eq!(
        State::Starting,
        history.stands(&health),
        "one counted failure"
    );
    history.record(&health, t0(), Some(41 * SEC), &failed());
    assert_eq!(State::Unhealthy, history.stands(&health), "two in a row");

    // A pass in between starts the count again, and the service stays healthy
    // until retries fail in a row.
    let mut history = History::default();
    history.record(&health, t0(), Some(31 * SEC), &failed());
    history.record(&health, t0(), Some(41 * SEC), &Found::default());
    history.record(&health, t0(), Some(51 * SEC), &failed());
    assert_eq!(State::Healthy, history.stands(&health));
    assert_eq!(1, history.failures);
}

#[test]
fn a_log_unhealthy_line_makes_a_service_unhealthy_at_once() {
    let health = health(
        "[services.health]\nstart_period_sec = 30\nretries = 5\n[[services.health.checks]]\nlog_unhealthy = \"FATAL\"\n",
    );
    let mut history = History::default();
    history.record(
        &health,
        t0(),
        Some(3 * SEC),
        &Found {
            failing: vec!["log_unhealthy \"FATAL\" was written".to_string()],
            at_once: true,
        },
    );
    assert_eq!(
        State::Unhealthy,
        history.stands(&health),
        "inside the start period too"
    );
}

#[test]
fn where_nothing_was_counted_since_the_start_one_failed_run_counts_as_retries_once_the_service_had_the_time()
 {
    // A start period of 10 s and two retries of 5 s: the service had the time at 20 s.
    let health = health(
        "[services.health]\nstart_period_sec = 10\nretries = 2\ninterval_sec = 5\n[[services.health.checks]]\nport = 8765\n",
    );
    let mut history = History::default();
    history.record(&health, t0(), Some(15 * SEC), &failed());
    assert_eq!(State::Starting, history.stands(&health));
    history.record(&health, t0(), Some(25 * SEC), &failed());
    assert_eq!(
        State::Unhealthy,
        history.stands(&health),
        "a service that has been failing all along is not called starting"
    );
}

#[test]
fn a_unit_that_is_not_running_is_unhealthy_at_once() {
    let health = health("[services.health]\n[[services.health.checks]]\nport = 8765\n");
    let mut history = History::default();
    history.record(&health, t0(), None, &Found::not_running());
    assert_eq!(State::Unhealthy, history.stands(&health));
}

#[test]
fn another_start_empties_what_was_counted_and_keeps_where_the_log_was_read_to() {
    let health = health("[services.health]\n[[services.health.checks]]\nport = 8765\n");
    let mut history = History::default();
    history.from(None, Some(t0()));
    history.record(&health, t0(), Some(Duration::ZERO), &failed());
    history.log_seen = 120;
    assert!(
        !history.from(None, Some(t0() + SEC)),
        "the same start, dated a moment apart"
    );
    assert_eq!(1, history.failures);
    assert_eq!(
        Some(milliseconds(t0() + SEC)),
        history.started,
        "dated anew"
    );
    assert!(history.from(None, Some(t0() + 60 * SEC)), "another start");
    assert_eq!(
        History {
            started: Some(milliseconds(t0() + 60 * SEC)),
            log_from: 120,
            log_seen: 120,
            ..History::default()
        },
        history
    );
    assert_eq!(State::Starting, history.stands(&health));
}

#[test]
fn the_run_of_launchd_is_told_by_its_process_and_dated_from_the_first_sighting() {
    let health = health("[services.health]\n[[services.health.checks]]\nport = 8765\n");
    let mut history = History::default();
    history.from(Some("4242"), Some(t0()));
    history.record(&health, t0(), Some(Duration::ZERO), &failed());
    assert!(
        !history.from(Some("4242"), Some(t0() + 30 * SEC)),
        "the same process: the start stays that of the first sighting"
    );
    assert_eq!(Some(milliseconds(t0())), history.started);
    assert_eq!(1, history.failures);
    assert!(
        history.from(Some("4243"), Some(t0() + 60 * SEC)),
        "another process is another run"
    );
    assert_eq!(0, history.failures);
}

#[test]
fn a_run_is_due_once_the_interval_passed_since_the_last() {
    let health =
        health("[services.health]\ninterval_sec = 5\n[[services.health.checks]]\nport = 1\n");
    let mut history = History::default();
    assert_eq!(None, history.until_due(&health, t0()), "nothing was run");
    history.record(&health, t0(), Some(Duration::ZERO), &Found::default());
    assert_eq!(Some(3 * SEC), history.until_due(&health, t0() + 2 * SEC));
    assert_eq!(None, history.until_due(&health, t0() + 5 * SEC));
}

#[test]
fn what_was_counted_is_kept_in_the_cache_between_commands() {
    let cache = TempDir::new().unwrap();
    let health = health("[services.health]\n[[services.health.checks]]\nport = 8765\n");
    let mut history = History::default();
    history.from(None, Some(t0()));
    history.record(&health, t0(), Some(Duration::ZERO), &Found::default());
    history.keep(Some(cache.path()), "driver.service");
    assert_eq!(history, History::kept(Some(cache.path()), "driver.service"));
    assert!(cache.path().join("driver.service.json").is_file());
    history.keep(None, "x.service");
    fs::write(cache.path().join("other.service.json"), "not json").unwrap();
    assert_eq!(
        History::default(),
        History::kept(Some(cache.path()), "other.service"),
        "a file that is not a history counts as nothing"
    );
}

#[test]
fn a_verdict_says_why_in_a_sentence() {
    let verdict = |failing: &[&str]| Verdict {
        unit: "driver.service".to_string(),
        state: State::Unhealthy,
        failing: failing.iter().map(|why| why.to_string()).collect(),
        failures: 3,
        total: 3,
        last: None,
        next: None,
    };
    assert_eq!(
        Some(
            "2 of 3 checks fail: topic /joint_states is not there, port 8765 is closed".to_string()
        ),
        verdict(&["topic /joint_states is not there", "port 8765 is closed"]).said()
    );
    assert_eq!(
        Some("checks not run: not running".to_string()),
        verdict(&[NOT_RUNNING]).said()
    );
    assert_eq!(None, verdict(&[]).said());
    assert_eq!(
        "\"unhealthy\"",
        serde_json::to_string(&State::Unhealthy).unwrap()
    );
    assert_eq!("UNHEALTHY", State::Unhealthy.label());
    assert_eq!(StatusStyle::Warning, State::Starting.style());
}

#[test]
fn a_line_is_looked_for_as_written_and_a_name_with_or_without_its_slash() {
    assert!(checks::written(
        &["EtherCAT connected, 2 drives".to_string()],
        &["EtherCAT connected".to_string()]
    ));
    assert!(!checks::written(
        &["ethercat connected".to_string()],
        &["EtherCAT connected".to_string()],
    ));
    assert!(checks::named(
        &["/driver_node".to_string()],
        &["driver_node".to_string()]
    ));
    assert!(checks::named(
        &["joint_states".to_string()],
        &["/joint_states".to_string()]
    ));
    assert!(!checks::named(
        &["/driver_node".to_string()],
        &["/chassis_node".to_string()]
    ));
    assert!((200..400).all(checks::code_passes));
    assert!(!checks::code_passes(404));
    assert!(!checks::code_passes(199));
}

#[test]
fn each_check_says_what_is_the_matter_where_it_fails() {
    let words = |names: &[&str]| Words(names.iter().map(|name| name.to_string()).collect());
    let lines = |text: &str| Seen::Log(Ok(checks::lines(text)));
    let listed =
        |names: &[&str]| Seen::Listed(Ok(names.iter().map(|name| name.to_string()).collect()));
    let url = Check::Url("http://localhost:8765/".to_string());
    assert_eq!(
        Ok(()),
        checks::passes(&Check::Log(words(&["ready"])), &lines("ready\n"), SEC)
    );
    assert_eq!(
        Err("was not written".to_string()),
        checks::passes(&Check::Log(words(&["ready"])), &lines("starting\n"), SEC)
    );
    assert_eq!(
        Err("was written".to_string()),
        checks::passes(
            &Check::LogUnhealthy(words(&["FATAL"])),
            &lines("a FATAL error\n"),
            SEC
        )
    );
    assert_eq!(
        Ok(()),
        checks::passes(
            &Check::LogUnhealthy(words(&["FATAL"])),
            &lines("fine\n"),
            SEC
        )
    );
    assert_eq!(
        Err("could not be looked for: the journal could not be read: nope".to_string()),
        checks::passes(
            &Check::Log(words(&["ready"])),
            &Seen::Log(Err("the journal could not be read: nope".to_string())),
            SEC
        )
    );
    assert_eq!(
        Err("is not up".to_string()),
        checks::passes(
            &Check::Node(words(&["/driver_node"])),
            &listed(&["/other"]),
            SEC
        )
    );
    assert_eq!(
        Err("is not there".to_string()),
        checks::passes(&Check::Topic(words(&["/joint_states"])), &listed(&[]), SEC)
    );
    assert_eq!(
        Err("could not be asked: neither `ros2` nor `rosnode` is on the PATH after the source scripts".to_string()),
        checks::passes(
            &Check::Topic(words(&["/joint_states"])),
            &Seen::Listed(Err(
                "neither `ros2` nor `rosnode` is on the PATH after the source scripts".to_string()
            )),
            SEC
        )
    );
    assert_eq!(Ok(()), checks::passes(&url, &Seen::Answered(Ok(302)), SEC));
    assert_eq!(
        Err("answered 500".to_string()),
        checks::passes(&url, &Seen::Answered(Ok(500)), SEC)
    );
    assert_eq!(
        Err("did not answer in 5s".to_string()),
        checks::passes(
            &url,
            &Seen::Answered(Err("did not answer in 5s".to_string())),
            SEC
        )
    );
    let command = Check::Command("sleep 9".to_string());
    assert_eq!(
        Ok(()),
        checks::passes(
            &command,
            &Seen::Command(Ran::Ended(
                std::process::ExitStatus::default(),
                String::new(),
                String::new()
            )),
            SEC
        )
    );
    assert_eq!(
        Err("exited with status 3".to_string()),
        checks::passes(
            &command,
            &Seen::Command(Ran::Ended(
                std::os::unix::process::ExitStatusExt::from_raw(3 << 8),
                String::new(),
                String::new()
            )),
            SEC
        )
    );
    assert_eq!(
        Err("did not end in 1s and was killed".to_string()),
        checks::passes(
            &command,
            &Seen::Command(Ran::TooLong(String::new(), String::new())),
            SEC
        )
    );
    assert_eq!(
        Err("could not run: No such file or directory".to_string()),
        checks::passes(
            &command,
            &Seen::Command(Ran::NotRun("No such file or directory".to_string())),
            SEC
        )
    );
    assert_eq!(
        Err("was not run".to_string()),
        checks::passes(&Check::Port(Port::Local(80)), &listed(&[]), SEC),
        "what the machine gave is of another check"
    );
}

#[test]
fn an_http_address_is_read_into_its_parts() {
    let parts = |address: &str| checks::parts(address);
    let case = |authority: &str, host: &str, port: u16, target: &str| {
        Ok((
            authority.to_string(),
            host.to_string(),
            port,
            target.to_string(),
        ))
    };
    assert_eq!(
        case("localhost:8765", "localhost", 8765, "/x"),
        parts("http://localhost:8765/x")
    );
    assert_eq!(
        case("example.org", "example.org", 80, "/"),
        parts("http://example.org")
    );
    assert_eq!(
        case("[::1]:8080", "::1", 8080, "/"),
        parts("http://[::1]:8080/")
    );
    assert_eq!(case("[::1]", "::1", 80, "/a/b"), parts("http://[::1]/a/b"));
    assert!(parts("https://example.org").is_err());
    assert!(parts("http://host:99999/").is_err());
    assert!(parts("http://[::1:8080/").is_err());
}

/// The needles as one pattern, each as the literal it is.
#[test]
fn the_needles_are_one_pattern_of_literals() {
    assert_eq!(
        r"EtherCAT\ connected|a\.b\[c\]",
        pattern(&["EtherCAT connected".to_string(), "a.b[c]".to_string()])
    );
}

/// A service with checks as its file says them, its log in a directory of its
/// own, and a shell whose `PATH` is the one its file names.
struct Service {
    root: TempDir,
    unit: Unit,
    states: Vec<UnitState>,
}

impl Service {
    /// The service with `checks`, known as `active` or not, up for `up` seconds.
    fn new(checks: &str, active: bool, up: u64) -> Self {
        let root = TempDir::new().unwrap();
        fs::create_dir_all(root.path().join("logs")).unwrap();
        fs::create_dir_all(root.path().join("bin")).unwrap();
        let text = format!(
            "[launchd]\nlog_dir = \"{}/logs\"\n[[services]]\nname = \"driver\"\ncommand = \"a\"\nhome = \"{root}\"\nenvironment = {{ PATH = \"{root}/bin:/usr/bin:/bin\" }}\n[services.health]\ninterval_sec = 1\ntimeout_sec = 1\n{checks}",
            root.path().display(),
            root = root.path().display()
        );
        let unit = Workspace::parse(root.path(), &root.path().join("rbm.toml"), &text)
            .unwrap()
            .units()
            .remove(0);
        let states = vec![UnitState {
            id: "driver.service".to_string(),
            load_state: "loaded".to_string(),
            active_state: if active { "active" } else { "inactive" }.to_string(),
            sub_state: if active { "running" } else { "dead" }.to_string(),
            unit_file_state: "enabled".to_string(),
            description: String::new(),
            restarts: None,
            active_for: active.then(|| Duration::from_secs(up)),
            result: None,
            exit: None,
        }];
        Self { root, unit, states }
    }

    /// A stand-in program in the `PATH` of the service.
    fn program(&self, name: &str, text: &str) {
        let path = self.root.path().join("bin").join(name);
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Look at the service, keeping what was counted in `cache`.
    fn look(&self, manager: &dyn Manager, cache: &Path) -> Verdict {
        let units = [&self.unit];
        look(&units, &self.states, manager, Some(cache))
            .remove("driver.service")
            .expect("the service has checks")
    }
}

fn shell() -> (Shell, SharedWriter) {
    let human = SharedWriter::default();
    let shell = Shell::with_writers(
        ShellOptions {
            color: ColorChoice::Never,
            verbosity: Verbosity::Normal,
        },
        false,
        false,
        None,
        None,
        Box::new(human.clone()),
        Box::new(std::io::sink()),
    );
    (shell, human)
}

#[test]
fn a_log_check_reads_the_log_file_and_a_port_check_the_port() {
    let service = Service::new(
        "[[services.health.checks]]\nlog = \"EtherCAT connected\"\n\n[[services.health.checks]]\nport = 1\n",
        true,
        0,
    );
    fs::write(service.root.path().join("logs/driver.log"), "starting\n").unwrap();
    let cache = TempDir::new().unwrap();
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, cache.path());
    assert_eq!(
        State::Starting,
        verdict.state,
        "nothing was counted yet, and the service is young"
    );
    assert_eq!(
        Some(
            "2 of 2 checks fail: log \"EtherCAT connected\" was not written, port 1 is closed"
                .to_string()
        ),
        verdict.said()
    );
    assert_eq!(
        1, verdict.failures,
        "counted once, not as retries at once: the service is young"
    );
    assert_eq!(2, verdict.total);
    // A line written since is seen by the next run, once the interval passed;
    // the port stays closed.
    fs::write(
        service.root.path().join("logs/driver.log"),
        "starting\nEtherCAT connected\n",
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let verdict = service.look(&manager, cache.path());
    assert_eq!(
        Some("1 of 2 checks fail: port 1 is closed".to_string()),
        verdict.said(),
        "the file was read from where it was read to"
    );
    assert!(
        cache.path().join("driver.service.json").is_file(),
        "what was counted is kept"
    );
}

#[test]
fn a_fatal_line_is_unhealthy_at_once_and_the_log_is_read_from_where_it_was() {
    let service = Service::new(
        "[[services.health.checks]]\nlog_unhealthy = \"FATAL\"\n",
        true,
        60,
    );
    let log = service.root.path().join("logs/driver.log");
    fs::write(&log, "all good\n").unwrap();
    let cache = TempDir::new().unwrap();
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, cache.path());
    assert_eq!(
        State::Healthy,
        verdict.state,
        "nothing was counted, and nothing bad was written"
    );
    assert_eq!(None, verdict.said());
    fs::write(&log, "all good\nFATAL: the bus is gone\n").unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let verdict = service.look(&manager, cache.path());
    assert_eq!(State::Unhealthy, verdict.state);
    assert_eq!(
        Some("1 of 1 checks fail: log \"FATAL\" was written".to_string()),
        verdict.said()
    );
}

#[test]
fn a_service_that_is_not_running_fails_at_once_without_reading_anything() {
    let service = Service::new("[[services.health.checks]]\nport = 1\n", false, 0);
    let cache = TempDir::new().unwrap();
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, cache.path());
    assert_eq!(State::Unhealthy, verdict.state);
    assert_eq!(
        Some("checks not run: not running".to_string()),
        verdict.said()
    );
}

/// Answer the one request `listener` gets with `answer`, once the request
/// was read to its end: a connection closed with something unread is reset,
/// and the one who asked reads that, not the answer.
fn serving(listener: TcpListener, answer: &'static str) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut asked = Vec::new();
        let mut byte = [0];
        while !asked.ends_with(b"\r\n\r\n") && stream.read_exact(&mut byte).is_ok() {
            asked.push(byte[0]);
        }
        stream.write_all(answer.as_bytes()).unwrap();
    })
}

#[test]
fn a_port_check_connects_and_a_url_check_asks() {
    // Two servers: the port check would take the one answer the other has.
    let open = TcpListener::bind("127.0.0.1:0").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (open, port) = (
        open.local_addr().unwrap().port(),
        listener.local_addr().unwrap().port(),
    );
    let service = Service::new(
        &format!(
            "[[services.health.checks]]\nport = {open}\n\n[[services.health.checks]]\nurl = \"http://localhost:{port}/health\"\n"
        ),
        true,
        3600,
    );
    let answered = serving(listener, "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let cache = TempDir::new().unwrap();
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, cache.path());
    answered.join().unwrap();
    assert_eq!(State::Healthy, verdict.state, "{:?}", verdict.said());
    assert_eq!(None, verdict.said());
}

#[test]
fn a_url_check_is_answered_what_the_server_says() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let service = Service::new(
        &format!("[[services.health.checks]]\nurl = \"http://127.0.0.1:{port}/\"\n"),
        true,
        3600,
    );
    let answered = serving(listener, "HTTP/1.1 503 Service Unavailable\r\n\r\n");
    let cache = TempDir::new().unwrap();
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, cache.path());
    answered.join().unwrap();
    assert_eq!(
        State::Unhealthy,
        verdict.state,
        "up for long, failing at once"
    );
    assert_eq!(
        Some(format!(
            "1 of 1 checks fail: url http://127.0.0.1:{port}/ answered 503"
        )),
        verdict.said()
    );
}

#[test]
fn a_command_check_runs_the_line_in_the_shell_of_the_service() {
    let service = Service::new(
        "[[services.health.checks]]\ncommand = \"exit 0\"\n\n[[services.health.checks]]\ncommand = \"exit 3\"\n\n[[services.health.checks]]\ncommand = \"sleep 9\"\n",
        true,
        3600,
    );
    let cache = TempDir::new().unwrap();
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, cache.path());
    assert_eq!(
        Some(
            "2 of 3 checks fail: command `exit 3` exited with status 3, command `sleep 9` did not end in 1s and was killed".to_string()
        ),
        verdict.said()
    );
    assert_eq!(State::Unhealthy, verdict.state);
}

#[test]
fn a_ros_check_lists_what_ros_has_through_the_shell_of_the_service() {
    let service = Service::new(
        "[[services.health.checks]]\nnode = \"/driver_node\"\n\n[[services.health.checks]]\ntopic = \"/joint_states\"\n\n[[services.health.checks]]\nservice = \"/reset\"\n",
        true,
        3600,
    );
    service.program(
        "ros2",
        "#!/bin/sh\ncase \"$1 $2\" in\n  'node list') printf '/driver_node\\n/other\\n' ;;\n  'topic list') printf '/joint_states\\n' ;;\n  *) echo 'no daemon' >&2; exit 1 ;;\nesac\n",
    );
    let cache = TempDir::new().unwrap();
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, cache.path());
    assert_eq!(
        Some("1 of 3 checks fail: service /reset could not be asked: `ros2 service list` exited with status 1".to_string()),
        verdict.said()
    );
}

#[test]
fn a_ros_check_of_the_first_generation_lists_with_its_tools_and_sees_no_actions() {
    let service = Service::new(
        "[[services.health.checks]]\nnode = \"driver_node\"\n\n[[services.health.checks]]\naction = \"/navigate\"\n",
        true,
        3600,
    );
    service.program("rosnode", "#!/bin/sh\necho /driver_node\n");
    let cache = TempDir::new().unwrap();
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, cache.path());
    assert_eq!(
        Some(
            "1 of 2 checks fail: action /navigate could not be asked: ROS 1 lists no actions"
                .to_string()
        ),
        verdict.said()
    );
}

#[test]
fn a_ros_check_says_where_neither_ros_is_to_be_found() {
    let service = Service::new(
        "[[services.health.checks]]\ntopic = \"/joint_states\"\n",
        true,
        3600,
    );
    let cache = TempDir::new().unwrap();
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, cache.path());
    assert_eq!(
        Some("1 of 1 checks fail: topic /joint_states could not be asked: neither `ros2` nor `rosnode` is on the PATH after the source scripts".to_string()),
        verdict.said()
    );
}
