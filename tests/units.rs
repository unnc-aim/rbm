//! `install`, `apply` and `uninstall` with the services named: one service
//! put in place, brought up, brought up to date or taken down on its own,
//! and the rest of the workspace left as it is. A command that finds its work
//! done says so: an `install` whose unit files are in place already, an
//! `uninstall` with none in place, and `start` and its kind when every
//! service is as asked already.

mod support;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

/// The call by which rbm asks what systemd knows of `units` before it acts
/// on them.
fn asked(units: &[&str]) -> String {
    format!(
        "show --no-pager --property=Id,LoadState,ActiveState,SubState,UnitFileState,Description,NRestarts,ActiveEnterTimestampMonotonic,Result,ExecMainCode,ExecMainStatus -- {}",
        units.join(" ")
    )
}

/// A workspace that registers one below it, with a service that is kept
/// running and one that starts only on demand. Returns its directory, the
/// directory of the unit files, and the log of what a stand-in for `systemctl`
/// was asked.
fn workspace() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("ws");
    let units = temp.path().join("units");
    std::fs::create_dir_all(workspace.join("src/driver_ws")).unwrap();
    std::fs::write(
        workspace.join("rbm.toml"),
        format!(
            "submodules = [\"src/driver_ws\"]\n\n[systemd]\nunit_dir = \"{}\"\n\n[[services]]\nname = \"base\"\ncommand = \"a\"\n\n[[services]]\nname = \"bridge\"\ncommand = \"b\"\nstop = \"manual\"\n",
            units.display()
        ),
    )
    .unwrap();
    std::fs::write(
        workspace.join("src/driver_ws/rbm.toml"),
        format!(
            "[systemd]\nunit_dir = \"{}\"\n\n[[services]]\nname = \"driver\"\ncommand = \"c\"\nstart = \"manual\"\n",
            units.display()
        ),
    )
    .unwrap();

    let log = temp.path().join("systemctl.log");
    support::fake_systemctl(temp.path(), &log);
    (temp, workspace, units, log)
}

