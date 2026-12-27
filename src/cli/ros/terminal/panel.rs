//! A panel of settings on the terminal: every setting a row of its own with
//! its value, changed one at a time, and saved together.
//!
//! The arrows move over the rows and typing narrows them, as in a list, with
//! the cursor staying on its row while it is still shown, and what the row
//! under the cursor is about is said under the panel. Enter hands the row to
//! the caller, which asks for it right there: the question is drawn in place
//! of the panel, and the panel in place of the question, with the rows the
//! caller gives back. A row that changed other rows, and not itself, clears
//! what was typed, to show them. Ctrl+S ends the panel as saved, and so does
//! Enter where the caller says so; what was drawn is cleared for what follows.
//! Esc ends it with nothing saved, after asking where a row was changed, and
//! the panel stays on the terminal. Ctrl+C, or a terminal gone, cancels it.

use std::ops::Range;

use crossterm::cursor::Hide;
use crossterm::event::{KeyCode, KeyModifiers};

use unicode_width::UnicodeWidthStr;

use crate::cli::error::CliResult;
use crate::cli::shell::Shell;

use super::prompt::{
    RawMode, Terminal, cancelled, fitted, key, next, next_line, previous, rows as room,
    terminal_size, window,
};

/// How wide the column of names grows at most, whatever the rows.
const WIDEST: usize = 36;

/// One row of a panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::cli::ros) struct Row {
    /// Its name, on the left.
    pub name: String,
    /// What it has, on the right, told as the caller shows it. A heading has
    /// none.
    pub value: String,
    /// Said under the panel while the row is under the cursor.
    pub about: String,
    /// A heading stands over the rows after it, and the cursor passes over it.
    pub heading: bool,
    /// The value is one to write, not what is in place: leaving is asked about.
    pub changed: bool,
}

/// What the caller of a row says of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::cli::ros) enum Done {
    /// The panel is drawn again, with the rows given back.
    Again,
    /// The panel is saved, and ends.
    Saved,
}

/// What Enter does to the row under the cursor, asked for on the terminal the
/// panel is on: whether the panel goes on or is saved, with its rows.
type Change<'a> = dyn FnMut(usize, &mut Terminal) -> CliResult<(Done, Vec<Row>)> + 'a;

/// What a panel on the terminal shows.
struct View<'a> {
    title: &'a str,
    rows: &'a [Row],
    /// The rows on the list in the order it is drawn: with a filter, the rows
    /// that match and no heading.
    lines: Vec<usize>,
    /// Where in `lines` the cursor is.
    position: usize,
    /// The part of `lines` that is on the terminal.
    window: Range<usize>,
    filter: &'a str,
    /// How many rows have a value to write.
    changed: usize,
}

impl View<'_> {
    /// The lines of one frame: the title, a row per line on the terminal,
    /// what the row under the cursor is about, and the keys. The name of a row
    /// ends at the same column in every one of them, as far as the widest.
    fn lines(&self, shell: &Shell) -> Vec<String> {
        let color = shell.human_color();
        let mut title = color.green_bold(self.title);
        let pages = self.lines.len() > self.window.len();
        let mut remarks = Vec::new();
        if self.changed > 0 {
            remarks.push(format!("{} to write", self.changed));
        }
        // With more than a page to show, where in the panel this page is.
        if pages {
            remarks.push(format!(
                "{}–{} of {}",
                self.window.start + 1,
                self.window.end,
                self.lines.len()
            ));
        }
        if !remarks.is_empty() {
            title.push_str(&color.dim(&format!(" · {}", remarks.join(" · "))));
        }

        let width = self
            .rows
            .iter()
            .filter(|row| !row.heading)
            .map(|row| row.name.width())
            .max()
            .unwrap_or(0)
            .min(WIDEST);
        let mut lines = vec![title];
        for at in self.window.clone() {
            let row = &self.rows[self.lines[at]];
            if row.heading {
                lines.push(row.name.clone());
                continue;
            }
            let here = at == self.position;
            // As a list marks its choice: the row under the cursor says so. A
            // name longer than the column is cut short, as a line is.
            let left = format!(
                "{}{:<width$}  ",
                if here { " ❯ " } else { "   " },
                fitted(&row.name, WIDEST + 1)
            );
            lines.push(format!(
                "{}{}",
                if here { color.cyan_bold(&left) } else { left },
                row.value
            ));
        }
        if self.window.is_empty() {
            lines.push(color.dim("nothing matches"));
        }
        let about = self
            .window
            .contains(&self.position)
            .then(|| &self.rows[self.lines[self.position]])
            .map_or(String::new(), |row| {
                if row.about.is_empty() {
                    String::new()
                } else {
                    color.dim(&row.about)
                }
            });
        lines.push(about);
        lines.push(color.dim(&hint(pages, self.filter)));
        lines
    }
}

