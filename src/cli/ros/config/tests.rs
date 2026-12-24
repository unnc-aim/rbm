use std::fs;

use tempfile::TempDir;

use super::*;

const CONFIG: &str = r#"
submodules = ["perception"]

[systemd]
unit_dir = "/etc/systemd/system"

[default]
user = "ros"
home = "/home/ros"
setup = ["/opt/ros/jazzy/setup.bash"]
environment = { ROS_DOMAIN_ID = 42, RCUTILS_COLORIZED_OUTPUT = "0" }

[[service]]
name = "talker"
command = "ros2 launch demo_nodes_cpp talker.launch.xml"

[[service]]
name = "listener.service"
command = "ros2 run demo_nodes_cpp listener"
user = "root"
dir = "ws"
setup = ["install/setup.bash"]
environment = { ROS_DOMAIN_ID = 7 }
start = "manual"
"#;

#[test]
fn a_file_reads_with_its_defaults_and_its_services() {
    let root = TempDir::new().unwrap();
    let path = root.path().join(FILE_NAME);
    std::fs::write(&path, CONFIG).unwrap();
    let workspace = Workspace::open(&path).unwrap();

    assert_eq!(vec![PathBuf::from("perception")], workspace.file.submodules);
    assert_eq!(PathBuf::from("/etc/systemd/system"), workspace.unit_dir());
    let units = workspace.units();

    // The defaults of the file, and relative paths from its directory.
    assert_eq!("talker.service", units[0].unit);
    assert_eq!("talker", units[0].name);
    assert_eq!("ros", units[0].user);
    assert_eq!(None, units[0].group);
    assert_eq!(Some(PathBuf::from("/home/ros")), units[0].home);
    assert_eq!(
        vec![PathBuf::from("/opt/ros/jazzy/setup.bash")],
        units[0].setup
    );
    assert_eq!(
        vec![
            ("ROS_DOMAIN_ID".to_string(), "42".to_string()),
            ("RCUTILS_COLORIZED_OUTPUT".to_string(), "0".to_string()),
        ],
        units[0].environment
    );
    assert_eq!(Policy::Auto, units[0].start);

    // What a service says goes before the file.
    assert_eq!("listener.service", units[1].unit);
    assert_eq!("listener", units[1].name);
    assert_eq!("root", units[1].user);
    assert_eq!(root.path().join("ws"), units[1].directory);
    assert_eq!(
        vec![root.path().join("ws/install/setup.bash")],
        units[1].setup
    );
    assert_eq!(
        vec![
            ("ROS_DOMAIN_ID".to_string(), "7".to_string()),
            ("RCUTILS_COLORIZED_OUTPUT".to_string(), "0".to_string()),
        ],
        units[1].environment
    );
    assert_eq!(Policy::Manual, units[1].start);
    assert_eq!(path, units[1].origin);
}

#[test]
fn a_broken_file_says_where_it_is_broken() {
    let text = "[[service]]\nname = \"a\"\ncommand = \"a\"\nstart = \"hand\"\n";
    let error = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text).unwrap_err();
    assert_eq!(
        "unknown variant `hand`, expected `auto` or `manual`",
        error.message
    );
    assert_eq!(text.find("hand"), error.offset);

    // Read through `Workspace::open`, the error points at the line.
    let root = TempDir::new().unwrap();
    let path = root.path().join("rbm.toml");
    std::fs::write(&path, text).unwrap();
    let error = Workspace::open(&path).unwrap_err();
    assert!(
        error
            .message()
            .ends_with(":4:10: unknown variant `hand`, expected `auto` or `manual`"),
        "{}",
        error.message()
    );
    assert!(
        error.detail_text().unwrap().contains("^"),
        "{:?}",
        error.detail_text()
    );
}

#[test]
fn a_file_is_refused_for_what_would_not_work() {
    for (text, expected) in [
        (
            "[[service]]\nname = \"-x\"\ncommand = \"a\"\n",
            "`-x` is not a unit name",
        ),
        (
            "[[service]]\nname = \"a.timer\"\ncommand = \"a\"\n",
            "a.timer is not a service unit",
        ),
        (
            "[[service]]\nname = \"a\"\ncommand = \" \"\n",
            "a: command must not be empty",
        ),
        (
            "[[service]]\nname = \"a\"\ncommand = \"a\"\nrequires = [\"b\"]\n",
            "a.service requires b, which is not defined",
        ),
        (
            "[[service]]\nname = \"a\"\ncommand = \"a\"\n[[service]]\nname = \"a.service\"\ncommand = \"b\"\n",
            "a.service is defined twice",
        ),
        (
            "[default]\nenvironment = { not-a-name = \"1\" }\n",
            "not-a-name is not a variable name",
        ),
        (
            "submodules = [\"../other\"]\n",
            "submodule `../other` is not a directory below /ws",
        ),
        ("unknown = 1\n", "unknown field `unknown`"),
    ] {
        let error =
            Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text).unwrap_err();
        assert!(
            error.message.contains(expected),
            "{text:?} gave: {}",
            error.message
        );
    }
}

