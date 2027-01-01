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
source_scripts = ["/opt/ros/jazzy/setup.bash"]
environment = { ROS_DOMAIN_ID = 42, RCUTILS_COLORIZED_OUTPUT = "0" }

[[services]]
name = "talker"
command = "ros2 launch demo_nodes_cpp talker.launch.xml"

[[services]]
name = "listener.service"
command = "ros2 run demo_nodes_cpp listener"
user = "root"
source_scripts = ["install/setup.bash"]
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
        units[0].source_scripts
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
    assert_eq!(root.path(), units[1].directory);
    assert_eq!(
        vec![root.path().join("install/setup.bash")],
        units[1].source_scripts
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

/// The account a service runs as when nobody names one: whoever runs rbm,
/// and the user who asked for root when root runs it.
fn invoking() -> uzers::User {
    let sudo_user = std::env::var("SUDO_USER")
        .ok()
        .filter(|_| uzers::get_effective_uid() == 0);
    let uid = uzers::get_effective_uid();
    match sudo_user {
        Some(name) => uzers::get_user_by_name(&name),
        None => uzers::get_user_by_uid(uid),
    }
    .expect("the user who runs the tests is known")
}

#[test]
fn an_account_comes_from_the_service_from_the_default_or_from_whoever_runs_rbm() {
    let root = TempDir::new().unwrap();
    let path = root.path().join(FILE_NAME);
    write(
        &path,
        "[[services]]\nname = \"a\"\ncommand = \"a\"\n\n\
         [[services]]\nname = \"b\"\ncommand = \"b\"\nuser = \"root\"\nhome = \"/elsewhere\"\n\n\
         [[services]]\nname = \"c\"\ncommand = \"c\"\nuser = \"no-such-user-rbm\"\n\n\
         [[services]]\nname = \"d\"\ncommand = \"d\"\ngroup = \"staff\"\n",
    );
    let units = Workspace::open(&path).unwrap().units();

    // Nothing named: whoever runs rbm, in their primary group, in their home,
    // with their login shell when the line of a unit can be written for it.
    let who = invoking();
    let group = |user: &uzers::User| {
        uzers::get_group_by_gid(user.primary_group_id())
            .map(|group| group.name().to_string_lossy().into_owned())
    };
    assert_eq!(who.name().to_string_lossy(), units[0].user);
    assert_eq!(group(&who), units[0].group);
    assert_eq!(
        Some(PathBuf::from(who.home_dir())),
        units[0].home,
        "the home of the password database, which systemd can read too"
    );
    assert_eq!(shell_of(Some(PathBuf::from(who.shell()))), units[0].shell);

    // A named account brings its group and its shell, and the home named.
    let root_user = uzers::get_user_by_name("root").expect("root is on every machine");
    assert_eq!("root", units[1].user);
    assert_eq!(group(&root_user), units[1].group);
    assert_eq!(Some(PathBuf::from("/elsewhere")), units[1].home);
    assert_eq!(
        shell_of(Some(PathBuf::from(root_user.shell()))),
        units[1].shell
    );

    // One without a record on this machine brings nothing, and loses nothing.
    assert_eq!("no-such-user-rbm", units[2].user);
    assert_eq!(
        (None, None),
        (units[2].group.clone(), units[2].home.clone())
    );
    assert_eq!(PathBuf::from(BASH), units[2].shell);

    // A group of its own leaves the rest to the account.
    assert_eq!(who.name().to_string_lossy(), units[3].user);
    assert_eq!(Some("staff".to_string()), units[3].group);
    assert_eq!(Some(PathBuf::from(who.home_dir())), units[3].home);
}

#[test]
fn a_login_shell_is_taken_when_the_line_of_a_unit_can_be_written_for_it() {
    // By the name of its file, wherever it is.
    for (login, expected) in [
        ("/bin/bash", Dialect::Source),
        ("/usr/bin/zsh", Dialect::Source),
        ("/bin/sh", Dialect::Dot),
        ("/usr/bin/dash", Dialect::Dot),
        ("/bin/ash", Dialect::Dot),
        ("/usr/bin/fish", Dialect::Fish),
    ] {
        assert_eq!(Some(expected), dialect_of(Path::new(login)), "{login}");
        assert_eq!(
            PathBuf::from(login),
            shell_of(Some(PathBuf::from(login))),
            "{login}"
        );
    }

    // No shell at all, or one of another family: bash stands in.
    for login in [
        "/usr/sbin/nologin",
        "/bin/false",
        "/bin/sync",
        "/bin/tcsh",
        "/bin/csh",
        "/opt/ros/setup.bash",
        "",
    ] {
        assert_eq!(None, dialect_of(Path::new(login)), "{login}");
        assert_eq!(
            PathBuf::from(BASH),
            shell_of(Some(PathBuf::from(login))),
            "{login}"
        );
    }
    assert_eq!(PathBuf::from(BASH), shell_of(None));
}

#[test]
fn a_broken_file_says_where_it_is_broken() {
    let text = "[[services]]\nname = \"a\"\ncommand = \"a\"\nstart = \"hand\"\n";
    let error = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text).unwrap_err();
    assert_eq!(
        "unknown variant `hand`, expected `auto` or `manual`",
        error.message
    );
    assert_eq!(text.find("\"hand\""), error.offset);
    assert_eq!("\"hand\"".len(), error.length);

    // Read through `Workspace::open`, the error points at the line.
    let root = TempDir::new().unwrap();
    let path = root.path().join("rbm.toml");
    std::fs::write(&path, text).unwrap();
    let error = Workspace::open(&path).unwrap_err();
    assert!(
        error
            .message()
            .ends_with(":4:9: unknown variant `hand`, expected `auto` or `manual`"),
        "{}",
        error.message()
    );
    assert!(
        error.detail_text().unwrap().contains("^^^^^^"),
        "{:?}",
        error.detail_text()
    );
}

