//! What the integration tests share. rbm runs on a real terminal, under a
//! pseudo-terminal that gets the same keys a person would press, or as a
//! plain program. Each test file takes what it needs from here.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

pub const ENTER: &[u8] = b"\r";
pub const DOWN: &[u8] = b"\x1b[B";
pub const SPACE: &[u8] = b" ";
pub const UP: &[u8] = b"\x1b[A";
pub const PAGE_DOWN: &[u8] = b"\x1b[6~";
pub const END: &[u8] = b"\x1b[F";
pub const HOME: &[u8] = b"\x1b[H";
pub const LEFT: &[u8] = b"\x1b[D";
pub const RIGHT: &[u8] = b"\x1b[C";
pub const DELETE: &[u8] = b"\x1b[3~";
pub const TAB: &[u8] = b"\t";
pub const ESC: &[u8] = b"\x1b";
pub const CTRL_C: &[u8] = b"\x03";

/// Where a program is, when this machine has it at all.
pub fn which(program: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|directory| directory.join(program))
            .find(|program| program.is_file())
    })
}

/// A `systemctl` that only writes down what it was asked, in `log`. Asked
/// what it knows of units, it answers what the file `systemctl.states` beside
/// the log says, as [`states_of`] writes it, and nothing where there is none:
/// no unit is known then, and every command runs as it would on a machine
/// that cannot say.
pub fn fake_systemctl(directory: &Path, log: &Path) {
    let path = directory.join("systemctl");
    let states = states_file(log);
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncase \"$1\" in show) if [ -f '{}' ]; then cat '{}'; fi;; esac\n",
            log.display(),
            states.display(),
            states.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(log, "").unwrap();
}

/// Where the stand-in for `systemctl` reads what it knows of units from.
pub fn states_file(log: &Path) -> PathBuf {
    log.with_extension("states")
}

/// A `systemctl` that keeps what it is asked, for a build that stops services
/// and the command that starts them again: as [`fake_systemctl`], and a unit
/// it stops is inactive from then on, and one it starts, restarts or enables
/// with `--now` active, in the file [`states_file`] names, which
/// [`states_of`] writes first. Without that file, it says nothing, as the
/// other does.
pub fn keeping_systemctl(directory: &Path, log: &Path) {
    let path = directory.join("systemctl");
    let states = states_file(log);
    std::fs::write(
        &path,
        format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> '{}'
states='{}'
[ -f "$states" ] || exit 0
keep() {{
  state=inactive
  [ "$1" != start ] && [ "$1" != restart ] && [ "$1" != enable ] || state=active
  shift
  awk -v state="$state" -v units="$*" 'BEGIN {{ n = split(units, w, " "); for (i = 1; i <= n; i++) want[w[i]] = 1 }}
    /^Id=/ {{ id = substr($0, 4) }}
    /^ActiveState=/ {{ if (id in want) {{ print "ActiveState=" state; next }} }}
    {{ print }}' "$states" > "$states.new" && mv "$states.new" "$states"
}}
case "$1" in
show) cat "$states" ;;
stop | start | restart) keep "$@" ;;
enable | disable) [ "$2" != --now ] || keep "$@" ;;
esac
"#,
            log.display(),
            states.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(log, "").unwrap();
}

/// Where the stand-in for `launchctl` keeps the domain: a file per service in
/// it, with how it is, and `.disabled` with those kept from the boot.
pub fn launchd_state(directory: &Path) -> PathBuf {
    directory.join("launchd")
}

/// A `launchctl` that only writes down what it was asked, in `log`, and keeps
/// what it was asked in the directory [`launchd_state`] names: a service it
/// bootstraps is `running` until it is taken out, and whether it is disabled.
/// `print` answers as launchctl does, and where there is no such service says
/// so, with the code launchctl exits with.
pub fn fake_launchctl(directory: &Path, log: &Path) {
    let path = directory.join("launchctl");
    let state = launchd_state(directory);
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        &path,
        format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
state='{state}'
case "$1" in
print)
  label="${{2#system/}}"
  if [ ! -f "$state/$label" ]; then
    printf 'Could not find service "%s" in domain for system\n' "$label" >&2
    exit 113
  fi
  printf 'system/%s = {{\n\tactive count = 1\n' "$label"
  read -r how code <"$state/$label"
  case "$how" in
  running) printf '\tstate = running\n\tlast exit code = 0\n' ;;
  signalled) printf '\tstate = exited\n\tlast terminating signal = Kill\n' ;;
  *) printf '\tstate = exited\n\tlast exit code = %s\n' "${{code:-0}}" ;;
  esac
  printf '}}\n'
  ;;
