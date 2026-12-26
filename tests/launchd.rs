//! The commands under launchd, with a stand-in for `launchctl`: a file that
//! names `[launchd]` puts plists and their log files in place, brings the
//! services up and takes them down again, says what became of them, and prunes
//! what no file declares any more. A command that finds its work done says so.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A workspace under launchd, with a service that comes at boot, one that
/// starts only when named and one that is not enabled. Returns its directory,
/// the directories of the plists and of the logs, and the log of what the
/// stand-in for `launchctl` was asked.
fn workspace() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("ws");
    let plists = temp.path().join("plists");
    let logs = temp.path().join("logs");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(
        workspace.join("rbm.toml"),
        format!(
            "[launchd]\nplist_dir = \"{plists}\"\nlog_dir = \"{logs}\"\n\n[[services]]\nname = \"talker\"\ncommand = \"ros2 run demo talker\"\n\n[[services]]\nname = \"listener\"\ncommand = \"ros2 run demo listener\"\nstart = \"manual\"\n\n[[services]]\nname = \"chatter\"\ncommand = \"ros2 run demo chatter\"\nenable = false\n",
            plists = plists.display(),
            logs = logs.display()
        ),
    )
    .unwrap();

    let log = temp.path().join("launchctl.log");
    support::fake_launchctl(temp.path(), &log);
    (temp, workspace, plists, logs, log)
}

/// `rbm` in `directory`, with the stand-in for `launchctl`: the commands that
/// need root then run as whoever runs the test.
fn run(directory: &Path, launchctl: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rbm"))
        .args(arguments)
        .current_dir(directory)
        .env("RBM_LAUNCHCTL", launchctl)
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

/// The plists that are in place, by name.
fn in_place(plists: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(plists)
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

/// What `launchctl` was asked to do, one call per line, without what it was
/// only asked to tell.
fn changes(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|call| !call.starts_with("print"))
        .map(str::to_string)
        .collect()
}

fn clear(log: &Path) {
    std::fs::write(log, "").unwrap();
}

/// The call that bootstraps a service from its plist.
fn bootstrap(plists: &Path, label: &str) -> String {
    format!(
        "bootstrap system {}",
        plists.join(format!("{label}.plist")).display()
    )
}

#[test]
fn install_puts_a_plist_and_a_log_file_in_place_for_each_service() {
    let (temp, workspace, plists, logs, log) = workspace();
    let launchctl = temp.path().join("launchctl");

    // A dry run plans the plists, and writes nothing.
    let planned = run(&workspace, &launchctl, &["install", "--dry-run"]);
    assert!(planned.status.success(), "{}", text_of(&planned));
    assert!(
        stderr(&planned).contains(&format!(
            "Planned write talker.service to {}",
            plists.join("talker.plist").display()
        )),
        "{}",
        text_of(&planned)
    );
    assert!(!plists.exists() && !logs.exists(), "{}", text_of(&planned));
    assert!(changes(&log).is_empty(), "{:?}", changes(&log));

    // Each service has a plist and an empty log file; under launchd a file in
    // place comes at the next boot by itself, so all are kept from it.
    let installed = run(&workspace, &launchctl, &["install"]);
    assert!(installed.status.success(), "{}", text_of(&installed));
    assert_eq!(
        ["chatter.plist", "listener.plist", "talker.plist"],
        in_place(&plists).as_slice()
    );
    let text = stderr(&installed);
    assert!(
        text.contains(&format!(
            "Writing {}",
            plists.join("talker.plist").display()
        )),
        "{text}"
    );
    assert!(
        text.contains("Finished 3 plists in place, none started yet; `rbm apply` starts them"),
        "{text}"
    );
    assert!(
        text.contains("note: kept from the next boot until then: talker.service listener.service chatter.service"),
        "{text}"
    );
    assert_eq!(
        vec![
            "disable system/talker",
            "disable system/listener",
            "disable system/chatter"
        ],
        changes(&log)
    );
    assert_eq!(
        vec!["talker", "listener", "chatter"],
        support::kept_from_boot(temp.path())
    );
    for label in ["talker", "listener", "chatter"] {
        let plist = std::fs::read_to_string(plists.join(format!("{label}.plist"))).unwrap();
        assert!(
            plist.starts_with(&format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>Label</key>\n\t<string>{label}</string>\n"
            )),
            "{plist}"
        );
        assert!(plist.ends_with(" -->\n</dict>\n</plist>\n"), "{plist}");
        assert!(
            plist.contains(&format!(
                "<string>{}</string>",
                logs.join(format!("{label}.log")).display()
            )),
            "{plist}"
        );
        assert!(
            plist.contains("<string>rbm</string>\n\t\t<string>ros2 run demo "),
            "{plist}"
        );
        assert_eq!(
            Some(Vec::new()),
            std::fs::read(logs.join(format!("{label}.log"))).ok()
        );
    }

    // Again: everything is in place, nothing is written, and launchd is not
    // asked for anything.
    clear(&log);
    let again = run(&workspace, &launchctl, &["install"]);
    assert!(again.status.success(), "{}", text_of(&again));
    assert!(
        stderr(&again).contains("Finished 3 plists in place already, none started yet"),
        "{}",
        text_of(&again)
    );
    assert!(
        !text_of(&again).contains("kept from the next boot"),
        "{}",
        text_of(&again)
    );
    assert!(changes(&log).is_empty(), "{:?}", changes(&log));
}

