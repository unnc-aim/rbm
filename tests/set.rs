//! `rbm set`: the ROS DDS environment written into the startup files of the
//! user, or planned for `/etc`.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

fn home() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join(".bashrc"), "# my bashrc\n").unwrap();
    temp
}

/// `rbm set` with the home directory of the test as its home.
fn set(home: &Path, arguments: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rbm"));
    command
        .args(arguments)
        .env("HOME", home)
        // The fish file follows XDG_CONFIG_HOME: kept inside the home of the test, whatever the machine sets.
        .env_remove("XDG_CONFIG_HOME")
        // What the shell of this test may name to be asked a password with:
        // a command that needs no root must not reach it.
        .env_remove("SUDO_ASKPASS")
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
    let output = set(home.path(), &["set", "ros2", "--domain-id", "42"]);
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
fn the_variables_of_fish_follow_its_config_directory() {
    let home = home();
    let xdg = home.path().join("xdg");
    // fish reads $XDG_CONFIG_HOME/fish/config.fish then, and nothing under ~/.config.
    let output = Command::new(env!("CARGO_BIN_EXE_rbm"))
        .args(["set", "ros2", "--domain-id", "42"])
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", &xdg)
        .env_remove("SUDO_ASKPASS")
        .current_dir(home.path())
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output));
    if support::which("fish").is_some() {
        assert_eq!(
            "# >>> rbm ROS environment >>>\nset -gx ROS_DOMAIN_ID 42\n# <<< rbm ROS environment <<<\n",
            read(&xdg.join("fish/config.fish"))
        );
        assert!(!home.path().join(".config/fish/config.fish").exists());
    } else {
        assert!(!xdg.join("fish/config.fish").exists());
    }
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
        &["set", "ros2", "--domain-id", "7", "--rmw", "fastrtps"],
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
        &["set", "ros2", "--domain-id", "7", "--rmw", "fastrtps"],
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
    let planned = set(
        home.path(),
        &["set", "ros2", "--domain-id", "42", "--dry-run"],
    );
    assert!(planned.status.success());
    let shown = text(&planned);
    assert!(shown.contains("Planned"), "{shown}");
    assert!(shown.contains("add: export ROS_DOMAIN_ID=42"), "{shown}");
    assert_eq!("# my bashrc\n", read(&home.path().join(".bashrc")));
    assert!(!home.path().join(".profile").exists());

    // No flag: the three defaults, confirmed with nobody there to answer.
    let defaults = set(home.path(), &["set", "ros2"]);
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
    let refused = set(home.path(), &["set", "ros2", "--domain-id", "300"]);
    assert_eq!(Some(101), refused.status.code());
    assert!(
        text(&refused).contains("a number from 0 to 232"),
        "{}",
        text(&refused)
    );
    assert_eq!("# my bashrc\n", read(&home.path().join(".bashrc")));

    let refused = set(home.path(), &["set", "ros2", "--rmw", "zenoh"]);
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
        &["set", "ros2", "--global", "--domain-id", "42", "--dry-run"],
    );
    assert!(planned.status.success());
    let shown = text(&planned);
    assert!(shown.contains("/etc/profile"), "{shown}");
    // /etc/environment is not a shell script: no `export` there.
    assert!(shown.contains("add: ROS_DOMAIN_ID=42"), "{shown}");
    if !is_root() {
        let refused = set(
            home.path(),
            &["set", "ros2", "--global", "--domain-id", "42"],
        );
        assert_eq!(Some(101), refused.status.code());
        assert!(
            text(&refused).contains("rerun it with sudo"),
            "{}",
            text(&refused)
        );
    }
}

#[test]
fn a_startup_file_only_root_may_write_is_written_as_root() {
    if is_root() {
        // Root may write anywhere, and asks nobody.
        return;
    }
    let home = home();
    let file = home.path().join(".bashrc");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
    let refused = set(home.path(), &["set", "ros2", "--domain-id", "42"]);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    // From a script, where nobody could answer: said before anything is
    // written, and the file is as it was.
    assert_eq!(Some(101), refused.status.code(), "{}", text(&refused));
    assert!(
        text(&refused).contains(&format!("error: writing {} needs root", file.display()))
            && text(&refused).contains("rerun it with sudo"),
        "{}",
        text(&refused)
    );
    assert_eq!("# my bashrc\n", read(&file));
}

