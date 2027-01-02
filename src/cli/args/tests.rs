use std::path::Path;

use super::*;

fn completion(arguments: &[&str]) -> Result<CompletionCommand, clap::Error> {
    let mut all = vec!["rbm", "set", "completion"];
    all.extend(arguments);
    let cli = parse_from(all)?;
    let Commands::Set {
        command: Some(SetCommand::Completion { command }),
        ..
    } = cli.command
    else {
        panic!("expected the completion command")
    };
    Ok(command)
}

#[test]
fn generate_accepts_supported_shells_only() {
    for (input, expected) in [
        ("bash", CompletionShell::Bash),
        ("zsh", CompletionShell::Zsh),
        ("fish", CompletionShell::Fish),
    ] {
        assert!(matches!(
            completion(&["generate", input]).unwrap(),
            CompletionCommand::Generate { shell } if shell == expected
        ));
    }
    assert!(completion(&["generate", "tcsh"]).is_err());
    assert!(completion(&["generate"]).is_err());
}

#[test]
fn install_scope_flags_conflict_and_root_stages_either_scope() {
    assert!(completion(&["install", "--global", "--user"]).is_err());
    assert!(completion(&["uninstall", "--global", "--user"]).is_err());

    assert!(matches!(
        completion(&["install", "--global", "--root", "/tmp/stage", "--shell", "zsh"]).unwrap(),
        CompletionCommand::Install {
            shell,
            global: true,
            user: false,
            no_rc: false,
            root: Some(path),
        } if shell == vec![CompletionShell::Zsh] && path == Path::new("/tmp/stage")
    ));
    assert!(matches!(
        completion(&["install", "--user"]).unwrap(),
        CompletionCommand::Install {
            shell,
            global: false,
            user: true,
            no_rc: false,
            root: None,
        } if shell.is_empty()
    ));
    assert!(matches!(
        completion(&["uninstall", "--user", "--root", "/tmp/stage", "--no-rc"]).unwrap(),
        CompletionCommand::Uninstall {
            shell,
            global: false,
            user: true,
            no_rc: true,
            root: Some(path),
        } if shell.is_empty() && path == Path::new("/tmp/stage")
    ));
    assert!(matches!(
        completion(&["uninstall", "--global"]).unwrap(),
        CompletionCommand::Uninstall {
            shell,
            global: true,
            user: false,
            no_rc: false,
            root: None,
        } if shell.is_empty()
    ));
}

#[test]
fn the_shell_option_is_repeatable_and_keeps_the_given_order() {
    let CompletionCommand::Install { shell, .. } =
        completion(&["install", "--shell", "fish", "-s", "bash"]).unwrap()
    else {
        panic!("install expected");
    };
    assert_eq!(vec![CompletionShell::Fish, CompletionShell::Bash], shell);
    // An unknown shell is rejected rather than silently ignored.
    assert!(completion(&["install", "--shell", "tcsh"]).is_err());
}

#[test]
fn the_file_is_named_before_or_after_the_command_and_the_command_s_wins() {
    let options = |arguments: &[&str]| Options::from(&parse_from(arguments).unwrap()).unwrap();

    assert!(options(&["rbm", "--user", "list"]).user);
    assert!(options(&["rbm", "list", "--global"]).global);
    assert!(
        options(&["rbm", "-c", "x.toml", "status", "-l"])
            .config
            .is_some()
    );
    assert!(options(&["rbm", "prune", "--user"]).user);
    let both = options(&["rbm", "--user", "list", "-c", "x.toml"]);
    assert_eq!(Some(Path::new("x.toml")), both.config.as_deref());
    assert!(!both.user);

    // The switches are the command's own: they have no place before it.
    let switches = options(&["rbm", "start", "-a", "-d"]);
    assert!(switches.all && switches.dry_run);
    assert!(parse_from(["rbm", "--all", "status"]).is_err());
}

#[test]
fn a_file_option_is_refused_where_there_is_no_file_to_act_on() {
    for arguments in [
        vec!["rbm", "--user", "set", "ros2"],
        vec!["rbm", "-c", "x.toml", "set", "ros2", "--global"],
        vec!["rbm", "--global", "set", "completion", "install"],
        vec!["rbm", "--user", "set", "colcon"],
        vec!["rbm", "--user", "set", "wsl"],
        vec!["rbm", "--user", "upgrade"],
    ] {
        let cli = parse_from(arguments.clone()).unwrap();
        let error = Options::from(&cli).expect_err("a command without a file");
        assert!(
            error.message().contains("does not act on a rbm.toml"),
            "{arguments:?}: {}",
            error.message()
        );
    }
}

