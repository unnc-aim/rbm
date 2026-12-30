use std::time::Duration;

use super::*;

use crate::cli::ros::config::{Check, ConfigError, Flavour, Policy, Port};

/// The file for systemd, as `rbm init` writes it on Linux.
fn for_systemd(distro: Option<&Distro>, domain: Option<&str>, minimal: bool) -> String {
    template(distro, domain, minimal, Flavour::Systemd)
}

/// The file names no account and no shell: the services run as whoever
/// deploys it, in the shell of that user. The commented examples may
/// still say `user = "root"`.
fn no_account_nor_shell(content: &str) {
    for key in ["user = ", "group = ", "home = ", "shell = "] {
        assert!(
            content.lines().all(|line| !line.starts_with(key)),
            "{key}\n{content}"
        );
    }
}

/// A distribution as `rbm init` would find it, whether or not it is here.
fn distro(name: &str, generation: Generation) -> Distro {
    Distro {
        name: name.to_string(),
        prefix: Path::new(ROS_ROOT).join(name),
        generation,
    }
}

/// The file reads back, and nothing in it runs yet: the examples are
/// comments, so `rbm apply` right after `rbm init` has nothing to do.
fn nothing_running(content: &str) {
    let workspace = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), content).unwrap();
    assert!(workspace.services().is_empty(), "{content}");
    assert!(
        content
            .lines()
            .all(|line| !line.starts_with("[[services]]"))
    );
}

/// After the last setting of `[default]`, only comments follow: a
/// `[[services]]` which `rbm add` appends goes in front of them, as a table of
/// its own.
fn comments_after_the_last_setting(content: &str) {
    let trailing: Vec<&str> = content
        .lines()
        .rev()
        .take_while(|line| line.is_empty() || line.starts_with('#'))
        .collect();
    let last = content
        .lines()
        .rev()
        .nth(trailing.len())
        .expect("a setting");
    // The last setting is `source_scripts`, or `restart_sec` on a machine
    // without a distribution, whose `source_scripts` is an example in a
    // comment. The variables come before both, so that none of the lines
    // offered below them is left for a new service to split.
    assert!(
        ["source_scripts = ", "restart_sec = "]
            .iter()
            .any(|start| last.starts_with(start)),
        "{last}"
    );
    // The comments of the examples, at least a line of them.
    assert!(
        trailing.iter().any(|line| line.starts_with('#')),
        "{content}"
    );
}

/// No inline table runs over several lines: an editor that knows TOML 1.0
/// only, as the TOML extension of VS Code does, reports a newline inside one,
/// so the file writes a table with many keys a key on a line of its own.
/// `rbm` itself reads TOML 1.1, where the other form is allowed too.
fn tables_on_one_line(content: &str) {
    for line in content.lines() {
        assert_eq!(
            line.matches('{').count(),
            line.matches('}').count(),
            "{line}\n{content}"
        );
    }
}