/// `rbm` in `directory`, with the stand-in for `systemctl`: the commands that
/// need root then run as whoever runs the test.
fn run(directory: &Path, systemctl: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rbm"))
        .args(arguments)
        .current_dir(directory)
        .env("RBM_SYSTEMCTL", systemctl)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn text_of(output: &Output) -> String {
    format!("{}{}", stdout(output), stderr(output))
}

/// The unit files that are in place, by name.
fn in_place(units: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(units)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// What `systemctl` was asked, one call per line, since the log was cleared.
fn calls(log: &Path) -> String {
    std::fs::read_to_string(log).unwrap_or_default()
}

fn clear(log: &Path) {
    std::fs::write(log, "").unwrap();
}

#[test]
fn a_service_named_is_put_in_place_brought_up_and_taken_down_on_its_own() {
    let (temp, workspace, units, log) = workspace();
    let systemctl = temp.path().join("systemctl");

    // A dry run plans that one unit file, and writes nothing.
    let planned = run(&workspace, &systemctl, &["install", "driver", "--dry-run"]);
    assert!(planned.status.success(), "{}", text_of(&planned));
    assert!(
        stderr(&planned).contains("Planned write driver.service to "),
        "{}",
        text_of(&planned)
    );
    assert!(!units.exists(), "{}", text_of(&planned));

    // Only its unit file is written, and nothing is started: the rest of the
    // workspace is left out.
    let installed = run(&workspace, &systemctl, &["install", "driver"]);
    assert!(installed.status.success(), "{}", text_of(&installed));
    assert_eq!(["driver.service"], in_place(&units).as_slice());
    assert!(
        stderr(&installed).contains("`rbm apply driver` starts it"),
        "{}",
        text_of(&installed)
    );
    assert_eq!("daemon-reload\n", calls(&log));

    // Applied by name, it is started, though it starts only on demand: naming
    // it is asking for it. Its unit file is in place from the install: none
    // is written, and systemd is not reloaded. What systemd knows is asked
    // twice: before the password, to see whether root is needed at all, and
    // again once it has been asked for; and once more after the wait, to see
    // whether it stayed up.
    clear(&log);
    let applied = run(&workspace, &systemctl, &["apply", "driver.service"]);
    assert!(applied.status.success(), "{}", text_of(&applied));
    assert_eq!(
        format!(
            "{0}\n{0}\nenable --now -- driver.service\n{0}\n",
            asked(&["driver.service"])
        ),
        calls(&log)
    );

    // Applied again by name: its file is unchanged and it runs, so it is
    // left as it is. What systemd knows is asked as above.
    systemd_says(&log, &[("driver.service", "active", "enabled")]);
    clear(&log);
    let again = run(&workspace, &systemctl, &["apply", "driver"]);
    assert!(again.status.success(), "{}", text_of(&again));
    let shown = asked(&["driver.service"]);
    let twice = format!("{shown}\n{shown}\n");
    assert_eq!(twice, calls(&log));
    assert!(
        stderr(&again).contains(
            "Finished 0 started, 1 running already, 0 installed on demand, 0 kept running"
        ),
        "{}",
        text_of(&again)
    );

    // Its file changed, and applied by name: it runs what the file says
    // before, so it is written again and restarted, and asked about after
    // the wait as what was started is.
    let file = workspace.join("src/driver_ws/rbm.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("command = \"c\"", "command = \"d\"")).unwrap();
    clear(&log);
    let changed = run(&workspace, &systemctl, &["apply", "driver"]);
    assert!(changed.status.success(), "{}", text_of(&changed));
    assert_eq!(
        format!(
            "daemon-reload\n{0}\nrestart -- driver.service\n{0}\n",
            asked(&["driver.service"])
        ),
        calls(&log)
    );
    assert!(
        stderr(&changed)
            .contains("Finished 0 started, 1 restarted, 0 installed on demand, 0 kept running"),
        "{}",
        text_of(&changed)
    );
    assert_eq!(["driver.service"], in_place(&units).as_slice());

    // Taken down by name, without a question about the submodule.
    clear(&log);
    let removed = run(&workspace, &systemctl, &["uninstall", "driver"]);
    assert!(removed.status.success(), "{}", text_of(&removed));
    assert!(in_place(&units).is_empty(), "{}", text_of(&removed));
    assert_eq!(
        "disable --now -- driver.service\ndaemon-reload\nreset-failed\n",
        calls(&log)
    );
    assert!(
        !text_of(&removed).contains("Uninstall their services as well?"),
        "{}",
        text_of(&removed)
    );
}

#[test]
fn a_kept_service_is_taken_down_when_it_is_named() {
    let (temp, workspace, units, log) = workspace();
    let systemctl = temp.path().join("systemctl");
    assert!(
        run(&workspace, &systemctl, &["install", "bridge"])
            .status
            .success()
    );

    // Without a name it is kept, as the file asks. The other two were never
    // installed: said, and nothing is taken down.
    let kept = run(&workspace, &systemctl, &["uninstall", "--force"]);
    assert!(kept.status.success(), "{}", text_of(&kept));
    assert!(units.join("bridge.service").is_file(), "{}", text_of(&kept));
    assert!(
        stderr(&kept).contains("keeping bridge.service (stop = \"manual\")"),
        "{}",
        text_of(&kept)
    );
    assert!(
        stderr(&kept)
            .contains("note: nothing to uninstall: base.service driver.service are not installed"),
        "{}",
        text_of(&kept)
    );
    assert!(
        !calls(&log).lines().any(|line| line.starts_with("disable")),
        "{}",
        calls(&log)
    );

    // Named, it goes.
    clear(&log);
    let removed = run(&workspace, &systemctl, &["uninstall", "bridge"]);
    assert!(removed.status.success(), "{}", text_of(&removed));
    assert!(
        !units.join("bridge.service").exists(),
        "{}",
        text_of(&removed)
    );
    assert_eq!(
        "disable --now -- bridge.service",
        calls(&log)
            .lines()
            .find(|line| line.starts_with("disable"))
            .unwrap_or_default()
    );
}

#[test]
fn a_name_that_is_nobody_s_is_refused_before_anything_is_written() {
    let (temp, workspace, units, log) = workspace();
    let systemctl = temp.path().join("systemctl");

    let refused = run(&workspace, &systemctl, &["install", "brdge"]);
    assert_eq!(Some(101), refused.status.code());
    assert!(
        stderr(&refused).contains("did you mean `bridge`?"),
        "{}",
        text_of(&refused)
    );
    assert!(!units.exists());
    assert_eq!("", calls(&log));
}

#[test]
fn a_service_of_the_file_above_is_installed_from_inside_a_submodule() {
    let (temp, workspace, units, log) = workspace();
    let systemctl = temp.path().join("systemctl");
    let inside = workspace.join("src/driver_ws/src");
    std::fs::create_dir_all(&inside).unwrap();

    // As `rbm start` finds it there, wherever it is declared.
    let installed = run(&inside, &systemctl, &["install", "base"]);
    assert!(installed.status.success(), "{}", text_of(&installed));
    assert_eq!(["base.service"], in_place(&units).as_slice());
    assert_eq!("daemon-reload\n", calls(&log));
}

#[test]
fn an_install_again_finds_the_unit_files_in_place_already() {
    let (temp, workspace, units, log) = workspace();
    let systemctl = temp.path().join("systemctl");

    let first = run(&workspace, &systemctl, &["install"]);
    assert!(first.status.success(), "{}", text_of(&first));
    assert!(text_of(&first).contains("Writing "), "{}", text_of(&first));
    assert!(
        text_of(&first).contains("3 unit files in place, none started yet"),
        "{}",
        text_of(&first)
    );

    // Again: every file is as the file describes it. Nothing is written or
    // reloaded, each is said to be unchanged, and the count says so.
    clear(&log);
    let again = run(&workspace, &systemctl, &["install"]);
    assert!(again.status.success(), "{}", text_of(&again));
    assert_eq!("", calls(&log), "{}", text_of(&again));
    assert!(!text_of(&again).contains("Writing "), "{}", text_of(&again));
    for unit in ["base.service", "bridge.service", "driver.service"] {
        assert!(
            stderr(&again).contains(&format!("Unchanged {unit}")),
            "{}",
            text_of(&again)
        );
    }
    assert!(
        stderr(&again).contains("3 unit files in place already, none started yet"),
        "{}",
        text_of(&again)
    );

    // One taken away by hand: that one is written, and only that one.
    std::fs::remove_file(units.join("driver.service")).unwrap();
    let mixed = run(&workspace, &systemctl, &["install"]);
    assert!(mixed.status.success(), "{}", text_of(&mixed));
    assert_eq!("daemon-reload\n", calls(&log));
    assert!(
        stderr(&mixed).contains("3 unit files in place, 2 unchanged, none started yet"),
        "{}",
        text_of(&mixed)
    );
    assert_eq!(3, in_place(&units).len());
}

#[test]
fn an_uninstall_with_nothing_in_place_says_so_and_runs_nothing() {
    let (temp, workspace, units, log) = workspace();
    let systemctl = temp.path().join("systemctl");
    let every = ["uninstall", "--force", "--all"];
    let never =
        "note: nothing to uninstall: base.service bridge.service driver.service are not installed";
    // Asked of systemd twice: before the password, to see whether root is
    // needed at all, and again by the uninstall.
    let shown = {
        let asked = asked(&["base.service", "bridge.service", "driver.service"]);
        format!("{asked}\n{asked}\n")
    };

    // Nothing was ever installed.
    let none = run(&workspace, &systemctl, &every);
    assert!(none.status.success(), "{}", text_of(&none));
    assert!(stderr(&none).contains(never), "{}", text_of(&none));
    assert_eq!(shown, calls(&log));

    // Installed and taken down, the kept-running one too: from then on the
    // same is said.
    assert!(run(&workspace, &systemctl, &["install"]).status.success());
    let removed = run(&workspace, &systemctl, &every);
    assert!(removed.status.success(), "{}", text_of(&removed));
    assert!(in_place(&units).is_empty(), "{}", text_of(&removed));
    assert!(
        stderr(&removed)
            .contains("Finished uninstalled base.service bridge.service driver.service"),
        "{}",
        text_of(&removed)
    );
    clear(&log);
    let again = run(&workspace, &systemctl, &every);
    assert!(again.status.success(), "{}", text_of(&again));
    assert!(stderr(&again).contains(never), "{}", text_of(&again));
    assert_eq!(shown, calls(&log));
}

#[test]
fn the_keys_a_service_gives_the_unit_section_land_in_its_unit_file() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("ws");
    let units = temp.path().join("units");
    std::fs::create_dir_all(&workspace).unwrap();
    let config = workspace.join("rbm.toml");
    std::fs::write(
        &config,
        format!(
            "[systemd]\nunit_dir = \"{}\"\n\n\
             [[services]]\nname = \"bridge\"\ncommand = \"b\"\nrequires = [\"docker\"]\n\
             unit.After = [\"docker.socket\", \"docker.service\"]\n\
             unit.BindsTo = \"docker.service\"\nunit.PartOf = \"docker.service\"\n\n\
             [[services]]\nname = \"docker\"\ncommand = \"d\"\n",
            units.display()
        ),
    )
    .unwrap();
    let log = temp.path().join("systemctl.log");
    support::fake_systemctl(temp.path(), &log);
    let systemctl = temp.path().join("systemctl");

    // The lines of rbm, then the keys of the service in the order of the
    // file: a key once, so `After` carries the names of rbm first and
    // `docker.service` once.
    let applied = run(&workspace, &systemctl, &["apply"]);
    assert!(applied.status.success(), "{}", text_of(&applied));
    let unit = std::fs::read_to_string(units.join("bridge.service")).unwrap();
    assert!(
        unit.starts_with(concat!(
            "[Unit]\n",
            "Description=bridge.service\n",
            "Requires=docker.service\n",
            "After=network-online.target docker.service docker.socket\n",
            "Wants=network-online.target\n",
            "BindsTo=docker.service\n",
            "PartOf=docker.service\n",
            "\n[Service]\n",
        )),
        "{unit}"
    );

    // A key changed: a dry run plans the file and writes nothing; applied,
    // the file says the new line, and the service is restarted as it runs.
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replace(
            "unit.BindsTo = \"docker.service\"",
            "unit.BindsTo = \"docker.socket\"",
        ),
    )
    .unwrap();
    systemd_says(&log, &[("bridge.service", "active", "enabled")]);
    clear(&log);
    let planned = run(&workspace, &systemctl, &["apply", "--dry-run"]);
    assert!(planned.status.success(), "{}", text_of(&planned));
    assert_eq!(
        unit,
        std::fs::read_to_string(units.join("bridge.service")).unwrap()
    );
    let written = run(&workspace, &systemctl, &["apply"]);
    assert!(written.status.success(), "{}", text_of(&written));
    assert!(
        std::fs::read_to_string(units.join("bridge.service"))
            .unwrap()
            .contains("\nBindsTo=docker.socket\n"),
        "{}",
        text_of(&written)
    );
    assert!(
        calls(&log).contains("restart -- bridge.service"),
        "{}",
        calls(&log)
    );
}

