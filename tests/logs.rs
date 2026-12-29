//! `rbm logs`: the viewer on a real terminal, under a pseudo-terminal that
//! gets the same keys a person would press, and the plain lines of a pipe,
//! with a stand-in for `journalctl` that speaks the JSON of the journal.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

use support::{END, ENTER, Pressed};

/// Page up, as a terminal sends it.
const PAGE_UP: &[u8] = b"\x1b[5~";

/// A workspace with the services `talker` and `listener`, and beside it a
/// `journalctl` that writes down what it was asked, in `journalctl.log`, and
/// answers with entries of the two services: forty lines, a warning, an
/// error, a message with a hyperlink and a color in it, and a long one;
/// with `--follow`, three more lines come slowly after.
fn workspace() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("ws");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(
        workspace.join("rbm.toml"),
        format!(
            "[systemd]\nunit_dir = \"{}\"\n\n[[services]]\nname = \"talker\"\ncommand = \"ros2 run demo talker\"\n\n[[services]]\nname = \"listener\"\ncommand = \"ros2 run demo listener\"\n",
            temp.path().join("units").display()
        ),
    )
    .unwrap();
    let asked = temp.path().join("journalctl.log");
    let journalctl = temp.path().join("journalctl");
    std::fs::write(&journalctl, journal_stand_in(&asked)).unwrap();
    std::fs::set_permissions(&journalctl, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(&asked, "").unwrap();
    (temp, workspace, journalctl, asked)
}

fn journal_stand_in(asked: &Path) -> String {
    let long = "L".repeat(150);
    format!(
        r#"#!/bin/sh
printf '%s\n' "$*" >> '{asked}'
i=0
while [ "$i" -lt 40 ]; do
  if [ $((i % 2)) -eq 0 ]; then unit=talker.service; else unit=listener.service; fi
  printf '{{"__REALTIME_TIMESTAMP":"%s","PRIORITY":"6","_SYSTEMD_UNIT":"%s","MESSAGE":"line %s"}}\n' $((1798500000000000 + i * 1000000)) "$unit" "$i"
  i=$((i + 1))
done
t=1798500040000000
printf '{{"__REALTIME_TIMESTAMP":"%s","PRIORITY":"4","_SYSTEMD_UNIT":"talker.service","MESSAGE":"careful now"}}\n' "$t"
printf '{{"__REALTIME_TIMESTAMP":"%s","PRIORITY":"3","_SYSTEMD_UNIT":"listener.service","MESSAGE":"it broke"}}\n' "$t"
printf '{{"__REALTIME_TIMESTAMP":"%s","PRIORITY":"6","_SYSTEMD_UNIT":"talker.service","MESSAGE":"see \\u001b]8;;https://example.com\\u001b\\\\docs\\u001b]8;;\\u001b\\\\ and \\u001b[31m'"red"'\\u001b[0m"}}\n' "$t"
printf '{{"__REALTIME_TIMESTAMP":"%s","PRIORITY":"6","_SYSTEMD_UNIT":"listener.service","MESSAGE":"{long}"}}\n' "$t"
case " $* " in
  *" --follow "*)
    n=0
    while [ "$n" -lt 3 ]; do
      sleep 0.4
      printf '{{"__REALTIME_TIMESTAMP":"%s","PRIORITY":"6","_SYSTEMD_UNIT":"talker.service","MESSAGE":"late %s"}}\n' $((t + n * 1000000)) "$n"
      n=$((n + 1))
    done
    ;;
esac
"#,
        asked = asked.display()
    )
}

