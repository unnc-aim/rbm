//! Asking the user a question.
//!
//! On a terminal, a question is a list to choose from with the arrow keys, and
//! typing narrows the list. Without one, the same list is numbered and the
//! answer is read from standard input. Either way, `--force` answers yes to
//! every yes/no question without asking, and a dry run, or a process nobody
//! can answer, takes the default, so the same command works unattended.

use std::io::{IsTerminal, Write};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal::ClearType;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use crossterm::{cursor, execute, terminal::Clear};

use crate::cli::shell::Shell;

/// How many choices a list shows at once; typing narrows the rest.
const SHOWN: usize = 12;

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

    /// A yes/no question. `--force` answers yes; a dry run, nobody there to
    /// answer, or cancelling, gives `default_yes`.
    pub fn yes_no(&self, question: &str, default_yes: bool) -> bool {
        if self.force {
            return true;
        }
        if self.dry_run {
            return default_yes;
        }
        select(
            self.shell,
            question,
            &["yes", "no"],
            usize::from(!default_yes),
        )
        .map_or(default_yes, |index| index == 0)
    }
}

/// One of `choices`, or `None` when the question was cancelled.
pub fn select(shell: &Shell, question: &str, choices: &[&str], default: usize) -> Option<usize> {
    match Terminal::open() {
        Some(mut terminal) => {
            terminal
                .list(shell, question, choices, false, default)
                .picked
        }
        None => numbered(shell, question, choices, default),
    }
}

/// Any number of `choices`, as their positions.
pub fn select_many(shell: &Shell, question: &str, choices: &[&str]) -> Vec<usize> {
    match Terminal::open() {
        Some(mut terminal) => terminal.list(shell, question, choices, true, 0).ticked,
        None => numbered_many(shell, question, choices),
    }
}

/// A line of text: `default` when nothing is typed.
pub fn text(shell: &Shell, label: &str, default: Option<&str>, required: bool) -> String {
    match Terminal::open() {
        Some(mut terminal) => terminal.type_line(shell, label, default, required),
        None => typed(shell, label, default, required),
    }
}

/// What came out of a list on the terminal.
struct Outcome {
    /// The one chosen, when a single one was asked for.
    picked: Option<usize>,
    /// The ones ticked, when any number was allowed.
    ticked: Vec<usize>,
}

/// The controlling terminal, on which a question is drawn and answered.
struct Terminal {
    file: std::fs::File,
    drawn: usize,
}

