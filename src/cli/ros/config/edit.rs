//! Changing `rbm.toml` in place, keeping what its author wrote around the
//! change: comments, order and quoting all survive.

use std::io;
use std::path::Path;

use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, Value};

use super::unit_file_name;

/// The comment that goes with a `submodules` list rbm writes itself.
const SUBMODULES_NOTE: &str = "# Directories below this one that have an rbm.toml of their own, at any depth;\n# commands here cover them too.\n";

/// The same comment as `rbm init` writes it, above the commented example.
const TEMPLATE_NOTE: &str = "# Directories below this one that have an rbm.toml of their own, at any depth:\n# the commands run here cover them too.\n";

/// What tells that the comment above a `submodules` list is rbm's own.
const OWN_NOTES: [&str; 2] = [SUBMODULES_NOTE, TEMPLATE_NOTE];

/// The commented example a fresh file has where the list goes.
const EXAMPLE_LINE: &str = "# submodules = [\"perception\", \"src/driver_ws\"]\n";

/// Add `submodule` to the `submodules` of the file at `path`, creating the
/// list when there is none. Whether anything was written.
pub fn register_submodule(path: &Path, submodule: &str) -> io::Result<bool> {
    let text = std::fs::read_to_string(path)?;
    let mut document: DocumentMut = text
        .parse()
        .map_err(|error: toml_edit::TomlError| invalid(path, error.message()))?;
    match document.get_mut("submodules") {
        Some(Item::Value(Value::Array(list))) => {
            if list.iter().any(|entry| entry.as_str() == Some(submodule)) {
                return Ok(false);
            }
            list.push(submodule);
        }
        Some(_) => {
            return Err(invalid(
                path,
                "`submodules` is not a list, so nothing can be registered there",
            ));
        }
        None => {
            let mut list = toml_edit::Array::new();
            list.push(submodule);
            // `rbm init` leaves the list as a commented example: that line
            // is the one to fill in.
            if let Some((start, end)) = example(&text) {
                let filled = format!("{}submodules = {list}{}", &text[..start], &text[end..]);
                return filled
                    .parse::<DocumentMut>()
                    .map_err(|error: toml_edit::TomlError| invalid(path, error.message()))
                    .and_then(|_| std::fs::write(path, filled))
                    .map(|()| true);
            }
            // A file without the example gets the list after what opens it
            // and before the first table, which keeps the comment right above
            // that table.
            let plain = document
                .iter()
                .any(|(_, item)| matches!(item, Item::Value(_)));
            let (prefix, after) = if plain {
                // After the last plain key, with a blank line before it.
                (format!("\n{SUBMODULES_NOTE}"), None)
            } else {
                let leading = leading(&mut document);
                let split = leading.rfind("\n\n").map_or(0, |at| at + 2);
                let (opening, comment) = leading.split_at(split);
                (
                    format!("{opening}{SUBMODULES_NOTE}"),
                    Some(format!("\n{comment}")),
                )
            };
            document.insert("submodules", Item::Value(Value::Array(list)));
            if let Some(mut key) = document.key_mut("submodules") {
                key.leaf_decor_mut().set_prefix(prefix.as_str());
            }
            if let Some(after) = after {
                set_leading(&mut document, after.as_str());
            }
        }
    }
    std::fs::write(path, document.to_string())?;
    Ok(true)
}

