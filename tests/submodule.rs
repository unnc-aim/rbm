//! `rbm submodule`: what a workspace registers below it, shown as a tree,
//! added to and taken out of, the way `git submodule` has it for a repository.

mod support;

use std::path::{Path, PathBuf};
use std::process::Output;

use support::{stderr, stdout};

/// A workspace that registers a workspace which registers one in turn, one
/// that never existed, and one whose file is broken; below it a directory
/// with a file that is not registered, and one without a file.
struct Fixture {
    temp: tempfile::TempDir,
    workspace: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().join("ws");
        for directory in ["perception/src/driver_ws", "broken", "loose", "bare"] {
            std::fs::create_dir_all(workspace.join(directory)).unwrap();
        }
        let write = |path: &str, text: &str| {
            std::fs::write(workspace.join(path), text).unwrap();
        };
        write(
            "rbm.toml",
            "submodules = [\"perception\", \"nowhere/deep\", \"broken\"]\n\n[[services]]\nname = \"base\"\ncommand = \"a\"\n",
        );
        write(
            "perception/rbm.toml",
            "submodules = [\"src/driver_ws\"]\n\n[[services]]\nname = \"vision\"\ncommand = \"b\"\n",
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
        Self { temp, workspace }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.workspace.join(relative)
    }

    /// The file of the workspace.
    fn file(&self) -> String {
        std::fs::read_to_string(self.path("rbm.toml")).unwrap()
    }

    /// What is wrong with the file of the broken one.
    fn unreadable(&self) -> String {
        format!(
            "{}:1:15: unclosed array, expected `]`",
            self.path("broken/rbm.toml").display()
        )
    }

    /// `rbm` in `directory`, with `input` answering its questions.
    fn rbm(&self, directory: &Path, input: &str, arguments: &[&str]) -> Output {
        support::rbm_answered(directory, input, arguments)
    }

    /// What a shell is offered for the last word, in `directory`.
    fn offered(&self, shell: &str, directory: &Path, words: &[&str]) -> String {
        let output = support::program()
            .env("RBM_COMPLETE", shell)
            .current_dir(directory)
            .arg("--")
            .args(words)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        stdout(&output).trim_end().to_string()
    }
}

#[test]
fn status_shows_the_tree_and_takes_a_path() {
    let fixture = Fixture::new();
    let workspace = &fixture.workspace;
    let all = format!(
        concat!(
            " perception (vision)\n",
            "   perception/src/driver_ws (driver)\n",
            "-nowhere/deep (no rbm.toml)\n",
            "!broken (cannot be read: {})\n"
        ),
        fixture.unreadable()
    );

    // Without a subcommand it is `status`.
    for arguments in [&["submodule"][..], &["submodule", "status"][..]] {
        let shown = fixture.rbm(workspace, "", arguments);
        assert!(shown.status.success(), "{}", stderr(&shown));
        assert_eq!(all, stdout(&shown));
        assert!(stderr(&shown).is_empty(), "{}", stderr(&shown));
    }

    // A path, as deep as it goes, with the way down to it.
    let one = fixture.rbm(
        workspace,
        "",
        &["submodule", "status", "perception/src/driver_ws"],
    );
    assert_eq!(
        " perception (vision)\n   perception/src/driver_ws (driver)\n",
        stdout(&one)
    );

    // One that is not there says what is, and what might have been meant.
    let missing = fixture.rbm(workspace, "", &["submodule", "status", "percept"]);
    assert_eq!(Some(101), missing.status.code());
    let told = stderr(&missing);
    assert!(
        told.contains("error: there is no submodule 'percept' in "),
        "{told}"
    );
    assert!(
        told.contains(
            "help: did you mean `perception`? the submodules are: perception, nowhere/deep, broken"
        ),
        "{told}"
    );

    // From inside it is the nearest one that counts; with a file named, that one.
    let inner = fixture.rbm(&fixture.path("perception/src"), "", &["submodule"]);
    assert_eq!(" src/driver_ws (driver)\n", stdout(&inner));
    let leaf = fixture.rbm(
        &fixture.path("perception/src/driver_ws"),
        "",
        &["submodule"],
    );
    assert_eq!("No submodules registered\n", stdout(&leaf));
    let named = fixture.rbm(
        &fixture.path("perception/src/driver_ws"),
        "",
        &[
            "-c",
            fixture.path("rbm.toml").to_str().unwrap(),
            "submodule",
        ],
    );
    assert_eq!(all, stdout(&named));
}