#[test]
fn an_unknown_key_is_pointed_at_and_not_at_a_comment_naming_it() {
    // A file of the earlier tool, whose first line names the key in a comment.
    let text = "# Services as systemd units, turned from ros2_services.yaml.\n\n[[services]]\nname = \"a\"\ncommand = \"a\"\n\n[[service]]\nname = \"b\"\ncommand = \"b\"\n";
    let error = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text).unwrap_err();
    assert_eq!(
        "unknown field `service`, expected one of `submodules`, `systemd`, `launchd`, `apply`, `default`, `services`",
        error.message
    );
    assert_eq!(text.rfind("service"), error.offset);
    assert_eq!("service".len(), error.length);

    // The same for a key of a service, named in the comments above it.
    let text =
        "# setup: scripts to source\n[[services]]\nname = \"a\"\ncommand = \"a\"\nsetup = []\n";
    let error = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text).unwrap_err();
    assert!(error.message.starts_with("unknown field `setup`"));
    assert_eq!(text.rfind("setup"), error.offset);
}

#[test]
fn a_service_that_lacks_a_field_is_pointed_at_by_its_header() {
    let text = "# name and command are needed\n[[services]]\nname = \"a\"\ncommand = \"a\"\n\n[[services]]\ncommand = \"b\"\n";
    let error = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text).unwrap_err();
    assert_eq!("missing field `name`", error.message);
    assert_eq!(text.rfind("[[services]]"), error.offset);
    assert_eq!("[[services]]".len(), error.length);
}

