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
        shell_argument(&unit.setup, &unit.command)
    ));
    for line in &unit.options {
        text.push_str(line);
        text.push('\n');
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

/// The last word of `ExecStart`: sources the setup scripts, then runs the
/// command, in a form that survives systemd's own parsing of the line.
///
/// systemd unquotes and expands `ExecStart` itself before Bash sees it, so
/// anything unusual goes through a double-quoted, escaped form. Plain paths
/// and commands keep the simpler single-quoted form.
pub fn shell_argument(scripts: &[PathBuf], command: &str) -> String {
    let command = format!("exec {command}");
    let plain_command = !command
        .chars()
        .any(|character| matches!(character, '\'' | '\\' | '$' | '%' | '\t' | '\r' | '\n'));
    let plain_scripts = !scripts.iter().any(|script| {
        script.to_string_lossy().chars().any(|character| {
            matches!(
                character,
                '\'' | '"' | '\\' | '$' | '%' | '\t' | '\r' | '\n'
            )
        })
    });
    if plain_command && plain_scripts {
        let sources = scripts
            .iter()
            .map(|script| format!("source \"{}\" && ", script.display()))
            .collect::<String>();
        return format!("'{sources}{command}'");
    }

    let mut text = String::new();
    for script in scripts {
        text.push_str(&format!(
            "source {} && ",
            shell_quote(&script.to_string_lossy())
        ));
    }
    text.push_str(&command);
    format!("\"{}\"", systemd_escape(&text))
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
    use super::*;
    use crate::cli::ros::config::{Policy, Workspace};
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
            "[[service]]\nname = \"talker\"\ncommand = \"ros2 run demo talker\"\ndescription = \"Talker\"\n",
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
        let unit = unit("[[service]]\nname = \"a\"\ncommand = \"a\"\n");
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
[runtime]
user = "ros"
group = "ros"
home = "/home/ros"
restart = "always"
restart_sec = 5
setup = ["/opt/ros/jazzy/setup.bash"]

[environment]
ROS_DOMAIN_ID = 42
RCUTILS_CONSOLE_OUTPUT_FORMAT = "message"

[[service]]
name = "chassis"
command = "ros2 launch chassis bringup.launch.py"
description = "Chassis controller"
requires = ["power"]
options = ["CPUAffinity=1 2"]
environment = { ROS_DOMAIN_ID = 7, RUST_LOG = "a b" }
start = "manual"

[[service]]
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
                "WorkingDirectory={}\nEnvironment=HOME=/home/ros\nEnvironment=ROS_DOMAIN_ID=7\nEnvironment=RCUTILS_CONSOLE_OUTPUT_FORMAT=message\nEnvironment=\"RUST_LOG=a b\"\nExecStart=/bin/bash -lc 'source \"/opt/ros/jazzy/setup.bash\" && exec ros2 launch chassis bringup.launch.py'\nCPUAffinity=1 2\nRestart=always\nRestartSec=5\n\n[Install]\nWantedBy=multi-user.target\n",
                unit.directory.display()
            )),
            "{text}"
        );
        assert_eq!(Policy::Manual, unit.start);
    }

    #[test]
    fn a_service_that_sets_its_own_restart_writes_it_over_the_runtime() {
        let unit = unit(
            "[runtime]\nrestart = \"always\"\nrestart_sec = 3\n\n[[service]]\nname = \"b\"\ncommand = \"b\"\nrestart = \"on-abnormal\"\nrestart_sec = 10\n",
        );
        let text = body(&unit);
        assert!(
            text.contains("Restart=on-abnormal\nRestartSec=10\n"),
            "{text}"
        );
    }

    #[test]
    fn a_service_without_a_group_and_a_home_leaves_them_to_systemd() {
        let unit = unit("[[service]]\nname = \"a\"\ncommand = \"a\"\n");
        let text = body(&unit);
        assert!(text.contains("User=root\nWorkingDirectory="), "{text}");
        assert!(!text.contains("Group="), "{text}");
        assert!(text.contains("Environment=HOME=/root"), "{text}");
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