#[test]
fn a_new_file_reads_back_with_what_the_machine_has() {
    let content = for_systemd(Some(&distro("jazzy", Generation::Ros2)), Some("42"), false);
    nothing_running(&content);
    comments_after_the_last_setting(&content);
    tables_on_one_line(&content);
    assert!(
        content.contains("restart = \"on-failure\"\nrestart_sec = 3\n"),
        "{content}"
    );
    // The domain the shell already has goes in as it is, a line of its own.
    assert!(
        content.contains("\nenvironment.ROS_DOMAIN_ID = 42 "),
        "{content}"
    );
    assert!(
        content
            .contains("source_scripts = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]"),
        "{content}"
    );
    // An example of each kind of service, commented, with what it shows.
    for example in [
        "# command = \"ros2 launch foxglove_bridge foxglove_bridge_launch.xml\"",
        "# source_scripts = [\"/opt/ros/jazzy/setup.bash\"]\n# # Stopped, disabled or removed only when named.\n# stop = \"manual\"",
        "# [services.health]\n# start_period_sec = 10\n# [[services.health.checks]]\n# port = 8765",
        "# command = \"ros2 launch soem_bringup bringup.launch.py\"",
        "# options.CapabilityBoundingSet = \"CAP_NET_RAW CAP_NET_ADMIN\"\n# options.AmbientCapabilities = \"CAP_NET_RAW CAP_NET_ADMIN\"\n# # Keys of the [Unit] section, as systemd names them.\n# unit.After = \"docker.service\"",
        "# command = \"ros2 launch infantry_controller infantry_chassis.launch.py\"",
        "# requires = [\"soem-bringup\"]",
        "# command = \"ros2 launch sp_vision_launch sp_vision.launch.py config:=sentry.yaml\"",
        "# options.CPUAffinity = \"1 2 3\"\n# options.Nice = -10\n# options.SupplementaryGroups = \"dialout video\"",
        "# environment = { RCUTILS_COLORIZED_OUTPUT = \"0\" }",
        "# Example of a service that:\n#  - is kept running by `stop = \"manual\"`",
    ] {
        assert!(content.contains(example), "{example}\n{content}");
    }
    assert!(!content.contains("roscore"), "{content}");
    assert!(!content.contains("ROS_IP"), "{content}");
}

/// What the file offers as commented lines, to take in by removing the `# `:
/// the variables read as variables of `[default]`, and the settings of the
/// example services as settings of theirs.
#[test]
fn what_the_file_offers_reads_once_taken_in() {
    for (distro, domain, variables) in [
        (
            Some(distro("jazzy", Generation::Ros2)),
            Some("42"),
            vec![
                ("ROS_DOMAIN_ID", "42"),
                ("ROS_LOCALHOST_ONLY", "1"),
                ("RMW_IMPLEMENTATION", "rmw_cyclonedds_cpp"),
                ("PYTHONUNBUFFERED", "1"),
            ],
        ),
        (
            Some(distro("jazzy", Generation::Ros2)),
            None,
            vec![
                ("ROS_DOMAIN_ID", "0"),
                ("ROS_LOCALHOST_ONLY", "1"),
                ("RMW_IMPLEMENTATION", "rmw_cyclonedds_cpp"),
                ("PYTHONUNBUFFERED", "1"),
            ],
        ),
        (
            Some(distro("noetic", Generation::Ros1)),
            None,
            vec![
                ("ROS_IP", "192.168.1.10"),
                ("ROS_MASTER_URI", "http://192.168.1.10:11311"),
                ("PYTHONUNBUFFERED", "1"),
            ],
        ),
    ] {
        for minimal in [false, true] {
            let content = for_systemd(distro.as_ref(), domain, minimal);
            let text = taken_in(&content, &["[default]"]);
            let defaults = read(&text).unwrap().file.default;
            let set: Vec<(&str, &str)> = defaults
                .environment
                .iter()
                .map(|(key, value)| (key.as_str(), value.0.as_str()))
                .collect();
            assert_eq!(variables, set, "{text}");
        }
    }

    let content = for_systemd(Some(&distro("jazzy", Generation::Ros2)), Some("42"), false);
    let settings = |parts: &[&str]| {
        let text = taken_in(&content, parts);
        read(&text)
            .map(|workspace| workspace.units())
            .map_err(|error| format!("{}\n{text}", error.message))
    };
    let own = |parts: &[&str]| settings(parts).map(|mut units| units.remove(0));

    let soem = own(&["soem-bringup"]).unwrap();
    assert_eq!(
        vec![
            (
                "CapabilityBoundingSet".to_string(),
                "CAP_NET_RAW CAP_NET_ADMIN".to_string()
            ),
            (
                "AmbientCapabilities".to_string(),
                "CAP_NET_RAW CAP_NET_ADMIN".to_string()
            ),
        ],
        soem.options
    );
    let bridge = own(&["foxglove-bridge"]).unwrap();
    assert_eq!(Policy::Manual, bridge.stop);
    // What makes it healthy reads back too.
    let health = bridge
        .health
        .expect("the example says what makes it healthy");
    assert_eq!(Duration::from_secs(10), health.start_period());
    assert_eq!(vec![Check::Port(Port::Local(8765))], health.checks);
    assert_eq!(
        vec![("After".to_string(), vec!["docker.service".to_string()])],
        soem.unit_keys
    );
    let vision = own(&["sp-vision-autoaim"]).unwrap();
    assert_eq!(
        vec![
            ("CPUAffinity".to_string(), "1 2 3".to_string()),
            ("Nice".to_string(), "-10".to_string()),
            (
                "SupplementaryGroups".to_string(),
                "dialout video".to_string()
            ),
        ],
        vision.options
    );
    // The variables of the service come on top of those of `[default]`.
    assert_eq!(
        vec![
            ("ROS_DOMAIN_ID".to_string(), "42".to_string()),
            ("RCUTILS_COLORIZED_OUTPUT".to_string(), "0".to_string()),
        ],
        vision.environment
    );
    assert_eq!(
        ("always".to_string(), "10".to_string()),
        (vision.restart, vision.restart_sec)
    );

    // The chassis needs the one it requires in the file too.
    assert!(
        own(&["infantry-chassis"])
            .unwrap_err()
            .contains("requires soem-bringup, which is not defined")
    );
    let units = settings(&["soem-bringup", "infantry-chassis"]).unwrap();
    let chassis = units
        .into_iter()
        .find(|unit| unit.name == "infantry-chassis")
        .unwrap();
    assert_eq!(vec!["soem-bringup.service".to_string()], chassis.requires);
    assert_eq!((Policy::Manual, false), (chassis.start, chassis.enable));
}

