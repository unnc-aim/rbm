use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use tempfile::TempDir;

use super::*;
use crate::cli::ros::config::{Flavour, Workspace};
use crate::cli::shell::{ColorChoice, Shell, ShellOptions, Verbosity};
use crate::cli::test_support::SharedWriter;
use launchd::Launchd;
use systemd::Systemd;

/// A workspace with a config, a place for the files of its services, and a
/// stand-in for its manager that only writes down what it was asked. The
/// `systemctl` of one under systemd, asked what it knows of units, answers
/// what `systemctl.says` in the same directory says, and nothing without one:
/// no unit is known then. The `launchctl` of one under launchd keeps in
/// `launchd/` what it was asked: a file per service of the domain, with how
/// it is, and `.disabled` with those kept from the boot.
pub(crate) struct Fixture {
    pub root: TempDir,
    pub config_path: PathBuf,
    flavour: Flavour,
    log: PathBuf,
    pub human: SharedWriter,
    pub shell: Shell,
}

impl Fixture {
    /// A workspace under systemd.
    pub(crate) fn new(services: &str) -> Fixture {
        Self::under(Flavour::Systemd, services)
    }

    /// A workspace for the manager its file names.
    pub(crate) fn under(flavour: Flavour, services: &str) -> Fixture {
        let root = TempDir::new().unwrap();
        let workspace = root.path().join("ws");
        fs::create_dir_all(workspace.join("install")).unwrap();
        fs::write(
            workspace.join("install/setup.bash"),
            "# sourced by the units\n",
        )
        .unwrap();
        let config_path = workspace.join("rbm.toml");
        fs::write(&config_path, config_text(flavour, &root, services)).unwrap();

        let log = root.path().join(format!("{}.log", flavour.program()));
        let (script, text) = match flavour {
            Flavour::Systemd => (root.path().join("systemctl"), systemctl(&root, &log)),
            Flavour::Launchd => {
                fs::create_dir_all(root.path().join("launchd")).unwrap();
                (root.path().join("launchctl"), launchctl(&root, &log))
            }
        };
        fs::write(&script, text).unwrap();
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
            flavour,
            log,
            human,
            shell,
        }
    }

    /// Replace the config file, as editing it would.
    pub(crate) fn rewrite(&self, services: &str) {
        fs::write(
            &self.config_path,
            config_text(self.flavour, &self.root, services),
        )
        .unwrap();
    }

    /// What systemd says of units from now on, each as `(unit, active,
    /// enabled)`; what is left out is not known.
    pub(crate) fn systemd_says(&self, units: &[(&str, &str, &str)]) {
        let report: String = units
            .iter()
            .map(|(unit, active, enabled)| {
                format!(
                    "Id={unit}\nDescription={unit}\nLoadState=loaded\nActiveState={active}\nSubState=dead\nUnitFileState={enabled}\n\n"
                )
            })
            .collect();
        self.systemd_reports(&report);
    }

    /// What systemd says of units from now on, as its own report: for what
    /// the triples of [`Fixture::systemd_says`] cannot say, as a restart loop.
    pub(crate) fn systemd_reports(&self, report: &str) {
        fs::write(self.root.path().join("systemctl.says"), report).unwrap();
    }

    /// What launchd has in its domain from now on, each as its label with how
    /// the service is: `running`, `exited 1` or `signalled`. What is left out
    /// is not in the domain.
    pub(crate) fn launchd_says(&self, services: &[(&str, &str)]) {
        let state = self.root.path().join("launchd");
        for entry in fs::read_dir(&state).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().is_some_and(|name| name != ".disabled") {
                fs::remove_file(path).unwrap();
            }
        }
        for (label, how) in services {
            fs::write(state.join(label), format!("{how}\n")).unwrap();
        }
    }

    /// What is in the domain of launchd now, by label.
    pub(crate) fn loaded(&self) -> Vec<String> {
        let mut loaded: Vec<String> = fs::read_dir(self.root.path().join("launchd"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name != ".disabled")
            .collect();
        loaded.sort();
        loaded
    }

    /// The services launchd keeps from the boot from now on, by label.
    pub(crate) fn launchd_keeps(&self, labels: &[&str]) {
        let text: String = labels.iter().map(|label| format!("{label}\n")).collect();
        fs::write(self.root.path().join("launchd").join(".disabled"), text).unwrap();
    }

    /// The services launchd keeps from the boot, as the stand-in holds them.
    pub(crate) fn kept_from_boot(&self) -> Vec<String> {
        fs::read_to_string(self.root.path().join("launchd").join(".disabled"))
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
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

    /// The file of a unit where rbm puts it: `a.service`, or `a.plist`.
    pub(crate) fn unit_file(&self, unit: &str) -> PathBuf {
        self.root
            .path()
            .join("units")
            .join(self.flavour.file_name(&self.flavour.identity(unit)))
    }

    /// What the manager was asked, one call per line.
    pub(crate) fn calls(&self) -> Vec<String> {
        fs::read_to_string(&self.log)
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// What the manager was asked to do from the call `first` on, without
    /// what it was only asked to tell.
    pub(crate) fn changes_from(&self, first: usize) -> Vec<String> {
        self.calls()[first..]
            .iter()
            .filter(|call| !call.starts_with("print") && !call.starts_with("show "))
            .cloned()
            .collect()
    }

    pub(crate) fn session(&self, force: bool, dry_run: bool, include_manual: bool) -> Session<'_> {
        let manager: Box<dyn Manager> = match self.flavour {
            Flavour::Systemd => Box::new(
                Systemd::detached(&self.shell, false, dry_run)
                    .systemctl(self.root.path().join("systemctl"))
                    .journalctl(PathBuf::from("journalctl")),
            ),
            Flavour::Launchd => Box::new(
                Launchd::detached(
                    &self.shell,
                    false,
                    dry_run,
                    vec![self.root.path().join("units")],
                )
                .launchctl(self.root.path().join("launchctl"))
                .tail(PathBuf::from("tail")),
            ),
        };
        Session {
            shell: &self.shell,
            manager,
            prompts: Prompts::new(&self.shell, force, dry_run),
            include_manual,
            chosen: false,
            // Kept under the fixture, never under the home of whoever runs the tests.
            cache: Some(self.root.path().join("health")),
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

fn config_text(flavour: Flavour, root: &TempDir, services: &str) -> String {
    let units = root.path().join("units").display().to_string();
    let manager = match flavour {
        Flavour::Systemd => format!("[systemd]\nunit_dir = \"{units}\"\n"),
        Flavour::Launchd => format!(
            "[launchd]\nplist_dir = \"{units}\"\nlog_dir = \"{}\"\n",
            root.path().join("logs").display()
        ),
    };
    format!(
        "{manager}\n[default]\nuser = \"ros\"\nhome = \"/home/ros\"\nsource_scripts = [\"install/setup.bash\"]\n\n{services}\n"
    )
}

/// The `systemctl` of the fixture.
fn systemctl(root: &TempDir, log: &Path) -> String {
    let says = root.path().join("systemctl.says");
    format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncase \"$1\" in show) if [ -f '{}' ]; then cat '{}'; fi;; esac\n",
        log.display(),
        says.display(),
        says.display()
    )
}

/// The `launchctl` of the fixture: what it is asked changes the directory of
/// its state, and what it is asked to tell comes from there. `print` answers
/// as launchctl does, and where there is no such service says so, with the
/// code launchctl exits with.
fn launchctl(root: &TempDir, log: &Path) -> String {
    let state = root.path().join("launchd");
    format!(
        r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
state='{state}'
case "$1" in
print)
  label="${{2#system/}}"
  if [ ! -f "$state/$label" ]; then
    printf 'Could not find service "%s" in domain for system\n' "$label" >&2
    exit 113
  fi
  printf 'system/%s = {{\n\tactive count = 1\n' "$label"
  read -r how code <"$state/$label"
  case "$how" in
  running) printf '\tstate = running\n\tlast exit code = 0\n' ;;
  signalled) printf '\tstate = exited\n\tlast terminating signal = Kill\n' ;;
  *) printf '\tstate = exited\n\tlast exit code = %s\n' "${{code:-0}}" ;;
  esac
  printf '}}\n'
  ;;
print-disabled)
  printf 'disabled services = {{\n'
  if [ -f "$state/.disabled" ]; then
    while IFS= read -r label; do printf '\t"%s" => disabled\n' "$label"; done <"$state/.disabled"
  fi
  printf '}}\n'
  ;;