impl Terminal {
    /// There is none when the process has no terminal to show anything on.
    fn open() -> Option<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .ok()?;
        Some(Terminal { file, drawn: 0 })
    }

    /// A list to choose one of, or with `many` to tick any number of. The
    /// cursor starts on `default`.
    fn list(
        &mut self,
        shell: &Shell,
        question: &str,
        choices: &[&str],
        many: bool,
        default: usize,
    ) -> Outcome {
        let outcome = RawMode::on()
            .ok()
            .and_then(|raw| {
                self.choose(shell, question, choices, many, default, &raw)
                    .ok()
            })
            .flatten()
            .unwrap_or_else(|| numbered_outcome(shell, question, choices, many));
        let answer = if many {
            let ticked: Vec<&str> = outcome.ticked.iter().map(|index| choices[*index]).collect();
            if ticked.is_empty() {
                "nothing".to_string()
            } else {
                ticked.join(", ")
            }
        } else {
            outcome.picked.map_or_else(
                || "cancelled".to_string(),
                |index| choices[index].to_string(),
            )
        };
        self.finish(shell, question, answer);
        outcome
    }

    /// The keys of one question, while `raw` keeps the terminal raw: `None`
    /// when it was cancelled.
    fn choose(
        &mut self,
        shell: &Shell,
        question: &str,
        choices: &[&str],
        many: bool,
        default: usize,
        raw: &RawMode,
    ) -> std::io::Result<Option<Outcome>> {
        let _ = raw;
        let mut filter = String::new();
        let mut cursor = default;
        let mut ticked = vec![false; choices.len()];
        loop {
            let shown = visible(choices, &filter);
            let view = View {
                filter: filter.clone(),
                cursor,
                ticked: ticked.clone(),
            };
            self.show(&view.lines(shell, question, choices, &shown, many))?;
            let Some(key) = key() else {
                return Ok(None);
            };
            match key.code {
                KeyCode::Up => cursor = previous(&shown, cursor),
                KeyCode::Down => cursor = next(&shown, cursor),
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

    /// A line of text typed on the terminal.
    fn type_line(
        &mut self,
        shell: &Shell,
        label: &str,
        default: Option<&str>,
        required: bool,
    ) -> String {
        let entered = match RawMode::on() {
            Ok(raw) => self
                .keys_of_line(shell, label, required, &raw)
                .ok()
                .flatten()
                // Enter on nothing, or a cancelled question: the default.
                .filter(|entered| !entered.is_empty())
                .or_else(|| default.map(str::to_string))
                .unwrap_or_default(),
            Err(_) => typed(shell, label, default, required),
        };
        self.finish(shell, label, entered.clone());
        entered
    }

    /// The keys of one typed line, while `raw` keeps the terminal raw.
    fn keys_of_line(
        &mut self,
        shell: &Shell,
        label: &str,
        required: bool,
        raw: &RawMode,
    ) -> std::io::Result<Option<String>> {
        let _ = raw;
        let mut entered = String::new();
        loop {
            let mut lines = vec![
                shell.human_color().green_bold(label),
                format!("> {entered}"),
            ];
            if required && entered.is_empty() {
                lines.push(shell.human_color().dim("required"));
            }
            self.show(&lines)?;
            let Some(key) = key() else {
                return Ok(None);
            };
            match key.code {
                _ if (key.code == KeyCode::Enter || next_line(&key))
                    && (!entered.trim().is_empty() || !required) =>
                {
                    return Ok(Some(entered.trim().to_string()));
                }
                KeyCode::Backspace => {
                    entered.pop();
                }
                _ if cancelled(&key) => return Ok(None),
                KeyCode::Char(character) if !character.is_control() => entered.push(character),
                _ => {}
            }
        }
    }

    /// Replace what was drawn with these lines.
    fn show(&mut self, lines: &[String]) -> std::io::Result<()> {
        if self.drawn > 0 {
            execute!(self.file, cursor::MoveUp(self.drawn as u16))?;
        }
        execute!(self.file, Clear(ClearType::FromCursorDown))?;
        for line in lines {
            self.file.write_all(line.as_bytes())?;
            self.file.write_all(b"\n")?;
        }
        self.drawn = lines.len();
        self.file.flush()
    }

    /// Leave the question and its answer on the terminal, as a transcript.
    fn finish(&mut self, shell: &Shell, question: &str, answer: String) {
        let lines = vec![format!(
            "{} {}",
            shell.human_color().green_bold(question),
            answer
        )];
        if self.show(&lines).is_ok() {
            self.drawn = 0;
        }
    }
}

/// What a list on the terminal shows.
struct View {
    filter: String,
    cursor: usize,
    ticked: Vec<bool>,
}

impl View {
    fn lines(
        &self,
        shell: &Shell,
        question: &str,
        choices: &[&str],
        shown: &[usize],
        many: bool,
    ) -> Vec<String> {
        let color = shell.human_color();
        let mut lines = vec![color.green_bold(question)];
        for (position, index) in shown.iter().enumerate().take(SHOWN) {
            let here = position == self.cursor;
            let marker = if many {
                if self.ticked[*index] { "[x]" } else { "[ ]" }
            } else if here {
                " ❯"
            } else {
                "  "
            };
            let line = format!("{marker} {}", choices[*index]);
            lines.push(if here { color.cyan_bold(&line) } else { line });
        }
        if shown.len() > SHOWN {
            lines.push(color.dim(&format!(
                "… and {} more; type to narrow the list down",
                shown.len() - SHOWN
            )));
        }
        if shown.is_empty() {
            lines.push(color.dim("nothing matches"));
        }
        let keys = if many {
            "space to tick, enter to confirm, esc to cancel"
        } else {
            "arrows to choose, enter to select, esc to cancel"
        };
        let hint = format!("{keys}; type to filter");
        if self.filter.is_empty() {
            lines.push(color.dim(&format!("({hint})")));
        } else {
            lines.push(color.dim(&format!("/{}   {hint}", self.filter)));
        }
        lines
    }
}

/// Raw mode, for as long as a question is on the terminal.
struct RawMode;

impl RawMode {
    fn on() -> std::io::Result<Self> {
        enable_raw_mode()?;
        Ok(RawMode)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
    }
}

/// The next key pressed; `None` when the terminal is gone, which is also
/// what Ctrl+D says: the end of what it will ever give.
fn key() -> Option<KeyEvent> {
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
fn next_line(key: &KeyEvent) -> bool {
    key.code == KeyCode::Char('j') && key.modifiers.contains(KeyModifiers::CONTROL)
}

/// Escape, and any control key other than the one that stands for Enter.
fn cancelled(key: &KeyEvent) -> bool {
    key.code == KeyCode::Esc
        || (key.modifiers.contains(KeyModifiers::CONTROL)
            && !matches!(
                key.code,
                KeyCode::Char('j') | KeyCode::Char('m') | KeyCode::Char('d')
            ))
}

/// The choices that contain what was typed, in the order of the list.
fn visible(choices: &[&str], filter: &str) -> Vec<usize> {
    let filter = filter.to_lowercase();
    choices
        .iter()
        .enumerate()
        .filter(|(_, choice)| choice.to_lowercase().contains(&filter))
        .map(|(index, _)| index)
        .collect()
}

fn previous(shown: &[usize], cursor: usize) -> usize {
    match shown.len() {
        0 => 0,
        len => (cursor + len - 1) % len,
    }
}

fn next(shown: &[usize], cursor: usize) -> usize {
    match shown.len() {
        0 => 0,
        len => (cursor + 1) % len,
    }
}

fn numbered_outcome(shell: &Shell, question: &str, choices: &[&str], many: bool) -> Outcome {
    if many {
        Outcome {
            picked: None,
            ticked: numbered_many(shell, question, choices),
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

fn numbered_many(shell: &Shell, question: &str, choices: &[&str]) -> Vec<usize> {
    shell.human(question);
    for (index, choice) in choices.iter().enumerate() {
        shell.human(format!("  [{index}] {choice}"));
    }
    let Some(answer) = read_line(shell, "") else {
        return Vec::new();
    };
    numbers(&answer, choices.len())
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

fn typed(shell: &Shell, label: &str, default: Option<&str>, required: bool) -> String {
    let fallback = default.unwrap_or_default().to_string();
    let prompt = match default {
        Some(default) => format!("{label} [default: {default}]: "),
        None if required => format!("{label} (required): "),
        None => format!("{label}: "),
    };
    for _ in 0..5 {
        let Some(answer) = read_line(shell, &prompt) else {
            return fallback;
        };
        let answer = answer.trim();
        if !answer.is_empty() || !required {
            return answer.to_string();
        }
    }
    fallback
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
            false,
        );
        assert_eq!(
            [
                "Stop and reinstall it?",
                "   yes",
                " ❯ no",
                "(arrows to choose, enter to select, esc to cancel; type to filter)",
            ],
            lines.as_slice()
        );

        // Typing shows the filter and leaves out what does not match.
        let view = View {
            filter: "ye".to_string(),
            cursor: 0,
            ticked: vec![],
        };
        let lines = view.lines(&shell, "Replace it?", &["yes", "no"], &[0], false);
        assert_eq!(3, lines.len(), "{lines:?}");
        assert_eq!(
            "/ye   arrows to choose, enter to select, esc to cancel; type to filter",
            lines[2]
        );

        // Ticking names the key for it, and says so when nothing matches.
        let view = View {
            filter: "zz".to_string(),
            cursor: 0,
            ticked: vec![true, false],
        };
        let lines = view.lines(&shell, "Which?", &["yes", "no"], &[], true);
        assert_eq!("nothing matches", lines[1]);
        assert!(lines[2].starts_with("/zz   space to tick"), "{}", lines[2]);
    }

    #[test]
    fn a_long_list_is_cut_and_says_so() {
        let (shell, _) = text_shell();
        let choices: Vec<&str> = (0..20).map(|_| "choice").collect();
        let choices = choices.to_vec();
        let view = View {
            filter: String::new(),
            cursor: 0,
            ticked: vec![false; choices.len()],
        };
        let shown = visible(&choices, "");
        let lines = view.lines(&shell, "Which?", &choices, &shown, true);
        assert_eq!(SHOWN + 3, lines.len());
        assert_eq!(
            "… and 8 more; type to narrow the list down",
            lines[SHOWN + 1]
        );
    }

    #[test]
    fn a_typed_line_names_several_choices_by_their_numbers() {
        assert_eq!(vec![0, 2], numbers("0,2", 3));
        assert_eq!(vec![1], numbers("1 4", 3));
        assert!(numbers("", 3).is_empty());
        assert!(numbers("a,b", 3).is_empty());
    }
}
