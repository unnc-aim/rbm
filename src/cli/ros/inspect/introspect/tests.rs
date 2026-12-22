use std::os::unix::fs::PermissionsExt;

use tempfile::TempDir;

use super::*;

#[test]
fn executables_are_the_last_word_of_each_line_once() {
    let output = concat!(
        "demo talker",
        "\n",
        "demo listener",
        "\n",
        "demo talker",
        "\n\n",
        "ros2 bag",
        "\n"
    );
    assert_eq!(
        ["talker", "listener", "bag"].map(str::to_string).to_vec(),
        parse_executables(output)
    );
    assert!(parse_executables("").is_empty());
}

const JAZZY: &str = "Arguments (pass arguments as '<name>:=<value>'):\n\n    'robot_name':\n        no description given\n        (default: 'anymal_c')\n\n    'count':\n        a number, 0 for ever\n        (default: 5)\n\n    'urdfFile':\n        the model to show\n";

#[test]
fn jazzy_lists_an_argument_on_its_own_line_with_its_default_below() {
    assert_eq!(
        vec![
            Argument {
                name: "robot_name".to_string(),
                default: Some("anymal_c".to_string()),
                description: String::new(),
            },
            Argument {
                name: "count".to_string(),
                default: Some("5".to_string()),
                description: "a number, 0 for ever".to_string(),
            },
            Argument {
                name: "urdfFile".to_string(),
                default: None,
                description: "the model to show".to_string(),
            },
        ],
        parse_show_args(JAZZY)
    );
}

const HUMBLE: &str = "Arguments (pass arguments as '<name>:=<value>'):\n\n  'background_r':\n      Red color value (0-255) for background. Default: 40\n\n  'use_sim_time':  no description given\n\n  't':  a text default value: 'x y'\n\n  'bagfile':\n      no description given\n      (default value: '')\n";

#[test]
fn other_releases_spell_the_default_differently() {
    let parsed = parse_show_args(HUMBLE);
    let (red, time, text, bagfile) = (&parsed[0], &parsed[1], &parsed[2], &parsed[3]);
    assert_eq!(Some("40".to_string()), red.default);
    assert_eq!("Red color value (0-255) for background.", red.description);
    // On the line of its name, and without a default: it has to be given.
    assert_eq!(None, time.default);
    assert_eq!(String::new(), time.description);
    assert_eq!(Some("x y".to_string()), text.default);
    assert_eq!("a text", text.description);
    // An empty default is a default: the argument may be left out.
    assert_eq!(Some(String::new()), bagfile.default);
    assert_eq!(4, parsed.len());
}

#[test]
fn a_launch_file_without_arguments_gives_none() {
    let output = "Arguments (pass arguments as '<name>:=<value>'):\n\n  No arguments.\n";
    assert!(parse_show_args(output).is_empty());
}

const NOETIC: &str = "Required Arguments:\n  doc_xml: Line one <b>bold</b> and more\n  empty: undocumented\nOptional Arguments:\n  number (default \"5\"): undocumented\n  with_space (default \"hello world\"): Two words: and a colon\n";

#[test]
fn noetic_lists_what_has_to_be_given_apart_from_the_rest() {
    assert_eq!(
        vec![
            Argument {
                name: "doc_xml".to_string(),
                default: None,
                description: "Line one <b>bold</b> and more".to_string(),
            },
            Argument {
                name: "empty".to_string(),
                default: None,
                description: String::new(),
            },
            Argument {
                name: "number".to_string(),
                default: Some("5".to_string()),
                description: String::new(),
            },
            Argument {
                name: "with_space".to_string(),
                default: Some("hello world".to_string()),
                description: "Two words: and a colon".to_string(),
            },
        ],
        parse_ros_args(NOETIC)
    );
    // Nothing to ask, and a required section whose text looks like a default.
    assert!(parse_ros_args("No arguments.\n").is_empty());
    let trick = "Required Arguments:\n  use (default \"x\") here: undocumented\n";
    assert_eq!(
        Some("use (default \"x\") here".to_string()),
        parse_ros_args(trick)
            .first()
            .map(|argument| argument.name.clone())
    );
}

