use anyhow::Error;

use super::shell::Shell;

pub const EXIT_FAILURE: i32 = 101;
pub const EXIT_CANCELLED: i32 = 130;

pub type CliResult<T = ()> = Result<T, CliError>;

#[derive(Debug)]
pub struct CliError {
    report: Option<Error>,
    /// What went wrong in detail, printed after the error line: the excerpt
    /// of a rejected config file, or the output of a failed command.
    details: Option<String>,
    /// What to do instead, printed as `help: ...` below the error.
    help: Option<String>,
    exit_code: i32,
}

impl CliError {
    pub fn failure(message: impl Into<String>) -> Self {
        Self::new(anyhow::anyhow!(message.into()), EXIT_FAILURE)
    }

    /// An error together with what to do instead, the way Cargo follows an
    /// error with `help: ...`.
    pub fn with_help(message: impl Into<String>, help: impl Into<String>) -> Self {
        let mut error = Self::failure(message);
        error.help = Some(help.into());
        error
    }

    /// Attach what to do instead to an error that came from elsewhere.
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// An error with something to show for it, after the error line.
    pub fn with_details(message: impl Into<String>, details: impl Into<String>) -> Self {
        let mut error = Self::failure(message);
        error.details = Some(details.into());
        error
    }

    /// Attach something to show for an error that came from elsewhere.
    pub fn details(mut self, details: impl Into<String>) -> Self {
        self.details = Some(details.into());
        self
    }

    pub fn new(error: Error, exit_code: i32) -> Self {
        Self {
            report: Some(error),
            details: None,
            help: None,
            exit_code,
        }
    }

    pub fn reported(exit_code: i32) -> Self {
        Self {
            report: None,
            details: None,
            help: None,
            exit_code,
        }
    }

    pub fn cancelled() -> Self {
        Self::reported(EXIT_CANCELLED)
    }

    /// An operation the user backed out of, with the usual exit code of an interruption.
    pub fn interrupted(message: impl Into<String>) -> Self {
        Self::new(anyhow::anyhow!(message.into()), EXIT_CANCELLED)
    }

    pub fn exit_code(&self) -> i32 {
        self.exit_code
    }

    /// The `help: ...` line, when the error says what to do instead.
    pub fn help_text(&self) -> Option<&str> {
        self.help.as_deref()
    }

    /// What there is to show for the error, when there is something.
    pub fn detail_text(&self) -> Option<String> {
        self.details.clone()
    }

    /// What went wrong, as one line; empty for a reported exit code.
    pub fn message(&self) -> String {
        self.report
            .as_ref()
            .map(|report| {
                report
                    .to_string()
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string()
            })
            .unwrap_or_default()
    }

    pub fn render(&self, shell: &Shell) {
        let Some(error) = &self.report else {
            return;
        };

        let mut causes = error.chain();
        if let Some(error) = causes.next() {
            shell.error(error);
        }
        if let Some(details) = &self.details {
            shell.diagnostic(format!("\n{details}"));
        }
        // Cargo names every cause of the chain under its own heading.
        for cause in causes {
            shell.diagnostic(format!("\nCaused by:\n  {cause}"));
        }
        // The advice follows after a blank line, in plain text, whatever the verbosity.
        if let Some(help) = &self.help {
            shell.diagnostic(format!("\nhelp: {help}"));
        }
    }
}

impl From<Error> for CliError {
    fn from(error: Error) -> Self {
        Self::new(error, EXIT_FAILURE)
    }
}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        Self::new(error.into(), EXIT_FAILURE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::shell::{ColorChoice, ShellOptions, Verbosity};
    use crate::cli::test_support::text_shell;

    #[test]
    fn renders_error_and_cause_chain() {
        let (shell, human) = text_shell();
        let inner = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "access denied");
        let error = CliError::from(anyhow::Error::new(inner).context("failed to write file"));
        error.render(&shell);

        let text = human.text();
        assert!(text.contains("error: failed to write file"), "{text}");
        assert!(text.contains("Caused by:\n  access denied"), "{text}");
        assert_eq!(EXIT_FAILURE, error.exit_code());
    }

    #[test]
    fn help_follows_the_error_after_a_blank_line_even_when_quiet() {
        let (shell, human) = text_shell();
        CliError::with_help("cannot write there", "rerun with `--root DIR`").render(&shell);
        assert_eq!(
            "error: cannot write there\n\nhelp: rerun with `--root DIR`\n",
            human.text()
        );

        let quiet = Shell::with_writers(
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
        human.clear();
        CliError::with_help("still shown", "and so is this").render(&quiet);
        assert_eq!("error: still shown\n\nhelp: and so is this\n", human.text());
    }

    #[test]
    fn each_cause_gets_its_own_heading_like_cargo() {
        let (shell, human) = text_shell();
        let error = CliError::from(
            anyhow::Error::new(std::io::Error::other("disk"))
                .context("could not write the file")
                .context("installing the completion failed"),
        );
        error.render(&shell);
        assert_eq!(
            concat!(
                "error: installing the completion failed\n",
                "\nCaused by:\n",
                "  could not write the file\n",
                "\nCaused by:\n",
                "  disk\n",
            ),
            human.text()
        );
    }

    #[test]
    fn details_follow_the_error_line() {
        let (shell, human) = text_shell();
        CliError::with_details(
            "config is not valid: bad key",
            "  --> rbm.toml:3:1\n   |\n 3 | bad: yes\n   | ^^^",
        )
        .render(&shell);
        assert_eq!(
            "error: config is not valid: bad key\n\n  --> rbm.toml:3:1\n   |\n 3 | bad: yes\n   | ^^^\n",
            human.text()
        );
    }

    #[test]
    fn reported_error_produces_no_extra_output() {
        let (shell, human) = text_shell();
        let error = CliError::reported(EXIT_CANCELLED);
        error.render(&shell);

        assert!(human.text().is_empty());
        assert_eq!(EXIT_CANCELLED, error.exit_code());
    }

    #[test]
    fn cancelled_uses_sigint_exit_code() {
        let error = CliError::cancelled();
        assert_eq!(EXIT_CANCELLED, error.exit_code());
    }
}
