//! The screen of [`super`]: what the services wrote, one line each with its
//! time and its service, kept to scroll back through.
//!
//! The lines are kept in a bounded buffer, the oldest dropped, and the screen
//! is a window of rows over those that pass a filter. At the end of the
//! window the last lines are shown and new ones arrive into them; scrolled
//! back, the window stands still and counts what came since, until End
//! follows again. A line is `<time> <service> <message>`: the time dim, the
//! service bold in a color of its own, the message colored by its priority
//! where the source knows it. All of this is logic without a terminal: the
//! frame is lines of text, which [`super`] draws.

use std::collections::VecDeque;

use anstyle::{AnsiColor, Effects, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::cli::style::{ERROR, WARN};

/// How many lines are kept at most, the oldest dropped.
const KEPT: usize = 10_000;

/// One color per service, by its place among them, around again past the
/// last: colors of a terminal that stay apart from each other on a dark one
/// and on a light one, red left to the errors.
const COLORS: usize = 8;
const PALETTE: [Style; COLORS] = [
    bold(AnsiColor::Cyan),
    bold(AnsiColor::Yellow),
    bold(AnsiColor::Magenta),
    bold(AnsiColor::Green),
    bold(AnsiColor::BrightBlue),
    bold(AnsiColor::BrightCyan),
    bold(AnsiColor::BrightMagenta),
    bold(AnsiColor::BrightGreen),
];

/// The time of a line.
const TIME: Style = Style::new().effects(Effects::DIMMED);

/// What the keys do while the screen follows, short enough for the last row
/// of a terminal; while it stands still, the remark before them says how to
/// follow again, and only the way out is named beside it.
pub(super) const KEYS: &str = "q quit · / filter · w wrap · ↑↓ pgup pgdn scroll";
pub(super) const KEYS_PAUSED: &str = "q quit";

const fn bold(color: AnsiColor) -> Style {
    color.on_default().effects(Effects::BOLD)
}

/// The priority of a line, where its source knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Priority {
    /// `err` or worse in the journal.
    Error,
    /// `warning` in the journal.
    Warning,
    /// Anything else, or a source that knows no priority.
    #[default]
    Plain,
}

/// One line of a log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Line {
    /// `HH:MM:SS` of the line, local time, as it is shown.
    pub time: String,
    /// The service, without its suffix.
    pub service: String,
    /// The priority, where the source knows it.
    pub priority: Priority,
    /// What the service wrote, without its control sequences.
    pub message: String,
}

impl Line {
    /// The line as it is read, without its colors.
    pub fn text(&self) -> String {
        format!("{} {} {}", self.time, self.service, self.message)
    }

    /// How many columns the line takes, as it is read.
    fn width(&self) -> usize {
        self.time.width() + 1 + self.service.width() + 1 + self.message.width()
    }
}

/// The keys that move through the lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Move {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

/// A row of the terminal: a line, or the part of one that wraps onto it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Row<'a> {
    pub line: &'a Line,
    /// Which row of a wrapped line it is, from zero.
    pub part: usize,
}

/// A service with the color it is shown in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Service {
    pub name: String,
    /// Its place in the palette.
    pub color: usize,
}

/// What the status line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status<'a> {
    /// A filter is being typed.
    Filtering { typed: &'a str },
    /// The keys and the services, following or paused with a count of what
    /// came in since.
    Showing {
        following: bool,
        missed: usize,
        filter: &'a str,
        services: &'a [Service],
    },
}

/// What a screen of lines shows on a terminal of a size.
#[derive(Debug)]
pub(super) struct Screen {
    /// The lines kept, in the order they came.
    lines: VecDeque<Line>,
    /// The place of the first line kept among all that came.
    first: usize,
    /// The filter in force, in small letters; an empty one shows everything.
    filter: String,
    /// The places of the lines that pass the filter.
    passing: Vec<usize>,
    /// Which of them is the first on the terminal.
    top: usize,
    /// How many lines came in while the screen stood still.
    missed: usize,
    /// Whether a long line is wrapped over several rows.
    wrap: bool,
    /// The columns and the rows of the terminal.
    width: usize,
    height: usize,
    /// The filter being typed, and where in it the next letter goes.
    typing: Option<(String, usize)>,
    /// The services with their colors, in the order they were named.
    services: Vec<Service>,
}

