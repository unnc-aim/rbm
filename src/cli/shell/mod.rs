use std::io::{IsTerminal, Write};
use std::path::PathBuf;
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
    // The columns of the terminal the results go to, when that is one: a
    // list is kept within them.
    result_width: Option<usize>,
}

struct HumanWriter {
    writer: Box<dyn Write + Send>,
    active: bool,
}

impl Shell {
    pub fn new(options: ShellOptions) -> Self {
        let stderr_is_terminal = std::io::stderr().is_terminal();
        let stdout_is_terminal = std::io::stdout().is_terminal();
        // A pseudo-terminal without a size, as a container gets one, has no
        // columns to keep to.
        let width = (stderr_is_terminal || stdout_is_terminal)
            .then(|| {
                crossterm::terminal::size()
                    .ok()
                    .map(|(width, _)| width as usize)
            })
            .flatten()
            .filter(|&width| width > 0);
        let of = |terminal: bool| if terminal { width } else { None };

        Self::with_writers(
            options,
            stderr_is_terminal,
            stdout_is_terminal,
            of(stderr_is_terminal),
            of(stdout_is_terminal),
            Box::new(std::io::stderr()),
            Box::new(std::io::stdout()),
        )
    }

    pub(crate) fn with_writers(
        options: ShellOptions,
        human_is_terminal: bool,
        result_is_terminal: bool,
        human_width: Option<usize>,
        result_width: Option<usize>,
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
            result_width,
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
        let status = styled(&self.human_color, &status, style);
        let message = message.to_string();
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

    /// A result as one JSON document, over several lines, for a tool to read.
    pub fn result_json(&self, value: &impl serde::Serialize) {
        match serde_json::to_string_pretty(value) {
            Ok(json) => self.result_raw(&format!("{json}\n")),
            Err(error) => self.error(format!("could not write the result as JSON: {error}")),
        }
    }

    pub fn result_status(
        &self,
        status: impl std::fmt::Display,
        message: impl std::fmt::Display,
        style: StatusStyle,
    ) {
        let status = pad_left(&status.to_string(), STATUS_WIDTH);
        let status = styled(&self.result_color, &status, style);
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

    /// The rows of a list, each column as wide as its widest cell. In a
    /// terminal narrower than that, the columns are cut short from the right,
    /// each ending in an ellipsis; without a terminal nothing is cut.
    pub fn result_list(&self, list: &ResultList) {
        let color = &self.result_color;
        let columns = fitted(list.columns(), self.result_width);
        for (index, entry) in list.entries.iter().enumerate() {
            if index > 0 && entry.group {
                self.result(color.dim(DIVIDER));
            }
            if let Some(from) = &entry.from {
                self.result(color.dim(&format!("from {}", from.display())));
            }
            self.result(entry.line(index, &columns, color));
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

/// The line between two groups of a list.
pub const DIVIDER: &str = "--------------------------------------------------------";

// A column that cannot show an ellipsis in brackets is left out altogether.
const LEAST: usize = 5;

/// The rows of a list, for `Shell::result_list`.
#[derive(Debug, Default)]
pub struct ResultList {
    entries: Vec<Entry>,
    // Where the rows that follow come from, and that they are a group.
    group: Option<PathBuf>,
}

#[derive(Debug)]
struct Entry {
    state: &'static str,
    reference: String,
    details: Vec<Detail>,
    style: StatusStyle,
    // The row starts a group of rows that come from another file.
    group: bool,
    from: Option<PathBuf>,
}

/// A cell of a column after the unit, in the color of the text unless it has
/// a style of its own.
#[derive(Debug, Clone)]
pub struct Detail {
    text: String,
    style: Option<StatusStyle>,
}

impl Detail {
    /// A cell in the color of the text.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: None,
        }
    }

    /// A cell in the color of `style`.
    pub fn styled(text: impl Into<String>, style: StatusStyle) -> Self {
        Self {
            text: text.into(),
            style: Some(style),
        }
    }
}

/// A column of a list: how wide its cells are and the spaces before them.
#[derive(Debug, Clone, Copy)]
struct Column {
    width: usize,
    gap: usize,
}

impl ResultList {
    pub fn new() -> Self {
        Self::default()
    }

    /// The rows that follow come from another file: under a divider and
    /// `from` it.
    pub fn group(&mut self, from: PathBuf) {
        self.group = Some(from);
    }

    /// A row: the state in brackets, colored by `style`; the reference in
    /// angle brackets; then the details, each a column of its own.
    pub fn entry(
        &mut self,
        state: &'static str,
        reference: &str,
        style: StatusStyle,
        details: &[&str],
    ) {
        self.entry_styled(
            state,
            reference,
            style,
            &details
                .iter()
                .map(|detail| Detail::plain(*detail))
                .collect::<Vec<_>>(),
        );
    }

    /// The same, with the cells after the unit each in a color of their own.
    pub fn entry_styled(
        &mut self,
        state: &'static str,
        reference: &str,
        style: StatusStyle,
        details: &[Detail],
    ) {
        let from = self.group.take();
        self.entries.push(Entry {
            state,
            reference: reference.to_string(),
            details: details.to_vec(),
            style,
            group: from.is_some(),
            from,
        });
    }

    /// Every column as wide as its widest cell.
    fn columns(&self) -> Vec<Column> {
        let rows = &self.entries;
        let widest =
            |cell: fn(&Entry) -> &str| rows.iter().map(|row| cell(row).width()).max().unwrap_or(0);
        // The index in two digits at least, with the indent of every row before it.
        let digits = rows.len().saturating_sub(1).to_string().len().max(2);
        let mut columns = vec![
            Column {
                width: digits + 2,
                gap: 2,
            },
            Column {
                width: widest(|row| row.state) + 2,
                gap: 1,
            },
            Column {
                width: widest(|row| &row.reference) + 2,
                gap: 1,
            },
        ];
        let details = rows.iter().map(|row| row.details.len()).max().unwrap_or(0);
        for position in 0..details {
            columns.push(Column {
                width: rows
                    .iter()
                    .filter_map(|row| row.details.get(position))
                    .map(|detail| detail.text.width())
                    .max()
                    .unwrap_or(0),
                gap: if position == 0 { 1 } else { 2 },
            });
        }
        columns
    }
}

/// What a cell of a row says, the brackets around it if any, and its style.
struct Cell<'a> {
    text: &'a str,
    brackets: Option<(&'static str, &'static str)>,
    style: Option<StatusStyle>,
}

impl Entry {
    /// The row as text, every cell cut or padded to its column.
    fn line(&self, index: usize, columns: &[Column], color: &ColorText) -> String {
        let index = format!("{index:0width$}", width = columns[0].width - 2);
        let fixed = [
            Cell {
                text: &index,
                brackets: Some(("[", "]")),
                style: None,
            },
            Cell {
                text: self.state,
                brackets: Some(("[", "]")),
                style: Some(self.style),
            },
            Cell {
                text: &self.reference,
                brackets: Some(("<", ">")),
                style: None,
            },
        ];
        let details = self.details.iter().map(|detail| Cell {
            text: &detail.text,
            brackets: None,
            style: detail.style,
        });
        let mut line = String::new();
        for (column, cell) in columns.iter().zip(fixed.into_iter().chain(details)) {
            if column.width == 0 {
                continue;
            }
            line.push_str(&" ".repeat(column.gap));
            // The room the text has: what its brackets take is not its.
            let brackets = 2 * usize::from(cell.brackets.is_some());
            let text = fit_message(cell.text, column.width - brackets);
            // A styled cell is padded by the width of its text: the color
            // codes take no room on the terminal.
            let padding = " ".repeat(column.width - brackets - text.width());
            let text = match cell.style {
                Some(style) => styled(color, &text, style),
                None => text,
            };
            match cell.brackets {
                Some((open, close)) => {
                    line.push_str(open);
                    line.push_str(&text);
                    line.push_str(close);
                }
                None => line.push_str(&text),
            }
            line.push_str(&padding);
        }
        line.trim_end().to_string()
    }
}

/// The columns within the `width` columns of a terminal, from the right: a
/// column is cut short, and left out, only once every column after it is gone.
fn fitted(mut columns: Vec<Column>, width: Option<usize>) -> Vec<Column> {
    let Some(width) = width else {
        return columns;
    };
    let taken = |column: &Column| (column.width > 0).then_some(column.width + column.gap);
    if columns.iter().filter_map(taken).sum::<usize>() <= width {
        return columns;
    }
    // What the columns before each one take; a column left out takes nothing.
    let mut before = 0;
    let mut left = Vec::with_capacity(columns.len());
    for column in &columns {
        left.push(before);
        before += taken(column).unwrap_or(0);
    }
    // The index stays, whatever the terminal is like.
    for (position, column) in columns.iter_mut().enumerate().skip(1).rev() {
        let shown = width
            .saturating_sub(left[position])
            .saturating_sub(column.gap);
        if column.width <= shown {
            break;
        }
        column.width = if shown >= LEAST { shown } else { 0 };
    }
    columns
}

/// Text in the color of a style.
fn styled(color: &ColorText, text: &str, style: StatusStyle) -> String {
    match style {
        StatusStyle::Success => color.green_bold(text),
        StatusStyle::Warning => color.yellow_bold(text),
        StatusStyle::Error => color.red_bold(text),
        StatusStyle::Muted => color.dim(text),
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
mod tests;
