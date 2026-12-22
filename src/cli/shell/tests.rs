use crate::cli::test_support::SharedWriter;

use super::*;

fn test_shell(terminal: bool, width: Option<usize>) -> (Shell, SharedWriter, SharedWriter) {
    let human = SharedWriter::default();
    let result = SharedWriter::default();
    let shell = Shell::with_writers(
        ShellOptions {
            color: ColorChoice::Never,
            verbosity: Verbosity::Normal,
        },
        terminal,
        terminal,
        width,
        width,
        Box::new(human.clone()),
        Box::new(result.clone()),
    );
    (shell, human, result)
}

#[test]
fn auto_color_tracks_the_selected_stream() {
    assert!(color_enabled(ColorChoice::Auto, true));
    assert!(!color_enabled(ColorChoice::Auto, false));
    assert!(color_enabled(ColorChoice::Always, false));
    assert!(!color_enabled(ColorChoice::Never, true));
}

#[test]
fn status_uses_cargo_alignment() {
    let (shell, human, _) = test_shell(false, None);
    shell.status("Checking", "configuration");
    assert_eq!("    Checking configuration\n", human.text());
}

#[test]
fn longest_status_keeps_the_message_column_aligned() {
    let (shell, human, _) = test_shell(false, None);
    shell.status("Checking", "configuration");
    shell.status("Ready", "instance");
    shell.status("Uninstalling", "service");
    assert_eq!(
        "    Checking configuration\n       Ready instance\nUninstalling service\n",
        human.text()
    );
}

#[test]
fn quiet_hides_status_but_keeps_errors() {
    let human = SharedWriter::default();
    let shell = Shell::with_writers(
        ShellOptions {
            color: ColorChoice::Never,
            verbosity: Verbosity::Quiet,
        },
        false,
        false,
        None,
        None,
        Box::new(human.clone()),
        Box::new(std::io::sink()),
    );
    shell.status("Checking", "configuration");
    shell.note("nothing to do here");
    shell.warning("something is off");
    shell.help("try again");
    shell.error("still reported");
    assert_eq!("error: still reported\n", human.text());
}

#[test]
fn inserted_message_clears_the_active_progress_line() {
    let (shell, human, _) = test_shell(true, Some(80));
    shell.progress("Installing", "bash completion");
    shell.warning("directory missing");
    assert_eq!(
        concat!(
            "  Installing bash completion\r\x1b[2K",
            "warning: directory missing\n"
        ),
        human.text()
    );
}

#[test]
fn status_note_warning_error_and_help_look_like_cargo() {
    let human = SharedWriter::default();
    let shell = Shell::with_writers(
        ShellOptions {
            color: ColorChoice::Always,
            verbosity: Verbosity::Normal,
        },
        true,
        true,
        Some(80),
        Some(80),
        Box::new(human.clone()),
        Box::new(std::io::sink()),
    );
    shell.status("Installed", "bash completion");
    shell.note("restart bash to load it");
    shell.warning("bash-completion is missing");
    shell.error("cannot write there");
    shell.help("rerun with `sudo`");
    // The escape codes are those of `cargo --color always`.
    assert_eq!(
        concat!(
            "\x1b[1m\x1b[92m   Installed\x1b[0m bash completion\n",
            "\x1b[1m\x1b[92m",
            "note",
            "\x1b[0m: restart bash to load it\n",
            "\x1b[1m\x1b[33m",
            "warning",
            "\x1b[0m: bash-completion is missing\n",
            "\x1b[1m\x1b[91m",
            "error",
            "\x1b[0m: cannot write there\n",
            "help: rerun with `sudo`\n",
        ),
        human.text()
    );
}

#[test]
fn progress_truncates_by_unicode_display_width() {
    let (shell, human, _) = test_shell(true, Some(23));
    shell.progress("Updating", "测试测试 ros2-service");
    assert_eq!("    Updating 测试测...", human.text());
}

#[test]
fn result_is_kept_out_of_human_output() {
    let (shell, human, result) = test_shell(false, None);
    shell.status("Installed", "rbm completions");
    shell.result("/usr/share/bash-completion/completions/rbm");
    assert_eq!("   Installed rbm completions\n", human.text());
    assert_eq!(
        "/usr/share/bash-completion/completions/rbm\n",
        result.text()
    );
}

#[test]
fn result_status_uses_the_same_alignment_as_human_status() {
    let (shell, _, result) = test_shell(false, None);
    shell.result_status("INACTIVE", "ros2-foxglove-bridge", StatusStyle::Muted);
    assert_eq!("    INACTIVE ros2-foxglove-bridge\n", result.text());
}

#[test]
fn plain_and_styled_fields_align_with_status_reporter() {
    let (shell, _, result) = test_shell(false, None);
    shell.result_field("Logs", "/var/log/ros2");
    shell.result_field("Status reporter", "rbm/integration");
    shell.result_field_with_style("State", "ACTIVE", StatusStyle::Success);
    assert_eq!(
        concat!(
            "           Logs: /var/log/ros2\n",
            "Status reporter: rbm/integration\n",
            "          State: ACTIVE\n",
        ),
        result.text()
    );
}

