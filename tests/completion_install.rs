//! Completion installed the way a user gets it: the registration scripts
//! `rbm` generates, where `rbm set completion install` puts them, the startup
//! files it hooks, and a real bash, zsh or fish completing by Tab afterwards.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

mod support;

use support::{painted, program as rbm, stderr, stdout};

/// Drives the registered completion function for the partial word `sub`, the
/// same way bash calls it on Tab: command, current word, previous word.
const BASH_TAB: &str = r#"
COMP_WORDS=(rbm sub)
COMP_CWORD=1
COMP_TYPE=9
COMPREPLY=()
_clap_complete_rbm rbm sub rbm sub
printf 'candidates=%s\n' "${COMPREPLY[*]}"
"#;

/// Sources a registration script, then completes through it.
fn direct_probe() -> String {
    format!("source \"$1\"\ncomplete -p rbm{BASH_TAB}")
}

/// Sources bash-completion and loads a freshly installed file the way the
/// first Tab press does. Loader names differ between bash-completion releases.
fn lazy_probe() -> String {
    format!(
        r#"source "$1"
for loader in _comp_load_completion __load_completion _completion_loader; do
    if declare -F "$loader" >/dev/null; then
        "$loader" rbm
        break
    fi
done
complete -p rbm{BASH_TAB}"#
    )
}

const BASH_COMPLETION: &str = "/usr/share/bash-completion/bash_completion";

/// Put the test binary on `PATH` under its real name; stubs call `rbm` by name.
fn sandbox_with_rbm_on_path() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().expect("create sandbox");
    let bin_dir = temp.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("create bin directory");
    fs::copy(env!("CARGO_BIN_EXE_rbm"), bin_dir.join("rbm")).expect("copy rbm");
    let path = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    (temp, PathBuf::from(path))
}

fn bash(script: &str, source: &Path, path: PathBuf, envs: &[(&str, Option<&str>)]) -> Output {
    let mut command = Command::new("bash");
    command.args(["--noprofile", "--norc", "-c", script, "probe"]);
    command.arg(source);
    for (key, value) in envs {
        if let Some(value) = value {
            command.env(key, value);
        } else {
            command.env_remove(key);
        }
    }
    command.env("PATH", path).output().expect("run bash")
}

#[test]
fn generate_writes_only_the_registration_script_to_stdout() {
    for (shell, marker) in [
        ("bash", "RBM_COMPLETE=\"bash\""),
        ("zsh", "#compdef rbm"),
        ("fish", "RBM_COMPLETE=fish"),
    ] {
        let output = rbm()
            .args(["set", "completion", "generate", shell])
            .output()
            .unwrap_or_else(|error| panic!("generate {shell}: {error}"));

        assert!(output.status.success(), "generate {shell} failed");
        let text = stdout(&output);
        assert!(text.contains(marker), "{shell} script was: {text}");
        assert!(text.contains("rbm"), "{shell} script was: {text}");
        assert!(
            stderr(&output).is_empty(),
            "{shell} generate must not write status lines"
        );
    }
}

#[test]
fn registration_script_is_also_emitted_by_the_completion_variable() {
    // `RBM_COMPLETE=bash rbm` is the one-liner users can source from a shell rc.
    let from_variable = rbm().env("RBM_COMPLETE", "bash").output().expect("run rbm");
    let from_command = rbm()
        .args(["set", "completion", "generate", "bash"])
        .output()
        .expect("run rbm");

    assert!(from_variable.status.success());
    assert_eq!(stdout(&from_command), stdout(&from_variable));
}

#[test]
fn bash_registration_script_completes_in_a_real_shell() {
    let (temp, path) = sandbox_with_rbm_on_path();
    let script = temp.path().join("rbm.bash");
    let generated = rbm()
        .args(["set", "completion", "generate", "bash"])
        .output()
        .expect("generate bash script");
    fs::write(&script, &generated.stdout).expect("write bash script");

    let output = bash(&direct_probe(), &script, path, &[]);

    assert!(
        output.status.success(),
        "bash probe failed: {}{}",
        stdout(&output),
        stderr(&output)
    );
    let text = stdout(&output);
    assert_tab_completion_works(&text);
}