#[test]
fn a_switch_is_refused_by_the_commands_it_does_not_belong_to() {
    // `add` and `set` ask their questions themselves, `list` and `status`
    // only read, and `start` and its kind ask nothing `--force` could answer.
    // The demo file is not a short one: `--demo` and `--minimal` exclude each
    // other.
    for arguments in [
        vec!["rbm", "add", "--force"],
        vec!["rbm", "build", "--force"],
        vec!["rbm", "list", "--all"],
        vec!["rbm", "status", "--dry-run"],
        vec!["rbm", "set", "--all"],
        vec!["rbm", "logs", "--force"],
        vec!["rbm", "start", "--force"],
        vec!["rbm", "prune", "--all"],
        vec!["rbm", "submodule", "status", "--force"],
        vec!["rbm", "submodule", "--force"],
        vec!["rbm", "upgrade", "--force"],
        vec!["rbm", "upgrade", "--all"],
        vec!["rbm", "init", "--demo", "--minimal"],
        vec!["rbm", "doctor", "--force"],
        vec!["rbm", "doctor", "--all"],
        vec!["rbm", "doctor", "--dry-run"],
    ] {
        let error = parse_from(arguments.clone()).expect_err("refused");
        assert_eq!(2, error.exit_code(), "{arguments:?}");
    }
    // What a command takes, it takes after its name.
    for arguments in [
        vec![
            "rbm",
            "upgrade",
            "-d",
            "--releases",
            "https://example.com/rbm/releases",
        ],
        vec!["rbm", "set", "ros2", "--force", "--dry-run", "--global"],
        vec!["rbm", "init", "-f", "-d"],
        vec!["rbm", "init", "--demo", "-f", "-d"],
        vec!["rbm", "uninstall", "-a", "-f", "-d", "--user"],
        vec!["rbm", "start", "-a", "-d"],
        vec!["rbm", "prune", "-f", "-d", "--global"],
        vec!["rbm", "add", "-c", "x.toml", "--all-packages"],
        vec!["rbm", "build", "-d", "--user", "talker"],
        vec!["rbm", "submodule", "add", "-f", "-d", "perception"],
        vec!["rbm", "submodule", "remove", "-f", "perception", "--user"],
    ] {
        parse_from(arguments.clone()).unwrap_or_else(|error| panic!("{arguments:?}: {error}"));
    }
}

#[test]
fn status_watches_and_checks_apart_from_long() {
    let flags = |arguments: &[&str]| match parse_from(arguments).unwrap().command {
        Commands::Status { watch, check, .. } => (watch, check),
        _ => panic!("expected status"),
    };
    assert_eq!((true, false), flags(&["rbm", "status", "--watch"]));
    assert_eq!(
        (true, false),
        flags(&["rbm", "status", "--watch", "--json"])
    );
    assert_eq!((false, true), flags(&["rbm", "status", "--check"]));
    assert_eq!(
        (true, true),
        flags(&["rbm", "status", "--watch", "--check"])
    );
    assert_eq!((false, false), flags(&["rbm", "status"]));
    // `--long` passes on what the manager prints, which rbm can neither draw
    // again nor ask about a file; `--machine` shows no file to ask about.
    for arguments in [
        vec!["rbm", "status", "--watch", "--long"],
        vec!["rbm", "status", "--watch", "-l"],
        vec!["rbm", "status", "--check", "--long"],
        vec!["rbm", "status", "--check", "--machine"],
    ] {
        let error = parse_from(arguments.clone()).expect_err("refused");
        assert_eq!(2, error.exit_code(), "{arguments:?}");
    }
}

#[test]
fn apply_waits_as_long_as_it_is_told_to() {
    let wait = |arguments: &[&str]| match parse_from(arguments).unwrap().command {
        Commands::Apply { wait, .. } => wait,
        _ => panic!("expected apply"),
    };
    // Without `--wait` the file says how long.
    assert_eq!(None, wait(&["rbm", "apply"]));
    // Services named come after it as they do after every option.
    assert_eq!(Some(5), wait(&["rbm", "apply", "--wait", "5", "talker"]));
    assert_eq!(Some(0), wait(&["rbm", "apply", "--wait=0"]));
    // What is not a number of seconds is refused.
    let error = parse_from(["rbm", "apply", "--wait", "soon"]).expect_err("refused");
    assert_eq!(2, error.exit_code());
}

