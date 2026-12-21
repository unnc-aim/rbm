use super::*;

fn identity() -> Identity {
    Identity {
        user: "ros".to_string(),
        group: "robots".to_string(),
        home: PathBuf::from("/home/ros"),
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

#[test]
fn a_new_file_reads_back_with_what_the_machine_has() {
    let content = template(
        &identity(),
        Some(&distro("jazzy", Generation::Ros2)),
        Some("42"),
    );
    Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), &content).unwrap();
    assert!(
        content.contains("user = \"ros\"\ngroup = \"robots\"\nhome = \"/home/ros\"\n"),
        "{content}"
    );
    // The domain the shell already has goes in as it is.
    assert!(
        content.contains("[environment]\nROS_DOMAIN_ID = 42\n"),
        "{content}"
    );
    assert!(
        content.contains("setup = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]"),
        "{content}"
    );
    assert!(content.contains("# command = \"ros2 launch robot_bringup robot.launch.py\""));
    assert!(!content.contains("roscore"), "{content}");
}

#[test]
fn a_ros1_distribution_gets_a_devel_space_and_a_master() {
    let content = template(
        &identity(),
        Some(&distro("noetic", Generation::Ros1)),
        Some("42"),
    );
    Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), &content).unwrap();
    assert!(
        content.contains("setup = [\"/opt/ros/noetic/setup.bash\", \"devel/setup.bash\"]"),
        "{content}"
    );
    // A domain is ROS 2's; ROS 1 is told where to find the master.
    assert!(
        content.contains("For example ROS_IP = 192.168.1.10"),
        "{content}"
    );
    assert!(!content.contains("ROS_DOMAIN_ID"), "{content}");
    // Nothing but services get appended after an empty table.
    assert!(content.ends_with("[environment]\n"), "{content}");
    assert!(content.contains("# command = \"roscore\""), "{content}");
    assert!(
        content.contains("# command = \"roslaunch robot_bringup robot.launch\""),
        "{content}"
    );
    assert!(content.contains("# requires = [\"roscore\"]"), "{content}");
}

#[test]
fn without_a_distribution_the_setup_line_is_left_as_an_example() {
    let content = template(&identity(), None, None);
    Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), &content).unwrap();
    assert!(content.contains("# setup = ["), "{content}");
    assert!(
        content.contains("For example ROS_DOMAIN_ID = 0"),
        "{content}"
    );
}