#[test]
fn installed_user_completion_is_picked_up_by_bash_completion_without_restart() {
    if !Path::new(BASH_COMPLETION).exists() {
        // Nothing to prove without bash-completion; the file location is covered elsewhere.
        return;
    }
    let (temp, path) = sandbox_with_rbm_on_path();
    let home = temp.path().display().to_string();

    // Install only for this temporary HOME, never into the real one.
    let install = rbm()
        .args(["set", "completion", "install", "--user", "--shell", "bash"])
        .env("HOME", &home)
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("install bash completion");
    assert!(install.status.success(), "stderr was: {}", stderr(&install));
    assert!(
        temp.path()
            .join(".local/share/bash-completion/completions/rbm")
            .is_file()
    );

    // A fresh bash loads the new file on its first Tab instead of at startup.
    let output = bash(
        &lazy_probe(),
        Path::new(BASH_COMPLETION),
        path,
        &[
            ("HOME", Some(&home)),
            ("XDG_DATA_HOME", None),
            ("XDG_DATA_DIRS", None),
        ],
    );

    let text = stdout(&output);
    assert!(
        output.status.success(),
        "bash-completion probe failed: {text}{}",
        stderr(&output)
    );
    assert_tab_completion_works(&text);
}

/// The probe output must show `rbm` registered and the partial word completed.
fn assert_tab_completion_works(text: &str) {
    let registration = text
        .lines()
        .find(|line| line.starts_with("complete "))
        .unwrap_or_else(|| panic!("rbm was not registered: {text}"));
    assert!(
        registration.contains("-F _clap_complete_rbm rbm"),
        "unexpected registration: {registration}"
    );
    assert!(
        text.contains("candidates=submodule"),
        "candidates were: {text}"
    );
}

#[test]
fn quiet_install_writes_files_without_status_output() {
    let stage = tempfile::tempdir().expect("create stage");

    let output = rbm()
        .args([
            "--quiet",
            "set",
            "completion",
            "install",
            "--global",
            "--root",
        ])
        .arg(stage.path())
        .output()
        .expect("run quiet install");

    assert!(output.status.success(), "stderr was: {}", stderr(&output));
    assert!(output.stdout.is_empty());
    assert!(stderr(&output).is_empty());
    assert!(
        stage
            .path()
            .join(system_bash_file().strip_prefix("/").expect("absolute"))
            .is_file()
    );
}

/// Where this machine keeps its system-wide bash completion: next to the
/// bash-completion package when there is one, in /usr/local otherwise.
fn system_bash_file() -> PathBuf {
    let directory = if Path::new("/usr/share/bash-completion/completions").is_dir() {
        "/usr/share/bash-completion/completions"
    } else {
        "/usr/local/share/bash-completion/completions"
    };
    PathBuf::from(directory).join("rbm")
}

