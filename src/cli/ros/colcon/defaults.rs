//! The defaults of colcon: one YAML file, read at every run, with a block per
//! verb whose keys are the options of the verb without their dashes, as
//! `symlink-install: true`. `rbm set colcon` writes into the `build` block of
//! it and leaves the rest of the file as it is.
//!
//! colcon reads exactly one file: the one `COLCON_DEFAULTS_FILE` names, else
//! `defaults.yaml` in `$COLCON_HOME`, which is `~/.colcon` unless said
//! otherwise. It has no file for the whole machine; the nearest thing is a
//! file under `/etc` that the shells of the machine are pointed at through
//! the variable, which is what `rbm set colcon --global` arranges.

use std::path::{Path, PathBuf};

use super::super::yaml::{Broken, Value, blank, pad};

/// The defaults file of the machine: what `rbm set colcon --global` writes.
pub const MACHINE: &str = "/etc/colcon/defaults.yaml";

/// The variable that points colcon at a file: the one way to a defaults file
/// of the whole machine.
pub const VARIABLE: &str = "COLCON_DEFAULTS_FILE";

/// The option as the file names it: colcon matches the keys of its defaults
/// file against its options without their dashes.
pub fn key(option: &str) -> String {
    option.trim_start_matches('-').to_string()
}

/// The file colcon reads its defaults from in this shell: the one
/// `COLCON_DEFAULTS_FILE` names, else `defaults.yaml` under `COLCON_HOME`,
/// which is `.colcon` under `home` unless said otherwise.
pub fn read_from(home: &Path) -> PathBuf {
    if let Some(path) = std::env::var_os(VARIABLE).filter(|value| !value.is_empty()) {
        return PathBuf::from(path);
    }
    let root = std::env::var_os("COLCON_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".colcon"));
    root.join("defaults.yaml")
}

/// Why a defaults file cannot be written into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreadable {
    /// Not YAML at all.
    Broken(String),
    /// Not a mapping of verbs, which colcon skips as well.
    NotAVerb,
}

impl From<Broken> for Unreadable {
    fn from(Broken(message): Broken) -> Self {
        Unreadable::Broken(message)
    }
}

/// What writing comes to for one option of the `build` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// The option is new in the block: the line it gets.
    Add(String),
    /// The option is there with another value: the line it gets.
    Set(String),
    /// The option is taken out of the block.
    Remove(String),
}

/// `text` with the options of `settings` written into its `build` block:
/// `Some(value)` sets one, `None` takes it out. The rest of the file stays as
/// it is, line by line, where the block is written as one; a document in
/// another shape is written again as a whole. What comes out reads back as
/// the document with its block changed, or it is not returned.
pub fn updated(
    text: &str,
    settings: &[(String, Option<Value>)],
) -> Result<(String, Vec<Edit>), Unreadable> {
    let document = Value::parse(text).map_err(Unreadable::from)?;
    let mut block = document.build().cloned().unwrap_or_default();
    let mut edits = Vec::new();
    for (key, value) in settings {
        match (block.get(key), value) {
            (None, Some(value)) => {
                edits.push(Edit::Add(Value::line(key, value)));
                block.insert(key.clone(), value.clone());
            }
            (Some(old), Some(value)) if old == value => {}
            (Some(_), Some(value)) => {
                edits.push(Edit::Set(Value::line(key, value)));
                block.insert(key.clone(), value.clone());
            }
            (Some(_), None) => {
                edits.push(Edit::Remove(key.clone()));
                block.shift_remove(key);
            }
            (None, None) => {}
        }
    }
    if edits.is_empty() {
        return Ok((text.to_string(), edits));
    }
    let Value::Map(mut fresh) = document else {
        return Err(Unreadable::NotAVerb);
    };
    // A block with nothing left in it goes as a whole.
    if block.is_empty() {
        fresh.shift_remove("build");
    } else {
        fresh.insert("build".to_string(), Value::Map(block));
    }
    let expected = Value::Map(fresh);
    let sets = settings
        .iter()
        .filter_map(|(key, value)| value.clone().map(|value| (key.clone(), value)))
        .collect::<Vec<_>>();
    let removes = settings
        .iter()
        .filter(|(_, value)| value.is_none())
        .map(|(key, _)| key.clone())
        .collect::<Vec<_>>();
    let fresh = in_place(text, &sets, &removes)
        .filter(|text| Value::parse(text) == Ok(expected.clone()))
        .unwrap_or_else(|| expected.to_text());
    Ok((fresh, edits))
}

