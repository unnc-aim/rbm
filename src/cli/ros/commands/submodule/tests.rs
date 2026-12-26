use std::path::{Path, PathBuf};

use tempfile::TempDir;

use crate::cli::ros::config::Workspace;
use crate::cli::test_support::captured_shell;

use super::*;

/// A workspace that registers one which registers one in turn, one that never
/// existed, and one whose file is broken; and below it a directory with a file
/// that is not registered, one without, and what a workspace builds into.
fn workspace() -> (TempDir, Workspace) {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("ws");
    for directory in [
        "perception/src/driver_ws",
        "broken",
        "loose/src",
        "bare",
        "install/x",
        ".git/objects",
    ] {
        std::fs::create_dir_all(root.join(directory)).unwrap();
    }
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).unwrap();
    };
    write(
        "rbm.toml",
        "submodules = [\"perception\", \"nowhere/deep\", \"broken\"]\n\n[[services]]\nname = \"base\"\ncommand = \"a\"\n",
    );
    write(
        "perception/rbm.toml",
        "submodules = [\"src/driver_ws\"]\n\n[[services]]\nname = \"vision\"\ncommand = \"b\"\n\n[[services]]\nname = \"detection.service\"\ncommand = \"c\"\n",
    );
    write(
        "perception/src/driver_ws/rbm.toml",
        "[[services]]\nname = \"driver\"\ncommand = \"d\"\n",
    );
    write("broken/rbm.toml", "submodules = [\n");
    write(
        "loose/rbm.toml",
        "[[services]]\nname = \"loose\"\ncommand = \"e\"\n",
    );
    let opened = Workspace::open(&root.join("rbm.toml")).unwrap();
    (temp, opened)
}

#[test]
fn status_shows_the_tree_as_git_does() {
    let (_temp, workspace) = workspace();
    let (shell, _human, result) = captured_shell();
    status::run(&shell, &workspace, &[], false).unwrap();
    let broken = workspace
        .directory
        .join("broken/rbm.toml")
        .display()
        .to_string();
    let shown = [
        " perception (vision, detection)",
        "   perception/src/driver_ws (driver)",
        "-nowhere/deep (no rbm.toml)",
    ]
    .join("\n");
    assert_eq!(
        format!("{shown}\n!broken (cannot be read: {broken}:1:15: unclosed array, expected `]`)\n"),
        result.text()
    );
}

#[test]
fn status_keeps_what_a_path_names_and_the_way_down_to_it() {
    let (_temp, workspace) = workspace();
    let (shell, _human, result) = captured_shell();

    // A path from the workspace, as deep as it goes, and the way down to it.
    let nested = ["perception/src/driver_ws".to_string()];
    status::run(&shell, &workspace, &nested, false).unwrap();
    assert_eq!(
        " perception (vision, detection)\n   perception/src/driver_ws (driver)\n",
        result.text()
    );

    // One that is not there says what is, and what might have been meant.
    let error = status::run(&shell, &workspace, &["percept".to_string()], false).unwrap_err();
    assert!(
        error.message().contains("there is no submodule 'percept'"),
        "{}",
        error.message()
    );
    let help = error.help_text().unwrap();
    assert!(help.starts_with("did you mean `perception`? "), "{help}");
    assert!(
        help.ends_with("the submodules are: perception, nowhere/deep, broken"),
        "{help}"
    );
}

#[test]
fn a_workspace_with_nothing_registered_says_so() {
    let temp = TempDir::new().unwrap();
    std::fs::write(
        temp.path().join("rbm.toml"),
        "[[services]]\nname = \"a\"\ncommand = \"b\"\n",
    )
    .unwrap();
    let workspace = Workspace::open(&temp.path().join("rbm.toml")).unwrap();
    let (shell, _human, result) = captured_shell();

    status::run(&shell, &workspace, &[], false).unwrap();
    assert_eq!("No submodules registered\n", result.text());
    // As JSON, the tree is there and empty.
    result.clear();
    status::run(&shell, &workspace, &[], true).unwrap();
    let directory = workspace.directory.display();
    assert_eq!(
        format!(
            "{{\n  \"workspace\": \"{directory}\",\n  \"file\": \"{directory}/rbm.toml\",\n  \"submodules\": []\n}}\n"
        ),
        result.text()
    );
    // Naming one anyway is refused, with how to get one.
    let error = status::run(&shell, &workspace, &["x".to_string()], false).unwrap_err();
    assert_eq!(
        Some("it registers none; `rbm submodule add PATH` registers one"),
        error.help_text()
    );
}

