//! What a shell is offered on Tab inside a workspace. The shells only show
//! what rbm's own engine answers to `RBM_COMPLETE=<shell> rbm -- <words>`:
//! the services of the nearest `rbm.toml`, matched exactly and then loosely,
//! best first.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

mod support;

use support::{program, stdout};

const CONFIG: &str = r#"[default]
source_scripts = ["/opt/ros/jazzy/setup.bash"]

[[services]]
name = "ros2-demo-talker.service"
command = "ros2 launch demo_nodes_cpp talker.launch.xml"
description = "ROS 2 demo talker"

[[services]]
name = "ros2-demo-listener.service"
command = "ros2 launch demo_nodes_cpp listener.launch.xml"

[[services]]
name = "ros2-soem-bringup.service"
command = "ros2 launch soem_bringup bringup.launch.xml"
description = "SOEM bringup"

[[services]]
name = "sim-world.service"
command = "ros2 launch sim_bringup world.launch.xml"
"#;

/// A workspace with the config, a directory inside it, and a directory
/// outside of it, all under one temporary directory.
struct Fixture {
    temp: tempfile::TempDir,
    root: PathBuf,
    inner: PathBuf,
    outside: PathBuf,
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().expect("create the fixture");
    let root = temp.path().join("robot");
    let inner = root.join("src/demo");
    let outside = temp.path().join("elsewhere");
    for directory in [&root, &inner, &outside] {
        fs::create_dir_all(directory).expect("create a directory");
    }
    fs::write(root.join("rbm.toml"), CONFIG).expect("write the config");
    fs::write(root.join("notes.txt"), "not a config").expect("write a file");
    fs::write(root.join("other.toml"), "not the config either").expect("write a file");
    Fixture {
        temp,
        root,
        inner,
        outside,
    }
}

/// What `shell` is offered for the last word when Tab is pressed with the
/// current directory at `directory`: one candidate per line.
fn offered(shell: &str, directory: &Path, words: &[&str]) -> String {
    answer(shell, directory, &[], words)
}

/// `offered`, in a shell that has the given variables.
fn answer(shell: &str, directory: &Path, environment: &[(&str, &str)], words: &[&str]) -> String {
    let mut command = program();
    command
        .env("RBM_COMPLETE", shell)
        .current_dir(directory)
        .arg("--")
        .args(words);
    for (key, value) in environment {
        command.env(key, value);
    }
    let output = command.output().expect("run the completion engine");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("candidates are UTF-8")
        .trim_end()
        .to_string()
}

#[test]
fn a_name_starting_with_what_was_typed_is_offered_alone() {
    let fixture = fixture();
    let services = |typed: &str| offered("bash", &fixture.root, &["rbm", "status", typed]);

    // Nothing else is mixed in with it.
    assert_eq!("ros2-demo-talker", services("ros2-demo-t"));
    assert_eq!("sim-world", services("s"));
}

#[test]
fn loose_matches_come_only_when_no_name_starts_with_what_was_typed() {
    let fixture = fixture();
    let services = |typed: &str| offered("bash", &fixture.root, &["rbm", "status", typed]);

    // A word inside the name, and letters scattered through it.
    assert_eq!("ros2-soem-bringup", services("br"));
    assert_eq!("ros2-demo-listener", services("dlt"));
}

#[test]
fn loose_matches_are_offered_best_first() {
    let fixture = fixture();
    // `rdt` are the initials of the talker's words, and scattered letters of
    // the listener's name.
    assert_eq!(
        concat!("ros2-demo-talker", "\n", "ros2-demo-listener"),
        offered("bash", &fixture.root, &["rbm", "status", "rdt"])
    );
}

#[test]
fn zsh_and_fish_get_what_tells_the_services_apart() {
    let fixture = fixture();
    // The description of a service, or else the command it runs.
    let told = [
        ("ros2-demo-talker", "ROS 2 demo talker"),
        (
            "ros2-demo-listener",
            "ros2 launch demo_nodes_cpp listener.launch.xml",
        ),
        ("ros2-soem-bringup", "SOEM bringup"),
        ("sim-world", "ros2 launch sim_bringup world.launch.xml"),
    ]
    .map(|(name, told)| format!("{name}\t{told}"))
    .join("\n");
    for shell in ["zsh", "fish"] {
        assert_eq!(
            told,
            offered(shell, &fixture.root, &["rbm", "status", ""]),
            "{shell}"
        );
    }
    // bash has no room for a description and gets the names alone.
    assert_eq!(
        concat!(
            "ros2-demo-talker",
            "\n",
            "ros2-demo-listener",
            "\n",
            "ros2-soem-bringup",
            "\n",
            "sim-world",
        ),
        offered("bash", &fixture.root, &["rbm", "status", ""])
    );
}

#[test]
fn only_files_called_rbm_tom_are_offered_to_config() {
    let fixture = fixture();
    // The directories on the way, and the files that have the name rbm
    // looks for.
    let candidates = offered("bash", &fixture.root, &["rbm", "--config", ""]);
    let files: Vec<&str> = candidates.lines().collect();
    for expected in [".", "src/", "rbm.toml"] {
        assert!(
            files.contains(&expected),
            "{expected} missing from {files:?}"
        );
    }
    assert!(!files.contains(&"notes.txt"), "{files:?}");
    assert!(!files.contains(&"other.toml"), "{files:?}");
}

