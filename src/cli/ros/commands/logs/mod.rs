//! `rbm logs`: what the services wrote, to the journal under systemd and to
//! a file of their own under launchd.
//!
//! On a terminal it is a viewer: [`viewer`] is the screen, the lines kept to
//! scroll back through with the time and the service on each, and the loop
//! here draws it until `q` or Ctrl+C, on the alternate screen, so that the
//! terminal is as it was once the viewer ends. Without a terminal, or with
//! `--recent`, the same lines are printed plain, in one format for a script.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::time::Duration;

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::queue;
use crossterm::style::Print;
use crossterm::terminal::{Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, size};

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::config::Flavour;
use crate::cli::ros::deploy::{self, log_file};
use crate::cli::ros::terminal::prompt::{RawMode, Terminal};
use crate::cli::shell::Shell;

use super::lifecycle::named;
use super::{locate, manager, pass_on, require_journal};

mod source;
mod viewer;

#[cfg(test)]
mod tests;

use source::{News, Sources};
use viewer::{Move, Screen};

/// How long the viewer waits for a key before it looks whether a line came.
const TICK: Duration = Duration::from_millis(50);

pub(super) fn run(
    options: &Options,
    shell: &Shell,
    requested: &[String],
    recent: bool,
    lines: usize,
) -> CliResult<()> {
    let family = locate(options, shell)?;
    let flavour = family.flavour()?;
    let all = deploy::units(&family.tree);
    let names = if requested.is_empty() {
        all.iter().map(|unit| unit.unit.clone()).collect()
    } else {
        named(&family, requested)?
    };
    let services: Vec<(String, PathBuf)> = all
        .iter()
        .filter(|unit| names.contains(&unit.unit))
        .map(|unit| (unit.unit.clone(), log_file(unit)))
        .collect();
    if services.is_empty() {
        shell.result("No services found");
        return Ok(());
    }
    // The journal is root's, or a group's; the files of launchd are read as
    // they are.
    if flavour == Flavour::Systemd {
        require_journal(shell, "logs")?;
    }
    for (unit, file) in &services {
        if flavour == Flavour::Launchd && !file.is_file() {
            shell.note(format!("no log of {unit} yet"));
        }
    }
    let manager = manager(shell, options, family.unit_dirs(), flavour);
    // A dry run only lists the commands: nothing is started, and nothing is
    // read.
    let started = manager.log_sources(&services, lines, !recent)?;
    if started.is_empty() {
        return Ok(());
    }
    let known: Vec<String> = services.iter().map(|(unit, _)| stem(unit)).collect();
    let mut sources = Sources::start(started, &known);
    // The viewer needs a terminal to draw on and somebody to press a key.
    let viewer = !recent && std::io::stdout().is_terminal() && Terminal::open().is_some();
    if viewer {
        viewed(shell, &known, &mut sources)
    } else {
        plain(shell, &mut sources)
    }
}

/// The service name of a unit, without its suffix: `talker` for
/// `talker.service`.
fn stem(unit: &str) -> String {
    unit.strip_suffix(".service").unwrap_or(unit).to_string()
}

/// The lines as they came, printed one per line in the one format of a pipe:
/// `<time> <service> <message>`. What a source said when it ended is said
/// after them, and a source that failed ends the command with its exit code,
/// as the programs of the manager ran as they are.
fn plain(shell: &Shell, sources: &mut Sources) -> CliResult<()> {
    while let Ok(news) = sources.news().recv() {
        match news {
            News::Line(line) => shell.result_raw(&format!("{}\n", line.text())),
            News::Ended { said, .. } if !said.is_empty() => shell.diagnostic(said),
            News::Ended { .. } => {}
        }
    }
    pass_on(sources.finish().unwrap_or(0))
}

