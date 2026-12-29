//! Asking the user a question.
//!
//! On a terminal, a question is a list to choose from with the arrow keys, and
//! typing narrows the list. Without one, the same list is numbered and the
//! answer is read from standard input. A question that takes text can carry
//! rows under it, as a list has its choices, to take in place of an answer.
//! [`super::panel`] asks for many settings at once on the same terminal.
//! Either way, `--force` answers yes to every yes/no question without asking,
//! and a dry run, or a process nobody can answer, takes the default, so the
//! same command works unattended. Esc and Ctrl+C cancel the question, and with
//! it the command: nothing is done that the question was to settle.

use std::io::{IsTerminal, Write};
use std::ops::Range;

use crossterm::Command;
use crossterm::cursor::{Hide, MoveToColumn, MoveUp, Show};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal::{Clear, ClearType};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, size};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::cli::error::{CliError, CliResult};
use crate::cli::shell::Shell;

/// How many choices a list shows at least, and at most, whatever the terminal.
const LEAST: usize = 3;
const MOST: usize = 40;

/// The yes/no questions of a command.
pub struct Prompts<'a> {
    shell: &'a Shell,
    force: bool,
    dry_run: bool,
}

impl<'a> Prompts<'a> {
    pub fn new(shell: &'a Shell, force: bool, dry_run: bool) -> Self {
        Self {
            shell,
            force,
            dry_run,
        }
    }

    /// Whether a question would reach a person; otherwise it is not shown.
    pub fn will_ask(&self) -> bool {
        !self.force && !self.dry_run
    }

    /// A yes/no question. `--force` answers yes; a dry run, or nobody there to
    /// answer, gives `default_yes`. A question cancelled is an error, as Ctrl+C
    /// is anywhere else: nothing is done that it was asked about.
    pub fn yes_no(&self, question: &str, default_yes: bool) -> CliResult<bool> {
        if self.force {
            return Ok(true);
        }
        if self.dry_run {
            return Ok(default_yes);
        }
        or_cancel(select(
            self.shell,
            question,
            &["yes", "no"],
            usize::from(!default_yes),
        ))
        .map(|index| index == 0)
    }
}

/// One of `choices`, or `None` when the question was cancelled.
pub fn select(shell: &Shell, question: &str, choices: &[&str], default: usize) -> Option<usize> {
    match Terminal::open() {
        Some(mut terminal) => terminal
            .list(shell, question, choices, false, default, &[])
            .and_then(|outcome| outcome.picked),
        None => numbered(shell, question, choices, default),
    }
}

/// Any number of `choices`, as their positions, those of `ticked` among them
/// from the start, so that Enter alone keeps them; `None` when cancelled.
pub fn select_many(
    shell: &Shell,
    question: &str,
    choices: &[&str],
    ticked: &[usize],
) -> Option<Vec<usize>> {
    match Terminal::open() {
        Some(mut terminal) => terminal
            .list(shell, question, choices, true, 0, ticked)
            .map(|outcome| outcome.ticked),
        None => Some(numbered_many(shell, question, choices, ticked)),
    }
}

/// A line of text: `default` when nothing is typed; `None` when cancelled.
pub fn text(shell: &Shell, label: &str, default: Option<&str>, required: bool) -> Option<String> {
    text_or(shell, label, default, required, &[]).map(|answer| match answer {
        Typed::Text(entered) => entered,
        // With no rows there is none to pick: only text comes back.
        Typed::Row(_) => String::new(),
    })
}

/// The answer of a question that takes text: what was typed, or `default`
/// when nothing was, or one of the rows under the question in place of it.
pub enum Typed {
    Text(String),
    Row(usize),
}

/// A line of text, or one of the `rows` under it taken in place of an answer;
/// `None` when cancelled. On the terminal the rows stand under the text,
/// reached with the arrows and taken with Enter; read from standard input,
/// one is taken by typing its words. With no rows, the question is asked as
/// `text` asks it.
pub fn text_or(
    shell: &Shell,
    label: &str,
    default: Option<&str>,
    required: bool,
    rows: &[&str],
) -> Option<Typed> {
    match Terminal::open() {
        Some(mut terminal) => terminal.type_line(shell, label, default, required, rows),
        None => Some(typed(shell, label, default, required, rows)),
    }
}

/// The answer of a question that was not cancelled: a cancelled one ends the
/// command, as Ctrl+C does.
pub fn or_cancel<T>(answer: Option<T>) -> CliResult<T> {
    answer.ok_or_else(CliError::cancelled)
}

/// What came out of a list on the terminal.
struct Outcome {
    /// The one chosen, when a single one was asked for.
    picked: Option<usize>,
    /// The ones ticked, when any number was allowed.
    ticked: Vec<usize>,
}

/// The controlling terminal, on which a question is drawn and answered.
pub(in crate::cli::ros) struct Terminal {
    file: std::fs::File,
    /// The row of what was drawn last that the cursor is on, counted from
    /// its first: the row after the last one when it was left to move on.
    row: usize,
}