impl Screen {
    /// A screen with the services named, in the order they are shown: each
    /// takes a color of its own, the same from one run to the next.
    pub(super) fn new(services: &[String]) -> Self {
        Self {
            lines: VecDeque::new(),
            first: 0,
            filter: String::new(),
            passing: Vec::new(),
            top: 0,
            missed: 0,
            wrap: true,
            width: 80,
            height: 24,
            typing: None,
            services: services
                .iter()
                .enumerate()
                .map(|(at, name)| Service {
                    name: name.clone(),
                    color: at % COLORS,
                })
                .collect(),
        }
    }

    /// The screen on a terminal `width` columns by `height` rows: at the end
    /// it stays there, and scrolled back the first line stays the first.
    pub(super) fn resize(&mut self, width: usize, height: usize) {
        let following = self.at_end();
        self.width = width.max(1);
        self.height = height.max(1);
        self.settled(following);
    }

    /// A line came in: at the end it is shown, and scrolled back it is counted.
    pub(super) fn push(&mut self, line: Line) {
        let following = self.at_end();
        let at = self.first + self.lines.len();
        let passes = self.passes(&line);
        self.lines.push_back(line);
        if passes {
            self.passing.push(at);
        }
        if self.lines.len() > KEPT {
            self.drop_oldest();
        }
        if passes && !following {
            self.missed += 1;
        }
        self.settled(following);
    }

    /// The lines that pass `filter`, whatever their case, over the whole line
    /// as it is read. The first line on the terminal stays the first where it
    /// still passes; at the end, the end is kept.
    pub(super) fn set_filter(&mut self, filter: &str) {
        let following = self.at_end();
        let first = self.passing.get(self.top).copied();
        self.filter = filter.trim().to_lowercase();
        self.passing = (self.first..self.first + self.lines.len())
            .filter(|at| self.passes(self.line(*at)))
            .collect();
        self.top = match first {
            Some(first) => self.passing.partition_point(|at| *at < first),
            None => self.passing.len(),
        };
        self.settled(following);
    }

    /// Where a key moves the window. Any move but to the end pauses
    /// following; End, or a page that lands on the end, follows again.
    pub(super) fn moved(&mut self, move_: Move) {
        let last = self.last_top();
        self.top = match move_ {
            Move::Home => 0,
            Move::End => last,
            Move::Up => self.top.saturating_sub(1),
            Move::Down => (self.top + 1).min(last),
            Move::PageUp => self.page_back(),
            Move::PageDown => self.page_forward().min(last),
        };
        self.settled(self.at_end());
    }

    /// Whether long lines wrap over several rows: on by default, and `w`
    /// turns it over.
    pub(super) fn toggle_wrap(&mut self) {
        let following = self.at_end();
        self.wrap = !self.wrap;
        self.settled(following);
    }

    /// Start typing a filter: Enter takes what is typed, and Esc leaves the
    /// one in force.
    pub(super) fn ask_filter(&mut self) {
        self.typing = Some((String::new(), 0));
    }

    /// A letter of the filter, at the end of what is typed.
    pub(super) fn type_filter(&mut self, character: char) {
        let (typed, at) = self.typing.get_or_insert_with(|| (String::new(), 0));
        typed.insert(*at, character);
        *at += character.len_utf8();
    }

    /// The last letter of what is typed.
    pub(super) fn erase_filter(&mut self) {
        if let Some((typed, at)) = &mut self.typing {
            let before = typed[..*at].chars().next_back().map_or(0, char::len_utf8);
            typed.replace_range(*at - before..*at, "");
            *at -= before;
        }
    }

