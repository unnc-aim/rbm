use super::*;

fn identity() -> Identity {
    Identity {
        user: "ros".to_string(),
        group: "robots".to_string(),
        home: PathBuf::from("/home/ros"),
        shell: PathBuf::from("/bin/bash"),
        owner: None,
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
/// comments, so `sudo rbm apply` right after `rbm init` has nothing to do.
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
    // The last setting is the `environment`, or `restart_sec` on a machine
    // without a distribution, whose `source_scripts` is an example in a comment.
    assert!(
        ["environment = ", "restart_sec = "]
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

#[test]
fn a_new_file_reads_back_with_what_the_machine_has() {
    let content = template(
        &identity(),
        Some(&distro("jazzy", Generation::Ros2)),
        Some("42"),
        false,
    );
    nothing_running(&content);
    comments_after_the_last_setting(&content);
    assert!(
        content.contains(
            "user = \"ros\"\ngroup = \"robots\"\nhome = \"/home/ros\"\nshell = \"/bin/bash\"\n"
        ),
        "{content}"
    );
    // The domain the shell already has goes in as it is.
    assert!(
        content.contains("environment = { ROS_DOMAIN_ID = 42 }\n"),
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
        "# command = \"ros2 launch soem_bringup bringup.launch.py\"",
        "# options = { CapabilityBoundingSet = \"CAP_NET_RAW CAP_NET_ADMIN\", AmbientCapabilities = \"CAP_NET_RAW CAP_NET_ADMIN\" }",
        "# command = \"ros2 launch infantry_controller infantry_chassis.launch.py\"",
        "# requires = [\"soem-bringup\"]",
        "# command = \"ros2 launch sp_vision_launch sp_vision.launch.py config:=sentry.yaml\"",
        "# options = { CPUAffinity = \"1 2 3\" }",
        "# Example of a service that:\n#  - is kept running by `stop = \"manual\"`",
    ] {
        assert!(content.contains(example), "{example}\n{content}");
    }
    assert!(!content.contains("roscore"), "{content}");
    assert!(!content.contains("ROS_IP"), "{content}");
}

#[test]
fn a_ros1_distribution_gets_a_devel_space_and_a_master() {
    let content = template(
        &identity(),
        Some(&distro("noetic", Generation::Ros1)),
        Some("42"),
        false,
    );
    nothing_running(&content);
    comments_after_the_last_setting(&content);
    assert!(
        content.contains("source_scripts = [\"/opt/ros/noetic/setup.bash\", \"devel/setup.bash\"]"),
        "{content}"
    );
    // A domain is ROS 2's, and so is `rbm set`; ROS 1 is told where to find
    // the master.
    assert!(
        content.contains("For example ROS_IP = 192.168.1.10"),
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
    let content = template(&identity(), None, None, false);
    nothing_running(&content);
    comments_after_the_last_setting(&content);
    assert!(
        content.contains(
            "# source_scripts = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]",
        ),
        "{content}"
    );
    assert!(
        content.contains("For example ROS_DOMAIN_ID = 0"),
        "{content}"
    );
    // Without a domain in the shell, the `environment` is an empty table
    // under the example, and the file ends on the examples of the services.
    assert!(content.contains("environment = {}\n"), "{content}");
    assert!(
        content.ends_with("# environment = { RCUTILS_COLORIZED_OUTPUT = \"0\" }\n"),
        "{content}"
    );
}

#[test]
fn a_minimal_file_says_what_there_is_to_edit_and_nothing_more() {
    let content = template(
        &identity(),
        Some(&distro("jazzy", Generation::Ros2)),
        Some("42"),
        true,
    );
    nothing_running(&content);
    // The sections as in the full file, and the file ends on the last of
    // them: a service of `rbm add` goes after it.
    assert!(
        content.contains(
            "user = \"ros\"\ngroup = \"robots\"\nhome = \"/home/ros\"\nshell = \"/bin/bash\"\n"
        ),
        "{content}"
    );
    assert!(
        content
            .contains("source_scripts = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]"),
        "{content}"
    );
    assert!(
        content.ends_with("environment = { ROS_DOMAIN_ID = 42 }\n"),
        "{content}"
    );
    // One service with every key, as a comment.
    for key in [
        "# command = \"ros2 launch robot_bringup robot.launch.py\"",
        "# requires = [\"power\"]",
        "# options = { CPUAffinity = \"2 3\" }",
        "# user = \"root\"",
        "# source_scripts = [\"/opt/ros/jazzy/setup.bash\"]",
        "# restart = \"always\"",
        "# restart_sec = 10",
        "# start = \"manual\"",
        "# stop = \"manual\"",
        "# enable = true",
        "# environment = { KEY = \"value\" }",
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
    assert!(
        content.lines().count() < 60,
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
        let content = template(
            &identity(),
            Some(&distro("jazzy", Generation::Ros2)),
            domain,
            true,
        );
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
    let content = template(
        &identity(),
        Some(&distro("noetic", Generation::Ros1)),
        None,
        true,
    );
    nothing_running(&content);
    assert!(content.ends_with("environment = {}\n"), "{content}");
    assert!(
        content.contains("For example ROS_IP = 192.168.1.10"),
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
    let content = template(
        &identity(),
        Some(&distro("jazzy", Generation::Ros2)),
        Some("42"),
        false,
    );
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
            "environment = { ROS_DOMAIN_ID = 42 }\n",
            "environment = { ROS_DOMAIN_ID = 42 }\n\n[[services]]\nname = \"talker\"\n\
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

/// A bash with processes under it, as `script` says, ending in one that
/// waits and whose pid the script prints. The shell waits for it too, so
/// that it stays the one at the top.
#[cfg(target_os = "linux")]
fn under(script: &str) -> (std::process::Child, u32) {
    let mut shell = std::process::Command::new("/bin/bash")
        // Last on the line, so that bash forks for the script instead of
        // taking its place.
        .args(["-c", &format!("{script}; :; wait")])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut printed = String::new();
    let stdout = shell.stdout.take().unwrap();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut printed).unwrap();
    let pid: u32 = printed.trim().parse().unwrap();
    (shell, pid)
}

#[cfg(target_os = "linux")]
fn end(mut shell: std::process::Child, under: u32) {
    shell.kill().unwrap();
    shell.wait().unwrap();
    std::process::Command::new("kill")
        .arg(under.to_string())
        .status()
        .unwrap();
}

/// Who called a process is read off `/proc`: the program of the one above.
#[cfg(target_os = "linux")]
#[test]
fn the_caller_is_the_program_of_the_process_above() {
    // A shell with a process under it, whose pid it prints.
    let (shell, under) = under("sleep 30 & printf '%s\\n' \"$!\"");
    assert_eq!(
        std::fs::canonicalize("/bin/bash").ok(),
        caller(under),
        "bash called it"
    );
    end(shell, under);
    // A process that is not there has none.
    assert_eq!(None, caller(u32::MAX));
}

/// sudo runs a command through one or two of its processes: the shell that
/// ran sudo is above them all.
#[cfg(target_os = "linux")]
#[test]
fn the_caller_is_what_ran_sudo() {
    let root = tempfile::tempdir().unwrap();
    // Two programs by the name of sudo, each running the next one, as the
    // two of sudo in a terminal do.
    let sudo = |at: &str| {
        let path = root.path().join(at).join("sudo");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy("/bin/bash", &path).unwrap();
        path
    };
    let inner = root.path().join("inner.sh");
    std::fs::write(&inner, "sleep 30 & printf '%s\\n' \"$!\"\nwait\n").unwrap();
    let outer = root.path().join("outer.sh");
    std::fs::write(
        &outer,
        format!("{} {}; :\n", sudo("b").display(), inner.display()),
    )
    .unwrap();
    let (shell, under) = under(&format!("{} {}", sudo("a").display(), outer.display()));

    assert_eq!(
        std::fs::canonicalize("/bin/bash").ok(),
        caller(under),
        "bash ran sudo, twice"
    );
    end(shell, under);
}