impl Terminal {
    /// There is none when the process has no terminal to show anything on.
    pub(in crate::cli::ros) fn open() -> Option<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .ok()?;
        Some(Terminal { file, row: 0 })
    }

    /// A list to choose one of, or with `many` to tick any number of, those of
    /// `ticked` among them from the start. The cursor starts on `default`.
    fn list(
        &mut self,
        shell: &Shell,
        question: &str,
        choices: &[&str],
        many: bool,
        default: usize,
        ticked: &[usize],
    ) -> Option<Outcome> {
        let outcome = match self.ask(shell, question, choices, many, default, ticked) {
            Ok(Some(outcome)) => Some(outcome),
            // Esc or Ctrl+C: the question is cancelled, not asked another way.
            Ok(None) => None,
            // No terminal to ask on: the list is numbered.
            Err(_) => Some(numbered_outcome(shell, question, choices, many, ticked)),
        };
        let answer = match &outcome {
            None => "cancelled".to_string(),
            Some(outcome) if many => {
                let ticked: Vec<&str> =
                    outcome.ticked.iter().map(|index| choices[*index]).collect();
                if ticked.is_empty() {
                    "nothing".to_string()
                } else {
                    ticked.join(", ")
                }
            }
            Some(outcome) => outcome.picked.map_or_else(
                || "cancelled".to_string(),
                |index| choices[index].to_string(),
            ),
        };
        self.finish(shell, question, &answer);
        outcome
    }

    /// The keys of one question, the terminal kept raw while they are read:
    /// `None` when it was cancelled, `Err` when it could not be asked on.
    fn ask(
        &mut self,
        shell: &Shell,
        question: &str,
        choices: &[&str],
        many: bool,
        default: usize,
        ticked: &[usize],
    ) -> std::io::Result<Option<Outcome>> {
        let raw = RawMode::on()?;
        let outcome = self.choose(shell, question, choices, many, default, ticked);
        drop(raw);
        outcome
    }

    /// One of `choices`, in place of what was drawn last and with nothing
    /// left behind once it is answered: for [`super::panel`], which draws
    /// itself again there. The cursor starts on `default`; `None` when the
    /// question was cancelled, `Err` when the terminal could not be asked on.
    pub(in crate::cli::ros) fn pick(
        &mut self,
        shell: &Shell,
        question: &str,
        choices: &[&str],
        default: usize,
    ) -> std::io::Result<Option<usize>> {
        let raw = RawMode::on()?;
        let picked = self
            .choose(shell, question, choices, false, default, &[])
            .map(|outcome| outcome.and_then(|outcome| outcome.picked));
        drop(raw);
        picked
    }

    /// The keys of one question, while the terminal is kept raw by the
    /// caller: `None` when it was cancelled.
    fn choose(
        &mut self,
        shell: &Shell,
        question: &str,
        choices: &[&str],
        many: bool,
        default: usize,
        ticked: &[usize],
    ) -> std::io::Result<Option<Outcome>> {
        let _cursor = self.without_cursor();
        let mut filter = String::new();
        let mut cursor = default;
        // The first choice on the terminal; it follows the cursor when the
        // list is longer than the terminal.
        let mut top = 0;
        let mut ticked: Vec<bool> = (0..choices.len())
            .map(|index| many && ticked.contains(&index))
            .collect();
        loop {
            let (width, height) = terminal_size();
            let rows = rows(height);
            let shown = visible(choices, &filter);
            let window = window(shown.len(), cursor, rows, &mut top);
            let view = View {
                filter: filter.clone(),
                cursor,
                ticked: ticked.clone(),
            };
            self.show(
                &view.lines(shell, question, choices, &shown, window, many),
                width,
            )?;
            let Some(key) = key() else {
                return Ok(None);
            };
            let last = shown.len().saturating_sub(1);
            match key.code {
                KeyCode::Up => cursor = previous(&shown, cursor),
                KeyCode::Down => cursor = next(&shown, cursor),
                KeyCode::PageUp => cursor = cursor.saturating_sub(rows).min(last),
                KeyCode::PageDown => cursor = (cursor + rows).min(last),
                KeyCode::Home => cursor = 0,
                KeyCode::End => cursor = last,
                _ if key.code == KeyCode::Enter || next_line(&key) => {
                    let picked = (!many).then(|| shown.get(cursor).copied()).flatten();
                    let ticked = if many {
                        ticked
                            .iter()
                            .enumerate()
                            .filter(|(_, ticked)| **ticked)
                            .map(|(index, _)| index)
                            .collect()
                    } else {
                        Vec::new()
                    };
                    return Ok(Some(Outcome { picked, ticked }));
                }
                KeyCode::Char(' ') if many => {
                    if let Some(index) = shown.get(cursor) {
                        ticked[*index] = !ticked[*index];
                    }
                }
                KeyCode::Backspace => {
                    filter.pop();
                    cursor = 0;
                }
                _ if cancelled(&key) => return Ok(None),
                KeyCode::Char(character) if !character.is_control() => {
                    filter.push(character);
                    cursor = 0;
                }
                _ => {}
            }
        }
    }

    /// A line of text typed on the terminal, or one of the `rows` under it.
    fn type_line(
        &mut self,
        shell: &Shell,
        label: &str,
        default: Option<&str>,
        required: bool,
        rows: &[&str],
    ) -> Option<Typed> {
        let entered = match self.enter(shell, label, default, required, rows, None) {
            Ok(Some(entered)) => Some(entered),
            Ok(None) => None,
            Err(_) => Some(typed(shell, label, default, required, rows)),
        };
        let answer = match &entered {
            None => "cancelled".to_string(),
            // The transcript says the row by its words.
            Some(Typed::Row(row)) => rows[*row].to_string(),
            Some(Typed::Text(entered)) => entered.clone(),
        };
        self.finish(shell, label, &answer);
        entered
    }

    /// A line of text typed on the terminal, or one of the `rows` under it,
    /// in place of what was drawn last and with nothing left behind once it is
    /// answered: for [`super::panel`], which draws itself again there. What
    /// `complaint` says of the answer before stands under the label. Enter on
    /// nothing gives the default, as when nobody is there to answer; `None`
    /// when the line was cancelled, `Err` when the terminal could not be
    /// asked on.
    pub(in crate::cli::ros) fn enter(
        &mut self,
        shell: &Shell,
        label: &str,
        default: Option<&str>,
        required: bool,
        rows: &[&str],
        complaint: Option<&str>,
    ) -> std::io::Result<Option<Typed>> {
        let raw = RawMode::on()?;
        let entered = self.keys_of_line(shell, label, default, required, rows, complaint);
        drop(raw);
        Ok(entered?.map(|entered| match entered {
            Typed::Text(entered) if entered.is_empty() => {
                Typed::Text(default.map(str::to_string).unwrap_or_default())
            }
            entered => entered,
        }))
    }

    /// The keys of one typed line, while the caller keeps the terminal raw.
    /// What Enter gives when nothing is typed stands dim where the text goes,
    /// and what is left of it after what is typed, as a shell suggests: Tab
    /// takes it, as Right does at the end of the text, and End on its way
    /// there. The line is edited like any input: the arrows move through what
    /// is typed, and a letter goes where the cursor is. Under the text, a row
    /// per choice in `rows`: the arrows go down to them and back up to the
    /// text, and Enter on one takes it in place of an answer.
    fn keys_of_line(
        &mut self,
        shell: &Shell,
        label: &str,
        default: Option<&str>,
        required: bool,
        rows: &[&str],
        complaint: Option<&str>,
    ) -> std::io::Result<Option<Typed>> {
        let mut entered = String::new();
        // Where in `entered` the next letter goes: its end, until an arrow
        // moves it.
        let mut cursor = 0;
        // The row under the cursor, once it leaves the text for one.
        let mut on: Option<usize> = None;
        // The cursor put away while it is on a row, as a list puts it: the
        // row says where it is by its highlight.
        let mut away: Option<Away> = None;
        loop {
            let (width, _) = terminal_size();
            let color = shell.human_color();
            // What is typed and what stands after it, as much as the row has
            // room for around the cursor, as a shell shows a long line. No
            // line of the frame wraps, so the frame is as many rows wherever
            // it is drawn again.
            let (after, offered) = match suggested(&entered, default) {
                Some(after) => (after, !after.is_empty()),
                None if entered.is_empty() && required => ("required", false),
                None => ("", false),
            };
            let Window {
                typed,
                rest,
                column,
            } = viewport(&entered, after, cursor, width.saturating_sub(3));
            let line = Line {
                typed: entered[typed].to_string(),
                rest: color.dim(&after[rest]),
                offered,
                rows,
                on,
                complaint,
            };
            // The cursor on the text, where the person expects it; on a row,
            // after the frame, unseen.
            let at = on.is_none().then(|| {
                (
                    1 + usize::from(complaint.is_some()),
                    column.min(width.saturating_sub(1)),
                )
            });
            self.frame(&line.lines(shell, label, width), width, at, "\r\n")?;
            if on.is_some() != away.is_some() {
                // Shown again where the frame has just put it, or put away
                // where it would be in the way of the highlight.
                away = on.is_some().then(|| self.without_cursor());
            }
            let Some(key) = key() else {
                return Ok(None);
            };
            match key.code {
                // Down from the text is the first row. The arrows stop at
                // the last one rather than come back to the text, where
                // Enter would answer with what is typed.
                KeyCode::Down if !rows.is_empty() => {
                    on = Some(on.map_or(0, |row| (row + 1).min(rows.len() - 1)));
                }
                // Up from the first row is the text again.
                KeyCode::Up if on.is_some() => on = on.and_then(|row| row.checked_sub(1)),
                _ if key.code == KeyCode::Enter || next_line(&key) => {
                    // Enter on a row takes it, whatever is typed.
                    if let Some(row) = on {
                        return Ok(Some(Typed::Row(row)));
                    }
                    if !entered.trim().is_empty() || !required {
                        return Ok(Some(Typed::Text(entered.trim().to_string())));
                    }
                }
                // As a shell takes a suggestion: Tab from wherever the cursor
                // is, and End or Ctrl+E, which go to the end of the text
                // first.
                KeyCode::Tab | KeyCode::End if on.is_none() => {
                    cursor = taken(&mut entered, default);
                }
                KeyCode::Char('e') if on.is_none() && controlled(&key) => {
                    cursor = taken(&mut entered, default);
                }
                // Right at the end of the text takes it too; before that, a
                // letter on, a word with Ctrl or Alt, as Left goes back.
                KeyCode::Right if on.is_none() => {
                    cursor = if cursor == entered.len() {
                        taken(&mut entered, default)
                    } else {
                        forward(&entered, cursor, word(&key))
                    };
                }
                KeyCode::Left if on.is_none() => {
                    cursor = backward(&entered, cursor, word(&key));
                }
                // Home, or Ctrl+A, to the start of the text.
                KeyCode::Home if on.is_none() => cursor = 0,
                KeyCode::Char('a') if on.is_none() && controlled(&key) => cursor = 0,
                // Typing anything, or erasing it, is back on the text: a
                // letter goes where the cursor is, Backspace and Ctrl+H take
                // the letter before it, the word before it with Alt, and
                // Ctrl+W too; Delete takes the letter at it, and Ctrl+U and
                // Ctrl+K all from either end of the text to it.
                KeyCode::Backspace => {
                    on = None;
                    cursor = erased(
                        &mut entered,
                        cursor,
                        if word(&key) {
                            Erase::WordBefore
                        } else {
                            Erase::Before
                        },
                    );
                }
                KeyCode::Delete if on.is_none() => {
                    cursor = erased(&mut entered, cursor, Erase::At);
                }
                KeyCode::Char('h')
                | KeyCode::Char('w')
                | KeyCode::Char('u')
                | KeyCode::Char('k')
                    if controlled(&key) =>
                {
                    on = None;
                    cursor = erased(
                        &mut entered,
                        cursor,
                        match key.code {
                            KeyCode::Char('h') => Erase::Before,
                            KeyCode::Char('w') => Erase::WordBefore,
                            KeyCode::Char('u') => Erase::ToStart,
                            _ => Erase::ToEnd,
                        },
                    );
                }
                _ if cancelled(&key) => return Ok(None),
                KeyCode::Char(character) if !character.is_control() => {
                    on = None;
                    entered.insert(cursor, character);
                    cursor += character.len_utf8();
                }
                _ => {}
            }
        }
    }

    /// Replace what was drawn with a list: each line on a row of its own, cut
    /// short where the terminal ends, so that no line wraps into the next.
    pub(super) fn show(&mut self, lines: &[String], width: usize) -> std::io::Result<()> {
        let fitted: Vec<String> = lines.iter().map(|line| fitted(line, width)).collect();
        self.frame(&fitted, width, None, "\r\n")
    }

    /// A frame on the terminal, from the first column, in place of what was
    /// drawn, every line ending with `end`: `\r\n` in raw mode, where the
    /// terminal adds no carriage return of its own, and `\n` otherwise. The
    /// cursor is left on the row after the frame, or at `at`, a row and a
    /// column of it.
    pub(super) fn frame(
        &mut self,
        lines: &[String],
        width: usize,
        at: Option<(usize, usize)>,
        end: &str,
    ) -> std::io::Result<()> {
        let frame = frame_text(self.row, lines, width, at, end);
        self.row = at.map_or(lines.len(), |(row, _)| row);
        self.file.write_all(frame.as_bytes())?;
        self.file.flush()
    }

    /// Leave the question and its answer on the terminal, as a transcript.
    fn finish(&mut self, shell: &Shell, question: &str, answer: &str) {
        let line = format!("{} {}", shell.human_color().green_bold(question), answer);
        // The terminal is no longer raw: it ends the line itself.
        if self
            .frame(std::slice::from_ref(&line), usize::MAX, None, "\n")
            .is_ok()
        {
            self.row = 0;
        }
    }

    /// The cursor put away until the list is done: the list says where it is
    /// by its highlight, and under the text being typed a cursor is in the way.
    pub(super) fn without_cursor(&self) -> Away {
        let mut away = Away(self.file.try_clone().ok());
        away.set(Hide);
        away
    }
}