#[test]
fn the_four_commands_build_first_when_asked() {
    let build = |arguments: &[&str]| match parse_from(arguments).unwrap().command {
        Commands::Install { build, .. }
        | Commands::Apply { build, .. }
        | Commands::Start { build, .. }
        | Commands::Restart { build, .. } => build,
        _ => panic!("expected a command that builds"),
    };

    // Not asked, nothing is built; `-b` is `--build`, and it comes before or
    // after the services.
    assert!(!build(&["rbm", "apply"]).build);
    assert!(build(&["rbm", "apply", "-b"]).asked());
    assert!(build(&["rbm", "i", "talker", "--build"]).asked());
    assert!(build(&["rbm", "start", "talker", "-b"]).asked());
    assert!(build(&["rbm", "restart", "-b"]).asked());
    // What the run as root is given: that the build was done, which is then
    // not asked for again.
    assert_eq!(
        vec![OsString::from("--built")],
        build(&["rbm", "apply", "-b", "talker"]).carried(&[])
    );
    assert_eq!(
        vec![OsString::from("--built")],
        build(&["rbm", "restart", "talker", "--build"]).carried(&[])
    );
    let done = build(&["rbm", "apply", "--build", "--built"]);
    assert!(!done.asked());
    assert_eq!(Vec::<OsString>::new(), done.carried(&[]));
    // The mark alone says nothing: it belongs to `--build`.
    let error = parse_from(["rbm", "apply", "--built"]).expect_err("refused");
    assert_eq!(2, error.exit_code());
    let error = parse_from(["rbm", "start", "--built"]).expect_err("refused");
    assert_eq!(2, error.exit_code());
    // Not every command builds.
    for command in ["uninstall", "stop", "enable", "disable"] {
        assert!(
            parse_from(["rbm", command, "--build"]).is_err(),
            "{command}"
        );
    }
}

#[test]
fn a_build_stops_what_runs_it_as_told_or_asks() {
    let build = |arguments: &[&str]| match parse_from(arguments).unwrap().command {
        Commands::Install { build, .. }
        | Commands::Apply { build, .. }
        | Commands::Start { build, .. }
        | Commands::Restart { build, .. } => build,
        _ => panic!("expected a command that builds"),
    };
    let stopping = |arguments: &[&str]| {
        Options::from(&parse_from(arguments).unwrap())
            .unwrap()
            .stopping
    };
    let named =
        |names: &[&str]| Stopping::Only(names.iter().map(|name| name.to_string()).collect());

    // Left out, the person is asked; bare, every one that runs what is built
    // is stopped; after `=`, those named, apart by commas, as everywhere else
    // by unit or without the suffix; `--no-stop` stops none.
    assert_eq!(Stopping::Ask, stopping(&["rbm", "build"]));
    assert_eq!(Stopping::Ask, stopping(&["rbm", "apply", "--build"]));
    assert_eq!(Stopping::All, stopping(&["rbm", "build", "--stop"]));
    assert_eq!(
        Stopping::All,
        stopping(&["rbm", "apply", "--build", "--stop"])
    );
    assert_eq!(Stopping::All, stopping(&["rbm", "build", "--stop="]));
    assert_eq!(
        named(&["talker", "listener.service"]),
        stopping(&["rbm", "apply", "-b", "--stop=talker,listener.service"])
    );
    assert_eq!(Stopping::None, stopping(&["rbm", "build", "--no-stop"]));
    assert_eq!(
        Stopping::None,
        stopping(&["rbm", "restart", "--build", "--no-stop"])
    );

    // One answer, not both.
    for arguments in [
        vec!["rbm", "build", "--stop", "--no-stop"],
        vec!["rbm", "apply", "--build", "--no-stop", "--stop=x"],
    ] {
        let error = parse_from(arguments.clone()).expect_err("refused");
        assert_eq!(2, error.exit_code(), "{arguments:?}");
    }
    // They belong to a build: on the four commands only with `--build`, and
    // nowhere else at all.
    for command in ["install", "apply", "start", "restart"] {
        for option in ["--stop", "--no-stop"] {
            let error = parse_from(["rbm", command, option]).expect_err("refused");
            assert_eq!(2, error.exit_code(), "{command} {option}");
        }
    }
    for command in ["uninstall", "stop", "enable", "disable", "apply"] {
        assert!(parse_from(["rbm", command, "--stop"]).is_err(), "{command}");
    }

    // What the run as root is given: what was stopped, with `--built`, which
    // reads it back and carries nothing on.
    assert_eq!(
        ["--built", "--stopped", "talker.service", "listener.service"]
            .map(OsString::from)
            .to_vec(),
        build(&["rbm", "apply", "-b"])
            .carried(&["talker.service".to_string(), "listener.service".to_string()])
    );
    let done = build(&[
        "rbm",
        "apply",
        "--build",
        "--built",
        "--stopped",
        "talker.service",
        "listener.service",
    ]);
    assert!(!done.asked());
    assert_eq!(vec!["talker.service", "listener.service"], done.stopped);
    assert_eq!(Vec::<OsString>::new(), done.carried(&done.stopped));
    // The list belongs to `--built`: it is not for the run that builds.
    let error = parse_from(["rbm", "apply", "--build", "--stopped", "talker.service"])
        .expect_err("refused");
    assert_eq!(2, error.exit_code());
}

