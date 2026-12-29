//! The screen of `rbm logs` without a terminal: what it keeps, how it
//! scrolls, wraps, filters and colors, and what it makes of the control
//! sequences a service printed.

use std::time::{Duration, UNIX_EPOCH};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use unicode_width::UnicodeWidthStr;

use super::source::{clock, file, journal};
use super::viewer::{KEYS, KEYS_PAUSED, Line, Move, Priority, Status, safe, stem};
use super::*;

/// The rows of the terminal the tests draw on.
const TALL: usize = 10;

fn line(time: &str, service: &str, message: &str) -> Line {
    Line {
        time: time.to_string(),
        service: service.to_string(),
        priority: Priority::Plain,
        message: message.to_string(),
    }
}

/// A screen of the one service `talker`, `count` lines in, on a terminal
/// 80 columns by `TALL` rows.
fn filled(count: usize) -> Screen {
    let mut screen = Screen::new(&["talker".to_string()]);
    screen.resize(80, TALL);
    for at in 0..count {
        screen.push(line("01:00:00", "talker", &format!("line {at}")));
    }
    screen
}

/// The messages of the rows on the terminal, in their order.
fn shown(screen: &Screen) -> Vec<&str> {
    screen
        .rows()
        .iter()
        .map(|row| row.line.message.as_str())
        .collect()
}

/// Whether the screen follows the end, from what its status line says.
fn following(screen: &Screen) -> bool {
    match screen.status() {
        Status::Showing { following, .. } => following,
        Status::Filtering { .. } => panic!("a filter is being typed"),
    }
}

/// How many lines came in while the screen stood still.
fn missed(screen: &Screen) -> usize {
    match screen.status() {
        Status::Showing { missed, .. } => missed,
        Status::Filtering { .. } => panic!("a filter is being typed"),
    }
}

/// The status line, the last row of a frame without colors.
fn status(screen: &Screen) -> String {
    screen.frame(false)[TALL - 1].clone()
}

#[test]
fn the_last_lines_are_on_the_terminal_and_the_oldest_are_dropped() {
    let screen = filled(100);
    // Nine rows for the lines, over the status line, the last of them at the
    // last line.
    assert_eq!(
        vec!["line 91", "line 99"],
        [shown(&screen)[0], shown(&screen)[8]]
    );
    assert!(following(&screen));
    assert_eq!(TALL, screen.frame(false).len());

    let mut screen = Screen::new(&["talker".to_string()]);
    screen.resize(80, TALL);
    for at in 0..10_050 {
        screen.push(line("01:00:00", "talker", &format!("line {at}")));
    }
    // Ten thousand are kept: the first fifty are gone, and the end is kept.
    assert_eq!(
        vec!["line 10041", "line 10049"],
        [shown(&screen)[0], shown(&screen)[8]]
    );
}

#[test]
fn the_screen_that_stood_still_keeps_its_place_when_the_oldest_go() {
    let mut screen = Screen::new(&["talker".to_string()]);
    screen.resize(80, TALL);
    for at in 0..10_000 {
        screen.push(line("01:00:00", "talker", &format!("line {at}")));
    }
    screen.moved(Move::Home);
    assert_eq!("line 0", shown(&screen)[0]);
    // One more line drops the first: the second is the first on the terminal,
    // and the one that came is counted.
    screen.push(line("02:00:00", "talker", "one more"));
    assert_eq!("line 1", shown(&screen)[0]);
    assert_eq!(1, missed(&screen));
}