#[test]
fn rospack_names_a_package_by_its_directory() {
    assert_eq!(
        vec![
            ("demo_nodes".to_string(), PathBuf::from("/ws/src/demo")),
            (
                "catkin".to_string(),
                PathBuf::from("/opt/ros/noetic/share/catkin")
            ),
        ],
        parse_rospack("demo_nodes /ws/src/demo\ncatkin /opt/ros/noetic/share/catkin\n\n")
    );
    assert!(parse_rospack("").is_empty());
}

#[test]
fn a_launch_file_is_named_by_itself_only_when_no_other_shares_the_name() {
    let root = TempDir::new().unwrap();
    let prefix = root.path().join("install/demo");
    let share = prefix.join("share/demo");
    std::fs::create_dir_all(share.join("launch/topics")).unwrap();
    std::fs::create_dir_all(share.join("config")).unwrap();
    std::fs::create_dir_all(share.join("ament_index/resource_index/packages")).unwrap();
    std::fs::write(share.join("launch/topics/talker.launch.xml"), "").unwrap();
    std::fs::write(share.join("launch/other.launch.py"), "").unwrap();
    std::fs::write(share.join("launch/notes.txt"), "").unwrap();
    std::fs::write(share.join("config/params.yaml"), "").unwrap();
    let package = Package {
        name: "demo".to_string(),
        share: share.clone(),
        generation: Generation::Ros2,
    };

    let launch = package.launch_files();
    assert_eq!(
        [
            share.join("launch/other.launch.py"),
            share.join("launch/topics/talker.launch.xml")
        ]
        .map(|path| path.display().to_string())
        .to_vec(),
        launch
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
    );
    assert_eq!("other.launch.py", package.launch_name(&launch[0], &launch));
    assert_eq!(
        vec![share.join("config/params.yaml")],
        package.config_files()
    );
    assert!(package.is_under(root.path()));
    assert!(!package.is_under(Path::new("/opt/ros")));
    // A prefix of its own under the workspace, as colcon installs a package.
    assert_eq!(prefix, package.prefix());

    // The same name in two places: the path tells them apart.
    std::fs::write(share.join("launch/talker.launch.xml"), "").unwrap();
    let launch = package.launch_files();
    let topics = launch
        .iter()
        .find(|path| path.ends_with("topics/talker.launch.xml"))
        .unwrap();
    assert!(package.launch_name(topics, &launch).contains("/"));
}