/// The cursor of a terminal, shown again when the list is done, however it ends.
pub(super) struct Away(Option<std::fs::File>);

impl Away {
    /// Put the cursor away again where something in between has shown it.
    pub(super) fn set(&mut self, command: impl Command) {
        if let Some(file) = self.0.as_mut() {
            let _ = file.write_all(spelled(command).as_bytes());
        }
    }
}

impl Drop for Away {
    fn drop(&mut self) {
        self.set(Show);
    }
}

/// What a frame writes: from the row the cursor is on, `from` rows below the
/// first row of what was drawn, back up to that row, a clear of everything
/// from there down, the lines, and the cursor where it belongs.
fn frame_text(
    from: usize,
    lines: &[String],
    width: usize,
    at: Option<(usize, usize)>,
    end: &str,
) -> String {
    // One write, so that the terminal never shows half of a frame.
    let mut frame = String::new();
    if from > 0 {
        frame.push_str(&spelled(MoveUp(from as u16)));
    }
    frame.push_str(&spelled(MoveToColumn(0)));
    frame.push_str(&spelled(Clear(ClearType::FromCursorDown)));
    for line in lines {
        frame.push_str(line);
        frame.push_str(end);
    }
    if let Some((row, column)) = at {
        // The cursor is on the row after the last one, and a line of the
        // frame is never that row: the way up is at least one.
        let up = (lines.len() - row.min(lines.len().saturating_sub(1))).max(1);
        frame.push_str(&spelled(MoveUp(up as u16)));
        frame.push_str(&spelled(MoveToColumn(
            column.min(width.saturating_sub(1)) as u16
        )));
    }
    frame
}

