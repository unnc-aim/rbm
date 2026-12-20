use std::ffi::OsString;
use std::io::IsTerminal;
use std::path::PathBuf;

use clap::{Command, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};

use super::shell::ColorChoice;
use super::{LONG_VERSION, VERSION};

#[derive(Debug, Parser)]
#[command(name = "rbm")]
#[command(about = "Boot Manager for ROS projects")]
#[command(
    version = VERSION,
    long_version = std::sync::LazyLock::force(&LONG_VERSION).as_str(),
    long_about = None,
    after_help = "See 'rbm help <command>' for more information on a specific command.",
    arg_required_else_help = true
)]
pub struct Cli {
    /// Coloring policy for terminal output
    #[arg(long, global = true, value_enum, default_value_t)]
    pub color: ColorChoice,

    /// Show diagnostic details
    #[arg(
        short,
        long,
        global = true,
        action = clap::ArgAction::Count,
        conflicts_with = "quiet"
    )]
    pub verbose: u8,

    /// Hide normal human-facing status output
    #[arg(short, long, global = true, conflicts_with = "verbose")]
    pub quiet: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Generate, install, or remove dynamic shell completions
    Completions {
        #[command(subcommand)]
        command: CompletionsCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum CompletionsCommand {
    /// Print the dynamic completion registration script for a shell
    Generate {
        /// Target shell
        #[arg(value_enum)]
        shell: CompletionShell,
    },
    /// Install dynamic shell completion files so Tab completion works automatically
    Install {
        /// Install only for this shell; may be repeated (defaults to bash, zsh, and fish)
        #[arg(short, long, value_enum, action = clap::ArgAction::Append)]
        shell: Vec<CompletionShell>,
        /// Install into system-wide completion directories (default when running as root)
        #[arg(long, conflicts_with = "user")]
        system: bool,
        /// Install into the current user's completion directories
        #[arg(long, conflicts_with = "system")]
        user: bool,
        /// Leave shell startup files alone, even where a shell needs a hook to load its completion
        #[arg(long)]
        no_rc: bool,
        /// Stage files under this directory instead of the real root (for packaging and testing)
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,
    },
    /// Remove previously installed shell completion files and startup-file hooks
    Uninstall {
        /// Remove only for this shell; may be repeated (defaults to bash, zsh, and fish)
        #[arg(short, long, value_enum, action = clap::ArgAction::Append)]
        shell: Vec<CompletionShell>,
        /// Remove from system-wide completion directories (default when running as root)
        #[arg(long, conflicts_with = "user")]
        system: bool,
        /// Remove from the current user's completion directories
        #[arg(long, conflicts_with = "system")]
        user: bool,
        /// Leave shell startup files alone and only remove the completion files
        #[arg(long)]
        no_rc: bool,
        /// Stage files under this directory instead of the real root (for packaging and testing)
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CompletionShell {
    /// GNU Bash (auto-loaded by bash-completion)
    Bash,
    /// Zsh (auto-loaded from $fpath)
    Zsh,
    /// Fish (auto-loaded from the completions directory)
    Fish,
}

impl CompletionShell {
    pub const ALL: [Self; 3] = [Self::Bash, Self::Zsh, Self::Fish];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::Zsh => "zsh",
            Self::Fish => "fish",
        }
    }
}

pub fn parse() -> Result<Cli, clap::Error> {
    parse_from(std::env::args_os())
}

pub fn parse_from<I, T>(args: I) -> Result<Cli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let args = args.into_iter().map(Into::into).collect::<Vec<OsString>>();
    let matches = command_with_color(clap_color_choice(&args)).try_get_matches_from(args)?;
    Cli::from_arg_matches(&matches)
}

pub fn command() -> Command {
    command_with_color(clap::ColorChoice::Auto)
}

/// The sections of the main help page in Cargo's order: options before
/// commands. Subcommands keep clap's default page.
fn top_level_help(color: clap::ColorChoice) -> String {
    // clap's template language cannot style a title of its own, so the heading
    // is styled here; clap drops the escapes when color is off.
    let heading = if color == clap::ColorChoice::Never {
        String::new()
    } else {
        format!("{}", super::style::HEADER.render())
    };
    let reset = if color == clap::ColorChoice::Never {
        String::new()
    } else {
        format!("{}", super::style::HEADER.render_reset())
    };
    format!(
        "{{about-with-newline}}\n{{usage-heading}} {{usage}}\n\n{heading}Options:{reset}\n{{options}}\n\n{heading}Commands:{reset}\n{{subcommands}}{{after-help}}"
    )
}