bootstrap)
  label="$(basename "$3" .plist)"
  printf 'running\n' >"$state/$label"
  ;;
bootout) rm -f "$state/${{2#system/}}" ;;
enable)
  label="${{2#system/}}"
  if [ -f "$state/.disabled" ]; then
    grep -vxF -- "$label" "$state/.disabled" >"$state/.disabled.new" || true
    mv "$state/.disabled.new" "$state/.disabled"
  fi
  ;;
disable)
  label="${{2#system/}}"
  touch "$state/.disabled"
  grep -qxF -- "$label" "$state/.disabled" || printf '%s\n' "$label" >>"$state/.disabled"
  ;;
*) printf 'the stand-in for launchctl knows no: %s\n' "$*" >&2; exit 1 ;;
esac
"#,
        log = log.display(),
        state = state.display()
    )
}

fn service(name: &str, command: &str, extra: &str) -> String {
    format!("[[services]]\nname = \"{name}\"\ncommand = \"{command}\"\n{extra}\n")
}

/// The call by which rbm asks what systemd knows of `units` before it acts
/// on them.
fn asked(units: &[&str]) -> String {
    format!(
        "show --no-pager --property=Id,LoadState,ActiveState,SubState,UnitFileState,Description,NRestarts,ActiveEnterTimestampMonotonic,Result,ExecMainCode,ExecMainStatus -- {}",
        units.join(" ")
    )
}

const SERVICES: &str = "\
[[services]]
name = \"a\"
command = \"ros2 run demo talker\"

[[services]]
name = \"b\"
command = \"ros2 run demo listener\"
start = \"manual\"

[[services]]
name = \"c\"
command = \"ros2 run demo chatter\"
enable = false

[[services]]
name = \"d\"
command = \"ros2 run demo once\"
stop = \"manual\"
";

