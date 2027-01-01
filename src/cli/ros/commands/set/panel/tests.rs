use super::*;
use crate::cli::test_support::text_shell;

/// What the files have, by setting: a variable by its name, an option of
/// colcon by its flag, the completion by its shell; nothing of systemd in
/// WSL, which is not this machine.
fn files(
    variables: &[(&'static str, &'static str)],
    options: &[(&'static str, Value)],
    installed: &[CompletionShell],
) -> Current {
    files_of_wsl(variables, options, installed, None)
}

/// [`files`], with what `/etc/wsl.conf` says of systemd, as its row spells it.
fn files_of_wsl(
    variables: &[(&'static str, &'static str)],
    options: &[(&'static str, Value)],
    installed: &[CompletionShell],
    systemd: Option<&'static str>,
) -> Current {
    let variables = variables.to_vec();
    let options = options.to_vec();
    let installed = installed.to_vec();
    Current {
        variable: Box::new(move |variable| {
            variables
                .iter()
                .find(|(name, _)| *name == variable)
                .map(|(_, value)| (*value).to_string())
        }),
        option: Box::new(move |option| {
            options
                .iter()
                .find(|(name, _)| *name == option)
                .map(|(_, value)| value.clone())
        }),
        completion: Box::new(move |shell| installed.contains(&shell)),
        systemd: Box::new(move || systemd.map(str::to_string)),
    }
}

/// Files with a domain, the sources linked into the install, four workers
/// and two cmake arguments, and with the completion of bash only.
fn some() -> Current {
    files(
        &[("ROS_DOMAIN_ID", "42")],
        &[
            ("--symlink-install", Value::Bool(true)),
            ("--parallel-workers", Value::Int(4)),
            (
                "--cmake-args",
                Value::Seq(vec![
                    Value::Str("-DA=1".to_string()),
                    Value::Str("-DB=2".to_string()),
                ]),
            ),
        ],
        &[CompletionShell::Bash],
    )
}

/// What the questions of the domain start from.
fn offered(domain: &str, cyclonedds: bool) -> Start {
    Start {
        domain: domain.to_string(),
        domain_from: "the default of ROS 2",
        cyclonedds,
    }
}

/// The panel over [`some`], for bash and zsh.
fn the_panel<'a>(shell: &'a Shell, start: &Start) -> Panel<'a> {
    Panel::with(
        shell,
        start,
        &[CompletionShell::Bash, CompletionShell::Zsh],
        some(),
    )
}

fn ros(setup: &Setup) -> Vec<(&str, Option<&str>)> {
    setup
        .ros
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_deref()))
        .collect()
}

fn colcon(setup: &Setup) -> Vec<(&str, Option<&Value>)> {
    setup
        .colcon
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_ref()))
        .collect()
}

#[test]
fn the_panel_lists_every_setting_with_what_the_files_have() {
    let (shell, _) = text_shell();
    let panel = the_panel(&shell, &offered("42", true));
    let rows = panel.rows();
    let pairs: Vec<(&str, &str)> = rows
        .iter()
        .map(|row| (row.name.as_str(), row.value.as_str()))
        .collect();
    assert_eq!(
        [
            ("ROS 2", ""),
            ("ROS_DOMAIN_ID", "42"),
            ("RMW_IMPLEMENTATION", "unset"),
            ("ROS_LOCALHOST_ONLY", "unset"),
            ("colcon build", ""),
            ("--symlink-install", "on"),
            ("--merge-install", "unset"),
            ("--continue-on-error", "unset"),
            ("--executor", "unset"),
            ("--parallel-workers", "4"),
            ("--event-handlers", "unset"),
            ("--cmake-args", "-DA=1 -DB=2"),
            ("--cmake-target", "unset"),
            ("Shell completion", ""),
            ("bash", "installed"),
            ("zsh", "unset"),
            ("", ""),
            ("all recommended", ""),
            ("all defaults", ""),
            ("all clear", ""),
            ("save", ""),
        ],
        pairs.as_slice()
    );
    let headings: Vec<&str> = rows
        .iter()
        .filter(|row| row.heading)
        .map(|row| row.name.as_str())
        .collect();
    assert_eq!(
        ["ROS 2", "colcon build", "Shell completion", ""],
        headings.as_slice()
    );
    // No row is to write before one is changed, and every row says what it is
    // about, for under the panel.
    assert_eq!(Setup::default(), panel.setup().unwrap());
    assert!(rows.iter().all(|row| row.heading || !row.about.is_empty()));
}