/// Take `submodule` out of the `submodules` of the file at `path`. With the
/// last one goes the list itself: where rbm's own comment stands above it, the
/// commented example of a fresh file comes back in its place, and a list
/// written by hand is simply gone. Whether anything was written.
pub fn unregister_submodule(path: &Path, submodule: &str) -> io::Result<bool> {
    let text = std::fs::read_to_string(path)?;
    // The document as parsed keeps where everything is written, which the
    // editable one lets go of.
    let parsed: toml_edit::Document<&str> = toml_edit::Document::parse(text.as_str())
        .map_err(|error: toml_edit::TomlError| invalid(path, error.message()))?;
    let Some(item) = parsed.get("submodules") else {
        return Ok(false);
    };
    let Item::Value(Value::Array(list)) = item else {
        return Err(invalid(
            path,
            "`submodules` is not a list, so nothing can be removed from it",
        ));
    };
    let Some(index) = list
        .iter()
        .position(|entry| entry.as_str() == Some(submodule))
    else {
        return Ok(false);
    };
    let Some((start, end)) = cut(&text, &parsed, list, index) else {
        return Err(invalid(path, "`submodules` could not be found in the file"));
    };
    let mut written = String::with_capacity(text.len());
    // With the last one goes the whole list: where rbm's own comment stands
    // above it, the commented example comes back in its place.
    let example = (list.len() == 1)
        .then(|| {
            OWN_NOTES
                .iter()
                .find(|note| text[..start].ends_with(*note))
                .map(|_| EXAMPLE_LINE)
        })
        .flatten();
    // Where nothing stands in for the list and a blank line follows it, one is
    // left where its line was, not two, and none above what comes first in the
    // file.
    let whole = example.is_none() && list.len() == 1 && text[end..].starts_with('\n');
    let start = if whole && text[..start].ends_with("\n\n") {
        start - 1
    } else {
        start
    };
    let end = if whole && start == 0 { end + 1 } else { end };
    written.push_str(&text[..start]);
    if let Some(example) = example {
        written.push_str(example);
    }
    written.push_str(&text[end..]);
    written
        .parse::<DocumentMut>()
        .map_err(|error: toml_edit::TomlError| invalid(path, error.message()))?;
    std::fs::write(path, written)?;
    Ok(true)
}

/// What to cut out of `text` to take entry `index` out of `list`.
fn cut(
    text: &str,
    parsed: &toml_edit::Document<&str>,
    list: &toml_edit::Array,
    index: usize,
) -> Option<(usize, usize)> {
    let value = list.get(index)?.span()?;
    if list.len() == 1 {
        // The whole list goes with it, from the line its key is on to the end
        // of the line its last bracket is on.
        let key = parsed.as_table().get_key_value("submodules")?.0;
        return Some((
            line_start(text, key.span()?.start),
            line_end(text, list.span()?.end),
        ));
    }
    match list.get(index + 1) {
        // One with others after it: up to where the next one starts, which
        // takes its comma, and any comment after it, along.
        Some(next) => Some((value.start, next.span()?.start)),
        // The last of several: back to the comma before it, or, when a comment
        // stands above it, to the end of the line before, where that comment
        // is; a comma of its own goes with it.
        None => {
            let previous = list.get(index - 1)?.span()?.end;
            let between = &text[previous..value.start];
            let start = if between.contains('#') {
                line_start(text, value.start) - 1
            } else {
                previous + between.find(',')?
            };
            let end = value.end + usize::from(text[value.end..].starts_with(','));
            Some((start, end))
        }
    }
}

/// Where the line that `offset` is on starts, and where it ends, its newline included.
fn line_start(text: &str, offset: usize) -> usize {
    text[..offset].rfind('\n').map_or(0, |newline| newline + 1)
}

fn line_end(text: &str, offset: usize) -> usize {
    text[offset..]
        .find('\n')
        .map_or(text.len(), |newline| offset + newline + 1)
}

/// The commented `submodules` line among the comments that open the file,
/// when it is still there: where the line starts and ends.
fn example(text: &str) -> Option<(usize, usize)> {
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(comment) = trimmed.strip_prefix('#') {
            let comment = comment.trim_start();
            if comment.starts_with("submodules") && comment.contains('=') {
                let end = start + line.trim_end_matches('\n').len();
                return Some((start, end));
            }
        } else if !trimmed.is_empty() {
            // The settings begin: the example is not above them.
            return None;
        }
        start += line.len();
    }
    None
}

