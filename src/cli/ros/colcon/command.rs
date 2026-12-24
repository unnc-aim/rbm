//! The package a service's command runs. `ros2 run` and `ros2 launch` name
//! it, as ROS 1's `rosrun` and `roslaunch` do, right after the verb; whatever
//! else a command is made of, a variable in front of it, a `cd` or a pipe,
//! is read past.

use std::path::Path;

/// What ends one command of a line and starts another.
const SEPARATORS: [&str; 5] = ["&&", "||", ";", "|", "|&"];

/// The package `command` runs, when it is one that ROS names that way.
pub fn package(command: &str) -> Option<String> {
    let words = shlex::split(command)?;
    let mut words = words.as_slice();
    loop {
        // A variable in front of the program belongs to it, not to the name.
        while words.first().is_some_and(|word| assignment(word)) {
            words = &words[1..];
        }
        let (program, rest) = words.split_first()?;
        if let Some(package) = runs(program, rest) {
            return Some(package);
        }
        // The next command starts after the next `&&`, `;` or `|`.
        let next = rest
            .iter()
            .position(|word| SEPARATORS.contains(&word.as_str()))?;
        words = &rest[next + 1..];
    }
}

/// Whether a word is a `NAME=value` in front of a program.
fn assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
        && !name.starts_with(|character: char| character.is_ascii_digit())
}

/// The package that `program` runs with what follows it.
fn runs(program: &str, rest: &[String]) -> Option<String> {
    // `/opt/ros/jazzy/bin/ros2` is `ros2` all the same.
    let program = Path::new(program).file_name()?.to_str()?;
    let named = match program {
        "rosrun" | "roslaunch" => rest.first(),
        // A launch file by its path names no package.
        "ros2" if matches!(rest.first().map(String::as_str), Some("run" | "launch")) => rest.get(1),
        _ => None,
    };
    named.filter(|package| is_package(package)).cloned()
}

/// A package as colcon names it on its command line.
fn is_package(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_-".contains(character))
}