#[test]
fn scrolled_back_the_screen_stands_still_and_counts_what_comes_in() {
    let mut screen = filled(100);
    screen.moved(Move::Up);
    assert!(!following(&screen));
    // A row up: the line before the last is the last on the terminal.
    assert_eq!(
        vec!["line 90", "line 98"],
        [shown(&screen)[0], shown(&screen)[8]]
    );
    screen.push(line("02:00:00", "talker", "line 100"));
    screen.push(line("02:00:01", "talker", "line 101"));
    // The rows on the terminal did not move, and the two are counted.
    assert_eq!(
        vec!["line 90", "line 98"],
        [shown(&screen)[0], shown(&screen)[8]]
    );
    assert_eq!(2, missed(&screen));
    assert_eq!(
        format!("following paused, 2 new lines · End to follow again · {KEYS_PAUSED}"),
        status(&screen)
    );
    // A line at a time, a page at a time, and to either end.
    screen.moved(Move::Up);
    assert_eq!("line 97", shown(&screen)[8]);
    screen.moved(Move::PageUp);
    assert_eq!(
        vec!["line 80", "line 88"],
        [shown(&screen)[0], shown(&screen)[8]]
    );
    screen.moved(Move::Home);
    assert_eq!(
        vec!["line 0", "line 8"],
        [shown(&screen)[0], shown(&screen)[8]]
    );
    screen.moved(Move::PageDown);
    assert_eq!(
        vec!["line 9", "line 17"],
        [shown(&screen)[0], shown(&screen)[8]]
    );
    // End follows again, and the count starts over.
    screen.moved(Move::End);
    assert!(following(&screen));
    assert_eq!(0, missed(&screen));
    assert_eq!("line 101", shown(&screen)[8]);
    assert_eq!(format!("{KEYS} · talker"), status(&screen));
    // Down at the last line stays there, and follows.
    screen.moved(Move::Down);
    assert!(following(&screen));
    // One line is one, in the words of the status line.
    screen.moved(Move::Up);
    screen.push(line("02:00:02", "talker", "line 102"));
    assert!(
        status(&screen).starts_with("following paused, 1 new line · "),
        "{}",
        status(&screen)
    );
}

#[test]
fn a_page_is_as_full_as_the_terminal() {
    let mut screen = filled(100);
    screen.moved(Move::PageUp);
    screen.moved(Move::PageUp);
    assert_eq!(
        vec!["line 73", "line 81"],
        [shown(&screen)[0], shown(&screen)[8]]
    );
    screen.moved(Move::Down);
    assert_eq!(
        vec!["line 74", "line 82"],
        [shown(&screen)[0], shown(&screen)[8]]
    );
    // From the last line, a page down ends there.
    screen.moved(Move::End);
    screen.moved(Move::Up);
    screen.moved(Move::PageDown);
    assert_eq!(
        vec!["line 91", "line 99"],
        [shown(&screen)[0], shown(&screen)[8]]
    );
    // A page up from the first line stays there.
    screen.moved(Move::Home);
    screen.moved(Move::PageUp);
    assert_eq!("line 0", shown(&screen)[0]);
}

#[test]
fn a_long_line_wraps_over_the_rows_it_needs() {
    let mut screen = Screen::new(&["talker".to_string()]);
    screen.resize(20, 5);
    // The long line is 8 + 1 + 1 + 1 + 45 columns, 56: three rows. With the
    // last line, four rows, as many as the terminal has over its status line.
    screen.push(line("00:00:00", "t", &"x".repeat(45)));
    screen.push(line("00:00:01", "t", "tail"));
    let rows = screen.rows();
    assert_eq!(
        vec![0, 1, 2, 0],
        rows.iter().map(|row| row.part).collect::<Vec<_>>()
    );
    // Each row shows the columns of its part of the whole line.
    assert_eq!(
        vec![
            "00:00:00 t xxxxxxxxx",
            "xxxxxxxxxxxxxxxxxxxx",
            "xxxxxxxxxxxxxxxx",
            "00:00:01 t tail",
        ],
        screen.frame(false)[..4].to_vec()
    );
    // A line exactly as wide as the terminal takes a row, and the next line
    // the row after it.
    let mut exact = Screen::new(&["talker".to_string()]);
    exact.resize(20, 3);
    exact.push(line("00:00:00", "t", &"x".repeat(9)));
    exact.push(line("00:00:01", "t", "next"));
    assert_eq!(
        vec!["00:00:00 t xxxxxxxxx", "00:00:01 t next"],
        exact.frame(false)[..2].to_vec()
    );
}

