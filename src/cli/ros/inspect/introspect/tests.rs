use std::os::unix::fs::PermissionsExt;

use tempfile::TempDir;

use super::*;

#[test]
fn a_ros2_package_has_the_executables_under_its_lib() {
    let temp = TempDir::new().unwrap();
    let lib = temp.path().join("install/demo/lib/demo");
    for directory in [lib.join("sub"), lib.join(".private")] {
        std::fs::create_dir_all(&directory).unwrap();
    }
    for executable in [
        lib.join("talker"),
        lib.join("sub/listener"),
        lib.join(".private/helper"),
    ] {
        std::fs::write(&executable, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // A library is not something to run, nor a file without the permission.
    std::fs::write(lib.join("demo_library.so"), "").unwrap();
    std::fs::write(lib.join("idle.py"), "#!/bin/sh\n").unwrap();
    let package = Package {
        name: "demo".to_string(),
        share: temp.path().join("install/demo/share/demo"),
        generation: Generation::Ros2,
    };

    // In order, and from below the whole of `lib/<name>` but a directory
    // that starts with a dot, as `ros2 pkg executables` lists them.
    assert_eq!(
        vec!["listener".to_string(), "talker".to_string()],
        package.installed_executables()
    );
    // Nothing to look under: nothing to run.
    assert!(
        Package {
            name: "toolbox".to_string(),
            share: temp.path().join("install/toolbox/share/toolbox"),
            generation: Generation::Ros2,
        }
        .installed_executables()
        .is_empty()
    );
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
fn a_launch_file_by_path_is_asked_for_without_its_package() {
    let temp = TempDir::new().unwrap();
    // A stand-in for `ros2`, put on the path by the source script of the
    // workspace, which writes down what it was asked.
    let bin = temp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = temp.path().join("asked.log");
    std::fs::write(&log, "").unwrap();
    let ros2 = bin.join("ros2");
    std::fs::write(
        &ros2,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nprintf \"Arguments (pass arguments as '<name>:=<value>'):\\n\\n  No arguments.\\n\"\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&ros2, std::fs::Permissions::from_mode(0o755)).unwrap();
    let setup = temp.path().join("setup.bash");
    std::fs::write(&setup, format!("export PATH=\"{}:$PATH\"\n", bin.display())).unwrap();
    let package = ros2_package(temp.path(), &[("launch/topics/talker.launch.xml", "")]);
    let scripts = vec![setup];

    assert!(
        launch_arguments(&scripts, &package, "talker.launch.xml")
            .unwrap()
            .is_empty()
    );
    let path = package.share.join("launch/topics/talker.launch.xml");
    launch_arguments(&scripts, &package, &path.display().to_string()).unwrap();
    // A name goes after the package; a path is the launch file itself, the
    // only way `ros2 launch` takes one.
    assert_eq!(
        format!(
            "launch demo talker.launch.xml --show-args\nlaunch {} --show-args\n",
            path.display()
        ),
        std::fs::read_to_string(&log).unwrap()
    );
}

/// A package of ROS 2 as a build leaves it under `install/demo`, with these
/// files under its share directory.
fn ros2_package(root: &Path, files: &[(&str, &str)]) -> Package {
    let share = root.join("install/demo/share/demo");
    for (path, text) in files {
        let path = share.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    Package {
        name: "demo".to_string(),
        share,
        generation: Generation::Ros2,
    }
}

/// The files as they are under the share directory of the package.
fn under(share: &Path, files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|path| path.strip_prefix(share).unwrap().display().to_string())
        .collect()
}

#[test]
fn a_launch_file_is_found_anywhere_under_the_share_directory() {
    let temp = TempDir::new().unwrap();
    let package = ros2_package(
        temp.path(),
        &[
            ("package.xml", "<package/>\n"),
            // Flattened at the top, as the glob of the tutorials installs it.
            ("talker.launch.py", ""),
            ("page.launch.xml", ""),
            ("page.launch.yml", ""),
            // Two directories deep.
            ("robot/bringup/robot.launch.py", ""),
            ("deep/more/tree.launch.yaml", ""),
            // Below `launch`, as before.
            ("launch/other.launch.py", ""),
            ("launch/other.py", ""),
            ("launch/topics/talker.launch.xml", ""),
            ("launch/params.yaml", ""),
            // No launch files: a helper script, a model, a note.
            ("helper.py", ""),
            ("scripts/helper.py", ""),
            ("robot/model.xml", ""),
            ("launch/notes.txt", ""),
            ("config/params.yaml", "node:\n"),
            ("robot/robot.yml", "node:\n"),
        ],
    );

    let launch = package.launch_files();
    assert_eq!(
        under(&package.share, &launch),
        [
            "deep/more/tree.launch.yaml",
            "launch/other.launch.py",
            "launch/other.py",
            "launch/params.yaml",
            "launch/topics/talker.launch.xml",
            "page.launch.xml",
            "page.launch.yml",
            "robot/bringup/robot.launch.py",
            "talker.launch.py",
        ]
    );
    // Each by its name: `ros2 launch` finds a name anywhere under the share
    // directory, and refuses only one that is there twice, as `params.yaml`
    // is, next to the parameter file of the same name.
    assert_eq!(
        launch
            .iter()
            .map(|file| package.launch_name(file, &launch))
            .collect::<Vec<_>>(),
        vec![
            "tree.launch.yaml".to_string(),
            "other.launch.py".to_string(),
            "other.py".to_string(),
            package
                .share
                .join("launch/params.yaml")
                .display()
                .to_string(),
            "talker.launch.xml".to_string(),
            "page.launch.xml".to_string(),
            "page.launch.yml".to_string(),
            "robot.launch.py".to_string(),
            "talker.launch.py".to_string(),
        ]
    );
    // Every yaml and yml that is no launch file, wherever it is.
    assert_eq!(
        under(&package.share, &package.config_files()),
        ["config/params.yaml", "robot/robot.yml"]
    );
    assert!(package.is_under(temp.path()));
    assert!(!package.is_under(Path::new("/opt/ros")));
    // A prefix of its own under the workspace, as colcon installs a package.
    assert_eq!(temp.path().join("install/demo"), package.prefix());
}

#[test]
fn a_launch_file_installed_twice_is_offered_once_from_launch() {
    let temp = TempDir::new().unwrap();
    let package = ros2_package(
        temp.path(),
        &[
            ("launch/talker.launch.py", "same\n"),
            // Flattened at the top, as a second rule of setup.py installs it.
            ("talker.launch.py", "same\n"),
            ("robot/talker.launch.py", "same\n"),
            ("other.launch.py", "other\n"),
        ],
    );

    // Once, from `launch`.
    let launch = package.launch_files();
    assert_eq!(
        under(&package.share, &launch),
        ["launch/talker.launch.py", "other.launch.py"]
    );
    // The copies are on the disk all the same, so `ros2 launch` finds the
    // name three times and refuses it: the file goes by its path.
    assert_eq!(
        vec![
            package
                .share
                .join("launch/talker.launch.py")
                .display()
                .to_string(),
            "other.launch.py".to_string(),
        ],
        launch
            .iter()
            .map(|file| package.launch_name(file, &launch))
            .collect::<Vec<_>>()
    );

    // Two files when they differ, the twin by its path.
    std::fs::write(package.share.join("talker.launch.py"), "changed\n").unwrap();
    let launch = package.launch_files();
    assert_eq!(
        under(&package.share, &launch),
        [
            "launch/talker.launch.py",
            "other.launch.py",
            "talker.launch.py",
        ]
    );
    assert!(
        launch
            .iter()
            .filter(|file| file
                .file_name()
                .is_some_and(|name| name == "talker.launch.py"))
            .all(|file| package.launch_name(file, &launch).starts_with('/'))
    );
}

#[test]
fn a_launch_file_goes_by_its_path_while_another_file_has_its_name() {
    let temp = TempDir::new().unwrap();
    let package = ros2_package(
        temp.path(),
        &[
            ("launch/talker.launch.xml", "top\n"),
            ("launch/topics/talker.launch.xml", "below\n"),
            // A file that is no launch file, with the name of one.
            ("other.py", ""),
            ("launch/other.py", ""),
        ],
    );

    let launch = package.launch_files();
    assert_eq!(
        under(&package.share, &launch),
        [
            "launch/other.py",
            "launch/talker.launch.xml",
            "launch/topics/talker.launch.xml",
        ]
    );
    assert!(
        launch
            .iter()
            .all(|file| package.launch_name(file, &launch).starts_with('/'))
    );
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
        source.join("config"),
        source.join("test/data"),
        source.join(".github/workflows"),
        devel.join("lib/demo"),
    ] {
        std::fs::create_dir_all(&directory).unwrap();
    }
    std::fs::write(source.join("launch/talker.launch"), "<launch/>\n").unwrap();
    std::fs::write(source.join("launch/sub/other.launch"), "<launch/>\n").unwrap();
    std::fs::write(source.join("launch/notes.txt"), "").unwrap();
    std::fs::write(source.join("launch/page.xml"), "").unwrap();
    // Outside `launch`, in the package itself.
    std::fs::write(source.join("top.launch"), "<launch/>\n").unwrap();
    std::fs::write(source.join("test/deep.launch"), "<launch/>\n").unwrap();
    std::fs::write(source.join("config/params.yaml"), "talker:\n").unwrap();
    std::fs::write(source.join("test/data/rates.yml"), "rates:\n").unwrap();
    std::fs::write(source.join(".github/workflows/ci.yml"), "on: [push]\n").unwrap();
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
    // Anywhere in the package, as `roslaunch` finds a file by its name.
    assert_eq!(
        under(&package.share, &files),
        [
            "launch/sub/other.launch",
            "launch/talker.launch",
            "test/deep.launch",
            "top.launch",
        ]
    );
    // Only a file at the top of `launch` is known to `roslaunch` by name.
    assert_eq!("talker.launch", package.launch_name(&files[1], &files));
    assert!(
        package
            .launch_name(&files[0], &files)
            .ends_with("/launch/sub/other.launch")
    );
    assert_eq!(
        files[2].display().to_string(),
        package.launch_name(&files[2], &files)
    );
    // Past a directory that starts with a dot, as `roslaunch` looks.
    assert_eq!(
        under(&package.share, &package.config_files()),
        ["config/params.yaml", "test/data/rates.yml"]
    );
    assert!(package.is_under(&temp.path().join("ws")));
    // A package of ROS 1 is its directory, so where it is, is what is above it.
    assert_eq!(package.share, package.prefix().join("demo"));

    // Where catkin put it comes first, as `rosrun` looks there first.
    let found = executables_of(&Sourced::source(&setup).unwrap(), &package);
    assert_eq!(vec!["talker".to_string(), "driver".to_string()], found);
}

#[test]
fn the_generation_is_what_the_setup_scripts_say() {
    let temp = TempDir::new().unwrap();
    let sourced = |text: &str| {
        let path = temp.path().join("setup.bash");
        std::fs::write(&path, text).unwrap();
        Sourced::source(std::slice::from_ref(&path)).unwrap()
    };
    assert_eq!(
        Generation::Ros1,
        sourced("export ROS_VERSION=1\n").generation()
    );
    assert_eq!(
        Generation::Ros2,
        sourced("export ROS_VERSION=2\n").generation()
    );
    // Before `ROS_VERSION` existed, what the setup sets says.
    assert_eq!(
        Generation::Ros1,
        sourced("export ROS_PACKAGE_PATH=/opt/ros/melodic/share\n").generation()
    );
    assert_eq!(
        Generation::Ros2,
        sourced("export AMENT_PREFIX_PATH=/opt/ros/foxy\n").generation()
    );
    let nothing = sourced("true\n");
    assert_eq!(Generation::Ros2, nothing.generation());
    assert_eq!(
        Sourced {
            ros_version: None,
            ament_prefix_path: None,
            cmake_prefix_path: None,
            ros_package_path: None,
        },
        nothing
    );
    // Both are read in the one run, and the last prefix of a path is read
    // like the others.
    let all = sourced(
        "export ROS_VERSION=1\nexport CMAKE_PREFIX_PATH=/opt/ros/noetic:/ws/devel\nexport ROS_PACKAGE_PATH=/ws/src\n",
    );
    assert_eq!(
        Some("/opt/ros/noetic:/ws/devel".to_string()),
        all.cmake_prefix_path
    );
    assert_eq!(Some("/ws/src".to_string()), all.ros_package_path);

    let missing = Sourced::source(&[temp.path().join("nowhere.bash")]).unwrap_err();
    assert!(
        missing.message.contains("setup script not found"),
        "{}",
        missing.message
    );
    // What a script says when it fails is what the error says.
    std::fs::write(
        temp.path().join("broken.bash"),
        "echo 'no ros here' >&2; false\n",
    )
    .unwrap();
    let broken = Sourced::source(&[temp.path().join("broken.bash")]).unwrap_err();
    assert!(
        broken
            .message
            .contains("`the source scripts` failed (exit 1): no ros here"),
        "{}",
        broken.message
    );
}

#[test]
fn what_the_scripts_brought_in_is_kept_for_a_minute() {
    let temp = TempDir::new().unwrap();
    let log = temp.path().join("sourced.log");
    let script = temp.path().join("setup.bash");
    let cache = temp.path().join("cache");
    let setup = |text: &str| {
        std::fs::write(
            &script,
            format!(
                "echo >> '{}'; export ROS_VERSION=2; {text}\n",
                log.display()
            ),
        )
        .unwrap();
        vec![script.clone()]
    };
    let times = || {
        std::fs::read_to_string(&log)
            .map(|log| log.lines().count())
            .unwrap_or(0)
    };

    // The first run sources the script; the one after takes what was kept.
    let setup = setup("export AMENT_PREFIX_PATH=/opt/ros/jazzy");
    let sourced = Sourced::of(&setup, Some(&cache)).unwrap();
    assert_eq!(
        Some("/opt/ros/jazzy".to_string()),
        sourced.ament_prefix_path
    );
    assert_eq!(1, times());
    assert_eq!(
        Some(sourced.clone()),
        Sourced::of(&setup, Some(&cache)).ok()
    );
    assert_eq!(1, times());

    // An edit of the script is seen at once.
    std::fs::write(
        &script,
        format!(
            "echo >> '{}'; export ROS_VERSION=2; export AMENT_PREFIX_PATH=/opt/ros/humble\n",
            log.display()
        ),
    )
    .unwrap();
    assert_eq!(
        Some("/opt/ros/humble".to_string()),
        Sourced::of(&setup, Some(&cache)).unwrap().ament_prefix_path
    );
    assert_eq!(2, times());

    // So is a package built since, by what colcon writes next to the script.
    let installed = temp.path().join("share/colcon-core/packages");
    std::fs::create_dir_all(&installed).unwrap();
    Sourced::of(&setup, Some(&cache)).unwrap();
    assert_eq!(2, times());
    std::fs::write(installed.join("demo"), "../demo\n").unwrap();
    Sourced::of(&setup, Some(&cache)).unwrap();
    assert_eq!(3, times());

    // A kept answer older than a minute is not trusted.
    for entry in std::fs::read_dir(&cache).unwrap().flatten() {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(entry.path())
            .unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
    }
    Sourced::of(&setup, Some(&cache)).unwrap();
    assert_eq!(4, times());

    // Half of one, as a crash could leave, is neither.
    let kept: Vec<_> = std::fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    for path in &kept {
        std::fs::write(path, "ROS_VERSION=2\n").unwrap();
    }
    Sourced::of(&setup, Some(&cache)).unwrap();
    assert_eq!(5, times());

    // Nowhere to keep it: every run sources.
    Sourced::of(&setup, None).unwrap();
    Sourced::of(&setup, None).unwrap();
    assert_eq!(7, times());
}

#[test]
fn past_what_there_is_room_for_the_oldest_go() {
    let temp = TempDir::new().unwrap();
    let cache = temp.path().join("cache");
    let said =
        Sourced::read("ROS_VERSION=2\nAMENT_PREFIX_PATH=\nCMAKE_PREFIX_PATH=\nROS_PACKAGE_PATH=\n")
            .unwrap()
            .said();
    for key in 0..=KEPT_MOST as u64 {
        keep(&cache, key, &said);
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(cache.join(kept_as(key)))
            .unwrap();
        // The first written is the oldest.
        file.set_modified(SystemTime::now() - Duration::from_secs(5000 - key))
            .unwrap();
    }
    let kept: Vec<PathBuf> = std::fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    assert_eq!(KEPT_MOST + 1 - KEPT_MOST / 4, kept.len());
    assert!(!cache.join(kept_as(0)).exists());
    assert!(cache.join(kept_as(KEPT_MOST as u64)).exists());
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

    let mut found = Sourced::source(&[setup]).unwrap().packages();
    found.sort_by(|first, second| first.name.cmp(&second.name));
    let names: Vec<&str> = found.iter().map(|package| package.name.as_str()).collect();
    // The last prefix on the path is the ROS installation: it is read like
    // the others.
    assert_eq!(vec!["demo", "rclcpp"], names);
    assert_eq!(overlay.join("share/demo"), found[0].share);
    assert_eq!(ros, found[1].prefix());
}