#[test]
fn the_config_comes_from_the_directory_or_from_the_line() {
    let fixture = fixture();
    let config = fixture.root.join("rbm.toml");
    let named = [
        "rbm",
        "--config",
        config.to_str().expect("the path is UTF-8"),
        "status",
        "br",
    ];

    // Found from the current directory upwards.
    assert_eq!(
        "ros2-demo-listener",
        offered("bash", &fixture.inner, &["rbm", "status", "lis"])
    );
    // Named on the line, which works from anywhere.
    assert_eq!(
        "ros2-soem-bringup",
        offered("bash", &fixture.outside, &named)
    );
    // Named in the attached form too.
    let attached = [
        "rbm",
        &format!("--config={}", config.display()),
        "status",
        "lis",
    ];
    assert_eq!(
        "ros2-demo-listener",
        offered("bash", &fixture.outside, &attached)
    );
    // Without a config there is no service to offer, only the options.
    let none = offered("bash", &fixture.outside, &["rbm", "status", ""]);
    assert!(!none.is_empty());
    assert!(none.lines().all(|option| option.starts_with('-')), "{none}");
}

#[test]
fn user_and_global_select_their_file_from_anywhere() {
    let fixture = fixture();
    // `--user` is the rbm.toml of the home directory.
    let home = fixture.temp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("rbm.toml"), CONFIG).unwrap();
    let in_home = program()
        .env("RBM_COMPLETE", "bash")
        .env("HOME", &home)
        .current_dir(&fixture.outside)
        .arg("--")
        .args(["rbm", "--user", "status", "br"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&in_home.stdout).contains("ros2-soem-bringup"),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&in_home.stdout),
        String::from_utf8_lossy(&in_home.stderr)
    );
    // Without it, the same directory has nothing to offer.
    assert!(
        offered("bash", &fixture.outside, &["rbm", "status", "br"])
            .lines()
            .all(|option| option.starts_with('-'))
    );
}

#[test]
fn a_submodule_sees_the_rest_of_the_family_after_its_own_services() {
    let temp = tempfile::tempdir().unwrap();
    let robot = temp.path().join("robot");
    let perception = robot.join("perception");
    fs::create_dir_all(perception.join("src")).unwrap();
    fs::write(
        robot.join("rbm.toml"),
        concat!(
            "submodules = [\"perception\"]\n",
            "[[services]]\nname = \"bringup\"\ncommand = \"a\"\n",
        ),
    )
    .unwrap();
    fs::write(
        perception.join("rbm.toml"),
        "[[services]]\nname = \"vision\"\ncommand = \"b\"\ndescription = \"Vision\"\n",
    )
    .unwrap();

    // Above: the workspace and its submodule, in that order, as its own.
    assert_eq!(
        "bringup\nvision",
        offered("bash", &robot, &["rbm", "status", ""]),
        "at the top"
    );
    assert_eq!(
        "bringup\ta\nvision\tVision",
        offered("zsh", &robot, &["rbm", "status", ""]),
        "at the top, zsh"
    );
    // Below: its own first, then what the file above declares, said to be
    // from there.
    let below = offered("zsh", &perception.join("src"), &["rbm", "status", ""]);
    assert_eq!(
        format!(
            "vision{tab}Vision{newline}bringup{tab}a (from {})",
            robot.join("rbm.toml").display(),
            tab = '\t',
            newline = '\n',
        ),
        below
    );
    // A service of the workspace above can be named from below.
    assert_eq!(
        "bringup",
        offered("bash", &perception, &["rbm", "start", "br"])
    );
}

#[test]
fn a_short_form_of_a_command_completes_on_its_own() {
    let fixture = fixture();
    // `ls` is a whole short form of `list`, and the beginning of nothing.
    assert_eq!("ls", offered("bash", &fixture.root, &["rbm", "ls"]));
    // `st` is one too, though `start` and `stop` begin the same: it comes
    // first, so that a menu opens on it.
    assert_eq!(
        "st\nstart\nstop",
        offered("bash", &fixture.root, &["rbm", "st"])
    );
    // The same for `i`, which is `install` in full: that name is not offered
    // again beside it.
    assert_eq!("i\ninit", offered("bash", &fixture.root, &["rbm", "i"]));

    // It is a command of its own: what follows is what `list` takes.
    let options = offered("bash", &fixture.root, &["rbm", "ls", "--mac"]);
    assert_eq!("--machine", options);
    // What follows `i` is what `install` takes.
    let options = offered("bash", &fixture.root, &["rbm", "i", "--dr"]);
    assert_eq!("--dry-run", options);
}