#[test]
fn a_file_is_refused_for_what_would_not_work() {
    for (text, expected) in [
        (
            "[[services]]\nname = \"-x\"\ncommand = \"a\"\n",
            "`-x` is not a unit name",
        ),
        (
            "[[services]]\nname = \"a.timer\"\ncommand = \"a\"\n",
            "a.timer is not a service unit",
        ),
        (
            "[[services]]\nname = \"a\"\ncommand = \" \"\n",
            "a: command must not be empty",
        ),
        (
            "[[services]]\nname = \"a\"\ncommand = \"a\"\nrequires = [\"b\"]\n",
            "a.service requires b, which is not defined",
        ),
        (
            "[[services]]\nname = \"a\"\ncommand = \"a\"\n[[services]]\nname = \"a.service\"\ncommand = \"b\"\n",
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
        // The keys of the earlier layout are refused, not read.
        (
            "[[service]]\nname = \"a\"\ncommand = \"a\"\n",
            "unknown field `service`",
        ),
        (
            "[[services]]\nname = \"a\"\ncommand = \"a\"\nsetup = []\ndir = \".\"\n",
            "unknown field `setup`",
        ),
        (
            "[[services]]\nname = \"a\"\ncommand = \"a\"\ndir = \".\"\n",
            "unknown field `dir`",
        ),
        ("[default]\nsetup = []\n", "unknown field `setup`"),
        (
            "[default]\nsource_scripts = [\" \"]\n",
            "source scripts must not be empty",
        ),
        (
            "[[services]]\nname = \"a\"\ncommand = \"a\"\nsource_scripts = [\"\"]\n",
            "a: source scripts must not be empty",
        ),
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
        "submodules = [\"perception\", \"empty\"]\n[[services]]\nname = \"bringup\"\ncommand = \"a\"\n",
    );
    write(
        &root.path().join("robot/perception/rbm.toml"),
        "[[services]]\nname = \"vision\"\ncommand = \"b\"\n",
    );
    write(
        &root.path().join("lab/rbm.toml"),
        "[[services]]\nname = \"sim\"\ncommand = \"c\"\nsubmodules = [\"../robot\"]\n",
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
         [[services]]\nname = \"a\"\ncommand = \"a\"\n\
         [[services]]\nname = \"b\"\ncommand = \"b\"\nrestart = \"on-abnormal\"\nrestart_sec = 10\n",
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
    write(&path, "[[services]]\nname = \"a\"\ncommand = \"a\"\n");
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
        "[[services]]\nname = \"a\"\ncommand = \"a\"\n\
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
         [[services]]\nname = \"a\"\ncommand = \"a\"\n[services.options]\n\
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
            &format!("[[services]]\nname = \"a\"\ncommand = \"a\"\noptions = {{ {options} }}\n"),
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
fn a_service_sets_the_unit_section_through_dotted_keys() {
    let root = TempDir::new().unwrap();
    let path = root.path().join(FILE_NAME);
    let keys = vec![
        (
            "BindsTo".to_string(),
            vec!["docker.service".to_string(), "docker.socket".to_string()],
        ),
        ("After".to_string(), vec!["docker.service".to_string()]),
        ("OnFailure".to_string(), vec!["report.service".to_string()]),
    ];
    // A string or an array of strings, a key on a line, in the order written.
    write(
        &path,
        "[[services]]\nname = \"bridge\"\ncommand = \"a\"\n\
         unit.BindsTo = [\"docker.service\", \"docker.socket\"]\n\
         unit.After = \"docker.service\"\n\
         unit.OnFailure = \"report.service\"\n",
    );
    assert_eq!(
        keys,
        Workspace::open(&path).unwrap().units().remove(0).unit_keys
    );
    // As a table of its own, which TOML reads the same.
    write(
        &path,
        "[[services]]\nname = \"bridge\"\ncommand = \"a\"\n[services.unit]\n\
         BindsTo = [\"docker.service\", \"docker.socket\"]\nAfter = \"docker.service\"\n\
         OnFailure = \"report.service\"\n",
    );
    assert_eq!(
        keys,
        Workspace::open(&path).unwrap().units().remove(0).unit_keys
    );
    // A service without them has none.
    write(&path, "[[services]]\nname = \"bridge\"\ncommand = \"a\"\n");
    assert!(
        Workspace::open(&path)
            .unwrap()
            .units()
            .remove(0)
            .unit_keys
            .is_empty()
    );
}

#[test]
fn a_key_of_the_unit_section_is_refused_at_its_place_with_what_to_do() {
    for (text, message, pointed, help) in [
        (
            "[[services]]\nname = \"a\"\ncommand = \"a\"\nunit.after = \"b.service\"\n",
            "`after` is not the name of a key of the `[Unit]` section",
            "after",
            "systemd names its keys with a capital letter first, as `After` and `BindsTo`",
        ),
        (
            "[[services]]\nname = \"a\"\ncommand = \"a\"\nunit.Description = \"A\"\n",
            "`unit.Description` is written by rbm itself",
            "Description",
            "`description` of the service is written as `Description=`",
        ),
        (
            "[[services]]\nname = \"a\"\ncommand = \"a\"\nunit.Requires = [\"b\"]\n",
            "`unit.Requires` is written by rbm itself",
            "Requires",
            "`requires` of the service is written as `Requires=`, and its names land in `After=`",
        ),
    ] {
        let error =
            Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text).unwrap_err();
        assert_eq!(message, error.message, "{text}");
        assert_eq!(text.rfind(pointed), error.offset, "{text}");
        assert_eq!(pointed.len(), error.length, "{text}");
        assert_eq!(Some(help.to_string()), error.help, "{text}");
    }

    // Read through `Workspace::open`, the error points at the key and says
    // what rbm does with it.
    let root = TempDir::new().unwrap();
    let path = root.path().join(FILE_NAME);
    write(
        &path,
        "[[services]]\nname = \"a\"\ncommand = \"a\"\nunit.Description = \"A\"\n",
    );
    let error = Workspace::open(&path).unwrap_err();
    assert!(
        error
            .message()
            .ends_with(":4:6: `unit.Description` is written by rbm itself"),
        "{}",
        error.message()
    );
    assert_eq!(
        Some("`description` of the service is written as `Description=`"),
        error.help_text()
    );
    // A file refused for anything else says nothing to do, as before.
    write(
        &path,
        "[[services]]\nname = \"a\"\ncommand = \"a\"\noptions = { a-b = 1 }\n",
    );
    assert_eq!(None, Workspace::open(&path).unwrap_err().help_text());
}

#[test]
fn a_key_of_the_unit_section_takes_strings_that_name_something() {
    let root = TempDir::new().unwrap();
    let path = root.path().join(FILE_NAME);
    for (line, expected) in [
        (
            "unit.After = 5\n",
            "invalid type: integer `5`, expected a string or an array of strings",
        ),
        (
            "unit.After = [\"a.service\", 5]\n",
            "invalid type: integer `5`, expected a string",
        ),
        (
            "unit.After = { BindsTo = \"a.service\" }\n",
            "invalid type: map, expected a string or an array of strings",
        ),
        (
            "unit.After = \"a\\nb\"\n",
            "a: the value of `unit.After` must fit on one line",
        ),
        ("unit.After = \"\"\n", "a: `unit.After` must not be empty"),
        ("unit.After = []\n", "a: `unit.After` must not be empty"),
    ] {
        write(
            &path,
            &format!("[[services]]\nname = \"a\"\ncommand = \"a\"\n{line}"),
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
fn under_launchd_a_service_takes_no_keys_of_the_unit_section() {
    let root = TempDir::new().unwrap();
    let path = root.path().join(FILE_NAME);
    write(
        &path,
        "[launchd]\nplist_dir = \"/Library/LaunchDaemons\"\n\
         [[services]]\nname = \"a\"\ncommand = \"a\"\nunit.After = \"b\"\n",
    );
    let error = Workspace::open(&path).unwrap_err();
    assert!(
        error.message().ends_with(
            ": a: `unit.After` is a key of systemd's `[Unit]` section; launchd has none"
        ),
        "{}",
        error.message()
    );
}

#[test]
fn a_table_reads_over_several_lines_whichever_way_toml_writes_one() {
    let root = TempDir::new().unwrap();
    let path = root.path().join(FILE_NAME);
    let lines = vec![
        ("CPUAffinity".to_string(), "1 2".to_string()),
        ("Nice".to_string(), "-5".to_string()),
        ("PrivateTmp".to_string(), "true".to_string()),
    ];
    let environment = vec![
        ("ROS_DOMAIN_ID".to_string(), "42".to_string()),
        (
            "RMW_IMPLEMENTATION".to_string(),
            "rmw_cyclonedds_cpp".to_string(),
        ),
    ];

    // Dotted keys, one on a line, which an editor that knows TOML 1.0 only
    // takes as they are: the way `rbm init` writes them.
    write(
        &path,
        "[default]\nenvironment.ROS_DOMAIN_ID = 42\n\
         environment.RMW_IMPLEMENTATION = \"rmw_cyclonedds_cpp\"\n\n\
         [[services]]\nname = \"a\"\ncommand = \"a\"\n\
         options.CPUAffinity = \"1 2\"\noptions.Nice = -5\noptions.PrivateTmp = true\n",
    );
    let unit = Workspace::open(&path).unwrap().units().remove(0);
    assert_eq!(lines, unit.options);
    assert_eq!(environment, unit.environment);

    // TOML 1.1, which rbm reads too: an inline table or a list over several
    // lines, with comments inside and a comma after the last entry.
    write(
        &path,
        "[default]\nenvironment = {\n  ROS_DOMAIN_ID = 42,  # tells networks apart\n  \
         RMW_IMPLEMENTATION = \"rmw_cyclonedds_cpp\",\n}\nsource_scripts = [\n  \
         \"/opt/ros/jazzy/setup.bash\",\n  \"install/setup.bash\",  # the workspace\n]\n\n\
         [[services]]\nname = \"a\"\ncommand = \"a\"\noptions = {\n  \
         CPUAffinity = \"1 2\",\n  Nice = -5,\n  PrivateTmp = true,\n}\n",
    );
    let unit = Workspace::open(&path).unwrap().units().remove(0);
    assert_eq!(lines, unit.options);
    assert_eq!(environment, unit.environment);
    assert_eq!(
        vec![
            PathBuf::from("/opt/ros/jazzy/setup.bash"),
            root.path().join("install/setup.bash"),
        ],
        unit.source_scripts
    );

    // What is wrong inside one is pointed at: the value of `Nice`.
    let text = "[[services]]\nname = \"a\"\ncommand = \"a\"\noptions = {\n  CPUAffinity = \"1 2\",\n  Nice = [1, 2],\n}\n";
    let error = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text).unwrap_err();
    assert_eq!(
        "invalid type: sequence, expected a string, an integer or a boolean",
        error.message
    );
    assert_eq!(text.rfind("[1, 2]"), error.offset);
    assert_eq!("[1, 2]".len(), error.length);

    // The two ways of writing a table are not mixed in one.
    let text = "[default]\nenvironment = { ROS_DOMAIN_ID = 42 }\nenvironment.RMW_IMPLEMENTATION = \"rmw_cyclonedds_cpp\"\n";
    let error = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text).unwrap_err();
    assert_eq!(
        "cannot extend value of type inline table with a dotted key",
        error.message
    );
    assert_eq!(text.rfind("environment"), error.offset);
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
        "submodules = [\"src/driver_ws\", \"./perception\", \"src/empty\"]\n[[services]]\nname = \"bringup\"\ncommand = \"a\"\n",
    );
    write(
        &root.path().join("robot/src/driver_ws/rbm.toml"),
        "submodules = [\"src/vendored/bridge\"]\n[[services]]\nname = \"driver\"\ncommand = \"b\"\n",
    );
    write(
        &root
            .path()
            .join("robot/src/driver_ws/src/vendored/bridge/rbm.toml"),
        "[[services]]\nname = \"bridge\"\ncommand = \"c\"\n",
    );
    write(
        &root.path().join("robot/perception/rbm.toml"),
        "[[services]]\nname = \"vision\"\ncommand = \"d\"\n",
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
        "[[services]]\nname = \"x\"\ncommand = \"x\"\n",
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
        "submodules = [\"perception\", \"driver\"]\n[[services]]\nname = \"bringup\"\ncommand = \"a\"\n",
    );
    write(
        &root.path().join("robot/perception/rbm.toml"),
        "[[services]]\nname = \"vision\"\ncommand = \"b\"\n",
    );
    write(
        &root.path().join("robot/driver/rbm.toml"),
        "[[services]]\nname = \"chassis\"\ncommand = \"c\"\n",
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
        "submodules = [\"perception\"]\n[[services]]\nname = \"bringup\"\ncommand = \"a\"\n",
    );
    write(
        &root.path().join("robot/perception/rbm.toml"),
        "[[services]]\nname = \"bringup\"\ncommand = \"b\"\n",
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
        "[[services]]\nname = \"a\"\ncommand = \"a\"\n",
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

#[test]
fn apply_waits_as_long_as_its_table_says_and_no_longer_than_ten_minutes() {
    let parsed = |text: &str| {
        Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text)
            .map(|workspace| workspace.file.apply.confirm())
    };

    // Nothing said is two seconds; zero waits for nothing.
    assert_eq!(Ok(Duration::from_secs(2)), parsed(""));
    assert_eq!(Ok(Duration::from_secs(2)), parsed("[apply]\n"));
    assert_eq!(Ok(Duration::ZERO), parsed("[apply]\nconfirm_sec = 0\n"));
    assert_eq!(
        Ok(Duration::from_secs(600)),
        parsed("[apply]\nconfirm_sec = 600\n")
    );

    // What is not a number of seconds is refused, at the place of its value.
    for (text, message, value) in [
        (
            "[apply]\nconfirm_sec = \"two\"\n",
            "invalid type: string \"two\", expected u32",
            "\"two\"",
        ),
        (
            "[apply]\nconfirm_sec = 1.5\n",
            "invalid type: floating point `1.5`, expected u32",
            "1.5",
        ),
        (
            "[apply]\nconfirm_sec = -1\n",
            "invalid value: integer `-1`, expected u32",
            "-1",
        ),
        (
            "[apply]\nconfirm_sec = 601\n",
            "`confirm_sec` is 601, and at most 600",
            "601",
        ),
        (
            "[apply]\nwait = 2\n",
            "unknown field `wait`, expected `confirm_sec`",
            "wait",
        ),
    ] {
        let error = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text)
            .expect_err("refused");
        assert_eq!(message, error.message, "{text}");
        assert_eq!(text.rfind(value), error.offset, "{text}");
        assert_eq!(value.len(), error.length, "{text}");
    }
}

/// A service with a `healthcheck`, as `rbm.toml` writes one.
const HEALTH: &str = "[[services]]\nname = \"driver\"\ncommand = \"a\"\n\
     healthcheck.interval = \"5s\"\nhealthcheck.retries = 2\n\
     healthcheck.test = [\"LOG\", \"EtherCAT connected\"]\n";

/// Every command, as `rbm.toml` writes it, what it is read into, and what it
/// says it looks at.
fn commands() -> Vec<(String, Check, String)> {
    let text = |text: &str| text.to_string();
    let argv = |words: &[&str]| Check::Cmd(words.iter().map(|word| word.to_string()).collect());
    vec![
        (
            "[\"CMD\", \"curl\", \"-f\", \"http://localhost\"]".to_string(),
            argv(&["curl", "-f", "http://localhost"]),
            "command `curl -f http://localhost`".to_string(),
        ),
        (
            "[\"CMD\", \"sh\", \"-c\", \"echo a && echo b\"]".to_string(),
            argv(&["sh", "-c", "echo a && echo b"]),
            "command `sh -c echo a && echo b`".to_string(),
        ),
        (
            "[\"CMD-SHELL\", \"curl -f http://localhost || exit 1\"]".to_string(),
            Check::Shell(text("curl -f http://localhost || exit 1")),
            "command `curl -f http://localhost || exit 1`".to_string(),
        ),
        (
            "[\"LOG\", \"EtherCAT connected\"]".to_string(),
            Check::Log(text("EtherCAT connected")),
            "log \"EtherCAT connected\"".to_string(),
        ),
        (
            "[\"PORT\", 8765]".to_string(),
            Check::Port(Port::Local(8765)),
            "port 8765".to_string(),
        ),
        (
            "[\"PORT\", \"chassis.local:9000\"]".to_string(),
            Check::Port(Port::At {
                host: "chassis.local".to_string(),
                port: 9000,
            }),
            "port chassis.local:9000".to_string(),
        ),
        (
            "[\"URL\", \"http://localhost:8765/\"]".to_string(),
            Check::Url(text("http://localhost:8765/")),
            "url http://localhost:8765/".to_string(),
        ),
        (
            "[\"ROS1-NODE\", \"driver_node\"]".to_string(),
            Check::Node(Ros {
                generation: Generation::Ros1,
                name: text("driver_node"),
            }),
            "ros1 node driver_node".to_string(),
        ),
        (
            "[\"ROS2-NODE\", \"/driver_node\"]".to_string(),
            Check::Node(ros("/driver_node")),
            "ros2 node /driver_node".to_string(),
        ),
        (
            "[\"ROS2-TOPIC\", \"/joint_states\"]".to_string(),
            Check::Topic(ros("/joint_states")),
            "ros2 topic /joint_states".to_string(),
        ),
        (
            "[\"ROS2-SERVICE\", \"/reset\"]".to_string(),
            Check::Service(ros("/reset")),
            "ros2 service /reset".to_string(),
        ),
        (
            "[\"ROS2-ACTION\", \"/navigate\"]".to_string(),
            Check::Action(ros("/navigate")),
            "ros2 action /navigate".to_string(),
        ),
    ]
}

/// A check of ROS 2, as the `ROS2-` of its command names it.
fn ros(name: &str) -> Ros {
    Ros {
        generation: Generation::Ros2,
        name: name.to_string(),
    }
}

/// The check of the first service of a file, as its `healthcheck` says it.
fn check_of(text: &str) -> Result<Check, ConfigError> {
    Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text).map(|workspace| {
        workspace
            .units()
            .remove(0)
            .health
            .expect("the service has a test")
            .check
    })
}

#[test]
fn every_command_is_read_as_written_and_says_what_it_looks_at() {
    for (written, check, said) in commands() {
        let text =
            format!("[[services]]\nname = \"a\"\ncommand = \"a\"\nhealthcheck.test = {written}\n");
        assert_eq!(check, check_of(&text).unwrap(), "{written}");
        assert_eq!(said, check.said(), "{written}");
    }
}

#[test]
fn a_service_says_what_makes_it_healthy_with_the_defaults_where_it_does_not() {
    let root = TempDir::new().unwrap();
    let path = root.path().join(FILE_NAME);
    write(&path, HEALTH);
    let units = Workspace::open(&path).unwrap().units();
    let health = units[0].health.as_ref().expect("the service has a test");
    assert_eq!(Duration::from_secs(5), health.interval());
    assert_eq!(Duration::from_secs(5), health.timeout(), "the default");
    assert_eq!(2, health.retries());
    assert_eq!(Duration::ZERO, health.start_period(), "the default");
    assert_eq!(Check::Log("EtherCAT connected".to_string()), health.check);

    // A service without `healthcheck` has none, and the defaults are: every
    // 10 seconds, 5 to answer, 3 runs failed in a row.
    write(&path, "[[services]]\nname = \"a\"\ncommand = \"a\"\n");
    assert_eq!(None, Workspace::open(&path).unwrap().units()[0].health);
    let defaults = Health {
        interval_sec: None,
        timeout_sec: None,
        retries: None,
        start_period_sec: None,
        check: Check::Port(Port::Local(1)),
    };
    assert_eq!(Duration::from_secs(10), defaults.interval());
    assert_eq!(Duration::from_secs(5), defaults.timeout());
    assert_eq!(3, defaults.retries());
    assert_eq!(Duration::ZERO, defaults.start_period());

    // The whole of it reads as one inline table too.
    let text = "[[services]]\nname = \"a\"\ncommand = \"a\"\n\
                healthcheck = { test = [\"PORT\", \"192.168.1.9:8765\"], interval = \"30s\" }\n";
    let health = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), text)
        .unwrap()
        .units()
        .remove(0)
        .health
        .unwrap();
    assert_eq!(Some(30), health.interval_sec);
    assert_eq!(
        Check::Port(Port::At {
            host: "192.168.1.9".to_string(),
            port: 8765
        }),
        health.check
    );
    assert_eq!("port 192.168.1.9:8765", health.check.said());
}

