//! The systemd unit file of one service, and what rbm writes into it to know
//! it again.
//!
//! A unit file says where it came from in its first line, and carries a
//! checksum of the rest in its last:
//!
//! ```ini
//! # Managed by rbm from /home/ros/robot/rbm.toml
//! [Unit]
//! …
//! # rbm checksum: 9f3a1c2b7d8e9f0a
//! ```
//!
//! With that, the unit directory is the only place rbm keeps state: a scan
//! says which units are rbm's and which file declares each, and the checksum
//! says whether a file is still as it was written.

use std::path::{Path, PathBuf};

use crate::cli::ros::config::{Dialect, Unit, dialect_of};

const MANAGED: &str = "# Managed by rbm from ";
const CHECKSUM: &str = "# rbm checksum: ";

/// The unit as systemd reads it, without the two lines of rbm.
pub fn body(unit: &Unit) -> String {
    let mut text = String::new();
    text.push_str("[Unit]\n");
    text.push_str(&format!("Description={}\n", unit.summary()));
    if !unit.requires.is_empty() {
        text.push_str(&format!("Requires={}\n", unit.requires.join(" ")));
    }
    let after = std::iter::once("network-online.target")
        .chain(unit.requires.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    text.push_str(&format!("After={after}\n"));
    text.push_str("Wants=network-online.target\n");

    text.push_str("\n[Service]\n");
    text.push_str("Type=simple\n");
    text.push_str(&format!("User={}\n", unit.user));
    // Without a group, systemd takes the primary one of the user.
    if let Some(group) = &unit.group {
        text.push_str(&format!("Group={group}\n"));
    }
    text.push_str(&format!("WorkingDirectory={}\n", unit.directory.display()));
    if let Some(home) = &unit.home {
        text.push_str(&format!(
            "Environment={}\n",
            assignment("HOME", &home.to_string_lossy())
        ));
    }
    for (key, value) in &unit.environment {
        text.push_str(&format!("Environment={}\n", assignment(key, value)));
    }
    // A shell the line cannot be written for gets the POSIX one, which every
    // shell in the family of Bourne reads.
    let arguments = shell_arguments(
        &unit.source_scripts,
        &unit.command,
        dialect_of(&unit.shell).unwrap_or(Dialect::Dot),
    );
    text.push_str(&format!(
        "ExecStart={} -lc {arguments}\n",
        unit.shell.display()
    ));
    for (key, value) in &unit.options {
        text.push_str(&format!("{key}={value}\n"));
    }
    text.push_str(&format!(
        "Restart={}\nRestartSec={}\n",
        unit.restart, unit.restart_sec
    ));

    text.push_str("\n[Install]\n");
    text.push_str(&format!("WantedBy={}\n", unit.wanted_by));
    text
}

/// The complete unit file: the body between the two lines of rbm.
pub fn render(unit: &Unit) -> String {
    let body = body(unit);
    format!(
        "{MANAGED}{}\n{body}{CHECKSUM}{}\n",
        unit.origin.display(),
        checksum(&body)
    )
}

/// A 64-bit FNV-1a of `text`, as sixteen hexadecimal digits. It only has to
/// tell a file rbm wrote from one that somebody changed since.
pub fn checksum(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// What a unit file on disk says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnDisk {
    /// The file rbm wrote it from, when rbm wrote it.
    pub origin: Option<PathBuf>,
    /// Whether it is still exactly as it was written.
    pub intact: bool,
}

pub fn inspect(text: &str) -> OnDisk {
    let Some(rest) = text.strip_prefix(MANAGED) else {
        return OnDisk {
            origin: None,
            intact: false,
        };
    };
    let (origin, body) = match rest.split_once('\n') {
        Some((origin, body)) => (origin, body),
        None => (rest, ""),
    };
    let origin = PathBuf::from(origin.trim_end_matches('\r'));
    let Some((written, sum)) = body.rsplit_once(CHECKSUM) else {
        return OnDisk {
            origin: Some(origin),
            intact: false,
        };
    };
    let intact = sum.trim_end_matches(['\n', '\r']) == checksum(written);
    OnDisk {
        origin: Some(origin),
        intact,
    }
}

/// A `KEY=value` for `Environment=`, quoted unless it is a plain word.
/// Inside the quotes, systemd only reads backslashes and quotes.
fn assignment(key: &str, value: &str) -> String {
    let plain = !value.is_empty()
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_./:,@+-=".contains(character));
    if plain {
        format!("{key}={value}")
    } else {
        let mut escaped = String::with_capacity(value.len());
        for character in value.chars() {
            match character {
                '\\' => escaped.push_str("\\\\"),
                '"' => escaped.push_str("\\\""),
                '\n' => escaped.push_str("\\n"),
                character => escaped.push(character),
            }
        }
        format!("\"{key}={escaped}\"")
    }
}

/// The words `ExecStart` gives the shell: a login shell sources the scripts
/// and hands the command on to a shell of its own, which takes its place. So
/// the command is a line as it would be typed, with a variable in front of
/// it, a `cd` or a pipe, and a plain program ends up as the main process of
/// the unit, where the signals of systemd reach it.
///
/// The line is written in the dialect of the shell. systemd unquotes and
/// expands `ExecStart` itself before the shell sees it, so anything unusual
/// goes through a double-quoted, escaped form. Plain paths and commands keep
/// the simpler single-quoted form.
pub fn shell_arguments(scripts: &[PathBuf], command: &str, dialect: Dialect) -> String {
    let (line, word) = words(scripts, command, dialect);
    let Some(command) = word else {
        return between(&line, false);
    };
    format!("{} rbm {}", between(&line, false), between(&command, true))
}

/// A word for `ExecStart`: between single quotes when systemd reads nothing
/// in it, and between double quotes, escaped, otherwise. systemd reads
/// backslashes, `%` and a `${NAME}` of the unit between single quotes too. The
/// line carries only `$1`, which is no variable of a unit; a dollar of the
/// command is for the shell that runs it, so the command goes between double
/// quotes, where systemd reads it from `$$`.
fn between(word: &str, dollar: bool) -> String {
    if simple(word) && !(dollar && word.contains('$')) {
        format!("'{word}'")
    } else {
        format!("\"{}\"", systemd_escape(word))
    }
}

/// What the shell of a unit runs, in its dialect: the line, and the command
/// when the shell takes it as the word after the line.
fn words(scripts: &[PathBuf], command: &str, dialect: Dialect) -> (String, Option<String>) {
    let sources = scripts
        .iter()
        .map(|script| format!("{} {} && ", dialect.read(), quoted(script, dialect)))
        .collect::<String>();
    let (end, word) = dialect.hand_over(command);
    (format!("{sources}{end}"), word)
}

/// A script as the shell reads its path literally: between double quotes,
/// unless one of them would be read; then between single quotes, escaped the
/// way the dialect reads them.
fn quoted(script: &Path, dialect: Dialect) -> String {
    let path = script.to_string_lossy();
    // A quote, a dollar, a backslash or a backtick is read between double
    // quotes, by every shell here.
    if !path.contains(['"', '$', '\\', '`']) {
        return format!("\"{path}\"");
    }
    match dialect {
        Dialect::Fish => fish_quote(&path),
        Dialect::Source | Dialect::Dot => shell_quote(&path),
    }
}

impl Dialect {
    /// The word that reads a script.
    fn read(self) -> &'static str {
        match self {
            Dialect::Source | Dialect::Fish => "source",
            Dialect::Dot => ".",
        }
    }

    /// The end of the line, and the command when it travels as the word after
    /// the line. Bash and the POSIX shells read it from their first parameter,
    /// as it was written; Fish has no parameter to give, so the command is in
    /// the line, in single quotes.
    fn hand_over(self, command: &str) -> (String, Option<String>) {
        match self {
            Dialect::Source | Dialect::Dot => (
                String::from("exec bash -c \"$1\""),
                Some(command.to_string()),
            ),
            Dialect::Fish => (format!("exec bash -c {}", fish_quote(command)), None),
        }
    }
}

