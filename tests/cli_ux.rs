//! How `rbm` looks on the terminal: help, version, and the colors Cargo uses.

mod support;

use support::{painted, program as rbm, stderr, stdout};

#[test]
fn top_level_help_lists_subcommands_and_global_options() {
    let output = rbm().arg("--help").output().expect("run rbm --help");

    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("submodule"), "stdout was: {text}");
    assert!(text.contains("--color"), "stdout was: {text}");
    assert!(text.contains("--verbose"), "stdout was: {text}");
    assert!(text.contains("--quiet"), "stdout was: {text}");
    // Cargo's page: options first, then the commands, then where to read on.
    let options = text.find("Options:").expect("Options section");
    let commands = text.find("Commands:").expect("Commands section");
    assert!(options < commands, "stdout was: {text}");
    assert!(
        text.ends_with("See 'rbm help <command>' for more information on a specific command.\n"),
        "stdout was: {text}"
    );
    assert!(stderr(&output).is_empty(), "help must not write to stderr");
}

#[test]
fn top_level_help_opens_with_the_name_of_rbm_as_a_picture() {
    let output = rbm().arg("--help").output().expect("run rbm --help");
    let text = stdout(&output);

    // Seven rows of blocks as wide as they are drawn, and what rbm is under
    // them, in the middle; a blank line over the picture, between the two,
    // and under the line.
    let under = text
        .find("\n\n  Boot Manager for ROS projects\n\nUsage:")
        .expect("the line under the picture");
    let picture = text[..under].lines().collect::<Vec<_>>();
    assert_eq!(8, picture.len(), "stdout was: {text}");
    assert!(
        picture[1..]
            .iter()
            .all(|row| row.chars().count() == 33 && row.starts_with('█')),
        "stdout was: {text}"
    );
    assert!(text.starts_with("\n██████████ ████████   ███████████\n"));
}

#[test]
fn bare_rbm_shows_the_help_on_stderr() {
    let output = rbm().output().expect("run rbm");

    // What clap does for a command that needs an argument or a subcommand.
    assert_eq!(Some(2), output.status.code());
    assert!(output.stdout.is_empty());
    let text = stderr(&output);
    assert!(
        text.starts_with(
            "\n██████████ ████████   ███████████\n███▀▀▀▀███ ███▀▀███   ███▀███▀███\n"
        ),
        "stderr was: {text}"
    );
    assert!(text.contains("Commands:"), "stderr was: {text}");
}

#[test]
fn version_is_printed_without_status_output() {
    let output = rbm().arg("--version").output().expect("run rbm --version");

    assert!(output.status.success());
    assert!(
        stdout(&output).starts_with("rbm "),
        "stdout was: {}",
        stdout(&output)
    );
    assert!(stderr(&output).is_empty());
}

#[test]
fn quiet_does_not_hide_usage_errors() {
    let output = rbm()
        .args(["--quiet", "__rbm_missing__"])
        .output()
        .expect("run rbm");

    assert_eq!(Some(2), output.status.code());
    assert!(output.stdout.is_empty());

    let text = stderr(&output);
    assert!(text.contains("error:"), "stderr was: {text}");
}

#[test]
fn invalid_color_is_rejected_before_command_execution() {
    let output = rbm()
        .args([
            "--color",
            "rainbow",
            "set",
            "completion",
            "generate",
            "bash",
        ])
        .output()
        .expect("run rbm");

    assert_eq!(Some(2), output.status.code());
    assert!(output.stdout.is_empty());

    let text = stderr(&output);
    assert!(
        text.contains("invalid value 'rainbow'"),
        "stderr was: {text}"
    );
}

#[test]
fn help_honors_explicit_color_policy_when_redirected() {
    let colored = rbm()
        .args(["--color", "always", "--help"])
        .output()
        .expect("run colored rbm --help");
    assert!(colored.status.success());
    assert!(
        stdout(&colored).contains('\u{1b}'),
        "--color always help must contain ANSI styling"
    );

    let plain = rbm()
        .args(["--color", "never", "--help"])
        .output()
        .expect("run plain rbm --help");
    assert!(plain.status.success());
    assert!(
        !stdout(&plain).contains('\u{1b}'),
        "--color never help must not contain ANSI styling"
    );
}

#[test]
fn help_and_errors_use_cargo_s_colors() {
    // The escape codes of `cargo --color always` on a terminal; the picture
    // over the page and its line are in the color of the logo.
    let help = rbm()
        .args(["--color", "always", "--help"])
        .output()
        .expect("run rbm --help");
    let text = stdout(&help);
    for expected in [
        painted(&["38;2;211;69;22"], "██████████ ████████   ███████████"),
        painted(&["38;2;211;69;22"], "  Boot Manager for ROS projects"),
        painted(&["1", "92"], "Usage:"),
        painted(&["1", "96"], "submodule"),
        painted(&["36"], "<COMMAND>"),
        painted(&["1", "92"], "Options:"),
    ] {
        assert!(
            text.contains(&expected),
            "{expected:?} missing from:\n{text:?}"
        );
    }

    let rejected = rbm()
        .args([
            "--color",
            "always",
            "set",
            "completion",
            "generate",
            "--bogus",
        ])
        .output()
        .expect("run rbm with an unknown flag");
    let text = stderr(&rejected);
    assert!(
        text.contains(&format!(
            "{} unexpected argument '{}' found",
            painted(&["1", "91"], "error:"),
            painted(&["1", "33"], "--bogus")
        )),
        "{text:?}"
    );
    assert!(text.contains(&painted(&["1", "96"], "tip:")), "{text:?}");
}