#[test]
fn a_port_is_from_one_to_65535_and_an_address_names_its_host() {
    let with = |port: &str| {
        format!(
            "[[services]]\nname = \"a\"\ncommand = \"a\"\nhealthcheck.test = [\"PORT\", {port}]\n"
        )
    };
    assert_eq!(
        Check::Port(Port::Local(65535)),
        check_of(&with("65535")).unwrap()
    );
    assert_eq!(
        Check::Port(Port::Local(8765)),
        check_of(&with("\"8765\"")).unwrap()
    );
    assert_eq!(
        Check::Port(Port::At {
            host: "::1".to_string(),
            port: 8765
        }),
        check_of(&with("\"[::1]:8765\"")).unwrap()
    );
    for (port, message) in [
        ("0", "a port is from 1 to 65535"),
        ("65536", "a port is from 1 to 65535"),
        ("-1", "a port is from 1 to 65535"),
        ("\"\"", "`PORT` names nothing"),
        ("\"robot\"", "`robot` is no port"),
        ("\"robot:\"", "`robot:` is no port"),
        ("\":8765\"", "`:8765` names no host: HOST:PORT"),
    ] {
        let error = check_of(&with(port)).expect_err("refused");
        assert_eq!(message, error.message, "{port}");
        assert!(error.offset.is_some(), "{port}: at its place");
    }
}