#[test]
fn a_bash_profile_keeps_bash_from_reading_profile_so_that_is_the_file() {
    let home = home();
    std::fs::write(home.path().join(".bash_profile"), "# login\n").unwrap();
    let output = set(home.path(), &["set", "ros2", "--domain-id", "42"]);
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

    // An option of a subcommand, given before its name, is refused with a
    // tip that says where it goes.
    let refused = set(
        home.path(),
        &["set", "--domain-id", "1", "completion", "generate", "bash"],
    );
    assert_eq!(Some(2), refused.status.code(), "{}", text(&refused));
    assert!(
        text(&refused).contains(
            "tip: `--domain-id` is an option of `rbm set ros2`, and goes after the name of the subcommand"
        ),
        "{}",
        text(&refused)
    );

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

/// `rbm set colcon` with the home directory of the test as its home, and
/// colcon set to read its defaults from where a user with nothing set has
/// them.
fn set_colcon(home: &Path, arguments: &[&str]) -> Output {
    colcon(home, &[], arguments)
}

/// `set_colcon`, in a shell that has the given variables on top.
fn colcon(home: &Path, environment: &[(&str, &str)], arguments: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rbm"));
    command
        .args(arguments)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("COLCON_HOME")
        .env_remove("COLCON_DEFAULTS_FILE")
        .current_dir(home)
        .stdin(std::process::Stdio::null());
    for (key, value) in environment {
        command.env(key, value);
    }
    command.output().unwrap()
}

#[test]
fn colcon_defaults_go_into_the_one_file_colcon_reads() {
    let home = home();
    let file = home.path().join(".colcon/defaults.yaml");

    // Nothing set is said so, and the file is not made by looking.
    let shown = set_colcon(home.path(), &["set", "colcon"]);
    assert!(shown.status.success(), "{}", text(&shown));
    assert_eq!(
        format!("no defaults for colcon build in {}\n", file.display()),
        String::from_utf8_lossy(&shown.stdout)
    );
    assert!(!file.exists());

    // The options are written as colcon reads them: under `build`, without
    // their dashes.
    let set = set_colcon(
        home.path(),
        &[
            "set",
            "colcon",
            "--symlink-install",
            "--executor",
            "sequential",
            "--parallel-workers",
            "4",
            "--event-handlers",
            "console_direct+",
            "console_cohesion-",
            "--cmake-args",
            "-DA=1 -DB=2",
            "--cmake-target",
            "install",
            "--option",
            "cmake-clean-cache",
            "on",
        ],
    );
    assert!(set.status.success(), "{}", text(&set));
    assert_eq!(
        "build:\n  symlink-install: true\n  executor: sequential\n  parallel-workers: 4\n  event-handlers: [console_direct+, console_cohesion-]\n  \
         cmake-args: [-DA=1, -DB=2]\n  cmake-target: install\n  cmake-clean-cache: true\n",
        read(&file)
    );

    // Shown again, as the options are on a command line.
    let shown = set_colcon(home.path(), &["set", "colcon"]);
    assert_eq!(
        format!(
            "{}\n  --symlink-install\n  --executor sequential\n  \
             --parallel-workers 4\n  --event-handlers console_direct+ console_cohesion-\n  \
             --cmake-args -DA=1 -DB=2\n  --cmake-target install\n  --option cmake-clean-cache on\n",
            file.display()
        ),
        String::from_utf8_lossy(&shown.stdout)
    );

    // Off takes an option out of the file; what is there already is said to be.
    let off = set_colcon(
        home.path(),
        &[
            "set",
            "colcon",
            "--symlink-install",
            "off",
            "--cmake-args",
            "off",
            "--event-handlers",
            "off",
            "--option",
            "cmake-clean-cache",
            "off",
        ],
    );
    assert!(off.status.success(), "{}", text(&off));
    assert_eq!(
        "build:\n  executor: sequential\n  parallel-workers: 4\n  cmake-target: install\n",
        read(&file)
    );
    let again = set_colcon(
        home.path(),
        &[
            "set",
            "colcon",
            "--executor",
            "sequential",
            "--cmake-target",
            "install",
        ],
    );
    assert!(
        text(&again).contains("already has these defaults"),
        "{}",
        text(&again)
    );
    // The last option taken out, the block goes with it.
    set_colcon(
        home.path(),
        &[
            "set",
            "colcon",
            "--executor",
            "off",
            "--parallel-workers",
            "off",
            "--cmake-target",
            "off",
        ],
    );
    assert!(!read(&file).contains("build"), "{}", read(&file));
}

#[test]
fn a_defaults_file_of_colcon_keeps_what_is_its_own() {
    let home = home();
    let file = home.path().join(".colcon/defaults.yaml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        "# my defaults\ntest:\n  packages-select: [a]  # only a\n\nbuild:\n  \
         symlink-install: true   # changed by hand\n  cmake-args:\n    - -DX=1\n    - -DY=1\n\n\
         # more to come\n",
    )
    .unwrap();

    // Changed on their lines, new ones after the block; the rest stays.
    let set = set_colcon(
        home.path(),
        &["set", "colcon", "--merge-install", "--cmake-args", "-DX=2"],
    );
    assert!(set.status.success(), "{}", text(&set));
    assert_eq!(
        "# my defaults\ntest:\n  packages-select: [a]  # only a\n\nbuild:\n  \
         symlink-install: true   # changed by hand\n  cmake-args: [-DX=2]\n  \
         merge-install: true\n\n# more to come\n",
        read(&file)
    );

    // A dry run plans and leaves the file as it is.
    let planned = set_colcon(
        home.path(),
        &["set", "colcon", "-d", "--symlink-install", "off"],
    );
    assert!(planned.status.success());
    let shown = text(&planned);
    assert!(shown.contains("Planned"), "{shown}");
    assert!(shown.contains("unset: --symlink-install"), "{shown}");
    assert!(read(&file).contains("symlink-install: true"), "{shown}");
}

#[test]
fn the_file_colcon_reads_is_named_by_the_shell() {
    let home = home();

    // COLCON_HOME names the directory, as it does for colcon.
    let other = home.path().join("elsewhere/defaults.yaml");
    assert!(
        colcon(
            home.path(),
            &[("COLCON_HOME", other.parent().unwrap().to_str().unwrap())],
            &["set", "colcon", "--merge-install"]
        )
        .status
        .success()
    );
    assert_eq!("build:\n  merge-install: true\n", read(&other));

    // COLCON_DEFAULTS_FILE names the file, and wins over the other.
    let named = home.path().join("mine.yaml");
    assert!(
        colcon(
            home.path(),
            &[
                ("COLCON_HOME", other.parent().unwrap().to_str().unwrap()),
                ("COLCON_DEFAULTS_FILE", named.to_str().unwrap()),
            ],
            &["set", "colcon", "--symlink-install"]
        )
        .status
        .success()
    );
    assert_eq!("build:\n  symlink-install: true\n", read(&named));
    // The one under COLCON_HOME is left alone, and so is the home directory.
    assert_eq!("build:\n  merge-install: true\n", read(&other));
    assert!(!home.path().join(".colcon").exists());
}

#[test]
fn a_file_colcon_cannot_read_is_refused_before_anything_is_written() {
    let home = home();
    let file = home.path().join(".colcon/defaults.yaml");

    // Not a mapping of verbs, which colcon skips.
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "- a\n- b\n").unwrap();
    let refused = set_colcon(home.path(), &["set", "colcon", "--symlink-install"]);
    assert_eq!(Some(101), refused.status.code());
    assert!(
        text(&refused)
            .contains("cannot be read as the defaults of colcon: it is not a mapping of verbs"),
        "{}",
        text(&refused)
    );
    assert_eq!("- a\n- b\n", read(&file));

    // Not YAML at all.
    std::fs::write(&file, "build: [unclosed\n").unwrap();
    let shown = set_colcon(home.path(), &["set", "colcon"]);
    assert_eq!(Some(101), shown.status.code());
    assert!(
        text(&shown).contains("unclosed bracket"),
        "{}",
        text(&shown)
    );
    assert_eq!("build: [unclosed\n", read(&file));

    // A value that makes no sense to colcon.
    std::fs::remove_file(&file).unwrap();
    for (arguments, told) in [
        (
            &["set", "colcon", "--parallel-workers", "many"][..],
            "a whole number, or off",
        ),
        (
            &["set", "colcon", "--cmake-args", "-DA=\"unclosed"][..],
            "a quote is not closed",
        ),
        (
            &["set", "colcon", "--option", "no-such-option", "on"][..],
            "not an option of `colcon build`",
        ),
        (
            &["set", "colcon", "--option", "cmake-clean-cache", "maybe"][..],
            "is not on or off",
        ),
        (
            &["set", "colcon", "--event-handlers", "console_std+"][..],
            "is not an event handler of colcon",
        ),
    ] {
        let refused = set_colcon(home.path(), arguments);
        assert_eq!(Some(101), refused.status.code(), "{arguments:?}");
        assert!(text(&refused).contains(told), "{}", text(&refused));
    }
    assert!(!file.exists());
}