print-disabled)
  printf 'disabled services = {{\n'
  if [ -f "$state/.disabled" ]; then
    while IFS= read -r label; do printf '\t"%s" => disabled\n' "$label"; done <"$state/.disabled"
  fi
  printf '}}\n'
  ;;
bootstrap)
  label="$(basename "$3" .plist)"
  printf 'running\n' >"$state/$label"
  ;;
bootout) rm -f "$state/${{2#system/}}" ;;
enable)
  label="${{2#system/}}"
  if [ -f "$state/.disabled" ]; then
    grep -vxF -- "$label" "$state/.disabled" >"$state/.disabled.new" || true
    mv "$state/.disabled.new" "$state/.disabled"
  fi
  ;;
disable)
  label="${{2#system/}}"
  touch "$state/.disabled"
  grep -qxF -- "$label" "$state/.disabled" || printf '%s\n' "$label" >>"$state/.disabled"
  ;;
*) printf 'the stand-in for launchctl knows no: %s\n' "$*" >&2; exit 1 ;;
esac
"#,
            log = log.display(),
            state = state.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(log, "").unwrap();
}

/// What the stand-in for `launchctl` has in its domain from now on, each
/// service as its label with how it is: `running`, `exited 1` or `signalled`.
/// What is left out is not in the domain.
pub fn launchd_says(directory: &Path, services: &[(&str, &str)]) {
    let state = launchd_state(directory);
    let kept = std::fs::read(state.join(".disabled")).unwrap_or_default();
    std::fs::remove_dir_all(&state).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join(".disabled"), kept).unwrap();
    for (label, how) in services {
        std::fs::write(state.join(label), format!("{how}\n")).unwrap();
    }
}

/// The services the stand-in for `launchctl` keeps from the boot, by label.
pub fn kept_from_boot(directory: &Path) -> Vec<String> {
    std::fs::read_to_string(launchd_state(directory).join(".disabled"))
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// What `systemctl show` says of units, each as `(unit, active, enabled)`,
/// where `active` is `active`, `inactive` or `failed`, and `enabled` is
/// `enabled`, `disabled` or empty for a unit it does not know.
pub fn states_of(units: &[(&str, &str, &str)]) -> String {
    units
        .iter()
        .map(|(unit, active, enabled)| {
            let loaded = if enabled.is_empty() { "not-found" } else { "loaded" };
            format!(
                "Id={unit}\nDescription={unit}\nLoadState={loaded}\nActiveState={active}\nSubState=dead\nUnitFileState={enabled}\n\n"
            )
        })
        .collect()
}

/// Run `rbm` in `directory` under a pseudo-terminal, with `variables` in its
/// environment. Once the terminal has shown `wait_for` (after a moment, when
/// there is nothing to wait for) `keys` are pressed. Returns what the
/// terminal showed, without its escape sequences. A process that is still
/// waiting after a minute is stopped, and what it showed is returned.
pub fn on_a_terminal(
    directory: &Path,
    variables: &[(&str, &str)],
    arguments: &[&str],
    wait_for: Option<&str>,
    keys: &[u8],
) -> String {
    plain(&String::from_utf8_lossy(
        &on_the_terminal(directory, variables, arguments, wait_for, keys, None).bytes,
    ))
}

/// What a run on a pseudo-terminal showed, and how it ended.
pub struct Shown {
    /// Every byte the terminal received, its escape sequences included.
    pub bytes: Vec<u8>,
    /// The exit status of `rbm`; `None` when `script` does not pass it on.
    pub code: Option<i32>,
}

/// As [`on_a_terminal`], on a terminal of `size` rows by columns when given,
/// as `"24 80"`: without one, it is of whatever size the terminal of the test
/// has, which may be none. Returns what the terminal showed as it came.
pub fn on_the_terminal(
    directory: &Path,
    variables: &[(&str, &str)],
    arguments: &[&str],
    wait_for: Option<&str>,
    keys: &[u8],
    size: Option<&str>,
) -> Shown {
    pressing(
        directory,
        variables,
        arguments,
        &[Pressed { wait_for, keys }],
        size,
    )
}

/// Keys for [`pressing`], with what the terminal shows before they are
/// pressed: `wait_for` in what came after the keys before them, or, with
/// nothing to wait for, a frame that is whole.
#[derive(Debug, Clone, Copy)]
pub struct Pressed<'a> {
    pub wait_for: Option<&'a str>,
    pub keys: &'a [u8],
}

