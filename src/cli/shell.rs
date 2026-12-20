use std::io::{IsTerminal, Write};
use std::sync::Mutex;

use clap::ValueEnum;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::cli::color::ColorText;

// Keep the message column aligned for the longest human-facing status,
// currently "Uninstalling".
const STATUS_WIDTH: usize = 12;
// Detail fields have longer labels than status verbs.
const FIELD_WIDTH: usize = 15;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Verbosity {
    Quiet,
    #[default]
    Normal,
    Verbose,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorChoice {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ShellOptions {
    pub color: ColorChoice,
    pub verbosity: Verbosity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusStyle {
    Success,
    Warning,
    Error,
    Muted,
}

/// Cargo-style terminal output boundary.
///
/// Human status and diagnostics use stderr, command results use stdout, and
/// attached application streams retain their original channel. The human
/// writer also owns the active progress line so an inserted warning or result
/// cannot corrupt terminal history.
pub struct Shell {
    // Keep clearing/replacing the active progress line atomic with writing status/diagnostics,
    // otherwise concurrent rendering corrupts terminal history. Writer I/O/formatting is inside;
    // custom writers must not reenter Shell. Release before taking result (never nest the two).
    human: Mutex<HumanWriter>,
    // Serialize complete result writes/flushes, not individual bytes, across shared Shell callers.
    // I/O and Display callbacks run inside; they must not reenter this writer. This is not an
    // atomic transaction with stderr/progress, whose lock is released before result output.
    result: Mutex<Box<dyn Write + Send>>,
    human_color: ColorText,
    result_color: ColorText,
    verbosity: Verbosity,
    human_is_terminal: bool,
    human_width: Option<usize>,
}

struct HumanWriter {
    writer: Box<dyn Write + Send>,
    active: bool,
}

impl Shell {
    pub fn new(options: ShellOptions) -> Self {
        let stderr_is_terminal = std::io::stderr().is_terminal();
        let stdout_is_terminal = std::io::stdout().is_terminal();
        let terminal_width = stderr_is_terminal
            .then(|| {
                crossterm::terminal::size()
                    .ok()
                    .map(|(width, _)| width as usize)
            })
            .flatten();

        Self::with_writers(
            options,
            stderr_is_terminal,
            stdout_is_terminal,
            terminal_width,
            Box::new(std::io::stderr()),
            Box::new(std::io::stdout()),
        )
    }

    pub(crate) fn with_writers(
        options: ShellOptions,
        human_is_terminal: bool,
        result_is_terminal: bool,
        human_width: Option<usize>,
        human: Box<dyn Write + Send>,
        result: Box<dyn Write + Send>,
    ) -> Self {
        Self {
            human: Mutex::new(HumanWriter {
                writer: human,
                active: false,
            }),
            result: Mutex::new(result),
            human_color: ColorText::new(color_enabled(options.color, human_is_terminal)),
            result_color: ColorText::new(color_enabled(options.color, result_is_terminal)),
            verbosity: options.verbosity,
            human_is_terminal,
            human_width,
        }
    }

    pub fn human_color(&self) -> &ColorText {
        &self.human_color
    }

    pub fn result_color(&self) -> &ColorText {
        &self.result_color
    }

    pub fn progress_is_interactive(&self) -> bool {
        self.human_is_terminal && !self.is_quiet() && self.human_width.is_some()
    }

    pub fn human_width(&self) -> Option<usize> {
        self.human_width
    }

    pub fn is_verbose(&self) -> bool {
        self.verbosity == Verbosity::Verbose
    }

    pub fn error(&self, message: impl std::fmt::Display) {
        self.write_human_line(format!("{}: {message}", self.human_color.red_bold("error")));
    }

    pub fn warning(&self, message: impl std::fmt::Display) {
        if !self.is_quiet() {
            self.write_human_line(format!(
                "{}: {message}",
                self.human_color.yellow_bold("warning")
            ));
        }
    }

    /// `help: ...`, what to do instead. Cargo prints these in plain text, so
    /// that they stand out from the colors of the error they belong to.
    pub fn help(&self, message: impl std::fmt::Display) {
        if !self.is_quiet() {
            self.write_human_line(format!("help: {message}"));
        }
    }

    /// `note: ...`, a remark that qualifies the line before it, such as what is
    /// left to do before an installation takes effect.
    pub fn note(&self, message: impl std::fmt::Display) {
        if !self.is_quiet() {
            self.write_human_line(format!(
                "{}: {message}",
                self.human_color.green_bold("note")
            ));
        }
    }

    pub fn status(&self, status: impl std::fmt::Display, message: impl std::fmt::Display) {
        self.status_with_style(status, message, StatusStyle::Success);
    }

    pub fn status_with_style(
        &self,
        status: impl std::fmt::Display,
        message: impl std::fmt::Display,
        style: StatusStyle,
    ) {
        if !self.is_quiet() {
            self.write_human_line(self.status_line_with_style(status, message, style));
        }
    }

    pub fn status_line(
        &self,
        status: impl std::fmt::Display,
        message: impl std::fmt::Display,
    ) -> String {
        self.status_line_with_style(status, message, StatusStyle::Success)
    }

    pub fn status_line_with_style(
        &self,
        status: impl std::fmt::Display,
        message: impl std::fmt::Display,
        style: StatusStyle,
    ) -> String {
        let status = status.to_string();
        let status = pad_left(&status, STATUS_WIDTH);
        let message = message.to_string();
        let status = match style {
            StatusStyle::Success => self.human_color.green_bold(&status),
            StatusStyle::Warning => self.human_color.yellow_bold(&status),
            StatusStyle::Error => self.human_color.red_bold(&status),
            StatusStyle::Muted => self.human_color.dim(&status),
        };
        if message.is_empty() {
            status
        } else {
            format!("{status} {message}")
        }
    }

    pub fn progress(&self, status: impl std::fmt::Display, message: impl std::fmt::Display) {
        if !self.progress_is_interactive() {
            return;
        }

        let Some(width) = self.human_width else {
            return;
        };
        let status = status.to_string();
        let message = fit_message(&message.to_string(), width.saturating_sub(STATUS_WIDTH + 1));
        let line = self.status_line(&status, &message);
        let mut human = self.human.lock().expect("human output lock poisoned");
        clear_active_line(&mut human);
        let _ = write!(human.writer, "{line}");
        let _ = human.writer.flush();
        human.active = true;
    }

    pub fn finish_progress(&self, status: impl std::fmt::Display, message: impl std::fmt::Display) {
        if !self.progress_is_interactive() {
            self.status(status, message);
            return;
        }

        let line = self.status_line(status, message);
        let mut human = self.human.lock().expect("human output lock poisoned");
        clear_active_line(&mut human);
        let _ = writeln!(human.writer, "{line}");
        let _ = human.writer.flush();
    }

    pub fn clear_progress(&self) {
        let mut human = self.human.lock().expect("human output lock poisoned");
        clear_active_line(&mut human);
        let _ = human.writer.flush();
    }

    pub fn human(&self, message: impl std::fmt::Display) {
        if !self.is_quiet() {
            self.write_human_line(message);
        }
    }

    pub fn result(&self, message: impl std::fmt::Display) {
        self.clear_progress();
        let mut result = self.result.lock().expect("result output lock poisoned");
        let _ = writeln!(result, "{message}");
        let _ = result.flush();
    }

    /// Write command response text without changing its line endings.
    pub fn result_raw(&self, text: &str) {
        self.clear_progress();
        let mut result = self.result.lock().expect("result output lock poisoned");
        let _ = result.write_all(text.as_bytes());
        let _ = result.flush();
    }

    pub fn result_status(
        &self,
        status: impl std::fmt::Display,
        message: impl std::fmt::Display,
        style: StatusStyle,
    ) {
        let status = pad_left(&status.to_string(), STATUS_WIDTH);
        let status = match style {
            StatusStyle::Success => self.result_color.green_bold(&status),
            StatusStyle::Warning => self.result_color.yellow_bold(&status),
            StatusStyle::Error => self.result_color.red_bold(&status),
            StatusStyle::Muted => self.result_color.dim(&status),
        };
        let message = message.to_string();
        if message.is_empty() {
            self.result(status);
        } else {
            self.result(format!("{status} {message}"));
        }
    }

    pub fn result_field(&self, label: impl std::fmt::Display, value: impl std::fmt::Display) {
        let label = pad_left(&label.to_string(), FIELD_WIDTH);
        self.result(format!("{label}: {value}"));
    }

    /// Highlight the value without changing field alignment or redirected output policy.
    pub fn result_field_with_style(
        &self,
        label: impl std::fmt::Display,
        value: impl std::fmt::Display,
        style: StatusStyle,
    ) {
        let value = value.to_string();
        let value = match style {
            StatusStyle::Success => self.result_color.green_bold(&value),
            StatusStyle::Warning => self.result_color.yellow_bold(&value),
            StatusStyle::Error => self.result_color.red_bold(&value),
            StatusStyle::Muted => self.result_color.dim(&value),
        };
        self.result_field(label, value);
    }

    pub fn result_list_separator(&self) {
        self.result("========================================================");
    }

    pub fn result_list_entry(
        &self,
        index: usize,
        state: &str,
        reference: &str,
        details: &str,
        style: StatusStyle,
    ) {
        let state = match style {
            StatusStyle::Success => self.result_color.green_bold(state),
            StatusStyle::Warning => self.result_color.yellow_bold(state),
            StatusStyle::Error => self.result_color.red_bold(state),
            StatusStyle::Muted => self.result_color.dim(state),
        };
        let row = format!("  [{index:02}] [{state}] <{reference}>");
        if details.is_empty() {
            self.result(row);
        } else {
            self.result(format!("{row} {details}"));
        }
    }

    pub fn application_stdout(&self, message: impl std::fmt::Display) {
        self.result(message);
    }

    pub fn application_stderr(&self, message: impl std::fmt::Display) {
        self.write_human_line(message);
    }

    pub fn diagnostic(&self, message: impl std::fmt::Display) {
        self.write_human_line(message);
    }

    pub fn verbose_status(&self, status: impl std::fmt::Display, message: impl std::fmt::Display) {
        if self.verbosity == Verbosity::Verbose {
            self.write_human_line(self.status_line(status, message));
        }
    }

    pub fn verbose_warning(&self, message: impl std::fmt::Display) {
        if self.verbosity == Verbosity::Verbose {
            self.write_human_line(format!(
                "{}: {message}",
                self.human_color.yellow_bold("warning")
            ));
        }
    }

    fn write_human_line(&self, message: impl std::fmt::Display) {
        let mut human = self.human.lock().expect("human output lock poisoned");
        clear_active_line(&mut human);
        let _ = writeln!(human.writer, "{message}");
        let _ = human.writer.flush();
    }

    fn is_quiet(&self) -> bool {
        self.verbosity == Verbosity::Quiet
    }
}

fn clear_active_line(human: &mut HumanWriter) {
    if !std::mem::take(&mut human.active) {
        return;
    }
    let _ = write!(human.writer, "\r\x1b[2K");
}

fn pad_left(value: &str, width: usize) -> String {
    format!("{}{value}", " ".repeat(width.saturating_sub(value.width())))
}

fn fit_message(message: &str, width: usize) -> String {
    if message.width() <= width {
        return message.to_string();
    }
    if width < 3 {
        return String::new();
    }

    let content_width = width - 3;
    let mut current_width = 0;
    let mut fitted = String::new();
    for character in message.chars() {
        let character_width = character.width().unwrap_or(0);
        if current_width + character_width > content_width {
            break;
        }
        current_width += character_width;
        fitted.push(character);
    }
    fitted.push_str("...");
    fitted
}

fn color_enabled(choice: ColorChoice, is_terminal: bool) -> bool {
    match choice {
        ColorChoice::Auto => is_terminal,
        ColorChoice::Always => true,
        ColorChoice::Never => false,
    }
}

#[cfg(test)]
mod tests {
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
    fn list_entries_preserve_existing_layout_and_full_references() {
        let (shell, human, result) = test_shell(false, None);
        shell.result_list_separator();
        shell.result_list_entry(
            0,
            "ACTIVE",
            "ros2-foxglove-bridge.service",
            "\"foxglove_bridge\" (0.8.0) by ros2",
            StatusStyle::Success,
        );
        shell.result_list_entry(
            1,
            "INACTIVE",
            "unnamed",
            "84e8e277-e6cf-4a62-8747-71eba528b67c",
            StatusStyle::Muted,
        );
        shell.result_list_entry(100, "FAILED", "测试服务", "", StatusStyle::Error);
        assert_eq!(
            concat!(
                "========================================================\n",
                "  [00] [ACTIVE] <ros2-foxglove-bridge.service> \"foxglove_bridge\" (0.8.0) by ros2\n",
                "  [01] [INACTIVE] <unnamed> 84e8e277-e6cf-4a62-8747-71eba528b67c\n",
                "  [100] [FAILED] <测试服务>\n",
            ),
            result.text()
        );
        assert!(human.text().is_empty());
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
                Box::new(human.clone()),
                Box::new(result.clone()),
            );
            for (index, (state, style)) in [
                ("ACTIVE", StatusStyle::Success),
                ("WAITING", StatusStyle::Warning),
                ("FAILED", StatusStyle::Error),
                ("UNKNOWN", StatusStyle::Muted),
            ]
            .into_iter()
            .enumerate()
            {
                shell.result_list_entry(
                    index,
                    state,
                    "Long.Unit.Name.That.Must.Not.Be.Truncated",
                    "",
                    style,
                );
            }
            let text = result.text();
            assert_eq!(4, text.lines().count());
            assert_eq!(expects_color, text.contains('\u{1b}'));
            assert!(
                text.lines()
                    .all(|line| line.ends_with("<Long.Unit.Name.That.Must.Not.Be.Truncated>"))
            );
            assert!(human.text().is_empty());
        }
    }
}