/// A ROS 1 package as `catkin_make` leaves it: built into `devel/`, next
/// to the source directory.
fn ros1(root: &Path) -> (tempfile::TempDir, Package) {
    let temp = TempDir::new().unwrap();
    let source = temp.path().join("ws/src/demo");
    let devel = temp.path().join("ws/devel");
    for directory in [
        source.join("launch/sub"),
        source.join("scripts"),
        devel.join("lib/demo"),
    ] {
        std::fs::create_dir_all(&directory).unwrap();
    }
    std::fs::write(source.join("launch/talker.launch"), "<launch/>\n").unwrap();
    std::fs::write(source.join("launch/sub/other.launch"), "<launch/>\n").unwrap();
    std::fs::write(source.join("launch/notes.txt"), "").unwrap();
    std::fs::write(source.join("launch/page.xml"), "").unwrap();
    std::fs::write(devel.join("lib/demo/talker"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(
        devel.join("lib/demo/talker"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    // A library next to it is not something to run, nor is a script
    // without the permission to.
    std::fs::write(devel.join("lib/demo/helper.so"), "").unwrap();
    std::fs::write(source.join("scripts/idle.py"), "").unwrap();
    std::fs::write(source.join("scripts/driver"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(
        source.join("scripts/driver"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::write(
        temp.path().join("setup.bash"),
        format!("export CMAKE_PREFIX_PATH={}\n", devel.display()),
    )
    .unwrap();
    assert!(root.is_dir());
    (
        temp,
        Package {
            name: "demo".to_string(),
            share: source,
            generation: Generation::Ros1,
        },
    )
}

#[test]
fn ros1_takes_launch_files_by_their_extension_and_executables_by_permission() {
    let root = TempDir::new().unwrap();
    let (temp, package) = ros1(root.path());
    let setup = vec![temp.path().join("setup.bash")];

    let files = package.launch_files();
    let launch: Vec<String> = files
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(vec!["other.launch", "talker.launch"], launch);
    // Only a file at the top of `launch` is known to `roslaunch` by name.
    assert_eq!("talker.launch", package.launch_name(&files[1], &files));
    assert!(
        package
            .launch_name(&files[0], &files)
            .ends_with("/launch/sub/other.launch")
    );
    assert!(package.is_under(&temp.path().join("ws")));
    // A package of ROS 1 is its directory, so where it is, is what is above it.
    assert_eq!(package.share, package.prefix().join("demo"));

    // Where catkin put it comes first, as `rosrun` looks there first.
    let found = executables(&setup, &package).unwrap();
    assert_eq!(vec!["talker".to_string(), "driver".to_string()], found);
}

#[test]
fn the_generation_is_what_the_setup_scripts_say() {
    let temp = TempDir::new().unwrap();
    let setup = |text: &str| {
        let path = temp.path().join("setup.bash");
        std::fs::write(&path, text).unwrap();
        vec![path]
    };
    assert_eq!(
        Generation::Ros1,
        generation(&setup("export ROS_VERSION=1\n")).unwrap()
    );
    assert_eq!(
        Generation::Ros2,
        generation(&setup("export ROS_VERSION=2\n")).unwrap()
    );
    // Before `ROS_VERSION` existed, what the setup sets says.
    assert_eq!(
        Generation::Ros1,
        generation(&setup("export ROS_PACKAGE_PATH=/opt/ros/melodic/share\n")).unwrap()
    );
    assert_eq!(
        Generation::Ros2,
        generation(&setup("export AMENT_PREFIX_PATH=/opt/ros/foxy\n")).unwrap()
    );
    assert_eq!(Generation::Ros2, generation(&setup("true\n")).unwrap());
    let missing = generation(&[temp.path().join("nowhere.bash")]).unwrap_err();
    assert!(
        missing.message.contains("setup script not found"),
        "{}",
        missing.message
    );
}

#[test]
fn the_scripts_that_are_not_there_are_named_together() {
    let temp = TempDir::new().unwrap();
    let there = temp.path().join("setup.bash");
    std::fs::write(&there, "true\n").unwrap();
    let elsewhere = temp.path().join("install/setup.bash");
    assert!(missing(&[]).is_empty());
    assert!(missing(std::slice::from_ref(&there)).is_empty());
    assert_eq!(
        vec![elsewhere.display().to_string()],
        missing(&[there, elsewhere.clone()])
    );
    assert_eq!(
        format!(
            "workspace setup script not found: {}. Is the workspace built? (run `colcon build`)",
            elsewhere.display()
        ),
        not_found(&[elsewhere.display().to_string()])
    );
}

#[test]
fn the_last_prefix_of_the_path_is_looked_into_like_the_rest() {
    let temp = TempDir::new().unwrap();
    let index = |prefix: &Path, name: &str| {
        let directory = prefix.join("share/ament_index/resource_index/packages");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(name), "").unwrap();
    };
    let overlay = temp.path().join("install/demo");
    let ros = temp.path().join("ros");
    index(&overlay, "demo");
    index(&ros, "rclcpp");
    // The same package under both: the first prefix has it, as an overlay
    // comes before what it covers.
    index(&ros, "demo");
    let setup = temp.path().join("setup.bash");
    std::fs::write(
        &setup,
        format!(
            "export ROS_VERSION=2\nexport AMENT_PREFIX_PATH={}:{}\n",
            overlay.display(),
            ros.display()
        ),
    )
    .unwrap();

    let found = packages(&[setup]).unwrap();
    let names: Vec<&str> = found.iter().map(|package| package.name.as_str()).collect();
    // `printenv` ends the line after the ROS installation: that prefix is
    // read like the others.
    assert_eq!(vec!["demo", "rclcpp"], names);
    assert_eq!(overlay.join("share/demo"), found[0].share);
    assert_eq!(ros, found[1].prefix());
}