fn command_with_color(color: clap::ColorChoice) -> Command {
    Cli::command()
        .color(color)
        .help_template(top_level_help(color))
        .styles(
            clap::builder::styling::Styles::styled()
                .header(super::style::HEADER)
                .usage(super::style::USAGE)
                .literal(super::style::LITERAL)
                .placeholder(super::style::PLACEHOLDER)
                .error(super::style::ERROR)
                .valid(super::style::VALID)
                .invalid(super::style::INVALID),
        )
}

fn clap_color_choice(args: &[OsString]) -> clap::ColorChoice {
    clap_color_choice_for_streams(
        args,
        std::io::stdout().is_terminal(),
        std::io::stderr().is_terminal(),
    )
}

fn clap_color_choice_for_streams(
    args: &[OsString],
    stdout_is_terminal: bool,
    stderr_is_terminal: bool,
) -> clap::ColorChoice {
    let mut requested = ColorChoice::Auto;
    let mut index = 1;
    while index < args.len() {
        let argument = args[index].to_string_lossy();
        let value = if let Some(value) = argument.strip_prefix("--color=") {
            Some(value.to_string())
        } else if argument == "--color" {
            index += 1;
            args.get(index)
                .map(|value| value.to_string_lossy().into_owned())
        } else {
            None
        };

        if let Some(value) = value.as_deref() {
            requested = match value {
                "always" => ColorChoice::Always,
                "never" => ColorChoice::Never,
                _ => ColorChoice::Auto,
            };
        }
        index += 1;
    }

    match requested {
        ColorChoice::Always => clap::ColorChoice::Always,
        ColorChoice::Never => clap::ColorChoice::Never,
        ColorChoice::Auto => {
            let help_uses_stdout = args
                .iter()
                .skip(1)
                .any(|argument| matches!(argument.to_str(), Some("--help" | "-h" | "help")));
            if (help_uses_stdout && stdout_is_terminal) || (!help_uses_stdout && stderr_is_terminal)
            {
                clap::ColorChoice::Always
            } else {
                clap::ColorChoice::Never
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn completions(arguments: &[&str]) -> Result<CompletionsCommand, clap::Error> {
        let mut all = vec!["rbm", "completions"];
        all.extend(arguments);
        let cli = parse_from(all)?;
        // The only subcommand today; revisit when more top-level commands exist.
        let Commands::Completions { command } = cli.command;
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
                completions(&["generate", input]).unwrap(),
                CompletionsCommand::Generate { shell } if shell == expected
            ));
        }
        assert!(completions(&["generate", "tcsh"]).is_err());
        assert!(completions(&["generate"]).is_err());
    }

    #[test]
    fn install_scope_flags_conflict_and_root_stages_either_scope() {
        assert!(completions(&["install", "--system", "--user"]).is_err());
        assert!(completions(&["uninstall", "--system", "--user"]).is_err());

        assert!(matches!(
            completions(&["install", "--system", "--root", "/tmp/stage", "--shell", "zsh"]).unwrap(),
            CompletionsCommand::Install {
                shell,
                system: true,
                user: false,
                no_rc: false,
                root: Some(path),
            } if shell == vec![CompletionShell::Zsh] && path == Path::new("/tmp/stage")
        ));
        assert!(matches!(
            completions(&["install", "--user"]).unwrap(),
            CompletionsCommand::Install {
                shell,
                system: false,
                user: true,
                no_rc: false,
                root: None,
            } if shell.is_empty()
        ));
        assert!(matches!(
            completions(&["uninstall", "--user", "--root", "/tmp/stage", "--no-rc"]).unwrap(),
            CompletionsCommand::Uninstall {
                shell,
                system: false,
                user: true,
                no_rc: true,
                root: Some(path),
            } if shell.is_empty() && path == Path::new("/tmp/stage")
        ));
        assert!(matches!(
            completions(&["uninstall", "--system"]).unwrap(),
            CompletionsCommand::Uninstall {
                shell,
                system: true,
                user: false,
                no_rc: false,
                root: None,
            } if shell.is_empty()
        ));
    }

    #[test]
    fn the_shell_option_is_repeatable_and_keeps_the_given_order() {
        let CompletionsCommand::Install { shell, .. } =
            completions(&["install", "--shell", "fish", "-s", "bash"]).unwrap()
        else {
            panic!("install expected");
        };
        assert_eq!(vec![CompletionShell::Fish, CompletionShell::Bash], shell);
        // An unknown shell is rejected rather than silently ignored.
        assert!(completions(&["install", "--shell", "tcsh"]).is_err());
    }

    #[test]
    fn rejects_unknown_color_choice() {
        let error = parse_from([
            "rbm",
            "--color",
            "rainbow",
            "completions",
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
            "completions",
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
}
