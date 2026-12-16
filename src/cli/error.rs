use anyhow::Error;

use super::shell::Shell;

pub const EXIT_FAILURE: i32 = 101;
pub const EXIT_CANCELLED: i32 = 130;

pub type CliResult<T = ()> = Result<T, CliError>;

#[derive(Debug)]
pub struct CliError {
    report: Option<Error>,
    exit_code: i32,
}

impl CliError {
    pub fn failure(message: impl Into<String>) -> Self {
        Self::new(anyhow::anyhow!(message.into()), EXIT_FAILURE)
    }

    pub fn new(error: Error, exit_code: i32) -> Self {
        Self {
            report: Some(error),
            exit_code,
        }
    }

    pub fn reported(exit_code: i32) -> Self {
        Self {
            report: None,
            exit_code,
        }
    }

    pub fn cancelled() -> Self {
        Self::reported(EXIT_CANCELLED)
    }

    pub fn exit_code(&self) -> i32 {
        self.exit_code
    }

    pub fn render(&self, shell: &Shell) {
        let Some(error) = &self.report else {
            return;
        };

        let mut causes = error.chain();
        if let Some(error) = causes.next() {
            shell.error(error);
        }
        for cause in causes {
            shell.diagnostic(format!("\nCaused by:\n  {cause}"));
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