#[test]
fn the_defaults_of_the_machine_are_root_s_to_write() {
    let home = home();

    // A shell that reads the file of the machine is told to write it as such.
    let refused = colcon(
        home.path(),
        &[("COLCON_DEFAULTS_FILE", "/etc/colcon/defaults.yaml")],
        &["set", "colcon", "--symlink-install"],
    );
    assert_eq!(Some(101), refused.status.code());
    let shown = text(&refused);
    assert!(
        shown.contains(
            "this shell reads the defaults of the machine from /etc/colcon/defaults.yaml"
        ),
        "{shown}"
    );
    assert!(shown.contains("run `rbm set colcon --global`"), "{shown}");

    // The options of `rbm set` go before the subcommand as well: this is
    // `rbm set colcon --global --symlink-install --dry-run`.
    let before = set_colcon(
        home.path(),
        &[
            "set",
            "--global",
            "--dry-run",
            "colcon",
            "--symlink-install",
        ],
    );
    assert!(before.status.success(), "{}", text(&before));
    assert!(
        text(&before).contains("Planned /etc/colcon/defaults.yaml"),
        "{}",
        text(&before)
    );

    // A dry run plans the file under /etc, and the shells pointed at it.
    let planned = set_colcon(
        home.path(),
        &[
            "set",
            "colcon",
            "--global",
            "--symlink-install",
            "--dry-run",
        ],
    );
    assert!(planned.status.success());
    let shown = text(&planned);
    assert!(
        shown.contains("Planned /etc/colcon/defaults.yaml"),
        "{shown}"
    );
    assert!(
        shown.contains("add: export COLCON_DEFAULTS_FILE=/etc/colcon/defaults.yaml"),
        "{shown}"
    );
    assert!(
        shown.contains("add: COLCON_DEFAULTS_FILE=/etc/colcon/defaults.yaml"),
        "{shown}"
    );
    if !is_root() {
        for arguments in [
            &["set", "colcon", "--global", "--symlink-install"][..],
            &["set", "--global", "colcon", "--symlink-install"][..],
        ] {
            let refused = set_colcon(home.path(), arguments);
            assert_eq!(Some(101), refused.status.code(), "{arguments:?}");
            assert!(
                text(&refused).contains("rerun it with sudo"),
                "{}",
                text(&refused)
            );
        }
    }
}

/// A workspace with one package in it, for `rbm set catkin`.
fn workspace() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let package = temp.path().join("src/demo");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("package.xml"),
        "<package><name>demo</name></package>\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("rbm.toml"),
        "[[services]]\nname = \"talker\"\ncommand = \"rosrun demo talker\"\n",
    )
    .unwrap();
    temp
}