#[test]
fn json_nests_what_each_one_registers_and_says_what_is_wrong_with_the_rest() {
    let (_temp, workspace) = workspace();
    let (shell, _human, result) = captured_shell();
    let root = workspace.directory.display().to_string();
    let broken = format!("{root}/broken/rbm.toml:1:15: unclosed array, expected `]`");

    status::run(&shell, &workspace, &[], true).unwrap();
    assert_eq!(
        format!(
            r#"{{
  "workspace": "{root}",
  "file": "{root}/rbm.toml",
  "submodules": [
    {{
      "path": "perception",
      "directory": "{root}/perception",
      "state": "workspace",
      "services": [
        "vision",
        "detection"
      ],
      "submodules": [
        {{
          "path": "src/driver_ws",
          "directory": "{root}/perception/src/driver_ws",
          "state": "workspace",
          "services": [
            "driver"
          ],
          "submodules": []
        }}
      ]
    }},
    {{
      "path": "nowhere/deep",
      "directory": "{root}/nowhere/deep",
      "state": "missing"
    }},
    {{
      "path": "broken",
      "directory": "{root}/broken",
      "state": "unreadable",
      "error": "{broken}"
    }}
  ]
}}
"#
        ),
        result.text()
    );

    // A path keeps what it names, with the way down to it.
    result.clear();
    status::run(
        &shell,
        &workspace,
        &["perception/src/driver_ws".to_string()],
        true,
    )
    .unwrap();
    assert!(
        result.text().contains(r#""path": "src/driver_ws""#),
        "{}",
        result.text()
    );
    assert!(!result.text().contains("nowhere/deep"), "{}", result.text());
}

#[test]
fn the_same_directory_is_named_many_ways() {
    assert!(same_directory(Path::new("x"), Path::new("./x/")));
    assert!(same_directory(Path::new("a/b"), Path::new("a//b")));
    assert!(!same_directory(Path::new("x"), Path::new("x/y")));
}

#[test]
fn what_is_registered_is_found_by_every_way_of_naming_it() {
    let (temp, workspace) = workspace();

    // As written, with a way around it, and as the file in the directory.
    for given in [
        "perception",
        "./perception",
        "perception/",
        "perception/rbm.toml",
        "nowhere/deep/rbm.toml",
    ] {
        assert!(remove::entry_of(&workspace, given).is_ok(), "{given}");
    }
    let elsewhere = temp.path().join("ws/perception/../broken");
    assert_eq!(
        Some(PathBuf::from("broken")),
        remove::entry_of(&workspace, elsewhere.to_str().unwrap()).ok()
    );

    // What is not registered says so, whether or not it has a file.
    for given in ["loose", "loose/rbm.toml", "bare"] {
        let error = remove::entry_of(&workspace, given).unwrap_err();
        assert!(
            error
                .message()
                .contains(&format!("there is no submodule '{given}'")),
            "{}",
            error.message()
        );
    }
}

#[test]
fn what_is_built_or_hidden_is_not_looked_into() {
    let (_temp, workspace) = workspace();
    let below: Vec<String> = below(&workspace)
        .iter()
        .map(|path| {
            path.strip_prefix(&workspace.directory)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    // Nearest first, and in the order of the names.
    assert_eq!(
        [
            "bare",
            "broken",
            "loose",
            "perception",
            "loose/src",
            "perception/src",
            "perception/src/driver_ws",
        ],
        below.as_slice()
    );
}