fn raw(decor: &toml_edit::Decor) -> String {
    decor
        .prefix()
        .and_then(toml_edit::RawString::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Whatever stands before the first entry of the document.
fn leading(document: &mut DocumentMut) -> String {
    match document.iter_mut().next() {
        Some((_, Item::Table(table))) => raw(table.decor()),
        Some((key, Item::Value(_))) => raw(key.leaf_decor()),
        _ => String::new(),
    }
}

fn set_leading(document: &mut DocumentMut, text: &str) {
    match document.iter_mut().next() {
        Some((_, Item::Table(table))) => table.decor_mut().set_prefix(text),
        Some((mut key, Item::Value(_))) => key.leaf_decor_mut().set_prefix(text),
        _ => {}
    }
}

fn invalid(path: &Path, message: &str) -> io::Error {
    io::Error::other(format!("{}: {message}", path.display()))
}

/// A service as the `add` wizard worked it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub command: String,
    pub description: Option<String>,
    /// Source scripts of the service's own, absolute. `None` leaves it to
    /// `[default]`, and to whatever the file already says of it.
    pub source_scripts: Option<Vec<String>>,
}

/// Add services to the file at `path`, or bring the ones already there up to
/// date where `replace` says so. Only what the wizard decides is written to
/// an existing service; whatever else the file says about it stays.
pub fn write_services(path: &Path, entries: &[(Entry, bool)]) -> io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let mut document: DocumentMut = text
        .parse()
        .map_err(|error: toml_edit::TomlError| invalid(path, error.message()))?;
    let services = match document
        .entry("services")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()))
    {
        Item::ArrayOfTables(services) => services,
        _ => {
            return Err(invalid(
                path,
                "`services` is not a list, so no service can be added to it",
            ));
        }
    };
    for (entry, replace) in entries {
        let existing = services.iter_mut().find(|table| {
            table
                .get("name")
                .and_then(|item| item.as_str())
                .is_some_and(|name| same_unit(name, &entry.name))
        });
        match existing {
            Some(table) if *replace => {
                set(table, "name", toml_edit::value(&entry.name));
                set(table, "command", toml_edit::value(&entry.command));
                match &entry.description {
                    Some(description) => set(table, "description", toml_edit::value(description)),
                    None => {
                        table.remove("description");
                    }
                }
                // No source scripts of its own is not a decision when there are
                // none: those the file has stay.
                if let Some(scripts) = &entry.source_scripts {
                    set(table, "source_scripts", list(scripts));
                }
            }
            Some(_) => {}
            None => {
                let mut table = Table::new();
                // A blank line between services, as between the others.
                table.decor_mut().set_prefix("\n");
                table.insert("name", toml_edit::value(&entry.name));
                table.insert("command", toml_edit::value(&entry.command));
                if let Some(description) = &entry.description {
                    table.insert("description", toml_edit::value(description));
                }
                if let Some(scripts) = &entry.source_scripts {
                    table.insert("source_scripts", list(scripts));
                }
                services.push(table);
            }
        }
    }
    std::fs::write(path, document.to_string())?;
    Ok(())
}

/// A list of strings as a value of the file.
fn list(values: &[String]) -> Item {
    Item::Value(Value::Array(values.iter().map(String::as_str).collect()))
}

/// Give a key of a table a new value, keeping the comment at the end of its
/// line.
fn set(table: &mut Table, key: &str, fresh: Item) {
    match table.get_mut(key) {
        Some(item) => {
            let decor = item.as_value().map(|old| old.decor().clone());
            let mut fresh = fresh;
            if let (Some(decor), Some(value)) = (decor, fresh.as_value_mut()) {
                *value.decor_mut() = decor;
            }
            *item = fresh;
        }
        None => {
            table.insert(key, fresh);
        }
    }
}