#[test]
fn options_come_in_blocks_with_what_the_command_sets_first() {
    let fixture = fixture();
    // The variables the command writes first, on their own; then its switches
    // and the file it acts on; then what every command takes; and help.
    assert_eq!(
        concat!(
            "--domain-id\n--rmw\n--localhost-only\n--force\n--dry-run\n--global\n",
            "--color\n--verbose\n--quiet\n--help"
        ),
        offered("bash", &fixture.root, &["rbm", "set", "ros2", "--"])
    );
    assert_eq!(
        concat!(
            "--symlink-install\n--merge-install\n--continue-on-error\n--executor\n",
            "--parallel-workers\n--event-handlers\n--cmake-args\n--cmake-target\n--option\n",
            "--dry-run\n--global\n--color\n--verbose\n--quiet\n--help"
        ),
        offered("bash", &fixture.root, &["rbm", "set", "colcon", "--"])
    );
    // The catkin of one workspace: the file that names it, and no user's.
    assert_eq!(
        concat!(
            "--install\n--isolate-install\n--jobs\n--buildlist\n--skiplist\n--cmake-args\n",
            "--make-args\n--catkin-make-args\n--option\n--dry-run\n--config\n--color\n",
            "--verbose\n--quiet\n--help"
        ),
        offered("bash", &fixture.root, &["rbm", "set", "catkin", "--"])
    );
    // The subcommands come before the options, which keep their blocks.
    assert_eq!(
        concat!(
            "ros2\ncompletion\ncolcon\ncatkin\n",
            "wsl\nhelp\n--recommended\n--force\n--dry-run\n",
            "--global\n--color\n--verbose\n--quiet\n--help"
        ),
        offered("bash", &fixture.root, &["rbm", "set", ""])
    );
    // `wsl` writes the file of the machine: its two switches, and no file to act on.
    assert_eq!(
        "--force\n--dry-run\n--color\n--verbose\n--quiet\n--help",
        offered("bash", &fixture.root, &["rbm", "set", "wsl", "--"])
    );
    // A switch of the command that asks nothing stands with the switches,
    // whatever it is called, and the short options take their blocks too.
    assert_eq!(
        "--domain-id\n--rmw\n--localhost-only\n-f\n-d\n--global\n--color\n-v\n-q\n-h",
        offered("bash", &fixture.root, &["rbm", "set", "ros2", "-"])
    );
    assert_eq!(
        concat!(
            "--all-packages\n--external\n--apply\n--list\n--launch\n--run\n--argument\n",
            "--param\n--params-file\n--name\n--description\n--replace\n--yes\n--config\n",
            "--user\n--global\n--color\n--verbose\n--quiet\n--help"
        ),
        offered("bash", &fixture.root, &["rbm", "add", ""])
    );
    // What the file holds comes first: `--demo` beside `--minimal`.
    assert_eq!(
        concat!(
            "--minimal\n--demo\n--force\n--dry-run\n--config\n--user\n--global\n",
            "--color\n--verbose\n--quiet\n--help"
        ),
        offered("bash", &fixture.root, &["rbm", "init", ""])
    );

    // What `status` shows first, then what it draws again, and what it exits
    // with; the rest.
    assert_eq!(
        concat!(
            "--long\n--machine\n--json\n--watch\n--check\n--config\n--user\n--global\n",
            "--color\n--verbose\n--quiet\n--help"
        ),
        offered("bash", &fixture.root, &["rbm", "status", "--"])
    );
    assert_eq!(
        "--watch",
        offered("bash", &fixture.root, &["rbm", "status", "--wa"])
    );
    assert_eq!(
        "--check",
        offered("bash", &fixture.root, &["rbm", "status", "--ch"])
    );
    // What `apply` builds first, then what it waits, then what is stopped for
    // the build, then the rest.
    assert_eq!(
        "--build\n--wait\n--stop\n--no-stop\n--all\n--force\n--dry-run\n--config\n--user\n--global\n--color\n--verbose\n--quiet\n--help",
        offered("bash", &fixture.root, &["rbm", "apply", "--"])
    );
    assert_eq!(
        "--stop",
        offered("bash", &fixture.root, &["rbm", "apply", "--st"])
    );
    assert_eq!(
        "--no-stop",
        offered("bash", &fixture.root, &["rbm", "apply", "--no"])
    );
    assert_eq!(
        "--build",
        offered("bash", &fixture.root, &["rbm", "apply", "--bu"])
    );
    // `install` builds first too, with `i` for it.
    assert_eq!(
        "--build\n--stop\n--no-stop\n--all\n--force\n--dry-run\n--config\n--user\n--global\n--color\n--verbose\n--quiet\n--help",
        offered("bash", &fixture.root, &["rbm", "install", "--"])
    );
    assert_eq!(
        "--wait",
        offered("bash", &fixture.root, &["rbm", "apply", "--wa"])
    );
    // `start` and `restart` build first too.
    for verb in ["start", "restart"] {
        assert_eq!(
            "--build\n--stop\n--no-stop\n--all\n--dry-run\n--config\n--user\n--global\n--color\n--verbose\n--quiet\n--help",
            offered("bash", &fixture.root, &["rbm", verb, "--"])
        );
        assert_eq!(
            "--build",
            offered("bash", &fixture.root, &["rbm", verb, "--bu"])
        );
    }
}

#[test]
fn upgrade_offers_what_it_takes() {
    let fixture = fixture();
    // It works on no file of a workspace, so it offers no scope.
    assert_eq!(
        "--dry-run",
        offered("bash", &fixture.root, &["rbm", "upgrade", "--dr"])
    );
    // The index and the channel, one the beta and one the release.
    assert_eq!(
        "--releases\n--release",
        offered("bash", &fixture.root, &["rbm", "upgrade", "--rel"])
    );
    assert_eq!(
        "--beta",
        offered("bash", &fixture.root, &["rbm", "upgrade", "--b"])
    );
    assert_eq!(
        "",
        offered("bash", &fixture.root, &["rbm", "upgrade", "--u"])
    );
}

#[test]
fn doctor_offers_what_it_takes() {
    let fixture = fixture();
    // It checks a file and the machine, so it takes the file options, and
    // `--json`; it asks nothing and changes nothing, so no switch.
    assert_eq!(
        "--json",
        offered("bash", &fixture.root, &["rbm", "doctor", "--js"])
    );
    assert_eq!(
        "--json\n--config\n--user\n--global\n--color\n--verbose\n--quiet\n--help",
        offered("bash", &fixture.root, &["rbm", "doctor", "--"])
    );
    for refused in ["--dr", "--f", "--a"] {
        assert_eq!(
            "",
            offered("bash", &fixture.root, &["rbm", "doctor", refused]),
            "{refused}"
        );
    }
    // It is a command of its own, offered by its beginning.
    assert_eq!("doctor", offered("bash", &fixture.root, &["rbm", "doc"]));
}