fn read(text: &str) -> Result<Workspace, ConfigError> {
    Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text)
}

/// The settings of the file, with the variables of `[default]` taken in when
/// `parts` says `"[default]"`, and then the example services it names, each
/// with its lines taken in, in the order of the file.
fn taken_in(content: &str, parts: &[&str]) -> String {
    let at = content.find("\n[default]\n").unwrap() + 1;
    let (head, rest) = content.split_at(at);
    let end = rest.find("\n\n").unwrap_or(rest.len());
    let (table, examples) = rest.split_at(end);
    let table = if parts.contains(&"[default]") {
        table.replace("\n# environment.", "\nenvironment.")
    } else {
        table.to_string()
    };
    let mut text = format!("{head}{table}\n");
    for part in parts.iter().filter(|part| **part != "[default]") {
        let at = examples
            .find(&format!("# [[services]]\n# name = \"{part}\"\n"))
            .unwrap();
        for line in examples[at..].lines() {
            // A bare `#` ends an example; the last one ends with the file.
            if line.trim() == "#" {
                break;
            }
            text.push_str(line.strip_prefix("# ").unwrap_or(line));
            text.push('\n');
        }
    }
    text
}

#[test]
fn a_ros1_distribution_gets_a_devel_space_and_a_master() {
    let content = for_systemd(Some(&distro("noetic", Generation::Ros1)), Some("42"), false);
    nothing_running(&content);
    comments_after_the_last_setting(&content);
    assert!(
        content.contains("source_scripts = [\"/opt/ros/noetic/setup.bash\", \"devel/setup.bash\"]"),
        "{content}"
    );
    // A domain is ROS 2's, and so is `rbm set`; ROS 1 is told where to find
    // the master.
    assert!(
        content.contains("\n# environment.ROS_IP = \"192.168.1.10\" "),
        "{content}"
    );
    assert!(!content.contains("ROS_DOMAIN_ID"), "{content}");
    assert!(!content.contains("rbm set"), "{content}");
    assert!(content.contains("# command = \"roscore\""), "{content}");
    // The master comes first, and the rest is the same as in ROS 2, with the
    // commands as ROS 1 writes them.
    let master = content.find("# name = \"roscore\"").unwrap();
    let rest = content.find("# Example of a service that:").unwrap();
    assert!(master < rest, "{content}");
    assert!(
        content.contains("# command = \"roslaunch foxglove_bridge foxglove_bridge.launch\""),
        "{content}"
    );
    assert!(
        content.contains("# source_scripts = [\"/opt/ros/noetic/setup.bash\"]"),
        "{content}"
    );
    assert!(
        content.contains("# requires = [\"soem-bringup\"]"),
        "{content}"
    );
}