/// Whether systemd takes `text` as it is between single quotes.
fn simple(text: &str) -> bool {
    !text
        .chars()
        .any(|character| matches!(character, '\'' | '\\' | '%' | '\t' | '\r' | '\n'))
}

/// Quote a word for the POSIX shells and Bash.
fn shell_quote(text: &str) -> String {
    let safe = |character: char| {
        character.is_ascii_alphanumeric()
            || matches!(
                character,
                '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-'
            )
    };
    if !text.is_empty() && text.chars().all(safe) {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\"'\"'"))
    }
}

/// Quote a word for Fish: between single quotes, where a backslash and a
/// single quote are the only characters that need one.
fn fish_quote(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for character in text.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '\'' => quoted.push_str("\\'"),
            other => quoted.push(other),
        }
    }
    quoted.push('\'');
    quoted
}

/// Escape a string for the double-quoted form systemd parses.
fn systemd_escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            '$' => escaped.push_str("$$"),
            '%' => escaped.push_str("%%"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use uzers::os::unix::UserExt;

    use crate::cli::ros::config::{Dialect, Policy, Workspace, dialect_of};
    use tempfile::TempDir;

    fn unit(text: &str) -> Unit {
        let root = TempDir::new().unwrap();
        let path = root.path().join("rbm.toml");
        std::fs::write(&path, text).unwrap();
        Workspace::open(&path).unwrap().units().remove(0)
    }

    #[test]
    fn a_unit_file_is_the_body_between_two_lines_of_rbm() {
        let unit = unit(
            "[[services]]\nname = \"talker\"\ncommand = \"ros2 run demo talker\"\ndescription = \"Talker\"\n",
        );
        let rendered = render(&unit);
        let mut lines = rendered.lines();

        assert_eq!(
            Some(format!("# Managed by rbm from {}", unit.origin.display()).as_str()),
            lines.next()
        );
        assert_eq!(Some("[Unit]"), lines.next());
        assert_eq!(Some("Description=Talker"), lines.next());
        assert_eq!(
            Some(format!("# rbm checksum: {}", checksum(&body(&unit))).as_str()),
            rendered.lines().last()
        );

        let on_disk = inspect(&rendered);
        assert_eq!(Some(unit.origin.clone()), on_disk.origin);
        assert!(on_disk.intact);
    }

    #[test]
    fn a_unit_that_was_touched_is_not_intact_and_one_of_another_tool_is_not_rbm_s() {
        let unit = unit("[[services]]\nname = \"a\"\ncommand = \"a\"\n");
        let rendered = render(&unit);

        let touched = rendered.replace("Type=simple", "Type=exec");
        assert!(!inspect(&touched).intact);

        let foreign = "Type=simple\n";
        let on_disk = inspect(foreign);
        assert_eq!(None, on_disk.origin);
        assert!(!on_disk.intact);
    }

    #[test]
    fn the_body_follows_the_layout_of_the_unit_files() {
        let unit = unit(
            r#"
[default]
user = "ros"
group = "ros"
home = "/home/ros"
restart = "always"
restart_sec = 5
shell = "/bin/bash"
source_scripts = ["/opt/ros/jazzy/setup.bash"]
environment = { ROS_DOMAIN_ID = 42, RCUTILS_CONSOLE_OUTPUT_FORMAT = "message" }

[[services]]
name = "chassis"
command = "ros2 launch chassis bringup.launch.py"
description = "Chassis controller"
requires = ["power"]
options = { CPUAffinity = "1 2", Nice = -5 }
environment = { ROS_DOMAIN_ID = 7, RUST_LOG = "a b" }
start = "manual"

[[services]]
name = "power"
command = "ros2 run power on"
"#,
        );
        let expected = concat!(
            "[Unit]\n",
            "Description=Chassis controller\n",
            "Requires=power.service\n",
            "After=network-online.target power.service\n",
            "Wants=network-online.target\n",
            "\n[Service]\n",
            "Type=simple\n",
            "User=ros\n",
            "Group=ros\n",
            "WorkingDirectory=",
        );
        let text = body(&unit);
        assert!(text.starts_with(expected), "{text}");
        assert!(
            text.contains(&format!(
                "WorkingDirectory={}\nEnvironment=HOME=/home/ros\nEnvironment=ROS_DOMAIN_ID=7\nEnvironment=RCUTILS_CONSOLE_OUTPUT_FORMAT=message\nEnvironment=\"RUST_LOG=a b\"\nExecStart=/bin/bash -lc 'source \"/opt/ros/jazzy/setup.bash\" && exec bash -c \"$1\"' rbm 'ros2 launch chassis bringup.launch.py'\nCPUAffinity=1 2\nNice=-5\nRestart=always\nRestartSec=5\n\n[Install]\nWantedBy=multi-user.target\n",
                unit.directory.display()
            )),
            "{text}"
        );
        assert_eq!(Policy::Manual, unit.start);
    }

    #[test]
    fn a_service_that_sets_its_own_restart_writes_it_over_the_default() {
        let unit = unit(
            "[default]\nrestart = \"always\"\nrestart_sec = 3\n\n[[services]]\nname = \"b\"\ncommand = \"b\"\nrestart = \"on-abnormal\"\nrestart_sec = 10\n",
        );
        let text = body(&unit);
        assert!(
            text.contains("Restart=on-abnormal\nRestartSec=10\n"),
            "{text}"
        );
    }

    /// The name of the primary group of `user`.
    fn group_of(user: &uzers::User) -> String {
        uzers::get_group_by_gid(user.primary_group_id())
            .map(|group| group.name().to_string_lossy().into_owned())
            .unwrap()
    }

    /// The shell a unit of `account` runs with when none is named: its login
    /// shell when the line of a unit can be written for it, and bash otherwise.
    fn shell_of(account: &uzers::User) -> String {
        let login = PathBuf::from(account.shell());
        if dialect_of(&login).is_some() {
            login.display().to_string()
        } else {
            "/bin/bash".to_string()
        }
    }

    #[test]
    fn a_service_without_an_account_of_its_own_runs_as_whoever_runs_rbm() {
        let unit = unit("[[services]]\nname = \"a\"\ncommand = \"a\"\n");
        // Whoever runs rbm, and the user who asked for root when root does.
        let sudo_user = std::env::var("SUDO_USER")
            .ok()
            .filter(|_| uzers::get_effective_uid() == 0);
        let user = sudo_user.unwrap_or_else(|| {
            uzers::get_user_by_uid(uzers::get_effective_uid())
                .map(|user| user.name().to_string_lossy().into_owned())
                .expect("the user who runs the tests is known")
        });
        assert_eq!(user, unit.user);
        let account = uzers::get_user_by_name(&user).expect("a known user");
        let text = body(&unit);
        assert!(
            text.contains(&format!("User={user}\nGroup={}\n", group_of(&account))),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "Environment=HOME={}\n",
                account.home_dir().display()
            )),
            "{text}"
        );
        assert!(
            text.contains(&format!("ExecStart={} -lc ", shell_of(&account))),
            "{text}"
        );
    }

    #[test]
    fn a_named_account_brings_its_group_its_home_and_its_shell() {
        let unit =
            unit("[default]\nuser = \"root\"\n\n[[services]]\nname = \"a\"\ncommand = \"a\"\n");
        let root = uzers::get_user_by_name("root").expect("root is on every machine");
        let text = body(&unit);
        assert!(
            text.contains(&format!(
                "User=root\nGroup={}\nWorkingDirectory=",
                group_of(&root)
            )),
            "{text}"
        );
        assert!(
            text.contains(&format!("Environment=HOME={}\n", root.home_dir().display())),
            "{text}"
        );
        assert!(
            text.contains(&format!("ExecStart={} -lc ", shell_of(&root))),
            "{text}"
        );
    }

    #[test]
    fn a_command_stays_whole_between_the_quotes_of_systemd() {
        // A quote is passed on between single quotes; a dollar takes the
        // double-quoted form, where systemd reads it from `$$`.
        let quoted = unit("[[services]]\nname = \"a\"\ncommand = \"echo \\\"a b\\\"\"\n");
        assert!(
            body(&quoted).contains("-lc 'exec bash -c \"$1\"' rbm 'echo \"a b\"'\n"),
            "{}",
            body(&quoted)
        );

        let unit = unit(
            "[[services]]\nname = \"a\"\nsource_scripts = [\"/opt/ros foxy/setup.bash\", \"/home/a$b/setup.bash\"]\ncommand = \"PYTHONPATH=$PWD/patch:$PYTHONPATH ros2 launch a b.launch.py\"\n",
        );
        let text = body(&unit);
        assert!(
            text.contains(
                "ExecStart=/bin/bash -lc \"source \\\"/opt/ros foxy/setup.bash\\\" && source '/home/a$$b/setup.bash' && exec bash -c \\\"$$1\\\"\" rbm "
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "rbm \"PYTHONPATH=$$PWD/patch:$$PYTHONPATH ros2 launch a b.launch.py\"\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn the_line_of_a_unit_is_written_in_the_dialect_of_its_shell() {
        // Bash reads `source` and a POSIX shell `.` only; both take the command
        // as the word after the line. Fish has no parameter to take it with:
        // the command is in the line, in single quotes, and the line goes
        // between double quotes for systemd.
        let text = "[default]\nshell = \"SHELL\"\nsource_scripts = [\"/opt/ros/jazzy/setup.DIALECT\"]\n\n[[services]]\nname = \"a\"\ncommand = \"ros2 launch chassis bringup.launch.py\"\n";
        for (shell, script, line) in [
            (
                "/bin/bash",
                "bash",
                "'source \"/opt/ros/jazzy/setup.bash\" && exec bash -c \"$1\"' rbm 'ros2 launch chassis bringup.launch.py'",
            ),
            (
                "/bin/sh",
                "sh",
                "'. \"/opt/ros/jazzy/setup.sh\" && exec bash -c \"$1\"' rbm 'ros2 launch chassis bringup.launch.py'",
            ),
            (
                "/usr/bin/fish",
                "fish",
                "\"source \\\"/opt/ros/jazzy/setup.fish\\\" && exec bash -c 'ros2 launch chassis bringup.launch.py'\"",
            ),
            // A shell the line cannot be written for gets the POSIX one.
            (
                "/bin/tcsh",
                "fish",
                "'. \"/opt/ros/jazzy/setup.fish\" && exec bash -c \"$1\"' rbm 'ros2 launch chassis bringup.launch.py'",
            ),
        ] {
            let unit = unit(&text.replace("SHELL", shell).replace("DIALECT", script));
            let body = body(&unit);
            assert!(
                body.contains(&format!("ExecStart={shell} -lc {line}\n")),
                "{body}"
            );
        }
    }

    #[test]
    fn a_command_stays_whole_inside_the_line_of_fish() {
        // A single quote is escaped for Fish, a backslash for Fish and then
        // for systemd, a dollar and a percent for systemd only.
        let scripts = [PathBuf::from("/opt/ros j$zzy/\\setup.fish")];
        let (line, word) = words(&scripts, "echo 'a b' \\c $HOME 100%", Dialect::Fish);
        assert_eq!(
            "source '/opt/ros j$zzy/\\\\setup.fish' && exec bash -c 'echo \\'a b\\' \\\\c $HOME 100%'",
            line
        );
        assert_eq!(None, word);
        assert_eq!(
            "\"source '/opt/ros j$$zzy/\\\\\\\\setup.fish' && exec bash -c 'echo \\\\'a b\\\\' \\\\\\\\c $$HOME 100%%'\"",
            between(&line, false)
        );
    }

    /// What the shell of a unit does with a command, without the login flag,
    /// which only says which startup files are read: the line, and the command
    /// after it when the shell takes it that way.
    fn run(
        shell: &str,
        dialect: Dialect,
        scripts: &[PathBuf],
        command: &str,
    ) -> std::process::Output {
        let (line, word) = words(scripts, command, dialect);
        let mut process = std::process::Command::new(shell);
        process.arg("-c").arg(line);
        if let Some(command) = word {
            process.arg("rbm").arg(command);
        }
        process.output().expect("the shell runs the line")
    }

    /// The shells of every dialect this machine has, with a script of its own
    /// for each. Fish only where it is installed.
    fn shells() -> Vec<(&'static str, Dialect, &'static str)> {
        let mut shells = vec![
            ("/bin/bash", Dialect::Source, "export FROM_SETUP=1\n"),
            ("/bin/sh", Dialect::Dot, "export FROM_SETUP=1\n"),
        ];
        if std::process::Command::new("fish")
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
        {
            shells.push(("fish", Dialect::Fish, "set -gx FROM_SETUP 1\n"));
        }
        shells
    }

    #[test]
    fn a_command_is_a_line_as_it_would_be_typed() {
        for (shell, dialect, _) in shells() {
            for (command, expected) in [
                ("FOO=bar printenv FOO", "bar\n"),
                ("FOO=bar; echo $FOO", "bar\n"),
                ("export X=1; Y=2 printenv Y X", "2\n1\n"),
                ("cd / && pwd", "/\n"),
                ("cd /\npwd", "/\n"),
                ("echo one | tr o 0", "0ne\n"),
                ("echo \"a b\"", "a b\n"),
                ("echo 'a b'", "a b\n"),
                ("echo it\\'s \\\\ done", "it's \\ done\n"),
                ("echo $((1+2))", "3\n"),
            ] {
                let output = run(shell, dialect, &[], command);
                assert!(output.status.success(), "{shell}: {command}: {output:?}");
                assert_eq!(
                    expected,
                    String::from_utf8_lossy(&output.stdout),
                    "{shell}: {command}"
                );
            }

            // A plain program takes the place of both shells: it is the process
            // the unit started, the one the signals of systemd go to.
            let output = run(shell, dialect, &[], "sh -c 'echo $PPID'");
            assert_eq!(
                format!("{}\n", std::process::id()),
                String::from_utf8_lossy(&output.stdout),
                "{shell}"
            );
        }
    }

    #[test]
    fn a_command_runs_once_the_source_scripts_were_sourced_and_only_then() {
        for (shell, dialect, script) in shells() {
            let root = TempDir::new().unwrap();
            std::fs::write(root.path().join("first.sh"), script).unwrap();
            std::fs::write(root.path().join("broken.sh"), "false\n").unwrap();
            // A quote in one path, a dollar and a backslash in another.
            std::fs::create_dir(root.path().join("it's dir")).unwrap();
            std::fs::write(root.path().join("it's dir/second.sh"), script).unwrap();
            std::fs::create_dir(root.path().join("a$b\\c")).unwrap();
            std::fs::write(root.path().join("a$b\\c/third.sh"), script).unwrap();

            let scripts = [
                root.path().join("first.sh"),
                root.path().join("it's dir/second.sh"),
                root.path().join("a$b\\c/third.sh"),
            ];
            let output = run(shell, dialect, &scripts, "printenv FROM_SETUP");
            assert!(output.status.success(), "{shell}: {output:?}");
            assert_eq!("1\n", String::from_utf8_lossy(&output.stdout), "{shell}");

            let broken = [root.path().join("broken.sh"), scripts[0].clone()];
            let output = run(shell, dialect, &broken, "echo ran");
            assert!(!output.status.success(), "{shell}");
            assert_eq!("", String::from_utf8_lossy(&output.stdout), "{shell}");
        }
    }

    #[test]
    fn values_that_systemd_would_read_are_quoted() {
        assert_eq!("A=b", assignment("A", "b"));
        assert_eq!("\"A=\"", assignment("A", ""));
        assert_eq!("\"A=a b\"", assignment("A", "a b"));
        assert_eq!("\"A=a\\\"b\\\\c\"", assignment("A", "a\"b\\c"));
        assert_eq!("\"A=a\\nb\"", assignment("A", "a\nb"));
    }

    #[test]
    fn the_checksum_is_stable() {
        assert_eq!("cbf29ce484222325", checksum(""));
        assert_eq!("af63dc4c8601ec8c", checksum("a"));
        assert_eq!(16, checksum("anything").len());
    }
}