/// As [`on_the_terminal`], with `presses` one after the other, each once the
/// terminal has shown what it waits for. Keys that follow one another with
/// nothing between are read as one, as Esc and what comes right after it, so
/// a key that must be read on its own is a press of its own.
pub fn pressing(
    directory: &Path,
    variables: &[(&str, &str)],
    arguments: &[&str],
    presses: &[Pressed<'_>],
    size: Option<&str>,
) -> Shown {
    let program = env!("CARGO_BIN_EXE_rbm");
    let line = match size {
        Some(size) => {
            let (rows, columns) = size.split_once(' ').expect("rows by columns");
            format!(
                "stty rows {rows} cols {columns} && exec {program} {}",
                shell_words(arguments)
            )
        }
        None => format!("{program} {}", shell_words(arguments)),
    };
    // util-linux returns the exit status of the command with -e; the BSD
    // script of macOS has no such option.
    let util_linux = Command::new("script")
        .arg("--version")
        .output()
        .is_ok_and(|version| String::from_utf8_lossy(&version.stdout).contains("util-linux"));
    let mut script = Command::new("script");
    if util_linux {
        script.args(["-q", "-e", "-c", &line, "/dev/null"]);
    } else {
        script.args(["-q", "/dev/null", &line]);
    }
    for (key, value) in variables {
        script.env(key, value);
    }
    script.env("XDG_CACHE_HOME", cache());
    let mut child = script
        .current_dir(directory)
        .env("TERM", "xterm")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let shown = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));

    // One thread collects what the terminal shows, piece by piece; this one
    // acts on it.
    let collected = std::sync::Arc::clone(&shown);
    let reader = std::thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        loop {
            match stdout.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => collected.lock().unwrap().extend_from_slice(&buffer[..read]),
            }
        }
    });
    let started = std::time::Instant::now();
    // The presses made so far, and what the terminal had shown when the last
    // of them was made.
    let mut made = 0;
    let mut mark = 0;
    let mut seen = 0;
    let mut quiet = started;
    while !reader.is_finished() {
        if started.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            break;
        }
        if made == presses.len() {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        let (length, ready) = {
            let shown = shown.lock().unwrap();
            if shown.len() != seen {
                seen = shown.len();
                quiet = std::time::Instant::now();
            }
            let since = &shown[mark..];
            (
                shown.len(),
                match presses[made].wait_for {
                    Some(text) => since
                        .windows(text.len())
                        .any(|window| window == text.as_bytes()),
                    // With nothing to wait for, the program has had a moment
                    // to start; after a press, once what it drew is whole.
                    None if made == 0 => started.elapsed() > Duration::from_millis(1500),
                    None => mark < shown.len() && quiet.elapsed() > Duration::from_millis(300),
                },
            )
        };
        if ready {
            std::thread::sleep(Duration::from_millis(300));
            let _ = stdin.write_all(presses[made].keys);
            let _ = stdin.flush();
            mark = length;
            made += 1;
            quiet = std::time::Instant::now();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(stdin);
    let status = child.wait();
    let _ = reader.join();
    Shown {
        bytes: shown.lock().unwrap().clone(),
        // util-linux returns the status of the command; the BSD script of
        // macOS has no such option.
        code: util_linux
            .then(|| status.ok())
            .flatten()
            .and_then(|status| status.code()),
    }
}

/// What `rbm` keeps between runs, in a directory of the tests' own rather
/// than in the cache of whoever runs them.
fn cache() -> &'static Path {
    static CACHE: OnceLock<PathBuf> = OnceLock::new();
    CACHE.get_or_init(|| {
        let path = std::env::temp_dir().join(format!("rbm-tests-{}.cache", std::process::id()));
        let _ = std::fs::create_dir_all(&path);
        path
    })
}