/// `rbm set catkin` from `directory`, with the home directory of `directory`.
fn catkin(directory: &Path, arguments: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rbm"));
    command
        .args(arguments)
        .env("HOME", directory)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("SUDO_ASKPASS")
        .current_dir(directory)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

/// What catkin writes into a file of its own, with nothing set.
const CATKIN_DEFAULTS: &str = "authors: []\nblacklist: []\nbuild_space: build\ncatkin_make_args: \
     []\ncmake_args: []\ndevel_layout: linked\ndevel_space: devel\nextend_path: null\nextends: \
     null\ninstall: false\ninstall_space: install\nisolate_install: false\njobs_args: \
     []\nlicenses:\n- TODO\nlog_space: logs\nmaintainers: []\nmake_args: []\nsource_space: \
     src\nuse_env_cache: false\nuse_internal_make_jobserver: true\nwhitelist: []\n";

#[test]
fn the_configuration_of_catkin_is_written_into_its_workspace() {
    let root = workspace();
    let file = root
        .path()
        .join(".catkin_tools/profiles/default/config.yaml");

    // Nothing set is said so, and nothing is made by looking.
    let shown = catkin(root.path(), &["set", "catkin"]);
    assert!(shown.status.success(), "{}", text(&shown));
    assert_eq!(
        format!("no configuration of catkin in {}\n", root.path().display()),
        String::from_utf8_lossy(&shown.stdout)
    );
    assert!(!root.path().join(".catkin_tools").exists());

    // As catkin keeps it: every key it has a word for, in its order.
    let set = catkin(
        root.path(),
        &[
            "set",
            "catkin",
            "--install",
            "--jobs",
            "4",
            "--cmake-args",
            "-DCMAKE_BUILD_TYPE=Release",
            "--buildlist",
            "demo",
            "--option",
            "devel_layout",
            "merged",
        ],
    );
    assert!(set.status.success(), "{}", text(&set));
    assert_eq!(
        "authors: []\nblacklist: []\nbuild_space: build\ncatkin_make_args: []\ncmake_args:\n\
         - -DCMAKE_BUILD_TYPE=Release\ndevel_layout: merged\ndevel_space: devel\nextend_path: \
         null\nextends: null\ninstall: true\ninstall_space: install\nisolate_install: \
         false\njobs_args:\n- -j4\nlicenses:\n- TODO\nlog_space: logs\nmaintainers: \
         []\nmake_args: []\nsource_space: src\nuse_env_cache: false\n\
         use_internal_make_jobserver: true\nwhitelist:\n- demo\n",
        read(&file)
    );
    // What catkin keeps beside the file, where there was none of it.
    assert!(root.path().join(".catkin_tools/CATKIN_IGNORE").is_file());
    assert_eq!(
        "active: default\n",
        read(&root.path().join(".catkin_tools/profiles/profiles.yaml"))
    );

    // Shown again, as the flags are on a command line, in the order of the file.
    let shown = catkin(root.path(), &["set", "catkin"]);
    assert_eq!(
        format!(
            "{}\n  --cmake-args -DCMAKE_BUILD_TYPE=Release\n  --option devel_layout merged\n  \
             --install\n  --jobs 4\n  --buildlist demo\n",
            file.display()
        ),
        String::from_utf8_lossy(&shown.stdout)
    );

    // What is there already is said to be.
    let again = catkin(root.path(), &["set", "catkin", "--install"]);
    assert!(
        text(&again).contains("already has these settings"),
        "{}",
        text(&again)
    );

    // Off is what catkin starts with, which is nothing set.
    let off = catkin(
        root.path(),
        &[
            "set",
            "catkin",
            "--install",
            "off",
            "--jobs",
            "off",
            "--cmake-args",
            "off",
            "--buildlist",
            "off",
            "--option",
            "devel_layout",
            "off",
        ],
    );
    assert!(off.status.success(), "{}", text(&off));
    assert_eq!(CATKIN_DEFAULTS, read(&file));
    let shown = catkin(root.path(), &["set", "catkin"]);
    assert_eq!(
        format!("nothing set for catkin build in {}\n", file.display()),
        String::from_utf8_lossy(&shown.stdout)
    );
}

#[test]
fn the_profile_catkin_has_active_is_the_one_configured() {
    let root = workspace();
    let tools = root.path().join(".catkin_tools");
    for profile in ["robot", "default"] {
        std::fs::create_dir_all(tools.join("profiles").join(profile)).unwrap();
    }
    std::fs::write(tools.join("profiles/profiles.yaml"), "active: robot\n").unwrap();
    std::fs::write(
        tools.join("profiles/default/config.yaml"),
        "install: false\n",
    )
    .unwrap();

    let set = catkin(root.path(), &["set", "catkin", "--install"]);
    assert!(set.status.success(), "{}", text(&set));
    let robot = read(&tools.join("profiles/robot/config.yaml"));
    assert!(robot.starts_with("authors: []\n"), "{robot}");
    assert!(robot.contains("\ninstall: true\n"), "{robot}");
    // The other profile is left alone, and so is the one that is active.
    assert_eq!(
        "install: false\n",
        read(&tools.join("profiles/default/config.yaml"))
    );
    assert_eq!(
        "active: robot\n",
        read(&tools.join("profiles/profiles.yaml"))
    );
}

#[test]
fn a_dry_run_plans_the_configuration_of_catkin_and_writes_nothing() {
    let root = workspace();
    let file = root
        .path()
        .join(".catkin_tools/profiles/default/config.yaml");
    let planned = catkin(
        root.path(),
        &["set", "catkin", "--dry-run", "--install", "--jobs", "4"],
    );
    assert!(planned.status.success(), "{}", text(&planned));
    let shown = text(&planned);
    assert!(
        shown.contains(&format!("Planned {}", file.display())),
        "{shown}"
    );
    assert!(shown.contains("set: install: true"), "{shown}");
    assert!(shown.contains("set: jobs_args: [-j4]"), "{shown}");
    // Only what differs from what catkin starts with.
    assert_eq!(2, shown.matches("\n      set:").count(), "{shown}");
    assert!(!root.path().join(".catkin_tools").exists());
}

#[test]
fn catkin_is_configured_for_the_workspace_of_the_file_named_and_never_for_a_user() {
    let root = workspace();
    let file = root
        .path()
        .join(".catkin_tools/profiles/default/config.yaml");
    let elsewhere = home();
    let config = root.path().join("rbm.toml");

    // Outside every workspace, the file is named: catkin has none of a user's
    // to fall back on.
    let nowhere = catkin(elsewhere.path(), &["set", "catkin", "--install"]);
    assert_eq!(Some(101), nowhere.status.code(), "{}", text(&nowhere));
    assert!(
        text(&nowhere).contains("name one with `--config FILE`"),
        "{}",
        text(&nowhere)
    );

    // From another directory, by the file that names the workspace.
    let named = catkin(
        elsewhere.path(),
        &[
            "set",
            "catkin",
            "--config",
            config.to_str().unwrap(),
            "--install",
        ],
    );
    assert!(named.status.success(), "{}", text(&named));
    assert!(read(&file).contains("\ninstall: true\n"), "{}", read(&file));
    assert!(!elsewhere.path().join(".catkin_tools").exists());
    let written = read(&file);

    // Never for a user or the whole machine: catkin has no file for either.
    for arguments in [
        &["set", "catkin", "--user"][..],
        &["set", "catkin", "--global"][..],
        &["set", "--global", "catkin"][..],
        &["--user", "set", "catkin"][..],
    ] {
        let refused = catkin(root.path(), arguments);
        assert_eq!(Some(101), refused.status.code(), "{arguments:?}");
        assert!(
            text(&refused).contains("configures the catkin of one workspace"),
            "{}",
            text(&refused)
        );
    }

    // A key rbm does not know, and a value in the wrong shape for one it does.
    for (arguments, told) in [
        (
            &["set", "catkin", "--option", "no_such_key", "on"][..],
            "is not a key of the configuration of catkin",
        ),
        (
            &["set", "catkin", "--option", "install", "maybe"][..],
            "is not on or off",
        ),
        (
            &["set", "catkin", "--jobs", "many"][..],
            "a whole number, or off",
        ),
        (
            &["set", "catkin", "--cmake-args", "-DA=\"unclosed"][..],
            "a quote is not closed",
        ),
    ] {
        let refused = catkin(root.path(), arguments);
        assert_eq!(Some(101), refused.status.code(), "{arguments:?}");
        assert!(text(&refused).contains(told), "{}", text(&refused));
    }
    // Nothing of it changed the file.
    assert_eq!(written, read(&file));

    // A file that is not a mapping of keys: catkin would stop at it.
    std::fs::write(&file, "- a\n- b\n").unwrap();
    let refused = catkin(root.path(), &["set", "catkin", "--install"]);
    assert_eq!(Some(101), refused.status.code());
    assert!(
        text(&refused)
            .contains("cannot be read as the configuration of catkin: it is not a mapping of keys"),
        "{}",
        text(&refused)
    );
    assert_eq!("- a\n- b\n", read(&file));
}

/// Whether `rbm set` has a completion to see to in `home`: where every shell
/// of this machine has it already, it is neither asked for nor written.
fn plans_the_completion(home: &Path) -> bool {
    text(&unanswered(home, home, &["set", "--dry-run"])).contains("the completion of")
}

/// `rbm set` with the home directory of the test as its home, run in
/// `directory`, in a session of its own so that there is no terminal to ask on
/// whatever terminal runs the test, in a shell that names no domain and no
/// distribution so that it starts the same way everywhere, and with nobody to
/// answer.
fn unanswered(home: &Path, directory: &Path, arguments: &[&str]) -> Output {
    in_a_session(home, directory, &[], arguments)
}

/// [`unanswered`], with `variables` in the environment of the run as well.
fn in_a_session(
    home: &Path,
    directory: &Path,
    variables: &[(&str, &str)],
    arguments: &[&str],
) -> Output {
    use std::os::unix::process::CommandExt;

    let mut command = Command::new(env!("CARGO_BIN_EXE_rbm"));
    // SAFETY: called in the child between fork and exec, where only setsid
    // runs; should that fail, the terminal this test has is kept.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    command
        .args(arguments)
        .env("HOME", home)
        // The files of the completion follow the XDG variables: kept inside the home of the test, whatever the machine sets.
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("COLCON_HOME")
        .env_remove("COLCON_DEFAULTS_FILE")
        .env_remove("ROS_DOMAIN_ID")
        .env_remove("ROS_DISTRO")
        .env_remove("AMENT_PREFIX_PATH")
        .envs(variables.iter().copied())
        .current_dir(directory)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn recommended_sets_what_rbm_recommends_without_a_question() {
    let home = home();

    let output = unanswered(home.path(), home.path(), &["set", "--recommended"]);
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        !text(&output).contains("no terminal to ask on"),
        "{}",
        text(&output)
    );
    let bashrc = read(&home.path().join(".bashrc"));
    assert!(bashrc.contains("export ROS_DOMAIN_ID=0\n"), "{bashrc}");
    assert!(bashrc.contains("export ROS_LOCALHOST_ONLY=1\n"), "{bashrc}");
    assert!(
        read(&home.path().join(".colcon/defaults.yaml")).contains("symlink-install: true"),
        "{}",
        text(&output)
    );
    // Where the completion is not in place for every user already, it goes
    // into the files of this user.
    if plans_the_completion(home.path()) {
        assert!(
            home.path()
                .join(".local/share/bash-completion/completions/rbm")
                .exists(),
            "{}",
            text(&output)
        );
    }
    assert!(
        text(&output).contains("open a new terminal for the change to take effect"),
        "{}",
        text(&output)
    );

    // Again: everything is as asked for already, and nothing is written.
    let again = unanswered(home.path(), home.path(), &["set", "--recommended"]);
    assert!(again.status.success(), "{}", text(&again));
    assert!(
        text(&again).contains("Unchanged everything is as asked for already"),
        "{}",
        text(&again)
    );
    assert_eq!(bashrc, read(&home.path().join(".bashrc")));
}

#[test]
fn the_recommended_values_are_taken_where_nobody_can_answer() {
    let home = home();

    let output = unanswered(home.path(), home.path(), &["set"]);
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("no terminal to ask on, taking the recommended"),
        "{}",
        text(&output)
    );
    let bashrc = read(&home.path().join(".bashrc"));
    assert!(bashrc.contains("export ROS_DOMAIN_ID=0\n"), "{bashrc}");
    assert!(bashrc.contains("export ROS_LOCALHOST_ONLY=1\n"), "{bashrc}");
    assert!(
        read(&home.path().join(".colcon/defaults.yaml")).contains("symlink-install: true"),
        "{}",
        text(&output)
    );
}