/// The rows that match `filter`, in the order of the panel, and no heading.
fn shown(rows: &[Row], filter: &str) -> Vec<usize> {
    let filter = filter.to_lowercase();
    rows.iter()
        .enumerate()
        .filter(|(_, row)| !row.heading && row.name.to_lowercase().contains(&filter))
        .map(|(index, _)| index)
        .collect()
}

/// What the keys of a panel do, short enough for the last row of a terminal.
fn hint(pages: bool, filter: &str) -> String {
    let arrows = if pages { "↑↓/pgup/pgdn" } else { "↑↓" };
    let keys = format!("{arrows} move · enter change · ctrl+s save · esc leave");
    if filter.is_empty() {
        format!("({keys} · type to filter)")
    } else {
        format!("/{filter}   {keys}")
    }
}

impl Terminal {
    /// The panel with `title` and `rows`, until it is saved or left: whether
    /// it was saved, or `None` when it was cancelled, by Ctrl+C or by a
    /// terminal gone. Enter hands the row under the cursor to `on_enter`, with
    /// this terminal to ask for it on, and the panel goes on with the rows it
    /// gives back.
    pub(in crate::cli::ros) fn panel(
        &mut self,
        shell: &Shell,
        title: &str,
        mut rows: Vec<Row>,
        on_enter: &mut Change<'_>,
    ) -> CliResult<Option<bool>> {
        let mut cursor = self.without_cursor();
        let mut filter = String::new();
        // The row under the cursor, by its place among the rows: it stays
        // there while what is typed still shows it.
        let mut on_row: Option<usize> = None;
        // The first line on the terminal; it follows the cursor when the
        // panel is longer than the terminal.
        let mut top = 0;
        // Left by Esc: drawn once more, and the panel stays as it was.
        let mut leaving = false;
        // Held to the end, `_raw` keeps the terminal raw while the panel is on.
        let Ok(_raw) = RawMode::on() else {
            return Ok(None);
        };
        loop {
            let (width, height) = terminal_size();
            let shown = shown(&rows, &filter);
            // Where among the rows shown the cursor is: on the row it was on
            // where that is still shown, else on the first.
            let on = on_row
                .and_then(|row| shown.iter().position(|line| *line == row))
                .unwrap_or(0);
            on_row = shown.get(on).copied();
            let lines: Vec<usize> = if filter.is_empty() {
                (0..rows.len()).collect()
            } else {
                shown.clone()
            };
            let position = lines
                .iter()
                .position(|line| Some(*line) == on_row)
                .unwrap_or(0);
            let window = window(lines.len(), position, room(height), &mut top);
            let view = View {
                title,
                rows: &rows,
                lines,
                position,
                window: window.clone(),
                filter: &filter,
                changed: rows.iter().filter(|row| row.changed).count(),
            };
            if self.show(&view.lines(shell), width).is_err() {
                return Ok(None);
            }
            if leaving {
                return Ok(Some(false));
            }
            let Some(key) = key() else {
                return Ok(None);
            };
            let last = shown.len().saturating_sub(1);
            // A page at a time: as many rows as the terminal shows.
            let page = window.len().max(1);
            let row_at = |position: usize| shown.get(position).copied();
            match key.code {
                KeyCode::Up => on_row = row_at(previous(&shown, on)),
                KeyCode::Down => on_row = row_at(next(&shown, on)),
                KeyCode::PageUp => on_row = row_at(on.saturating_sub(page).min(last)),
                KeyCode::PageDown => on_row = row_at((on + page).min(last)),
                KeyCode::Home => on_row = row_at(0),
                KeyCode::End => on_row = row_at(last),
                _ if key.code == KeyCode::Enter || next_line(&key) => {
                    let Some(index) = on_row else {
                        continue;
                    };
                    let was_changed = view.changed;
                    let (done, fresh) = on_enter(index, self)?;
                    rows = fresh;
                    // The question showed the cursor again.
                    cursor.set(Hide);
                    if done == Done::Saved {
                        let _ = self.show(&[], width);
                        return Ok(Some(true));
                    }
                    // A row that changed other rows, and not itself, clears
                    // what was typed: to show them, the cursor staying on it.
                    let changed = rows.iter().filter(|row| row.changed).count();
                    if !filter.is_empty() && changed != was_changed && !rows[index].changed {
                        filter.clear();
                    }
                }
                // Before `cancelled`, which takes any control key for leaving.
                KeyCode::Char('s') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    let _ = self.show(&[], width);
                    return Ok(Some(true));
                }
                KeyCode::Backspace => {
                    filter.pop();
                }
                KeyCode::Esc => {
                    let changed = view.changed;
                    if changed == 0 {
                        leaving = true;
                        continue;
                    }
                    let asked = format!(
                        "Leave without writing {changed} {}?",
                        if changed == 1 { "row" } else { "rows" }
                    );
                    // Esc on the question is no: back to the panel.
                    if let Ok(Some(0)) = self.pick(shell, &asked, &["yes", "no"], 1) {
                        leaving = true;
                    }
                    cursor.set(Hide);
                }
                _ if cancelled(&key) => return Ok(None),
                KeyCode::Char(character) if !character.is_control() => {
                    filter.push(character);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::test_support::text_shell;

    fn row(name: &str, value: &str, about: &str, changed: bool) -> Row {
        Row {
            name: name.to_string(),
            value: value.to_string(),
            about: about.to_string(),
            heading: false,
            changed,
        }
    }

    fn view<'a>(
        rows: &'a [Row],
        lines: Vec<usize>,
        position: usize,
        window: Range<usize>,
    ) -> View<'a> {
        View {
            title: "rbm set",
            rows,
            lines,
            position,
            window,
            filter: "",
            changed: rows.iter().filter(|row| row.changed).count(),
        }
    }

    #[test]
    fn a_panel_shows_every_row_at_its_value_and_the_row_under_the_cursor() {
        let (shell, _) = text_shell();
        let rows = vec![
            Row {
                name: "ROS 2".to_string(),
                value: String::new(),
                about: String::new(),
                heading: true,
                changed: false,
            },
            row("ROS_DOMAIN_ID", "42", "the network ROS talks in", false),
            row("ROS_LOCALHOST_ONLY", "1", "this machine only", true),
            row("save", "", "write the rows that changed", false),
        ];
        // Names end at the widest of them, two columns apart from the values;
        // the cursor marks its row, as a list does, and says what it is about.
        let lines = view(&rows, vec![0, 1, 2, 3], 1, 0..4).lines(&shell);
        assert_eq!(
            [
                "rbm set · 1 to write",
                "ROS 2",
                " ❯ ROS_DOMAIN_ID       42",
                "   ROS_LOCALHOST_ONLY  1",
                "   save                ",
                "the network ROS talks in",
                "(↑↓ move · enter change · ctrl+s save · esc leave · type to filter)",
            ],
            lines.as_slice()
        );
        // Under a heading with nothing to say, and a row with nothing either.
        assert_eq!("", view(&rows, vec![0, 1, 2, 3], 0, 0..4).lines(&shell)[5]);

        // A page of a longer panel says where it is.
        let lines = view(&rows, vec![0, 1, 2, 3], 3, 2..4).lines(&shell);
        assert_eq!("rbm set · 1 to write · 3–4 of 4", lines[0]);
        assert_eq!(
            ["   ROS_LOCALHOST_ONLY  1", " ❯ save                "],
            lines[1..3]
        );
        // The row under the cursor is the last one of the page.
        assert_eq!("write the rows that changed", lines[3]);
        assert_eq!(
            "(↑↓/pgup/pgdn move · enter change · ctrl+s save · esc leave · type to filter)",
            lines[lines.len() - 1]
        );

        // Typing says what was typed in place of the invitation to.
        let mut typed = view(&rows, vec![2], 0, 0..1);
        typed.filter = "loc";
        let lines = typed.lines(&shell);
        assert_eq!(" ❯ ROS_LOCALHOST_ONLY  1", lines[1]);
        assert_eq!("this machine only", lines[2]);
        assert_eq!(
            "/loc   ↑↓ move · enter change · ctrl+s save · esc leave",
            lines[3]
        );

        // Nothing that matches is said so.
        let mut none = view(&rows, vec![], 0, 0..0);
        none.filter = "zz";
        assert_eq!(
            [
                "rbm set · 1 to write",
                "nothing matches",
                "",
                "/zz   ↑↓ move · enter change · ctrl+s save · esc leave"
            ],
            none.lines(&shell).as_slice()
        );
    }

    #[test]
    fn a_name_grows_its_column_as_far_as_the_widest_only() {
        let (shell, _) = text_shell();
        let long = "x".repeat(50);
        let rows = vec![row(&long, "1", "", false), row("a", "2", "", false)];
        // 36 columns, the widest allowed, cut short with `...` as a line is,
        // and two apart.
        let lines = view(&rows, vec![0, 1], 0, 0..2).lines(&shell);
        assert_eq!(format!(" ❯ {}...  1", "x".repeat(33)), lines[1]);
        assert_eq!(format!("   a{}  2", " ".repeat(35)), lines[2]);
    }

    #[test]
    fn typing_leaves_out_the_headings_and_what_does_not_match() {
        let heading = Row {
            name: "ROS 2".to_string(),
            value: String::new(),
            about: String::new(),
            heading: true,
            changed: false,
        };
        let rows = vec![
            heading,
            row("ROS_DOMAIN_ID", "42", "", false),
            row("ROS_LOCALHOST_ONLY", "1", "", false),
            row("save", "", "", false),
        ];
        assert_eq!(vec![1, 2, 3], shown(&rows, ""));
        // Whatever the case; never a heading, whatever it says.
        assert_eq!(vec![2], shown(&rows, "LOCAL"));
        assert_eq!(vec![1, 2], shown(&rows, "ros"));
        assert!(shown(&rows, "zz").is_empty());
        assert!(shown(&rows, "2").is_empty());
    }
}