#[test]
fn without_a_distribution_the_source_scripts_line_is_left_as_an_example() {
    let content = for_systemd(None, None, false);
    nothing_running(&content);
    comments_after_the_last_setting(&content);
    assert!(
        content.contains(
            "# source_scripts = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]",
        ),
        "{content}"
    );
    assert!(
        content.contains("\n# environment.ROS_DOMAIN_ID = 0 "),
        "{content}"
    );
    // Without a domain in the shell, no variable is set: the ones offered
    // are under a comment, and the file ends on the examples of the services.
    assert!(!content.contains("\nenvironment."), "{content}");
    assert!(
        content.ends_with("# environment = { RCUTILS_COLORIZED_OUTPUT = \"0\" }\n"),
        "{content}"
    );
}

/// The file names no account and no shell, so that it means the same for
/// whoever deploys it, and says where both come from.
#[test]
fn a_new_file_names_no_account_nor_shell() {
    for minimal in [false, true] {
        let content = for_systemd(
            Some(&distro("jazzy", Generation::Ros2)),
            Some("42"),
            minimal,
        );
        no_account_nor_shell(&content);
        assert!(
            content.contains("services run as whoever deploys this file"),
            "{content}"
        );
    }
}

#[test]
fn a_minimal_file_says_what_there_is_to_edit_and_nothing_more() {
    let content = for_systemd(Some(&distro("jazzy", Generation::Ros2)), Some("42"), true);
    nothing_running(&content);
    tables_on_one_line(&content);
    // The sections as in the full file, and the file ends on the last of
    // them: a service of `rbm add` goes after it.
    assert!(
        content.contains("restart = \"on-failure\"\nrestart_sec = 3\n"),
        "{content}"
    );
    assert!(
        content
            .contains("source_scripts = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]"),
        "{content}"
    );
    assert!(
        content.ends_with(
            "source_scripts = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]\n"
        ),
        "{content}"
    );
    // One service with every key, as a comment.
    for key in [
        "# command = \"ros2 launch robot_bringup robot.launch.py\"",
        "# requires = [\"power\"]",
        "# options.CPUAffinity = \"2 3\"\n# options.Nice = -10",
        "# unit.After = \"docker.service\"",
        "# user = \"root\"",
        "# source_scripts = [\"/opt/ros/jazzy/setup.bash\"]",
        "# restart = \"always\"",
        "# restart_sec = 10",
        "# start = \"manual\"",
        "# stop = \"manual\"",
        "# enable = true",
        "# environment.KEY = \"value\"",
        "# [services.health]\n# start_period_sec = 10\n# [[services.health.checks]]\n# port = 8765",
    ] {
        assert!(content.contains(key), "{key}\n{content}");
    }
    // None of what the full file says beyond that.
    for absent in [
        "# Notes:",
        "Example of a service that:",
        "[systemd]",
        "foxglove_bridge",
        "# dir = ",
    ] {
        assert!(!content.contains(absent), "{absent}\n{content}");
    }
    // Under seventy lines, half of the full file.
    assert!(
        content.lines().count() < 70,
        "{} lines",
        content.lines().count()
    );

    // What the settings say is read back like the full file's, and a service
    // goes after them, with a domain in the shell and without.
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("rbm.toml");
    let talker = || edit::Entry {
        name: "talker".to_string(),
        command: "ros2 run demo_nodes_cpp talker".to_string(),
        description: None,
        source_scripts: None,
    };
    for domain in [Some("42"), None] {
        let content = for_systemd(Some(&distro("jazzy", Generation::Ros2)), domain, true);
        std::fs::write(&path, &content).unwrap();
        edit::write_services(&path, &[(talker(), false)]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(&content), "{text}");
        assert_eq!(
            1,
            Workspace::parse(root.path(), &path, &text)
                .unwrap()
                .services()
                .len()
        );
    }
    // The commented list of submodules is filled in its place here too.
    assert!(edit::register_submodule(&path, "driver").unwrap());
    let registered = std::fs::read_to_string(&path).unwrap();
    assert!(
        registered.contains("# the commands run here cover them too.\nsubmodules = [\"driver\"]\n"),
        "{registered}"
    );
}