#[test]
fn list_columns_are_as_wide_as_their_widest_cell_and_whole_without_a_terminal() {
    let (shell, human, result) = test_shell(false, None);
    let mut list = ResultList::new();
    list.entry(
        "ACTIVE",
        "ros2-foxglove-bridge.service",
        StatusStyle::Success,
        &["\"foxglove_bridge\" (0.8.0) by ros2"],
    );
    list.entry(
        "INACTIVE",
        "unnamed",
        StatusStyle::Muted,
        &["84e8e277-e6cf-4a62-8747-71eba528b67c"],
    );
    list.entry("FAILED", "测试服务", StatusStyle::Error, &[]);
    shell.result_list_separator();
    shell.result_list(&list);
    assert_eq!(
        concat!(
            "========================================================\n",
            "  [00] [ACTIVE]   <ros2-foxglove-bridge.service> \"foxglove_bridge\" (0.8.0) by ros2\n",
            "  [01] [INACTIVE] <unnamed>                      84e8e277-e6cf-4a62-8747-71eba528b67c\n",
            "  [02] [FAILED]   <测试服务>\n",
        ),
        result.text()
    );
    assert!(human.text().is_empty());
}

#[test]
fn a_group_of_rows_comes_after_a_divider_and_under_where_it_is_from() {
    let (shell, _, result) = test_shell(false, None);
    let mut list = ResultList::new();
    list.entry(
        "ACTIVE",
        "talker.service",
        StatusStyle::Success,
        &["installed, enabled", "Talker"],
    );
    list.group(PathBuf::from("/home/ros/perception/rbm.toml"));
    list.entry(
        "FAILED",
        "vision.service",
        StatusStyle::Error,
        &["installed, disabled", "Vision"],
    );
    shell.result_list(&list);
    assert_eq!(
        concat!(
            "  [00] [ACTIVE] <talker.service> installed, enabled   Talker\n",
            "--------------------------------------------------------\n",
            "from /home/ros/perception/rbm.toml\n",
            "  [01] [FAILED] <vision.service> installed, disabled  Vision\n",
        ),
        result.text()
    );
}

#[test]
fn a_narrow_terminal_cuts_the_columns_short_from_the_right() {
    let shown = |width: usize| {
        let (shell, _, result) = test_shell(false, Some(width));
        let mut list = ResultList::new();
        list.entry(
            "INACTIVE",
            "infantry-chassis.service",
            StatusStyle::Muted,
            &["installed, disabled", "ROS2 Infantry Chassis Controller"],
        );
        shell.result_list(&list);
        let text = result.text();
        assert!(text.lines().all(|line| line.width() <= width), "{width}");
        text
    };
    // The description gives way first, then the unit file, then the
    // reference; the index stays.
    for (width, expected) in [
        (
            120,
            concat!(
                "  [00] [INACTIVE] <infantry-chassis.service> installed, disabled",
                "  ROS2 Infantry Chassis Controller\n",
            ),
        ),
        (
            90,
            concat!(
                "  [00] [INACTIVE] <infantry-chassis.service> installed, disabled",
                "  ROS2 Infantry Chassis...\n",
            ),
        ),
        (
            70,
            "  [00] [INACTIVE] <infantry-chassis.service> installed, disabled\n",
        ),
        (
            60,
            "  [00] [INACTIVE] <infantry-chassis.service> installed, d...\n",
        ),
        (40, "  [00] [INACTIVE] <infantry-chassis....>\n"),
        (20, "  [00] [INACTIVE]\n"),
        (15, "  [00] [INA...]\n"),
        (11, "  [00]\n"),
    ] {
        assert_eq!(expected, shown(width), "{width}");
    }
}

#[test]
fn list_color_follows_stdout_and_quiet_keeps_results() {
    for (color, stdout_tty, expects_color) in [
        (ColorChoice::Auto, false, false),
        (ColorChoice::Auto, true, true),
        (ColorChoice::Never, true, false),
        (ColorChoice::Always, false, true),
    ] {
        let human = SharedWriter::default();
        let result = SharedWriter::default();
        let shell = Shell::with_writers(
            ShellOptions {
                color,
                verbosity: Verbosity::Quiet,
            },
            !stdout_tty,
            stdout_tty,
            Some(20),
            None,
            Box::new(human.clone()),
            Box::new(result.clone()),
        );
        let mut list = ResultList::new();
        for (state, style) in [
            ("ACTIVE", StatusStyle::Success),
            ("WAITING", StatusStyle::Warning),
            ("FAILED", StatusStyle::Error),
            ("UNKNOWN", StatusStyle::Muted),
        ] {
            list.entry(
                state,
                "Long.Unit.Name.That.Must.Not.Be.Truncated",
                style,
                &[],
            );
        }
        shell.result_list(&list);
        let text = result.text();
        assert_eq!(4, text.lines().count());
        assert_eq!(expects_color, text.contains('\u{1b}'));
        // The colors are around the state only, and the columns line up all
        // the same: the state is padded outside its brackets.
        let reference = "<Long.Unit.Name.That.Must.Not.Be.Truncated>";
        for (index, (line, expected)) in text
            .lines()
            .zip([
                format!("  [00] [ACTIVE]  {reference}"),
                format!("  [01] [WAITING] {reference}"),
                format!("  [02] [FAILED]  {reference}"),
                format!("  [03] [UNKNOWN] {reference}"),
            ])
            .enumerate()
        {
            assert_eq!(expected, plain(line), "{index}");
        }
        assert!(human.text().is_empty());
    }
}

/// The line without its color codes.
fn plain(line: &str) -> String {
    let mut text = String::new();
    let mut code = false;
    for character in line.chars() {
        match character {
            '\x1b' => code = true,
            'm' if code => code = false,
            _ if !code => text.push(character),
            _ => {}
        }
    }
    text
}