#[test]
fn apply_brings_the_services_up_and_start_stop_and_the_rest_talk_to_launchd() {
    let (temp, workspace, plists, _logs, log) = workspace();
    let launchctl = temp.path().join("launchctl");
    assert!(run(&workspace, &launchctl, &["install"]).status.success());

    // Enabled to be bootstrapped from its plist; what is not enabled is kept
    // from the boot again, and what starts only when named is kept from it.
    clear(&log);
    let applied = run(&workspace, &launchctl, &["apply"]);
    assert!(applied.status.success(), "{}", text_of(&applied));
    assert_eq!(
        vec![
            "disable system/listener",
            "enable system/talker",
            &bootstrap(&plists, "talker"),
            "enable system/chatter",
            &bootstrap(&plists, "chatter"),
            "disable system/chatter"
        ],
        changes(&log)
    );
    let text = stderr(&applied);
    assert!(
        text.contains("Finished 2 started, 1 installed on demand, 0 kept running"),
        "{text}"
    );
    assert!(
        text.contains("note: chatter.service will not start on boot (enable = false)"),
        "{text}"
    );

    // What became of them.
    let status = run(&workspace, &launchctl, &["status"]);
    assert!(status.status.success(), "{}", text_of(&status));
    let text = stdout(&status);
    assert!(text.contains("[ACTIVE]   <talker.service>"), "{text}");
    assert!(text.contains("[ACTIVE]   <chatter.service>"), "{text}");
    assert!(text.contains("[INACTIVE] <listener.service>"), "{text}");
    assert!(
        text.contains("Services: 3, Active: 2, Inactive: 1, Failed: 0"),
        "{text}"
    );
    let json = run(&workspace, &launchctl, &["status", "--json"]);
    let text = stdout(&json);
    assert!(text.contains(r#""unit": "talker.service","#), "{text}");
    assert!(text.contains(r#""unit_file_state": "enabled""#), "{text}");
    assert!(text.contains(r#""unit_file_state": "disabled""#), "{text}");

    // Again: everything `apply` brings up is up.
    clear(&log);
    let again = run(&workspace, &launchctl, &["apply"]);
    assert!(again.status.success(), "{}", text_of(&again));
    assert!(
        stderr(&again).contains(
            "Finished 0 started, 2 running already, 1 installed on demand, 0 kept running"
        ),
        "{}",
        text_of(&again)
    );
    assert!(
        !changes(&log)
            .iter()
            .any(|call| call.starts_with("bootstrap")),
        "{:?}",
        changes(&log)
    );

    // Named, the one on demand is started, though it stays kept from the
    // boot; running already, it is left alone.
    clear(&log);
    let started = run(&workspace, &launchctl, &["start", "listener"]);
    assert!(started.status.success(), "{}", text_of(&started));
    assert!(
        stderr(&started).contains("Starting listener.service"),
        "{}",
        text_of(&started)
    );
    assert_eq!(
        vec![
            "enable system/listener",
            &bootstrap(&plists, "listener"),
            "disable system/listener"
        ],
        changes(&log)
    );
    clear(&log);
    let again = run(&workspace, &launchctl, &["start", "listener"]);
    assert!(
        stderr(&again).contains("note: nothing to start: listener.service is running already"),
        "{}",
        text_of(&again)
    );
    assert!(changes(&log).is_empty(), "{:?}", changes(&log));

    // Stopped, which takes it out of the domain; restarted from its file; and
    // a restart bootstraps a service that is not in the domain all the same.
    clear(&log);
    let stopped = run(&workspace, &launchctl, &["stop", "talker"]);
    assert!(
        stderr(&stopped).contains("Stopping talker.service"),
        "{}",
        text_of(&stopped)
    );
    assert_eq!(vec!["bootout system/talker"], changes(&log));
    clear(&log);
    let again = run(&workspace, &launchctl, &["stop", "talker"]);
    assert!(
        stderr(&again).contains("note: nothing to stop: talker.service is stopped already"),
        "{}",
        text_of(&again)
    );
    assert!(changes(&log).is_empty(), "{:?}", changes(&log));
    clear(&log);
    assert!(
        run(&workspace, &launchctl, &["restart", "talker"])
            .status
            .success()
    );
    assert_eq!(vec![bootstrap(&plists, "talker")], changes(&log));
    clear(&log);
    assert!(
        run(&workspace, &launchctl, &["restart", "chatter"])
            .status
            .success()
    );
    assert_eq!(
        vec!["bootout system/chatter", &bootstrap(&plists, "chatter")],
        changes(&log)
    );

    // Enabled for boot without being started, and disabled, which stops.
    clear(&log);
    let enabled = run(&workspace, &launchctl, &["enable", "listener"]);
    assert!(
        stderr(&enabled).contains("Enabling listener.service"),
        "{}",
        text_of(&enabled)
    );
    assert_eq!(vec!["enable system/listener"], changes(&log));
    assert_eq!(vec!["chatter"], support::kept_from_boot(temp.path()));
    clear(&log);
    let again = run(&workspace, &launchctl, &["enable", "listener"]);
    assert!(
        stderr(&again).contains("note: nothing to enable: listener.service is enabled already"),
        "{}",
        text_of(&again)
    );
    assert!(changes(&log).is_empty(), "{:?}", changes(&log));
    clear(&log);
    let disabled = run(&workspace, &launchctl, &["disable", "talker"]);
    assert!(
        stderr(&disabled).contains("Disabling talker.service"),
        "{}",
        text_of(&disabled)
    );
    assert_eq!(
        vec!["bootout system/talker", "disable system/talker"],
        changes(&log)
    );
}

#[test]
fn the_logs_are_the_files_of_the_services() {
    let (temp, workspace, _plists, logs, log) = workspace();
    let launchctl = temp.path().join("launchctl");
    assert!(run(&workspace, &launchctl, &["install"]).status.success());
    assert!(changes(&log).iter().all(|call| call.starts_with("disable")));

    // Nothing written yet: each file is named, and nothing is under it.
    let empty = run(&workspace, &launchctl, &["logs", "--recent"]);
    assert!(empty.status.success(), "{}", text_of(&empty));
    for label in ["talker", "listener", "chatter"] {
        assert!(
            stdout(&empty).contains(&format!(
                "==> {} <==",
                logs.join(format!("{label}.log")).display()
            )),
            "{}",
            text_of(&empty)
        );
    }
    assert!(!text_of(&empty).contains("first"), "{}", text_of(&empty));

    // The last lines of each log, and of one alone.
    std::fs::write(logs.join("talker.log"), "first\nsecond\nthird\n").unwrap();
    std::fs::write(logs.join("chatter.log"), "chattering\n").unwrap();
    let all = run(&workspace, &launchctl, &["logs", "--recent"]);
    assert!(all.status.success(), "{}", text_of(&all));
    let text = stdout(&all);
    assert!(text.contains("first\nsecond\nthird\n"), "{text}");
    assert!(text.contains("chattering\n"), "{text}");
    clear(&log);
    let one = run(
        &workspace,
        &launchctl,
        &["logs", "talker", "--recent", "--lines", "2"],
    );
    assert!(one.status.success(), "{}", text_of(&one));
    assert_eq!("second\nthird\n", stdout(&one));

    // A log that is not there is said so.
    std::fs::remove_file(logs.join("talker.log")).unwrap();
    let missing = run(&workspace, &launchctl, &["logs", "talker", "--recent"]);
    assert!(missing.status.success(), "{}", text_of(&missing));
    assert!(
        stderr(&missing).contains("note: no log of talker.service yet"),
        "{}",
        text_of(&missing)
    );
}

#[test]
fn uninstall_takes_the_services_out_and_prune_what_no_file_declares() {
    let (temp, workspace, plists, _logs, log) = workspace();
    let launchctl = temp.path().join("launchctl");
    assert!(run(&workspace, &launchctl, &["apply"]).status.success());

    // Out of the domain, with what kept them from the boot cleared, and their
    // plists gone.
    clear(&log);
    let removed = run(&workspace, &launchctl, &["uninstall", "--force", "--all"]);
    assert!(removed.status.success(), "{}", text_of(&removed));
    assert_eq!(
        vec![
            "bootout system/talker",
            "enable system/talker",
            "bootout system/listener",
            "enable system/listener",
            "bootout system/chatter",
            "enable system/chatter"
        ],
        changes(&log)
    );
    assert!(in_place(&plists).is_empty());
    assert!(support::kept_from_boot(temp.path()).is_empty());
    assert!(
        stderr(&removed)
            .contains("Finished uninstalled talker.service listener.service chatter.service"),
        "{}",
        text_of(&removed)
    );

    // Again: nothing is in place.
    let again = run(&workspace, &launchctl, &["uninstall", "--force", "--all"]);
    assert!(
        stderr(&again).contains("note: nothing to uninstall: talker.service listener.service chatter.service are not installed"),
        "{}",
        text_of(&again)
    );

    // The plists of a file that is gone are pruned, once that is confirmed:
    // another file of the machine names their directory.
    assert!(run(&workspace, &launchctl, &["install"]).status.success());
    let other = temp.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(
        other.join("rbm.toml"),
        format!("[launchd]\nplist_dir = \"{}\"\n", plists.display()),
    )
    .unwrap();
    std::fs::remove_file(workspace.join("rbm.toml")).unwrap();
    let listed = run(&other, &launchctl, &["list", "--machine"]);
    assert_eq!(
        "chatter.service\nlistener.service\ntalker.service\n",
        stdout(&listed)
    );

    // Without a terminal the default is taken, which is yes: listed, and taken down.
    clear(&log);
    let pruned = run(&other, &launchctl, &["prune"]);
    assert!(pruned.status.success(), "{}", text_of(&pruned));
    assert!(
        stderr(&pruned).contains("Pruning 3 units whose rbm.toml is gone"),
        "{}",
        text_of(&pruned)
    );
    assert!(
        stdout(&pruned).contains("talker.service    from "),
        "{}",
        text_of(&pruned)
    );
    assert!(in_place(&plists).is_empty(), "{:?}", in_place(&plists));
    assert!(
        stderr(&pruned).contains("Finished pruned chatter.service listener.service talker.service"),
        "{}",
        text_of(&pruned)
    );
    assert_eq!(
        vec![
            "bootout system/chatter",
            "enable system/chatter",
            "bootout system/listener",
            "enable system/listener",
            "bootout system/talker",
            "enable system/talker"
        ],
        changes(&log)
    );
}

#[test]
fn a_file_that_names_no_manager_is_for_the_machine_it_is_on() {
    // On a machine with systemd, `[launchd]` is what chooses launchd; without
    // it the file is for systemd, wherever the plists of another file are.
    let (temp, workspace, plists, _logs, log) = workspace();
    let launchctl = temp.path().join("launchctl");
    std::fs::write(
        workspace.join("rbm.toml"),
        format!(
            "[systemd]\nunit_dir = \"{}\"\n\n[[services]]\nname = \"talker\"\ncommand = \"a\"\n",
            plists.display()
        ),
    )
    .unwrap();

    // No `systemctl` stand-in: as whoever runs the test may not write there,
    // the dry run says what would be written, in the words of systemd.
    let planned = run(&workspace, &launchctl, &["install", "--dry-run"]);
    assert!(planned.status.success(), "{}", text_of(&planned));
    assert!(
        stderr(&planned).contains(&format!(
            "Planned write talker.service to {}",
            plists.join("talker.service").display()
        )),
        "{}",
        text_of(&planned)
    );
    assert!(changes(&log).is_empty(), "{:?}", changes(&log));
}
