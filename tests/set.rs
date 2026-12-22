//! `rbm set`: the ROS DDS environment written into the startup files of the
//! user, or planned for `/etc`.

mod support;

use std::path::Path;
use std::process::{Command, Output};

fn home() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join(".bashrc"), "# my bashrc\n").unwrap();
    temp
}

/// `rbm set` with the home directory of the test as its home.
fn set(home: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rbm"))
        .args(arguments)
        .env("HOME", home)
        .current_dir(home)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

const BLOCK: &str =
    "# >>> rbm ROS environment >>>\nexport ROS_DOMAIN_ID=42\n# <<< rbm ROS environment <<<\n";

fn is_root() -> bool {
    uzers::get_effective_uid() == 0
}

#[test]
fn a_variable_goes_into_a_block_of_rbm_s_in_the_startup_files() {
    let home = home();
    let output = set(home.path(), &["set", "--domain-id", "42"]);
    assert!(output.status.success(), "{}", text(&output));

    assert_eq!(
        format!("# my bashrc\n\n{BLOCK}"),
        read(&home.path().join(".bashrc"))
    );
    // bash reads one login file: .profile here, as there is no .bash_profile.
    assert_eq!(BLOCK, read(&home.path().join(".profile")));
    // zsh's file is written when zsh is installed, and not otherwise.
    let zshrc = read(&home.path().join(".zshrc"));
    if support::which("zsh").is_some() {
        assert_eq!(BLOCK, zshrc);
    } else {
        assert!(zshrc.is_empty(), "{zshrc}");
    }
    // fish spells it its own way.
    if support::which("fish").is_some() {
        assert_eq!(
            "# >>> rbm ROS environment >>>\nset -gx ROS_DOMAIN_ID 42\n# <<< rbm ROS environment <<<\n",
            read(&home.path().join(".config/fish/config.fish"))
        );
    }
    assert!(text(&output).contains("open a new terminal for the change to take effect"));
}

#[test]
fn an_assignment_the_file_already_has_is_changed_where_it_is() {
    let home = home();
    std::fs::write(
        home.path().join(".bashrc"),
        "# my bashrc\nexport ROS_DOMAIN_ID=0\nexport EDITOR=vim\n",
    )
    .unwrap();
    let output = set(
        home.path(),
        &["set", "--domain-id", "7", "--rmw", "fastrtps"],
    );

    assert!(output.status.success(), "{}", text(&output));
    // The short name of the middleware became what ROS reads.
    assert_eq!(
        "# my bashrc\nexport ROS_DOMAIN_ID=7\nexport EDITOR=vim\n\n\
         # >>> rbm ROS environment >>>\nexport RMW_IMPLEMENTATION=rmw_fastrtps_cpp\n\
         # <<< rbm ROS environment <<<\n",
        read(&home.path().join(".bashrc"))
    );

    // Running the same again changes nothing.
    let again = set(
        home.path(),
        &["set", "--domain-id", "7", "--rmw", "fastrtps"],
    );
    assert!(
        text(&again).contains("every file already has these values"),
        "{}",
        text(&again)
    );
}

#[test]
fn nothing_given_takes_the_defaults_and_a_dry_run_writes_nothing() {
    let home = home();

    // A dry run plans and leaves every file alone.
    let planned = set(home.path(), &["set", "--domain-id", "42", "--dry-run"]);
    assert!(planned.status.success());
    let shown = text(&planned);
    assert!(shown.contains("Planned"), "{shown}");
    assert!(shown.contains("add: export ROS_DOMAIN_ID=42"), "{shown}");
    assert_eq!("# my bashrc\n", read(&home.path().join(".bashrc")));
    assert!(!home.path().join(".profile").exists());

    // No flag: the three defaults, confirmed with nobody there to answer.
    let defaults = set(home.path(), &["set"]);
    assert!(defaults.status.success());
    assert!(
        text(&defaults).contains("Their defaults will be written:"),
        "{}",
        text(&defaults)
    );
    let bashrc = read(&home.path().join(".bashrc"));
    for line in [
        "export ROS_DOMAIN_ID=0",
        "export RMW_IMPLEMENTATION=rmw_cyclonedds_cpp",
        "export ROS_LOCALHOST_ONLY=1",
    ] {
        assert!(bashrc.contains(&format!("{line}\n")), "{bashrc}");
    }
}

#[test]
fn a_value_that_makes_no_sense_is_refused_before_anything_is_written() {
    let home = home();
    let refused = set(home.path(), &["set", "--domain-id", "300"]);
    assert_eq!(Some(101), refused.status.code());
    assert!(
        text(&refused).contains("a number from 0 to 232"),
        "{}",
        text(&refused)
    );
    assert_eq!("# my bashrc\n", read(&home.path().join(".bashrc")));

    let refused = set(home.path(), &["set", "--rmw", "zenoh"]);
    assert_eq!(Some(101), refused.status.code());
    assert!(
        text(&refused).contains("use one of: cyclonedds, fastrtps"),
        "{}",
        text(&refused)
    );
}

#[test]
fn global_names_the_files_of_the_machine() {
    let home = home();
    let planned = set(
        home.path(),
        &["set", "--global", "--domain-id", "42", "--dry-run"],
    );
    assert!(planned.status.success());
    let shown = text(&planned);
    assert!(shown.contains("/etc/profile"), "{shown}");
    // /etc/environment is not a shell script: no `export` there.
    assert!(shown.contains("add: ROS_DOMAIN_ID=42"), "{shown}");
    if !is_root() {
        let refused = set(home.path(), &["set", "--global", "--domain-id", "42"]);
        assert_eq!(Some(101), refused.status.code());
        assert!(
            text(&refused).contains("rerun it with sudo"),
            "{}",
            text(&refused)
        );
    }
}

#[test]
fn a_bash_profile_keeps_bash_from_reading_profile_so_that_is_the_file() {
    let home = home();
    std::fs::write(home.path().join(".bash_profile"), "# login\n").unwrap();
    let output = set(home.path(), &["set", "--domain-id", "42"]);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        format!("# login\n\n{BLOCK}"),
        read(&home.path().join(".bash_profile"))
    );
    assert!(
        !home.path().join(".profile").exists(),
        "useless next to .bash_profile"
    );
}

#[test]
fn the_completion_is_set_by_set_and_takes_no_option_of_it() {
    let home = home();

    // Without a command of its own it is not one.
    let bare = set(home.path(), &["set", "completion"]);
    assert_eq!(Some(2), bare.status.code());

    // The completion has options of its own: those of `rbm set` are refused
    // rather than ignored.
    for arguments in [
        &["set", "--domain-id", "1", "completion", "generate", "bash"][..],
        &["set", "--global", "completion", "install", "--user"][..],
        &["set", "--dry-run", "completion", "uninstall", "--user"][..],
    ] {
        let refused = set(home.path(), arguments);
        assert_eq!(Some(101), refused.status.code(), "{arguments:?}");
        assert!(
            text(&refused).contains("`rbm set completion` takes no option of `rbm set`"),
            "{}",
            text(&refused)
        );
    }

    // By itself it prints the script of a shell, and writes nothing here.
    let script = set(home.path(), &["set", "completion", "generate", "bash"]);
    assert!(script.status.success(), "{}", text(&script));
    assert!(
        String::from_utf8_lossy(&script.stdout).contains("RBM_COMPLETE"),
        "{}",
        text(&script)
    );
    assert_eq!("# my bashrc\n", read(&home.path().join(".bashrc")));
}