/// The file with the options written into the `build` block it has, line by
/// line, or into one appended at its end; `None` where `build` is anything
/// but a block, as in a document in flow style.
fn in_place(text: &str, sets: &[(String, Value)], removes: &[String]) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(start) = lines
        .iter()
        .position(|line| matches!(entry(line), Some((0, "build", _))))
    else {
        // No block yet: one goes at the end, unless the document is closed.
        if lines.last().is_some_and(|line| line.trim_end() == "...") {
            return None;
        }
        let mut text = text.to_string();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("build:\n");
        for (key, value) in sets {
            text.push_str(&format!("  {}\n", Value::line(key, value)));
        }
        return Some(text);
    };
    let (_, _, rest) = entry(lines[start])?;
    if !rest.is_empty() && !rest.starts_with('#') {
        return None;
    }
    let mut lines: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
    // The block ends where the document continues at its own level.
    let end = |lines: &[String]| {
        (start + 1..lines.len())
            .find(|at| top(&lines[*at]))
            .unwrap_or(lines.len())
    };
    // An option stands at its indentation; what follows on deeper lines is
    // its value.
    let stands = |lines: &[String], key: &str| {
        let end = end(lines);
        (start + 1..end).find_map(|at| match entry(&lines[at]) {
            Some((indent, inside, _)) if inside == key => Some((indent, at)),
            _ => None,
        })
    };
    let until = |lines: &[String], at: usize, indent: usize| {
        let end = end(lines);
        (at + 1..end)
            .rev()
            .find(|until| !blank(&lines[*until]) && deeper(&lines[*until], indent))
            .map_or(at + 1, |last| last + 1)
    };
    for key in removes {
        if let Some((indent, at)) = stands(&lines, key) {
            let until = until(&lines, at, indent);
            lines.drain(at..until);
        }
    }
    let mut added = Vec::new();
    for (key, value) in sets {
        match stands(&lines, key) {
            Some((indent, at)) => {
                let until = until(&lines, at, indent);
                lines.splice(
                    at..until,
                    [format!("{}{}", pad(indent), Value::line(key, value))],
                );
            }
            None => added.push((key, value)),
        }
    }
    if !added.is_empty() {
        let end = end(&lines);
        // After the last line of the block that says something, over any
        // blank line or comment at its end, in the indentation of the block;
        // into an empty block, right after its key.
        let at = (start + 1..end)
            .rev()
            .find(|at| !blank(&lines[*at]))
            .map_or(start + 1, |last| last + 1);
        let indent = (start + 1..end)
            .find_map(|at| entry(&lines[at]))
            .map_or(2, |(indent, _, _)| indent);
        for (offset, (key, value)) in added.iter().enumerate() {
            lines.insert(
                at + offset,
                format!("{}{}", pad(indent), Value::line(key, value)),
            );
        }
    } else if (start + 1..end(&lines)).all(|at| entry(&lines[at]).is_none()) {
        // A block with nothing left in it goes altogether, with its line.
        lines.remove(start);
    }
    let mut text = lines.join("\n");
    text.push('\n');
    Some(text)
}