#[test]
fn add_registers_a_directory_that_has_a_file() {
    let fixture = Fixture::new();
    let workspace = &fixture.workspace;
    let file = fixture.path("rbm.toml").display().to_string();

    // A dry run plans and leaves everything alone.
    let planned = fixture.rbm(workspace, "", &["submodule", "add", "--dry-run", "loose"]);
    assert!(planned.status.success(), "{}", stderr(&planned));
    assert!(
        stderr(&planned).contains(&format!("Planned register loose in {file}")),
        "{}",
        stderr(&planned)
    );
    assert!(!fixture.file().contains("\"loose\""));

    // Named by its path, with a way around it.
    let added = fixture.rbm(workspace, "", &["submodule", "add", "./loose/"]);
    assert!(added.status.success(), "{}", stderr(&added));
    let told = stderr(&added);
    assert!(
        told.contains(&format!("Registered loose in {file}")),
        "{told}"
    );
    assert!(
        told.contains("note: `rbm apply` here brings their services online"),
        "{told}"
    );
    assert!(
        fixture.file().contains("\"broken\", \"loose\"]"),
        "{}",
        fixture.file()
    );
    let listed = fixture.rbm(workspace, "", &["list"]);
    assert_eq!(
        "base.service\nvision.service\ndriver.service\nloose.service\n",
        stdout(&listed)
    );

    // By where the file is, from inside another one: the entry is the path
    // from the workspace.
    std::fs::create_dir_all(fixture.path("deep/a/b")).unwrap();
    let file_there = fixture.path("deep/a/b/rbm.toml");
    std::fs::write(
        &file_there,
        "[[services]]\nname = \"deep\"\ncommand = \"f\"\n",
    )
    .unwrap();
    let from_inside = fixture.rbm(
        &fixture.path("perception"),
        "",
        &[
            "-c",
            file.as_str(),
            "submodule",
            "add",
            file_there.to_str().unwrap(),
        ],
    );
    assert!(from_inside.status.success(), "{}", stderr(&from_inside));
    assert!(
        fixture.file().contains("\"loose\", \"deep/a/b\"]"),
        "{}",
        fixture.file()
    );
    let shown = fixture.rbm(workspace, "", &["submodule", "status", "deep"]);
    assert_eq!(" deep/a/b (deep)\n", stdout(&shown));

    // What is registered already is said so, and nothing is written.
    let again = fixture.rbm(workspace, "", &["submodule", "add", "loose"]);
    assert!(again.status.success(), "{}", stderr(&again));
    assert!(
        stderr(&again).contains(&format!("Registered loose in {file} already")),
        "{}",
        stderr(&again)
    );
    assert_eq!(1, fixture.file().matches("\"loose\"").count());

    // Only a directory below the workspace, and not the workspace itself.
    for (given, expected) in [
        (fixture.temp.path().display().to_string(), "is not below"),
        (".".to_string(), "is this workspace itself"),
        ("missing".to_string(), "does not exist"),
        ("rbm.toml".to_string(), "is this workspace itself"),
    ] {
        let refused = fixture.rbm(workspace, "", &["submodule", "add", &given]);
        assert_eq!(Some(101), refused.status.code(), "{given}");
        assert!(
            stderr(&refused).contains(expected),
            "{given}: {}",
            stderr(&refused)
        );
    }
}