#[test]
fn after_build_the_dash_dash_hands_the_rest_to_colcon() {
    // Everything after `--` belongs to colcon, whatever it looks like: rbm's own
    // options are read before it only.
    let cli = parse_from([
        "rbm",
        "build",
        "-d",
        "--user",
        "talker",
        "driver",
        "--",
        "--dry-run",
        "--force",
        "--packages-skip",
        "x",
    ])
    .unwrap();
    let Commands::Build {
        services,
        colcon,
        scope,
        plan,
        ..
    } = cli.command
    else {
        panic!("expected the build command")
    };
    assert_eq!(["talker", "driver"], services.as_slice());
    assert_eq!(
        ["--dry-run", "--force", "--packages-skip", "x"],
        colcon.as_slice()
    );
    assert!(scope.user && plan.dry_run);
}

#[test]
fn the_commands_over_the_units_take_the_services_by_name() {
    fn named(command: &str) -> (Vec<String>, bool) {
        let cli = parse_from(["rbm", command, "chassis.service", "driver", "--dry-run"]).unwrap();
        let (services, dry_run) = match cli.command {
            Commands::Install {
                services, switches, ..
            }
            | Commands::Apply {
                services, switches, ..
            }
            | Commands::Uninstall {
                services, switches, ..
            } => (services, switches.dry_run),
            _ => panic!("a command over the units"),
        };
        (services, dry_run)
    }

    // By unit or without the suffix, as many as named, with the switches of
    // the command beside them; `i` is `install`.
    for command in ["install", "i", "apply", "uninstall"] {
        let (services, dry_run) = named(command);
        assert_eq!(vec!["chassis.service", "driver"], services, "{command}");
        assert!(dry_run, "{command}");
    }
}

#[test]
fn submodule_takes_its_file_before_or_after_its_subcommand() {
    let options = |arguments: &[&str]| Options::from(&parse_from(arguments).unwrap()).unwrap();

    // Without a subcommand it is `status`, on the file named before it.
    assert!(options(&["rbm", "--user", "submodule"]).user);
    assert!(
        options(&["rbm", "-c", "x.toml", "submodule"])
            .config
            .is_some()
    );
    // After the subcommand too, on either side of it, and winning over one
    // given before it.
    assert!(options(&["rbm", "submodule", "status", "--global"]).global);
    assert!(
        options(&["rbm", "submodule", "-c", "x.toml", "status"])
            .config
            .is_some()
    );
    let both = options(&["rbm", "--user", "submodule", "add", "-c", "x.toml"]);
    assert_eq!(Some(Path::new("x.toml")), both.config.as_deref());
    assert!(!both.user);
    assert!(options(&["rbm", "submodule", "remove", "perception", "-d"]).dry_run);

    // Nothing to take out is not a command.
    assert!(parse_from(["rbm", "submodule", "remove"]).is_err());
}

