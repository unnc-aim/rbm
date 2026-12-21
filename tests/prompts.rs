//! A question asked on a real terminal: rbm runs under a pseudo-terminal and
//! gets the same keys a person would press.

mod support;

use std::path::{Path, PathBuf};

use support::{DOWN, ENTER, on_a_terminal, which};

/// A workspace whose submodule gives `rbm uninstall` something to ask about.
fn workspace() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("ws");
    let submodule = workspace.join("sub");
    std::fs::create_dir_all(&submodule).unwrap();
    std::fs::write(
        workspace.join("rbm.toml"),
        format!(
            "submodules = [\"sub\"]\n\n[systemd]\nunit_dir = \"{}\"\n\n[[service]]\nname = \"a\"\ncommand = \"a\"\n",
            temp.path().join("units").display()
        ),
    )
    .unwrap();
    std::fs::write(
        submodule.join("rbm.toml"),
        "[[service]]\nname = \"b\"\ncommand = \"b\"\n",
    )
    .unwrap();

    // A systemctl that only writes down what it was asked.
    let log = temp.path().join("systemctl.log");
    support::fake_systemctl(temp.path(), &log);
    (temp, workspace, log)
}

/// What `systemctl` was first asked: what was taken down.
fn disabled(log: &Path) -> String {
    let calls = std::fs::read_to_string(log).unwrap();
    calls
        .lines()
        .find(|line| line.starts_with("disable"))
        .map_or_else(String::new, |line| format!("{line}\n"))
}

#[test]
fn a_question_on_a_terminal_is_answered_with_the_arrow_keys() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (temp, workspace, log) = workspace();
    let systemctl = temp.path().join("systemctl").display().to_string();
    let variables = [("RBM_SYSTEMCTL", systemctl.as_str())];
    let question = Some("Uninstall their services as well?");

    // Enter takes the default, which here is yes: the submodule goes too.
    let shown = on_a_terminal(&workspace, &variables, &["uninstall"], question, ENTER);
    assert!(
        shown.contains("Uninstall their services as well? yes"),
        "terminal showed: {shown:?}"
    );
    assert_eq!("disable --now -- a.service b.service\n", disabled(&log));

    // Down and Enter picks no: only what the workspace declares itself.
    std::fs::write(&log, "").unwrap();
    let shown = on_a_terminal(
        &workspace,
        &variables,
        &["uninstall"],
        question,
        &[DOWN, ENTER].concat(),
    );
    assert!(
        shown.contains("Uninstall their services as well? no"),
        "terminal showed: {shown:?}"
    );
    assert_eq!("disable --now -- a.service\n", disabled(&log));
}