#[test]
fn add_gives_a_directory_without_a_file_one() {
    let fixture = Fixture::new();
    let workspace = &fixture.workspace;

    // A dry run plans the file and the registration, and writes neither.
    let planned = fixture.rbm(workspace, "", &["submodule", "add", "--dry-run", "bare"]);
    assert!(planned.status.success(), "{}", stderr(&planned));
    let told = stderr(&planned);
    assert!(
        told.contains(&format!(
            "Planned write {}",
            fixture.path("bare/rbm.toml").display()
        )),
        "{told}"
    );
    assert!(told.contains("Planned register bare in"), "{told}");
    assert!(!fixture.path("bare/rbm.toml").exists());
    assert!(!fixture.file().contains("bare"));

    // Declined: nothing is written.
    let declined = fixture.rbm(workspace, "1\n", &["submodule", "add", "bare"]);
    assert!(declined.status.success(), "{}", stderr(&declined));
    let told = stderr(&declined);
    assert!(
        told.contains("No rbm.toml in bare; write one there?"),
        "{told}"
    );
    assert!(told.contains("nothing to register"), "{told}");
    assert!(!fixture.path("bare/rbm.toml").exists());

    // Agreed to, by `--force`: the file is written as `rbm init` writes it.
    let added = fixture.rbm(workspace, "", &["submodule", "add", "--force", "bare"]);
    assert!(added.status.success(), "{}", stderr(&added));
    let told = stderr(&added);
    assert!(
        told.contains(&format!(
            "Created {}",
            fixture.path("bare/rbm.toml").display()
        )),
        "{told}"
    );
    assert!(
        told.contains("note: `rbm add` in a new one gives it services"),
        "{told}"
    );
    let written = std::fs::read_to_string(fixture.path("bare/rbm.toml")).unwrap();
    assert!(written.contains("[default]"), "{written}");
    assert!(
        fixture.file().contains("\"broken\", \"bare\"]"),
        "{}",
        fixture.file()
    );
}

#[test]
fn add_with_nothing_named_offers_what_is_below() {
    let fixture = Fixture::new();
    let workspace = &fixture.workspace;

    // The directories below that have a file and are not registered yet, as a
    // numbered list; one is taken by its number.
    let picked = fixture.rbm(workspace, "0\n", &["submodule", "add"]);
    assert!(picked.status.success(), "{}", stderr(&picked));
    let told = stderr(&picked);
    assert!(told.contains("Directories to register"), "{told}");
    assert!(told.contains("[0] loose (loose)"), "{told}");
    assert!(!told.contains("driver_ws"), "{told}");
    assert!(
        fixture.file().contains("\"broken\", \"loose\"]"),
        "{}",
        fixture.file()
    );

    // With nothing left to offer, that is said, and nothing is asked.
    let nothing = fixture.rbm(workspace, "", &["submodule", "add"]);
    assert!(nothing.status.success(), "{}", stderr(&nothing));
    let told = stderr(&nothing);
    assert!(told.contains("every directory below "), "{told}");
    assert!(!told.contains("nothing to register"), "{told}");
}

#[test]
fn add_ticks_directories_on_a_terminal() {
    let fixture = Fixture::new();

    // Space ticks the one the cursor is on, and Enter takes what is ticked.
    let shown = support::on_a_terminal(
        &fixture.workspace,
        &[],
        &["submodule", "add"],
        Some("Directories to register"),
        &[support::SPACE, support::ENTER].concat(),
    );
    assert!(shown.contains("Directories to register loose"), "{shown:?}");
    assert!(
        fixture.file().contains("\"broken\", \"loose\"]"),
        "{}",
        fixture.file()
    );
}

