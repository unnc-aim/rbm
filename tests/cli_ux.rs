use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Drives the registered completion function for the partial word `comp`, the
/// same way bash calls it on Tab: command, current word, previous word.
const BASH_TAB: &str = r#"
COMP_WORDS=(rbm comp)
COMP_CWORD=1
COMP_TYPE=9
COMPREPLY=()
_clap_complete_rbm rbm comp rbm comp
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

fn rbm() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rbm"))
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Ask the embedded completion engine for candidates, the way a shell stub does.
fn complete(shell: &str, index: usize, words: &[&str]) -> Output {
    rbm()
        .env("RBM_COMPLETE", shell)
        .env("_CLAP_COMPLETE_INDEX", index.to_string())
        .arg("--")
        .args(words)
        .output()
        .expect("run completion callback")
}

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
        match value {
            Some(value) => {
                command.env(key, value);
            }
            None => {
                command.env_remove(key);
            }
        }
    }
    command.env("PATH", path).output().expect("run bash")
}

#[test]
fn top_level_help_lists_subcommands_and_global_options() {
    let output = rbm().arg("--help").output().expect("run rbm --help");

    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("completions"), "stdout was: {text}");
    assert!(text.contains("--color"), "stdout was: {text}");
    assert!(text.contains("--verbose"), "stdout was: {text}");
    assert!(text.contains("--quiet"), "stdout was: {text}");
    assert!(stderr(&output).is_empty(), "help must not write to stderr");
}

#[test]
fn version_is_printed_without_status_output() {
    let output = rbm().arg("--version").output().expect("run rbm --version");

    assert!(output.status.success());
    assert!(
        stdout(&output).starts_with("rbm "),
        "stdout was: {}",
        stdout(&output)
    );
    assert!(stderr(&output).is_empty());
}

#[test]
fn quiet_does_not_hide_usage_errors() {
    let output = rbm()
        .args(["--quiet", "__rbm_missing__"])
        .output()
        .expect("run rbm");

    assert_eq!(Some(2), output.status.code());
    assert!(output.stdout.is_empty());

    let text = stderr(&output);
    assert!(text.contains("error:"), "stderr was: {text}");
}

#[test]
fn invalid_color_is_rejected_before_command_execution() {
    let output = rbm()
        .args(["--color", "rainbow", "completions", "generate", "bash"])
        .output()
        .expect("run rbm");

    assert_eq!(Some(2), output.status.code());
    assert!(output.stdout.is_empty());

    let text = stderr(&output);
    assert!(
        text.contains("invalid value 'rainbow'"),
        "stderr was: {text}"
    );
}

#[test]
fn help_honors_explicit_color_policy_when_redirected() {
    let colored = rbm()
        .args(["--color", "always", "--help"])
        .output()
        .expect("run colored rbm --help");
    assert!(colored.status.success());
    assert!(
        stdout(&colored).contains('\u{1b}'),
        "--color always help must contain ANSI styling"
    );

    let plain = rbm()
        .args(["--color", "never", "--help"])
        .output()
        .expect("run plain rbm --help");
    assert!(plain.status.success());
    assert!(
        !stdout(&plain).contains('\u{1b}'),
        "--color never help must not contain ANSI styling"
    );
}

#[test]
fn generate_writes_only_the_registration_script_to_stdout() {
    for (shell, marker) in [
        ("bash", "RBM_COMPLETE=\"bash\""),
        ("zsh", "#compdef rbm"),
        ("fish", "RBM_COMPLETE=fish"),
    ] {
        let output = rbm()
            .args(["completions", "generate", shell])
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
        .args(["completions", "generate", "bash"])
        .output()
        .expect("run rbm");

    assert!(from_variable.status.success());
    assert_eq!(stdout(&from_command), stdout(&from_variable));
}

#[test]
fn completion_engine_answers_subcommands_flags_and_values() {
    let subcommand = complete("bash", 1, &["rbm", "comp"]);
    assert!(subcommand.status.success());
    assert_eq!("completions", stdout(&subcommand));

    let flag = complete("bash", 1, &["rbm", "--col"]);
    assert!(flag.status.success());
    assert_eq!("--color", stdout(&flag));

    let nested = complete("bash", 2, &["rbm", "completions", ""]);
    assert!(nested.status.success());
    for expected in ["generate", "install", "uninstall"] {
        assert!(
            stdout(&nested).lines().any(|line| line == expected),
            "'{expected}' missing from: {}",
            stdout(&nested)
        );
    }

    let shells = complete("bash", 3, &["rbm", "completions", "generate", ""]);
    assert!(shells.status.success());
    for expected in ["bash", "zsh", "fish"] {
        assert!(
            stdout(&shells).lines().any(|line| line == expected),
            "'{expected}' missing from: {}",
            stdout(&shells)
        );
    }
}

#[test]
fn completion_engine_adds_descriptions_for_zsh_and_fish() {
    let zsh = complete("zsh", 3, &["rbm", "completions", "generate", ""]);
    assert!(zsh.status.success());
    assert!(
        stdout(&zsh).contains("zsh:Zsh (auto-loaded from $fpath)"),
        "zsh candidates were: {}",
        stdout(&zsh)
    );

    let fish = complete("fish", 1, &["rbm", "comp"]);
    assert!(fish.status.success());
    assert!(
        stdout(&fish).starts_with("completions\t"),
        "fish candidates were: {}",
        stdout(&fish)
    );
}

#[test]
fn bash_registration_script_completes_in_a_real_shell() {
    let (temp, path) = sandbox_with_rbm_on_path();
    let script = temp.path().join("rbm.bash");
    let generated = rbm()
        .args(["completions", "generate", "bash"])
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
        .args(["completions", "install", "--user", "--shell", "bash"])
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
        text.contains("candidates=completions"),
        "candidates were: {text}"
    );
}