/// `rbm` in `directory` with the stand-in for `journalctl`, as a script runs
/// it: without a terminal.
fn plain(directory: &Path, journalctl: &Path, arguments: &[&str]) -> Output {
    support::program()
        .args(arguments)
        .current_dir(directory)
        .env("RBM_JOURNALCTL", journalctl)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

/// Whether `line` is one a script can read: `HH:MM:SS`, a space, a service,
/// a space, and the message.
fn is_plain(line: &str) -> bool {
    let Some(time) = line.as_bytes().get(..8) else {
        return false;
    };
    let time = time.iter().enumerate().all(|(at, byte)| {
        if at == 2 || at == 5 {
            *byte == b':'
        } else {
            byte.is_ascii_digit()
        }
    });
    let rest = &line[8..];
    time && (rest.starts_with(" talker ") || rest.starts_with(" listener "))
}

#[test]
fn the_viewer_shows_each_line_with_its_service_and_follows_until_q() {
    if support::which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, workspace, journalctl, asked) = workspace();
    let journalctl = journalctl.to_str().unwrap();
    let variables = [("RBM_JOURNALCTL", journalctl)];
    let shown = support::pressing(
        &workspace,
        &variables,
        &["logs"],
        &[
            // The last lines are on the terminal, and the keys.
            Pressed {
                wait_for: Some("q quit"),
                keys: PAGE_UP,
            },
            // Scrolled back, the screen stands still: a page up shows the
            // lines before, and says that following is paused.
            Pressed {
                wait_for: Some("following paused"),
                keys: END,
            },
            // At the end again, a line that comes late is shown.
            Pressed {
                wait_for: Some("late 2"),
                keys: b"w",
            },
            // With wrapping off, the long line is one row, cut short: the
            // dots of the cut are dim.
            Pressed {
                wait_for: Some("\x1b[2m..."),
                keys: b"/",
            },
            Pressed {
                wait_for: Some("enter to filter"),
                keys: b"broke",
            },
            Pressed {
                wait_for: Some("/broke"),
                keys: ENTER,
            },
            // Only the lines that match are left, with the filter in the
            // status line; q ends the viewer.
            Pressed {
                wait_for: Some("/broke   "),
                keys: b"q",
            },
        ],
        Some("12 80"),
    );
    let text = String::from_utf8_lossy(&shown.bytes).into_owned();
    assert_eq!(Some(0), shown.code, "{text:?}");

    // The alternate screen is entered, and left again with the cursor shown:
    // the terminal is as it was.
    assert!(text.starts_with("\x1b[?1049h\x1b[?25l"), "{text:?}");
    assert!(text.ends_with("\x1b[?1049l\x1b[?25h"), "{text:?}");

    // A row is written where it belongs, from the first column: the first
    // line on the first row, the keys on the last one of the twelve, and
    // never on the first row in a column but the first.
    assert!(text.contains("\x1b[1;1H"), "{text:?}");
    assert!(text.contains("\x1b[12;1H"), "{text:?}");
    assert!(!text.contains("\x1b[1;2H"), "{text:?}");
    assert!(text.contains("\x1b[11;1H"), "{text:?}");

    // Each line says its service, bold in a color of its own; a warning is
    // yellow and an error red.
    for painted in [
        format!("\x1b[1m\x1b[36m{}\x1b[0m line 38", "talker"),
        format!("\x1b[1m\x1b[33m{}\x1b[0m line 39", "listener"),
        format!("\x1b[1m\x1b[33m{}\x1b[0m", "careful now"),
        format!("\x1b[1m\x1b[91m{}\x1b[0m", "it broke"),
    ] {
        assert!(
            text.contains(painted.as_str()),
            "{painted:?} not in {text:?}"
        );
    }
    // A line that was not on the first screen came with the page up, after
    // the last lines of the first one.
    assert!(text.find("line 39") < text.find("line 24"), "{text:?}");
    assert!(text.contains("line 34"), "{text:?}");
    assert!(
        text.find("following paused") < text.find("late 2"),
        "{text:?}"
    );

    // What a message carries of the terminal is shown as a terminal would
    // show it: the text of a hyperlink stays, and no escape of the message
    // reaches the terminal.
    assert!(text.contains("see docs and red"), "{text:?}");
    assert!(
        !text.contains("\x1b]8;") && !text.contains("\x1b[31m"),
        "{text:?}"
    );

    // The journal is asked once, for both services, following.
    assert_eq!(
        "--unit=talker.service --unit=listener.service --lines 100 --output=json --no-pager --follow",
        std::fs::read_to_string(&asked).unwrap().trim()
    );
}