#[test]
fn a_changed_row_is_written_on_save_and_only_it() {
    let (shell, _) = text_shell();
    let start = offered("42", true);
    let setup = the_panel(&shell, &start)
        .staged("ROS_DOMAIN_ID", Some("7"))
        .setup()
        .unwrap();
    assert_eq!(vec![("ROS_DOMAIN_ID", Some("7"))], ros(&setup));
    assert!(setup.colcon.is_empty() && setup.completion.is_empty());

    // What the files have already is nothing to write, and unset where they
    // have nothing.
    let setup = the_panel(&shell, &start)
        .staged("ROS_DOMAIN_ID", Some("42"))
        .staged("RMW_IMPLEMENTATION", None)
        .staged("--symlink-install", Some("on"))
        .staged("--merge-install", None)
        .staged("zsh", None)
        .staged("bash", Some("installed"))
        .setup()
        .unwrap();
    assert_eq!(Setup::default(), setup);

    // An option of colcon, as `rbm set colcon` writes it.
    let setup = the_panel(&shell, &start)
        .staged("--parallel-workers", Some("8"))
        .staged("--cmake-args", Some("-DC=1 -DD=2"))
        .staged("--executor", Some("sequential"))
        .setup()
        .unwrap();
    assert_eq!(
        vec![
            ("executor", Some(&Value::Str("sequential".to_string()))),
            ("parallel-workers", Some(&Value::Int(8))),
            (
                "cmake-args",
                Some(&Value::Seq(vec![
                    Value::Str("-DC=1".to_string()),
                    Value::Str("-DD=2".to_string())
                ]))
            ),
        ],
        colcon(&setup)
    );

    // The completion of a shell, put in place or taken out.
    let setup = the_panel(&shell, &start)
        .staged("zsh", Some("installed"))
        .staged("bash", None)
        .setup()
        .unwrap();
    assert_eq!(
        vec![
            (CompletionShell::Bash, Completion::Remove),
            (CompletionShell::Zsh, Completion::Install)
        ],
        setup.completion
    );

    // What colcon cannot take is refused before anything is written.
    let refused = the_panel(&shell, &start)
        .staged("--parallel-workers", Some("many"))
        .setup()
        .unwrap_err();
    assert!(
        refused.message().contains("a whole number, or off"),
        "{}",
        refused.message()
    );
}

#[test]
fn a_changed_row_says_what_will_be_written_and_what_was_there() {
    let (shell, _) = text_shell();
    let current = files(
        &[("ROS_DOMAIN_ID", "42"), ("RMW_IMPLEMENTATION", CYCLONEDDS)],
        &[],
        &[],
    );
    let rows = Panel::with(
        &shell,
        &offered("42", true),
        &[CompletionShell::Bash],
        current,
    )
    .staged("ROS_DOMAIN_ID", Some("0"))
    .staged("RMW_IMPLEMENTATION", None)
    .staged("ROS_LOCALHOST_ONLY", Some("1"))
    .rows();
    let values: Vec<&str> = rows[1..4].iter().map(|row| row.value.as_str()).collect();
    assert_eq!(
        [
            "0 (was 42)",
            "unset (was rmw_cyclonedds_cpp)",
            "1 (was unset)"
        ],
        values.as_slice()
    );
    assert_eq!(
        vec![true; 3],
        rows[1..4].iter().map(|row| row.changed).collect::<Vec<_>>()
    );
    // No other row is marked.
    assert!(rows[4..].iter().all(|row| !row.changed));
}

#[test]
fn the_rows_that_set_every_setting_at_once_do_what_they_say() {
    let (shell, _) = text_shell();
    let start = offered("42", true);

    // What rbm recommends, over the files as they are: the completion only
    // where it is not in place.
    let mut panel = the_panel(&shell, &start);
    panel.every(All::Recommended);
    let setup = panel.setup().unwrap();
    let recommended =
        Setup::recommended("42", true, &[CompletionShell::Bash, CompletionShell::Zsh]);
    // The domain and the sources are in the files already: nothing to write.
    assert_eq!(recommended.ros[1..], setup.ros[..]);
    assert!(setup.colcon.is_empty());
    assert_eq!(
        vec![(CompletionShell::Zsh, Completion::Install)],
        setup.completion
    );

    // Where CycloneDDS is not installed, the middleware is left as it is, as
    // is every option of colcon that rbm recommends nothing for.
    let current = files(
        &[("RMW_IMPLEMENTATION", FASTRTPS)],
        &[("--merge-install", Value::Bool(true))],
        &[],
    );
    let mut panel = Panel::with(
        &shell,
        &offered("42", false),
        &[CompletionShell::Bash],
        current,
    );
    panel.every(All::Recommended);
    let setup = panel.setup().unwrap();
    assert_eq!(
        vec![
            ("ROS_DOMAIN_ID", Some("42")),
            ("ROS_LOCALHOST_ONLY", Some("1"))
        ],
        ros(&setup)
    );
    assert_eq!(
        vec![("symlink-install", Some(&Value::Bool(true)))],
        colcon(&setup)
    );

    // What ROS 2 and colcon start with, written out; the middleware, unset
    // already, and the completion are left as they are.
    let mut panel = the_panel(&shell, &start);
    panel.every(All::Defaults);
    let setup = panel.setup().unwrap();
    assert_eq!(
        vec![
            ("ROS_DOMAIN_ID", Some("0")),
            ("ROS_LOCALHOST_ONLY", Some("0"))
        ],
        ros(&setup)
    );
    assert_eq!(
        vec![
            ("symlink-install", None),
            ("parallel-workers", None),
            ("cmake-args", None)
        ],
        colcon(&setup)
    );
    assert!(setup.completion.is_empty());

    // Nothing of rbm's left in the files: what is unset already is not
    // written.
    let mut panel = the_panel(&shell, &start);
    panel.every(All::Clear);
    let setup = panel.setup().unwrap();
    assert_eq!(vec![("ROS_DOMAIN_ID", None)], ros(&setup));
    assert_eq!(
        vec![
            ("symlink-install", None),
            ("parallel-workers", None),
            ("cmake-args", None)
        ],
        colcon(&setup)
    );
    assert_eq!(
        vec![(CompletionShell::Bash, Completion::Remove)],
        setup.completion
    );

    // A row changed before gives way to the row that sets every one.
    let mut panel = the_panel(&shell, &start).staged("--merge-install", Some("on"));
    panel.every(All::Defaults);
    let setup = panel.setup().unwrap();
    assert_eq!(
        vec![
            ("symlink-install", None),
            ("parallel-workers", None),
            ("cmake-args", None)
        ],
        colcon(&setup)
    );
}