/// Words as a shell takes them: only quotes and backslashes need care here.
fn shell_words(words: &[&str]) -> String {
    words
        .iter()
        .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The text of a terminal, without its escape sequences.
pub fn plain(shown: &str) -> String {
    let mut text = String::new();
    let mut characters = shown.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\x1b' {
            for code in characters.by_ref() {
                if code.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            text.push(character);
        }
    }
    text
}

/// A stretch of text between SGR escape sequences, as a terminal shows it.
pub fn painted(codes: &[&str], text: &str) -> String {
    let mut painted = String::new();
    for code in codes {
        painted.push_str("\x1b[");
        painted.push_str(code);
        painted.push('m');
    }
    painted.push_str(text);
    painted.push_str("\x1b[0m");
    painted
}

/// `rbm` as a command to run, to add to before it runs.
pub fn program() -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_rbm"));
    program.env("XDG_CACHE_HOME", cache());
    // What the shell of this test may name to be asked a password with: a
    // command that needs no root must not reach it.
    program.env_remove("SUDO_ASKPASS");
    program
}

/// rbm under a pseudo-terminal that is not its controlling terminal: stdin,
/// stdout and stderr are a terminal, as a tool that opens one for a command
/// gives, but there is none for `sudo` to open as `/dev/tty`. Returns what
/// the terminal showed, without its escape sequences. A process still running
/// after a minute is stopped, and what it showed is returned.
pub fn on_a_pty_without_a_terminal(
    directory: &Path,
    variables: &[(&str, &str)],
    arguments: &[&str],
) -> String {
    use std::os::unix::io::FromRawFd;
    use std::os::unix::process::CommandExt;
    use std::sync::mpsc;

    let mut master: libc::c_int = -1;
    let mut slave: libc::c_int = -1;
    // SAFETY: openpty writes the two descriptors; the rest are its defaults.
    let opened = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    assert_eq!(0, opened, "could not open a pseudo-terminal");

    let mut command = program();
    command
        .args(arguments)
        .current_dir(directory)
        .env("TERM", "xterm");
    for (key, value) in variables {
        command.env(key, value);
    }
    // SAFETY: called in the child between fork and exec, where only setsid
    // and dup2 run, on the descriptors of this function.
    unsafe {
        command.pre_exec(move || {
            // A session of its own, which no terminal controls; what the
            // process reads and writes stays the pseudo-terminal.
            libc::setsid();
            for descriptor in 0..3 {
                if libc::dup2(slave, descriptor) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut child = command.spawn().unwrap();
    // SAFETY: the descriptor openpty gave, closed once, here.
    unsafe { libc::close(slave) };

    let (sent, received) = mpsc::channel();
    // SAFETY: the descriptor openpty gave, closed by the file that takes it.
    std::thread::spawn(move || {
        let mut terminal = unsafe { std::fs::File::from_raw_fd(master) };
        let mut bytes = Vec::new();
        let _ = terminal.read_to_end(&mut bytes);
        sent.send(bytes).ok();
    });

    let started = std::time::Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if started.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // What is still on its way from a process that holds the terminal.
    let bytes = received
        .recv_timeout(Duration::from_secs(5))
        .unwrap_or_default();
    plain(&String::from_utf8_lossy(&bytes))
}

/// What a run printed on standard output.
pub fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// What a run printed on standard error.
pub fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Run `rbm` in `directory` with its input closed, as a script would.
pub fn rbm_run(directory: &Path, arguments: &[&str]) -> std::process::Output {
    unattended()
        .args(arguments)
        .current_dir(directory)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// Run `rbm` in `directory` with `input` on standard input, as a script would
/// answer it: a question comes numbered and takes its answer from there.
pub fn rbm_answered(directory: &Path, input: &str, arguments: &[&str]) -> std::process::Output {
    let mut command = unattended();
    command
        .args(arguments)
        .current_dir(directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

/// `rbm` in a session of its own, without a terminal to ask on even where
/// this test has one: otherwise a question would wait for a key. What is
/// asked of it is then left as nobody answered, as for a script.
pub fn unattended() -> Command {
    use std::os::unix::process::CommandExt;

    let mut command = program();
    // SAFETY: called in the child between fork and exec, where only `setsid`
    // runs; should that fail, the terminal this test has is kept.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    command
}

/// What `rbm` printed on standard output, with its input closed.
pub fn rbm(directory: &Path, arguments: &[&str]) -> String {
    String::from_utf8_lossy(&rbm_run(directory, arguments).stdout).into_owned()
}