#[test]
fn the_nearest_file_is_found_upwards() {
    let root = TempDir::new().unwrap();
    std::fs::create_dir_all(root.path().join("robot/src/pkg")).unwrap();
    std::fs::write(root.path().join("robot/rbm.toml"), "").unwrap();
    let found = Workspace::nearest(&root.path().join("robot/src/pkg")).unwrap();
    assert_eq!(root.path().join("robot/rbm.toml"), found.path);
    assert_eq!(root.path().join("robot"), found.directory);

    let error = Workspace::nearest(&root.path().join("robot/../")).unwrap_err();
    assert!(
        error.message().contains("no rbm.toml"),
        "{}",
        error.message()
    );
}

#[test]
fn a_tree_follows_the_registered_submodules_and_notes_what_is_missing() {
    let root = TempDir::new().unwrap();
    for directory in ["robot", "robot/perception", "robot/empty", "lab"] {
        std::fs::create_dir_all(root.path().join(directory)).unwrap();
    }
    write(
        &root.path().join("robot/rbm.toml"),
        "submodules = [\"perception\", \"empty\"]\n[[service]]\nname = \"bringup\"\ncommand = \"a\"\n",
    );
    write(
        &root.path().join("robot/perception/rbm.toml"),
        "[[service]]\nname = \"vision\"\ncommand = \"b\"\n",
    );
    write(
        &root.path().join("lab/rbm.toml"),
        "[[service]]\nname = \"sim\"\ncommand = \"c\"\nsubmodules = [\"../robot\"]\n",
    );

    let own = Workspace::open(&root.path().join("robot/rbm.toml")).unwrap();
    let mut notes = Vec::new();
    let tree = own.tree(&mut notes).unwrap();
    assert_eq!(
        ["bringup", "vision"].map(str::to_string).to_vec(),
        names(&tree)
    );
    assert_eq!(
        vec![format!(
            "submodule `empty` has no rbm.toml in {}",
            root.path().join("robot/empty").display()
        )],
        notes
    );
}

#[test]
fn a_service_sets_its_own_restart_and_delay() {
    let root = TempDir::new().unwrap();
    let path = root.path().join(FILE_NAME);
    write(
        &path,
        "[default]\nrestart = \"always\"\nrestart_sec = 3\n\
         [[service]]\nname = \"a\"\ncommand = \"a\"\n\
         [[service]]\nname = \"b\"\ncommand = \"b\"\nrestart = \"on-abnormal\"\nrestart_sec = 10\n",
    );
    let units = Workspace::open(&path).unwrap().units();

    // What the file says, and what one service says over it.
    assert_eq!(
        ("always", "3"),
        (units[0].restart.as_str(), units[0].restart_sec.as_str())
    );
    assert_eq!(
        ("on-abnormal", "10"),
        (units[1].restart.as_str(), units[1].restart_sec.as_str())
    );

    // With neither, systemd gets the defaults.
    write(&path, "[[service]]\nname = \"a\"\ncommand = \"a\"\n");
    let units = Workspace::open(&path).unwrap().units();
    assert_eq!(
        ("on-failure", "3"),
        (units[0].restart.as_str(), units[0].restart_sec.as_str())
    );
}

