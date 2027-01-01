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
use crate::cli::ros::config::{Check, Generation, Port, Ros, Workspace};
use crate::cli::ros::deploy::launchd::Launchd;
use crate::cli::shell::{ColorChoice, Shell, ShellOptions, Verbosity};
use crate::cli::test_support::SharedWriter;

const SEC: Duration = Duration::from_secs(1);

/// Where the made-up times start.
fn t0() -> SystemTime {
    SystemTime::UNIX_EPOCH + 1000 * SEC
}

/// The `healthcheck` of a service as its file says it.
fn health(text: &str) -> Health {
    let file = format!("[[services]]\nname = \"driver\"\ncommand = \"a\"\n{text}");
    let units = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), &file)
        .unwrap()
        .units();
    units[0].health.clone().expect("the service has checks")
}

fn failed() -> Vec<String> {
    vec!["port 8765 is closed".to_string()]
}

/// Why the run of a unit that is not running fails.
fn not_running() -> Vec<String> {
    vec![NOT_RUNNING.to_string()]
}

#[test]
fn a_passing_run_makes_a_service_healthy_at_once() {
    let health = health("healthcheck.test = [\"PORT\", 8765]\n");
    let mut history = History::default();
    assert_eq!(State::Starting, history.stands(&health), "nothing was run");
    history.record(&health, t0(), Some(Duration::ZERO), &[]);
    assert_eq!(State::Healthy, history.stands(&health));
    assert_eq!(Some(milliseconds(t0())), history.passed);
}

#[test]
fn retries_failed_runs_in_a_row_make_a_service_unhealthy_once_the_start_period_is_over() {
    let health = health(
        "healthcheck.start_period = \"30s\"\nhealthcheck.retries = 2\nhealthcheck.test = [\"PORT\", 8765]\n",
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
    history.record(&health, t0(), Some(41 * SEC), &[]);
    history.record(&health, t0(), Some(51 * SEC), &failed());
    assert_eq!(State::Healthy, history.stands(&health));
    assert_eq!(1, history.failures);
}

#[test]
fn where_nothing_was_counted_since_the_start_one_failed_run_counts_as_retries_once_the_service_had_the_time()
 {
    // A start period of 10 s and two retries of 5 s: the service had the time at 20 s.
    let health = health(
        "healthcheck.start_period = \"10s\"\nhealthcheck.retries = 2\nhealthcheck.interval = \"5s\"\nhealthcheck.test = [\"PORT\", 8765]\n",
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
    let health = health("healthcheck.test = [\"PORT\", 8765]\n");
    let mut history = History::default();
    history.record(&health, t0(), None, &not_running());
    assert_eq!(State::Unhealthy, history.stands(&health));
}

#[test]
fn another_start_empties_what_was_counted_and_keeps_where_the_log_was_read_to() {
    let health = health("healthcheck.test = [\"PORT\", 8765]\n");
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
    let health = health("healthcheck.test = [\"PORT\", 8765]\n");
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
    let health = health("healthcheck.interval = \"5s\"\nhealthcheck.test = [\"PORT\", 1]\n");
    let mut history = History::default();
    assert_eq!(None, history.until_due(&health, t0()), "nothing was run");
    history.record(&health, t0(), Some(Duration::ZERO), &[]);
    assert_eq!(Some(3 * SEC), history.until_due(&health, t0() + 2 * SEC));
    assert_eq!(None, history.until_due(&health, t0() + 5 * SEC));
}

#[test]
fn what_was_counted_is_kept_in_the_cache_between_commands() {
    let cache = TempDir::new().unwrap();
    let health = health("healthcheck.test = [\"PORT\", 8765]\n");
    let mut history = History::default();
    history.from(None, Some(t0()));
    history.record(&health, t0(), Some(Duration::ZERO), &[]);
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
        last: None,
        next: None,
    };
    assert_eq!(
        Some("the check fails: ros2 node /driver_node is not up".to_string()),
        verdict(&["ros2 node /driver_node is not up"]).said()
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
        "EtherCAT connected"
    ));
    assert!(!checks::written(
        &["ethercat connected".to_string()],
        "EtherCAT connected",
    ));
    assert!(checks::named(&["/driver_node".to_string()], "driver_node"));
    assert!(checks::named(
        &["joint_states".to_string()],
        "/joint_states"
    ));
    assert!(!checks::named(
        &["/driver_node".to_string()],
        "/chassis_node"
    ));
    assert!((200..400).all(checks::code_passes));
    assert!(!checks::code_passes(404));
    assert!(!checks::code_passes(199));
}