#[test]
fn remove_takes_one_out_again() {
    let fixture = Fixture::new();
    let workspace = &fixture.workspace;
    let file = fixture.path("rbm.toml").display().to_string();

    // A dry run plans and leaves the file alone.
    let planned = fixture.rbm(
        workspace,
        "",
        &["submodule", "remove", "--dry-run", "nowhere/deep"],
    );
    assert!(planned.status.success(), "{}", stderr(&planned));
    assert!(
        stderr(&planned).contains(&format!("Planned unregister nowhere/deep from {file}")),
        "{}",
        stderr(&planned)
    );
    assert!(fixture.file().contains("nowhere/deep"));

    // What has no services goes without a word about units.
    let broken = fixture.rbm(workspace, "", &["submodule", "remove", "--force", "broken"]);
    assert!(broken.status.success(), "{}", stderr(&broken));
    assert!(
        stderr(&broken).contains(&format!("Unregistered broken from {file}")),
        "{}",
        stderr(&broken)
    );
    assert!(
        !stderr(&broken).contains("units stay installed"),
        "{}",
        stderr(&broken)
    );
    assert_eq!(
        "submodules = [\"perception\", \"nowhere/deep\"]",
        fixture.file().lines().next().unwrap()
    );

    // One with services says what stays behind, and takes a yes.
    let asked = fixture.rbm(workspace, "0\n", &["submodule", "remove", "perception"]);
    assert!(asked.status.success(), "{}", stderr(&asked));
    let told = stderr(&asked);
    assert!(
        told.contains("Unregister perception? Their units stay installed"),
        "{told}"
    );
    assert!(
        told.contains(
            "note: Their units stay installed: `rbm uninstall` in their directories removes them"
        ),
        "{told}"
    );
    assert_eq!(
        "submodules = [\"nowhere/deep\"]",
        fixture.file().lines().next().unwrap()
    );

    // Not there: what is, with what might have been meant.
    let missing = fixture.rbm(workspace, "", &["submodule", "remove", "perception"]);
    assert_eq!(Some(101), missing.status.code());
    assert!(
        stderr(&missing).contains("help: the submodules are: nowhere/deep"),
        "{}",
        stderr(&missing)
    );

    // The last one takes the list with it, and leaves nothing above the rest:
    // a file written by hand keeps no example.
    let last = fixture.rbm(
        workspace,
        "",
        &["submodule", "remove", "-f", "nowhere/deep/rbm.toml"],
    );
    assert!(last.status.success(), "{}", stderr(&last));
    assert!(
        fixture
            .file()
            .starts_with("[[services]]\nname = \"base\"\n"),
        "{}",
        fixture.file()
    );
    let shown = fixture.rbm(workspace, "", &["submodule"]);
    assert_eq!("No submodules registered\n", stdout(&shown));
}

#[test]
fn completion_offers_what_is_registered_and_what_is_below() {
    let fixture = Fixture::new();
    let workspace = &fixture.workspace;
    let unreadable = fixture.unreadable();

    // For `status` and `remove`, the entries of the file, with what stands in them.
    let registered = format!(
        "perception\tvision\nnowhere/deep\tno rbm.toml\nbroken\tcannot be read: {unreadable}"
    );
    assert_eq!(
        registered,
        fixture.offered("zsh", workspace, &["rbm", "submodule", "status", ""])
    );
    assert_eq!(
        registered,
        fixture.offered("zsh", workspace, &["rbm", "submodule", "remove", ""])
    );
    assert_eq!(
        "nowhere/deep",
        fixture.offered("bash", workspace, &["rbm", "submodule", "remove", "now"])
    );
    // From inside one of them, the file named counts.
    assert_eq!(
        registered,
        fixture.offered(
            "zsh",
            &fixture.path("perception/src"),
            &[
                "rbm",
                "-c",
                fixture.path("rbm.toml").to_str().unwrap(),
                "submodule",
                "status",
                ""
            ]
        )
    );

    // For `add`, the directories below, nearest first, as typed from here.
    let below = format!(
        concat!(
            "bare\tno rbm.toml\n",
            "broken\tcannot be read: {}\n",
            "loose\tloose\n",
            "perception\tvision\n",
            "perception/src\tno rbm.toml\n",
            "perception/src/driver_ws\tdriver"
        ),
        unreadable
    );
    assert_eq!(
        below,
        fixture.offered("zsh", workspace, &["rbm", "submodule", "add", ""])
    );
    assert_eq!(
        "loose",
        fixture.offered("bash", workspace, &["rbm", "submodule", "add", "l"])
    );

    // From inside: those of the workspace there, by the way from here.
    std::fs::create_dir_all(fixture.path("perception/src/other")).unwrap();
    assert_eq!(
        "..\tno rbm.toml\n../driver_ws\tdriver\n.\tno rbm.toml",
        fixture.offered(
            "zsh",
            &fixture.path("perception/src/other"),
            &["rbm", "submodule", "add", ""]
        )
    );
}