    /// Enter on what is typed: it stands as the filter, and nothing typed
    /// shows everything.
    pub(super) fn take_filter(&mut self) {
        if let Some((typed, _)) = self.typing.take() {
            self.set_filter(&typed);
        }
    }

    /// Esc on what is typed: what was in force stands, and where nothing was
    /// typed, there is no filter any more.
    pub(super) fn drop_filter(&mut self) {
        let empty = self
            .typing
            .as_ref()
            .is_some_and(|(typed, _)| typed.is_empty());
        self.typing = None;
        if empty {
            self.set_filter("");
        }
    }

    /// Whether a filter is being typed.
    pub(super) fn is_typing(&self) -> bool {
        self.typing.is_some()
    }

    /// The rows on the terminal, from the first one shown: a line that wraps
    /// takes a row each, the last cut where the terminal ends.
    pub(super) fn rows(&self) -> Vec<Row<'_>> {
        let mut rows = Vec::new();
        for at in &self.passing[self.top.min(self.passing.len())..] {
            let line = self.line(*at);
            for part in 0..self.rows_of(line) {
                if rows.len() == self.room() {
                    return rows;
                }
                rows.push(Row { line, part });
            }
        }
        rows
    }

    /// What the status line says.
    pub(super) fn status(&self) -> Status<'_> {
        match &self.typing {
            Some((typed, _)) => Status::Filtering { typed },
            None => Status::Showing {
                following: self.at_end(),
                missed: self.missed,
                filter: &self.filter,
                services: &self.services,
            },
        }
    }

    /// What the terminal shows, a line per row: the lines, blank rows, and
    /// the status line last. A row is cut to the width, and with `colored`
    /// each part of a line is in its color.
    pub(super) fn frame(&self, colored: bool) -> Vec<String> {
        let mut frame: Vec<String> = self
            .rows()
            .iter()
            .map(|row| self.text_of(row, colored))
            .collect();
        if frame.is_empty() && self.room() > 0 {
            let said = if self.filter.is_empty() {
                "nothing written yet"
            } else {
                "nothing matches"
            };
            frame.push(paint(said, Some(TIME), colored));
        }
        frame.resize(self.room(), String::new());
        frame.push(self.status_line(colored));
        frame
    }

    /// The rows the terminal has for lines: what is left of its height after
    /// the status line.
    fn room(&self) -> usize {
        self.height.saturating_sub(1)
    }

    fn line(&self, at: usize) -> &Line {
        &self.lines[at - self.first]
    }

    fn passes(&self, line: &Line) -> bool {
        self.filter.is_empty() || line.text().to_lowercase().contains(&self.filter)
    }

    /// The rows one line takes: one where it fits or wrapping is off, else as
    /// many as its width needs.
    fn rows_of(&self, line: &Line) -> usize {
        if self.wrap {
            line.width().div_ceil(self.width).max(1)
        } else {
            1
        }
    }

    /// The first line of the last page: the page is as full as the terminal.
    fn last_top(&self) -> usize {
        let mut used = 0;
        let mut top = self.passing.len();
        while top > 0 {
            let span = self.rows_of(self.line(self.passing[top - 1]));
            if used > 0 && used + span > self.room() {
                break;
            }
            used += span;
            top -= 1;
        }
        top
    }

    /// The window shows the last line there is: new lines come into it.
    fn at_end(&self) -> bool {
        self.top >= self.last_top()
    }

    /// The page before this one: as many lines back as fit in the room, and
    /// one at least.
    fn page_back(&self) -> usize {
        let mut used = 0;
        let mut top = self.top;
        while top > 0 {
            let span = self.rows_of(self.line(self.passing[top - 1]));
            if used > 0 && used + span > self.room() {
                break;
            }
            used += span;
            top -= 1;
        }
        top
    }

    /// The page after this one: the first line past as many as fit in the
    /// room, and one at least.
    fn page_forward(&self) -> usize {
        let mut used = 0;
        let mut top = self.top;
        while top < self.passing.len() {
            let span = self.rows_of(self.line(self.passing[top]));
            if used > 0 && used + span > self.room() {
                break;
            }
            used += span;
            top += 1;
        }
        top
    }

    /// The oldest line is gone: what referred to it moves up by one.
    fn drop_oldest(&mut self) {
        self.lines.pop_front();
        let dropped = self.first;
        self.first += 1;
        if self.passing.first() == Some(&dropped) {
            self.passing.remove(0);
            self.top = self.top.saturating_sub(1);
        }
    }

    /// After a change: at the end the window is the last page, and the count
    /// of what was missed starts over; scrolled back, the first line stays
    /// the first, as far as there is one.
    fn settled(&mut self, following: bool) {
        self.top = if following {
            self.last_top()
        } else {
            self.top.min(self.last_top())
        };
        if self.at_end() {
            self.missed = 0;
        }
    }

    /// How many lines pass the filter, on the terminal or kept behind it.
    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        self.passing.len()
    }

    /// A row of a line: time, service and message, each in its color, cut
    /// to the columns of the row. Where a long line is not wrapped, its one
    /// row ends in `...`.
    fn text_of(&self, row: &Row<'_>, colored: bool) -> String {
        let line = row.line;
        let color = self
            .services
            .iter()
            .find(|service| service.name == line.service)
            .map(|service| PALETTE[service.color]);
        let message = match line.priority {
            Priority::Error => Some(ERROR),
            Priority::Warning => Some(WARN),
            Priority::Plain => None,
        };
        let from = row.part * self.width;
        let cut = !self.wrap && line.width() > self.width;
        let to = from + self.width - if cut { 3 } else { 0 };
        let mut text = String::new();
        let mut at = 0;
        for (part, style) in [
            (line.time.as_str(), Some(TIME)),
            (" ", None),
            (line.service.as_str(), color),
            (" ", None),
            (line.message.as_str(), message),
        ] {
            text.push_str(&paint(window(part, at, from, to), style, colored));
            at += part.width();
        }
        if cut {
            text.push_str(&paint("...", message.or(Some(TIME)), colored));
        }
        text
    }

    /// The status line, the last row of the terminal: what is typed while a
    /// filter is typed; while the screen stands still, that and the count of
    /// what came in, and the way back; else the keys, and the services in
    /// their colors.
    fn status_line(&self, colored: bool) -> String {
        let mut line = String::new();
        match self.status() {
            Status::Filtering { typed } => {
                line.push_str(&format!("/{typed}"));
                line.push_str(&paint(
                    "   enter to filter · esc to cancel",
                    Some(TIME),
                    colored,
                ));
            }
            Status::Showing {
                following,
                missed,
                filter,
                services,
            } => {
                if !following {
                    let lines = if missed == 1 { "line" } else { "lines" };
                    line.push_str(&paint(
                        &format!("following paused, {missed} new {lines}"),
                        Some(WARN),
                        colored,
                    ));
                    line.push_str(&paint(
                        &format!(" · End to follow again · {KEYS_PAUSED}"),
                        Some(TIME),
                        colored,
                    ));
                } else {
                    if !filter.is_empty() {
                        line.push_str(&format!("/{filter}   "));
                    }
                    line.push_str(&paint(KEYS, Some(TIME), colored));
                    for service in services {
                        line.push_str(&paint(" · ", Some(TIME), colored));
                        line.push_str(&paint(&service.name, Some(PALETTE[service.color]), colored));
                    }
                }
            }
        }
        cut(&line, self.width.saturating_sub(1), colored)
    }
}