#[test]
fn a_wrapped_line_scrolls_by_its_rows() {
    let mut screen = Screen::new(&["talker".to_string()]);
    screen.resize(20, 5);
    screen.push(line("00:00:00", "t", &"x".repeat(45)));
    for at in 0..6 {
        screen.push(line("00:00:01", "t", &format!("line {at}")));
    }
    // The long line is above the terminal: the last six rows are on it.
    assert_eq!(
        vec!["line 2", "line 5"],
        [shown(&screen)[0], shown(&screen)[3]]
    );
    // Up three rows brings the long line back, its last part first.
    for _ in 0..3 {
        screen.moved(Move::Up);
    }
    let rows = screen.rows();
    assert_eq!(
        vec!["xxx", "xxx", "xxx", "lin"],
        rows.iter()
            .map(|row| &row.line.message[..3])
            .collect::<Vec<_>>()
    );
    assert_eq!(
        vec![0, 1, 2, 0],
        rows.iter().map(|row| row.part).collect::<Vec<_>>()
    );
}

#[test]
fn without_wrapping_a_long_line_is_one_row_cut_short() {
    let mut screen = Screen::new(&["t".to_string()]);
    screen.resize(30, TALL);
    screen.push(line("00:00:00", "t", &"x".repeat(45)));
    screen.toggle_wrap();
    // One column to spare at the last, and `...` where the line was cut.
    assert_eq!(
        format!("00:00:00 t {}...", "x".repeat(16)),
        screen.frame(false)[0]
    );
    assert_eq!(1, screen.rows().len());
    // And with colors, what comes after the cut is colored no longer.
    let row = screen.frame(true).remove(0);
    assert!(row.ends_with("...\x1b[0m"), "{row:?}");
}

#[test]
fn a_filter_keeps_the_lines_that_match_whatever_their_case() {
    let mut screen = filled(30);
    screen.set_filter("LINE 1");
    // The lines 1, 10 to 19: eleven of them, the last nine on the terminal.
    assert_eq!(11, screen.count());
    assert_eq!(
        vec!["line 11", "line 19"],
        [shown(&screen)[0], shown(&screen)[8]]
    );
    screen.moved(Move::Home);
    assert_eq!(
        vec!["line 1", "line 10"],
        [shown(&screen)[0], shown(&screen)[1]]
    );
    // The time and the service are searched as well as the message, over the
    // line as it is read.
    screen.set_filter("01:00:00 talker line 29");
    assert_eq!(vec!["line 29"], shown(&screen));
    // Nothing that matches is said so.
    screen.set_filter("nowhere");
    assert_eq!(0, screen.count());
    assert!(screen.rows().is_empty());
    assert_eq!("nothing matches", screen.frame(false)[0]);
    // The filter stands in the status line, before the keys.
    screen.set_filter("line 2");
    assert_eq!(
        "/line 2   q quit · / filter · w wrap · ↑↓ pgup pgdn scroll · talker",
        status(&screen)
    );
    // An empty filter shows everything again, from the end.
    screen.set_filter("  ");
    assert_eq!(30, screen.count());
    assert_eq!("line 29", shown(&screen)[8]);
    assert_eq!(format!("{KEYS} · talker"), status(&screen));
}

#[test]
fn a_filter_is_typed_before_it_is_in_force() {
    let mut screen = filled(30);
    screen.ask_filter();
    // Until Enter, the lines are as they were, and what is typed is said.
    for character in "line 1".chars() {
        screen.type_filter(character);
    }
    assert!(screen.is_typing());
    assert_eq!(30, screen.count());
    assert_eq!("/line 1   enter to filter · esc to cancel", status(&screen));
    // Enter puts it in force.
    screen.take_filter();
    assert!(!screen.is_typing());
    assert_eq!(11, screen.count());
    // Backspace takes the last letter.
    screen.ask_filter();
    screen.type_filter('x');
    screen.type_filter('y');
    screen.erase_filter();
    assert_eq!("/x   enter to filter · esc to cancel", status(&screen));
    // Esc leaves the filter in force, and Enter on nothing clears it.
    screen.drop_filter();
    assert_eq!(11, screen.count());
    screen.ask_filter();
    screen.take_filter();
    assert_eq!(30, screen.count());
    // Esc on nothing typed clears it as well.
    screen.set_filter("line 1");
    screen.ask_filter();
    screen.drop_filter();
    assert_eq!(30, screen.count());
}