#[test]
fn the_completion_is_a_subcommand_of_set() {
    // Without one of its own, it is not a command.
    let error = parse_from(["rbm", "set", "completion"]).expect_err("refused");
    assert_eq!(2, error.exit_code());

    // Its options are its own: the file options do not reach it.
    let options = |arguments: &[&str]| Options::from(&parse_from(arguments).unwrap()).unwrap();
    let scoped = options(&["rbm", "set", "completion", "install", "--user"]);
    assert!(!scoped.user && !scoped.global);
}

#[test]
fn set_colcon_takes_the_options_of_colcon_build() {
    fn colcon(arguments: &[&str]) -> Result<(ColconSettings, bool, bool), clap::Error> {
        let mut all = vec!["rbm", "set", "colcon"];
        all.extend(arguments);
        let Commands::Set {
            command:
                Some(SetCommand::Colcon {
                    settings,
                    global,
                    plan,
                }),
            ..
        } = parse_from(all)?.command
        else {
            panic!("expected `set colcon`")
        };
        Ok((settings, global, plan.dry_run))
    }

    // A flag stands alone for on, and takes off; its `--global` and `-d` are
    // its own.
    let (settings, global, dry_run) = colcon(&[
        "--symlink-install",
        "--merge-install",
        "off",
        "--continue-on-error=off",
        "--global",
        "-d",
    ])
    .unwrap();
    assert_eq!(Some(Switch::On), settings.symlink_install);
    assert_eq!(Some(Switch::Off), settings.merge_install);
    assert_eq!(Some(Switch::Off), settings.continue_on_error);
    assert!(global && dry_run);

    // What takes a word takes off too, and what starts with a dash.
    let (settings, global, _) = colcon(&[
        "--executor",
        "sequential",
        "--parallel-workers",
        "4",
        "--cmake-args",
        "-DA=1 --DB=2",
    ])
    .unwrap();
    assert_eq!(Some(Executor::Sequential), settings.executor);
    assert_eq!(Some("4".to_string()), settings.parallel_workers);
    assert_eq!(
        Some("-DA=1 --DB=2".to_string()),
        settings.cmake_args,
        "read up to the end"
    );
    assert_eq!(None, settings.cmake_target);
    assert!(!global);
    // An executor colcon does not have is refused.
    assert!(colcon(&["--executor", "bogus"]).is_err());

    // The event handlers, as many as named, up to the next option; and any
    // other option by its name, in a pair with what it takes.
    let (settings, _, _) = colcon(&[
        "--event-handlers",
        "console_cohesion-",
        "console_direct+",
        "--option",
        "cmake-clean-cache",
        "on",
        "--option",
        "cmake-args",
        "-DA=1",
        "--cmake-target",
        "install",
    ])
    .unwrap();
    assert_eq!(
        ["console_cohesion-", "console_direct+"],
        settings.event_handlers.as_slice()
    );
    assert_eq!(
        ["cmake-clean-cache", "on", "cmake-args", "-DA=1"],
        settings.option.as_slice()
    );
    assert_eq!(Some("install".to_string()), settings.cmake_target);
    // A pair is two words.
    assert!(colcon(&["--option", "cmake-clean-cache"]).is_err());
}

#[test]
fn set_catkin_configures_the_workspace_of_one_file() {
    fn catkin(arguments: &[&str]) -> Result<(CatkinSettings, Option<PathBuf>, bool), clap::Error> {
        let mut all = vec!["rbm", "set", "catkin"];
        all.extend(arguments);
        let Commands::Set {
            command:
                Some(SetCommand::Catkin {
                    settings,
                    config,
                    plan,
                    ..
                }),
            ..
        } = parse_from(all)?.command
        else {
            panic!("expected `set catkin`")
        };
        Ok((settings, config, plan.dry_run))
    }

    let (settings, config, dry_run) = catkin(&[
        "--install",
        "--isolate-install",
        "off",
        "--jobs",
        "4",
        "--buildlist",
        "a",
        "b",
        "--skiplist",
        "c",
        "--cmake-args",
        "-DA=1",
        "--make-args",
        "-j2",
        "--catkin-make-args",
        "tests",
        "--option",
        "devel_layout",
        "merged",
        "-c",
        "ws/rbm.toml",
        "-d",
    ])
    .unwrap();
    assert_eq!(Some(Switch::On), settings.install);
    assert_eq!(Some(Switch::Off), settings.isolate_install);
    assert_eq!(Some("4".to_string()), settings.jobs);
    assert_eq!(["a", "b"], settings.buildlist.as_slice());
    assert_eq!(["c"], settings.skiplist.as_slice());
    assert_eq!(Some("-DA=1".to_string()), settings.cmake_args);
    assert_eq!(Some("-j2".to_string()), settings.make_args);
    assert_eq!(Some("tests".to_string()), settings.catkin_make_args);
    assert_eq!(["devel_layout", "merged"], settings.option.as_slice());
    assert_eq!(Some(Path::new("ws/rbm.toml")), config.as_deref());
    assert!(dry_run);

    // The file is the one it names, or the one named before `set`, and its
    // own wins. It is a file that is acted on, so a scope before `set` is
    // taken, and refused where the command runs.
    let options = |arguments: &[&str]| Options::from(&parse_from(arguments).unwrap()).unwrap();
    assert_eq!(
        Some(Path::new("ws/rbm.toml")),
        options(&["rbm", "set", "catkin", "-c", "ws/rbm.toml"])
            .config
            .as_deref()
    );
    assert_eq!(
        Some(Path::new("own.toml")),
        options(&["rbm", "-c", "top.toml", "set", "catkin", "-c", "own.toml"])
            .config
            .as_deref()
    );
    let plain = options(&["rbm", "set", "catkin"]);
    assert!(plain.config.is_none() && !plain.user && !plain.global);
    assert!(options(&["rbm", "--user", "set", "catkin"]).user);
}