#[test]
fn a_minimal_file_for_ros1_starts_with_a_master() {
    let content = for_systemd(Some(&distro("noetic", Generation::Ros1)), None, true);
    nothing_running(&content);
    assert!(
        content
            .ends_with("source_scripts = [\"/opt/ros/noetic/setup.bash\", \"devel/setup.bash\"]\n"),
        "{content}"
    );
    assert!(
        content.contains("\n# environment.ROS_IP = \"192.168.1.10\" "),
        "{content}"
    );
    assert!(
        content.contains("# command = \"roslaunch robot_bringup robot.launch\""),
        "{content}"
    );
    // The master comes first, and the rest is as in ROS 2.
    let master = content.find("# name = \"roscore\"").unwrap();
    let example = content.find("# name = \"bringup\"").unwrap();
    assert!(master < example, "{content}");
}

#[test]
fn the_services_of_add_and_the_submodules_land_where_they_belong() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("rbm.toml");
    let content = for_systemd(Some(&distro("jazzy", Generation::Ros2)), Some("42"), false);
    std::fs::write(&path, &content).unwrap();

    // A service of `rbm add` comes after the settings, before the examples,
    // which stay as they are.
    let talker = edit::Entry {
        name: "talker".to_string(),
        command: "ros2 run demo_nodes_cpp talker".to_string(),
        description: None,
        source_scripts: None,
    };
    edit::write_services(&path, &[(talker, false)]).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        content.replacen(
            "source_scripts = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]\n",
            "source_scripts = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]\n\
             \n[[services]]\nname = \"talker\"\n\
             command = \"ros2 run demo_nodes_cpp talker\"\n",
            1
        ),
        text
    );
    let units = Workspace::parse(root.path(), &path, &text).unwrap();
    assert_eq!(1, units.services().len(), "{text}");

    // A registered submodule fills the commented list in its place, which
    // comes back as the last one is taken out.
    let before = std::fs::read_to_string(&path).unwrap();
    assert!(edit::register_submodule(&path, "driver").unwrap());
    let registered = std::fs::read_to_string(&path).unwrap();
    assert!(
        registered
            .contains("# the commands run here cover them too.\nsubmodules = [\"driver\"]\n\n"),
        "{registered}"
    );
    assert!(!registered.contains("# submodules = ["), "{registered}");
    assert!(edit::unregister_submodule(&path, "driver").unwrap());
    let after = std::fs::read_to_string(&path).unwrap();
    assert_eq!(before, after, "the list came back as it was");
}