#[test]
fn a_dry_run_plans_and_writes_nothing() {
    let home = home();

    let output = unanswered(home.path(), home.path(), &["set", "--dry-run"]);
    assert!(output.status.success(), "{}", text(&output));
    let shown = text(&output);
    assert!(shown.contains("Planned "), "{shown}");
    assert!(shown.contains("add: export ROS_DOMAIN_ID=0"), "{shown}");
    assert!(
        shown.contains("add: export ROS_LOCALHOST_ONLY=1"),
        "{shown}"
    );
    assert!(shown.contains("symlink-install"), "{shown}");
    assert_eq!("# my bashrc\n", read(&home.path().join(".bashrc")));
    assert!(!home.path().join(".colcon").exists());
}

#[test]
fn recommended_takes_no_subcommand() {
    let home = home();

    let refused = unanswered(home.path(), home.path(), &["set", "--recommended", "ros2"]);
    assert_eq!(Some(101), refused.status.code(), "{}", text(&refused));
    assert!(
        text(&refused).contains("`rbm set --recommended` takes no subcommand"),
        "{}",
        text(&refused)
    );
    assert_eq!("# my bashrc\n", read(&home.path().join(".bashrc")));
}

#[test]
fn the_domain_of_the_workspace_is_what_rbm_recommends() {
    let home = home();
    let workspace = home.path().join("ws");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::write(
        workspace.join("rbm.toml"),
        "# The robot\n\n[default.environment]\nROS_DOMAIN_ID = 42\n",
    )
    .unwrap();

    let output = unanswered(
        home.path(),
        &workspace,
        &["set", "--recommended", "--dry-run"],
    );
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("add: export ROS_DOMAIN_ID=42"),
        "{}",
        text(&output)
    );
}

/// A terminal tall enough for every row of the panel.
const TALL: &str = "40 110";

/// Ctrl+S.
const SAVE: &[u8] = b"\x13";

/// The home directory of the test as the home of `rbm set`, in the shell of
/// [`unanswered`].
fn panel_home(home: &Path) -> Vec<(&'static str, String)> {
    let home = home.to_str().expect("a path of text");
    let config = format!("{home}/.config");
    let data = format!("{home}/.local/share");
    let colcon_home = format!("{home}/.colcon");
    let defaults = format!("{colcon_home}/defaults.yaml");
    vec![
        ("HOME", home.to_string()),
        ("XDG_CONFIG_HOME", config),
        ("XDG_DATA_HOME", data),
        ("COLCON_HOME", colcon_home),
        ("COLCON_DEFAULTS_FILE", defaults),
        ("ROS_DOMAIN_ID", String::new()),
        ("ROS_DISTRO", String::new()),
        ("AMENT_PREFIX_PATH", String::new()),
    ]
}