/// Whether two names are the same unit, with or without the suffix.
fn same_unit(first: &str, second: &str) -> bool {
    unit_file_name(first) == unit_file_name(second)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::*;
    use crate::cli::ros::config::Workspace;

    const FILE: &str = "# The robot\n\n[default]\nuser = \"ros\" # the robot's account\n\n[[services]]\nname = \"bringup\"\ncommand = \"old command\" # as first written\ndescription = \"Brings it up\"\nstart = \"manual\"\n";

    #[test]
    fn registering_keeps_the_comments_and_the_layout() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("rbm.toml");
        std::fs::write(&path, FILE).unwrap();

        assert!(register_submodule(&path, "perception").unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            format!(
                "# The robot\n\n{SUBMODULES_NOTE}submodules = [\"perception\"]\n\n[default]\nuser = \"ros\" # the robot's account\n\n[[services]]\nname = \"bringup\"\ncommand = \"old command\" # as first written\ndescription = \"Brings it up\"\nstart = \"manual\"\n"
            ),
            text
        );

        // A second one joins the list, and the same one is not taken twice.
        assert!(register_submodule(&path, "driver_ws").unwrap());
        assert!(!register_submodule(&path, "driver_ws").unwrap());
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("submodules = [\"perception\", \"driver_ws\"]")
        );
    }

    /// The file `rbm init` writes, around its settings.
    const INIT: &str = "# Services of this workspace as systemd units.\n#\n# Directories below this one that have an rbm.toml of their own, at any depth:\n# the commands run here cover them too.\n# submodules = [\"perception\", \"src/driver_ws\"]\n\n# How the services run.\n[default]\nuser = \"ros\"\n";

    #[test]
    fn the_commented_example_of_a_fresh_file_is_filled_in_where_it_is() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("rbm.toml");
        std::fs::write(&path, INIT).unwrap();

        assert!(register_submodule(&path, "driver").unwrap());
        assert_eq!(
            "# Services of this workspace as systemd units.\n#\n# Directories below this one that have an rbm.toml of their own, at any depth:\n# the commands run here cover them too.\nsubmodules = [\"driver\"]\n\n# How the services run.\n[default]\nuser = \"ros\"\n",
            std::fs::read_to_string(&path).unwrap()
        );
        // The next one joins the list that is there now.
        assert!(register_submodule(&path, "perception").unwrap());
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("submodules = [\"driver\", \"perception\"]\n\n# How the services")
        );
    }

    #[test]
    fn a_file_without_the_example_gets_the_list_before_its_first_table() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("rbm.toml");

        // The comment above the table stays with the table.
        std::fs::write(
            &path,
            "# The robot\n\n# How the services run.\n[default]\nuser = \"ros\"\n",
        )
        .unwrap();
        assert!(register_submodule(&path, "driver").unwrap());
        assert_eq!(
            format!(
                "# The robot\n\n{SUBMODULES_NOTE}submodules = [\"driver\"]\n\n# How the services run.\n[default]\nuser = \"ros\"\n"
            ),
            std::fs::read_to_string(&path).unwrap()
        );

        // Nothing but a table: a blank line opens the file.
        std::fs::write(&path, "[default]\nuser = \"ros\"\n").unwrap();
        assert!(register_submodule(&path, "driver").unwrap());
        assert_eq!(
            format!("{SUBMODULES_NOTE}submodules = [\"driver\"]\n\n[default]\nuser = \"ros\"\n"),
            std::fs::read_to_string(&path).unwrap()
        );

        // A plain key comes first: the list follows it, after a blank line.
        std::fs::write(
            &path,
            "# The robot\nname = \"robot\"\n\n[default]\nuser = \"ros\"\n",
        )
        .unwrap();
        assert!(register_submodule(&path, "driver").unwrap());
        assert_eq!(
            format!(
                "# The robot\nname = \"robot\"\n\n{SUBMODULES_NOTE}submodules = [\"driver\"]\n\n[default]\nuser = \"ros\"\n"
            ),
            std::fs::read_to_string(&path).unwrap()
        );

        // What is not a list is left alone, and said so.
        std::fs::write(&path, "submodules = 1\n").unwrap();
        assert!(register_submodule(&path, "driver").is_err());
        assert_eq!("submodules = 1\n", std::fs::read_to_string(&path).unwrap());
    }

    #[test]
    fn unregistering_keeps_the_others_as_they_were_written() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("rbm.toml");
        let text = || std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            "# The robot\n\nsubmodules = [\n    \"perception\", # seen\n    \"src/driver_ws\",\n    \"planning\",\n]\n\n[default]\nuser = \"ros\"\n",
        )
        .unwrap();

        // One in the middle: its line goes whole, and the comment on the line
        // before stays.
        assert!(unregister_submodule(&path, "src/driver_ws").unwrap());
        assert_eq!(
            "# The robot\n\nsubmodules = [\n    \"perception\", # seen\n    \"planning\",\n]\n\n[default]\nuser = \"ros\"\n",
            text()
        );

        // The last of several: back to the comma before it, and its own with it.
        assert!(unregister_submodule(&path, "planning").unwrap());
        assert_eq!(
            "# The robot\n\nsubmodules = [\n    \"perception\", # seen\n]\n\n[default]\nuser = \"ros\"\n",
            text()
        );

        // A comment above the last one is on the line of the one before: it
        // stays, and the comma with it.
        std::fs::write(
            &path,
            "# The robot\n\nsubmodules = [\n    \"perception\",\n    \"driver\", # seen\n    \"planning\"\n]\n",
        )
        .unwrap();
        assert!(unregister_submodule(&path, "planning").unwrap());
        assert_eq!(
            "# The robot\n\nsubmodules = [\n    \"perception\",\n    \"driver\", # seen\n]\n",
            text()
        );

        // Written on one line: the first, then the last.
        std::fs::write(&path, "submodules = [\"a\", \"b\", \"c\"] # mine\n").unwrap();
        assert!(unregister_submodule(&path, "a").unwrap());
        assert_eq!("submodules = [\"b\", \"c\"] # mine\n", text());
        assert!(unregister_submodule(&path, "c").unwrap());
        assert_eq!("submodules = [\"b\"] # mine\n", text());

        // One that is not there changes nothing, nor does a file with no list.
        assert!(!unregister_submodule(&path, "a").unwrap());
        std::fs::write(&path, "# nothing\n").unwrap();
        assert!(!unregister_submodule(&path, "perception").unwrap());
        assert_eq!("# nothing\n", text());
    }

    #[test]
    fn the_last_one_leaves_the_example_under_the_comment_of_init() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("rbm.toml");

        // The file `rbm init` wrote, back as it was once the one registered
        // in it is taken out.
        std::fs::write(&path, INIT).unwrap();
        register_submodule(&path, "driver").unwrap();
        assert!(unregister_submodule(&path, "driver").unwrap());
        assert_eq!(INIT, std::fs::read_to_string(&path).unwrap());

        // The list rbm writes into a file that had no example: the example is
        // put where the list was, under the comment that came with it.
        std::fs::write(&path, "# The robot\n\n[default]\nuser = \"ros\"\n").unwrap();
        register_submodule(&path, "driver").unwrap();
        unregister_submodule(&path, "driver").unwrap();
        assert_eq!(
            format!("# The robot\n\n{SUBMODULES_NOTE}{EXAMPLE_LINE}\n[default]\nuser = \"ros\"\n"),
            std::fs::read_to_string(&path).unwrap()
        );
    }

    #[test]
    fn a_list_written_by_hand_is_gone_with_its_last_one() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("rbm.toml");

        std::fs::write(
            &path,
            "# The robot\n\nsubmodules = [\n    \"perception\",\n]\n\n[default]\nuser = \"ros\"\n",
        )
        .unwrap();
        assert!(unregister_submodule(&path, "perception").unwrap());
        assert_eq!(
            "# The robot\n\n[default]\nuser = \"ros\"\n",
            std::fs::read_to_string(&path).unwrap()
        );

        // A comment of its own above it stays.
        std::fs::write(
            &path,
            "# Below this one.\nsubmodules = [\"perception\"] # mine\nname = \"robot\"\n",
        )
        .unwrap();
        assert!(unregister_submodule(&path, "perception").unwrap());
        assert_eq!(
            "# Below this one.\nname = \"robot\"\n",
            std::fs::read_to_string(&path).unwrap()
        );

        // The first line of the file: nothing is left above what follows.
        std::fs::write(
            &path,
            "submodules = [\"perception\"]\n\n[default]\nuser = \"ros\"\n",
        )
        .unwrap();
        assert!(unregister_submodule(&path, "perception").unwrap());
        assert_eq!(
            "[default]\nuser = \"ros\"\n",
            std::fs::read_to_string(&path).unwrap()
        );

        // What is not a list is left alone, and said so.
        std::fs::write(&path, "submodules = 1\n").unwrap();
        assert!(unregister_submodule(&path, "perception").is_err());
        assert_eq!("submodules = 1\n", std::fs::read_to_string(&path).unwrap());
    }

    #[test]
    fn a_new_service_is_appended_after_the_others() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("rbm.toml");
        std::fs::write(&path, FILE).unwrap();
        let entry = Entry {
            name: "vision".to_string(),
            command: "ros2 launch perception vision.launch.py name:=\"a b\"".to_string(),
            description: Some("Sees".to_string()),
            source_scripts: None,
        };

        write_services(&path, &[(entry, false)]).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            format!(
                "{FILE}\n[[services]]\nname = \"vision\"\ncommand = 'ros2 launch perception vision.launch.py name:=\"a b\"'\ndescription = \"Sees\"\n"
            ),
            text
        );
        let workspace = Workspace::open(&path).unwrap();
        assert_eq!(2, workspace.services().len());
    }

    #[test]
    fn source_scripts_of_the_service_s_own_are_written_after_its_description() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("rbm.toml");
        std::fs::write(&path, FILE).unwrap();
        let entry = Entry {
            name: "bridge".to_string(),
            command: "ros2 launch foxglove_bridge foxglove_bridge_launch.xml".to_string(),
            description: Some("Bridge".to_string()),
            source_scripts: Some(vec!["/opt/ros/jazzy/setup.bash".to_string()]),
        };

        write_services(&path, &[(entry.clone(), false)]).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(
            written.ends_with(concat!(
                "[[services]]\n",
                "name = \"bridge\"\n",
                "command = \"ros2 launch foxglove_bridge foxglove_bridge_launch.xml\"\n",
                "description = \"Bridge\"\n",
                "source_scripts = [\"/opt/ros/jazzy/setup.bash\"]\n",
            )),
            "{written}"
        );
        let workspace = Workspace::open(&path).unwrap();
        assert_eq!(
            vec![PathBuf::from("/opt/ros/jazzy/setup.bash")],
            workspace.units()[1].source_scripts
        );

        // Written again without one, the source scripts the file has stay; with
        // another, that one takes its place.
        let bare = Entry {
            source_scripts: None,
            ..entry.clone()
        };
        write_services(&path, &[(bare, true)]).unwrap();
        assert_eq!(written, std::fs::read_to_string(&path).unwrap());
        let other = Entry {
            source_scripts: Some(vec!["/opt/ros/humble/setup.bash".to_string()]),
            ..entry
        };
        write_services(&path, &[(other, true)]).unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .ends_with("source_scripts = [\"/opt/ros/humble/setup.bash\"]\n")
        );
    }

    #[test]
    fn a_service_that_is_written_again_keeps_what_else_the_file_says() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("rbm.toml");
        std::fs::write(&path, FILE).unwrap();
        let entry = Entry {
            name: "bringup.service".to_string(),
            command: "ros2 launch bringup bringup.launch.py".to_string(),
            description: None,
            source_scripts: None,
        };

        // Declined: the file is left as it is.
        write_services(&path, &[(entry.clone(), false)]).unwrap();
        assert_eq!(FILE, std::fs::read_to_string(&path).unwrap());

        write_services(&path, &[(entry, true)]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            "# The robot\n\n[default]\nuser = \"ros\" # the robot's account\n\n[[services]]\nname = \"bringup.service\"\ncommand = \"ros2 launch bringup bringup.launch.py\" # as first written\nstart = \"manual\"\n",
            text
        );
    }

    #[test]
    fn a_table_over_several_lines_stays_as_written() {
        // As TOML 1.1 allows: rbm reads it, and writes around it.
        const FILE: &str = "[default]\nenvironment = {\n  ROS_DOMAIN_ID = 42,  # tells networks apart\n  RMW_IMPLEMENTATION = \"rmw_cyclonedds_cpp\",\n}\n\n[[services]]\nname = \"bringup\"\ncommand = \"old command\"\noptions = {\n  CPUAffinity = \"1 2\",\n  Nice = -5,\n}\n";
        const CHANGED: &str = "[default]\nenvironment = {\n  ROS_DOMAIN_ID = 42,  # tells networks apart\n  RMW_IMPLEMENTATION = \"rmw_cyclonedds_cpp\",\n}\n\n[[services]]\nname = \"bringup\"\ncommand = \"new command\"\noptions = {\n  CPUAffinity = \"1 2\",\n  Nice = -5,\n}\n";
        let root = TempDir::new().unwrap();
        let path = root.path().join("rbm.toml");
        std::fs::write(&path, FILE).unwrap();
        let entry = |name: &str| Entry {
            name: name.to_string(),
            command: "new command".to_string(),
            description: None,
            source_scripts: None,
        };

        write_services(&path, &[(entry("bringup"), true), (entry("vision"), false)]).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            format!("{CHANGED}\n[[services]]\nname = \"vision\"\ncommand = \"new command\"\n"),
            written
        );
        let unit = Workspace::open(&path).unwrap().units().remove(0);
        assert_eq!(
            vec![
                ("CPUAffinity".to_string(), "1 2".to_string()),
                ("Nice".to_string(), "-5".to_string()),
            ],
            unit.options
        );

        assert!(register_submodule(&path, "driver").unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("submodules = [\"driver\"]\n\n[default]\nenvironment = {\n"),
            "{text}"
        );
        assert!(unregister_submodule(&path, "driver").unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with(&written), "{text}");
    }
}