#[test]
fn a_service_sets_the_service_section_through_a_table() {
    let root = TempDir::new().unwrap();
    let path = root.path().join(FILE_NAME);
    write(
        &path,
        "[[service]]\nname = \"a\"\ncommand = \"a\"\n\
         options = { CPUAffinity = \"1 2\", Nice = -5, PrivateTmp = true }\n",
    );
    let lines = vec![
        ("CPUAffinity".to_string(), "1 2".to_string()),
        ("Nice".to_string(), "-5".to_string()),
        ("PrivateTmp".to_string(), "true".to_string()),
    ];
    let units = Workspace::open(&path).unwrap().units();
    // Each setting a line, in the order written.
    assert_eq!(lines, units[0].options);

    // As tables of their own, which TOML reads the same: an `environment`
    // too long for one line, and the settings under the service.
    write(
        &path,
        "[default.environment]\nROS_DOMAIN_ID = 42\n\n\
         [[service]]\nname = \"a\"\ncommand = \"a\"\n[service.options]\n\
         CPUAffinity = \"1 2\"\nNice = -5\nPrivateTmp = true\n",
    );
    let unit = Workspace::open(&path).unwrap().units().remove(0);
    assert_eq!(lines, unit.options);
    assert_eq!(
        vec![("ROS_DOMAIN_ID".to_string(), "42".to_string())],
        unit.environment
    );

    // A key has to be the name of a setting, and a value has to fit on a line.
    for (options, expected) in [
        (
            "CPU-Affinity = \"1\"",
            "CPU-Affinity is not the name of a setting",
        ),
        (
            "CPUAffinity = \"1\\n2\"",
            "a: the value of `CPUAffinity` must fit on one line",
        ),
    ] {
        write(
            &path,
            &format!("[[service]]\nname = \"a\"\ncommand = \"a\"\noptions = {{ {options} }}\n"),
        );
        let error = Workspace::open(&path).unwrap_err();
        assert!(
            error.message().ends_with(&format!(": {expected}")),
            "{}",
            error.message()
        );
    }
}

#[test]
fn a_submodule_sits_at_any_depth_and_brings_its_own() {
    let root = TempDir::new().unwrap();
    for directory in [
        "robot",
        "robot/src/driver_ws",
        "robot/src/driver_ws/src/vendored/bridge",
        "robot/perception",
        "robot/src/empty",
    ] {
        std::fs::create_dir_all(root.path().join(directory)).unwrap();
    }
    // Two levels down, one written with a leading `./`, and one missing.
    write(
        &root.path().join("robot/rbm.toml"),
        "submodules = [\"src/driver_ws\", \"./perception\", \"src/empty\"]\n[[service]]\nname = \"bringup\"\ncommand = \"a\"\n",
    );
    write(
        &root.path().join("robot/src/driver_ws/rbm.toml"),
        "submodules = [\"src/vendored/bridge\"]\n[[service]]\nname = \"driver\"\ncommand = \"b\"\n",
    );
    write(
        &root
            .path()
            .join("robot/src/driver_ws/src/vendored/bridge/rbm.toml"),
        "[[service]]\nname = \"bridge\"\ncommand = \"c\"\n",
    );
    write(
        &root.path().join("robot/perception/rbm.toml"),
        "[[service]]\nname = \"vision\"\ncommand = \"d\"\n",
    );

    let own = Workspace::open(&root.path().join("robot/rbm.toml")).unwrap();
    let mut notes = Vec::new();
    let tree = own.tree(&mut notes).unwrap();
    assert_eq!(
        ["bringup", "driver", "bridge", "vision"]
            .map(str::to_string)
            .to_vec(),
        names(&tree)
    );
    assert_eq!(
        vec![format!(
            "submodule `src/empty` has no rbm.toml in {}",
            root.path().join("robot/src/empty").display()
        )],
        notes
    );

    // From inside the deepest one, its own tree comes first, and everything
    // the files above register can still be reached by name.
    let deep = root
        .path()
        .join("robot/src/driver_ws/src/vendored/bridge/nodes");
    std::fs::create_dir_all(&deep).unwrap();
    let family = Family::from(Workspace::nearest(&deep).unwrap()).unwrap();
    assert_eq!(vec!["bridge.service"], unit_names(&family.tree));
    let (workspace, service) = family.find("vision").unwrap();
    assert_eq!(root.path().join("robot/perception"), workspace.directory);
    assert_eq!("vision.service", workspace.resolve(service).unit);
    assert!(
        family
            .find("unregistered")
            .unwrap_err()
            .help_text()
            .unwrap()
            .contains("bridge, driver, bringup, vision")
    );
}

fn unit_names(tree: &[Workspace]) -> Vec<String> {
    tree.iter()
        .flat_map(Workspace::units)
        .map(|unit| unit.unit)
        .collect()
}

#[test]
fn a_submodule_that_leaves_the_workspace_is_refused() {
    for refused in [
        "submodules = [\"/opt/ros\"]\n",
        "submodules = [\".\"]\n",
        "submodules = [\"src/../../elsewhere\"]\n",
        "submodules = [\"\"]\n",
    ] {
        let error =
            Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), refused).unwrap_err();
        assert!(
            error.message.contains("is not a directory below /ws"),
            "{refused:?} gave: {}",
            error.message
        );
    }
}