/// What a command says to the terminal, as crossterm spells it.
fn spelled(command: impl Command) -> String {
    let mut spelled = String::new();
    let _ = command.write_ansi(&mut spelled);
    spelled
}

/// What stands after `entered` of the default, where that is what `entered`
/// starts: what Enter gives for nothing, as a shell suggests the rest of a
/// line. Nothing where what is typed is not its start, or where there is none.
fn suggested<'a>(entered: &str, default: Option<&'a str>) -> Option<&'a str> {
    default.and_then(|default| default.strip_prefix(entered))
}

/// `entered` with what stands after it of the default, and the cursor at its
/// end.
fn taken(entered: &mut String, default: Option<&str>) -> usize {
    if let Some(rest) = suggested(entered, default) {
        entered.push_str(rest);
    }
    entered.len()
}

/// Whether Ctrl is held.
fn controlled(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
}

/// Whether Ctrl or Alt is held: a step is by a word then.
fn word(key: &KeyEvent) -> bool {
    key.modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// The place in `text` one step on from `at`: a letter, or with `word` the
/// rest of the word `at` is in and the next one where it is not in one, as an
/// editor steps over them. At the end of the text, it stays.
fn forward(text: &str, at: usize, word: bool) -> usize {
    let mut place = at;
    let mut rest = text[place..].chars().peekable();
    // Over what is not a word first.
    while word && rest.peek().is_some_and(|character| !is_word(*character)) {
        place += rest.next().map_or(0, char::len_utf8);
    }
    // The letter there, and with a word the rest of it.
    while let Some(character) = rest.next() {
        place += character.len_utf8();
        if !word || rest.peek().is_none_or(|character| !is_word(*character)) {
            break;
        }
    }
    place
}

/// The place in `text` one step back from `at`, as [`forward`] steps on. At
/// the start of the text, it stays.
fn backward(text: &str, at: usize, word: bool) -> usize {
    let mut place = at;
    let mut before = text[..place].chars().rev().peekable();
    // Over what is not a word first.
    while word && before.peek().is_some_and(|character| !is_word(*character)) {
        place -= before.next().map_or(0, char::len_utf8);
    }
    // The letter there, and with a word the rest of it.
    while let Some(character) = before.next() {
        place -= character.len_utf8();
        if !word || before.peek().is_none_or(|character| !is_word(*character)) {
            break;
        }
    }
    place
}

/// What a key that erases takes from a typed line.
#[derive(Clone, Copy)]
enum Erase {
    /// The letter before the cursor.
    Before,
    /// The letter at the cursor.
    At,
    /// The word before the cursor.
    WordBefore,
    /// All from the start of the text to the cursor.
    ToStart,
    /// All from the cursor to the end of the text.
    ToEnd,
}

/// `entered` without what `erase` takes from around the cursor, and where the
/// cursor is after it.
fn erased(entered: &mut String, cursor: usize, erase: Erase) -> usize {
    let gone = match erase {
        Erase::Before => backward(entered, cursor, false)..cursor,
        Erase::At => cursor..forward(entered, cursor, false),
        Erase::WordBefore => backward(entered, cursor, true)..cursor,
        Erase::ToStart => 0..cursor,
        Erase::ToEnd => cursor..entered.len(),
    };
    let cursor = gone.start;
    entered.replace_range(gone, "");
    cursor
}

/// The part of a typed line that its row shows.
struct Window {
    /// In what is typed, and in what stands after it: where nothing of a part
    /// is shown, an empty range at its end.
    typed: Range<usize>,
    rest: Range<usize>,
    /// The column of the cursor in the row of the text, counted from its
    /// first.
    column: usize,
}

/// What the row of a typed line shows within `room` columns: all of it where
/// it fits; else as much as fits around the cursor, half of the room either
/// side of it, so at either end of the line the end of it, as a shell shows a
/// long line. The cursor never leaves the row.
fn viewport(text: &str, rest: &str, cursor: usize, room: usize) -> Window {
    // The column of the cursor, and of the end of all there is to show.
    let at = text[..cursor].width();
    let whole = text.width() + rest.width();
    let start = at.saturating_sub(room / 2).min(whole.saturating_sub(room));
    let mut left = room;
    let typed = in_window(text, 0, start, &mut left);
    let rest = in_window(rest, text.width(), start, &mut left);
    // The cursor stands after what is shown of what precedes it, and at the
    // start of the text where none of that is.
    let column = 2 + text[typed.start.min(cursor)..cursor].width();
    Window {
        typed,
        rest,
        column,
    }
}

/// The bytes of `text`, which starts at column `from`, that a row shows from
/// column `start` on with `room` columns left, which it gives back as what is
/// left after them. A character takes all of its columns or none, so a wide
/// one is never cut in half, and nothing after one that did not fit is shown.
fn in_window(text: &str, from: usize, start: usize, room: &mut usize) -> Range<usize> {
    let mut first = None;
    let mut last = 0;
    let mut at = from;
    for (index, character) in text.char_indices() {
        let span = character.width().unwrap_or(0);
        if at < start {
            at += span;
            continue;
        }
        if *room < span {
            break;
        }
        first.get_or_insert(index);
        last = index + character.len_utf8();
        *room -= span;
        at += span;
    }
    first.map_or(text.len()..text.len(), |first| first..last)
}

/// What a list on the terminal shows.
struct View {
    filter: String,
    cursor: usize,
    ticked: Vec<bool>,
}

impl View {
    /// `window` is the part of `shown` that is on the terminal.
    fn lines(
        &self,
        shell: &Shell,
        question: &str,
        choices: &[&str],
        shown: &[usize],
        window: Range<usize>,
        many: bool,
    ) -> Vec<String> {
        let color = shell.human_color();
        // With more than a page to show, where in the list this page is.
        let pages = shown.len() > window.len();
        let mut title = color.green_bold(question);
        if pages {
            title.push(' ');
            title.push_str(&color.dim(&format!(
                "{}–{} of {}",
                window.start + 1,
                window.end,
                shown.len()
            )));
        }
        let mut lines = vec![title];
        for position in window {
            let here = position == self.cursor;
            let marker = if many {
                if self.ticked[shown[position]] {
                    "[x]"
                } else {
                    "[ ]"
                }
            } else if here {
                " ❯"
            } else {
                "  "
            };
            let line = format!("{marker} {}", choices[shown[position]]);
            lines.push(if here { color.cyan_bold(&line) } else { line });
        }
        if shown.is_empty() {
            lines.push(color.dim("nothing matches"));
        }
        let hint = hint(many, pages);
        if self.filter.is_empty() {
            lines.push(color.dim(&format!("({hint})")));
        } else {
            lines.push(color.dim(&format!("/{}   {hint}", self.filter)));
        }
        lines
    }
}

/// What a typed line with rows under it shows on the terminal.
struct Line<'a> {
    /// What is typed, as much of it as the row has room for, in its color.
    typed: String,
    /// What stands dim after it: the rest of the default after what is typed,
    /// or that an answer is required.
    rest: String,
    /// `rest` is the rest of a default, for Tab to take as typed.
    offered: bool,
    /// The rows under the text, to take in place of an answer; with none, the
    /// line is as it always was.
    rows: &'a [&'a str],
    /// The row under the cursor, when it left the text for one.
    on: Option<usize>,
    /// What was wrong with the answer before, to stand under the label.
    complaint: Option<&'a str>,
}