/// `rbm set` on a pseudo-terminal of `size` rows by columns, `presses` one
/// after the other: what it showed and how it ended.
fn panel_pressing(
    home: &Path,
    arguments: &[&str],
    presses: &[support::Pressed<'_>],
    size: &str,
) -> support::Shown {
    let variables = panel_home(home);
    let variables: Vec<(&str, &str)> = variables
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    support::pressing(home, &variables, arguments, presses, Some(size))
}

/// `rbm set` on a tall pseudo-terminal, `keys` pressed at once once the
/// panel is up: what it showed, and how it ended.
fn panel(home: &Path, keys: &[u8]) -> (String, Option<i32>) {
    let shown = panel_pressing(
        home,
        &["set"],
        &[support::Pressed {
            wait_for: Some("ROS_DOMAIN_ID"),
            keys,
        }],
        TALL,
    );
    (
        support::plain(&String::from_utf8_lossy(&shown.bytes)),
        shown.code,
    )
}

#[test]
fn the_panel_shows_every_setting_and_esc_leaves_the_files_as_they_were() {
    use support::{CTRL_C, ESC};

    let home = home();
    let (shown, code) = panel(home.path(), ESC);
    for row in [
        "ROS 2",
        "ROS_DOMAIN_ID",
        "RMW_IMPLEMENTATION",
        "unset",
        "colcon build",
        "--symlink-install",
        "--cmake-target",
        "Shell completion",
        "all recommended",
        "all defaults",
        "all clear",
        "save",
        "type to filter",
    ] {
        assert!(shown.contains(row), "{row}: {shown:?}");
    }
    // Left, as a question cancelled: nothing is written, and the panel stays
    // on the terminal.
    assert_eq!(Some(130), code, "{shown:?}");
    assert_eq!(
        "# my bashrc\n",
        read(&home.path().join(".bashrc")),
        "{shown:?}"
    );
    assert!(!home.path().join(".colcon").exists(), "{shown:?}");

    // The same with Ctrl+C.
    let (shown, code) = panel(home.path(), CTRL_C);
    assert_eq!(Some(130), code, "{shown:?}");
    assert_eq!(
        "# my bashrc\n",
        read(&home.path().join(".bashrc")),
        "{shown:?}"
    );
}

#[test]
fn a_setting_changed_in_the_panel_is_written_when_it_is_saved() {
    use support::ENTER;

    let home = home();
    // Enter on the row under the cursor asks for it; 42 is typed there and
    // taken with Enter. Nothing is written until Ctrl+S.
    let (shown, code) = panel(home.path(), &[ENTER, b"42", ENTER, SAVE].concat());
    assert!(
        shown.contains("ROS_DOMAIN_ID, the network ROS talks in"),
        "{shown:?}"
    );
    assert!(shown.contains("42 (was unset)"), "{shown:?}");
    assert!(shown.contains("1 to write"), "{shown:?}");
    assert!(shown.contains("Updated "), "{shown:?}");
    assert_eq!(Some(0), code, "{shown:?}");
    let bashrc = read(&home.path().join(".bashrc"));
    assert!(bashrc.contains("export ROS_DOMAIN_ID=42\n"), "{bashrc}");
    // The rows that were not changed are not written.
    assert!(!bashrc.contains("ROS_LOCALHOST_ONLY"), "{bashrc}");
    assert!(!home.path().join(".colcon").exists(), "{shown:?}");
}

#[test]
fn saving_with_nothing_changed_writes_nothing_and_says_so() {
    use support::{DOWN, END, ENTER};

    let home = home();
    // The row of the localhost variable, where nothing is in the files: the
    // cursor starts on `unset`, and Enter keeps it. Then the row that saves.
    let (shown, code) = panel(
        home.path(),
        &[DOWN, DOWN, ENTER, ENTER, END, ENTER].concat(),
    );
    assert!(shown.contains("ROS_LOCALHOST_ONLY, 1 keeps"), "{shown:?}");
    assert!(
        shown.contains("Unchanged everything is as asked for already"),
        "{shown:?}"
    );
    assert_eq!(Some(0), code, "{shown:?}");
    assert_eq!(
        "# my bashrc\n",
        read(&home.path().join(".bashrc")),
        "{shown:?}"
    );
}

#[test]
fn leaving_with_a_row_changed_is_asked_about() {
    use support::{ENTER, ESC, Pressed};

    let (kept, dropped) = (home(), home());
    // A row changed, then Esc: asked whether to leave without writing it. No
    // is the answer under the cursor; the panel comes back, and Ctrl+S there
    // writes the row.
    let shown = panel_pressing(
        kept.path(),
        &["set"],
        &[
            Pressed {
                wait_for: Some("ROS_DOMAIN_ID"),
                keys: &[ENTER, b"42", ENTER].concat(),
            },
            Pressed {
                wait_for: Some("1 to write"),
                keys: ESC,
            },
            Pressed {
                wait_for: Some("Leave without writing 1 row?"),
                keys: ENTER,
            },
            Pressed {
                wait_for: Some("type to filter"),
                keys: SAVE,
            },
        ],
        TALL,
    );
    let text = support::plain(&String::from_utf8_lossy(&shown.bytes));
    assert_eq!(Some(0), shown.code, "{text:?}");
    assert!(
        read(&kept.path().join(".bashrc")).contains("export ROS_DOMAIN_ID=42\n"),
        "{text:?}"
    );

    // Yes: nothing is written, and rbm exits as a question cancelled does.
    let shown = panel_pressing(
        dropped.path(),
        &["set"],
        &[
            Pressed {
                wait_for: Some("ROS_DOMAIN_ID"),
                keys: &[ENTER, b"42", ENTER].concat(),
            },
            Pressed {
                wait_for: Some("1 to write"),
                keys: ESC,
            },
            Pressed {
                wait_for: Some("Leave without writing 1 row?"),
                keys: b"y",
            },
            Pressed {
                wait_for: Some("/y"),
                keys: ENTER,
            },
        ],
        TALL,
    );
    let text = support::plain(&String::from_utf8_lossy(&shown.bytes));
    assert_eq!(Some(130), shown.code, "{text:?}");
    assert_eq!(
        "# my bashrc\n",
        read(&dropped.path().join(".bashrc")),
        "{text:?}"
    );
}

#[test]
fn a_value_that_makes_no_sense_is_said_where_it_is_typed() {
    use support::{ENTER, ESC, Pressed};

    let home = home();
    // Said under the question, which stays; Esc there changes nothing, and
    // Esc on the panel leaves it.
    let shown = panel_pressing(
        home.path(),
        &["set"],
        &[
            Pressed {
                wait_for: Some("ROS_DOMAIN_ID"),
                keys: &[ENTER, b"x", ENTER].concat(),
            },
            Pressed {
                wait_for: Some("warning: 'x' is not a ROS domain id"),
                keys: ESC,
            },
            Pressed {
                wait_for: Some("type to filter"),
                keys: ESC,
            },
        ],
        TALL,
    );
    let text = support::plain(&String::from_utf8_lossy(&shown.bytes));
    assert!(
        text.contains("warning: 'x' is not a ROS domain id: a number from 0 to 232"),
        "{text:?}"
    );
    assert_eq!(Some(130), shown.code, "{text:?}");
    assert_eq!(
        "# my bashrc\n",
        read(&home.path().join(".bashrc")),
        "{text:?}"
    );
}

#[test]
fn the_row_that_clears_everything_takes_out_what_rbm_wrote() {
    use support::ENTER;

    let home = home();
    assert!(
        unanswered(home.path(), home.path(), &["set", "--recommended"])
            .status
            .success()
    );

    // Typing narrows the panel to the rows that match: `all clear` is the one
    // under the cursor. It changes the other rows, not itself, so what was
    // typed is cleared to show them; Ctrl+S writes them.
    let (shown, code) = panel(home.path(), &[b"clear", ENTER, SAVE].concat());
    assert!(shown.contains("/clear   "), "{shown:?}");
    assert!(shown.contains("unset (was 0)"), "{shown:?}");
    assert_eq!(Some(0), code, "{shown:?}");
    assert_eq!(
        "# my bashrc\n",
        read(&home.path().join(".bashrc")),
        "{shown:?}"
    );
    assert!(
        !read(&home.path().join(".colcon/defaults.yaml")).contains("symlink-install"),
        "{shown:?}"
    );
    assert!(
        !home
            .path()
            .join(".local/share/bash-completion/completions/rbm")
            .exists(),
        "{shown:?}"
    );
}

#[test]
fn a_dry_run_shows_the_panel_too_and_lists_what_would_be_written() {
    use support::ENTER;

    let home = home();
    let shown = panel_pressing(
        home.path(),
        &["set", "--dry-run"],
        &[support::Pressed {
            wait_for: Some("ROS_DOMAIN_ID"),
            keys: &[ENTER, b"42", ENTER, SAVE].concat(),
        }],
        TALL,
    );
    let text = support::plain(&String::from_utf8_lossy(&shown.bytes));
    assert!(text.contains("42 (was unset)"), "{text:?}");
    assert!(text.contains("Planned "), "{text:?}");
    assert!(text.contains("add: export ROS_DOMAIN_ID=42"), "{text:?}");
    assert_eq!(Some(0), shown.code, "{text:?}");
    assert_eq!(
        "# my bashrc\n",
        read(&home.path().join(".bashrc")),
        "{text:?}"
    );
}

#[test]
fn a_panel_longer_than_the_terminal_shows_a_page_at_a_time() {
    use support::{END, ESC};

    // A row for each shell installed, beside the nineteen of the settings and
    // the rows at the end: bash, and zsh and fish where they are.
    let shells = ["bash", "zsh", "fish"]
        .iter()
        .filter(|shell| support::which(shell).is_some())
        .count();
    let rows = 19 + shells;
    let home = home();
    let shown = panel_pressing(
        home.path(),
        &["set"],
        &[support::Pressed {
            wait_for: Some("ROS_DOMAIN_ID"),
            keys: &[END, ESC].concat(),
        }],
        "14 100",
    );
    let text = support::plain(&String::from_utf8_lossy(&shown.bytes));
    // A terminal of 14 rows shows 10: the first page from the first row, and
    // the last one from the row the cursor went to.
    assert!(text.contains(&format!("1–10 of {rows}")), "{text:?}");
    assert!(
        text.contains(&format!("{}–{rows} of {rows}", rows - 9)),
        "{text:?}"
    );
    assert!(text.contains("pgup/pgdn"), "{text:?}");
    assert_eq!(Some(130), shown.code, "{text:?}");
}

/// `rbm set wsl` with the home directory of the test as its home, `/etc/wsl.conf`
/// replaced by a file of the test's, and nobody to answer.
fn set_wsl(home: &Path, conf: &Path, arguments: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rbm"));
    command
        .args(arguments)
        .env("HOME", home)
        .env("RBM_WSL_CONF", conf)
        .env_remove("SUDO_ASKPASS")
        .current_dir(home)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

/// Whether this machine is WSL, as `rbm set wsl` tells it without a word: the
/// refusal is not for a machine that is WSL.
fn is_wsl() -> bool {
    ["/proc/sys/kernel/osrelease", "/proc/version"]
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .any(|said| {
            let said = said.to_lowercase();
            said.contains("microsoft") || said.contains("wsl")
        })
        || Path::new("/run/WSL").exists()
}

#[test]
fn wsl_is_refused_where_this_is_not_wsl() {
    if is_wsl() {
        return;
    }
    let home = home();
    let mut command = Command::new(env!("CARGO_BIN_EXE_rbm"));
    let refused = command
        .args(["set", "wsl"])
        .env("HOME", home.path())
        .env_remove("RBM_WSL_CONF")
        .env_remove("SUDO_ASKPASS")
        .current_dir(home.path())
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(Some(101), refused.status.code(), "{}", text(&refused));
    let shown = text(&refused);
    assert!(
        shown.contains("error: this machine is not WSL, and /etc/wsl.conf is its file")
            && shown.contains("help: run it on WSL"),
        "{shown}"
    );
    // The panel and `--recommended` are for every machine: nothing of WSL there.
    let plain = unanswered(
        home.path(),
        home.path(),
        &["set", "--recommended", "--dry-run"],
    );
    assert!(!text(&plain).contains("wsl.conf"), "{}", text(&plain));
}

#[test]
fn wsl_writes_systemd_on_into_the_file_in_every_state() {
    let home = home();
    let conf = home.path().join("etc/wsl.conf");

    // No file: two lines, and the dry run makes none.
    let planned = set_wsl(home.path(), &conf, &["set", "wsl", "--dry-run"]);
    assert!(planned.status.success(), "{}", text(&planned));
    let shown = text(&planned);
    assert!(
        shown.contains(&format!("Planned {}", conf.display()))
            && shown.contains("add: systemd=true"),
        "{shown}"
    );
    assert!(!conf.exists());

    // `--force` asks nothing; without it, nobody is there to answer, which is yes.
    let forced = set_wsl(home.path(), &conf, &["set", "wsl", "-f"]);
    assert!(forced.status.success(), "{}", text(&forced));
    assert_eq!("[boot]\nsystemd=true\n", read(&conf));
    let shown = text(&forced);
    assert!(
        shown.contains(&format!(
            "Finished systemd on for WSL in {}",
            conf.display()
        )) && shown.contains("note: restart WSL for it: `wsl --shutdown` in PowerShell"),
        "{shown}"
    );
    assert!(!shown.contains("Turn systemd on"), "{shown}");

    // On already: said, with what is left to do, and nothing is written.
    let again = set_wsl(home.path(), &conf, &["set", "wsl"]);
    assert!(again.status.success(), "{}", text(&again));
    let shown = text(&again);
    assert!(
        shown.contains("Unchanged systemd is on for WSL already") && shown.contains("restart WSL"),
        "{shown}"
    );
    assert_eq!("[boot]\nsystemd=true\n", read(&conf));

    // The key where the section has it, in any spelling: changed on its line.
    for (had, kept) in [
        ("systemd=false\n", "systemd=true\n"),
        ("systemd = FALSE\r\n", "systemd=true\r\n"),
    ] {
        let before = format!(
            "# by hand\r\n[user]\r\ndefault = ros\r\n\r\n[boot]\r\n{kept}# the rest\r\n[network]\r\n"
        );
        std::fs::write(&conf, format!("# by hand\r\n[user]\r\ndefault = ros\r\n\r\n[boot]\r\n{had}# the rest\r\n[network]\r\n")).unwrap();
        let set = set_wsl(home.path(), &conf, &["set", "wsl", "--force"]);
        assert!(set.status.success(), "{had:?}: {}", text(&set));
        assert!(!text(&set).contains("Unchanged"), "{}", text(&set));
        assert_eq!(before, read(&conf), "{had:?}");
    }

    // No `[boot]` section: one at the end, and a file without a final newline keeps that.
    std::fs::write(&conf, "[user]\ndefault = ros").unwrap();
    let set = set_wsl(home.path(), &conf, &["set", "wsl", "--force"]);
    assert!(set.status.success(), "{}", text(&set));
    assert_eq!("[user]\ndefault = ros\n[boot]\nsystemd=true", read(&conf));
    // `--global` says nothing to it: the file is the machine's. After the name
    // clap refuses it; before the name it is `rbm set`'s own, and the command does.
    let refused = set_wsl(home.path(), &conf, &["set", "wsl", "--global"]);
    assert_eq!(Some(2), refused.status.code(), "{}", text(&refused));
    let refused = set_wsl(home.path(), &conf, &["set", "--global", "wsl"]);
    assert_eq!(Some(101), refused.status.code(), "{}", text(&refused));
    assert!(
        text(&refused).contains("leave `--global` out"),
        "{}",
        text(&refused)
    );
}

/// The panel of `rbm set` as [`panel_pressing`] runs it, with `/etc/wsl.conf`
/// replaced by `conf`: WSL by the stand-in of its file.
fn panel_of_wsl(home: &Path, conf: &Path, presses: &[support::Pressed<'_>]) -> support::Shown {
    let conf = conf.to_str().expect("a path of text");
    let mut variables = panel_home(home);
    variables.push(("RBM_WSL_CONF", conf.to_string()));
    let variables: Vec<(&str, &str)> = variables
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    support::pressing(home, &variables, &["set"], presses, Some(TALL))
}

#[test]
fn wsl_is_a_row_of_the_panel_on_wsl_only() {
    use support::{ENTER, ESC, Pressed};

    let home = home();
    let conf = home.path().join("etc/wsl.conf");
    std::fs::create_dir_all(conf.parent().unwrap()).unwrap();

    // Where this is not WSL, the panel has no such group.
    if !is_wsl() {
        let (shown, _) = panel(home.path(), ESC);
        assert!(!shown.contains("WSL"), "{shown:?}");
    }

    // On WSL: the group and its row, saying what the file has.
    let leave = |keys: &[u8]| {
        panel_of_wsl(
            home.path(),
            &conf,
            &[Pressed {
                wait_for: Some("ROS_DOMAIN_ID"),
                keys,
            }],
        )
    };
    let shown = leave(ESC);
    {
        let text = support::plain(&String::from_utf8_lossy(&shown.bytes));
        assert!(
            text.contains("WSL") && text.contains("systemd") && text.contains("unset"),
            "{text:?}"
        );
        assert_eq!(Some(130), shown.code, "{text:?}");
        assert!(!conf.exists(), "Esc writes nothing: {text:?}");
    }
    for (had, said) in [
        ("[boot]\nsystemd=false\n", "off"),
        ("[boot]\nsystemd=true\n", "on"),
    ] {
        std::fs::write(&conf, had).unwrap();
        let shown = leave(ESC);
        let screen = support::plain(&String::from_utf8_lossy(&shown.bytes));
        // The row says what the file has, whatever the width of the column of names.
        let row = screen
            .lines()
            .find_map(|line| line.trim().strip_prefix("systemd"))
            .map(|rest| rest.trim().to_string())
            .filter(|rest| !rest.is_empty());
        assert_eq!(Some(said.to_string()), row, "{said}: {screen:?}");
    }

    // `--recommended` turns it on through the code of the subcommand, with no
    // question: planned by a dry run, then written, and WSL to be restarted.
    std::fs::write(&conf, "[boot]\nsystemd=false\n").unwrap();
    let wsl = [("RBM_WSL_CONF", conf.to_str().unwrap())];
    let planned = in_a_session(
        home.path(),
        home.path(),
        &wsl,
        &["set", "--recommended", "--dry-run"],
    );
    assert!(planned.status.success(), "{}", text(&planned));
    let shown = text(&planned);
    assert!(
        shown.contains(&format!("Planned {}", conf.display()))
            && shown.contains("set: systemd=true"),
        "{shown}"
    );
    assert_eq!("[boot]\nsystemd=false\n", read(&conf));
    let written = in_a_session(home.path(), home.path(), &wsl, &["set", "--recommended"]);
    assert!(written.status.success(), "{}", text(&written));
    assert_eq!("[boot]\nsystemd=true\n", read(&conf));
    let shown = text(&written);
    assert!(
        shown.contains("Updated ") && shown.contains("note: restart WSL for it"),
        "{shown}"
    );
    assert!(!shown.contains("open a new terminal"), "{shown}");
    let again = in_a_session(home.path(), home.path(), &wsl, &["set", "--recommended"]);
    assert!(
        text(&again).contains("Unchanged everything is as asked for already"),
        "{}",
        text(&again)
    );

    // The panel: `all recommended` turns the row on, and saving writes it.
    std::fs::write(&conf, "[boot]\nsystemd=false\n").unwrap();
    let shown = leave(&[b"recommended", ENTER, SAVE].concat());
    let shown_text = support::plain(&String::from_utf8_lossy(&shown.bytes));
    assert_eq!(Some(0), shown.code, "{shown_text:?}");
    assert!(shown_text.contains("on (was off)"), "{shown_text:?}");
    assert_eq!("[boot]\nsystemd=true\n", read(&conf), "{shown_text:?}");
}