#[test]
fn logs_offers_its_two_options_then_the_file_and_the_common_ones() {
    let fixture = fixture();
    // What the command takes first, then the file it acts on, then what every
    // command takes, and help.
    assert_eq!(
        concat!(
            "--recent\n--lines\n--config\n--user\n--global\n",
            "--color\n--verbose\n--quiet\n--help"
        ),
        offered("bash", &fixture.root, &["rbm", "logs", "--"])
    );
    assert_eq!(
        "-r\n--lines\n-c\n--user\n--global\n--color\n-v\n-q\n-h",
        offered("bash", &fixture.root, &["rbm", "logs", "-"])
    );
    // Where a service belongs, the services and nothing else; the short form
    // `log` completes as `logs` does.
    assert_eq!(
        "ros2-demo-talker",
        offered("bash", &fixture.root, &["rbm", "log", "ros2-demo-t"])
    );
    assert_eq!(
        "--lines",
        offered("bash", &fixture.root, &["rbm", "log", "--li"])
    );
}

#[test]
fn the_commands_over_the_units_offer_the_services_too() {
    let fixture = fixture();

    // One service can be put in place, applied or taken down alone: the names
    // complete as they do after `start`, and after `i`, which is `install`.
    for command in ["install", "apply", "uninstall", "i"] {
        assert_eq!(
            "ros2-demo-talker",
            offered("bash", &fixture.root, &["rbm", command, "ros2-demo-t"]),
            "{command}"
        );
    }

    // As many as named: after one service the others are still offered, and
    // an option by its beginning.
    let rest = offered(
        "bash",
        &fixture.root,
        &["rbm", "uninstall", "ros2-demo-talker", ""],
    );
    for service in ["ros2-demo-listener", "ros2-soem-bringup", "sim-world"] {
        assert!(rest.contains(service), "{service}: {rest}");
    }
    assert!(
        rest.lines().all(|service| !service.starts_with('-')),
        "{rest}"
    );
    assert_eq!(
        "--dry-run",
        offered(
            "bash",
            &fixture.root,
            &["rbm", "uninstall", "sim-world", "--dr"]
        )
    );

    // zsh and fish say what each one is.
    let told = ["sim-world", "ros2 launch sim_bringup world.launch.xml"].join("\t");
    for shell in ["zsh", "fish"] {
        assert_eq!(
            told,
            offered(shell, &fixture.root, &["rbm", "apply", "sim-w"]),
            "{shell}"
        );
    }

    // From the file named on the line, as for any command: a service of the
    // file of the user or of the machine is put in place by name too.
    let config = fixture.root.join("rbm.toml");
    let config = config.to_str().expect("the path is UTF-8");
    assert_eq!(
        "sim-world",
        offered(
            "bash",
            &fixture.outside,
            &["rbm", "--config", config, "install", "sim"]
        )
    );
}

/// A workspace as `rbm init` writes it beside a ROS installation: `demo` of
/// its own under `install/`, once built, and `rclcpp` in the installation,
/// both with something to run. `ament_index_cpp` is in the index with nothing.
fn beside_ros() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().expect("create the fixture");
    let ros = temp.path().join("ros");
    let ws = temp.path().join("ws");
    let index = "share/ament_index/resource_index/packages";
    for directory in [
        ros.join(index),
        ros.join("share/rclcpp/launch"),
        ws.join("install/demo").join(index),
        ws.join("install/demo/lib/demo"),
        ws.join("install/bin"),
    ] {
        fs::create_dir_all(directory).unwrap();
    }
    let node = ws.join("install/demo/lib/demo/talker");
    fs::write(&node, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        ros.join("share/rclcpp/launch/demo.launch.py"),
        "<launch/>\n",
    )
    .unwrap();
    for name in ["rclcpp", "ament_index_cpp"] {
        fs::write(ros.join(index).join(name), "").unwrap();
    }
    fs::write(
        ros.join("setup.bash"),
        format!(
            "export ROS_VERSION=2\nexport AMENT_PREFIX_PATH=\"{}\"\nexport PATH=\"{}:$PATH\"\n",
            ros.display(),
            ros.join("bin").display()
        ),
    )
    .unwrap();
    fs::write(ws.join("install/demo").join(index).join("demo"), "").unwrap();
    fs::write(
        ws.join("install/setup.bash"),
        format!(
            "export AMENT_PREFIX_PATH=\"{}:$AMENT_PREFIX_PATH\"\n",
            ws.join("install/demo").display()
        ),
    )
    .unwrap();
    fs::write(
        ws.join("rbm.toml"),
        format!(
            "[default]\nsource_scripts = [\"{}\", \"install/setup.bash\"]\n",
            ros.join("setup.bash").display()
        ),
    )
    .unwrap();
    (temp, ws)
}

#[test]
fn add_offers_the_packages_of_the_workspace_and_with_external_what_else_is_there() {
    let (_temp, ws) = beside_ros();
    let packages = |typed: &str| offered("bash", &ws, &["rbm", "add", "--external", typed]);

    // The packages of the workspace alone, and with `--external` the rest after
    // them; typed further, as any candidate is.
    assert_eq!("demo", offered("bash", &ws, &["rbm", "add", ""]));
    assert_eq!(concat!("demo", "\n", "rclcpp"), packages(""));
    assert_eq!("rclcpp", packages("rc"));
    // Without `--external`, a package that came with ROS completes as nothing.
    assert_eq!("", offered("bash", &ws, &["rbm", "add", "rc"]));
    // `-e` is the same on the line.
    assert_eq!(
        concat!("demo", "\n", "rclcpp"),
        offered("bash", &ws, &["rbm", "add", "-e", ""])
    );

    // A package with nothing to run is not offered, as the wizard would
    // skip it; zsh and fish are told where each one is from.
    let ros = ws.parent().unwrap().join("ros").display().to_string();
    assert_eq!(
        ["demo\tthis workspace", &format!("rclcpp\tfrom {ros}")].join("\n"),
        offered("zsh", &ws, &["rbm", "add", "--external", ""])
    );
    assert_eq!("", packages("ament"));

    // Never built: nothing of its own, so the options stand in, `--external`
    // among them; with it, what the installation has.
    fs::remove_dir_all(ws.join("install")).unwrap();
    let options = offered("bash", &ws, &["rbm", "add", ""]);
    assert!(
        options.lines().all(|option| option.starts_with('-')),
        "{options}"
    );
    assert!(options.contains("--external"), "{options}");
    assert_eq!("rclcpp", packages(""));
}