impl Line<'_> {
    /// The lines of one frame on a terminal `width` columns wide: the label,
    /// what was wrong with the answer before when there was one, the text, a
    /// row per choice marked as a list marks its own, and the keys.
    fn lines(&self, shell: &Shell, label: &str, width: usize) -> Vec<String> {
        let color = shell.human_color();
        let mut lines = vec![fitted(&color.green_bold(label), width)];
        if let Some(complaint) = self.complaint {
            lines.push(fitted(
                &color.yellow_bold(&format!("warning: {complaint}")),
                width,
            ));
        }
        lines.push(format!("> {}{}", self.typed, self.rest));
        for (index, row) in self.rows.iter().enumerate() {
            let here = self.on == Some(index);
            // As a list marks its choices.
            let marker = if here { " ❯" } else { "  " };
            let line = format!("{marker} {row}");
            lines.push(fitted(
                &if here { color.cyan_bold(&line) } else { line },
                width,
            ));
        }
        if !self.rows.is_empty() {
            let mut keys = LINE_KEYS.to_string();
            if self.offered {
                keys.insert_str("type to answer".len(), TAB);
            }
            lines.push(fitted(&color.dim(&format!("({keys})")), width));
        }
        lines
    }
}

/// What the keys of a typed line do with rows under it, short enough for the
/// last row of a terminal.
const LINE_KEYS: &str = "type to answer · ↑↓ the choices · enter done · esc cancel";

/// What the keys say in place of a default, where there is one to take.
const TAB: &str = " · tab the default";

/// What the keys of a list do, short enough for the last row of a terminal.
fn hint(many: bool, pages: bool) -> String {
    let arrows = if pages { "↑↓/pgup/pgdn" } else { "↑↓" };
    let keys = if many {
        format!("space tick · {arrows} move · enter confirm · esc cancel")
    } else {
        format!("{arrows} choose · enter select · esc cancel")
    };
    format!("{keys} · type to filter")
}

/// How tall and wide the terminal is, in rows and columns; 24 by 80 when it
/// does not say, as a pseudo-terminal without a size does not.
pub(super) fn terminal_size() -> (usize, usize) {
    size()
        .ok()
        .map(|(width, height)| (usize::from(width), usize::from(height)))
        .filter(|(width, height)| *width > 0 && *height > 0)
        .unwrap_or((80, 24))
}

/// The choices a terminal `height` rows tall shows at once: above and below
/// the list stay its question and its keys, and two rows to spare.
pub(super) fn rows(height: usize) -> usize {
    height.saturating_sub(4).clamp(LEAST, MOST)
}

/// The part of a list of `len` choices that is on the terminal with the choice
/// under the `cursor`: `rows` of them that follow it when it leaves them, and
/// stay where they are otherwise. The last page is as full as the first.
pub(super) fn window(len: usize, cursor: usize, rows: usize, top: &mut usize) -> Range<usize> {
    if cursor < *top {
        *top = cursor;
    }
    if cursor >= *top + rows {
        *top = cursor + 1 - rows;
    }
    if len >= rows {
        *top = (*top).min(len - rows);
    } else {
        *top = 0;
    }
    *top..(*top + rows).min(len)
}

/// The line as a terminal `width` columns wide shows it, in one row: a longer
/// one is cut short on the right, with `...` where it was, its colors kept.
pub(in crate::cli::ros) fn fitted(line: &str, width: usize) -> String {
    // One column to spare: at the last, a terminal wraps into the next row.
    let room = width.saturating_sub(1);
    if room < 3 {
        return String::new();
    }
    let cut = room - 3;
    let mut whole = 0;
    let mut kept = 0;
    let mut full = false;
    let mut fitted = String::with_capacity(line.len());
    let mut characters = line.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\x1b' {
            // A color: escape, `[`, then up to the letter that ends it. It
            // takes no column.
            for code in std::iter::once(character).chain(characters.by_ref()) {
                if !full {
                    fitted.push(code);
                }
                if code.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        let span = character.width().unwrap_or(0);
        whole += span;
        if !full && kept + span <= cut {
            kept += span;
            fitted.push(character);
        } else {
            full = true;
        }
    }
    if whole <= room {
        return line.to_string();
    }
    fitted.push_str("...");
    // What comes after is not to be shown in the color of what was cut off.
    if fitted.contains('\x1b') {
        fitted.push_str("\x1b[0m");
    }
    fitted
}

/// Raw mode, for as long as a question is on the terminal. Questions nest, as
/// a panel asks one: the terminal stays raw until the last of them is done.
pub(in crate::cli::ros) struct RawMode;

/// How many questions keep the terminal raw.
static RAW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl RawMode {
    pub(in crate::cli::ros) fn on() -> std::io::Result<Self> {
        use std::sync::atomic::Ordering;
        enable_raw_mode()?;
        RAW.fetch_add(1, Ordering::SeqCst);
        Ok(RawMode)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering;
        if RAW.fetch_sub(1, Ordering::SeqCst) == 1 {
            let _ = disable_raw_mode();
        }
    }
}

/// The next key pressed; `None` when the terminal is gone, which is also
/// what Ctrl+D says: the end of what it will ever give.
pub(super) fn key() -> Option<KeyEvent> {
    loop {
        match crossterm::event::read() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => {
                return (!end_of_input(&key)).then_some(key);
            }
            Ok(_) => {}
            Err(_) => return None,
        }
    }
}

/// Ctrl+D.
fn end_of_input(key: &KeyEvent) -> bool {
    key.code == KeyCode::Char('d') && key.modifiers.contains(KeyModifiers::CONTROL)
}

/// Enter, when it was typed while the terminal was not yet raw: the
/// terminal then hands it over as a newline, which is Ctrl+J.
pub(super) fn next_line(key: &KeyEvent) -> bool {
    key.code == KeyCode::Char('j') && key.modifiers.contains(KeyModifiers::CONTROL)
}

/// Escape, and any control key other than the one that stands for Enter.
pub(super) fn cancelled(key: &KeyEvent) -> bool {
    key.code == KeyCode::Esc
        || (key.modifiers.contains(KeyModifiers::CONTROL)
            && !matches!(
                key.code,
                KeyCode::Char('j') | KeyCode::Char('m') | KeyCode::Char('d')
            ))
}