/// What systemd says of `units` from now on, each as `(unit, active,
/// enabled)`.
fn systemd_says(log: &Path, units: &[(&str, &str, &str)]) {
    std::fs::write(support::states_file(log), support::states_of(units)).unwrap();
}

#[test]
fn start_and_its_kind_say_which_services_are_as_asked_already() {
    let (temp, workspace, _units, log) = workspace();
    let systemctl = temp.path().join("systemctl");

    // `start` takes `base` and the kept-running `bridge`, as `driver` starts
    // only on demand. With both running, nothing runs.
    systemd_says(
        &log,
        &[
            ("base.service", "active", "enabled"),
            ("bridge.service", "active", "enabled"),
        ],
    );
    let started = run(&workspace, &systemctl, &["start"]);
    assert!(started.status.success(), "{}", text_of(&started));
    assert!(
        stderr(&started)
            .contains("note: nothing to start: base.service bridge.service are running already"),
        "{}",
        text_of(&started)
    );
    assert_eq!(
        format!("{}\n", asked(&["base.service", "bridge.service"])),
        calls(&log)
    );

    // Named, the on-demand one is started, and the other is left alone.
    clear(&log);
    systemd_says(&log, &[("base.service", "active", "enabled")]);
    let named = run(&workspace, &systemctl, &["start", "driver", "base"]);
    assert!(named.status.success(), "{}", text_of(&named));
    assert!(
        stderr(&named).contains("Starting driver.service"),
        "{}",
        text_of(&named)
    );
    assert!(
        stderr(&named).contains("note: base.service is running already"),
        "{}",
        text_of(&named)
    );
    assert_eq!(
        format!(
            "{}\nstart -- driver.service\n",
            asked(&["driver.service", "base.service"])
        ),
        calls(&log)
    );

    // `stop` takes `base` and `driver`: with both down, nothing runs.
    systemd_says(
        &log,
        &[
            ("base.service", "inactive", "enabled"),
            ("driver.service", "inactive", "enabled"),
        ],
    );
    clear(&log);
    let stopped = run(&workspace, &systemctl, &["stop"]);
    assert!(stopped.status.success(), "{}", text_of(&stopped));
    assert!(
        stderr(&stopped)
            .contains("note: nothing to stop: base.service driver.service are stopped already"),
        "{}",
        text_of(&stopped)
    );
    assert_eq!(
        format!("{}\n", asked(&["base.service", "driver.service"])),
        calls(&log)
    );

    // `disable` stops a service too: one that still runs is not as asked.
    systemd_says(&log, &[("base.service", "active", "disabled")]);
    clear(&log);
    let disabled = run(&workspace, &systemctl, &["disable", "base"]);
    assert!(disabled.status.success(), "{}", text_of(&disabled));
    assert!(
        stderr(&disabled).contains("Disabling base.service"),
        "{}",
        text_of(&disabled)
    );
    assert_eq!(
        format!(
            "{}\ndisable --now -- base.service\n",
            asked(&["base.service"])
        ),
        calls(&log)
    );

    // One that is down and disabled is.
    systemd_says(&log, &[("base.service", "inactive", "disabled")]);
    clear(&log);
    let done = run(&workspace, &systemctl, &["disable", "base"]);
    assert!(done.status.success(), "{}", text_of(&done));
    assert!(
        stderr(&done).contains("note: nothing to disable: base.service is disabled already"),
        "{}",
        text_of(&done)
    );
    assert_eq!(format!("{}\n", asked(&["base.service"])), calls(&log));
}