/// A staged system install puts every file in the local-software layout, which
/// is the same on every Linux distribution and on macOS.
#[test]
fn staged_system_install_and_uninstall_use_one_layout_on_every_platform() {
    let stage = tempfile::tempdir().expect("create stage");

    let install = rbm()
        .args(["set", "completion", "install", "--global", "--root"])
        .arg(stage.path())
        .output()
        .expect("run staged install");
    assert!(install.status.success(), "stderr was: {}", stderr(&install));

    let bash = system_bash_file();
    for relative in [
        bash.strip_prefix("/").expect("absolute"),
        Path::new("usr/local/share/zsh/site-functions/_rbm"),
    ] {
        assert!(
            stage.path().join(relative).is_file(),
            "{} was not staged",
            relative.display()
        );
    }
    // fish goes where the installed fish looks, /etc/fish/completions on a
    // stock build and the Homebrew prefix on one built by Homebrew.
    let fish_files = files_named(stage.path(), "rbm.fish");
    assert_eq!(1, fish_files.len(), "fish completion was not staged once");
    assert!(
        fish_files[0].ends_with("etc/fish/completions/rbm.fish"),
        "unexpected fish completion path {}",
        fish_files[0].display()
    );
    assert!(
        !stderr(&install).contains("help:"),
        "a staged file activates nothing, so there is nothing left to advise"
    );

    let uninstall = rbm()
        .args(["set", "completion", "uninstall", "--global", "--root"])
        .arg(stage.path())
        .output()
        .expect("run staged uninstall");
    assert!(uninstall.status.success());
    assert!(files_named(stage.path(), "rbm").is_empty());
    assert!(files_named(stage.path(), "_rbm").is_empty());
    assert!(files_named(stage.path(), "rbm.fish").is_empty());

    let again = rbm()
        .args(["set", "completion", "uninstall", "--global", "--root"])
        .arg(stage.path())
        .output()
        .expect("run staged uninstall again");
    assert!(again.status.success());
    assert!(
        stderr(&again).contains("Skipped"),
        "stderr was: {}",
        stderr(&again)
    );
}