/// The viewer on the terminal until `q` or Ctrl+C, and the terminal as it was
/// afterwards. The raw mode, the screen and the cursor are each put back by
/// a guard with a `Drop`, so that every path out restores them, a panic
/// included.
fn viewed(shell: &Shell, known: &[String], sources: &mut Sources) -> CliResult<()> {
    let colored = shell.result_color().is_enabled();
    let mut screen = Screen::new(known);
    // What the sources said when they ended, for once the screen is gone.
    let mut said = Vec::new();
    // A source that failed: what it said, and how it ended.
    let mut failed: Option<(String, i32)> = None;
    {
        let Ok(_raw) = RawMode::on() else {
            return plain(shell, sources);
        };
        let mut out = std::io::stdout();
        let Ok(_screen) = Back::on(&mut out) else {
            return plain(shell, sources);
        };
        let (width, height) = size().unwrap_or((80, 24));
        screen.resize(width.into(), height.into());
        // What the terminal shows, to draw only what changed since.
        let mut drawn = Vec::new();
        draw(&mut out, &screen.frame(colored), &mut drawn, true)?;
        loop {
            let event = if event::poll(TICK)? {
                Some(event::read()?)
            } else {
                None
            };
            let mut fresh = false;
            while let Ok(news) = sources.news().try_recv() {
                match news {
                    News::Line(line) => {
                        screen.push(line);
                        fresh = true;
                    }
                    News::Ended { source, said: text } if !text.is_empty() => {
                        let code = sources.status(source).unwrap_or(1);
                        if code == 0 {
                            said.push(text);
                        } else {
                            failed = Some((text, code));
                        }
                    }
                    News::Ended { .. } => {}
                }
            }
            if failed.is_some() {
                break;
            }
            // The terminal moved what it had: everything is drawn again.
            let mut whole = false;
            match event {
                Some(Event::Key(key)) if key.kind == KeyEventKind::Press => {
                    if pressed(&mut screen, &key) {
                        break;
                    }
                }
                Some(Event::Resize(width, height)) => {
                    screen.resize(width.into(), height.into());
                    whole = true;
                }
                _ => {}
            }
            if fresh || whole || event.is_some() {
                draw(&mut out, &screen.frame(colored), &mut drawn, whole)?;
            }
        }
    }
    for text in said {
        shell.diagnostic(text);
    }
    match failed {
        Some((text, code)) => {
            shell.diagnostic(text);
            pass_on(code)
        }
        None => Ok(()),
    }
}

/// The screen on the terminal: a row per line from the first column, only
/// the rows that changed since the last time, or all of them with the rest
/// cleared when `whole`.
fn draw(
    out: &mut impl Write,
    frame: &[String],
    drawn: &mut Vec<String>,
    whole: bool,
) -> std::io::Result<()> {
    if whole {
        queue!(out, Clear(ClearType::All))?;
        drawn.clear();
    }
    for (row, line) in frame.iter().enumerate() {
        if drawn.get(row) == Some(line) {
            continue;
        }
        queue!(
            out,
            MoveTo(row as u16, 0),
            Print(line),
            Clear(ClearType::UntilNewLine)
        )?;
    }
    out.flush()?;
    *drawn = frame.to_vec();
    Ok(())
}

/// What a key does to the screen; `true` when the viewer ends, by `q` or by
/// Ctrl+C, whatever is being typed.
fn pressed(screen: &mut Screen, key: &KeyEvent) -> bool {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    if control && key.code == KeyCode::Char('c') {
        return true;
    }
    if screen.is_typing() {
        match key.code {
            KeyCode::Esc => screen.drop_filter(),
            KeyCode::Enter => screen.take_filter(),
            KeyCode::Backspace => screen.erase_filter(),
            KeyCode::Char(character) if !control && !character.is_control() => {
                screen.type_filter(character)
            }
            _ => {}
        }
        return false;
    }
    match key.code {
        KeyCode::Char('q') if !control => return true,
        KeyCode::Char('/') if !control => screen.ask_filter(),
        KeyCode::Char('w') if !control => screen.toggle_wrap(),
        KeyCode::Up => screen.moved(Move::Up),
        KeyCode::Down => screen.moved(Move::Down),
        KeyCode::PageUp => screen.moved(Move::PageUp),
        KeyCode::PageDown => screen.moved(Move::PageDown),
        KeyCode::Home => screen.moved(Move::Home),
        KeyCode::End => screen.moved(Move::End),
        _ => {}
    }
    false
}

/// The alternate screen of a terminal with its cursor put away, left again
/// with the cursor shown however this is dropped.
struct Back(Option<std::io::Stdout>);

impl Back {
    fn on(out: &mut impl Write) -> std::io::Result<Self> {
        queue!(out, EnterAlternateScreen, Hide)?;
        out.flush()?;
        Ok(Self(Some(std::io::stdout())))
    }
}

impl Drop for Back {
    fn drop(&mut self) {
        if let Some(mut out) = self.0.take() {
            let _ = queue!(out, LeaveAlternateScreen, Show);
            let _ = out.flush();
        }
    }
}
