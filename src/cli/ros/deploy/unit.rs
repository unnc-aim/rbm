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

use std::path::PathBuf;

use crate::cli::ros::config::Unit;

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
    text.push_str(&format!(
        "ExecStart={} -lc {}\n",
        unit.shell.display(),
        shell_arguments(&unit.source_scripts, &unit.command)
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
/// systemd unquotes and expands `ExecStart` itself before Bash sees it, so
/// anything unusual goes through a double-quoted, escaped form. Plain paths
/// and commands keep the simpler single-quoted form.
pub fn shell_arguments(scripts: &[PathBuf], command: &str) -> String {
    let line = shell_line(scripts);
    // Between single quotes systemd still reads backslashes and `%`; the
    // quotes and the dollar of the line are left to Bash.
    let first = if simple(&line) {
        format!("'{line}'")
    } else {
        format!("\"{}\"", systemd_escape(&line))
    };
    // A dollar of the command is for Bash too, and goes in double quotes,
    // where systemd reads it from `$$`.
    let last = if simple(command) && !command.contains('$') {
        format!("'{command}'")
    } else {
        format!("\"{}\"", systemd_escape(command))
    };
    format!("{first} rbm {last}")
}

/// What the shell of a unit runs: the source scripts, then the command as it
/// was given, in a shell that takes its place.
fn shell_line(scripts: &[PathBuf]) -> String {
    let sources = scripts
        .iter()
        .map(|script| {
            let path = script.to_string_lossy();
            // Bash reads a quote, a dollar or a backslash between double quotes.
            let quoted = if path.contains(['"', '$', '\\', '`']) {
                shell_quote(&path)
            } else {
                format!("\"{path}\"")
            };
            format!("source {quoted} && ")
        })
        .collect::<String>();
    format!("{sources}exec bash -c \"$1\"")
}

/// Whether systemd takes `text` as it is between single quotes.
fn simple(text: &str) -> bool {
    !text
        .chars()
        .any(|character| matches!(character, '\'' | '\\' | '%' | '\t' | '\r' | '\n'))
}

/// Quote a word for Bash.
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
    use std::path::Path;

    use super::*;
    use uzers::os::unix::UserExt;

    use crate::cli::ros::config::{Policy, Workspace, runs_a_unit};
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
    /// shell when a unit can run its line, and bash otherwise.
    fn shell_of(account: &uzers::User) -> String {
        if runs_a_unit(Path::new(account.shell())) {
            account.shell().display().to_string()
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

    /// What the shell of a unit does with a command, without the login flag,
    /// which only says which startup files are read.
    fn bash(scripts: &[PathBuf], command: &str) -> std::process::Output {
        std::process::Command::new("/bin/bash")
            .arg("-c")
            .arg(shell_line(scripts))
            .arg("rbm")
            .arg(command)
            .output()
            .expect("bash runs the line")
    }

    #[test]
    fn a_command_is_a_line_as_it_would_be_typed() {
        for (command, expected) in [
            ("FOO=bar printenv FOO", "bar\n"),
            ("export X=1; Y=2 printenv Y X", "2\n1\n"),
            ("cd / && pwd", "/\n"),
            ("echo one | tr o 0", "0ne\n"),
            ("echo \"a b\"", "a b\n"),
            ("echo 'a b'", "a b\n"),
        ] {
            let output = bash(&[], command);
            assert!(output.status.success(), "{command}: {output:?}");
            assert_eq!(
                expected,
                String::from_utf8_lossy(&output.stdout),
                "{command}"
            );
        }

        // A plain program takes the place of both shells: it is the process
        // the unit started, the one the signals of systemd go to.
        let output = bash(&[], "sh -c 'echo $PPID'");
        assert_eq!(
            format!("{}\n", std::process::id()),
            String::from_utf8_lossy(&output.stdout)
        );
    }

    #[test]
    fn a_command_runs_once_the_source_scripts_were_sourced_and_only_then() {
        let root = TempDir::new().unwrap();
        std::fs::write(root.path().join("ok.sh"), "export FROM_SETUP=1\n").unwrap();
        std::fs::write(root.path().join("broken.sh"), "false\n").unwrap();
        std::fs::create_dir(root.path().join("it's dir")).unwrap();
        std::fs::write(root.path().join("it's dir/quoted.sh"), "export QUOTED=1\n").unwrap();

        let scripts = [
            root.path().join("ok.sh"),
            root.path().join("it's dir/quoted.sh"),
        ];
        let output = bash(&scripts, "printenv FROM_SETUP QUOTED");
        assert!(output.status.success(), "{output:?}");
        assert_eq!("1\n1\n", String::from_utf8_lossy(&output.stdout));

        let broken = [root.path().join("broken.sh"), scripts[0].clone()];
        let output = bash(&broken, "echo ran");
        assert!(!output.status.success());
        assert_eq!("", String::from_utf8_lossy(&output.stdout));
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
