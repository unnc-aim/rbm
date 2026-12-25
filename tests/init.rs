//! `rbm init`: creating `rbm.toml` from what the machine has, and inside a
//! workspace already.

use std::path::Path;
use std::process::{Command, Output};

fn rbm() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rbm"));
    // What the shell of this test may name to be asked a password with: a
    // command that needs no root must not reach it.
    command.env_remove("SUDO_ASKPASS");
    command
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A directory with nothing of rbm's in it or above it: the temporary
/// directory of the test, which no `rbm.toml` sits above.
fn fresh() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// A file as `rbm init` writes it names no account and no shell: the
/// commented examples may, and the services run as whoever deploys the file,
/// in the shell of that user.
fn names_no_account_nor_shell(text: &str) {
    for key in ["user = ", "group = ", "home = ", "shell = "] {
        assert!(
            text.lines().all(|line| !line.starts_with(key)),
            "{key}\n{text}"
        );
    }
}

#[test]
fn init_writes_a_file_that_names_no_account_nor_shell() {
    let root = fresh();
    let output = rbm()
        .args(["init"])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(stderr(&output).contains("Created"), "{:?}", stderr(&output));

    let text = std::fs::read_to_string(root.path().join("rbm.toml")).unwrap();
    names_no_account_nor_shell(&text);
    // ROS 2 Jazzy as the packages install it, when it is there.
    if Path::new("/opt/ros/jazzy/setup.bash").is_file() {
        assert!(
            text.contains(
                "source_scripts = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]"
            ),
            "{text}"
        );
    }
    // The file is one rbm works with right away.
    let status = rbm()
        .args(["status"])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(status.status.success(), "{}", stderr(&status));
    assert_eq!("No services found\n", stdout(&status));
}

#[test]
fn init_minimal_writes_a_short_file() {
    let root = fresh();
    let output = rbm()
        .args(["init", "--minimal"])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    // The sections filled in as the full file has them, around a few lines:
    // none of the notes, and one example of a service.
    let text = std::fs::read_to_string(root.path().join("rbm.toml")).unwrap();
    names_no_account_nor_shell(&text);
    assert!(!text.contains("# Notes:"), "{text}");
    assert!(text.contains("# name = \"bringup\""), "{text}");
    assert!(text.contains("[default]\n"), "{text}");
    // It is one rbm works with right away.
    let status = rbm()
        .args(["status"])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(status.status.success(), "{}", stderr(&status));
    assert_eq!("No services found\n", stdout(&status));
}

/// The hints name a command without `sudo`: one that needs root asks for the
/// password itself.
#[test]
fn the_hints_need_no_sudo_in_front() {
    let root = fresh();
    let output = rbm()
        .args(["init"])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("add services with `rbm add`, then start them with `rbm apply`"),
        "{}",
        stderr(&output)
    );

    let other = fresh();
    let output = rbm()
        .args(["init", "--minimal"])
        .current_dir(other.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    for file in [root.path().join("rbm.toml"), other.path().join("rbm.toml")] {
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("#   rbm apply"), "{text}");
        assert!(!text.contains("sudo rbm"), "{text}");
    }
}

#[test]
fn an_existing_file_is_only_written_again_with_force() {
    let root = fresh();
    rbm()
        .args(["init"])
        .current_dir(root.path())
        .output()
        .unwrap();
    std::fs::write(root.path().join("rbm.toml"), "# mine\n").unwrap();

    let refused = rbm()
        .args(["init"])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert_eq!(Some(101), refused.status.code());
    assert!(
        stderr(&refused).contains("already exists"),
        "{}",
        stderr(&refused)
    );
    assert!(
        stderr(&refused).contains("help: edit it, or rerun with `--force`"),
        "{}",
        stderr(&refused)
    );
    assert_eq!(
        "# mine\n",
        std::fs::read_to_string(root.path().join("rbm.toml")).unwrap()
    );

    // A dry run plans, and leaves the file alone.
    let planned = rbm()
        .args(["init", "--force", "--dry-run"])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(stderr(&planned).contains("Planned"), "{}", stderr(&planned));
    assert_eq!(
        "# mine\n",
        std::fs::read_to_string(root.path().join("rbm.toml")).unwrap()
    );

    let forced = rbm()
        .args(["init", "--force"])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(forced.status.success(), "{}", stderr(&forced));
    assert!(
        std::fs::read_to_string(root.path().join("rbm.toml"))
            .unwrap()
            .contains("[default]")
    );
}