#[test]
fn what_came_in_while_a_filter_is_in_force_is_counted_where_it_passes() {
    let mut screen = filled(30);
    screen.set_filter("line 1");
    screen.moved(Move::Home);
    screen.push(line("03:00:00", "talker", "line 100"));
    assert_eq!(1, missed(&screen));
    screen.push(line("03:00:01", "talker", "nothing of it"));
    assert_eq!(1, missed(&screen));
    // The screen did not move: the first line is still the first.
    assert_eq!("line 1", shown(&screen)[0]);
}

#[test]
fn the_first_line_stays_the_first_when_the_filter_changes() {
    let mut screen = filled(30);
    screen.moved(Move::Home);
    for _ in 0..12 {
        screen.moved(Move::Down);
    }
    assert_eq!("line 12", shown(&screen)[0]);
    // It passes a filter: with eleven lines that do, the page is as full as
    // the terminal, and line 12 is on it.
    screen.set_filter("line 1");
    assert_eq!(
        vec!["line 11", "line 12", "line 19"],
        [shown(&screen)[0], shown(&screen)[1], shown(&screen)[8]]
    );
    // The screen follows the end again: eleven lines pass, the last nine on
    // the terminal.
    screen.set_filter("line 2");
    assert_eq!(11, screen.count());
    assert!(following(&screen));
    assert_eq!(
        vec!["line 21", "line 22", "line 29"],
        [shown(&screen)[0], shown(&screen)[1], shown(&screen)[8]]
    );
}

#[test]
fn nothing_written_yet_is_said_so() {
    let mut screen = Screen::new(&["talker".to_string()]);
    screen.resize(80, TALL);
    assert_eq!("nothing written yet", screen.frame(false)[0]);
    assert!(screen.frame(false)[1].is_empty());
    screen.set_filter("x");
    assert_eq!("nothing matches", screen.frame(false)[0]);
}

#[test]
fn a_line_is_time_service_and_message_each_in_its_color() {
    let mut screen = Screen::new(&["talker".to_string(), "listener".to_string()]);
    screen.resize(80, TALL);
    screen.push(line("01:02:03", "talker", "hello"));
    screen.push(Line {
        priority: Priority::Warning,
        ..line("01:02:04", "listener", "careful")
    });
    screen.push(Line {
        priority: Priority::Error,
        ..line("01:02:05", "talker", "broken")
    });
    // Without colors, as it is read.
    assert_eq!(
        vec![
            "01:02:03 talker hello",
            "01:02:04 listener careful",
            "01:02:05 talker broken"
        ],
        screen.frame(false)[..3].to_vec()
    );
    // With colors: the time dim, each service bold in a color of its own,
    // and the message of a warning yellow and of an error red.
    let frame = screen.frame(true);
    assert_eq!(
        format!("{} {} hello", dim("01:02:03"), bold("36", "talker")),
        frame[0]
    );
    assert_eq!(
        format!(
            "{} {} {}",
            dim("01:02:04"),
            bold("33", "listener"),
            bold("33", "careful")
        ),
        frame[1]
    );
    assert_eq!(
        format!(
            "{} {} {}",
            dim("01:02:05"),
            bold("36", "talker"),
            bold("91", "broken")
        ),
        frame[2]
    );
    // The services are named in the status line, each in its color.
    assert_eq!(
        format!(
            "{}{}{}{}{}",
            dim(KEYS),
            dim(" · "),
            bold("36", "talker"),
            dim(" · "),
            bold("33", "listener")
        ),
        frame[TALL - 1]
    );
}

