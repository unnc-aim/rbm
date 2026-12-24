//! `install`, `apply`, `update` and `uninstall` with the services named: one
//! service put in place, brought up, updated or taken down on its own, and
//! the rest of the workspace left as it is.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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
    // it is asking for it.
    clear(&log);
    let applied = run(&workspace, &systemctl, &["apply", "driver.service"]);
    assert!(applied.status.success(), "{}", text_of(&applied));
    assert_eq!(
        "daemon-reload\nenable --now -- driver.service\n",
        calls(&log)
    );

    // Updated by name: stopped first, then applied, and nothing else touched.
    clear(&log);
    let updated = run(&workspace, &systemctl, &["update", "driver"]);
    assert!(updated.status.success(), "{}", text_of(&updated));
    assert_eq!(
        "stop -- driver.service\ndaemon-reload\nenable --now -- driver.service\n",
        calls(&log)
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

    // Without a name it is kept, as the file asks.
    let kept = run(&workspace, &systemctl, &["uninstall", "--force"]);
    assert!(kept.status.success(), "{}", text_of(&kept));
    assert!(units.join("bridge.service").is_file(), "{}", text_of(&kept));
    assert!(
        stderr(&kept).contains("keeping bridge.service (stop = \"manual\")"),
        "{}",
        text_of(&kept)
    );
    assert_eq!(
        "disable --now -- base.service driver.service",
        calls(&log)
            .lines()
            .find(|line| line.starts_with("disable"))
            .unwrap_or_default()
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