#[test]
fn install_writes_every_ready_unit_and_reloads_systemd() {
    let fixture = Fixture::new(&format!(
        "{SERVICES}\n{}",
        service(
            "u",
            "ros2 run demo late",
            "source_scripts = [\"missing.bash\"]"
        )
    ));
    let session = fixture.session(true, false, false);
    let units = fixture.units();

    let installed = install(&session, &units, &[]).unwrap();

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
        output.contains("warning: source script not found: "),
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
fn apply_enables_starts_and_leaves_the_ones_on_demand() {
    let fixture = Fixture::new(SERVICES);
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    // What systemd knows is asked first; where it says nothing, all are
    // brought up.
    assert_eq!(
        vec![
            "daemon-reload",
            asked(&["a.service", "b.service", "c.service", "d.service"]).as_str(),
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
    apply(
        &fixture.session(true, false, true),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    assert_eq!(
        vec![
            "daemon-reload",
            asked(&["a.service", "b.service", "c.service", "d.service"]).as_str(),
            "enable --now -- a.service b.service d.service",
            "start -- c.service"
        ],
        fixture.calls()
    );
}

#[test]
fn a_kept_service_is_left_alone_until_its_file_changes() {
    let fixture = Fixture::new(SERVICES);
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    // Nothing changed: the unit is enabled for boot and never touched, and
    // systemd is not reloaded, as nothing was written.
    fixture.human.clear();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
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
            asked(&["a.service", "b.service", "c.service", "d.service"]).as_str(),
            "enable --now -- a.service",
            "enable -- d.service",
            "start -- c.service"
        ],
        fixture.calls()[4..]
    );

    // A change in the config is put into effect, which means a restart.
    fixture.rewrite(&SERVICES.replace("ros2 run demo once", "ros2 run demo twice"));
    fixture.human.clear();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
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
fn a_kept_service_is_not_stopped_for_a_change_in_the_lines_of_rbm_alone() {
    let fixture = Fixture::new(SERVICES);
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    // The file as rbm wrote it before the line that says where the unit came
    // from moved to the end: with the line first, alone and over the footer.
    let path = fixture.unit_file("d.service");
    let d = fixture.units().remove(3);
    let rendered = unit::render(&d);
    let (written, _) = rendered.rsplit_once("# rbm checksum: ").unwrap();
    let body = format!(
        "{}\n",
        written.split("\n\n# Managed by rbm from ").next().unwrap()
    );
    let first = format!("# Managed by rbm from {}\n", d.origin.display());
    for rest in [body.to_string(), written.to_string()] {
        fs::write(
            &path,
            format!("{first}{rest}# rbm checksum: {}\n", marker::checksum(&rest)),
        )
        .unwrap();
        fixture.human.clear();
        apply(
            &fixture.session(true, false, false),
            &fixture.family(),
            &fixture.units(),
            true,
            Duration::ZERO,
            None,
            &Built::default(),
        )
        .unwrap();

        assert_eq!(rendered, fs::read_to_string(&path).unwrap());
        assert!(
            !fixture
                .calls()
                .contains(&"restart -- d.service".to_string()),
            "{:?}",
            fixture.calls()
        );
        assert!(
            fixture
                .human
                .text()
                .contains("Unchanged d.service (stop = \"manual\"), left running"),
            "{}",
            fixture.human.text()
        );
    }
}

/// The unit file as rbm 0.1.2 wrote it: the advice as bare lines under the
/// body, which systemd passed over with `Missing '='` in the journal at
/// every load, and the checksum of all before it.
fn as_written_by_0_1_2(rendered: &str) -> String {
    let (written, _) = rendered.rsplit_once("# rbm checksum: ").unwrap();
    let bare = marker::FOOTER
        .iter()
        .fold(written.to_string(), |text, line| {
            let commented = format!("# {line}");
            text.replacen(commented.as_str(), line, 1)
        });
    format!("{bare}# rbm checksum: {}\n", marker::checksum(&bare))
}

#[test]
fn a_unit_file_of_rbm_0_1_2_is_written_again_without_a_word_and_a_kept_service_left_running() {
    let fixture = Fixture::new(SERVICES);
    let units = fixture.units();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &units,
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    // Every file as rbm 0.1.2 left it: its checksum intact and rbm's own,
    // only the advice bare.
    let back_to_0_1_2 = |units: &[Unit]| {
        for unit in units {
            fs::write(
                fixture.unit_file(&unit.unit),
                as_written_by_0_1_2(&unit::render(unit)),
            )
            .unwrap();
        }
    };
    back_to_0_1_2(&units);
    for unit in &units {
        let text = fs::read_to_string(fixture.unit_file(&unit.unit)).unwrap();
        assert!(
            text.contains(&format!("\n{}\n", marker::FOOTER[0])),
            "{text}"
        );
        let on_disk = unit::inspect(&text);
        assert_eq!(Some(fixture.config_path.clone()), on_disk.origin);
        assert!(on_disk.intact, "{text}");
    }
    assert!(anything_to_write(&units));

    // An install writes every file again as it is written now. A file rbm
    // wrote itself is brought up to date without a word: what `--force`
    // answers is said in the output, and nothing is, for any of them.
    let before = fixture.calls().len();
    fixture.human.clear();
    let installed = install(&fixture.session(true, false, false), &units, &[]).unwrap();
    assert_eq!(
        vec!["a.service", "b.service", "c.service", "d.service"],
        installed.written
    );
    // The one kept running counts as unchanged as well: it is left as it is,
    // its file brought up to date under it, and nothing is left to restart.
    assert_eq!(vec!["d.service"], installed.unchanged);
    assert!(installed.restart.is_empty());
    let output = fixture.human.text();
    for unit in &units {
        assert!(
            output.contains(&format!(
                "Writing {}",
                fixture.unit_file(&unit.unit).display()
            )),
            "{output}"
        );
        assert_eq!(
            unit::render(unit),
            fs::read_to_string(fixture.unit_file(&unit.unit)).unwrap()
        );
    }
    assert!(
        output.contains("Unchanged d.service (stop = \"manual\"), left running"),
        "{output}"
    );
    assert!(!output.contains(" was "), "{output}");
    assert!(!output.contains("configuration changed"), "{output}");
    assert_eq!(vec!["daemon-reload"], fixture.calls()[before..]);

    // The same of an apply, the files of v0.1.2 back in place and every
    // service running: `a` and `c` run a file written again, so they are
    // restarted; `d` is kept running, as systemd reads the same unit.
    back_to_0_1_2(&units);
    fixture.systemd_says(&[
        ("a.service", "active", "enabled"),
        ("c.service", "active", ""),
        ("d.service", "active", "enabled"),
    ]);
    let before = fixture.calls().len();
    fixture.human.clear();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &units,
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        vec![
            "daemon-reload",
            asked(&["a.service", "b.service", "c.service", "d.service"]).as_str(),
            "restart -- a.service c.service",
        ],
        fixture.calls()[before..]
    );
    assert_eq!(
        unit::render(&units[3]),
        fs::read_to_string(fixture.unit_file("d.service")).unwrap()
    );
    let output = fixture.human.text();
    assert!(
        output.contains("Unchanged d.service (stop = \"manual\"), left running"),
        "{output}"
    );
    assert!(!output.contains(" was "), "{output}");
    assert!(!output.contains("configuration changed"), "{output}");
}

#[test]
fn a_unit_edited_by_hand_is_shown_before_it_is_replaced() {
    let fixture = Fixture::new(SERVICES);
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    let path = fixture.unit_file("a.service");
    let edited = fs::read_to_string(&path)
        .unwrap()
        .replace("Restart=on-failure", "Restart=always");
    fs::write(&path, &edited).unwrap();
    fixture.human.clear();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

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
    apply(
        &fixture.session(false, true, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        "[Unit]\nDescription=written by hand\n",
        fs::read_to_string(fixture.unit_file("a.service")).unwrap()
    );
    // --force takes yes.
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert!(
        fs::read_to_string(fixture.unit_file("a.service"))
            .unwrap()
            .contains("Managed by rbm from ")
    );
}

#[test]
fn apply_restarts_what_it_wrote_again_and_removes_what_the_file_no_longer_defines() {
    let fixture = Fixture::new(&format!(
        "{}{}",
        service("a", "ros2 run demo talker", ""),
        service("u", "ros2 run demo gone", "")
    ));
    let family = fixture.family();
    apply(
        &fixture.session(true, false, false),
        &family,
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    fixture.systemd_says(&[
        ("a.service", "active", "enabled"),
        ("u.service", "active", "enabled"),
    ]);
    assert!(stale(&family, &fixture.units()).is_empty());

    // `a` changes, `u` loses its source script, `c` is new.
    fixture.rewrite(&format!(
        "{}{}{}",
        service("a", "ros2 run demo talker", "description = \"changed\""),
        service(
            "u",
            "ros2 run demo gone",
            "source_scripts = [\"gone.bash\"]"
        ),
        service("c", "ros2 run demo chatter", "")
    ));
    apply(
        &fixture.session(true, false, false),
        &family,
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    // `a` runs a unit file written again, so it is restarted; `c` is brought
    // up; `u` could not be written, so it is left as it is, running.
    assert_eq!(
        vec![
            "daemon-reload",
            asked(&["a.service", "u.service"]).as_str(),
            "enable --now -- a.service u.service",
            "daemon-reload",
            asked(&["a.service", "c.service"]).as_str(),
            "enable --now -- c.service",
            "restart -- a.service",
        ],
        fixture.calls()
    );
    assert!(
        fixture
            .human
            .text()
            .contains("Finished 1 started, 1 restarted"),
        "{}",
        fixture.human.text()
    );

    // Removing `u` from the file takes its unit away for good. The unit files
    // of `a` and `c` are as the file describes them, so none is written and
    // systemd is not reloaded again, and both run already.
    fixture.rewrite(&format!(
        "{}{}",
        service("a", "ros2 run demo talker", "description = \"changed\""),
        service("c", "ros2 run demo chatter", "")
    ));
    fixture.systemd_says(&[
        ("a.service", "active", "enabled"),
        ("c.service", "active", "enabled"),
    ]);
    assert_eq!(vec!["u.service"], stale(&family, &fixture.units()));
    apply(
        &fixture.session(true, false, false),
        &family,
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        vec![
            "disable --now -- u.service",
            "daemon-reload",
            "reset-failed",
            asked(&["a.service", "c.service"]).as_str(),
        ],
        fixture.calls()[7..]
    );
    assert!(!fixture.unit_file("u.service").exists());
    assert!(stale(&family, &fixture.units()).is_empty());
}

#[test]
fn apply_restarts_what_a_build_before_it_built_where_it_runs() {
    let fixture = Fixture::new(&format!(
        "{}{}{}",
        service("a", "ros2 run demo talker", ""),
        service("b", "ros2 run demo listener", ""),
        service("c", "ros2 run demo chatter", "")
    ));
    let family = fixture.family();
    apply(
        &fixture.session(true, false, false),
        &family,
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    // `a` and `b` run and `c` is down, with nothing in the files changed since.
    fixture.systemd_says(&[
        ("a.service", "active", "enabled"),
        ("b.service", "active", "enabled"),
        ("c.service", "inactive", "disabled"),
    ]);
    let first = fixture.calls().len();
    let rebuilt: Vec<String> = ["a.service", "b.service", "c.service"]
        .iter()
        .map(|unit| unit.to_string())
        .collect();
    apply(
        &fixture.session(true, false, false),
        &family,
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built {
            rebuilt,
            ..Built::default()
        },
    )
    .unwrap();
    // No unit file is written: `a` and `b` are restarted, as what they run is
    // new, and `c` is started as any service that is down.
    assert_eq!(
        vec![
            "enable --now -- c.service",
            "restart -- a.service b.service"
        ],
        fixture.changes_from(first)
    );
    let said = fixture.human.text();
    assert!(
        said.contains("Restarting a.service b.service: what they run was built"),
        "{said}"
    );
    assert!(said.contains("Finished 1 started, 2 restarted"), "{said}");
}

#[test]
fn apply_of_the_services_named_restarts_them_and_takes_nothing_down() {
    let fixture = Fixture::new(&format!(
        "{}{}",
        service("a", "ros2 run demo talker", ""),
        service("u", "ros2 run demo gone", "")
    ));
    let family = fixture.family();
    apply(
        &fixture.session(true, false, false),
        &family,
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    fixture.systemd_says(&[
        ("a.service", "active", "enabled"),
        ("u.service", "active", "enabled"),
    ]);

    // `a` changes, and `u` is gone from the file.
    fixture.rewrite(&service(
        "a",
        "ros2 run demo talker",
        "description = \"changed\"",
    ));
    let mut session = fixture.session(true, false, false);
    session.chosen = true;
    apply(
        &session,
        &family,
        &named(&fixture.units(), &["a.service"]),
        false,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    // Only `a` is written again and restarted; the unit of `u` stays for an
    // apply of the whole workspace.
    assert_eq!(
        vec![
            "daemon-reload",
            asked(&["a.service"]).as_str(),
            "restart -- a.service"
        ],
        fixture.calls()[3..]
    );
    assert!(fixture.unit_file("u.service").is_file());

    // Which takes it down, as `a` runs its file already.
    apply(
        &fixture.session(true, false, false),
        &family,
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        Some("disable --now -- u.service"),
        fixture.calls()[6].as_str().into()
    );
    assert!(!fixture.unit_file("u.service").exists());
}

#[test]
fn a_service_running_a_unit_file_written_again_is_restarted() {
    let fixture = Fixture::new(SERVICES);
    let units = fixture.units();
    let family = fixture.family();
    install(&fixture.session(true, false, false), &units, &[]).unwrap();

    // Every file changes, and every service runs: each is restarted with its
    // new file, `b` too, started by hand though it is, and `d`, kept running.
    fixture.rewrite(&SERVICES.replace("ros2 run demo", "ros2 run other"));
    fixture.systemd_says(&[
        ("a.service", "active", "enabled"),
        ("b.service", "active", "enabled"),
        ("c.service", "active", ""),
        ("d.service", "active", "enabled"),
    ]);
    apply(
        &fixture.session(true, false, false),
        &family,
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        vec![
            "daemon-reload",
            "daemon-reload",
            asked(&["a.service", "b.service", "c.service", "d.service"]).as_str(),
            "restart -- a.service d.service c.service b.service",
        ],
        fixture.calls()
    );
    assert!(
        fixture
            .human
            .text()
            .contains("Finished 0 started, 4 restarted, 0 installed on demand, 0 kept running"),
        "{}",
        fixture.human.text()
    );
    for unit in ["a.service", "b.service", "c.service", "d.service"] {
        assert!(
            fs::read_to_string(fixture.unit_file(unit))
                .unwrap()
                .contains("ros2 run other"),
            "{unit}"
        );
    }

    // One that runs a file written again and is not enabled for boot is
    // enabled and restarted.
    fixture.rewrite(
        &SERVICES
            .replace("ros2 run demo", "ros2 run other")
            .replace("ros2 run other talker", "ros2 run other shout"),
    );
    fixture.systemd_says(&[
        ("a.service", "active", "disabled"),
        ("c.service", "active", ""),
        ("d.service", "active", "enabled"),
    ]);
    apply(
        &fixture.session(true, false, false),
        &family,
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        vec![
            "daemon-reload",
            asked(&["a.service", "b.service", "c.service", "d.service"]).as_str(),
            "enable --now -- a.service",
            "restart -- a.service",
        ],
        fixture.calls()[4..]
    );
    assert!(
        fixture.human.text().contains(
            "Finished 0 started, 1 restarted, 1 running already, 1 installed on demand, 1 kept running"
        ),
        "{}",
        fixture.human.text()
    );
}

#[test]
fn a_named_service_is_started_and_taken_down_whatever_its_settings_say() {
    let fixture = Fixture::new(SERVICES);
    let units = fixture.units();
    let mut session = fixture.session(true, false, false);
    session.chosen = true;

    // `b` starts only on demand, and `d` is kept running: named, both are
    // applied like any service, and without a question.
    apply(
        &session,
        &fixture.family(),
        &named(&units, &["b.service", "d.service"]),
        false,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        vec![
            "daemon-reload",
            asked(&["b.service", "d.service"]).as_str(),
            "enable --now -- b.service d.service"
        ],
        fixture.calls()
    );

    uninstall(&session, &named(&units, &["d.service"])).unwrap();
    assert_eq!("disable --now -- d.service", fixture.calls()[3]);
    assert!(!fixture.unit_file("d.service").exists());
    assert!(fixture.unit_file("b.service").is_file());
}

#[test]
fn uninstall_keeps_a_kept_service_unless_all_is_given() {
    let fixture = Fixture::new(SERVICES);
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    uninstall(&fixture.session(true, false, false), &fixture.units()).unwrap();
    assert_eq!(
        Some("disable --now -- a.service b.service c.service".to_string()),
        fixture.calls().get(4).cloned()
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
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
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
fn an_install_again_finds_the_unit_files_in_place() {
    let fixture = Fixture::new(SERVICES);
    let units = fixture.units();

    // Nothing in place: there is something to write.
    assert!(anything_to_write(&units));
    install(&fixture.session(true, false, false), &units, &[]).unwrap();
    assert!(!anything_to_write(&units));

    // Again: nothing is written and systemd is not reloaded, and every file
    // is said to be unchanged; what `apply` would start is the same, with
    // the kept-running one enabled for boot only, as after any apply.
    fixture.human.clear();
    let again = install(&fixture.session(true, false, false), &units, &[]).unwrap();
    assert_eq!(vec!["daemon-reload"], fixture.calls());
    assert_eq!(again.units, again.unchanged);
    assert_eq!(vec!["a.service"], again.enable_now);
    assert_eq!(vec!["d.service"], again.enable_only);
    assert_eq!(vec!["c.service"], again.start_only);
    assert_eq!(vec!["b.service"], again.deferred_start);
    let output = fixture.human.text();
    for unit in ["a.service", "b.service", "c.service"] {
        assert!(output.contains(&format!("Unchanged {unit}")), "{output}");
    }
    assert!(
        output.contains("Unchanged d.service (stop = \"manual\"), left running"),
        "{output}"
    );
    assert!(!output.contains("Writing"), "{output}");

    // A change in the file is written, and only where it is.
    fixture.rewrite(&SERVICES.replace("ros2 run demo talker", "ros2 run demo shout"));
    fixture.human.clear();
    let changed = install(&fixture.session(true, false, false), &fixture.units(), &[]).unwrap();
    assert_eq!(vec!["daemon-reload", "daemon-reload"], fixture.calls());
    assert_eq!(
        vec!["b.service", "c.service", "d.service"],
        changed.unchanged
    );
    let output = fixture.human.text();
    assert!(output.contains("Writing "), "{output}");
    assert!(!output.contains("Unchanged a.service"), "{output}");
}

#[test]
fn an_apply_again_leaves_what_is_running_already() {
    let fixture = Fixture::new(SERVICES);
    let units = fixture.units();
    let up = |active: &str| {
        fixture.systemd_says(&[
            ("a.service", active, "enabled"),
            ("b.service", "inactive", "enabled"),
            ("c.service", "active", ""),
            ("d.service", "active", "enabled"),
        ]);
    };
    let all = asked(&["a.service", "b.service", "c.service", "d.service"]);

    // The files in place from an install before, and everything `apply`
    // brings up up: nothing is written, enabled for boot and started, or
    // restarted. The kept-running one is on the boot already, so `enable` is
    // not asked for it again.
    install(&fixture.session(true, false, false), &units, &[]).unwrap();
    up("active");
    fixture.human.clear();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &units,
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(vec![all.as_str()], fixture.calls()[1..]);
    let output = fixture.human.text();
    assert!(
        output.contains(
            "Finished 0 started, 2 running already, 1 installed on demand, 1 kept running"
        ),
        "{output}"
    );
    assert!(!output.contains("Restarting"), "{output}");
    assert!(!output.contains("and starting"), "{output}");
    assert!(!output.contains("will not start on boot"), "{output}");

    // With `a` down, it alone is brought up again, and the rest is left.
    up("inactive");
    fixture.human.clear();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &units,
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        vec![all.as_str(), "enable --now -- a.service"],
        fixture.calls()[2..]
    );
    assert!(
        fixture.human.text().contains(
            "Finished 1 started, 1 running already, 1 installed on demand, 1 kept running"
        ),
        "{}",
        fixture.human.text()
    );

    // The kept-running one taken off the boot by hand: `apply` puts it back,
    // without starting it.
    fixture.systemd_says(&[
        ("a.service", "active", "enabled"),
        ("b.service", "inactive", "enabled"),
        ("c.service", "active", ""),
        ("d.service", "active", "disabled"),
    ]);
    fixture.human.clear();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &units,
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        vec![all.as_str(), "enable -- d.service"],
        fixture.calls()[4..]
    );
    assert!(
        fixture
            .human
            .text()
            .contains("Enabling d.service for boot only"),
        "{}",
        fixture.human.text()
    );
}

#[test]
fn an_uninstall_again_finds_nothing_to_take_down() {
    let fixture = Fixture::new(SERVICES);
    let units = fixture.units();

    // Only `a` is in place.
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &named(&units, &["a.service"]),
        false,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    let before = fixture.calls().len();

    // The others are not installed, and nothing systemd knows: said, and left
    // out of what is taken down.
    let rest = asked(&["b.service", "c.service", "d.service"]);
    uninstall(&fixture.session(true, false, true), &units).unwrap();
    assert_eq!(
        vec![
            rest.as_str(),
            "disable --now -- a.service",
            "daemon-reload",
            "reset-failed"
        ],
        fixture.calls()[before..]
    );
    let output = fixture.human.text();
    assert!(
        output.contains("note: not installed: b.service c.service d.service"),
        "{output}"
    );
    assert!(
        output.contains("Finished uninstalled a.service"),
        "{output}"
    );

    // Again: nothing is in place. Systemd is asked, and nothing runs.
    let before = fixture.calls().len();
    fixture.human.clear();
    uninstall(&fixture.session(true, false, true), &units).unwrap();
    assert_eq!(
        vec![asked(&["a.service", "b.service", "c.service", "d.service"])],
        fixture.calls()[before..]
    );
    assert!(
        fixture.human.text().contains(
            "note: nothing to uninstall: a.service b.service c.service d.service are not installed"
        ),
        "{}",
        fixture.human.text()
    );

    // One alone, in the singular.
    let before = fixture.calls().len();
    fixture.human.clear();
    uninstall(
        &fixture.session(true, false, false),
        &named(&units, &["a.service"]),
    )
    .unwrap();
    assert_eq!(vec![asked(&["a.service"])], fixture.calls()[before..]);
    assert!(
        fixture
            .human
            .text()
            .contains("note: nothing to uninstall: a.service is not installed"),
        "{}",
        fixture.human.text()
    );
}

#[test]
fn a_unit_whose_file_is_gone_by_hand_is_taken_down_while_systemd_knows_it() {
    let fixture = Fixture::new(SERVICES);
    let units = fixture.units();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &named(&units, &["a.service", "b.service"]),
        false,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    // Both files deleted by hand, systemd not told: the services still run,
    // so they are taken down. The other two are nothing systemd knows.
    for unit in named(&units, &["a.service", "b.service"]) {
        fs::remove_file(unit.unit_dir.join(&unit.unit)).unwrap();
    }
    fixture.systemd_says(&[
        ("a.service", "active", "enabled"),
        ("b.service", "active", "enabled"),
    ]);
    let every = asked(&["a.service", "b.service", "c.service", "d.service"]);
    let before = fixture.calls().len();
    fixture.human.clear();
    uninstall(&fixture.session(true, false, true), &units).unwrap();
    assert_eq!(
        vec![
            every.as_str(),
            "disable --now -- a.service b.service",
            "daemon-reload",
            "reset-failed"
        ],
        fixture.calls()[before..]
    );
    let output = fixture.human.text();
    assert!(
        output.contains("Finished uninstalled a.service b.service"),
        "{output}"
    );
    assert!(
        output.contains("note: not installed: c.service d.service"),
        "{output}"
    );
}

#[test]
fn root_is_asked_for_until_every_service_is_as_the_files_want_it() {
    let fixture = Fixture::new(SERVICES);
    let units = fixture.units();
    let session = fixture.session(true, false, false);

    // Nothing in place.
    assert!(!settled(session.manager.as_ref(), &units, false, false));
    install(&session, &units, &[]).unwrap();
    assert!(!anything_to_write(&units));

    // The files are in place, but of the services nothing is known.
    assert!(!settled(session.manager.as_ref(), &units, false, false));

    // Up as the files want them; `b` starts only on demand, and is left out.
    let up = |active: &str, enabled: &str| {
        fixture.systemd_says(&[
            ("a.service", active, enabled),
            ("c.service", "active", ""),
            ("d.service", "active", "enabled"),
        ]);
    };
    up("active", "enabled");
    assert!(settled(session.manager.as_ref(), &units, false, false));
    // With `--all`, `b` is started too, and it is not up.
    assert!(!settled(session.manager.as_ref(), &units, true, false));

    // A service that runs but is not enabled is not as the file wants it.
    up("active", "disabled");
    assert!(!settled(session.manager.as_ref(), &units, false, false));
    // One that is enabled but down is not either.
    up("inactive", "enabled");
    assert!(!settled(session.manager.as_ref(), &units, false, false));

    // The kept-running one off the boot by hand, the rest as wanted: `apply`
    // would enable it, which is root's to do.
    fixture.systemd_says(&[
        ("a.service", "active", "enabled"),
        ("c.service", "active", ""),
        ("d.service", "active", "disabled"),
    ]);
    assert!(!settled(session.manager.as_ref(), &units, false, false));

    // A dry run asks nothing, and so knows nothing.
    let dry = fixture.session(true, true, false);
    up("active", "enabled");
    assert!(!settled(dry.manager.as_ref(), &units, false, false));
}

/// What systemd says of `unit` that runs.
fn running_report(unit: &str) -> String {
    format!(
        "Id={unit}\nDescription={unit}\nLoadState=loaded\nActiveState=active\nSubState=running\nUnitFileState=enabled\n\n"
    )
}

/// What systemd says of `unit` in a restart loop, in the order systemd says
/// it: it started, exited with status 3, and is on its way up again.
fn restart_loop_report(unit: &str) -> String {
    format!(
        "Result=exit-code\nNRestarts=15\nExecMainCode=1\nExecMainStatus=3\nId={unit}\nDescription={unit}\nLoadState=loaded\nActiveState=activating\nSubState=auto-restart\nUnitFileState=enabled\n\n"
    )
}

/// What systemd says of `unit` that a signal ended and that it gave up on.
fn signalled_report(unit: &str) -> String {
    format!(
        "Result=signal\nNRestarts=0\nExecMainCode=2\nExecMainStatus=9\nId={unit}\nDescription={unit}\nLoadState=loaded\nActiveState=failed\nSubState=failed\nUnitFileState=enabled\n\n"
    )
}

#[test]
fn apply_waits_for_what_it_brought_up_and_fails_where_a_service_did_not_stay_up() {
    let fixture = Fixture::new(&service("crasher", "ros2 run demo crasher", ""));
    fixture.systemd_reports(&restart_loop_report("crasher.service"));

    let error = apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::from_secs(1),
        None,
        &Built::default(),
    )
    .unwrap_err();

    // Asked once more after the wait, of what was brought up.
    assert_eq!(
        vec![
            "daemon-reload",
            asked(&["crasher.service"]).as_str(),
            "enable --now -- crasher.service",
            asked(&["crasher.service"]).as_str(),
        ],
        fixture.calls()
    );
    let output = fixture.human.text();
    for said in [
        "Confirming 1 service stays up (1s)",
        "warning: crasher.service did not stay up: exited with status 3, restarting",
        "Finished 0 started, 1 did not stay up, 0 installed on demand, 0 kept running",
    ] {
        assert!(output.contains(said), "{output}");
    }
    assert_eq!(101, error.exit_code());
    assert_eq!("1 service did not stay up", error.message());
    assert_eq!(
        Some("see what it wrote with `rbm logs crasher`"),
        error.help_text()
    );
}

#[test]
fn apply_says_how_a_service_that_did_not_stay_up_ended() {
    let fixture = Fixture::new(&service("talker", "ros2 run demo talker", ""));
    fixture.systemd_reports(&signalled_report("talker.service"));

    let error = apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::from_millis(20),
        None,
        &Built::default(),
    )
    .unwrap_err();

    let output = fixture.human.text();
    assert!(
        output.contains("warning: talker.service did not stay up: killed by signal 9, failed"),
        "{output}"
    );
    assert_eq!("1 service did not stay up", error.message());
    assert_eq!(
        Some("see what it wrote with `rbm logs talker`"),
        error.help_text()
    );
}

#[test]
fn a_dry_run_waits_for_nothing() {
    let fixture = Fixture::new(SERVICES);
    apply(
        &fixture.session(false, true, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::from_secs(1),
        None,
        &Built::default(),
    )
    .unwrap();

    // Nothing is asked, and the wait of the file is not kept.
    assert!(fixture.calls().is_empty());
    let output = fixture.human.text();
    assert!(
        !output.contains("Confirming") && !output.contains("did not stay up"),
        "{output}"
    );
}

#[test]
fn only_what_stayed_up_is_counted_and_the_rest_is_named() {
    let fixture = Fixture::new(SERVICES);
    fixture.systemd_reports(&format!(
        "{}{}{}",
        running_report("a.service"),
        restart_loop_report("b.service"),
        signalled_report("c.service")
    ));
    let started = ["a.service", "b.service"].map(String::from);
    let restarted = ["c.service"].map(String::from);

    let stayed = stayed_up(
        &fixture.session(true, false, false),
        &started,
        &restarted,
        Duration::from_millis(20),
    )
    .unwrap();

    // Asked once, of everything that was brought up.
    assert_eq!(
        vec![asked(&["a.service", "b.service", "c.service"]).as_str()],
        fixture.calls()
    );
    assert_eq!((1, 0), (stayed.started, stayed.restarted));
    let error = failed(&stayed.down, &[]).unwrap_err();
    assert_eq!("2 services did not stay up", error.message());
    assert_eq!(
        Some("see what they wrote with `rbm logs b` and `rbm logs c`"),
        error.help_text()
    );
    let output = fixture.human.text();
    assert!(
        output.contains("warning: b.service did not stay up: exited with status 3, restarting")
            && output.contains("warning: c.service did not stay up: killed by signal 9, failed"),
        "{output}"
    );
    assert!(!output.contains("a.service did not stay up"), "{output}");

    // With nothing to wait for, nothing is asked.
    fixture.human.clear();
    let stayed = stayed_up(
        &fixture.session(true, false, false),
        &started,
        &[],
        Duration::ZERO,
    )
    .unwrap();
    assert_eq!((2, 0), (stayed.started, stayed.restarted));
    assert!(stayed.down.is_empty());
    assert_eq!(1, fixture.calls().len());
    assert!(
        !fixture.human.text().contains("Confirming"),
        "{}",
        fixture.human.text()
    );
}

fn running(state: &UnitState) -> bool {
    state.active_state == "active"
}

#[test]
fn what_systemd_tells_nothing_of_is_work_for_a_command() {
    let fixture = Fixture::new(SERVICES);
    let units = ["a.service", "b.service"].map(String::from).to_vec();

    // Nothing to go by: all of it is work.
    let (work, done) = fixture
        .session(true, false, false)
        .manager
        .split(&units, running);
    assert_eq!(units, work);
    assert!(done.is_empty());

    // Known to be as asked: the rest alone is work.
    fixture.systemd_says(&[("a.service", "active", "enabled")]);
    let (work, done) = fixture
        .session(true, false, false)
        .manager
        .split(&units, running);
    assert_eq!(vec!["b.service".to_string()], work);
    assert_eq!(vec!["a.service".to_string()], done);

    // A dry run asks nothing, and so knows nothing.
    let (work, done) = fixture
        .session(true, true, false)
        .manager
        .split(&units, running);
    assert_eq!(units, work);
    assert!(done.is_empty());
    assert!(fixture.calls().iter().all(|call| call.starts_with("show ")));
}

#[test]
fn a_dry_run_changes_nothing_and_says_what_would_happen() {
    let fixture = Fixture::new(SERVICES);
    apply(
        &fixture.session(false, true, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert!(!fixture.unit_file("a.service").exists());
    assert!(fixture.calls().is_empty());
    let output = fixture.human.text();
    assert!(output.contains("Planned"), "{output}");
    assert!(output.contains("dry run: nothing was changed"), "{output}");
}

#[test]
fn under_launchd_install_writes_a_plist_and_an_empty_log_for_each_service() {
    let fixture = Fixture::under(Flavour::Launchd, SERVICES);
    let session = fixture.session(true, false, false);
    let units = fixture.units();
    assert!(units.iter().all(|unit| unit.flavour == Flavour::Launchd));

    let installed = install(&session, &units, &[]).unwrap();

    assert_eq!(
        vec!["a.service", "b.service", "c.service", "d.service"],
        installed.units
    );
    assert_eq!(vec!["a.service", "d.service"], installed.enable_now);
    assert_eq!(vec!["c.service"], installed.start_only);
    assert_eq!(vec!["b.service"], installed.deferred_start);
    for label in ["a", "b", "c", "d"] {
        let plist = fixture.unit_file(&format!("{label}.service"));
        assert_eq!(
            fixture
                .root
                .path()
                .join("units")
                .join(format!("{label}.plist")),
            plist
        );
        let text = fs::read_to_string(&plist).unwrap();
        assert!(
            text.contains(&format!("\t<string>{label}</string>\n")),
            "{text}"
        );
        let on_disk = plist::inspect(&text);
        assert_eq!(Some(fixture.config_path.clone()), on_disk.origin);
        assert!(on_disk.intact);
        // The log has to be there before launchd opens it, and empty.
        let log = fixture
            .root
            .path()
            .join("logs")
            .join(format!("{label}.log"));
        assert_eq!(Some(Vec::new()), fs::read(&log).ok());
    }
    // Every start takes the file as it is: nothing to ask for.
    assert!(fixture.calls().is_empty());
}

#[test]
fn under_launchd_apply_bootstraps_what_the_file_wants_up_and_keeps_the_rest_from_the_boot() {
    let fixture = Fixture::under(Flavour::Launchd, SERVICES);
    let bootstrap = |label: &str| {
        format!(
            "bootstrap system {}",
            fixture.unit_file(&format!("{label}.service")).display()
        )
    };

    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    // Enabled to be bootstrapped, from its plist; what starts only on demand
    // is kept from the boot, and what is not enabled is kept from it again.
    assert_eq!(
        vec![
            "disable system/b",
            "enable system/a",
            bootstrap("a").as_str(),
            "enable system/d",
            bootstrap("d").as_str(),
            "enable system/c",
            bootstrap("c").as_str(),
            "disable system/c",
        ],
        fixture.changes_from(0)
    );
    assert_eq!(vec!["a", "c", "d"], fixture.loaded());
    assert_eq!(vec!["b", "c"], fixture.kept_from_boot());
    let output = fixture.human.text();
    assert!(
        output.contains("Finished 3 started, 1 installed on demand, 0 kept running"),
        "{output}"
    );

    // Again: everything `apply` brings up is up, nothing is bootstrapped, and
    // the one kept running is on the boot already, as under systemd.
    let before = fixture.calls().len();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(vec!["disable system/b"], fixture.changes_from(before));
    let output = fixture.human.text();
    assert!(
        output.contains(
            "Finished 0 started, 2 running already, 1 installed on demand, 1 kept running"
        ),
        "{output}"
    );

    // With `a` out of the domain, it alone is bootstrapped again.
    fixture.launchd_says(&[("c", "running"), ("d", "running")]);
    let before = fixture.calls().len();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        vec![
            "disable system/b",
            "enable system/a",
            bootstrap("a").as_str()
        ],
        fixture.changes_from(before)
    );
    assert!(
        fixture.human.text().contains(
            "Finished 1 started, 1 running already, 1 installed on demand, 1 kept running"
        ),
        "{}",
        fixture.human.text()
    );

    // A service that ended badly is taken out first, and started from its
    // file as it is now.
    fixture.launchd_says(&[("a", "exited 1"), ("c", "running"), ("d", "running")]);
    fixture.launchd_keeps(&["b", "c"]);
    let before = fixture.calls().len();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        vec![
            "disable system/b",
            "enable system/a",
            "bootout system/a",
            bootstrap("a").as_str()
        ],
        fixture.changes_from(before)
    );
    // Kept from the boot by hand while they ran, `d` too: enabled, and left
    // running.
    fixture.launchd_keeps(&["a", "b", "c", "d"]);
    let before = fixture.calls().len();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        vec!["disable system/b", "enable system/a", "enable system/d"],
        fixture.changes_from(before)
    );
    assert_eq!(vec!["b", "c"], fixture.kept_from_boot());
    assert!(
        fixture.human.text().contains("2 running already"),
        "{}",
        fixture.human.text()
    );
}

#[test]
fn under_launchd_uninstall_takes_the_services_out_of_the_domain_and_clears_what_kept_them() {
    let fixture = Fixture::under(Flavour::Launchd, SERVICES);
    let units = fixture.units();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &units,
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    // Without `--all`, the one kept running stays; the others go out of the
    // domain, and what kept the two from the boot is cleared.
    let before = fixture.calls().len();
    uninstall(&fixture.session(true, false, false), &units).unwrap();
    assert_eq!(
        vec![
            "bootout system/a",
            "enable system/a",
            "bootout system/b",
            "enable system/b",
            "bootout system/c",
            "enable system/c"
        ],
        fixture.changes_from(before)
    );
    assert_eq!(vec!["d"], fixture.loaded());
    assert!(fixture.kept_from_boot().is_empty());
    for label in ["a", "b", "c"] {
        assert!(!fixture.unit_file(&format!("{label}.service")).exists());
    }
    assert!(fixture.unit_file("d.service").is_file());

    uninstall(&fixture.session(true, false, true), &units).unwrap();
    assert!(!fixture.unit_file("d.service").exists());
    assert!(fixture.loaded().is_empty());
}

#[test]
fn under_launchd_what_is_settled_is_what_launchd_tells() {
    let fixture = Fixture::under(Flavour::Launchd, SERVICES);
    let units = fixture.units();
    let session = fixture.session(true, false, false);

    // The files are in place, but of the services nothing is loaded.
    install(&session, &units, &[]).unwrap();
    assert!(!settled(session.manager.as_ref(), &units, false, false));

    // Up as the files want them; `b` starts only on demand, and is left out.
    fixture.launchd_says(&[("a", "running"), ("c", "running"), ("d", "running")]);
    assert!(settled(session.manager.as_ref(), &units, false, false));
    assert!(!settled(session.manager.as_ref(), &units, true, false));
    let two = ["a.service", "b.service"].map(String::from).to_vec();
    let (work, done) = session.manager.split(&two, running);
    assert_eq!(vec!["b.service".to_string()], work);
    assert_eq!(vec!["a.service".to_string()], done);

    // Running but kept from the boot is not as the file wants it.
    fixture.launchd_keeps(&["a"]);
    assert!(!settled(session.manager.as_ref(), &units, false, false));
    // Out of the domain is not either.
    fixture.launchd_says(&[("c", "running"), ("d", "running")]);
    assert!(!settled(session.manager.as_ref(), &units, false, false));

    // A dry run asks nothing, and so knows nothing.
    let dry = fixture.session(true, true, false);
    fixture.launchd_says(&[("a", "running"), ("c", "running"), ("d", "running")]);
    assert!(!settled(dry.manager.as_ref(), &units, false, false));
}

/// Under launchd the wait is kept as well, and `launchctl print` says how a
/// service that did not stay up ended.
#[test]
fn under_launchd_what_did_not_stay_up_is_named_with_how_it_ended() {
    let fixture = Fixture::under(
        Flavour::Launchd,
        &service("crasher", "ros2 run demo crasher", ""),
    );
    // In the domain, and out again: it exited with status 3.
    fixture.launchd_says(&[("crasher", "exited 3")]);
    let started = ["crasher.service"].map(String::from);

    let stayed = stayed_up(
        &fixture.session(true, false, false),
        &started,
        &[],
        Duration::from_millis(20),
    )
    .unwrap();

    assert_eq!(
        vec!["print-disabled system", "print system/crasher"],
        fixture.calls()
    );
    assert_eq!(0, stayed.started);
    let error = failed(&stayed.down, &[]).unwrap_err();
    assert_eq!("1 service did not stay up", error.message());
    assert_eq!(
        Some("see what it wrote with `rbm logs crasher`"),
        error.help_text()
    );
    let output = fixture.human.text();
    assert!(
        output.contains("warning: crasher.service did not stay up: exited with status 3, failed"),
        "{output}"
    );
}

#[test]
fn under_launchd_a_dry_run_plans_the_calls_and_changes_nothing() {
    let fixture = Fixture::under(Flavour::Launchd, SERVICES);
    apply(
        &fixture.session(false, true, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();

    assert!(!fixture.unit_file("a.service").exists());
    assert!(!fixture.root.path().join("logs").exists());
    assert!(fixture.calls().is_empty());
    let launchctl = fixture.root.path().join("launchctl").display().to_string();
    let output = fixture.human.text();
    assert!(
        output.contains(&format!("Planned `{launchctl} disable system/b`")),
        "{output}"
    );
    assert!(
        output.contains(&format!(
            "Planned `{launchctl} bootstrap system {}",
            fixture.unit_file("a.service").display()
        )),
        "{output}"
    );
    assert!(output.contains("dry run: nothing was changed"), "{output}");
    // What launchd would only be asked is not planned.
    assert!(!output.contains("print"), "{output}");
}

#[test]
fn under_launchd_what_a_service_requires_is_started_before_it() {
    let fixture = Fixture::under(
        Flavour::Launchd,
        &format!(
            "{}{}{}",
            service("a", "ros2 run demo talker", "requires = [\"c\"]\n"),
            service("b", "ros2 run demo listener", ""),
            service("c", "ros2 run demo once", ""),
        ),
    );
    let bootstrap = |label: &str| {
        format!(
            "bootstrap system {}",
            fixture.unit_file(&format!("{label}.service")).display()
        )
    };

    // Written after `c`, which it requires: started after it. A service
    // named that is not among them changes nothing.
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    assert_eq!(
        vec![
            bootstrap("c").as_str(),
            bootstrap("a").as_str(),
            bootstrap("b").as_str()
        ],
        fixture
            .changes_from(0)
            .into_iter()
            .filter(|call| call.starts_with("bootstrap"))
            .collect::<Vec<_>>()
    );
}

/// A check that passes at once, counted as unhealthy from one failed run.
const CHECK_PASSES: &str = "healthcheck.interval = \"1s\"\nhealthcheck.retries = 1\nhealthcheck.test = [\"CMD-SHELL\", \"exit 0\"]\n";
/// The same, failing.
const CHECK_FAILS: &str = "healthcheck.interval = \"1s\"\nhealthcheck.retries = 1\nhealthcheck.test = [\"CMD-SHELL\", \"exit 3\"]\n";

#[test]
fn apply_waits_for_a_service_with_checks_until_it_is_healthy() {
    let fixture = Fixture::new(&service("a", "ros2 run demo talker", CHECK_PASSES));
    // Up, but not enabled for boot: brought up, so that its checks are run.
    fixture.systemd_says(&[("a.service", "active", "disabled")]);
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    let output = fixture.human.text();
    assert!(
        output.contains("Waiting for a.service to become healthy (at most 1s)")
            && output
                .contains("Finished 0 started, 1 restarted, 0 installed on demand, 0 kept running"),
        "{output}"
    );
    assert!(!output.contains("warning"), "{output}");
    // What was counted is kept for the commands that follow, where the session says.
    assert!(
        fixture.root.path().join("health/a.service.json").is_file(),
        "{}",
        fixture.root.path().display()
    );
}

#[test]
fn a_service_that_does_not_become_healthy_fails_apply_unless_nothing_is_waited_for() {
    let fixture = Fixture::new(&service("a", "ros2 run demo talker", CHECK_FAILS));
    fixture.systemd_says(&[("a.service", "active", "disabled")]);
    let error = apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap_err();
    assert_eq!("1 service did not become healthy", error.message());
    assert_eq!(
        Some("see what it wrote with `rbm logs a`"),
        error.help_text()
    );
    let output = fixture.human.text();
    for line in [
        "Waiting for a.service to become healthy (at most 1s)",
        "warning: a.service did not become healthy: the check fails: command `exit 3` exited with status 3",
        "Finished 0 started, 1 restarted, 1 did not become healthy, 0 installed on demand, 0 kept running",
    ] {
        assert!(output.contains(line), "{line}\n{output}");
    }

    // `--wait 0`: waited for like a service without checks, which is not at all.
    fixture.human.clear();
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        Some(Duration::ZERO),
        &Built::default(),
    )
    .unwrap();
    assert!(
        !fixture.human.text().contains("Waiting"),
        "{}",
        fixture.human.text()
    );
}

#[test]
fn a_service_is_started_once_what_it_requires_is_up_and_healthy() {
    let fixture = Fixture::new(&format!(
        "{}{}",
        service("a", "ros2 run demo talker", "requires = [\"c\"]\n"),
        service("c", "ros2 run demo once", CHECK_PASSES),
    ));
    fixture.systemd_says(&[
        ("a.service", "active", "disabled"),
        ("c.service", "active", "disabled"),
    ]);
    apply(
        &fixture.session(true, false, false),
        &fixture.family(),
        &fixture.units(),
        true,
        Duration::ZERO,
        None,
        &Built::default(),
    )
    .unwrap();
    // `c` is brought up, waited for, and `a` after it: not in one call.
    let enabled: Vec<String> = fixture
        .changes_from(0)
        .into_iter()
        .filter(|call| call.starts_with("enable"))
        .collect();
    assert_eq!(
        vec!["enable --now -- c.service", "enable --now -- a.service"],
        enabled
    );
    let output = fixture.human.text();
    assert!(
        output.contains("Waiting for c.service to become healthy (at most 1s)")
            && output
                .contains("Finished 0 started, 2 restarted, 0 installed on demand, 0 kept running"),
        "{output}"
    );
    assert!(
        fixture.root.path().join("health/c.service.json").is_file(),
        "the checks of c ran"
    );
}