#[test]
fn options_are_offered_where_a_service_belongs_only_as_a_last_resort() {
    let fixture = fixture();
    // Where a service belongs, the services and nothing else.
    let services = offered("bash", &fixture.root, &["rbm", "status", ""]);
    assert!(
        services.lines().all(|service| !service.starts_with('-')),
        "{services}"
    );
    // An option is still completed by its beginning.
    assert_eq!(
        "--long",
        offered("bash", &fixture.root, &["rbm", "status", "--lo"])
    );
    // A service that fits nothing is not replaced by the options.
    assert_eq!(
        "",
        offered("bash", &fixture.root, &["rbm", "status", "xyz"])
    );
}

#[test]
fn an_option_offers_its_values_rather_than_more_options() {
    let fixture = fixture();
    let set = |flag: &str, typed: &str| {
        offered("bash", &fixture.root, &["rbm", "set", "ros2", flag, typed])
    };

    // What `--rmw` takes, in the attached form too.
    assert_eq!(
        ["cyclonedds", "fastrtps", "rmw_"].join("\n"),
        set("--rmw", "")
    );
    assert_eq!("cyclonedds", set("--rmw", "c"));
    assert_eq!(
        "--rmw=fastrtps",
        offered("bash", &fixture.root, &["rbm", "set", "ros2", "--rmw=f"])
    );
    assert_eq!("0", set("--domain-id", ""));
    assert_eq!("0\n1", set("--localhost-only", ""));

    // A flag whose value is optional may be followed by another option, and
    // a `-` asks for those.
    assert!(set("--rmw", "-").lines().all(|line| line.starts_with('-')));
    // Nothing fits what was typed: no option stands in for a value.
    assert_eq!("", set("--rmw", "xyz"));
}

/// A package in the sources of a workspace, as colcon finds it: by the name
/// in its manifest.
fn package(directory: &Path, name: &str) {
    fs::create_dir_all(directory).unwrap();
    fs::write(
        directory.join("package.xml"),
        format!("<package><name>{name}</name></package>"),
    )
    .unwrap();
}

#[test]
fn build_offers_the_services_and_after_the_dash_dash_what_colcon_takes() {
    let fixture = fixture();
    package(&fixture.inner, "demo");
    package(&fixture.root.join("src/soem_bringup"), "soem_bringup");
    let build = |words: &[&str]| offered("bash", &fixture.root, words);

    // The services, as wherever a service belongs.
    assert_eq!("ros2-demo-talker", build(&["rbm", "build", "ros2-demo-t"]));

    // What says whether to stop what runs the packages first; `--stop=` takes
    // the services, in the attached form too.
    assert_eq!("--stop", build(&["rbm", "build", "--st"]));
    assert_eq!("--no-stop", build(&["rbm", "build", "--no"]));
    assert_eq!(
        "--stop=ros2-demo-talker\n--stop=ros2-demo-listener\n--stop=ros2-soem-bringup\n--stop=sim-world",
        build(&["rbm", "build", "--stop="])
    );
    assert_eq!("--stop=sim-world", build(&["rbm", "build", "--stop=sim"]));

    // After the `--` the options of `colcon build` that rbm knows, by their
    // beginning: nothing of colcon is taken for a service.
    let options = build(&["rbm", "build", "--", ""]);
    assert!(
        options.lines().all(|option| option.starts_with("--")),
        "{options}"
    );
    assert!(options.contains("--symlink-install"), "{options}");
    assert_eq!(
        "--symlink-install",
        build(&["rbm", "build", "talker", "--", "--sy"])
    );

    // What an option takes: its words, and the packages of the workspace.
    assert_eq!(
        ["parallel", "sequential"].join("\n"),
        build(&["rbm", "build", "--", "--executor", ""])
    );
    assert_eq!(
        ["demo", "soem_bringup"].join("\n"),
        build(&["rbm", "build", "--", "--packages-up-to", ""])
    );
    assert_eq!(
        "soem_bringup",
        build(&["rbm", "build", "--", "--packages-skip", "so"])
    );
    // From the file selected on the line, wherever that is.
    let config = fixture.root.join("rbm.toml");
    assert_eq!(
        "demo",
        offered(
            "bash",
            &fixture.outside,
            &[
                "rbm",
                "-c",
                config.to_str().unwrap(),
                "build",
                "--",
                "--packages-select",
                "d"
            ]
        )
    );

    // zsh and fish are told what an option does.
    assert_eq!(
        "--symlink-install\tUse symlinks instead of copying files where possible",
        offered("zsh", &fixture.root, &["rbm", "build", "--", "--sym"])
    );

    // The value bash hands over apart from its option.
    let value = complete("bash", 5, &["rbm", "build", "--", "--executor", "=", "pa"]);
    assert_eq!("parallel", stdout(&value));
}

#[test]
fn a_workspace_of_catkin_is_offered_the_options_of_catkin() {
    let fixture = fixture();
    package(&fixture.inner, "demo");
    package(&fixture.root.join("src/soem_bringup"), "soem_bringup");

    // Without the directory catkin keeps, colcon builds and its options come.
    assert_eq!(
        "--symlink-install",
        offered("bash", &fixture.root, &["rbm", "build", "--", "--sy"])
    );
    fs::create_dir_all(fixture.root.join(".catkin_tools")).expect("the directory of catkin");
    let build = |words: &[&str]| offered("bash", &fixture.root, words);

    // With it, the options of `catkin build`, by their beginning.
    // The one that starts with what was typed first.
    assert_eq!(
        "--jobs\n--jobserver",
        build(&["rbm", "build", "--", "--jo"])
    );
    assert_eq!("--no-deps", build(&["rbm", "build", "--", "--no-de"]));
    // A word that is no option is a package to build, as is what
    // `--start-with` takes.
    assert_eq!("demo", build(&["rbm", "build", "--", "d"]));
    assert_eq!(
        ["demo", "soem_bringup"].join("\n"),
        build(&["rbm", "build", "--", "--start-with", ""])
    );
    // zsh is told what an option does.
    assert_eq!(
        "--no-deps\tOnly the packages named, not their dependencies",
        offered("zsh", &fixture.root, &["rbm", "build", "--", "--no-d"])
    );
}