#[test]
fn every_service_takes_a_color_of_its_own_by_its_place() {
    // The palette in its order, and around again past the last.
    let many = (0..10).map(|at| format!("s{at}")).collect::<Vec<_>>();
    let mut screen = Screen::new(&many);
    screen.resize(80, 12);
    for service in &many {
        screen.push(line("01:00:00", service, "-"));
    }
    let frame = screen.frame(true);
    // The SGR codes of the palette: cyan, yellow, magenta, green, then
    // blue, cyan, magenta and green again, bright.
    let codes = ["36", "33", "35", "32", "94", "96", "95", "92"];
    for (at, code) in codes.iter().enumerate() {
        assert_eq!(
            format!("{} {} -", dim("01:00:00"), bold(code, &format!("s{at}"))),
            frame[at],
            "service {at}"
        );
    }
    for (at, code) in codes.iter().enumerate().take(2) {
        assert_eq!(
            format!(
                "{} {} -",
                dim("01:00:00"),
                bold(code, &format!("s{}", at + 8))
            ),
            frame[at + 8],
            "service {}",
            at + 8
        );
    }
}

#[test]
fn a_row_is_cut_where_the_terminal_ends() {
    let mut screen = Screen::new(&["service-with-a-long-name".to_string()]);
    screen.resize(30, TALL);
    screen.push(line(
        "01:00:00",
        "service-with-a-long-name",
        &"x".repeat(40),
    ));
    // Wrapped, every row is as wide as the terminal, the last one shorter.
    let frame = screen.frame(false);
    assert_eq!(
        vec![30, 30, 14],
        frame[..3].iter().map(|row| row.width()).collect::<Vec<_>>()
    );
    // The status line is cut with `...` where it was, its colors kept.
    let many = (0..20)
        .map(|at| format!("service-with-a-long-name-{at}"))
        .collect::<Vec<_>>();
    let mut narrow = Screen::new(&many);
    narrow.resize(30, TALL);
    assert_eq!("q quit · / filter · w wrap...", status(&narrow));
    let colored = narrow.frame(true)[TALL - 1].clone();
    assert!(
        colored.starts_with("\x1b[2mq quit") && colored.ends_with("...\x1b[0m"),
        "{colored:?}"
    );
}

#[test]
fn the_stem_of_a_unit_is_its_name_without_the_suffix() {
    assert_eq!("talker", stem("talker.service"));
    assert_eq!("a.b", stem("a.b.service"));
    assert_eq!("talker", stem("talker"));
}

#[test]
fn a_message_is_shown_safe() {
    // An OSC 8 hyperlink: the text stays, the escapes go.
    assert_eq!(
        "see docs",
        safe("see \x1b]8;;https://example.com\x07docs\x1b]8;;\x07")
    );
    assert_eq!(
        "see docs",
        safe("see \x1b]8;;https://example.com\x1b\\docs\x1b]8;;\x1b\\")
    );
    // Colors and cursor moves are dropped.
    assert_eq!("red", safe(&bold("31", "red")));
    assert_eq!("ab", safe("a\x1b[2Kb"));
    assert_eq!("ab", safe("a\x1b[1;2Hb"));
    assert_eq!("ab", safe("a\x1b(Bb"));
    assert_eq!("ab", safe("a\x1b]0;title\x1b\\b"));
    // A tab is a space, and a carriage return lets what follows stand in
    // place of what came before, as a terminal shows a progress line.
    assert_eq!("a b", safe("a\tb"));
    assert_eq!("after", safe("before\rafter"));
    assert_eq!("before", safe("before\r"));
    assert_eq!("50%", safe("10%\r50%\r"));
    // Other control characters are not shown at all.
    assert_eq!("ab", safe("a\x00b\x7f"));
    assert_eq!("ab", safe("a\nb"));
    assert_eq!("ab", safe("a\x08b"));
    // An escape alone is dropped; a `b` typed after one is the Alt+B a
    // terminal would read, and goes with it.
    assert_eq!("a", safe("a\x1bb"));
    assert_eq!("a", safe("a\x1b"));
    assert_eq!("a", safe("a\x1b["));
    assert_eq!("a", safe("a\x1b]8;;https://example.com\x07"));
    // A wide character is a letter like any other.
    assert_eq!("任何", safe("任何"));
}