/// Every file below `root` whose file name is `name`, anywhere in the tree.
fn files_named(root: &Path, name: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("read staged directory") {
            let path = entry.expect("staged entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.file_name().is_some_and(|file_name| file_name == name) {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

#[test]
fn system_install_without_root_is_rejected_with_guidance() {
    let uid = Command::new("id").arg("-u").output().expect("run id");
    if stdout(&uid).trim() == "0" {
        return;
    }
    let home = tempfile::tempdir().expect("private home");

    let output = in_home(&mut rbm(), home.path())
        .args(["set", "completion", "install", "--global"])
        .output()
        .expect("run rbm");

    // Where this machine has rbm's completion in place already, there is
    // nothing for root to write: said so, and no password asked for.
    if output.status.success() {
        let text = stderr(&output);
        assert!(text.contains("Unchanged"), "stderr was: {text}");
        assert!(!text.contains("Installed"), "stderr was: {text}");
        return;
    }
    assert_eq!(Some(101), output.status.code());
    assert!(output.stdout.is_empty());
    // Cargo's shape: the failure, a blank line, then plain `help: ...`.
    let text = stderr(&output);
    assert_eq!(
        1,
        text.lines()
            .filter(|line| line.starts_with("error:"))
            .count(),
        "stderr was: {text}"
    );
    assert!(
        text.contains(
            "error: `rbm set completion install --global` changes the system directories, \
             which needs root"
        ) && text.contains("\n\nhelp: rerun it with sudo, or install for the current user only",),
        "stderr was: {text}"
    );

    let colored = rbm()
        .args([
            "--color",
            "always",
            "set",
            "completion",
            "install",
            "--global",
        ])
        .output()
        .expect("run rbm with color");
    assert!(
        stderr(&colored).contains(&format!(
            "{}: `rbm set completion install",
            painted(&["1", "91"], "error")
        )),
        "stderr was: {}",
        stderr(&colored)
    );
}

/// Run a command with a private home so that no real startup file is touched.
fn in_home<'a>(command: &'a mut Command, home: &Path) -> &'a mut Command {
    command
        .env("HOME", home)
        .env_remove("ZDOTDIR")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("SUDO_USER");
    command
}

const ALL_SHELLS: [(&str, &str, &str, &str); 3] = [
    // (shell, completion file, startup file, what the startup hook sets up)
    (
        "bash",
        ".local/share/bash-completion/completions/rbm",
        ".bashrc",
        "PATH",
    ),
    (
        "zsh",
        ".local/share/zsh/site-functions/_rbm",
        ".zshenv",
        "fpath",
    ),
    (
        "fish",
        ".config/fish/completions/rbm.fish",
        ".config/fish/config.fish",
        "fish_add_path",
    ),
];

fn install_for(home: &Path, shells: &[&str], extra: &[&str]) -> Output {
    let mut command = rbm();
    let mut command = command.args(["set", "completion", "install", "--user"]);
    for shell in shells {
        command = command.args(["--shell", shell]);
    }
    in_home(command.args(extra), home)
        .output()
        .expect("install user completions")
}

#[test]
fn user_install_writes_files_and_startup_hooks_for_the_selected_shells() {
    let (temp, _) = sandbox_with_rbm_on_path();
    let home = temp.path();
    let shells: Vec<&str> = ALL_SHELLS.iter().map(|(shell, ..)| *shell).collect();

    let install = install_for(home, &shells, &[]);
    assert!(install.status.success(), "stderr was: {}", stderr(&install));

    for (shell, completion, startup, hook) in ALL_SHELLS {
        let installed = fs::read_to_string(home.join(completion))
            .unwrap_or_else(|error| panic!("read {shell} completion: {error}"));
        let generated = rbm()
            .args(["set", "completion", "generate", shell])
            .output()
            .expect("generate script");
        assert_eq!(stdout(&generated), installed, "{shell} script differs");

        let text = fs::read_to_string(home.join(startup))
            .unwrap_or_else(|error| panic!("read {startup}: {error}"));
        assert!(text.contains("# >>> rbm >>>"), "{startup}:\n{text}");
        assert!(text.contains(hook), "{startup} lacks {hook}:\n{text}");
        // Only readable text goes in: no build path, no machine-specific directory.
        assert!(
            !text.contains("/target/"),
            "{startup} leaked a build path:\n{text}"
        );
    }
    let report = stderr(&install);
    for expected in [
        "Installed bash completion",
        "Installed zsh completion",
        "Installed fish completion",
        "(zsh: PATH, fpath)",
        "(fish: PATH)",
    ] {
        assert!(
            report.contains(expected),
            "{expected} missing from:\n{report}"
        );
    }
}

#[test]
fn an_install_again_finds_the_completion_in_place_already() {
    let (temp, _) = sandbox_with_rbm_on_path();
    let home = temp.path();
    let shells: Vec<&str> = ALL_SHELLS.iter().map(|(shell, ..)| *shell).collect();
    assert!(install_for(home, &shells, &[]).status.success());

    // Again, with one file read-only: nothing is written, as that file cannot
    // be, and each file is said to be unchanged.
    let bash = home.join(".local/share/bash-completion/completions/rbm");
    readonly(&bash, true);
    let again = install_for(home, &shells, &[]);
    assert!(again.status.success(), "stderr was: {}", stderr(&again));
    let report = stderr(&again);
    for (shell, ..) in ALL_SHELLS {
        assert!(
            report.contains(&format!("Unchanged {shell} completion")),
            "stderr was: {report}"
        );
    }
    for absent in ["Installed", "Updated", "open a new"] {
        assert!(!report.contains(absent), "{absent} in:\n{report}");
    }

    // One that differs is written again, and only that one.
    readonly(&bash, false);
    fs::write(&bash, "# mine\n").expect("another script");
    let mixed = install_for(home, &shells, &[]);
    assert!(mixed.status.success(), "stderr was: {}", stderr(&mixed));
    assert!(
        stderr(&mixed).contains("Installed bash completion"),
        "stderr was: {}",
        stderr(&mixed)
    );
    assert!(
        stderr(&mixed).contains("Unchanged zsh completion"),
        "stderr was: {}",
        stderr(&mixed)
    );
}

/// Make the file read-only, or writable again.
fn readonly(path: &Path, on: bool) {
    let mut permissions = fs::metadata(path).expect("file mode").permissions();
    permissions.set_readonly(on);
    fs::set_permissions(path, permissions).expect("change the file mode");
}

#[test]
fn a_selected_shell_is_the_only_one_that_gets_files_and_hooks() {
    let (temp, _) = sandbox_with_rbm_on_path();
    let home = temp.path();

    let install = install_for(home, &["zsh"], &[]);
    assert!(install.status.success(), "stderr was: {}", stderr(&install));

    assert!(home.join(".local/share/zsh/site-functions/_rbm").is_file());
    assert!(
        !home
            .join(".local/share/bash-completion/completions/rbm")
            .exists()
    );
    assert!(!home.join(".config/fish/completions/rbm.fish").exists());
    assert!(home.join(".zshenv").is_file());
    assert!(!home.join(".bashrc").exists());
    assert!(!home.join(".config/fish/config.fish").exists());
}

#[test]
fn no_rc_writes_completion_files_but_never_a_startup_file() {
    let (temp, _) = sandbox_with_rbm_on_path();
    let home = temp.path();
    fs::write(home.join(".zshenv"), "# mine\n").expect("write .zshenv");

    let install = install_for(home, &[], &["--no-rc"]);
    assert!(install.status.success(), "stderr was: {}", stderr(&install));

    for (shell, completion, startup, _) in ALL_SHELLS {
        assert!(
            home.join(completion).is_file(),
            "{shell} completion is missing"
        );
        if shell != "zsh" {
            assert!(
                !home.join(startup).exists(),
                "{startup} must not be created"
            );
        }
    }
    assert_eq!(
        "# mine\n",
        fs::read_to_string(home.join(".zshenv")).unwrap()
    );
}

#[test]
fn uninstall_removes_files_and_hooks_and_keeps_the_users_own_lines() {
    let (temp, _) = sandbox_with_rbm_on_path();
    let home = temp.path();
    fs::write(home.join(".zshenv"), "export EDITOR=vim\n").expect("write .zshenv");
    let shells: Vec<&str> = ALL_SHELLS.iter().map(|(shell, ..)| *shell).collect();
    assert!(install_for(home, &shells, &[]).status.success());

    let uninstall = in_home(&mut rbm(), home)
        .args(["set", "completion", "uninstall", "--user"])
        .output()
        .expect("uninstall user completions");
    assert!(
        uninstall.status.success(),
        "stderr was: {}",
        stderr(&uninstall)
    );

    for (_, completion, startup, _) in ALL_SHELLS {
        assert!(
            !home.join(completion).exists(),
            "{completion} was left behind"
        );
        if startup != ".zshenv" {
            assert!(!home.join(startup).exists(), "{startup} was left behind");
        }
    }
    // The user's own lines survive; a block that was all there was takes the file with it.
    assert_eq!(
        "export EDITOR=vim\n",
        fs::read_to_string(home.join(".zshenv")).unwrap()
    );
    let report = stderr(&uninstall);
    assert!(report.contains("Removed bash completion"), "{report}");
    assert!(report.contains("which only held the rbm block"), "{report}");
}

/// Where a shell is, when this machine has it at all.
fn find_program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join(name))
            .find(|program| program.is_file())
    })
}