/// The choices that contain what was typed, in the order of the list.
pub(super) fn visible(choices: &[&str], filter: &str) -> Vec<usize> {
    let filter = filter.to_lowercase();
    choices
        .iter()
        .enumerate()
        .filter(|(_, choice)| choice.to_lowercase().contains(&filter))
        .map(|(index, _)| index)
        .collect()
}

pub(super) fn previous(shown: &[usize], cursor: usize) -> usize {
    match shown.len() {
        0 => 0,
        len => (cursor + len - 1) % len,
    }
}

pub(super) fn next(shown: &[usize], cursor: usize) -> usize {
    match shown.len() {
        0 => 0,
        len => (cursor + 1) % len,
    }
}

fn numbered_outcome(
    shell: &Shell,
    question: &str,
    choices: &[&str],
    many: bool,
    ticked: &[usize],
) -> Outcome {
    if many {
        Outcome {
            picked: None,
            ticked: numbered_many(shell, question, choices, ticked),
        }
    } else {
        Outcome {
            picked: numbered(shell, question, choices, 0),
            ticked: Vec::new(),
        }
    }
}

/// The numbered list for a process without a terminal.
fn numbered(shell: &Shell, question: &str, choices: &[&str], default: usize) -> Option<usize> {
    shell.human(question);
    for (index, choice) in choices.iter().enumerate() {
        shell.human(format!("  [{index}] {choice}"));
    }
    for _ in 0..5 {
        let Some(answer) = read_line(shell, "") else {
            return Some(default);
        };
        let answer = answer.trim().to_lowercase();
        if answer.is_empty() {
            return Some(default);
        }
        if answer == "q" || answer == "cancel" {
            return None;
        }
        if let Ok(index) = answer.parse::<usize>()
            && index < choices.len()
        {
            return Some(index);
        }
        shell.human("answer with a number of the list, or q to cancel");
    }
    Some(default)
}

/// The numbered list of any number of `choices`, for a process without a
/// terminal: the positions typed, and those of `ticked` when there is none.
fn numbered_many(shell: &Shell, question: &str, choices: &[&str], ticked: &[usize]) -> Vec<usize> {
    shell.human(question);
    for (index, choice) in choices.iter().enumerate() {
        shell.human(format!("  [{index}] {choice}"));
    }
    let Some(answer) = read_line(shell, "") else {
        return ticked.to_vec();
    };
    let answer = answer.trim();
    if answer.is_empty() {
        ticked.to_vec()
    } else {
        numbers(answer, choices.len())
    }
}

/// The positions a typed line names, as digits apart from anything else.
fn numbers(answer: &str, len: usize) -> Vec<usize> {
    answer
        .split(|character: char| !character.is_ascii_digit())
        .filter(|number| !number.is_empty())
        .filter_map(|number| number.parse::<usize>().ok())
        .filter(|index| *index < len)
        .collect()
}

/// A line of text read from standard input, with no terminal to type it on.
fn typed(
    shell: &Shell,
    label: &str,
    default: Option<&str>,
    required: bool,
    rows: &[&str],
) -> Typed {
    let fallback = default.unwrap_or_default().to_string();
    let prompt = match default {
        Some(default) => format!("{label} [default: {default}]: "),
        None if required => format!("{label} (required): "),
        None => format!("{label}: "),
    };
    // With rows, the label stands over them and the prompt comes back under
    // them, where the answer goes.
    if !rows.is_empty() {
        shell.human(prompt.trim_end());
        for row in rows {
            shell.human(format!("  {row}"));
        }
    }
    for _ in 0..5 {
        let Some(answer) = read_line(shell, &prompt) else {
            return Typed::Text(fallback);
        };
        let answer = answer.trim();
        // A row is taken by its words, as typed: a bare number is left to be
        // the answer itself, a port say.
        if let Some(row) = rows.iter().position(|row| is_row(row, answer)) {
            return Typed::Row(row);
        }
        if !answer.is_empty() || !required {
            return Typed::Text(answer.to_string());
        }
    }
    Typed::Text(fallback)
}

/// Whether a typed line is a row of the question: the same words, whatever
/// their case.
fn is_row(row: &str, answer: &str) -> bool {
    row.trim().eq_ignore_ascii_case(answer.trim())
}