#[test]
fn a_file_inside_a_workspace_joins_it() {
    let root = fresh();
    std::fs::create_dir_all(root.path().join("robot/perception/src")).unwrap();
    std::fs::write(
        root.path().join("robot/rbm.toml"),
        "# The robot\n\n[default]\nuser = \"ros\"\n",
    )
    .unwrap();

    // In a subdirectory of a workspace: the file is written right there, as
    // a workspace of its own, and registered in the one above; `--force`
    // answers that question with yes.
    let output = rbm()
        .args(["init", "--force"])
        .current_dir(root.path().join("robot/perception/src"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stderr(&output).contains("Created"), "{}", stderr(&output));
    assert!(root.path().join("robot/perception/src/rbm.toml").is_file());
    assert_eq!(
        "# The robot\n\n# Directories below this one that have an rbm.toml of their own, at any depth;\n\
         # commands here cover them too.\nsubmodules = [\"perception/src\"]\n\n[default]\nuser = \"ros\"\n",
        std::fs::read_to_string(root.path().join("robot/rbm.toml")).unwrap()
    );
    assert!(
        stderr(&output).contains("Registered perception/src in"),
        "{}",
        stderr(&output)
    );

    // From above, the new workspace belongs to the tree; from below, it is
    // the one commands work on.
    let found = rbm()
        .args(["--verbose", "status"])
        .current_dir(root.path().join("robot/perception/src"))
        .output()
        .unwrap();
    assert!(
        stderr(&found).contains(&format!(
            "Using {}",
            root.path().join("robot/perception/src/rbm.toml").display()
        )),
        "{}",
        stderr(&found)
    );
}

#[test]
fn a_file_two_levels_down_is_registered_by_its_path() {
    let root = fresh();
    std::fs::create_dir_all(root.path().join("robot/src/driver_ws/src")).unwrap();
    std::fs::write(
        root.path().join("robot/rbm.toml"),
        "[[services]]\nname = \"bringup\"\ncommand = \"a\"\n",
    )
    .unwrap();

    let output = rbm()
        .args(["init", "--force"])
        .current_dir(root.path().join("robot/src/driver_ws"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("Registered src/driver_ws in"),
        "{}",
        stderr(&output)
    );
    assert!(
        std::fs::read_to_string(root.path().join("robot/rbm.toml"))
            .unwrap()
            .contains("submodules = [\"src/driver_ws\"]")
    );
    std::fs::write(
        root.path().join("robot/src/driver_ws/rbm.toml"),
        "[[services]]\nname = \"driver\"\ncommand = \"ros2 run driver driver_node\"\n",
    )
    .unwrap();

    // From the top: both. From a directory of the submodule: its own first,
    // then the file above.
    let top = rbm()
        .args(["list"])
        .current_dir(root.path().join("robot"))
        .output()
        .unwrap();
    assert_eq!("bringup.service\ndriver.service\n", stdout(&top));
    let inside = rbm()
        .args(["list"])
        .current_dir(root.path().join("robot/src/driver_ws/src"))
        .output()
        .unwrap();
    assert_eq!(
        concat!(
            "driver.service\n--------------------------------------------------------\n",
            "bringup.service\n"
        ),
        stdout(&inside)
    );
    // Completing a service name reaches the submodule from the top too.
    let offered = Command::new(env!("CARGO_BIN_EXE_rbm"))
        .args(["--", "rbm", "start", "dri"])
        .env("RBM_COMPLETE", "bash")
        .current_dir(root.path().join("robot"))
        .output()
        .unwrap();
    assert_eq!("driver", stdout(&offered));
}

#[test]
fn user_and_global_name_their_own_files() {
    let root = fresh();
    let home = root.path().join("home");
    std::fs::create_dir_all(&home).unwrap();

    let user = rbm()
        .args(["init", "--user", "--dry-run"])
        .env("HOME", &home)
        .current_dir(&home)
        .output()
        .unwrap();
    assert!(user.status.success(), "{}", stderr(&user));
    assert!(
        stderr(&user).contains(&home.join("rbm.toml").display().to_string()),
        "{}",
        stderr(&user)
    );
    assert!(!home.join("rbm.toml").exists());

    // Written for real, it is the one `--user` works on from anywhere.
    rbm()
        .args(["init", "--user"])
        .env("HOME", &home)
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(home.join("rbm.toml").is_file());
    let listed = rbm()
        .args(["--user", "list"])
        .env("HOME", &home)
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(listed.status.success(), "{}", stderr(&listed));

    // `/etc/rbm/rbm.toml` is root's to write.
    if !is_root() {
        let global = rbm()
            .args(["init", "--global", "--dry-run"])
            .env("HOME", &home)
            .current_dir(&home)
            .output()
            .unwrap();
        assert!(global.status.success(), "{}", stderr(&global));
        let global = rbm()
            .args(["init", "--global"])
            .env("HOME", &home)
            .current_dir(&home)
            .output()
            .unwrap();
        assert_eq!(Some(101), global.status.code());
        assert!(
            stderr(&global).contains("rerun it with sudo"),
            "{}",
            stderr(&global)
        );
    }
}

fn is_root() -> bool {
    uzers::get_effective_uid() == 0
}

#[test]
fn a_config_that_is_broken_says_where() {
    let root = fresh();
    std::fs::write(
        root.path().join("rbm.toml"),
        "[[services]]\nname = \"a\"\ncommand = \"a\"\nstart = \"hand\"\n",
    )
    .unwrap();
    let output = rbm()
        .args(["list"])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert_eq!(Some(101), output.status.code());
    let text = stderr(&output);
    assert!(
        text.contains("rbm.toml:4:9: unknown variant `hand`, expected `auto` or `manual`",),
        "{text}"
    );
    assert!(text.contains("4 | start = \"hand\""), "{text}");
    assert!(text.contains("^^^^^^"), "{text}");
}

#[test]
fn an_unknown_key_is_pointed_at_and_not_at_a_comment_naming_it() {
    let root = fresh();
    std::fs::write(
        root.path().join("rbm.toml"),
        "# Services as systemd units, turned from ros2_services.yaml.\n\n\
         [[services]]\nname = \"a\"\ncommand = \"a\"\n\n\
         [[service]]\nname = \"b\"\ncommand = \"b\"\n",
    )
    .unwrap();
    let output = rbm()
        .args(["list"])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert_eq!(Some(101), output.status.code());
    let text = stderr(&output);
    assert!(
        text.contains("rbm.toml:7:3: unknown field `service`"),
        "{text}"
    );
    assert!(text.contains("7 | [[service]]"), "{text}");
    assert!(text.contains("  |   ^^^^^^^"), "{text}");
}