#[test]
fn a_workspace_is_taken_once_whatever_way_it_is_registered() {
    let root = TempDir::new().unwrap();
    std::fs::create_dir_all(root.path().join("a/b")).unwrap();
    write(
        &root.path().join("a/rbm.toml"),
        "submodules = [\"b\", \"b\", \"again\"]\n",
    );
    write(
        &root.path().join("a/b/rbm.toml"),
        "[[service]]\nname = \"x\"\ncommand = \"x\"\n",
    );
    // A symlink back to the top: following it would never end.
    std::os::unix::fs::symlink(root.path().join("a"), root.path().join("a/again")).unwrap();

    let own = Workspace::open(&root.path().join("a/rbm.toml")).unwrap();
    let mut notes = Vec::new();
    let tree = own.tree(&mut notes).unwrap();
    assert_eq!(2, tree.len());
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn the_family_adds_what_the_files_above_register() {
    let root = TempDir::new().unwrap();
    for directory in [
        "robot",
        "robot/perception",
        "robot/driver",
        "robot/perception/test",
    ] {
        std::fs::create_dir_all(root.path().join(directory)).unwrap();
    }
    write(
        &root.path().join("robot/rbm.toml"),
        "submodules = [\"perception\", \"driver\"]\n[[service]]\nname = \"bringup\"\ncommand = \"a\"\n",
    );
    write(
        &root.path().join("robot/perception/rbm.toml"),
        "[[service]]\nname = \"vision\"\ncommand = \"b\"\n",
    );
    write(
        &root.path().join("robot/driver/rbm.toml"),
        "[[service]]\nname = \"chassis\"\ncommand = \"c\"\n",
    );

    // At the top: every registered workspace is acted on, none other.
    let top = Family::from(Workspace::open(&root.path().join("robot/rbm.toml")).unwrap()).unwrap();
    assert_eq!(
        ["bringup", "vision", "chassis"]
            .map(str::to_string)
            .to_vec(),
        names(&top.tree)
    );
    assert!(top.others.is_empty());

    // Below: only its own, and the rest of the family can be named.
    let own = Workspace::nearest(&root.path().join("robot/perception/test")).unwrap();
    let family = Family::from(own).unwrap();
    assert_eq!(vec!["vision".to_string()], names(&family.tree));
    assert_eq!(
        ["bringup", "chassis"].map(str::to_string).to_vec(),
        names(&family.others)
    );
    assert_eq!("chassis", family.find("chassis.service").unwrap().1.name);
    assert!(family.find("driver").is_err());

    // From a subdirectory the command runs in the workspace above it.
    let (workspace, _) = family.find("vision").unwrap();
    assert_eq!(
        root.path().join("robot/perception/rbm.toml"),
        workspace.path
    );
}

#[test]
fn a_service_that_two_of_them_declare_has_to_be_told_apart() {
    let root = TempDir::new().unwrap();
    std::fs::create_dir_all(root.path().join("robot/perception")).unwrap();
    write(
        &root.path().join("robot/rbm.toml"),
        "submodules = [\"perception\"]\n[[service]]\nname = \"bringup\"\ncommand = \"a\"\n",
    );
    write(
        &root.path().join("robot/perception/rbm.toml"),
        "[[service]]\nname = \"bringup\"\ncommand = \"b\"\n",
    );

    let family =
        Family::from(Workspace::open(&root.path().join("robot/perception/rbm.toml")).unwrap())
            .unwrap();
    let error = family.find("bringup").unwrap_err();
    assert!(
        error.message().contains("'bringup' is declared twice"),
        "{}",
        error.message()
    );

    let error = family.find("bring").unwrap_err();
    assert!(
        error
            .help_text()
            .unwrap()
            .contains("did you mean `bringup`?"),
        "{:?}",
        error.help_text()
    );
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

fn names(members: &[Workspace]) -> Vec<String> {
    members
        .iter()
        .flat_map(|workspace| {
            workspace
                .file
                .services
                .iter()
                .map(|service| service.name.to_string())
        })
        .collect()
}

#[test]
fn the_config_is_found_from_the_current_directory_upwards() {
    let root = TempDir::new().unwrap();
    fs::create_dir_all(root.path().join("ws/src/pkg")).unwrap();
    fs::write(
        root.path().join("ws/rbm.toml"),
        "[[service]]\nname = \"a\"\ncommand = \"a\"\n",
    )
    .unwrap();
    let found = Workspace::nearest(&root.path().join("ws/src/pkg")).unwrap();
    assert_eq!(root.path().join("ws/rbm.toml"), found.path);
    let error = Workspace::nearest(root.path()).unwrap_err();
    assert!(
        error.message().contains("no rbm.toml"),
        "{}",
        error.message()
    );
}