#[test]
fn without_a_terminal_the_lines_are_plain_in_one_format() {
    let (_temp, workspace, journalctl, asked) = workspace();

    // The last lines, with `--recent`: one line each, time, service and
    // message, and nothing a terminal would act on.
    let recent = plain(&workspace, &journalctl, &["logs", "--recent"]);
    assert!(recent.status.success(), "{}", support::stderr(&recent));
    let text = support::stdout(&recent);
    assert!(!text.contains('\x1b'), "{text:?}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(44, lines.len(), "{text:?}");
    assert!(lines.iter().all(|line| is_plain(line)), "{text:?}");
    assert!(lines[40].ends_with(" talker careful now"), "{}", lines[40]);
    assert!(lines[41].ends_with(" listener it broke"), "{}", lines[41]);
    assert!(
        lines[42].ends_with(" talker see docs and red"),
        "{}",
        lines[42]
    );
    assert_eq!(
        "--unit=talker.service --unit=listener.service --lines 100 --output=json --no-pager",
        std::fs::read_to_string(&asked).unwrap().trim()
    );

    // Following, as a pipe gets it: the lines that come late too, until the
    // source ends.
    std::fs::write(&asked, "").unwrap();
    let followed = plain(&workspace, &journalctl, &["logs"]);
    assert!(followed.status.success(), "{}", support::stderr(&followed));
    let text = support::stdout(&followed);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(47, lines.len(), "{text:?}");
    assert!(lines.iter().all(|line| is_plain(line)), "{text:?}");
    assert!(lines[46].ends_with(" talker late 2"), "{}", lines[46]);
    assert!(
        std::fs::read_to_string(&asked)
            .unwrap()
            .trim()
            .ends_with("--follow")
    );

    // One service alone, and fewer lines.
    std::fs::write(&asked, "").unwrap();
    let one = plain(
        &workspace,
        &journalctl,
        &["logs", "listener", "--lines", "7"],
    );
    assert!(one.status.success(), "{}", support::stderr(&one));
    assert_eq!(
        "--unit=listener.service --lines 7 --output=json --no-pager --follow",
        std::fs::read_to_string(&asked).unwrap().trim()
    );
}

#[test]
fn a_source_that_fails_is_said_after_the_screen_is_gone() {
    if support::which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (temp, workspace, _journalctl, _asked) = workspace();
    // A journalctl that refuses: what it says is for the terminal, as before
    // the viewer, and its exit code is passed on.
    let refusing = temp.path().join("refusing");
    std::fs::write(
        &refusing,
        "#!/bin/sh\necho 'cannot read the journal' >&2\nexit 4\n",
    )
    .unwrap();
    std::fs::set_permissions(&refusing, std::fs::Permissions::from_mode(0o755)).unwrap();
    let variables = [("RBM_JOURNALCTL", refusing.to_str().unwrap())];
    let shown = support::pressing(
        &workspace,
        &variables,
        &["logs"],
        &[Pressed {
            wait_for: None,
            keys: b"",
        }],
        Some("12 80"),
    );
    let text = String::from_utf8_lossy(&shown.bytes).into_owned();
    assert_eq!(Some(4), shown.code, "{text:?}");
    // The screen is left first, and what the source said comes after it.
    let left = text
        .find("\x1b[?1049l\x1b[?25h")
        .expect("the alternate screen is left");
    let said = text
        .find("cannot read the journal")
        .expect("the error is said");
    assert!(left < said, "{text:?}");
}

/// A workspace under launchd with the services `talker` and `listener`, and
/// a log of two lines for one and of one for the other. Returns its
/// directory and the directory of the logs.
fn launchd_workspace() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("ws");
    let plists = temp.path().join("plists");
    let logs = temp.path().join("logs");
    for directory in [&workspace, &plists, &logs] {
        std::fs::create_dir_all(directory).unwrap();
    }
    std::fs::write(
        workspace.join("rbm.toml"),
        format!(
            "[launchd]\nplist_dir = \"{}\"\nlog_dir = \"{}\"\n\n[[services]]\nname = \"talker\"\ncommand = \"ros2 run demo talker\"\n\n[[services]]\nname = \"listener\"\ncommand = \"ros2 run demo listener\"\n",
            plists.display(),
            logs.display()
        ),
    )
    .unwrap();
    std::fs::write(logs.join("talker.log"), "first\nsecond\nthird\n").unwrap();
    std::fs::write(logs.join("listener.log"), "chattering\n").unwrap();
    (temp, workspace, logs)
}

/// Whether a process on this machine runs `tail` on `file`: read from the
/// command lines under `/proc`, where there are any.
fn tailed(file: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    let file = file.display().to_string();
    entries.flatten().any(|entry| {
        std::fs::read_to_string(entry.path().join("cmdline"))
            .map(|command| command.contains(&file))
            .unwrap_or(false)
    })
}

#[test]
fn under_launchd_the_viewer_shows_the_files_and_leaves_no_tail_behind() {
    if support::which("script").is_none() || support::which("tail").is_none() {
        eprintln!("skipped: script or tail is not installed");
        return;
    }
    let (_temp, workspace, logs) = launchd_workspace();
    let shown = support::pressing(
        &workspace,
        &[],
        &["logs"],
        &[Pressed {
            // The last lines of both files are on the terminal, each with
            // its service in its color; q ends the viewer.
            wait_for: Some("chattering"),
            keys: b"q",
        }],
        Some("12 80"),
    );
    let text = String::from_utf8_lossy(&shown.bytes).into_owned();
    assert_eq!(Some(0), shown.code, "{text:?}");
    for painted in [
        format!("\x1b[1m\x1b[36m{}\x1b[0m third", "talker"),
        format!("\x1b[1m\x1b[33m{}\x1b[0m chattering", "listener"),
    ] {
        assert!(text.contains(&painted), "{painted:?} not in {text:?}");
    }
    assert!(
        text.contains("\x1b[12;1H"),
        "the keys on the last row: {text:?}"
    );
    // The terminal is as it was, and the tails that followed the files are
    // gone with the viewer.
    assert!(text.ends_with("\x1b[?1049l\x1b[?25h"), "{text:?}");
    assert!(!tailed(&logs.join("talker.log")), "a tail is left behind");
    assert!(!tailed(&logs.join("listener.log")), "a tail is left behind");
}