/// A watch piped to a tool: drawn again every second, and Ctrl+C ends it well.
#[test]
fn a_watch_is_drawn_again_until_ctrl_c_ends_it_well() {
    let (temp, workspace, _units, log) = workspace();
    let systemctl = temp.path().join("systemctl");
    systemd_says(
        &log,
        &[
            ("base.service", "active", "enabled"),
            ("bridge.service", "active", "enabled"),
        ],
    );

    let mut child = Command::new(env!("CARGO_BIN_EXE_rbm"))
        .args(["status", "--watch", "--json"])
        .current_dir(&workspace)
        .env("RBM_SYSTEMCTL", &systemctl)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        out.read_to_string(&mut text).unwrap();
        text
    });

    // The second drawing under way, Ctrl+C: the signal goes to rbm alone.
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while calls(&log).matches("show").count() < 2 {
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            panic!("one drawing only: {}", calls(&log));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(0, unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGINT)
    });

    // It ends by itself, and well: no clear code reaches the pipe.
    let status = loop {
        match child.try_wait().unwrap() {
            Some(status) => break status,
            None if std::time::Instant::now() > deadline => {
                let _ = child.kill();
                panic!("the watch went on after Ctrl+C");
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    let drawn = reader.join().unwrap();
    assert!(status.success(), "{status}: {err}");
    assert_eq!("", err);
    assert!(drawn.matches("\"summary\"").count() >= 2, "{drawn}");
    assert!(!drawn.contains('\x1b'), "{drawn:?}");
}

/// `status --check`: the table as always, and the exit code says whether
/// `apply` would change something.
#[test]
fn status_check_exits_with_1_where_apply_would_change_something() {
    let (temp, workspace, _units, log) = workspace();
    let systemctl = temp.path().join("systemctl");
    let said = |bridge: &str| {
        systemd_says(
            &log,
            &[
                ("base.service", "active", "enabled"),
                ("bridge.service", bridge, "enabled"),
            ],
        )
    };
    let refused = |output: &Output| {
        assert_eq!(Some(1), output.status.code(), "{}", text_of(output));
        assert!(stdout(output).contains("Services: 3"), "{}", stdout(output));
        assert!(
            stderr(output).contains(
                "error: not every service is as its file wants\n\nhelp: run `rbm apply`\n"
            ),
            "{}",
            stderr(output)
        );
    };

    // Nothing in place yet: `apply` would have all of it to do.
    refused(&run(&workspace, &systemctl, &["status", "--check"]));

    // In place and up as the files want: nothing to do.
    let installed = run(&workspace, &systemctl, &["install"]);
    assert!(installed.status.success(), "{}", text_of(&installed));
    said("active");
    let fine = run(&workspace, &systemctl, &["status", "--check"]);
    assert!(fine.status.success(), "{}", text_of(&fine));
    assert!(stdout(&fine).contains("Services: 3"), "{}", stdout(&fine));
    assert_eq!("", stderr(&fine));

    // One down, as after `rbm stop`: the code a script looks for.
    said("inactive");
    refused(&run(&workspace, &systemctl, &["status", "--check"]));

    // With a name, only that service counts.
    let fine = run(&workspace, &systemctl, &["status", "--check", "base"]);
    assert!(fine.status.success(), "{}", text_of(&fine));
    let down = run(&workspace, &systemctl, &["status", "--check", "bridge"]);
    assert_eq!(Some(1), down.status.code(), "{}", text_of(&down));

    // With `--json` the document comes first, and the code after.
    let document = run(&workspace, &systemctl, &["status", "--check", "--json"]);
    assert_eq!(Some(1), document.status.code(), "{}", text_of(&document));
    assert!(
        stdout(&document).contains("\"summary\""),
        "{}",
        stdout(&document)
    );
}

#[test]
fn apply_waits_for_a_started_service_and_fails_where_it_did_not_stay_up() {
    let (temp, workspace, _units, log) = workspace();
    let systemctl = temp.path().join("systemctl");
    // The wait of the file: a short one, as the test is not about time.
    let file = workspace.join("rbm.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replacen(
            "[[services]]",
            "[apply]\nconfirm_sec = 1\n\n[[services]]",
            1,
        ),
    )
    .unwrap();
    // What systemd says of `base` from then on: it exits at once, and is on
    // its way up again.
    std::fs::write(
        support::states_file(&log),
        "Result=exit-code\nNRestarts=15\nExecMainCode=1\nExecMainStatus=3\nId=base.service\nDescription=base.service\nLoadState=loaded\nActiveState=activating\nSubState=auto-restart\nUnitFileState=enabled\n\n",
    )
    .unwrap();

    // Both are brought up; after the wait both are asked about once, and
    // `base` did not stay up.
    let applied = run(&workspace, &systemctl, &["apply", "--force"]);
    assert_eq!(
        Some(101),
        applied.status.code(),
        "{:?} {}",
        applied.status,
        text_of(&applied)
    );
    assert!(
        calls(&log).ends_with(&format!("{}\n", asked(&["base.service", "bridge.service"]))),
        "{}",
        calls(&log)
    );
    let said = stderr(&applied);
    for line in [
        "Confirming 2 services stay up (1s)",
        "warning: base.service did not stay up: exited with status 3, restarting",
        "Finished 1 started, 1 did not stay up",
        "error: 1 service did not stay up\n\nhelp: see what it wrote with `rbm logs base`\n",
    ] {
        assert!(said.contains(line), "{said}");
    }

    // `--wait 0` in place of the file: nothing is waited for, so nothing is
    // asked after the start.
    clear(&log);
    std::fs::write(support::states_file(&log), "").unwrap();
    let none = run(&workspace, &systemctl, &["apply", "--force", "--wait", "0"]);
    assert!(none.status.success(), "{}", text_of(&none));
    assert!(
        calls(&log).ends_with("enable --now -- base.service\nenable -- bridge.service\n"),
        "{}",
        calls(&log)
    );
    assert!(!stderr(&none).contains("Confirming"), "{}", stderr(&none));
}

/// [`run`], with what rbm counts of health checks kept under `cache`, as the
/// one under the home of whoever runs the test is not theirs to write.
fn run_keeping(directory: &Path, systemctl: &Path, cache: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rbm"))
        .args(arguments)
        .current_dir(directory)
        .env("RBM_SYSTEMCTL", systemctl)
        .env("XDG_CACHE_HOME", cache)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn apply_waits_for_a_service_with_health_checks_and_fails_where_it_is_not_healthy() {
    let (temp, workspace, _units, log) = workspace();
    let systemctl = temp.path().join("systemctl");
    let file = workspace.join("rbm.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replacen(
            "[[services]]\nname = \"base\"\ncommand = \"a\"\n",
            "[[services]]\nname = \"base\"\ncommand = \"a\"\nhealthcheck.interval = \"1s\"\nhealthcheck.retries = 1\nhealthcheck.test = [\"CMD-SHELL\", \"exit 3\"]\n",
            1,
        ),
    )
    .unwrap();
    // What systemd says of `base` from then on: up.
    std::fs::write(
        support::states_file(&log),
        "Id=base.service\nDescription=base.service\nLoadState=loaded\nActiveState=active\nSubState=running\nUnitFileState=enabled\nActiveEnterTimestampMonotonic=0\n\n",
    )
    .unwrap();
    let cache = temp.path().join("cache");

    let applied = run_keeping(&workspace, &systemctl, &cache, &["apply", "--force"]);
    assert_eq!(
        Some(101),
        applied.status.code(),
        "{:?} {}",
        applied.status,
        text_of(&applied)
    );
    let said = stderr(&applied);
    for line in [
        "warning: base.service did not become healthy: the check fails: command `exit 3` exited with status 3",
        "error: 1 service did not become healthy\n\nhelp: see what it wrote with `rbm logs base`\n",
    ] {
        assert!(said.contains(line), "{said}");
    }
    // Its budget of a second was spent by the confirm wait of two before it:
    // looked at once, and not waited for.
    assert!(!said.contains("Waiting"), "{said}");
    assert!(
        cache.join("rbm/health/base.service.json").is_file(),
        "what was counted is kept under the cache"
    );

    // `--wait 0`: nothing is waited for, and nothing is said of the checks.
    clear(&log);
    let none = run_keeping(
        &workspace,
        &systemctl,
        &cache,
        &["apply", "--force", "--wait", "0"],
    );
    assert!(none.status.success(), "{}", text_of(&none));
    assert!(!stderr(&none).contains("Waiting"), "{}", stderr(&none));
    assert!(!stderr(&none).contains("healthy"), "{}", stderr(&none));
}