#[test]
fn what_the_shell_has_is_offered_to_set() {
    let temp = tempfile::tempdir().expect("create the fixture");
    let set = |flag: &str, environment: &[(&str, &str)]| {
        answer(
            "zsh",
            temp.path(),
            environment,
            &["rbm", "set", "ros2", flag, ""],
        )
    };

    // Each with what tells it apart, and the note that this shell has it.
    assert_eq!(
        [
            ("cyclonedds", "rmw_cyclonedds_cpp, as in this shell"),
            ("fastrtps", "rmw_fastrtps_cpp"),
            ("rmw_", "any implementation by its rmw_* name"),
        ]
        .map(|(value, told)| format!("{value}\t{told}"))
        .join("\n"),
        set("--rmw", &[("RMW_IMPLEMENTATION", "rmw_cyclonedds_cpp")])
    );
    assert_eq!(
        "0\tthe default\n42\tas in this shell",
        set("--domain-id", &[("ROS_DOMAIN_ID", "42")])
    );
    assert_eq!(
        "0\tthe network too\n1\tthis machine only, as in this shell",
        set("--localhost-only", &[("ROS_LOCALHOST_ONLY", "1")])
    );
    // A domain outside the range is not one to offer.
    assert_eq!(
        "0\tthe default",
        set("--domain-id", &[("ROS_DOMAIN_ID", "999")])
    );
}

#[test]
fn set_colcon_offers_on_and_off_and_what_colcon_takes() {
    let temp = tempfile::tempdir().expect("create the fixture");
    let ask = |shell: &str, words: &[&str]| answer(shell, temp.path(), &[], words);

    // The options of `set colcon` after its name.
    let options = ask("bash", &["rbm", "set", "colcon", ""]);
    for option in [
        "--symlink-install",
        "--event-handlers",
        "--executor",
        "--cmake-args",
        "--option",
        "--global",
        "--dry-run",
    ] {
        assert!(options.lines().any(|line| line == option), "{options}");
    }
    // A flag takes on, or off to be taken out of the file again.
    assert_eq!(
        "on\noff",
        ask("bash", &["rbm", "set", "colcon", "--symlink-install", ""])
    );
    assert_eq!(
        concat!(
            "on\tmake it the default",
            "\n",
            "off\ttake it out of the file"
        ),
        ask("zsh", &["rbm", "set", "colcon", "--merge-install", ""])
    );
    // What colcon takes, and off.
    assert_eq!(
        "parallel\nsequential\noff",
        ask("bash", &["rbm", "set", "colcon", "--executor", ""])
    );
    assert_eq!(
        "sequential",
        ask("bash", &["rbm", "set", "colcon", "--executor", "s"])
    );
    assert_eq!(
        "off",
        ask("bash", &["rbm", "set", "colcon", "--cmake-target", "o"])
    );
    // The event handlers, each to switch on and to switch off; what fits is
    // matched by its letters in order, as elsewhere.
    let handlers = ask("bash", &["rbm", "set", "colcon", "--event-handlers", ""]);
    assert!(
        handlers
            .lines()
            .all(|handler| handler.ends_with(['+', '-'])),
        "{handlers}"
    );
    assert!(handlers.contains("console_direct+"), "{handlers}");
    assert_eq!(
        "console_cohesion+\nconsole_cohesion-",
        ask(
            "bash",
            &["rbm", "set", "colcon", "--event-handlers", "console_co"]
        )
    );

    // Any other option by the name its key has in the file, then what it takes.
    let names = ask("bash", &["rbm", "set", "colcon", "--option", ""]);
    for name in [
        "build-base",
        "executor",
        "event-handlers",
        "packages-select",
        "cmake-clean-cache",
        "mixin",
    ] {
        assert!(names.lines().any(|line| line == name), "{names}");
    }
    assert_eq!(
        "on\noff",
        ask(
            "bash",
            &["rbm", "set", "colcon", "--option", "cmake-clean-cache", ""]
        )
    );
    assert_eq!(
        "parallel\nsequential\noff",
        ask(
            "bash",
            &["rbm", "set", "colcon", "--option", "executor", ""]
        )
    );
    assert_eq!(
        "off",
        ask(
            "bash",
            &["rbm", "set", "colcon", "--option", "build-base", "o"]
        )
    );
    assert_eq!(
        "summary+\nsummary-",
        ask(
            "bash",
            &[
                "rbm",
                "set",
                "colcon",
                "--option",
                "event-handlers",
                "summary"
            ]
        )
    );
    // What each does is told as well.
    assert!(
        ask("zsh", &["rbm", "set", "colcon", "--option", ""])
            .contains("build-base\tThe base path for all build directories (default: build)\n"),
        "{}",
        ask("zsh", &["rbm", "set", "colcon", "--option", ""])
    );

    // What the file has set is said to be: by on, and by the value there.
    fs::create_dir_all(temp.path().join(".colcon")).expect("create the directory of colcon");
    fs::write(
        temp.path().join(".colcon/defaults.yaml"),
        concat!(
            "build:\n  symlink-install: true\n  executor: sequential\n",
            "  event-handlers: [console_direct+]\n  cmake-clean-cache: true\n"
        ),
    )
    .expect("write the defaults of colcon");
    let home = temp.path().to_str().expect("the path is UTF-8");
    let in_file = |words: &'static [&'static str]| {
        let mut line = vec!["rbm", "set", "colcon"];
        line.extend_from_slice(words);
        line.push("");
        answer(
            "zsh",
            temp.path(),
            &[
                ("HOME", home),
                ("COLCON_DEFAULTS_FILE", ""),
                ("COLCON_HOME", ""),
            ],
            &line,
        )
    };
    assert_eq!(
        concat!(
            "on\tmake it the default, as in the file",
            "\n",
            "off\ttake it out of the file"
        ),
        in_file(&["--symlink-install"])
    );
    assert_eq!(
        concat!(
            "parallel\tthe default of colcon: every package that can be built at once",
            "\n",
            "sequential\tone package at a time, as in the file",
            "\n",
            "off\ttake it out of the file"
        ),
        in_file(&["--executor"])
    );
    assert_eq!(
        concat!(
            "console_direct+\ton: the output of a package as it comes, as in the file",
            "\nconsole_direct-\toff: the output of a package as it comes\n"
        ),
        in_file(&["--event-handlers"])
            .lines()
            .filter(|line| line.starts_with("console_direct"))
            .map(|line| format!("{line}\n"))
            .collect::<String>()
    );
    assert_eq!(
        concat!(
            "on\tmake it the default, as in the file",
            "\n",
            "off\ttake it out of the file"
        ),
        in_file(&["--option", "cmake-clean-cache"])
    );
    let names = in_file(&["--option"]);
    assert!(
        names.contains(
            "cmake-clean-cache\tRemove the CMake cache before the build, as in the file\n"
        ),
        "{names}"
    );
    assert!(
        names.contains("build-base\tThe base path for all build directories (default: build)\n"),
        "{names}"
    );
}