#[test]
fn user_install_writes_every_shell_under_the_user_directories() {
    let (temp, _) = sandbox_with_rbm_on_path();
    let home = temp.path().display().to_string();

    let install = rbm()
        .args(["completions", "install", "--user"])
        .env("HOME", &home)
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .expect("install user completions");
    assert!(install.status.success(), "stderr was: {}", stderr(&install));
    assert!(
        stderr(&install).contains("fpath"),
        "stderr was: {}",
        stderr(&install)
    );

    for (shell, relative) in [
        ("bash", ".local/share/bash-completion/completions/rbm"),
        ("zsh", ".local/share/zsh/site-functions/_rbm"),
        ("fish", ".config/fish/completions/rbm.fish"),
    ] {
        let installed = fs::read_to_string(temp.path().join(relative))
            .unwrap_or_else(|error| panic!("read {shell} completion: {error}"));
        let generated = rbm()
            .args(["completions", "generate", shell])
            .output()
            .expect("generate script");
        assert_eq!(stdout(&generated), installed, "{shell} script differs");
    }
}

#[test]
fn quiet_install_writes_files_without_status_output() {
    let stage = tempfile::tempdir().expect("create stage");

    let output = rbm()
        .args(["--quiet", "completions", "install", "--system", "--root"])
        .arg(stage.path())
        .output()
        .expect("run quiet install");

    assert!(output.status.success(), "stderr was: {}", stderr(&output));
    assert!(output.stdout.is_empty());
    assert!(stderr(&output).is_empty());
    assert!(
        stage
            .path()
            .join("usr/share/bash-completion/completions/rbm")
            .is_file()
    );
}

#[test]
fn staged_system_install_and_uninstall_use_distribution_paths() {
    let stage = tempfile::tempdir().expect("create stage");

    let install = rbm()
        .args(["completions", "install", "--system", "--root"])
        .arg(stage.path())
        .output()
        .expect("run staged install");
    assert!(install.status.success(), "stderr was: {}", stderr(&install));

    let zsh_dir = if std::fs::read_to_string("/etc/os-release")
        .is_ok_and(|content| content.contains("ID_LIKE=debian") || content.contains("ID=debian"))
    {
        "usr/share/zsh/vendor-completions"
    } else {
        "usr/share/zsh/site-functions"
    };
    for relative in [
        "usr/share/bash-completion/completions/rbm",
        "usr/share/fish/vendor_completions.d/rbm.fish",
    ] {
        assert!(
            stage.path().join(relative).is_file(),
            "{relative} was not staged"
        );
    }
    assert!(
        stage.path().join(zsh_dir).join("_rbm").is_file(),
        "{zsh_dir}/_rbm was not staged"
    );

    let uninstall = rbm()
        .args(["completions", "uninstall", "--system", "--root"])
        .arg(stage.path())
        .output()
        .expect("run staged uninstall");
    assert!(uninstall.status.success());
    assert!(
        !stage
            .path()
            .join("usr/share/bash-completion/completions/rbm")
            .exists()
    );

    let again = rbm()
        .args(["completions", "uninstall", "--system", "--root"])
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

#[test]
fn system_install_without_root_is_rejected_with_guidance() {
    let uid = Command::new("id").arg("-u").output().expect("run id");
    if stdout(&uid).trim() == "0" {
        return;
    }

    let output = rbm()
        .args(["completions", "install", "--system"])
        .output()
        .expect("run rbm");

    assert_eq!(Some(101), output.status.code());
    assert!(output.stdout.is_empty());
    let text = stderr(&output);
    assert!(text.contains("requires root"), "stderr was: {text}");
    assert!(text.contains("sudo"), "stderr was: {text}");
}