/// The part of `text`, which starts at column `start` of a row, that lies in
/// the columns from `from` up to `to`: a character takes all of its columns
/// or none, so a wide one is never cut in half.
fn window(text: &str, start: usize, from: usize, to: usize) -> &str {
    let mut column = start;
    let mut first = None;
    let mut last = 0;
    for (index, character) in text.char_indices() {
        let span = character.width().unwrap_or(0);
        if column >= from && column + span <= to {
            first.get_or_insert(index);
            last = index + character.len_utf8();
        }
        column += span;
    }
    first.map_or("", |first| &text[first..last])
}

/// `text` in its color, where colors are on; a reset follows, so that what
/// comes after is not colored with it.
fn paint(text: &str, style: Option<Style>, colored: bool) -> String {
    match style {
        Some(style) if colored && !text.is_empty() => format!("{style}{text}{style:#}"),
        _ => text.to_string(),
    }
}

/// The line as a terminal `room` columns wide shows it, in one row: a longer
/// one is cut short on the right with `...` where it was, its colors kept,
/// and what comes after the cut is colored no longer.
fn cut(line: &str, room: usize, colored: bool) -> String {
    if !colored {
        return cut_plain(line, room);
    }
    let mut kept = String::with_capacity(line.len());
    let mut columns = 0;
    let mut whole = 0;
    let mut characters = line.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\x1b' {
            // A color: escape, `[`, then up to the letter that ends it. It
            // takes no column.
            for code in std::iter::once(character).chain(characters.by_ref()) {
                kept.push(code);
                if code.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        let span = character.width().unwrap_or(0);
        whole += span;
        // One column to spare: at the last, a terminal wraps into the next
        // row, and three for the `...`.
        if columns + span <= room.saturating_sub(1).saturating_sub(3) {
            columns += span;
            kept.push(character);
        }
    }
    if whole <= room.saturating_sub(1) {
        return line.to_string();
    }
    kept.push_str("...");
    if kept.contains('\x1b') {
        kept.push_str("\x1b[0m");
    }
    kept
}