#[test]
fn set_ros2_takes_the_three_variables_after_its_name() {
    fn ros2(arguments: &[&str]) -> Result<SetCommand, clap::Error> {
        let mut all = vec!["rbm", "set", "ros2"];
        all.extend(arguments);
        let Commands::Set {
            command: Some(command),
            ..
        } = parse_from(all)?.command
        else {
            panic!("expected `set`")
        };
        Ok(command)
    }

    // Each with its value, and bare for its default.
    let SetCommand::Ros2 {
        domain_id,
        rmw,
        localhost_only,
        global,
        confirm,
    } = ros2(&[
        "--domain-id",
        "42",
        "--rmw",
        "fastrtps",
        "--localhost-only=0",
        "--global",
        "-f",
        "-d",
    ])
    .unwrap()
    else {
        panic!("expected `set ros2`")
    };
    assert_eq!(
        [
            Some(Given::Value("42".to_string())),
            Some(Given::Value("fastrtps".to_string())),
            Some(Given::Value("0".to_string()))
        ],
        [domain_id, rmw, localhost_only].map(Given::parse)
    );
    // `--global` and the switches are its own.
    assert!(global && confirm.force && confirm.dry_run);

    let SetCommand::Ros2 {
        domain_id,
        rmw,
        localhost_only,
        global,
        confirm,
    } = ros2(&["--domain-id", "--rmw", "--localhost-only"]).unwrap()
    else {
        panic!("expected `set ros2`")
    };
    assert_eq!(
        [Some(Given::Bare), Some(Given::Bare), Some(Given::Bare)],
        [domain_id, rmw, localhost_only].map(Given::parse)
    );
    assert!(!global && !confirm.force && !confirm.dry_run);

    let SetCommand::Ros2 {
        domain_id,
        rmw,
        localhost_only,
        ..
    } = ros2(&[]).unwrap()
    else {
        panic!("expected `set ros2`")
    };
    assert_eq!(
        [None, None, None],
        [domain_id, rmw, localhost_only].map(Given::parse)
    );
}

#[test]
fn an_option_before_its_subcommand_is_refused_with_a_tip() {
    // An option of a subcommand, given before its name, says where it goes.
    for (arguments, tip) in [
        (
            vec!["rbm", "set", "--domain-id", "42"],
            "`--domain-id` is an option of `rbm set ros2`, and goes after the name of the subcommand",
        ),
        (
            vec!["rbm", "set", "--symlink-install"],
            "`--symlink-install` is an option of `rbm set colcon`, and goes after the name of the subcommand",
        ),
        (
            vec!["rbm", "set", "--cmake-args", "-DA=1"],
            "`--cmake-args` is an option of `rbm set colcon` and `rbm set catkin`, and goes after the name of the subcommand",
        ),
        (
            vec!["rbm", "submodule", "--force"],
            "`--force` is an option of `rbm submodule add` and `rbm submodule remove`, and goes after the name of the subcommand",
        ),
    ] {
        let error = parse_from(arguments.clone()).expect_err("refused");
        assert_eq!(2, error.exit_code(), "{arguments:?}");
        assert!(
            error.render().to_string().contains(tip),
            "{arguments:?}: {}",
            error.render()
        );
    }

    // With nothing to point at there is no tip.
    let plain = parse_from(["rbm", "set", "ros2", "--bogus"]).expect_err("refused");
    assert!(!plain.render().to_string().contains("tip: `"));

    // With colors on, as the usage is styled then.
    let colored =
        parse_from(["rbm", "--color", "always", "set", "--domain-id", "42"]).expect_err("refused");
    assert!(
        colored
            .render()
            .to_string()
            .contains("is an option of `rbm set ros2`")
    );
}