/// A private home with the rbm binary where `install.sh` puts it for a user,
/// and the machine's own `PATH`, which does not contain that directory.
fn user_sandbox() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().expect("create sandbox");
    let bin_dir = temp.path().join(".local/bin");
    fs::create_dir_all(&bin_dir).expect("create user bin directory");
    fs::copy(env!("CARGO_BIN_EXE_rbm"), bin_dir.join("rbm")).expect("copy rbm");
    let path = PathBuf::from(std::env::var_os("PATH").unwrap_or_default());
    (temp, path)
}

/// Run a shell the way a user opens it after the install: its normal startup
/// files are read, and `rbm` can only be found through the hook they carry.
fn open_shell(program: &Path, home: &Path, path: &Path, arguments: &[&str]) -> Output {
    let mut command = Command::new(program);
    command.args(arguments);
    command
        .env("HOME", home)
        .env("PATH", path)
        .env_remove("ZDOTDIR")
        .env_remove("BASH_ENV")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CONFIG_HOME");
    command.output().expect("run shell")
}

/// Guards against a vacuous pass: the test needs `rbm` to be unreachable
/// until a startup hook puts `~/.local/bin` on `PATH`.
fn rbm_is_reachable_without_the_hook(path: &Path) -> bool {
    Command::new("rbm")
        .arg("--version")
        .env("PATH", path)
        .output()
        .is_ok_and(|output| output.status.success())
}