/// The file for launchd: the commands and `[default]` of the one for systemd,
/// and in place of what systemd takes, what launchd does.
#[test]
fn a_file_for_launchd_says_what_launchd_takes() {
    for minimal in [false, true] {
        let content = template(
            Some(&distro("jazzy", Generation::Ros2)),
            Some("42"),
            minimal,
            Flavour::Launchd,
        );
        nothing_running(&content);
        tables_on_one_line(&content);
        no_account_nor_shell(&content);
        assert!(
            content.contains("# Services of this workspace as launchd daemons."),
            "{content}"
        );
        // Nothing of what only systemd takes, the journal among it.
        for absent in [
            "[systemd]",
            "as systemd",
            ".service",
            "[Service]",
            "options",
        ] {
            assert!(!content.contains(absent), "{absent}\n{content}");
        }
        assert!(
            content.contains("a Python node prints to its log at once"),
            "{content}"
        );
    }
    let content = template(
        Some(&distro("jazzy", Generation::Ros2)),
        Some("42"),
        false,
        Flavour::Launchd,
    );
    comments_after_the_last_setting(&content);
    assert!(
        content.contains(
            "[launchd]\nplist_dir = \"/Library/LaunchDaemons\"\nlog_dir = \"/Library/Logs/rbm\"\n"
        ),
        "{content}"
    );
    for said in [
        "# 1) each [[services]] becomes <name>.plist, a daemon called <name>, needs only",
        "# 2) a service can list `requires`, the services of this file that must be up\n#    first: `rbm apply` starts them before it.",
        "#   rbm install         write the plists; nothing is started",
        "# 10) What a service prints goes to /Library/Logs/rbm/<name>.log, which `rbm logs`",
        "# command = \"ros2 launch foxglove_bridge foxglove_bridge_launch.xml\"",
        "# command = \"ros2 launch soem_bringup bringup.launch.py\"",
        "# # Runs as root, in place of whoever deploys this file.\n# user = \"root\"",
        "# requires = [\"soem-bringup\"]",
        "# restart = \"always\"\n# restart_sec = 10",
        "# environment = { RCUTILS_COLORIZED_OUTPUT = \"0\" }",
    ] {
        assert!(content.contains(said), "{said}\n{content}");
    }
    // What it offers reads back as a file for launchd: the section is the
    // head of the file, which `taken_in` keeps.
    let taken = |parts: &[&str]| read(&taken_in(&content, parts));
    let of = |parts: &[&str]| {
        taken(parts)
            .map(|workspace| workspace.units())
            .map_err(|error| format!("{}\n{}", error.message, taken_in(&content, parts)))
    };
    assert!(of(&["[default]"]).is_ok());
    let bridge = of(&["foxglove-bridge"]).unwrap().remove(0);
    assert_eq!(
        (Flavour::Launchd, Policy::Manual),
        (bridge.flavour, bridge.stop)
    );
    let soem = of(&["soem-bringup"]).unwrap().remove(0);
    assert_eq!("root", soem.user);
    assert!(soem.options.is_empty());
    let vision = of(&["sp-vision-autoaim"]).unwrap().remove(0);
    assert_eq!(
        ("always".to_string(), "10".to_string()),
        (vision.restart, vision.restart_sec)
    );
    let units = of(&["soem-bringup", "infantry-chassis"]).unwrap();
    let chassis = units
        .into_iter()
        .find(|unit| unit.name == "infantry-chassis")
        .unwrap();
    assert_eq!(vec!["soem-bringup".to_string()], chassis.requires);

    // ROS 1: told where to find a machine, with a master first, and no `rbm set`.
    let content = template(
        Some(&distro("noetic", Generation::Ros1)),
        None,
        false,
        Flavour::Launchd,
    );
    assert!(
        content.contains("# 9) What a service prints goes to /Library/Logs/rbm/<name>.log"),
        "{content}"
    );
    assert!(!content.contains("rbm set"), "{content}");
    assert!(content.contains("# command = \"roscore\""), "{content}");
}

