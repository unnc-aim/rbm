use std::fs;
use std::os::unix::fs::PermissionsExt;

use tempfile::TempDir;

use super::*;
use crate::cli::ros::config::Workspace;
use crate::cli::shell::{ColorChoice, Shell, ShellOptions, Verbosity};
use crate::cli::test_support::SharedWriter;

/// A workspace with a config, a place for unit files, and a `systemctl`
/// that only writes down what it was asked.
pub(crate) struct Fixture {
    pub root: TempDir,
    pub config_path: PathBuf,
    log: PathBuf,
    pub human: SharedWriter,
    pub shell: Shell,
}

impl Fixture {
    pub(crate) fn new(services: &str) -> Fixture {
        let root = TempDir::new().unwrap();
        let workspace = root.path().join("ws");
        fs::create_dir_all(workspace.join("install")).unwrap();
        fs::write(
            workspace.join("install/setup.bash"),
            "# sourced by the units\n",
        )
        .unwrap();
        let config_path = workspace.join("rbm.toml");
        fs::write(&config_path, config_text(&root, services)).unwrap();

        let log = root.path().join("systemctl.log");
        let script = root.path().join("systemctl");
        fs::write(
            &script,
            format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n", log.display()),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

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

        Fixture {
            root,
            config_path,
            log,
            human,
            shell,
        }
    }

    /// Replace the config file, as editing it would.
    pub(crate) fn rewrite(&self, services: &str) {
        fs::write(&self.config_path, config_text(&self.root, services)).unwrap();
    }

    pub(crate) fn workspace(&self) -> Workspace {
        Workspace::open(&self.config_path).unwrap()
    }

    pub(crate) fn units(&self) -> Vec<Unit> {
        self.workspace().units()
    }

    pub(crate) fn family(&self) -> Family {
        Family::from(self.workspace()).unwrap()
    }

    pub(crate) fn unit_file(&self, unit: &str) -> PathBuf {
        self.root.path().join("units").join(unit)
    }

    /// What `systemctl` was asked to do, one call per line.
    pub(crate) fn calls(&self) -> Vec<String> {
        fs::read_to_string(&self.log)
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    pub(crate) fn session(&self, force: bool, dry_run: bool, include_manual: bool) -> Session<'_> {
        Session {
            shell: &self.shell,
            systemd: Systemd::detached(&self.shell, false, dry_run)
                .systemctl(self.root.path().join("systemctl"))
                .journalctl(PathBuf::from("journalctl")),
            prompts: Prompts::new(&self.shell, force, dry_run),
            include_manual,
            chosen: false,
        }
    }
}

/// The units whose file is named, out of all of them: what a command is
/// given when its services are named.
fn named(units: &[Unit], names: &[&str]) -> Vec<Unit> {
    units
        .iter()
        .filter(|unit| names.contains(&unit.unit.as_str()))
        .cloned()
        .collect()
}

fn config_text(root: &TempDir, services: &str) -> String {
    format!(
        "[systemd]\nunit_dir = \"{}\"\n\n[default]\nuser = \"ros\"\nhome = \"/home/ros\"\nsetup = [\"install/setup.bash\"]\n\n{services}\n",
        root.path().join("units").display(),
    )
}

fn service(name: &str, command: &str, extra: &str) -> String {
    format!("[[service]]\nname = \"{name}\"\ncommand = \"{command}\"\n{extra}\n")
}

const SERVICES: &str = "\
[[service]]
name = \"a\"
command = \"ros2 run demo talker\"

[[service]]
name = \"b\"
command = \"ros2 run demo listener\"
start = \"manual\"

[[service]]
name = \"c\"
command = \"ros2 run demo chatter\"
enable = false

[[service]]
name = \"d\"
command = \"ros2 run demo once\"
stop = \"manual\"
";

#[test]
fn install_writes_every_ready_unit_and_reloads_systemd() {
    let fixture = Fixture::new(&format!(
        "{SERVICES}\n{}",
        service("u", "ros2 run demo late", "setup = [\"missing.bash\"]")
    ));
    let session = fixture.session(true, false, false);
    let units = fixture.units();

    let installed = install(&session, &units).unwrap();

    assert_eq!(
        vec!["a.service", "b.service", "c.service", "d.service"],
        installed.units
    );
    assert_eq!(vec!["a.service", "d.service"], installed.enable_now);
    assert_eq!(vec!["c.service"], installed.start_only);
    assert_eq!(vec!["b.service"], installed.deferred_start);
    assert_eq!(vec!["u.service"], installed.skipped);
    assert!(installed.enable_only.is_empty() && installed.restart.is_empty());

    for unit in ["a.service", "b.service", "c.service", "d.service"] {
        let path = fixture.unit_file(unit);
        assert_eq!(
            0o644,
            fs::metadata(&path).unwrap().permissions().mode() & 0o777
        );
        let on_disk = unit::inspect(&fs::read_to_string(&path).unwrap());
        assert_eq!(Some(fixture.config_path.clone()), on_disk.origin);
        assert!(on_disk.intact);
    }
    assert_eq!(vec!["daemon-reload"], fixture.calls());

    let output = fixture.human.text();
    assert!(output.contains("Writing "), "{output}");
    assert!(
        output.contains("warning: setup script not found: "),
        "{output}"
    );
    assert!(output.contains("skipping u.service"), "{output}");
    assert!(
        output.contains("note: installed but not started (start = \"manual\"): b.service"),
        "{output}"
    );
    assert!(
        output.contains("warning: not installed: u.service"),
        "{output}"
    );
}

#[test]
fn a_service_runs_only_where_its_file_says_there_is_a_directory() {
    let fixture = Fixture::new(&format!(
        "{SERVICES}\n{}",
        service("missing", "ros2 run demo lost", "dir = \"nowhere\"")
    ));
    let session = fixture.session(true, false, false);
    let missing: Unit = fixture
        .units()
        .into_iter()
        .find(|unit| unit.unit == "missing.service")
        .unwrap();

    // A directory that is not there is refused, with where to look.
    let refused = check_directory(&missing).unwrap_err();
    assert!(
        refused.message().contains(&format!(
            "the directory of missing.service is not a directory: {}",
            missing.directory.display()
        )),
        "{}",
        refused.message()
    );
    assert_eq!(
        Some("fix `dir` in the config, or create the directory"),
        refused.help_text()
    );

    // `install` stops on it: nothing is written, and systemd is not asked.
    assert!(install(&session, std::slice::from_ref(&missing)).is_err());
    assert!(!fixture.unit_file("missing.service").exists());
    assert!(fixture.calls().is_empty());

    // One this process may not look into may be root's: taken as one.
    let hidden = fixture.root.path().join("hidden");
    fs::create_dir_all(hidden.join("inside")).unwrap();
    fs::set_permissions(&hidden, fs::Permissions::from_mode(0o000)).unwrap();
    let mut secret = missing;
    secret.directory = hidden.join("inside");
    check_directory(&secret).unwrap();
    fs::set_permissions(&hidden, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn apply_enables_starts_and_leaves_the_ones_on_demand() {
    let fixture = Fixture::new(SERVICES);
    apply(&fixture.session(true, false, false), &fixture.units()).unwrap();

    assert_eq!(
        vec![
            "daemon-reload",
            "enable --now -- a.service d.service",
            "start -- c.service",
        ],
        fixture.calls()
    );
    let output = fixture.human.text();
    assert!(
        output.contains("Finished 3 started, 1 installed on demand, 0 kept running"),
        "{output}"
    );
    assert!(
        output.contains("note: c.service will not start on boot (enable = false)"),
        "{output}"
    );
}

#[test]
fn all_includes_the_services_that_are_kept_out_of_the_group() {
    let fixture = Fixture::new(SERVICES);
    apply(&fixture.session(true, false, true), &fixture.units()).unwrap();

    assert_eq!(
        vec![
            "daemon-reload",
            "enable --now -- a.service b.service d.service",
            "start -- c.service"
        ],
        fixture.calls()
    );
}

#[test]
fn a_kept_service_is_left_alone_until_its_file_changes() {
    let fixture = Fixture::new(SERVICES);
    apply(&fixture.session(true, false, false), &fixture.units()).unwrap();

    // Nothing changed: the unit is enabled for boot and never touched.
    fixture.human.clear();
    apply(&fixture.session(true, false, false), &fixture.units()).unwrap();
    assert!(
        fixture
            .human
            .text()
            .contains("Unchanged d.service (stop = \"manual\"), left running"),
        "{}",
        fixture.human.text()
    );
    assert_eq!(
        vec![
            "daemon-reload",
            "enable --now -- a.service",
            "enable -- d.service",
            "start -- c.service"
        ],
        fixture.calls()[3..]
    );

    // A change in the config is put into effect, which means a restart.
    fixture.rewrite(&SERVICES.replace("ros2 run demo once", "ros2 run demo twice"));
    fixture.human.clear();
    apply(&fixture.session(true, false, false), &fixture.units()).unwrap();
    assert_eq!("restart -- d.service", fixture.calls().last().unwrap());
    assert!(
        !fixture.calls()[8..].contains(&"enable -- d.service".to_string()),
        "{:?}",
        fixture.calls()
    );
    assert!(
        fs::read_to_string(fixture.unit_file("d.service"))
            .unwrap()
            .contains("rbm 'ros2 run demo twice'")
    );
}

#[test]
fn a_unit_edited_by_hand_is_shown_before_it_is_replaced() {
    let fixture = Fixture::new(SERVICES);
    apply(&fixture.session(true, false, false), &fixture.units()).unwrap();

    let path = fixture.unit_file("a.service");
    let edited = fs::read_to_string(&path)
        .unwrap()
        .replace("Restart=on-failure", "Restart=always");
    fs::write(&path, &edited).unwrap();
    fixture.human.clear();
    apply(&fixture.session(true, false, false), &fixture.units()).unwrap();

    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("Restart=always"), "{text}");
    assert!(unit::inspect(&text).intact);
    assert!(
        fixture
            .human
            .text()
            .contains("warning: a.service was edited by hand"),
        "{}",
        fixture.human.text()
    );
}

#[test]
fn a_unit_that_is_not_rbm_s_is_left_to_a_yes() {
    let fixture = Fixture::new(SERVICES);
    std::fs::create_dir_all(fixture.root.path().join("units")).unwrap();
    fs::write(
        fixture.unit_file("a.service"),
        "[Unit]\nDescription=written by hand\n",
    )
    .unwrap();
    // A dry run takes the default, which is no.
    apply(&fixture.session(false, true, false), &fixture.units()).unwrap();
    assert_eq!(
        "[Unit]\nDescription=written by hand\n",
        fs::read_to_string(fixture.unit_file("a.service")).unwrap()
    );
    // --force takes yes.
    apply(&fixture.session(true, false, false), &fixture.units()).unwrap();
    assert!(
        fs::read_to_string(fixture.unit_file("a.service"))
            .unwrap()
            .contains("Managed by rbm from ")
    );
}

#[test]
fn update_stops_replaces_and_removes_what_the_file_no_longer_defines() {
    let fixture = Fixture::new(&format!(
        "{}{}",
        service("a", "ros2 run demo talker", ""),
        service("u", "ros2 run demo gone", "")
    ));
    apply(&fixture.session(true, false, false), &fixture.units()).unwrap();

    // `a` changes, `u` loses its setup script, `c` is new.
    fixture.rewrite(&format!(
        "{}{}{}",
        service("a", "ros2 run demo talker", "description = \"changed\""),
        service("u", "ros2 run demo gone", "setup = [\"gone.bash\"]"),
        service("c", "ros2 run demo chatter", "")
    ));
    update(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
    )
    .unwrap();
    assert_eq!(
        vec![
            "daemon-reload",
            "enable --now -- a.service u.service",
            "stop -- a.service", // u is not ready, so it is left as it is
            "daemon-reload",
            "enable --now -- a.service c.service",
        ],
        fixture.calls()
    );

    // Removing `u` from the file takes its unit away for good.
    fixture.rewrite(&format!(
        "{}{}",
        service("a", "ros2 run demo talker", "description = \"changed\""),
        service("c", "ros2 run demo chatter", "")
    ));
    update(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
    )
    .unwrap();
    assert_eq!(
        vec![
            "stop -- a.service c.service",
            "disable --now -- u.service",
            "daemon-reload",
            "reset-failed",
            "daemon-reload",
            "enable --now -- a.service c.service",
        ],
        fixture.calls()[5..]
    );
    assert!(!fixture.unit_file("u.service").exists());
}

#[test]
fn update_of_the_services_named_leaves_the_rest_as_it_is() {
    let fixture = Fixture::new(&format!(
        "{}{}",
        service("a", "ros2 run demo talker", ""),
        service("u", "ros2 run demo gone", "")
    ));
    apply(&fixture.session(true, false, false), &fixture.units()).unwrap();

    // `a` changes, and `u` is gone from the file.
    fixture.rewrite(&service(
        "a",
        "ros2 run demo talker",
        "description = \"changed\"",
    ));
    let mut session = fixture.session(true, false, false);
    session.chosen = true;
    update(
        &session,
        &fixture.family(),
        &named(&fixture.units(), &["a.service"]),
        false,
    )
    .unwrap();

    // Only `a` is stopped and applied; the unit of `u` stays for an update of
    // the whole workspace, names or not.
    assert_eq!(
        vec![
            "stop -- a.service",
            "daemon-reload",
            "enable --now -- a.service"
        ],
        fixture.calls()[2..]
    );
    assert!(fixture.unit_file("u.service").is_file());

    update(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
    )
    .unwrap();
    assert!(!fixture.unit_file("u.service").exists());
}

#[test]
fn a_named_service_is_started_and_taken_down_whatever_its_settings_say() {
    let fixture = Fixture::new(SERVICES);
    let units = fixture.units();
    let mut session = fixture.session(true, false, false);
    session.chosen = true;

    // `b` starts only on demand, and `d` is kept running: named, both are
    // applied like any service, and without a question.
    apply(&session, &named(&units, &["b.service", "d.service"])).unwrap();
    assert_eq!(
        vec!["daemon-reload", "enable --now -- b.service d.service"],
        fixture.calls()
    );

    uninstall(&session, &named(&units, &["d.service"])).unwrap();
    assert_eq!("disable --now -- d.service", fixture.calls()[2]);
    assert!(!fixture.unit_file("d.service").exists());
    assert!(fixture.unit_file("b.service").is_file());
}

#[test]
fn uninstall_keeps_a_kept_service_unless_all_is_given() {
    let fixture = Fixture::new(SERVICES);
    apply(&fixture.session(true, false, false), &fixture.units()).unwrap();

    uninstall(&fixture.session(true, false, false), &fixture.units()).unwrap();
    assert_eq!(
        Some("disable --now -- a.service b.service c.service".to_string()),
        fixture.calls().get(3).cloned()
    );
    for unit in ["a.service", "b.service", "c.service"] {
        assert!(!fixture.unit_file(unit).exists());
    }
    assert!(fixture.unit_file("d.service").exists());

    uninstall(&fixture.session(true, false, true), &fixture.units()).unwrap();
    assert!(!fixture.unit_file("d.service").exists());
}

#[test]
fn prune_takes_down_what_no_file_declares_any_more() {
    let fixture = Fixture::new(SERVICES);
    apply(&fixture.session(true, false, false), &fixture.units()).unwrap();
    let directories = vec![fixture.root.path().join("units")];

    // Nothing is orphaned while the file is there.
    prune(&fixture.session(true, false, false), &directories, &[]).unwrap();
    assert!(
        fixture.human.text().contains("note: nothing to prune"),
        "{}",
        fixture.human.text()
    );
    assert!(Registry::read(&directories).orphaned().is_empty());

    std::fs::remove_file(&fixture.config_path).unwrap();
    let orphaned: Vec<(String, PathBuf)> = Registry::read(&directories)
        .orphaned()
        .into_iter()
        .map(|managed| (managed.unit.clone(), managed.origin.clone()))
        .collect();
    assert_eq!(4, orphaned.len());
    prune(
        &fixture.session(true, false, false),
        &directories,
        &orphaned,
    )
    .unwrap();
    assert!(!fixture.unit_file("a.service").exists());
    assert_eq!(
        Some("reset-failed".to_string()),
        fixture.calls().last().cloned()
    );
}

#[test]
fn a_dry_run_changes_nothing_and_says_what_would_happen() {
    let fixture = Fixture::new(SERVICES);
    apply(&fixture.session(false, true, false), &fixture.units()).unwrap();
    assert!(!fixture.unit_file("a.service").exists());
    assert!(fixture.calls().is_empty());
    let output = fixture.human.text();
    assert!(output.contains("Planned"), "{output}");
    assert!(output.contains("dry run: nothing was changed"), "{output}");
}