/// A line of the form `key: value`: its indentation, the key without the
/// quotes it may have, and what follows the colon.
fn entry(line: &str) -> Option<(usize, &str, &str)> {
    let content = line.trim_start();
    let indent = line.len() - content.len();
    // A comment, an item of a list, or a marker of the document.
    if content.starts_with('#') || content == "-" || content.starts_with("- ") {
        return None;
    }
    let (key, rest) = match content.split_once(": ") {
        Some((key, rest)) => (key, rest.trim_start()),
        None => (content.strip_suffix(':')?, ""),
    };
    let key = key.trim_end();
    let key = key
        .strip_prefix('"')
        .and_then(|key| key.strip_suffix('"'))
        .or_else(|| {
            key.strip_prefix('\'')
                .and_then(|key| key.strip_suffix('\''))
        })
        .unwrap_or(key);
    Some((indent, key, rest))
}

/// Whether a line is where the document continues at its own level.
fn top(line: &str) -> bool {
    let content = line.trim_start();
    content.len() == line.len() && !content.is_empty() && !content.starts_with('#')
}

/// Whether a line is indented deeper than `indent` columns.
fn deeper(line: &str, indent: usize) -> bool {
    line.len() - line.trim_start().len() > indent
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(key: &str, value: Value) -> (String, Option<Value>) {
        (key.to_string(), Some(value))
    }

    fn unset(key: &str) -> (String, Option<Value>) {
        (key.to_string(), None)
    }

    fn on(key: &str) -> (String, Option<Value>) {
        setting(key, Value::Bool(true))
    }

    fn words(values: &[&str]) -> Value {
        Value::Seq(
            values
                .iter()
                .map(|value| Value::Str((*value).to_string()))
                .collect(),
        )
    }

    fn word(value: &str) -> Value {
        Value::Str(value.to_string())
    }

    fn written(text: &str, settings: &[(String, Option<Value>)]) -> String {
        updated(text, settings)
            .unwrap_or_else(|error| panic!("{error:?}"))
            .0
    }

    const FILE: &str = "# my defaults\nbuild:\n  symlink-install: true  # fast\n  cmake-args:\n    - -DA=1\n    - -DB=2\n\ntest:\n  packages-select: [a]\n";

    #[test]
    fn the_build_block_is_written_again_as_a_whole() {
        // The block of the file, as it is written again as a whole: comments
        // gone, and a list on one line.
        let document = Value::parse(FILE).unwrap();
        assert_eq!(
            "symlink-install: true\ncmake-args: [-DA=1, -DB=2]\n",
            Value::Map(document.build().unwrap().clone()).to_text()
        );
    }

    #[test]
    fn a_file_that_is_not_yaml_or_not_of_verbs_is_refused() {
        // Not YAML.
        assert!(matches!(Value::parse("build: [unclosed\n"), Err(Broken(_))));
        // Not a mapping of verbs.
        assert_eq!(
            Err(Unreadable::NotAVerb),
            updated("- a\n- b\n", &[on("symlink-install")])
        );
        assert_eq!(
            Err(Unreadable::NotAVerb),
            updated("just a word\n", &[on("symlink-install")])
        );
    }

    #[test]
    fn the_build_block_is_changed_where_it_is_and_the_rest_stays() {
        // What is there is changed on its line, and what is new goes after the
        // last option of the block; the rest of the file stays as it is.
        assert_eq!(
            "# my defaults\nbuild:\n  symlink-install: false\n  cmake-args: [-DX=1]\n  executor: sequential\n\ntest:\n  packages-select: [a]\n",
            written(
                FILE,
                &[
                    setting("symlink-install", Value::Bool(false)),
                    setting("cmake-args", words(&["-DX=1"])),
                    setting("executor", word("sequential")),
                ]
            )
        );
        // Taken out, with the lines of its value.
        assert_eq!(
            "# my defaults\nbuild:\n  symlink-install: true  # fast\n\ntest:\n  packages-select: [a]\n",
            written(FILE, &[unset("cmake-args")])
        );
        // The last option taken out, the block goes with it.
        assert_eq!(
            "\n",
            written(
                "build:\n  symlink-install: true\n",
                &[unset("symlink-install")]
            )
        );
        assert_eq!(
            "test:\n  packages-select: [a]\n\n  # nothing else\n",
            written(
                "test:\n  packages-select: [a]\n\nbuild:\n  symlink-install: true\n  # nothing else\n",
                &[unset("symlink-install")]
            )
        );
        // What the file already has is left untouched, to the byte.
        assert_eq!(
            FILE,
            written(
                FILE,
                &[
                    setting("symlink-install", Value::Bool(true)),
                    unset("executor")
                ]
            )
        );
        // A blank line or a comment at the end of the block stays at its end.
        assert_eq!(
            "build:\n  merge-install: true\n  symlink-install: true\n\n# more to come\n",
            written(
                "build:\n  merge-install: true\n\n# more to come\n",
                &[on("symlink-install")]
            )
        );
        // After the last line of an option, and before a comment at the end
        // of the block.
        assert_eq!(
            "build:\n  cmake-args:\n    - -DA=1\n  merge-install: true\n  # the rest is default\n",
            written(
                "build:\n  cmake-args:\n    - -DA=1\n  # the rest is default\n",
                &[on("merge-install")]
            )
        );
    }

    #[test]
    fn a_block_is_added_to_a_file_without_one_and_started_from_nothing() {
        // No file at all.
        assert_eq!(
            "build:\n  symlink-install: true\n",
            written("", &[on("symlink-install")])
        );
        // After what is there, whatever the file ends in.
        assert_eq!(
            "test:\n  packages-select: [a]\nbuild:\n  symlink-install: true\n",
            written("test:\n  packages-select: [a]", &[on("symlink-install")])
        );
        assert_eq!(
            "# only a comment\nbuild:\n  symlink-install: true\n",
            written("# only a comment", &[on("symlink-install")])
        );
        // An empty block gets its first option.
        assert_eq!(
            "build:\n  symlink-install: true\nother: 1\n",
            written("build:\nother: 1\n", &[on("symlink-install")])
        );
    }

    #[test]
    fn a_document_in_another_shape_is_written_again_as_a_whole() {
        // As the documentation of colcon shows it, in braces.
        let (text, edits) = updated(
            "{\n  \"build\": {\n    \"merge-install\": true\n  }\n}\n",
            &[on("symlink-install")],
        )
        .unwrap();
        assert_eq!(
            "build:\n  merge-install: true\n  symlink-install: true\n",
            text
        );
        assert_eq!(vec![Edit::Add("symlink-install: true".to_string())], edits);
        // A `build` that is no block, or one that has nothing in it yet.
        assert_eq!(
            "build:\n  symlink-install: true\n",
            written("build: true\n", &[on("symlink-install")])
        );
        assert_eq!(
            "build:\n  symlink-install: true\n",
            written("build:\n", &[on("symlink-install")])
        );
    }

    #[test]
    fn what_is_edited_says_how() {
        let (_, edits) = updated(
            FILE,
            &[
                setting("symlink-install", Value::Bool(false)),
                on("executor"),
                unset("cmake-args"),
                unset("mixin"),
            ],
        )
        .unwrap();
        assert_eq!(
            vec![
                Edit::Set("symlink-install: false".to_string()),
                Edit::Add("executor: true".to_string()),
                Edit::Remove("cmake-args".to_string()),
            ],
            edits
        );
        // Nothing to change, nothing said.
        let (text, edits) = updated(
            FILE,
            &[
                setting("symlink-install", Value::Bool(true)),
                unset("executor"),
            ],
        )
        .unwrap();
        assert!(edits.is_empty());
        assert_eq!(FILE, text);
    }

    #[test]
    fn an_option_is_named_in_the_file_as_colcon_reads_it() {
        assert_eq!("symlink-install", key("--symlink-install"));
        assert_eq!("cmake-args", key("--cmake-args"));
    }
}