#[test]
fn set_wsl_takes_its_switches_after_its_name() {
    fn wsl(arguments: &[&str]) -> Result<Confirmation, clap::Error> {
        let mut all = vec!["rbm", "set", "wsl"];
        all.extend(arguments);
        let Commands::Set {
            command: Some(SetCommand::Wsl { confirm }),
            ..
        } = parse_from(all)?.command
        else {
            panic!("expected `set wsl`")
        };
        Ok(confirm)
    }

    // The file of the machine: `--force` and `--dry-run`, and no scope of its own.
    let confirm = wsl(&["-f", "-d"]).unwrap();
    assert!(confirm.force && confirm.dry_run);
    assert!(wsl(&["--global"]).is_err());
    let options = |arguments: &[&str]| Options::from(&parse_from(arguments).unwrap()).unwrap();
    let before = options(&["rbm", "set", "--force", "--dry-run", "wsl"]);
    assert!(before.force && before.dry_run && !before.global);
}

#[test]
fn upgrade_takes_an_index_a_channel_and_a_dry_run() {
    let Commands::Upgrade {
        releases,
        beta,
        release,
        plan,
    } = parse_from([
        "rbm",
        "upgrade",
        "--releases",
        "https://example.com/rbm/releases",
    ])
    .unwrap()
    .command
    else {
        panic!("expected `upgrade`")
    };
    assert_eq!(
        Some("https://example.com/rbm/releases".to_string()),
        releases
    );
    assert!(!beta && !release);
    assert!(!plan.dry_run);

    // Both stand alone, and the release index takes what it is given.
    let Commands::Upgrade {
        releases,
        beta,
        release,
        plan,
    } = parse_from(["rbm", "upgrade", "-d"]).unwrap().command
    else {
        panic!("expected `upgrade`")
    };
    assert_eq!(None, releases);
    assert!(!beta && !release);
    assert!(plan.dry_run);
    assert!(parse_from(["rbm", "upgrade", "--releases"]).is_err());

    // One channel or the other: the beta or the release.
    let Commands::Upgrade { beta, release, .. } = parse_from(["rbm", "upgrade", "--beta", "-d"])
        .unwrap()
        .command
    else {
        panic!("expected `upgrade`")
    };
    assert!(beta && !release);
    let Commands::Upgrade { beta, release, .. } =
        parse_from(["rbm", "upgrade", "--release"]).unwrap().command
    else {
        panic!("expected `upgrade`")
    };
    assert!(!beta && release);
    let error = parse_from(["rbm", "upgrade", "--beta", "--release"]).expect_err("one channel");
    assert_eq!(2, error.exit_code());
    assert!(error.to_string().contains("cannot be used with"), "{error}");
}

#[test]
fn doctor_takes_the_file_options_and_json() {
    let Commands::Doctor { json, scope } = parse_from(["rbm", "doctor", "--json", "--user"])
        .unwrap()
        .command
    else {
        panic!("expected `doctor`")
    };
    assert!(json && scope.user);

    // The file options go before or after its name, as by any command.
    let options = |arguments: &[&str]| Options::from(&parse_from(arguments).unwrap()).unwrap();
    assert!(options(&["rbm", "--global", "doctor"]).global);
    assert!(options(&["rbm", "doctor", "-c", "x.toml"]).config.is_some());
}

#[test]
fn rejects_unknown_color_choice() {
    let error = parse_from([
        "rbm",
        "--color",
        "rainbow",
        "set",
        "completion",
        "generate",
        "bash",
    ])
    .expect_err("unknown color choice must fail");
    assert_eq!(clap::error::ErrorKind::InvalidValue, error.kind());
}