/// Drives a new zsh through zpty, zsh's own pseudo-terminal: each LINE is
/// typed, followed by Tab, and the line as it then stands is printed.
const ZSH_TAB: &str = r##"
zmodload zsh/zpty zsh/zselect
out=$1
directory=$2
shift 2
export RBM_OUT=$out
# Ubuntu's /etc/zsh/zshrc runs compinit of its own before ~/.zshrc, and stops
# with a question where zsh's directories look insecure, as on a CI image: the
# compinit typed below is enough.
export skip_global_compinit=1
zpty z zsh -i
# What a user's ~/.zshrc does before completion works, and a key that hands
# the line being edited to this script instead of running it.
zpty -w z 'autoload -Uz compinit && compinit -u; dump-buffer() { print -r -- "$BUFFER" > "$RBM_OUT"; BUFFER= }; zle -N dump-buffer; bindkey "^G" dump-buffer'
zpty -w z "cd $directory"
for line in "$@"; do
  : > "$out"
  zpty -w -n z "$line"$'\t\C-g'
  for (( i = 0; i < 100; i++ )); do
    [[ -s "$out" ]] && break
    zselect -t 5
  done
  cat "$out"
done
zpty -w z exit
"##;

#[test]
fn zsh_startup_hook_makes_completion_work_in_a_new_shell() {
    let Some(zsh) = find_program("zsh") else {
        eprintln!("skipped: zsh is not installed");
        return;
    };
    let (temp, path) = user_sandbox();
    if rbm_is_reachable_without_the_hook(&path) {
        return;
    }
    let home = temp.path();
    let install = install_for(home, &["zsh"], &[]);
    assert!(install.status.success(), "stderr was: {}", stderr(&install));

    // A workspace, so that there are services to complete by a loose match.
    let workspace = home.join("ws");
    fs::create_dir_all(&workspace).expect("create the workspace");
    fs::write(
        workspace.join("rbm.toml"),
        concat!(
            "[[services]]\n",
            "name = \"ros2-demo-talker\"\n",
            "command = \"ros2 launch demo_nodes_cpp talker.launch.xml\"\n",
            "[[services]]\n",
            "name = \"ros2-demo-listener\"\n",
            "command = \"ros2 launch demo_nodes_cpp listener.launch.xml\"\n",
            "[[services]]\n",
            "name = \"ros2-soem-bringup\"\n",
            "command = \"ros2 launch soem_bringup bringup.launch.xml\"\n",
        ),
    )
    .expect("write the config");
    fs::write(home.join("zsh_tab.zsh"), ZSH_TAB).expect("write the driver");
    fn text(path: &Path) -> &str {
        path.to_str().expect("the path is UTF-8")
    }

    // A new zsh reads ~/.zshenv first; the user's compinit, later in their own
    // configuration, then finds the completion function through fpath.
    let output = open_shell(
        &zsh,
        home,
        &path,
        &[
            "-f",
            text(&home.join("zsh_tab.zsh")),
            text(&home.join("line")),
            text(&workspace),
            "rbm set co",
            "rbm status bri",
            "rbm status dlt",
        ],
    );
    assert!(
        output.status.success(),
        "zsh probe failed: {}{}",
        stdout(&output),
        stderr(&output)
    );
    // A subcommand by its beginning, then a service by a word inside its name
    // and by scattered letters: zsh keeps what rbm offers, however loosely it
    // matched.
    let text = stdout(&output);
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let expected = [
        "rbm set completion",
        "rbm status ros2-soem-bringup",
        "rbm status ros2-demo-listener",
    ];
    assert_eq!(expected.as_slice(), lines.as_slice(), "the lines after Tab");
}