#[test]
fn health_reads_the_same_as_sub_tables_dotted_keys_or_one_inline_table() {
    const FILE: &str = "/ws/rbm.toml";
    let path = Path::new(FILE);
    let expected = Workspace::parse(Path::new("/ws"), path, HEALTH)
        .unwrap()
        .units()
        .remove(0)
        .health;

    // A sub-table of the service, the list on lines of its own; and the whole
    // of it as one inline table on a line.
    for text in [
        "[[services]]\nname = \"driver\"\ncommand = \"a\"\n\
         [services.healthcheck]\ninterval = \"5s\"\nretries = 2\ntest = [\"LOG\", \"EtherCAT connected\"]\n",
        "[[services]]\nname = \"driver\"\ncommand = \"a\"\n\
         healthcheck = { interval = \"5s\", retries = 2, test = [\"LOG\", \"EtherCAT connected\"] }\n",
    ] {
        let units = Workspace::parse(Path::new("/ws"), path, text)
            .unwrap()
            .units();
        assert_eq!(expected, units[0].health, "{text}");
    }
}

#[test]
fn health_is_refused_at_its_place_for_what_would_not_work() {
    const KNOWN: &str = "`CMD`, `CMD-SHELL`, `LOG`, `PORT`, `URL`, `ROS1-NODE`, `ROS1-TOPIC`, `ROS1-SERVICE`, `ROS2-NODE`, `ROS2-TOPIC`, `ROS2-SERVICE`, `ROS2-ACTION`";
    const SERVICE: &str = "[[services]]\nname = \"a\"\ncommand = \"a\"\n";
    const TAKES: &str =
        "`test` takes a list of words, as `[\"CMD\", \"curl\", \"-f\", \"http://localhost\"]`";
    const KEYS: &str = "unknown field `wait`, expected one of `test`, `interval`, `timeout`, `retries`, `start_period`";
    const TAKES_DURATION: &str = "expected a duration, as `30s`, `5m`, `1m30s` or `2h`";
    const PORT: &str = "\nhealthcheck.test = [\"PORT\", 1]\n";
    const ONE_COMMAND: &str = "joins commands in a `CMD-SHELL` line; `test` takes one command";
    for (rest, message, place) in [
        // The table says nothing to test.
        (
            "\n[services.healthcheck]\n",
            "`[services.healthcheck]` names no `test`",
            "healthcheck",
        ),
        (
            "\n[services.healthcheck]\ninterval = \"5s\"\n",
            "`[services.healthcheck]` names no `test`",
            "healthcheck",
        ),
        (
            "\nhealthcheck.interval = \"5s\"\n",
            "`[services.healthcheck]` names no `test`",
            "healthcheck",
        ),
        (
            "\nhealthcheck = {}\n",
            "`[services.healthcheck]` names no `test`",
            "healthcheck",
        ),
        // `test` is a list of words, at least one, and says one command.
        ("\nhealthcheck.test = []\n", TAKES, "[]"),
        ("\nhealthcheck.test = \"PORT\"\n", TAKES, "\"PORT\""),
        ("\nhealthcheck.test = [[\"PORT\"]]\n", TAKES, "[\"PORT\"]"),
        ("\nhealthcheck.test = [true]\n", TAKES, "true"),
        (
            "\nhealthcheck.test = [\"ros2-topic\", \"/a\"]\n",
            &format!("unknown command `ros2-topic`, expected one of {KNOWN}"),
            "\"ros2-topic\"",
        ),
        // What each command takes.
        (
            "\nhealthcheck.test = [\"PORT\"]\n",
            "`PORT` takes one port, as `[\"PORT\", 8765]`",
            "\"PORT\"",
        ),
        (
            "\nhealthcheck.test = [\"LOG\"]\n",
            "`LOG` takes one line, as `[\"LOG\", \"EtherCAT connected\"]`",
            "\"LOG\"",
        ),
        (
            "\nhealthcheck.test = [\"CMD\"]\n",
            "`CMD` takes a program and its arguments, as `[\"CMD\", \"curl\", \"-f\", \"http://localhost\"]`",
            "\"CMD\"",
        ),
        (
            "\nhealthcheck.test = [\"CMD-SHELL\", \"a\", \"b\"]\n",
            "`CMD-SHELL` takes one line, as `[\"CMD-SHELL\", \"curl -f http://localhost\"]`",
            "\"CMD-SHELL\"",
        ),
        (
            "\nhealthcheck.test = [\"URL\", \"http://a/\", \"http://b/\"]\n",
            "`URL` takes one address, as `[\"URL\", \"http://localhost:8765/\"]`",
            "\"URL\"",
        ),
        (
            "\nhealthcheck.test = [\"ROS2-TOPIC\"]\n",
            "`ROS2-TOPIC` takes a name, as `[\"ROS2-TOPIC\", \"/joint_states\"]`",
            "\"ROS2-TOPIC\"",
        ),
        (
            "\nhealthcheck.test = [\"ROS2-TOPIC\", \"/a\", \"/b\"]\n",
            "`ROS2-TOPIC` takes a name, as `[\"ROS2-TOPIC\", \"/joint_states\"]`",
            "\"ROS2-TOPIC\"",
        ),
        // One command: a word that joins two is refused where it stands, and
        // the other commands take what follows the first for theirs.
        (
            "\nhealthcheck.test = [\"CMD\", \"curl\", \"-f\", \"a\", \"&&\", \"curl\", \"-f\", \"b\"]\n",
            &format!("`&&` {ONE_COMMAND}"),
            "\"&&\"",
        ),
        (
            "\nhealthcheck.test = [\"CMD\", \"true\", \"||\", \"false\"]\n",
            &format!("`||` {ONE_COMMAND}"),
            "\"||\"",
        ),
        (
            "\nhealthcheck.test = [\"CMD-SHELL\", \"a\", \"&&\", \"b\"]\n",
            "`CMD-SHELL` takes one line, as `[\"CMD-SHELL\", \"curl -f http://localhost\"]`",
            "\"CMD-SHELL\"",
        ),
        (
            "\nhealthcheck.test = [\"PORT\", 8765, \"&&\", \"LOG\", \"ready\"]\n",
            "`PORT` takes one port, as `[\"PORT\", 8765]`",
            "\"PORT\"",
        ),
        (
            "\nhealthcheck.test = [\"LOG\", \"ready\", \"&&\", \"PORT\", 1]\n",
            "`LOG` takes one line, as `[\"LOG\", \"EtherCAT connected\"]`",
            "\"LOG\"",
        ),
        // A command that names nothing.
        (
            "\nhealthcheck.test = [\"LOG\", \" \"]\n",
            "`LOG` names nothing",
            "\" \"",
        ),
        (
            "\nhealthcheck.test = [\"LOG-UNHEALTHY\", \"FATAL\"]\n",
            &format!("unknown command `LOG-UNHEALTHY`, expected one of {KNOWN}"),
            "\"LOG-UNHEALTHY\"",
        ),
        (
            "\nhealthcheck.test = [\"CMD-SHELL\", \"\"]\n",
            "`CMD-SHELL` names nothing",
            "\"\"",
        ),
        (
            "\nhealthcheck.test = [\"URL\", \"\"]\n",
            "`URL` names nothing",
            "\"\"",
        ),
        (
            "\nhealthcheck.test = [\"ROS2-NODE\", \" \"]\n",
            "`ROS2-NODE` names nothing",
            "\" \"",
        ),
        // A port, an address and a kind.
        (
            "\nhealthcheck.test = [\"PORT\", 0]\n",
            "a port is from 1 to 65535",
            "0",
        ),
        (
            "\nhealthcheck.test = [\"PORT\", 65536]\n",
            "a port is from 1 to 65535",
            "65536",
        ),
        (
            "\nhealthcheck.test = [\"PORT\", \"a\"]\n",
            "`a` is no port",
            "\"a\"",
        ),
        (
            "\nhealthcheck.test = [\"PORT\", \":8765\"]\n",
            "`:8765` names no host: HOST:PORT",
            "\":8765\"",
        ),
        // An address rbm does not fetch, and one that is none.
        (
            "\nhealthcheck.test = [\"URL\", \"https://localhost/\"]\n",
            "an https address is checked with a `CMD` check and curl",
            "\"https://localhost/\"",
        ),
        (
            "\nhealthcheck.test = [\"URL\", \"localhost:8765\"]\n",
            "`URL` takes an http address, as `http://localhost:8765/`",
            "\"localhost:8765\"",
        ),
        // A command of ROS is one word: the ROS and what it asks are not two,
        // and ROS 1 lists no actions.
        (
            "\nhealthcheck.test = [\"ROS2\", \"TOPIC\", \"/a\"]\n",
            &format!("unknown command `ROS2`, expected one of {KNOWN}"),
            "\"ROS2\"",
        ),
        (
            "\nhealthcheck.test = [\"ROS1-ACTION\", \"/navigate\"]\n",
            "`ROS1-ACTION` is no command: ROS 1 lists no actions",
            "\"ROS1-ACTION\"",
        ),
        // A duration, at least a second for the two that are not nothing.
        (
            &format!("{PORT}healthcheck.interval = \"5x\"\n"),
            "`interval` is `5x`, and a duration is `30s`, `5m`, `1m30s` or `2h`",
            "\"5x\"",
        ),
        (
            &format!("{PORT}healthcheck.timeout = \"500ms\"\n"),
            "`timeout` is `500ms`, and a duration is `30s`, `5m`, `1m30s` or `2h`",
            "\"500ms\"",
        ),
        (
            &format!("{PORT}healthcheck.interval = \"0s\"\n"),
            "`interval` is `0s`, and at least `1s`",
            "\"0s\"",
        ),
        (
            &format!("{PORT}healthcheck.timeout = \"0s\"\n"),
            "`timeout` is `0s`, and at least `1s`",
            "\"0s\"",
        ),
        (
            &format!("{PORT}healthcheck.interval = \"25h\"\n"),
            "`interval` is `25h`, and at most `24h`",
            "\"25h\"",
        ),
        (
            &format!("{PORT}healthcheck.start_period = \"86401s\"\n"),
            "`start_period` is `86401s`, and at most `24h`",
            "\"86401s\"",
        ),
        (
            &format!("{PORT}healthcheck.retries = 0\n"),
            "`retries` is 0, and at least 1",
            "0",
        ),
        // What the reader says, as anywhere else.
        (&format!("{PORT}healthcheck.wait = 1\n"), KEYS, "wait"),
        (
            &format!("{PORT}healthcheck.interval = 30\n"),
            &format!("invalid type: integer `30`, {TAKES_DURATION}"),
            "30",
        ),
        (
            &format!("{PORT}healthcheck.retries = \"3\"\n"),
            "invalid type: string \"3\", expected u32",
            "\"3\"",
        ),
        (
            "\nhealthcheck = 1\n",
            "invalid type: integer `1`, expected a table of a health check",
            "1",
        ),
    ] {
        let text = format!("{SERVICE}{rest}");
        let error = Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), &text)
            .expect_err("refused");
        assert_eq!(message, error.message, "{text}");
        assert_eq!(text.rfind(place), error.offset, "{text}: {message}");
        assert_eq!(place.len(), error.length, "{text}: {message}");
    }

    // Durations are read to the second, and the edges are taken.
    let edges = "\n[services.healthcheck]\ninterval = \"1s\"\ntimeout = \"24h\"\nretries = 101\nstart_period = \"0s\"\ntest = [\"PORT\", 1]\n";
    let health = Workspace::parse(
        Path::new("/ws"),
        Path::new("/ws/rbm.toml"),
        &format!("{SERVICE}{edges}"),
    )
    .unwrap()
    .units()
    .remove(0)
    .health
    .expect("a test");
    assert_eq!(Duration::from_secs(1), health.interval());
    assert_eq!(Duration::from_secs(86400), health.timeout());
    assert_eq!(101, health.retries());
    assert_eq!(Duration::ZERO, health.start_period());
    let mixed = "\nhealthcheck.interval = \"1m30s\"\nhealthcheck.timeout = \"2h\"\nhealthcheck.start_period = \"1h1m1s\"\nhealthcheck.test = [\"PORT\", 1]\n";
    let health = Workspace::parse(
        Path::new("/ws"),
        Path::new("/ws/rbm.toml"),
        &format!("{SERVICE}{mixed}"),
    )
    .unwrap()
    .units()
    .remove(0)
    .health
    .unwrap();
    assert_eq!(Duration::from_secs(90), health.interval());
    assert_eq!(Duration::from_secs(7200), health.timeout());
    assert_eq!(Duration::from_secs(3661), health.start_period());
}