/// [`cut`] for a line without colors.
fn cut_plain(line: &str, room: usize) -> String {
    if line.width() <= room.saturating_sub(1) {
        return line.to_string();
    }
    let mut kept = String::new();
    let mut columns = 0;
    for character in line.chars() {
        let span = character.width().unwrap_or(0);
        if columns + span > room.saturating_sub(1).saturating_sub(3) {
            break;
        }
        columns += span;
        kept.push(character);
    }
    kept.push_str("...");
    kept
}

/// The service name of a unit, without `.service`.
pub(super) fn stem(unit: &str) -> &str {
    unit.strip_suffix(".service").unwrap_or(unit)
}

/// A message as a terminal shows it, without the control sequences that could
/// move the cursor or change the screen: the text of an OSC 8 hyperlink
/// stays, other escapes are dropped, a tab is a space, and a carriage return
/// lets what follows it stand in place of what came before, as a terminal
/// shows a progress line.
pub(super) fn safe(message: &str) -> String {
    let mut safe = String::with_capacity(message.len());
    let mut characters = message.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\x1b' => match characters.next() {
                // CSI: parameters and a letter that ends it.
                Some('[') => {
                    for code in characters.by_ref() {
                        if code.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
                // OSC: text up to BEL, or to ESC \.
                Some(']') => {
                    // Whether the code before was the escape of ESC \.
                    let mut escaped = false;
                    for code in characters.by_ref() {
                        match code {
                            '\x07' => break,
                            '\x1b' => escaped = true,
                            '\\' if escaped => break,
                            _ => escaped = false,
                        }
                    }
                }
                // A two-byte escape, as ESC ( B is three: what follows the
                // second byte names a character set, and goes with it.
                Some('(' | ')' | '*' | '+' | '-' | '.' | '/' | '#' | '%') => {
                    characters.next();
                }
                _ => {}
            },
            '\t' => safe.push(' '),
            '\r' => {
                // What comes after stands in place of what came before, as a
                // terminal shows a progress line; where nothing does, the
                // part before stays.
                if characters.peek().is_some() {
                    safe.clear();
                }
            }
            character if character.is_control() => {}
            character => safe.push(character),
        }
    }
    safe
}