#[test]
fn an_entry_of_the_journal_is_its_time_service_priority_and_lines() {
    let known = ["talker".to_string(), "listener".to_string()];
    let entry = r#"{"__REALTIME_TIMESTAMP":"1798500000123456","PRIORITY":"3","_SYSTEMD_UNIT":"talker.service","MESSAGE":"first\nsecond"}"#;
    let lines = journal(entry, &known);
    // A message over two lines is two lines of the screen, of one time.
    assert_eq!(
        vec!["first", "second"],
        lines
            .iter()
            .map(|line| line.message.as_str())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        vec![Priority::Error; 2],
        lines.iter().map(|line| line.priority).collect::<Vec<_>>()
    );
    assert!(lines.iter().all(|line| line.service == "talker"));
    assert_eq!(8, lines[0].time.len());
    assert_eq!(lines[0].time, lines[1].time);
    // A message of systemd about a service is of that service, whatever unit
    // wrote it; an entry that names none of the services is the journal's.
    let about = r#"{"__REALTIME_TIMESTAMP":"1","PRIORITY":"6","_SYSTEMD_UNIT":"init.scope","UNIT":"listener.service","MESSAGE":"Started listener.service."}"#;
    assert_eq!("listener", journal(about, &known)[0].service);
    assert_eq!("journal", journal(r#"{"MESSAGE":"x"}"#, &known)[0].service);
    // A warning is priority 4, anything above it plain; a message that is
    // not text comes as bytes.
    let careful = journal(r#"{"PRIORITY":"4","MESSAGE":"careful"}"#, &known);
    assert_eq!(
        vec![Priority::Warning],
        careful.iter().map(|line| line.priority).collect::<Vec<_>>()
    );
    let bytes = journal(r#"{"PRIORITY":"7","MESSAGE":[104,105]}"#, &known);
    assert_eq!(
        vec!["hi"],
        bytes
            .iter()
            .map(|line| line.message.as_str())
            .collect::<Vec<_>>()
    );
    assert_eq!(Priority::Plain, bytes[0].priority);
    // What is no entry makes no line.
    assert!(journal("No journal files were found.", &known).is_empty());
    assert!(journal("", &known).is_empty());
}

#[test]
fn the_time_of_a_line_is_hours_minutes_and_seconds() {
    let time = |seconds| clock(UNIX_EPOCH + Duration::from_secs(seconds));
    for seconds in [0, 3661, 86_399, 1_798_500_000] {
        let time = time(seconds);
        let shape: Vec<char> = time.chars().collect();
        assert_eq!(8, shape.len(), "{time}");
        assert_eq!(':', shape[2]);
        assert_eq!(':', shape[5]);
        assert!(
            shape
                .iter()
                .all(|character| character.is_ascii_digit() || *character == ':')
        );
    }
    // A second apart is a second apart, and a minute is sixty seconds.
    let apart = |from: u64, to: u64| {
        let seconds = |time: &str| {
            time[6..].parse::<u64>().unwrap() + 60 * time[3..5].parse::<u64>().unwrap()
        };
        (seconds(&time(to)) + 3600 - seconds(&time(from))) % 3600
    };
    assert_eq!(1, apart(1_798_500_000, 1_798_500_001));
    assert_eq!(59, apart(1_798_500_000, 1_798_500_059));
}

#[test]
fn a_line_of_a_file_is_read_now_by_its_service() {
    let line = file(
        &format!("hello {}\r\n", bold("31", "world")),
        "talker.service",
    );
    assert_eq!("hello world", line.message);
    assert_eq!("talker", line.service);
    assert_eq!(Priority::Plain, line.priority);
    assert_eq!(8, line.time.len());
}

/// A key pressed, with Ctrl held or not.
fn key(code: KeyCode, control: bool) -> KeyEvent {
    KeyEvent {
        code,
        modifiers: if control {
            KeyModifiers::CONTROL
        } else {
            KeyModifiers::NONE
        },
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

#[test]
fn q_and_ctrl_c_end_the_viewer_and_the_rest_moves_the_screen() {
    let mut screen = filled(100);
    // `q` and Ctrl+C end it; a `c` or a `q` with Ctrl, or alone as a letter
    // of the screen, do not.
    assert!(!pressed(&mut screen, &key(KeyCode::Char('c'), false)));
    assert!(!pressed(&mut screen, &key(KeyCode::Char('q'), true)));
    assert!(pressed(&mut screen, &key(KeyCode::Char('q'), false)));
    assert!(pressed(&mut screen, &key(KeyCode::Char('c'), true)));
    // The arrows, the pages and the ends move the screen.
    assert!(!pressed(&mut screen, &key(KeyCode::Up, false)));
    assert!(!following(&screen));
    assert!(!pressed(&mut screen, &key(KeyCode::PageUp, false)));
    assert_eq!("line 81", shown(&screen)[0]);
    assert!(!pressed(&mut screen, &key(KeyCode::End, false)));
    assert!(following(&screen));
    assert!(!pressed(&mut screen, &key(KeyCode::Home, false)));
    assert_eq!("line 0", shown(&screen)[0]);
    assert!(!pressed(&mut screen, &key(KeyCode::Down, false)));
    assert_eq!("line 1", shown(&screen)[0]);
    assert!(!pressed(&mut screen, &key(KeyCode::PageDown, false)));
    assert_eq!("line 10", shown(&screen)[0]);
    // A key that does nothing is nothing.
    assert!(!pressed(&mut screen, &key(KeyCode::F(1), false)));
    assert_eq!("line 10", shown(&screen)[0]);
}

#[test]
fn while_a_filter_is_typed_the_letters_are_its_and_esc_and_enter_end_it() {
    let mut screen = filled(30);
    // `w` turns wrapping over.
    assert!(!pressed(&mut screen, &key(KeyCode::Char('w'), false)));
    // `/` starts a filter: from then the letters go into it, and the arrows
    // do not move the screen.
    assert!(!pressed(&mut screen, &key(KeyCode::Char('/'), false)));
    for character in "qwx".chars() {
        assert!(!pressed(&mut screen, &key(KeyCode::Char(character), false)));
    }
    assert!(!pressed(&mut screen, &key(KeyCode::Up, false)));
    assert!(screen.is_typing());
    assert_eq!("line 21", shown(&screen)[0]);
    assert_eq!("/qwx   enter to filter · esc to cancel", status(&screen));
    assert!(!pressed(&mut screen, &key(KeyCode::Backspace, false)));
    assert_eq!("/qw   enter to filter · esc to cancel", status(&screen));
    // Enter puts it in force; Esc leaves the one in force.
    assert!(!pressed(&mut screen, &key(KeyCode::Enter, false)));
    assert!(!screen.is_typing());
    assert_eq!("nothing matches", screen.frame(false)[0]);
    assert!(!pressed(&mut screen, &key(KeyCode::Char('/'), false)));
    assert!(!pressed(&mut screen, &key(KeyCode::Esc, false)));
    assert!(!screen.is_typing());
    // Ctrl+C ends the viewer from a filter as well.
    assert!(!pressed(&mut screen, &key(KeyCode::Char('/'), false)));
    assert!(pressed(&mut screen, &key(KeyCode::Char('c'), true)));
}

/// `text` dim, as a terminal is told to show it.
fn dim(text: &str) -> String {
    format!("\x1b[2m{text}\x1b[0m")
}

/// `text` bold in the color of the SGR `code`, as a terminal is told to show it.
fn bold(code: &str, text: &str) -> String {
    format!("\x1b[1m\x1b[{code}m{text}\x1b[0m")
}