/// A line from standard input, with `None` at its end: nobody can answer.
fn read_line(shell: &Shell, prompt: &str) -> Option<String> {
    if std::io::stdin().is_terminal() {
        let mut stdout = std::io::stdout().lock();
        let _ = write!(stdout, "{prompt}");
        let _ = stdout.flush();
    } else if !prompt.is_empty() {
        shell.human(prompt.trim_end());
    }
    let mut line = String::new();
    match std::io::stdin().read_line(&mut line) {
        Ok(0) | Err(_) => {
            shell.note("no terminal to ask on, taking the default");
            None
        }
        Ok(_) => Some(line),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::test_support::text_shell;

    #[test]
    fn typing_narrows_a_list_and_the_arrows_stay_inside_it() {
        let choices = ["talker", "listener", "chassis-controller"];
        assert_eq!(vec![0, 1, 2], visible(&choices, ""));
        assert_eq!(vec![2], visible(&choices, "CONT"));
        assert!(visible(&choices, "zzz").is_empty());

        // The arrows move in the list that is shown, wrapping at both ends.
        assert_eq!(0, previous(&[1], 0));
        assert_eq!(0, next(&[1], 0));
        assert_eq!(1, previous(&[0, 2], 0));
        assert_eq!(1, next(&[0, 2], 0));
        assert_eq!(0, next(&[0, 2], 1));
    }

    #[test]
    fn a_list_shows_the_question_the_choices_and_what_to_do() {
        let (shell, _) = text_shell();
        let view = View {
            filter: String::new(),
            cursor: 1,
            ticked: vec![],
        };
        let lines = view.lines(
            &shell,
            "Stop and reinstall it?",
            &["yes", "no"],
            &[0, 1],
            0..2,
            false,
        );
        assert_eq!(
            [
                "Stop and reinstall it?",
                "   yes",
                " ❯ no",
                "(↑↓ choose · enter select · esc cancel · type to filter)",
            ],
            lines.as_slice()
        );

        // Typing shows the filter and leaves out what does not match.
        let view = View {
            filter: "ye".to_string(),
            cursor: 0,
            ticked: vec![],
        };
        let lines = view.lines(&shell, "Replace it?", &["yes", "no"], &[0], 0..1, false);
        assert_eq!(3, lines.len(), "{lines:?}");
        assert_eq!(
            "/ye   ↑↓ choose · enter select · esc cancel · type to filter",
            lines[2]
        );

        // Ticking names the key for it, and says so when nothing matches.
        let view = View {
            filter: "zz".to_string(),
            cursor: 0,
            ticked: vec![true, false],
        };
        let lines = view.lines(&shell, "Which?", &["yes", "no"], &[], 0..0, true);
        assert_eq!("nothing matches", lines[1]);
        assert!(lines[2].starts_with("/zz   space tick"), "{}", lines[2]);
    }

    #[test]
    fn a_typed_line_with_rows_shows_them_under_the_text() {
        let (shell, _) = text_shell();
        let rows = [
            "all defaults of this package",
            "all defaults, this package and all that follow",
        ];
        // On the text: no row is marked, and the keys say what the arrows do.
        let line = Line {
            typed: "demo".to_string(),
            rest: String::new(),
            offered: false,
            rows: &rows,
            on: None,
            complaint: None,
        };
        let lines = line.lines(&shell, "unit_name", 80);
        assert_eq!(
            [
                "unit_name",
                "> demo",
                "   all defaults of this package",
                "   all defaults, this package and all that follow",
                "(type to answer · ↑↓ the choices · enter done · esc cancel)",
            ],
            lines.as_slice()
        );
        // The cursor goes back up to the text, on the second row of five; on
        // a row it is left after the frame, unseen.
        let drawn: String = lines.iter().map(|line| format!("{line}\r\n")).collect();
        assert_eq!(
            format!("\x1b[1G\x1b[J{drawn}\x1b[4A\x1b[7G"),
            frame_text(0, &lines, 80, Some((1, 6)), "\r\n")
        );
        assert_eq!(
            format!("\x1b[1G\x1b[J{drawn}"),
            frame_text(0, &lines, 80, None, "\r\n")
        );

        // What is left of the default after what is typed stands dim there,
        // and the keys say Tab takes it.
        let line = Line {
            typed: "any".to_string(),
            rest: shell.human_color().dim("mal_c"),
            offered: true,
            rows: &rows,
            on: None,
            complaint: None,
        };
        let lines = line.lines(&shell, "robot_name", 80);
        assert_eq!("> anymal_c", lines[1]);
        assert_eq!(
            "(type to answer · tab the default · ↑↓ the choices · enter done · esc cancel)",
            lines[4]
        );

        // On a row: marked as a list marks its choice, and the text stays.
        let line = Line {
            typed: String::new(),
            rest: String::new(),
            offered: false,
            rows: &rows,
            on: Some(1),
            complaint: None,
        };
        let lines = line.lines(&shell, "param", 80);
        assert_eq!("> ", lines[1]);
        assert_eq!("   all defaults of this package", lines[2]);
        assert_eq!(
            " ❯ all defaults, this package and all that follow",
            lines[3]
        );
        // A row too long for the terminal is cut short like any line.
        assert_eq!(
            [" ❯ all defaults,..."],
            [line.lines(&shell, "param", 20)[3].as_str()]
        );

        // With no rows, the line is as it always was: no keys under it.
        let line = Line {
            typed: String::new(),
            rest: "anymal_c".to_string(),
            offered: true,
            rows: &[],
            on: None,
            complaint: None,
        };
        assert_eq!(
            ["robot_name", "> anymal_c"],
            line.lines(&shell, "robot_name", 80).as_slice()
        );

        // What was wrong with the answer before stands under the label, as a
        // warning is written elsewhere.
        let line = Line {
            typed: "x".to_string(),
            rest: String::new(),
            offered: false,
            rows: &[],
            on: None,
            complaint: Some("'x' is not on or off"),
        };
        assert_eq!(
            ["param", "warning: 'x' is not on or off", "> x"],
            line.lines(&shell, "param", 80).as_slice()
        );
    }

    #[test]
    fn the_rest_of_a_default_stands_after_what_is_typed_of_it() {
        // As a shell suggests a line: what is left of it after its start.
        assert_eq!(Some("anymal_c"), suggested("", Some("anymal_c")));
        assert_eq!(Some("mal_c"), suggested("any", Some("anymal_c")));
        // The whole of it already; nothing where what is typed is not its
        // start, and where there is none.
        assert_eq!(Some(""), suggested("anymal_c", Some("anymal_c")));
        assert_eq!(None, suggested("x", Some("anymal_c")));
        assert_eq!(None, suggested("", None));

        // Taken, the cursor is at the end.
        let mut entered = String::from("any");
        assert_eq!(8, taken(&mut entered, Some("anymal_c")));
        assert_eq!("anymal_c", entered);
        // With no default, the end of what there is.
        assert_eq!(8, taken(&mut entered, None));
    }

    #[test]
    fn a_step_goes_over_a_letter_or_a_word() {
        let text = "demo-nodes_cpp";
        // A letter at a time, to either end of the text and no further.
        assert_eq!((5, 9), (forward(text, 4, false), backward(text, 10, false)));
        assert_eq!(text.len(), forward(text, text.len(), false));
        assert_eq!(0, backward(text, 0, false));
        // A word: to the end of the one `at` is in, else over what is not a
        // word first; and back to the start of it.
        assert_eq!(4, forward(text, 0, true));
        assert_eq!(14, forward(text, 4, true));
        assert_eq!(text.len(), forward(text, 14, true));
        assert_eq!(0, backward(text, 4, true));
        assert_eq!(5, backward(text, 6, true));
        assert_eq!(0, backward(text, 0, true));
        // A character of more than one byte is one letter.
        assert_eq!(
            (3, 0),
            (forward("任何", 0, false), backward("任何", 3, false))
        );
    }

    #[test]
    fn erasing_takes_what_a_key_says_from_around_the_cursor() {
        let erased = |text: &str, cursor: usize, erase| {
            let mut entered = text.to_string();
            let cursor = super::erased(&mut entered, cursor, erase);
            (entered, cursor)
        };
        // The letter before the cursor, and the one at it.
        assert_eq!(("ac".to_string(), 1), erased("abc", 2, Erase::Before));
        assert_eq!(("ab".to_string(), 2), erased("abc", 2, Erase::At));
        // Nothing before the cursor at the start of the text, nor at it at the end.
        assert_eq!(("abc".to_string(), 0), erased("abc", 0, Erase::Before));
        assert_eq!(("ab".to_string(), 2), erased("ab", 2, Erase::At));
        // The word before it, and a separator in front of it with it.
        assert_eq!(
            ("demo-".to_string(), 5),
            erased("demo-nodes", 10, Erase::WordBefore)
        );
        assert_eq!(("".to_string(), 0), erased("demo-", 5, Erase::WordBefore));
        // To either end of the text.
        assert_eq!(("c".to_string(), 0), erased("abc", 2, Erase::ToStart));
        assert_eq!(("ab".to_string(), 2), erased("abc", 2, Erase::ToEnd));
    }

    #[test]
    fn a_row_is_taken_by_its_words_as_typed() {
        let rows = [
            "all defaults of this package",
            "all defaults, this package and all that follow",
        ];
        let taken = |answer: &str| rows.iter().position(|row| is_row(row, answer));
        // Trimmed, and whatever their case.
        assert_eq!(Some(0), taken(" All Defaults of This Package "));
        assert_eq!(
            Some(1),
            taken("all defaults, this package and all that follow")
        );
        // Not by a number, which may be the answer itself, a port say; nor by
        // a part of the words.
        for answer in ["0", "1", "all", "defaults", ""] {
            assert_eq!(None, taken(answer), "{answer}");
        }
    }

    #[test]
    fn a_list_longer_than_the_terminal_says_where_its_page_is() {
        let (shell, _) = text_shell();
        let choices: Vec<&str> = (0..20).map(|_| "choice").collect();
        let view = View {
            filter: String::new(),
            cursor: 4,
            ticked: vec![false; 20],
        };
        let shown = visible(&choices, "");
        // A page of the list, with the one under the cursor in it.
        let lines = view.lines(&shell, "Which?", &choices, &shown, 2..7, true);
        assert_eq!("Which? 3–7 of 20", lines[0]);
        assert_eq!(7, lines.len(), "{lines:?}");
        assert_eq!("[ ] choice", lines[3]);
        assert_eq!(
            "(space tick · ↑↓/pgup/pgdn move · enter confirm · esc cancel · type to filter)",
            lines[lines.len() - 1]
        );
        // A list that fits says nothing of pages, and of arrows when ticking.
        let lines = view.lines(&shell, "Which?", &choices, &shown, 0..20, true);
        assert_eq!("Which?", lines[0]);
        assert!(lines[1].starts_with("[ ] choice"), "{}", lines[1]);
        assert_eq!(
            "(space tick · ↑↓ move · enter confirm · esc cancel · type to filter)",
            lines[lines.len() - 1]
        );
    }

    #[test]
    fn a_long_list_scrolls_to_keep_the_cursor_on_the_terminal() {
        // As many rows as the terminal has: around a 24-row one, 20 choices.
        assert_eq!((20, 26, 3, 40), (rows(24), rows(30), rows(5), rows(100)));

        let mut top = 0;
        assert_eq!(0..20, window(322, 0, 20, &mut top));
        assert_eq!(0..20, window(322, 19, 20, &mut top));
        // Past the last row, the list follows a row at a time, and stays
        // where it is while the cursor is on the page; back at its first row,
        // it scrolls back.
        assert_eq!(1..21, window(322, 20, 20, &mut top));
        assert_eq!(1..21, window(322, 19, 20, &mut top));
        assert_eq!(0..20, window(322, 0, 20, &mut top));
        // The last page is as full as the first.
        assert_eq!(302..322, window(322, 321, 20, &mut top));
        assert_eq!(0..20, window(322, 0, 20, &mut top));
        // Narrowing the list brings back what there is of it, down to nothing.
        assert_eq!(302..322, window(322, 321, 20, &mut top));
        assert_eq!(0..5, window(5, 4, 20, &mut top));
        assert_eq!(0..0, window(0, 0, 20, &mut top));
    }

    #[test]
    fn a_line_is_cut_to_the_terminal_with_its_colors_kept() {
        assert_eq!("abc", fitted("abc", 80));
        // One column to spare, and `...` where the line was cut.
        assert_eq!("abcdefghij...", fitted("abcdefghijklmno", 14));
        // A color takes no column, and what was cut off colors nothing after.
        let colored = format!("\x1b[1m{}\x1b[0m", "abcdefghijklmno");
        assert_eq!(
            format!("\x1b[1m{}\x1b[0m", "abcdefghij..."),
            fitted(&colored, 14)
        );
        // A wide character takes two.
        assert_eq!("日语...", fitted("日语文化", 8));
        // Too narrow to say anything.
        assert_eq!("", fitted("abc", 3));
    }

    #[test]
    fn a_typed_line_shows_the_cursor_with_what_is_around_it() {
        // All of it where it fits, and the cursor after what is typed.
        let all = viewport("any", "mal_c", 3, 77);
        assert_eq!((0..3, 0..5, 5), (all.typed, all.rest, all.column));
        // At the end of a line too long for the row: its end, as a shell shows
        // a long line.
        let end = viewport("abcdefghijklmno", "", 15, 6);
        assert_eq!((9..15, 0..0, 8), (end.typed, end.rest, end.column));
        // With the cursor in the middle of it, as much before it as after.
        let mid = viewport("abcdefghijklmno", "", 8, 6);
        assert_eq!((5..11, 0..0, 5), (mid.typed, mid.rest, mid.column));
        // A suggestion too long for the row is cut at its end; what is typed
        // before the cursor stays.
        let cut = viewport("a", "abcdefghijklmno", 1, 6);
        assert_eq!((0..1, 0..5, 3), (cut.typed, cut.rest, cut.column));
        let both = viewport("abcdefghijklmno", "abcdefghijklmno", 15, 6);
        assert_eq!((12..15, 0..3, 5), (both.typed, both.rest, both.column));
        // A wide character takes two columns or none: the row starts after
        // one the start of the room falls in, and ends before one that does
        // not fit.
        let wide = viewport("底盘控制器", "", 9, 6);
        assert_eq!((6..15, 0..0, 4), (wide.typed, wide.rest, wide.column));
        let wide = viewport("a", "控制", 1, 3);
        assert_eq!((0..1, 0..3, 3), (wide.typed, wide.rest, wide.column));
        // Nothing fits: nothing is shown, and the cursor at the start of it.
        let none = viewport("abc", "", 3, 0);
        assert_eq!((3..3, 0..0, 2), (none.typed, none.rest, none.column));
    }

    #[test]
    fn a_frame_is_drawn_again_from_the_row_its_cursor_is_on() {
        let lines = ["unit_name".to_string(), "> talker".to_string()];
        // The first frame: nothing to go back to, and the cursor where it
        // was put, one row up from after the frame.
        let first = frame_text(0, &lines, 80, Some((1, 8)), "\r\n");
        assert_eq!(
            "\x1b[1G\x1b[Junit_name\r\n> talker\r\n\x1b[1A\x1b[9G",
            first
        );

        // Drawn again with the cursor on the second row: one row up is the
        // first row of the frame. Two would be the line above it, eaten.
        let again = frame_text(1, &lines, 80, Some((1, 9)), "\r\n");
        assert!(again.starts_with("\x1b[1A\x1b[1G\x1b[J"), "{again:?}");

        // After the last row of a list, as many rows up as the frame has.
        let list = ["Which?".to_string(), "yes".to_string(), "no".to_string()];
        let again = frame_text(3, &list, 80, None, "\r\n");
        assert!(again.starts_with("\x1b[3A\x1b[1G\x1b[J"), "{again:?}");

        // Never by zero rows: terminals take that as one.
        for text in [first, again] {
            assert!(!text.contains("\x1b[0A"), "{text:?}");
        }
    }

    #[test]
    fn a_typed_line_names_several_choices_by_their_numbers() {
        assert_eq!(vec![0, 2], numbers("0,2", 3));
        assert_eq!(vec![1], numbers("1 4", 3));
        assert!(numbers("", 3).is_empty());
        assert!(numbers("a,b", 3).is_empty());
    }
}