#[test]
fn each_check_says_what_is_the_matter_where_it_fails() {
    let ros = |name: &str| Ros {
        generation: Generation::Ros2,
        name: name.to_string(),
    };
    let lines = |text: &str| Seen::Log(Ok(checks::lines(text)));
    let listed =
        |names: &[&str]| Seen::Listed(Ok(names.iter().map(|name| name.to_string()).collect()));
    let url = Check::Url("http://localhost:8765/".to_string());
    let passes = |check: &Check, seen: &Seen| checks::passes(check, seen, SEC);
    assert_eq!(
        Ok(()),
        passes(&Check::Log("ready".to_string()), &lines("ready\n"))
    );
    assert_eq!(
        Err("was not written".to_string()),
        passes(&Check::Log("ready".to_string()), &lines("starting\n"))
    );
    assert_eq!(
        Err("could not be looked for: the journal could not be read: nope".to_string()),
        passes(
            &Check::Log("ready".to_string()),
            &Seen::Log(Err("the journal could not be read: nope".to_string())),
        )
    );
    assert_eq!(
        Err("is not up".to_string()),
        passes(&Check::Node(ros("/driver_node")), &listed(&["/other"]))
    );
    assert_eq!(
        Err("is not there".to_string()),
        passes(&Check::Service(ros("/reset")), &listed(&[]))
    );
    assert_eq!(
        Err("could not be asked: `ros2` is not on the PATH after the source scripts".to_string()),
        passes(
            &Check::Service(ros("/reset")),
            &Seen::Listed(Err(
                "`ros2` is not on the PATH after the source scripts".to_string()
            )),
        )
    );
    // A topic is publishing where a message of it comes before the deadline.
    let came = |status: std::process::ExitStatus| {
        Seen::Topic(Ok(Ran::Ended(
            status,
            "header:\n  seq: 1\n".to_string(),
            String::new(),
        )))
    };
    assert_eq!(
        Ok(()),
        passes(
            &Check::Topic(ros("/joint_states")),
            &came(std::process::ExitStatus::default())
        )
    );
    assert_eq!(
        Err("published nothing in 1s".to_string()),
        passes(
            &Check::Topic(ros("/joint_states")),
            &Seen::Topic(Ok(Ran::TooLong(String::new(), String::new())))
        )
    );
    assert_eq!(
        Err("exited with status 1".to_string()),
        passes(
            &Check::Topic(ros("/joint_states")),
            &came(std::os::unix::process::ExitStatusExt::from_raw(1 << 8))
        )
    );
    assert_eq!(
        Err("could not be asked: `ros2` is not on the PATH after the source scripts".to_string()),
        passes(
            &Check::Topic(ros("/joint_states")),
            &Seen::Topic(Err(
                "`ros2` is not on the PATH after the source scripts".to_string()
            )),
        )
    );
    assert_eq!(Ok(()), passes(&url, &Seen::Answered(Ok(302))));
    assert_eq!(
        Err("answered 500".to_string()),
        passes(&url, &Seen::Answered(Ok(500)))
    );
    assert_eq!(
        Err("did not answer in 5s".to_string()),
        passes(
            &url,
            &Seen::Answered(Err("did not answer in 5s".to_string()))
        )
    );
    let line = Check::Shell("sleep 9".to_string());
    let ended = |status: std::process::ExitStatus| {
        Seen::Run(Ran::Ended(status, String::new(), String::new()))
    };
    assert_eq!(
        Ok(()),
        passes(&line, &ended(std::process::ExitStatus::default()))
    );
    assert_eq!(
        Err("exited with status 3".to_string()),
        passes(
            &line,
            &ended(std::os::unix::process::ExitStatusExt::from_raw(3 << 8))
        )
    );
    assert_eq!(
        Err("did not end in 1s and was killed".to_string()),
        passes(
            &line,
            &Seen::Run(Ran::TooLong(String::new(), String::new()))
        )
    );
    assert_eq!(
        Err("could not run: No such file or directory".to_string()),
        passes(
            &Check::Cmd(vec!["curl".to_string()]),
            &Seen::Run(Ran::NotRun("No such file or directory".to_string()))
        )
    );
    assert_eq!(
        Ok(()),
        passes(&Check::Port(Port::Local(80)), &Seen::Port(Ok(())))
    );
    assert_eq!(
        Err("was not run".to_string()),
        passes(&Check::Port(Port::Local(80)), &listed(&[])),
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

/// A line looked for is a pattern of its literals.
#[test]
fn a_line_looked_for_is_a_pattern_of_literals() {
    assert_eq!(r"EtherCAT\ connected", pattern("EtherCAT connected"));
    assert_eq!(r"a\.b\[c\]", pattern("a.b[c]"));
}
/// A service with a `healthcheck` as its file says it, its log in a directory
/// of its own, and a shell whose `PATH` is the one its file names.
struct Service {
    root: TempDir,
    unit: Unit,
    states: Vec<UnitState>,
}

impl Service {
    /// The service with `test`, known as `active` or not, up for `up` seconds.
    fn new(test: &str, active: bool, up: u64) -> Self {
        let root = TempDir::new().unwrap();
        fs::create_dir_all(root.path().join("logs")).unwrap();
        fs::create_dir_all(root.path().join("bin")).unwrap();
        let text = format!(
            "[launchd]\nlog_dir = \"{}/logs\"\n[[services]]\nname = \"driver\"\ncommand = \"a\"\nhome = \"{root}\"\nenvironment = {{ PATH = \"{root}/bin:/usr/bin:/bin\" }}\nhealthcheck.interval = \"1s\"\nhealthcheck.timeout = \"1s\"\n{test}",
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
            .expect("the service has a test")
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
fn a_log_check_reads_the_log_file_from_where_it_was_read_to() {
    let service = Service::new(
        "healthcheck.test = [\"LOG\", \"EtherCAT connected\"]\n",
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
        Some("the check fails: log \"EtherCAT connected\" was not written".to_string()),
        verdict.said()
    );
    assert_eq!(
        1, verdict.failures,
        "counted once, not as retries at once: the service is young"
    );
    // A line written since is seen by the next run, once the interval passed.
    fs::write(
        service.root.path().join("logs/driver.log"),
        "starting\nEtherCAT connected\n",
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let verdict = service.look(&manager, cache.path());
    assert_eq!(State::Healthy, verdict.state, "{:?}", verdict.said());
    assert_eq!(None, verdict.said());
    assert!(
        cache.path().join("driver.service.json").is_file(),
        "what was counted is kept"
    );
}

#[test]
fn a_port_check_reads_the_port() {
    let open = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = open.local_addr().unwrap().port();
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let service = Service::new(
        &format!("healthcheck.test = [\"PORT\", {closed}]\n"),
        true,
        3600,
    );
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    assert_eq!(
        Some(format!("the check fails: port {closed} is closed")),
        verdict.said()
    );
    assert_eq!(
        State::Unhealthy,
        verdict.state,
        "up for long, failing at once"
    );
    let service = Service::new(
        &format!("healthcheck.test = [\"PORT\", {open}]\n"),
        true,
        3600,
    );
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    assert_eq!(State::Healthy, verdict.state, "{:?}", verdict.said());
    assert_eq!(None, verdict.said());
}

#[test]
fn a_service_that_is_not_running_fails_at_once_without_reading_anything() {
    let service = Service::new("healthcheck.test = [\"PORT\", 1]\n", false, 0);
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
    let open = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = open.local_addr().unwrap().port();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let service = Service::new(
        &format!("healthcheck.test = [\"PORT\", {open}]\n"),
        true,
        3600,
    );
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    assert_eq!(State::Healthy, verdict.state, "{:?}", verdict.said());
    assert_eq!(None, verdict.said());

    let service = Service::new(
        &format!("healthcheck.test = [\"URL\", \"http://localhost:{port}/health\"]\n"),
        true,
        3600,
    );
    let answered = serving(listener, "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    answered.join().unwrap();
    assert_eq!(State::Healthy, verdict.state, "{:?}", verdict.said());
    assert_eq!(None, verdict.said());
}
#[test]
fn a_url_check_is_answered_what_the_server_says() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let service = Service::new(
        &format!("healthcheck.test = [\"URL\", \"http://127.0.0.1:{port}/\"]\n"),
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
            "the check fails: url http://127.0.0.1:{port}/ answered 503"
        )),
        verdict.said()
    );
}

#[test]
fn a_cmd_shell_check_runs_the_line_in_the_shell_of_the_service() {
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    for (line, matter) in [
        ("exit 3", "exited with status 3"),
        ("sleep 9", "did not end in 1s and was killed"),
    ] {
        let service = Service::new(
            &format!("healthcheck.test = [\"CMD-SHELL\", \"{line}\"]\n"),
            true,
            3600,
        );
        let verdict = service.look(&manager, TempDir::new().unwrap().path());
        assert_eq!(
            Some(format!("the check fails: command `{line}` {matter}")),
            verdict.said()
        );
        assert_eq!(State::Unhealthy, verdict.state);
    }
    // One that exits with 0 passes.
    let service = Service::new(
        "healthcheck.test = [\"CMD-SHELL\", \"exit 0\"]\n",
        true,
        3600,
    );
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    assert_eq!(State::Healthy, verdict.state, "{:?}", verdict.said());
}
#[test]
fn a_cmd_check_runs_the_program_with_its_arguments_as_written() {
    // The stand-in passes where it was given four arguments, each as written
    // and none read by a shell, in the directory and with the variables of
    // the service.
    let service = Service::new(
        "healthcheck.test = [\"CMD\", \"argv\", \"a b\", \"$HOME\", \"*\", \"-n\"]\n",
        true,
        3600,
    );
    service.program(
        "argv",
        "#!/bin/sh\n[ \"$#\" = 4 ] && [ \"$1\" = 'a b' ] && [ \"$2\" = '$HOME' ] && [ \"$3\" = '*' ] && [ \"$4\" = '-n' ] && [ \"$PWD\" = \"$HOME\" ] && [ -n \"$PATH\" ]\n",
    );
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    assert_eq!(State::Healthy, verdict.state, "{:?}", verdict.said());

    // A program that is not there: the shell says so with 127.
    let service = Service::new(
        "healthcheck.test = [\"CMD\", \"no-such-program\"]\n",
        true,
        3600,
    );
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    assert_eq!(
        Some(
            "the check fails: command `no-such-program` was not found on the PATH after the source scripts"
                .to_string()
        ),
        verdict.said()
    );
}

/// What the shell of a service is told to run for a `CMD`: the scripts
/// sourced, and then the program and its arguments as they are.
#[test]
fn a_cmd_is_handed_over_to_a_bash_inside_the_shell_of_the_service() {
    let service = Service::new("healthcheck.test = [\"CMD\", \"curl\"]\n", true, 0);
    let mut unit = service.unit.clone();
    unit.shell = Path::new("/bin/bash").into();
    let words = |unit: &Unit, argv: &[&str]| {
        let argv = argv.iter().map(|word| word.to_string()).collect::<Vec<_>>();
        Env::of(unit)
            .argv(&argv)
            .get_args()
            .map(|word| word.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        [
            "-lc",
            "exec bash -c 'exec \"$@\"' rbm \"$@\"",
            "rbm",
            "curl",
            "-f",
            "http://a b/",
        ],
        words(&unit, &["curl", "-f", "http://a b/"])[..]
    );
    // With a script to source, and a fish outside: the same words inside, in
    // the line, each between single quotes.
    unit.shell = Path::new("/usr/bin/fish").into();
    unit.source_scripts = vec![Path::new("/opt/ros j$zzy/setup.fish").into()];
    assert_eq!(
        [
            "-lc",
            "source '/opt/ros j$zzy/setup.fish' && exec bash -c 'exec \"$@\"' rbm 'curl' '-f' 'http://a b/'",
        ],
        words(&unit, &["curl", "-f", "http://a b/"])[..]
    );
    assert_eq!(
        [
            "-lc",
            "source '/opt/ros j$zzy/setup.fish' && exec bash -c 'exec \"$@\"' rbm 'it\\'s' 'a\\\\b' ''",
        ],
        words(&unit, &["it's", "a\\b", ""])[..]
    );
}

#[test]
fn a_ros_check_lists_what_ros_has_through_the_shell_of_the_service() {
    // The stand-in lists the nodes, and says of the rest that there is no
    // daemon.
    let listing = "#!/bin/sh\ncase \"$1 $2\" in\n  'node list') printf '/driver_node\\n/other\\n' ;;\n  *) echo 'no daemon' >&2; exit 1 ;;\nesac\n";
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let service = Service::new(
        "healthcheck.test = [\"ROS2-NODE\", \"/driver_node\"]\n",
        true,
        3600,
    );
    service.program("ros2", listing);
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    assert_eq!(State::Healthy, verdict.state, "{:?}", verdict.said());

    let service = Service::new(
        "healthcheck.test = [\"ROS2-SERVICE\", \"/reset\"]\n",
        true,
        3600,
    );
    service.program("ros2", listing);
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    assert_eq!(
        Some("the check fails: ros2 service /reset could not be asked: `ros2 service list` exited with status 1".to_string()),
        verdict.said()
    );
}
#[test]
fn a_topic_check_passes_where_a_message_comes() {
    let service = Service::new(
        "healthcheck.test = [\"ROS2-TOPIC\", \"/joint_states\"]\n",
        true,
        3600,
    );
    service.program(
        "ros2",
        "#!/bin/sh\ncase \"$1 $2 $3\" in\n  'topic echo -n1') printf 'header:\\n  seq: 1\\n' ;;\n  *) echo 'no daemon' >&2; exit 1 ;;\nesac\n",
    );
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    assert_eq!(State::Healthy, verdict.state, "{:?}", verdict.said());

    // Where nothing comes before the timeout, the run is cut.
    service.program(
        "ros2",
        "#!/bin/sh\ncase \"$1 $2 $3\" in\n  'topic echo -n1') sleep 9 ;;\nesac\n",
    );
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    assert_eq!(
        Some("the check fails: ros2 topic /joint_states published nothing in 1s".to_string()),
        verdict.said()
    );

    // Where ROS says no.
    service.program("ros2", "#!/bin/sh\necho 'no daemon' >&2; exit 1\n");
    let verdict = service.look(&manager, TempDir::new().unwrap().path());
    assert_eq!(
        Some("the check fails: ros2 topic /joint_states could not be asked: `ros2 topic echo -n1 /joint_states` exited with status 1".to_string()),
        verdict.said()
    );
}

#[test]
fn a_check_of_the_first_generation_asks_with_the_tools_of_ros_one() {
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    for (test, program, said) in [
        (
            "\"ROS1-NODE\", \"driver_node\"",
            "rosnode",
            "#!/bin/sh\necho /driver_node\n",
        ),
        (
            "\"ROS1-SERVICE\", \"/reset\"",
            "rosservice",
            "#!/bin/sh\necho /reset\n",
        ),
        (
            "\"ROS1-TOPIC\", \"/joint_states\"",
            "rostopic",
            "#!/bin/sh\necho 'header:\\n  seq: 1\\n'\n",
        ),
    ] {
        let service = Service::new(&format!("healthcheck.test = [{test}]\n"), true, 3600);
        service.program(program, said);
        let verdict = service.look(&manager, TempDir::new().unwrap().path());
        assert_eq!(
            State::Healthy,
            verdict.state,
            "{test}: {:?}",
            verdict.said()
        );
    }
}
#[test]
fn a_check_of_ros_two_asks_ros_two_even_where_the_shell_has_ros_one() {
    let service = Service::new(
        "healthcheck.test = [\"ROS2-TOPIC\", \"/joint_states\"]\n",
        true,
        3600,
    );
    service.program("rostopic", "#!/bin/sh\necho 'header:\\n  seq: 1\\n'\n");
    let cache = TempDir::new().unwrap();
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let verdict = service.look(&manager, cache.path());
    assert_eq!(
        Some("the check fails: ros2 topic /joint_states could not be asked: `ros2` is not on the PATH after the source scripts".to_string()),
        verdict.said()
    );
}
#[test]
fn a_service_whose_run_is_not_due_takes_nothing_from_the_place_of_another() {
    // Two services with checks: the first ran a moment ago and is not due, the
    // second never ran. What the machine gives the second is read for the
    // second, whatever its place among those that run now.
    let open = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = open.local_addr().unwrap().port();
    let root = TempDir::new().unwrap();
    let text = format!(
        "[launchd]\nlog_dir = \"{}/logs\"\n\
         [[services]]\nname = \"first\"\ncommand = \"a\"\nhome = \"{root}\"\n\
         healthcheck.interval = \"10s\"\nhealthcheck.test = [\"PORT\", 1]\n\
         [[services]]\nname = \"second\"\ncommand = \"a\"\nhome = \"{root}\"\n\
         healthcheck.timeout = \"1s\"\nhealthcheck.test = [\"PORT\", {open}]\n",
        root.path().display(),
        root = root.path().display()
    );
    let units = Workspace::parse(root.path(), &root.path().join("rbm.toml"), &text)
        .unwrap()
        .units();
    let state = |id: &str| UnitState {
        id: id.to_string(),
        load_state: "loaded".to_string(),
        active_state: "active".to_string(),
        sub_state: "running".to_string(),
        unit_file_state: "enabled".to_string(),
        description: String::new(),
        restarts: None,
        active_for: Some(3600 * SEC),
        result: None,
        exit: None,
    };
    let states = vec![state("first.service"), state("second.service")];
    // The first ran a moment ago, and passed: it is not due again.
    let cache = TempDir::new().unwrap();
    let mut history = History::default();
    history.from(None, Some(SystemTime::now() - 3600 * SEC));
    history.record(
        &units[0].health.clone().unwrap(),
        SystemTime::now(),
        Some(3600 * SEC),
        &[],
    );
    history.keep(Some(cache.path()), "first.service");
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let units = [&units[0], &units[1]];
    let verdicts = look(&units, &states, &manager, Some(cache.path()));
    assert_eq!(State::Healthy, verdicts["first.service"].state);
    assert_eq!(
        State::Healthy,
        verdicts["second.service"].state,
        "{:?}",
        verdicts["second.service"].said()
    );
}

#[test]
fn a_unit_that_was_not_running_counts_from_its_start_once_it_runs() {
    let health = health("healthcheck.test = [\"PORT\", 8765]\n");
    let mut history = History::default();
    history.from(None, None);
    history.record(&health, t0(), None, &not_running());
    assert_eq!(State::Unhealthy, history.stands(&health));
    assert_eq!(3, history.failures);
    // Started since: what was said of it while it was not running is no count
    // of its check, which has run never.
    assert!(history.from(None, Some(t0() + 60 * SEC)));
    history.record(&health, t0() + 60 * SEC, Some(Duration::ZERO), &failed());
    assert_eq!(
        State::Starting,
        history.stands(&health),
        "a young service whose check failed once"
    );
    assert_eq!(1, history.failures);
}

#[test]
fn a_service_started_after_a_look_found_it_stopped_is_counted_from_that_start() {
    let (shell, _) = shell();
    let manager = Launchd::detached(&shell, false, false, Vec::new());
    let started = |service: &Service| {
        let mut state = service.states[0].clone();
        state.active_state = "active".to_string();
        state.sub_state = "running".to_string();
        state.active_for = Some(Duration::ZERO);
        let units = [&service.unit];
        look(&units, &[state], &manager, None)
            .remove("driver.service")
            .expect("the service has a test")
    };
    // Installed and not started, as `start = "manual"` leaves a service: the
    // look says it is not running, and counts nothing against its check.
    let open = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = open.local_addr().unwrap().port();
    for (port, state) in [
        (open.to_string(), State::Healthy),
        (1.to_string(), State::Starting),
    ] {
        let service = Service::new(
            &format!("healthcheck.test = [\"PORT\", {port}]\n"),
            false,
            0,
        );
        let stopped = service.look(&manager, TempDir::new().unwrap().path());
        assert_eq!(State::Unhealthy, stopped.state);
        assert_eq!(
            Some("checks not run: not running".to_string()),
            stopped.said()
        );
        // Started since: the check runs at once and counts from now.
        let verdict = started(&service);
        assert_eq!(state, verdict.state, "{port}: {:?}", verdict.said());
    }
}