/// A distribution on disk, with or without the package of the demo nodes:
/// its directory is kept for as long as the test needs it.
fn on_disk(
    kept: &mut Vec<tempfile::TempDir>,
    name: &str,
    generation: Generation,
    demo: bool,
) -> Distro {
    let temp = tempfile::TempDir::new().unwrap();
    let prefix = temp.path().join(name);
    std::fs::create_dir_all(prefix.join("share")).unwrap();
    std::fs::write(prefix.join("setup.bash"), "").unwrap();
    if demo {
        std::fs::create_dir_all(prefix.join("share").join(demo::DEMO_PACKAGE)).unwrap();
    }
    kept.push(temp);
    Distro {
        name: name.to_string(),
        prefix,
        generation,
    }
}

#[test]
fn the_demo_file_holds_the_two_nodes_under_systemd_and_under_launchd() {
    for flavour in [Flavour::Systemd, Flavour::Launchd] {
        let file = demo::demo(Path::new("/opt/ros/jazzy/setup.bash"), flavour);
        let workspace =
            Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), &file).unwrap();
        let services = workspace.services();
        assert_eq!(2, services.len(), "{file}");
        assert_eq!("talker", services[0].name);
        assert_eq!("ros2 run demo_nodes_py talker", services[0].command);
        assert_eq!("listener", services[1].name);
        assert_eq!("ros2 run demo_nodes_py listener", services[1].command);
        assert_eq!(
            Some(&"ROS 2 demo: hears what the talker says".to_string()),
            services[1].description.as_ref()
        );
        // What every service takes is the setup script of the ROS found.
        assert_eq!(
            vec![PathBuf::from("/opt/ros/jazzy/setup.bash")],
            workspace.source_scripts()
        );
        // Nothing else: no tour, no other example, no account.
        no_account_nor_shell(&file);
        assert_eq!(2, file.matches("[[services]]").count(), "{file}");
        assert!(!file.contains("# [[services]]"), "{file}");
        assert!(!file.contains("foxglove"), "{file}");
        let manager = match flavour {
            Flavour::Launchd => "launchd daemons",
            Flavour::Systemd => "systemd units",
        };
        assert!(
            file.starts_with(&format!("# The demo nodes of ROS 2 as {manager}")),
            "{file}"
        );
    }
}

#[test]
fn the_demo_is_refused_where_the_ros_found_has_not_the_package() {
    let mut kept = Vec::new();
    let jazzy = on_disk(&mut kept, "jazzy", Generation::Ros2, true);
    assert!(demo::refused(&jazzy).is_none());
    let written = content(Kind::Demo, Some(&jazzy), None, Flavour::Systemd).unwrap();
    // What every service takes is the setup script of that distribution.
    assert!(
        written.contains(&format!(
            "source_scripts = [\"{}\"]",
            jazzy.setup_script().display()
        )),
        "{written}"
    );

    // A ROS 2 without the package: the way to it, by the distro's name.
    let humble = on_disk(&mut kept, "humble", Generation::Ros2, false);
    let error = demo::refused(&humble).unwrap();
    assert_eq!(
        "the demo needs the package demo_nodes_py, which this ROS does not have",
        error.message()
    );
    assert_eq!(
        Some("sudo apt install ros-humble-demo-nodes-py"),
        error.help_text()
    );
    assert_eq!(101, error.exit_code());
    assert!(
        content(Kind::Demo, Some(&humble), None, Flavour::Systemd).is_err(),
        "refused before anything is written"
    );

    // ROS 1 has no demo nodes of ROS 2, whatever else it has.
    let noetic = on_disk(&mut kept, "noetic", Generation::Ros1, false);
    assert_eq!(
        Some("the demo nodes are ROS 2's: install a ROS 2 distribution, then rerun"),
        demo::refused(&noetic).unwrap().help_text()
    );

    // No distribution at all.
    let error = content(Kind::Demo, None, None, Flavour::Systemd).unwrap_err();
    assert_eq!(
        "the demo needs ROS 2, and no distribution was found",
        error.message()
    );
    assert_eq!(101, error.exit_code());
}