#[test]
fn what_is_typed_for_a_setting_comes_back_as_its_file_will_have_it() {
    // Checked as `rbm set ros2` and `rbm set colcon` check it.
    assert_eq!(Some("42".to_string()), domain("42").unwrap());
    assert_eq!(Some(CYCLONEDDS.to_string()), rmw("cyclonedds").unwrap());
    assert_eq!(Some("8".to_string()), workers("8").unwrap());
    assert_eq!(
        Some("install".to_string()),
        cmake_target("install").unwrap()
    );
    // A list of arguments as it would be typed, a word quoted where it needs
    // it.
    assert_eq!(
        Some("-DA=1 -DB=2".to_string()),
        cmake_args("-DA=1 -DB=2").unwrap()
    );
    assert_eq!(
        Some("-DA=1 '-DB=2 3'".to_string()),
        cmake_args(r#"-DA=1 "-DB=2 3""#).unwrap()
    );
    assert_eq!(
        Some("console_direct+ summary-".to_string()),
        event_handlers("console_direct+ summary-").unwrap()
    );
    // What makes no sense to them is said where it is typed.
    let error = domain("x").unwrap_err();
    assert!(
        error.message().contains("a number from 0 to 232"),
        "{}",
        error.message()
    );
    let error = workers("x").unwrap_err();
    assert!(
        error.message().contains("a whole number, or off"),
        "{}",
        error.message()
    );
    let error = event_handlers("console_std+").unwrap_err();
    assert!(
        error.message().contains("is not an event handler"),
        "{}",
        error.message()
    );
}

/// Whether the panel of this machine has the row of WSL: it is there on WSL.
fn wsl_here() -> bool {
    let (shell, _) = text_shell();
    the_panel(&shell, &offered("42", true))
        .rows()
        .iter()
        .any(|row| row.name == "WSL")
}

#[test]
fn the_row_of_wsl_is_there_on_wsl_only_and_does_what_its_answers_say() {
    let on_wsl = wsl_here();
    assert_eq!(on_wsl, wsl::is_wsl());
    assert_eq!(on_wsl, Setup::recommended("42", true, &[]).wsl.is_some());

    // What a row stages, as the setup takes it.
    assert_eq!(Some(Systemd::On), Systemd::named(Some("on")));
    assert_eq!(Some(Systemd::Off), Systemd::named(Some("off")));
    assert_eq!(Some(Systemd::Unset), Systemd::named(None));
    assert_eq!(None, Systemd::named(Some("yes")));
    if !on_wsl {
        // The rest needs the row, which is this machine's to have.
        return;
    }
    let (shell, _) = text_shell();
    let start = offered("42", true);
    let shells = [CompletionShell::Bash];
    let mut unset = the_panel(&shell, &start);
    unset.every(All::Recommended);
    assert_eq!(
        Some(Systemd::On),
        unset.setup().unwrap().wsl,
        "all recommended turns it on"
    );
    let setup = the_panel(&shell, &start)
        .staged("systemd", Some("off"))
        .setup()
        .unwrap();
    assert_eq!(Some(Systemd::Off), setup.wsl);

    let mut on = Panel::with(
        &shell,
        &start,
        &shells,
        files_of_wsl(&[], &[], &[], Some("on")),
    );
    on.every(All::Defaults);
    assert_eq!(None, on.setup().unwrap().wsl, "all defaults leaves it");
    on.every(All::Clear);
    assert_eq!(
        Some(Systemd::Unset),
        on.setup().unwrap().wsl,
        "all clear takes it out"
    );
    // The heading stands over its row, after the completion of the shells.
    let rows = the_panel(&shell, &start).rows();
    let at = rows.iter().position(|row| row.name == "WSL").unwrap();
    assert!(
        rows[at].heading && rows[at + 1].name == "systemd",
        "{rows:?}"
    );
    assert!(
        rows[..at].iter().any(|row| row.name == "Shell completion"),
        "{rows:?}"
    );
}