#[test]
fn set_catkin_offers_on_and_off_and_what_catkin_takes() {
    let fixture = fixture();
    package(&fixture.inner, "demo");
    let ask = |shell: &str, words: &[&str]| answer(shell, &fixture.root, &[], words);

    // The options of `set catkin` after its name.
    let options = ask("bash", &["rbm", "set", "catkin", ""]);
    for option in [
        "--install",
        "--jobs",
        "--buildlist",
        "--cmake-args",
        "--option",
        "--dry-run",
    ] {
        assert!(options.lines().any(|line| line == option), "{options}");
    }
    // A flag takes on, or off for what catkin starts with.
    assert_eq!(
        "on\noff",
        ask("bash", &["rbm", "set", "catkin", "--install", ""])
    );
    assert_eq!(
        concat!(
            "on\ta default of every build",
            "\n",
            "off\twhat catkin starts with"
        ),
        ask("zsh", &["rbm", "set", "catkin", "--isolate-install", ""])
    );
    // As many jobs as cores, no limit, or off.
    let cores = std::thread::available_parallelism().map_or(0, |cores| cores.get());
    assert_eq!(
        format!("{cores}\n0\noff"),
        ask("bash", &["rbm", "set", "catkin", "--jobs", ""])
    );
    // The packages of the workspace, and off.
    assert_eq!(
        "demo\noff",
        ask("bash", &["rbm", "set", "catkin", "--buildlist", ""])
    );
    assert_eq!(
        "off",
        ask("bash", &["rbm", "set", "catkin", "--cmake-args", ""])
    );

    // Every key by the name it has in the file, then what it takes.
    let keys = ask("bash", &["rbm", "set", "catkin", "--option", ""]);
    assert_eq!(21, keys.lines().count(), "{keys}");
    for key in [
        "authors",
        "devel_layout",
        "extends",
        "install",
        "use_env_cache",
        "whitelist",
    ] {
        assert!(keys.lines().any(|line| line == key), "{keys}");
    }
    assert_eq!(
        "linked\nmerged\nisolated\noff",
        ask(
            "bash",
            &["rbm", "set", "catkin", "--option", "devel_layout", ""]
        )
    );
    assert_eq!(
        "on\noff",
        ask(
            "bash",
            &["rbm", "set", "catkin", "--option", "use-env-cache", ""]
        )
    );
    assert_eq!(
        "demo\noff",
        ask(
            "bash",
            &["rbm", "set", "catkin", "--option", "whitelist", ""]
        )
    );
    assert_eq!(
        "off",
        ask(
            "bash",
            &["rbm", "set", "catkin", "--option", "build_space", ""]
        )
    );
    // Another profile of the workspace, for what this one does not set.
    let tools = fixture.root.join(".catkin_tools");
    for profile in ["robot", "default"] {
        fs::create_dir_all(tools.join("profiles").join(profile)).unwrap();
    }
    fs::write(tools.join("profiles/profiles.yaml"), "active: default\n").unwrap();
    assert_eq!(
        "robot\noff",
        ask("bash", &["rbm", "set", "catkin", "--option", "extends", ""])
    );

    // What the file has set is said to be.
    let file = tools.join("profiles/default/config.yaml");
    fs::write(
        &file,
        concat!(
            "authors: []\nblacklist: []\nbuild_space: build\ncatkin_make_args: []\n",
            "cmake_args: []\ndevel_layout: linked\ndevel_space: devel\nextend_path: null\n",
            "extends: null\ninstall: true\ninstall_space: install\nisolate_install: false\n",
            "jobs_args: []\nlicenses:\n- TODO\nlog_space: logs\nmaintainers: []\n",
            "make_args: []\nsource_space: src\nuse_env_cache: false\n",
            "use_internal_make_jobserver: true\nwhitelist:\n- demo\n"
        ),
    )
    .unwrap();
    let in_file = |words: &[&str]| {
        let mut line = vec!["rbm", "set", "catkin"];
        line.extend_from_slice(words);
        line.push("");
        answer("zsh", &fixture.root, &[], &line)
    };
    assert_eq!(
        concat!(
            "on\ta default of every build, as in the file",
            "\n",
            "off\twhat catkin starts with"
        ),
        in_file(&["--install"])
    );
    assert_eq!(
        concat!(
            "demo\tthis workspace, as in the file",
            "\n",
            "off\twhat catkin starts with"
        ),
        in_file(&["--buildlist"])
    );
    let keys = in_file(&["--option"]);
    assert!(
        keys.contains("install\tInstall each package after building it, as in the file\n"),
        "{keys}"
    );
    assert!(
        // The last line of the answer has no end of line.
        keys.contains("whitelist\tThe packages catkin builds, and no others, as in the file"),
        "{keys}"
    );
    // What is what catkin starts with is not said to be set.
    assert!(
        keys.contains("blacklist\tThe packages catkin leaves out\n"),
        "{keys}"
    );
    assert_eq!(
        concat!(
            "linked\twhat catkin starts with, as in the file",
            "\nmerged\tas catkin takes it",
            "\nisolated\tas catkin takes it",
            "\noff\twhat catkin starts with"
        ),
        in_file(&["--option", "devel_layout"])
    );

    // From outside the workspace, the one the line names.
    let config = fixture.root.join("rbm.toml");
    assert_eq!(
        "demo\noff",
        offered(
            "bash",
            &fixture.outside,
            &[
                "rbm",
                "set",
                "catkin",
                "--config",
                config.to_str().unwrap(),
                "--buildlist",
                ""
            ]
        )
    );
}

