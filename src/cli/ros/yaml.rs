//! A YAML document as rbm edits one: the defaults of colcon and the
//! configuration of catkin are read as this, written line by line where they
//! can be, and always written as what reads back as the same.

use indexmap::IndexMap;
use serde::Deserialize;

/// Why a document cannot be read: it is not YAML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken(pub String);

/// A YAML document: a scalar, a list or a mapping, as the file of a tool
/// has it, whatever else is in it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Seq(Vec<Value>),
    Map(IndexMap<String, Value>),
}

impl Value {
    /// The document in `text`. Nothing, or comments and spaces only, is a
    /// document without anything in it.
    pub fn parse(text: &str) -> Result<Value, Broken> {
        if text.lines().all(blank) {
            return Ok(Value::Map(IndexMap::new()));
        }
        serde_saphyr::from_str(text).map_err(|error| Broken(error.to_string()))
    }

    /// The `build` block of the document.
    pub fn build(&self) -> Option<&IndexMap<String, Value>> {
        match self {
            Value::Map(document) => match document.get("build") {
                Some(Value::Map(block)) => Some(block),
                _ => None,
            },
            _ => None,
        }
    }

    /// The document in block style, two spaces in: what is written where the
    /// file found cannot be edited line by line.
    pub fn to_text(&self) -> String {
        let mut text = String::new();
        self.write(&mut text, 0);
        text
    }

    /// `key: value` as it stands on a line of the file.
    pub fn line(key: &str, value: &Value) -> String {
        format!("{}: {}", quoted(key), value.shown())
    }

    /// The value on one line, without its key: a scalar, a list in brackets,
    /// a mapping in braces.
    pub fn shown(&self) -> String {
        match self {
            Value::Null => "null".to_string(),
            Value::Bool(value) => value.to_string(),
            Value::Int(value) => value.to_string(),
            Value::Float(value) => float(value),
            Value::Str(value) => quoted(value),
            Value::Seq(items) => format!(
                "[{}]",
                items
                    .iter()
                    .map(|item| item.shown())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Value::Map(map) => format!(
                "{{{}}}",
                map.iter()
                    .map(|(key, value)| format!("{}: {}", quoted(key), value.shown()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    fn write(&self, text: &mut String, indent: usize) {
        match self {
            Value::Map(map) if !map.is_empty() => {
                for (key, value) in map {
                    text.push_str(&pad(indent));
                    if value.is_block() {
                        text.push_str(&format!("{}:\n", quoted(key)));
                        value.write(text, indent + 2);
                    } else {
                        text.push_str(&format!("{}\n", Value::line(key, value)));
                    }
                }
            }
            value => {
                text.push_str(&pad(indent));
                text.push_str(&value.shown());
                text.push('\n');
            }
        }
    }

    /// Whether the value takes a block of its own rather than a place on a line.
    fn is_block(&self) -> bool {
        match self {
            Value::Map(map) => !map.is_empty(),
            _ => false,
        }
    }
}

/// A line of a document that says nothing: blank, a comment, or a marker of
/// the document itself.
pub(super) fn blank(line: &str) -> bool {
    let line = line.trim();
    line.is_empty() || line.starts_with('#') || line == "---" || line == "..."
}

pub(super) fn pad(indent: usize) -> String {
    " ".repeat(indent)
}

/// A float as YAML reads it as one, in YAML 1.1 as well as in 1.2: with a dot.
fn float(value: &f64) -> String {
    if value.is_nan() {
        return ".nan".to_string();
    }
    if value.is_infinite() {
        return if *value > 0.0 {
            ".inf".to_string()
        } else {
            "-.inf".to_string()
        };
    }
    let shown = format!("{value:?}");
    match shown.split_once(['e', 'E']) {
        Some((digits, exponent)) if !digits.contains('.') => format!("{digits}.0e{exponent}"),
        _ => shown,
    }
}

/// The string as a plain scalar where it reads as one, quoted otherwise.
pub(super) fn quoted(text: &str) -> String {
    if plain(text) {
        return text.to_string();
    }
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            '\r' => quoted.push_str("\\r"),
            character if character.is_control() => {
                quoted.push_str(&format!("\\u{:04X}", character as u32))
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

/// Whether `text` reads as a string to YAML however it is written: no
/// character that YAML gives a meaning to, and neither a number, nor a
/// boolean or nothing, in the eyes of YAML 1.1 or of 1.2.
fn plain(text: &str) -> bool {
    if text.is_empty() || text != text.trim() {
        return false;
    }
    let characters: Vec<char> = text.chars().collect();
    let signed = characters[0] == '-';
    // A letter, a digit or an underscore starts it; so does a dash that is
    // followed by one, as the options of colcon are.
    let starts = characters[0].is_alphanumeric()
        || characters[0] == '_'
        || (characters[0] == '-'
            && characters
                .get(1)
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-')));
    if !starts
        || !characters
            .iter()
            .all(|character| character.is_alphanumeric() || "_./@=+-".contains(*character))
    {
        return false;
    }
    // A number: it would not read as a string.
    let rest = &characters[usize::from(signed)..];
    let numeric = rest
        .iter()
        .all(|character| character.is_ascii_digit() || matches!(character, '.' | '_'))
        && rest.iter().any(|character| character.is_ascii_digit());
    if characters[0].is_ascii_digit() || (signed && numeric) {
        return false;
    }
    // A boolean, or nothing, to one YAML or the other.
    !matches!(
        text.to_ascii_lowercase().as_str(),
        "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "y" | "n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_value_is_written_as_it_reads_back() {
        // Plain where it reads as a string, quoted where it would read as
        // something else.
        for (value, text) in [
            (Value::Null, "null"),
            (Value::Bool(true), "true"),
            (Value::Int(4), "4"),
            (Value::Float(1.5), "1.5"),
            (word("sequential"), "sequential"),
            (word("cmake-args"), "cmake-args"),
            (
                word("-DCMAKE_BUILD_TYPE=Release"),
                "-DCMAKE_BUILD_TYPE=Release",
            ),
            (word("yes"), "\"yes\""),
            (word("ON"), "\"ON\""),
            (word("123"), "\"123\""),
            (word("-1.5"), "\"-1.5\""),
            (word(""), "\"\""),
            (word("-D A=1"), "\"-D A=1\""),
            (word("a#b"), "\"a#b\""),
            (words(&[]), "[]"),
            (words(&["-DA=1", "x y"]), "[-DA=1, \"x y\"]"),
        ] {
            assert_eq!(text, value.to_text().trim_end(), "{value:?}");
            assert_eq!(value, Value::parse(text).unwrap(), "{value:?}");
        }
    }

    #[test]
    fn nothing_or_a_comment_is_a_document_without_anything_in_it() {
        for text in ["", "\n", "# nothing yet\n", "---\n...\n"] {
            assert_eq!(
                Value::Map(IndexMap::new()),
                Value::parse(text).unwrap(),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_list_and_a_mapping_show_on_one_line_without_a_key() {
        assert_eq!("[]", words(&[]).shown());
        assert_eq!("[TODO]", words(&["TODO"]).shown());
        assert_eq!("[a, \"b c\"]", words(&["a", "b c"]).shown());
        assert_eq!("null", Value::Null.shown());
        assert_eq!(
            "{a: 1, b: null}",
            Value::Map(
                [
                    ("a".to_string(), Value::Int(1)),
                    ("b".to_string(), Value::Null)
                ]
                .into_iter()
                .collect()
            )
            .shown()
        );
    }
}