#[test]
fn quiet_and_verbose_conflict() {
    let error = parse_from([
        "rbm",
        "--quiet",
        "--verbose",
        "set",
        "completion",
        "generate",
        "bash",
    ])
    .expect_err("quiet and verbose must conflict");
    assert_eq!(clap::error::ErrorKind::ArgumentConflict, error.kind());
}

#[test]
fn clap_help_uses_the_cli_color_policy_and_actual_output_stream() {
    let always = ["rbm", "--color", "always", "--help"]
        .into_iter()
        .map(OsString::from)
        .collect::<Vec<_>>();
    assert_eq!(
        clap::ColorChoice::Always,
        clap_color_choice_for_streams(&always, false, false)
    );

    let never = ["rbm", "--color=never", "--help"]
        .into_iter()
        .map(OsString::from)
        .collect::<Vec<_>>();
    assert_eq!(
        clap::ColorChoice::Never,
        clap_color_choice_for_streams(&never, true, true)
    );

    let automatic_help = ["rbm", "--help"]
        .into_iter()
        .map(OsString::from)
        .collect::<Vec<_>>();
    assert_eq!(
        clap::ColorChoice::Always,
        clap_color_choice_for_streams(&automatic_help, true, false)
    );
    assert_eq!(
        clap::ColorChoice::Never,
        clap_color_choice_for_streams(&automatic_help, false, true)
    );

    let automatic_usage = [OsString::from("rbm")];
    assert_eq!(
        clap::ColorChoice::Always,
        clap_color_choice_for_streams(&automatic_usage, false, true)
    );
}

#[test]
fn a_command_answers_to_its_short_form_as_to_its_name() {
    for (short, name, option) in [
        ("ls", "list", "--machine"),
        ("st", "status", "--long"),
        ("log", "logs", "--recent"),
        ("i", "install", "--dry-run"),
    ] {
        let by_short = parse_from(["rbm", short]).unwrap();
        // A message calls the command by its name, whichever way it was given.
        assert_eq!(name, by_short.command.name(), "{short}");

        // It is the same command: what it takes after its name is the same.
        parse_from(["rbm", short, option])
            .unwrap_or_else(|error| panic!("{short} {option}: {error}"));
        let refused = parse_from(["rbm", short, "--bogus"]).expect_err("no such option");
        assert_eq!(2, refused.exit_code(), "{short}");
    }
}

#[test]
fn logs_takes_the_services_named_how_many_lines_and_whether_to_follow() {
    let Commands::Logs {
        services,
        recent,
        lines,
        scope,
    } = parse_from([
        "rbm", "log", "talker", "listener", "--recent", "--lines", "7", "--user",
    ])
    .unwrap()
    .command
    else {
        panic!("expected `logs`")
    };
    assert_eq!(vec!["talker", "listener"], services);
    assert!(recent && scope.user);
    assert_eq!(7, lines);
    // Without a count, a hundred lines of the past.
    let Commands::Logs { lines, recent, .. } = parse_from(["rbm", "logs"]).unwrap().command else {
        panic!("expected `logs`")
    };
    assert_eq!((100, false), (lines, recent));
    // The count is a number, and it is given.
    for arguments in [
        vec!["rbm", "logs", "--lines", "many"],
        vec!["rbm", "logs", "--lines"],
    ] {
        assert_eq!(2, parse_from(arguments.clone()).unwrap_err().exit_code());
    }
}

#[test]
fn every_option_has_its_place_on_a_help_page() {
    // Tab offers the options in blocks, told apart by their place on it: an
    // option without one would stand with help.
    fn walk(command: &mut Command, path: &mut Vec<String>) {
        command.build();
        for argument in command
            .get_arguments()
            .filter(|argument| !argument.is_positional())
        {
            let id = argument.get_id().as_str();
            if matches!(id, "help" | "version") {
                continue;
            }
            assert!(
                argument.get_display_order() < 100,
                "{}: {id} has no place of its own",
                path.join(" ")
            );
        }
        let names = command
            .get_subcommands()
            .map(|subcommand| subcommand.get_name().to_string())
            .collect::<Vec<_>>();
        for name in names {
            path.push(name.clone());
            walk(
                command.find_subcommand_mut(&name).expect("the subcommand"),
                path,
            );
            path.pop();
        }
    }
    let mut command = command();
    let mut path = Vec::new();
    walk(&mut command, &mut path);
}