#[test]
fn only_directories_are_offered_to_root() {
    let fixture = fixture();
    assert_eq!(
        ".\nsrc/",
        offered(
            "bash",
            &fixture.root,
            &["rbm", "set", "completion", "install", "--root", ""]
        )
    );
}

/// Ask the embedded engine for candidates, the way a shell stub does: the
/// word at `index` is the one being completed.
/// Ask the embedded completion engine for candidates, the way a shell stub does.
fn complete(shell: &str, index: usize, words: &[&str]) -> Output {
    program()
        .env("RBM_COMPLETE", shell)
        .env("_CLAP_COMPLETE_INDEX", index.to_string())
        .arg("--")
        .args(words)
        .output()
        .expect("run completion callback")
}

#[test]
fn completion_engine_answers_subcommands_flags_and_values() {
    let subcommand = complete("bash", 1, &["rbm", "sub"]);
    assert!(subcommand.status.success());
    assert_eq!("submodule", stdout(&subcommand));

    let flag = complete("bash", 1, &["rbm", "--col"]);
    assert!(flag.status.success());
    assert_eq!("--color", stdout(&flag));

    // A subcommand of a subcommand, by its beginning, then what it takes.
    let nested_command = complete("bash", 2, &["rbm", "set", "co"]);
    assert_eq!("completion\ncolcon", stdout(&nested_command));
    let wsl = complete("bash", 2, &["rbm", "set", "ws"]);
    assert_eq!("wsl", stdout(&wsl));
    let nested = complete("bash", 3, &["rbm", "set", "completion", ""]);
    assert!(nested.status.success());
    for expected in ["generate", "install", "uninstall"] {
        assert!(
            stdout(&nested).lines().any(|line| line == expected),
            "'{expected}' missing from: {}",
            stdout(&nested)
        );
    }

    let shells = complete("bash", 4, &["rbm", "set", "completion", "generate", ""]);
    assert!(shells.status.success());
    for expected in ["bash", "zsh", "fish"] {
        assert!(
            stdout(&shells).lines().any(|line| line == expected),
            "'{expected}' missing from: {}",
            stdout(&shells)
        );
    }
}

#[test]
fn bash_gets_the_value_of_an_option_joined_to_it_by_an_equal_sign() {
    // bash breaks `--rmw=fa` (after `set ros2`) at the `=` and names the part after it as the
    // word being completed: the engine puts the word together again and
    // answers with that part alone.
    let value = complete("bash", 4, &["rbm", "set", "ros2", "--rmw", "=", "fa"]);
    assert_eq!("fastrtps", stdout(&value));
    let all = complete("bash", 4, &["rbm", "set", "ros2", "--rmw", "=", ""]);
    assert_eq!(["cyclonedds", "fastrtps", "rmw_"].join("\n"), stdout(&all));
    let shell = complete("bash", 3, &["rbm", "--color", "=", "nev"]);
    assert_eq!("never", stdout(&shell));

    // An `=` that is a word of its own is left where it is.
    let own = complete("bash", 3, &["rbm", "status", "=", ""]);
    assert!(own.status.success());
    assert!(!stdout(&own).contains("status="), "{}", stdout(&own));
}

#[test]
fn completion_engine_adds_descriptions_for_zsh_and_fish() {
    let zsh = complete("zsh", 4, &["rbm", "set", "completion", "generate", ""]);
    assert!(zsh.status.success());
    assert!(
        stdout(&zsh).contains("zsh\tZsh (auto-loaded from $fpath)"),
        "zsh candidates were: {}",
        stdout(&zsh)
    );

    let fish = complete("fish", 2, &["rbm", "set", "co"]);
    assert!(fish.status.success());
    assert!(
        stdout(&fish).starts_with("completion\t"),
        "fish candidates were: {}",
        stdout(&fish)
    );
    let zsh = complete("zsh", 2, &["rbm", "set", "ws"]);
    assert_eq!(
        "wsl\tTurn systemd on in WSL: `systemd=true` under `[boot]` in /etc/wsl.conf\n",
        stdout(&zsh)
    );
}