#[test]
fn fish_startup_hook_adds_path_and_completion_works_in_a_new_fish() {
    let Some(fish) = find_program("fish") else {
        eprintln!("skipped: fish is not installed");
        return;
    };
    let (temp, path) = user_sandbox();
    if rbm_is_reachable_without_the_hook(&path) {
        return;
    }
    let home = temp.path();
    let install = install_for(home, &["fish"], &[]);
    assert!(install.status.success(), "stderr was: {}", stderr(&install));

    let probe = r#"command -v rbm >/dev/null; or exit 9
contains $HOME/.local/bin $PATH; or exit 8
complete --do-complete="rbm set co""#;
    let output = open_shell(&fish, home, &path, &["-c", probe]);

    assert!(
        output.status.success(),
        "fish probe failed: {}{}",
        stdout(&output),
        stderr(&output)
    );
    assert!(
        stdout(&output).starts_with("completion\t"),
        "fish candidates were: {}",
        stdout(&output)
    );
}

#[test]
fn fish_hooks_follow_xdg_config_home_into_a_new_fish() {
    let Some(fish) = find_program("fish") else {
        eprintln!("skipped: fish is not installed");
        return;
    };
    let (temp, path) = user_sandbox();
    if rbm_is_reachable_without_the_hook(&path) {
        return;
    }
    let home = temp.path();
    let xdg = home.join("xdg");
    // The same variable when rbm writes and when the shell reads.
    let mut command = rbm();
    command.args(["set", "completion", "install", "--user", "--shell", "fish"]);
    let install = in_home(&mut command, home)
        .env("XDG_CONFIG_HOME", &xdg)
        .output()
        .expect("install user completions");
    assert!(install.status.success(), "stderr was: {}", stderr(&install));
    assert!(xdg.join("fish/config.fish").is_file());
    assert!(xdg.join("fish/completions/rbm.fish").is_file());
    assert!(
        !home.join(".config").exists(),
        "fish reads nothing under ~/.config while XDG_CONFIG_HOME is set"
    );

    let probe = r#"command -v rbm >/dev/null; or exit 9
contains $HOME/.local/bin $PATH; or exit 8
complete --do-complete="rbm set co""#;
    let output = Command::new(&fish)
        .args(["-c", probe])
        .env("HOME", home)
        .env("PATH", &path)
        .env("XDG_CONFIG_HOME", &xdg)
        .env_remove("XDG_DATA_HOME")
        .output()
        .expect("run fish");
    assert!(
        output.status.success(),
        "fish probe failed: {}{}",
        stdout(&output),
        stderr(&output)
    );
    assert!(
        stdout(&output).starts_with("completion\t"),
        "fish candidates were: {}",
        stdout(&output)
    );
}

#[test]
fn bash_startup_hooks_reach_login_and_interactive_shells() {
    let Some(bash) = find_program("bash") else {
        eprintln!("skipped: bash is not installed");
        return;
    };
    let (temp, path) = user_sandbox();
    if rbm_is_reachable_without_the_hook(&path) {
        return;
    }
    let home = temp.path();
    let install = install_for(home, &["bash"], &[]);
    assert!(install.status.success(), "stderr was: {}", stderr(&install));

    // Terminal.app and console logins open login shells, which read .profile
    // here; desktop terminals open interactive shells, which read .bashrc.
    for mode in [["--login", "-c"], ["-i", "-c"]] {
        let output = open_shell(&bash, home, &path, &[mode[0], mode[1], "command -v rbm"]);
        let found = stdout(&output);
        assert!(
            output.status.success(),
            "bash {mode:?} failed: {found}{}",
            stderr(&output)
        );
        // System-wide rc files may print a banner first; the answer comes last.
        let expected = home.join(".local/bin/rbm").display().to_string();
        assert!(
            found.trim_end().ends_with(&expected),
            "bash {mode:?} found: {found}"
        );
    }
}
