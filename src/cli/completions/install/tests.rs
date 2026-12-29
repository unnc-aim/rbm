use std::fs;

use tempfile::TempDir;

use std::path::{Path, PathBuf};

use super::*;
use crate::cli::args::CompletionShell;
use crate::cli::completions::{Account, Environment};
use crate::cli::test_support::text_shell;

fn account(home: PathBuf) -> Account {
    Account {
        home,
        login_shell: PathBuf::from("/bin/bash"),
        data_home: None,
        config_home: None,
        owner: None,
    }
}

fn target(scope: InstallScope, root: Option<&Path>) -> InstallTarget {
    InstallTarget::new(
        scope,
        root.map(Path::to_path_buf),
        account(PathBuf::from("/home/ros")),
        Environment::default(),
    )
}

#[test]
fn system_files_follow_the_layout_of_the_machine() {
    let target = target(InstallScope::System, None);
    for (shell, expected) in [
        (
            CompletionShell::Bash,
            paths::bash_system_directory().join("rbm"),
        ),
        (
            CompletionShell::Zsh,
            PathBuf::from("/usr/local/share/zsh/site-functions/_rbm"),
        ),
        (
            CompletionShell::Fish,
            PathBuf::from("/etc/fish/completions/rbm.fish"),
        ),
    ] {
        assert_eq!(expected, target.completion_path(shell), "{shell:?}");
    }
}

#[test]
fn user_files_follow_the_xdg_directories() {
    let target = target(InstallScope::User, None);
    for (shell, expected) in [
        (
            CompletionShell::Bash,
            "/home/ros/.local/share/bash-completion/completions/rbm",
        ),
        (
            CompletionShell::Zsh,
            "/home/ros/.local/share/zsh/site-functions/_rbm",
        ),
        (
            CompletionShell::Fish,
            "/home/ros/.config/fish/completions/rbm.fish",
        ),
    ] {
        assert_eq!(
            PathBuf::from(expected),
            target.completion_path(shell),
            "{shell:?}"
        );
    }
}

#[test]
fn user_hooks_put_the_binary_on_path_and_the_completion_on_fpath() {
    let target = target(InstallScope::User, None);
    for (shell, expected) in [
        // A bare ~/.bashrc does not load bash-completion itself, which is
        // what reads the completion file.
        (CompletionShell::Bash, vec!["PATH", "completion"]),
        (CompletionShell::Fish, vec!["PATH"]),
        (CompletionShell::Zsh, vec!["PATH", "fpath"]),
    ] {
        assert_eq!(expected, effects(&target.hooks(shell)), "{shell:?}");
    }
}

fn effects(hooks: &[Hook]) -> Vec<&str> {
    hooks.iter().map(|hook| hook.effect).collect()
}

#[test]
fn system_hooks_are_only_needed_when_zsh_does_not_look_in_site_functions() {
    // Stock zsh everywhere, and a machine without zsh: nothing to configure.
    for shell in CompletionShell::ALL {
        assert!(
            target(InstallScope::System, None).hooks(shell).is_empty(),
            "{shell:?}"
        );
    }

    // Homebrew's zsh is built with its own site directory.
    let homebrew = Environment {
        zsh_fpath: Some(vec![PathBuf::from(
            "/opt/homebrew/share/zsh/site-functions",
        )]),
        ..Environment::default()
    };
    let target = InstallTarget::new(
        InstallScope::System,
        None,
        account(PathBuf::from("/home/ros")),
        homebrew,
    );
    assert!(target.hooks(CompletionShell::Bash).is_empty());
    assert!(target.hooks(CompletionShell::Fish).is_empty());
    let hook = &target.hooks(CompletionShell::Zsh)[0];
    assert_eq!("fpath", hook.effect);
    assert!(
        hook.code
            .starts_with("case \" $fpath \" in *\" /usr/local/share/zsh/site-functions \"*"),
        "{}",
        hook.code
    );
}

#[test]
fn staged_system_install_and_uninstall_round_trip() {
    let stage = TempDir::new().unwrap();
    let target = target(InstallScope::System, Some(stage.path()));
    let (shell, human) = text_shell();

    install(&target, CompletionShell::Bash, false, &shell).unwrap();
    let expected = stage
        .path()
        .join(paths::bash_system_directory().strip_prefix("/").unwrap())
        .join("rbm");
    let script = fs::read_to_string(&expected).unwrap();
    assert!(script.contains("RBM_COMPLETE=\"bash\""));
    assert!(human.text().contains("Installed bash completion"));
    assert!(
        !human.text().contains("note:"),
        "a staged file activates nothing, so there is no advice:\n{}",
        human.text()
    );

    // Again: the file is as this install writes it, and nothing is written.
    human.clear();
    install(&target, CompletionShell::Bash, false, &shell).unwrap();
    assert!(
        human.text().contains("Unchanged bash completion"),
        "{}",
        human.text()
    );

    uninstall(&target, CompletionShell::Bash, &shell).unwrap();
    assert!(!expected.exists());
}

#[test]
fn staged_user_install_never_touches_startup_files() {
    let stage = TempDir::new().unwrap();
    let target = target(InstallScope::User, Some(stage.path()));
    let (shell, human) = text_shell();

    install(&target, CompletionShell::Zsh, false, &shell).unwrap();
    assert_eq!(
        None,
        target.completion_owner(),
        "a staged tree is nobody's home"
    );
    assert!(
        stage
            .path()
            .join("home/ros/.local/share/zsh/site-functions/_rbm")
            .is_file()
    );

    // Startup files are only ever edited in place, so staging reports nothing about them.
    install_hooks(&target, &[CompletionShell::Zsh], &shell).unwrap();
    assert!(hook_shells(&target, &[CompletionShell::Zsh], false).is_empty());
    uninstall_hooks(&target, &[], &shell).unwrap();
    let text = human.text();
    assert!(
        !text.contains("Updated") && !text.contains("Removed"),
        "staging must leave startup files alone:\n{text}"
    );

    uninstall(&target, CompletionShell::Zsh, &shell).unwrap();
    assert!(
        !stage
            .path()
            .join("home/ros/.local/share/zsh/site-functions/_rbm")
            .exists()
    );
}

#[test]
fn the_hook_of_fish_follows_xdg_config_home() {
    let home = TempDir::new().unwrap();
    let mut own = account(home.path().to_path_buf());
    own.config_home = Some(home.path().join("xdg"));
    let target = InstallTarget::new(InstallScope::User, None, own, Environment::default());
    let (shell, _) = text_shell();
    let selected = vec![CompletionShell::Fish];

    install_hooks(&target, &selected, &shell).unwrap();
    let file = home.path().join("xdg/fish/config.fish");
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .contains(startup::BLOCK_BEGIN),
    );
    assert!(
        !home.path().join(".config/fish/config.fish").exists(),
        "fish reads nothing under ~/.config while XDG_CONFIG_HOME is set"
    );
    // The completion file is under the same directory.
    assert_eq!(
        home.path().join("xdg/fish/completions/rbm.fish"),
        target.completion_path(CompletionShell::Fish)
    );

    uninstall_hooks(&target, &selected, &shell).unwrap();
    assert!(!file.exists());
}

#[test]
fn uninstall_reports_missing_files_without_failing() {
    let stage = TempDir::new().unwrap();
    let target = target(InstallScope::System, Some(stage.path()));
    let (shell, human) = text_shell();
    uninstall(&target, CompletionShell::Fish, &shell).unwrap();
    assert_eq!(
        "     Skipped fish completion is not installed\n",
        human.text()
    );
}

#[test]
fn hooks_are_written_once_and_removed_with_the_install() {
    let home = TempDir::new().unwrap();
    let target = InstallTarget::new(
        InstallScope::User,
        None,
        account(home.path().to_path_buf()),
        Environment::default(),
    );
    let (shell, human) = text_shell();
    let selected = CompletionShell::ALL.to_vec();
    assert_eq!(selected, hook_shells(&target, &selected, false));

    install_hooks(&target, &selected, &shell).unwrap();
    for file in [".zshenv", ".bashrc", ".profile", ".config/fish/config.fish"] {
        let text = fs::read_to_string(home.path().join(file)).unwrap();
        assert!(text.contains(startup::BLOCK_BEGIN), "{file}:\n{text}");
        assert!(text.contains("PATH"), "{file}:\n{text}");
    }
    assert!(
        human.text().contains(&format!(
            "Updated {} (zsh: PATH, fpath)",
            home.path().join(".zshenv").display()
        )),
        "{}",
        human.text()
    );
    let updated = human
        .text()
        .lines()
        .filter(|line| line.contains("Updated"))
        .count();
    assert_eq!(4, updated);

    // Running the install again changes nothing and says nothing about it.
    human.clear();
    install_hooks(&target, &selected, &shell).unwrap();
    assert!(
        !human.text().contains("Updated"),
        "a second run must be silent:\n{}",
        human.text()
    );

    uninstall_hooks(&target, &selected, &shell).unwrap();
    for file in [".zshenv", ".bashrc", ".profile", ".config/fish/config.fish"] {
        assert!(
            !home.path().join(file).exists(),
            "{file} only held the rbm block and should be gone"
        );
    }
}

#[test]
fn hooks_follow_the_installed_shells_and_skip_what_needs_none() {
    let environment = Environment {
        installed: vec![CompletionShell::Fish],
        ..Environment::default()
    };
    let user = InstallTarget::new(
        InstallScope::User,
        None,
        account(PathBuf::from("/home/ros")),
        environment,
    );
    assert_eq!(vec![CompletionShell::Fish], hook_shells(&user, &[], false));
    assert_eq!(
        vec![CompletionShell::Zsh],
        hook_shells(&user, &[CompletionShell::Zsh], false)
    );
    // A system install on a stock machine needs no hook for any shell.
    let system = target(InstallScope::System, None);
    assert!(hook_shells(&system, &CompletionShell::ALL, false).is_empty());
    // Never on request, and never in a staged tree.
    assert!(hook_shells(&user, &[CompletionShell::Zsh], true).is_empty());
    let staged = target(InstallScope::User, Some(Path::new("/tmp/stage")));
    assert!(hook_shells(&staged, &[], false).is_empty());
}

#[test]
fn a_file_outside_every_default_search_path_is_reported_when_no_hook_follows() {
    let (shell, human) = text_shell();
    let with_zsh = Environment {
        installed: vec![CompletionShell::Zsh],
        ..Environment::default()
    };
    let user = InstallTarget::new(
        InstallScope::User,
        None,
        account(PathBuf::from("/home/ros")),
        with_zsh,
    );

    // The user's zsh directory is on no default fpath. With the hook written
    // for it, the hook's own report is the only advice needed.
    activation_hint(&user, CompletionShell::Zsh, true, &shell);
    assert!(human.text().is_empty(), "{}", human.text());

    // zsh is installed but was not among the configured shells.
    activation_hint(&user, CompletionShell::Zsh, false, &shell);
    assert!(
        human
            .text()
            .contains("rerun with `--shell zsh` to add a startup-file hook"),
        "{}",
        human.text()
    );

    // Without zsh on the machine the file is ready, and only the hook is pending.
    human.clear();
    let without_zsh = target(InstallScope::User, None);
    activation_hint(&without_zsh, CompletionShell::Zsh, false, &shell);
    assert!(
        human.text().contains("zsh is not installed here"),
        "{}",
        human.text()
    );

    // A file on a default search path just needs a new session, as long as
    // the shell is there; for a shell that is missing there is nothing to advise.
    human.clear();
    let system = target(InstallScope::System, None);
    for shell_kind in [CompletionShell::Zsh, CompletionShell::Fish] {
        activation_hint(&system, shell_kind, false, &shell);
    }
    assert!(human.text().is_empty(), "{}", human.text());

    let with_shells = InstallTarget::new(
        InstallScope::System,
        None,
        account(PathBuf::from("/home/ros")),
        Environment {
            installed: CompletionShell::ALL.to_vec(),
            ..Environment::default()
        },
    );
    for shell_kind in [CompletionShell::Zsh, CompletionShell::Fish] {
        activation_hint(&with_shells, shell_kind, false, &shell);
    }
    assert!(
        human
            .text()
            .contains("restart zsh to load the new completion file"),
        "{}",
        human.text()
    );
    assert!(
        human
            .text()
            .contains("restart fish to load the new completion file"),
        "{}",
        human.text()
    );
}

#[test]
fn a_refused_system_write_explains_the_privilege_problem() {
    let denied = io::Error::new(io::ErrorKind::PermissionDenied, "denied");
    let message = |scope, root: Option<&Path>, error: io::Error| {
        let error = write_failure(&target(scope, root), Path::new("/x"), error);
        let (shell, human) = text_shell();
        error.render(&shell);
        human.text()
    };

    let system = message(InstallScope::System, None, denied);
    assert!(system.contains("requires root"), "{system}");
    assert!(system.contains("sudo"), "{system}");
    assert!(system.contains("--user"), "{system}");

    let read_only = message(
        InstallScope::System,
        None,
        io::Error::new(io::ErrorKind::ReadOnlyFilesystem, "erofs"),
    );
    assert!(read_only.contains("read-only"), "{read_only}");

    // Staged trees and user directories are ordinary I/O errors.
    let staged = message(
        InstallScope::System,
        Some(Path::new("/tmp/stage")),
        io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
    );
    assert!(staged.contains("failed to write /x"), "{staged}");
    let user = message(
        InstallScope::User,
        None,
        io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
    );
    assert!(user.contains("failed to write /x"), "{user}");
    assert!(!user.contains("sudo"), "{user}");
}

#[test]
fn files_in_a_home_belong_to_the_user_but_system_files_to_root() {
    // Root acting for a user through sudo: everything in that user's home
    // is handed to them, including the startup files of any scope.
    let sudo = Account {
        home: PathBuf::from("/home/ros"),
        login_shell: PathBuf::from("/bin/bash"),
        data_home: None,
        config_home: None,
        owner: Some(startup::Owner {
            uid: 1000,
            gid: 1000,
        }),
    };
    let owner = Some(startup::Owner {
        uid: 1000,
        gid: 1000,
    });
    for scope in [InstallScope::User, InstallScope::System] {
        let target = InstallTarget::new(scope, None, sudo.clone(), Environment::default());
        assert_eq!(owner, target.home_owner(), "{scope:?}");
    }

    // The system layout is root's, whoever asked for the install.
    let system = InstallTarget::new(
        InstallScope::System,
        None,
        sudo.clone(),
        Environment::default(),
    );
    assert_eq!(None, system.completion_owner());
    let user = InstallTarget::new(InstallScope::User, None, sudo, Environment::default());
    assert_eq!(owner, user.completion_owner());

    // A plain user owns their own files already, and a staged tree is nobody's home.
    assert_eq!(None, target(InstallScope::User, None).completion_owner());
    assert_eq!(
        None,
        target(InstallScope::User, Some(Path::new("/tmp/stage"))).home_owner()
    );
}

#[test]
fn explicit_scope_flags_win_over_the_effective_user() {
    assert_eq!(InstallScope::System, resolve_scope(true, false));
    assert_eq!(InstallScope::User, resolve_scope(false, true));
}

/// A stand-in for a program, as a package manager is: a file that may be run.
fn program(path: &Path, mode: u32) {
    std::fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// The `PATH` over the directories.
fn path_of(directories: &[&Path]) -> std::ffi::OsString {
    std::env::join_paths(directories).unwrap()
}

#[test]
fn the_bash_completion_note_names_the_command_of_the_package_manager() {
    if cfg!(target_os = "macos") {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let path = path_of(&[directory.path()]);
    for (manager, command) in BASH_COMPLETION_PACKAGES {
        program(&directory.path().join(manager), 0o755);
        assert_eq!(
            format!("bash completion needs the bash-completion package: `{command}`"),
            bash_completion_note(Some(path.as_os_str())),
            "{manager}"
        );
        std::fs::remove_file(directory.path().join(manager)).unwrap();
    }
}

#[test]
fn the_first_package_manager_on_the_path_is_named() {
    if cfg!(target_os = "macos") {
        return;
    }
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    program(&first.path().join("yum"), 0o755);
    program(&first.path().join("dnf"), 0o644);
    program(&second.path().join("apt-get"), 0o755);

    // A file nobody may run is no package manager, so the other one is.
    let path = path_of(&[first.path(), second.path()]);
    assert_eq!(
        Some("sudo yum install bash-completion"),
        package_manager_command(Some(path.as_os_str()))
    );
    program(&first.path().join("dnf"), 0o755);
    // Two of them in one directory: the first of the table.
    assert_eq!(
        Some("sudo dnf install bash-completion"),
        package_manager_command(Some(path.as_os_str()))
    );
    // The first directory on the PATH, as the shell would find them.
    let path = path_of(&[second.path(), first.path()]);
    assert_eq!(
        Some("sudo apt install bash-completion"),
        package_manager_command(Some(path.as_os_str()))
    );
}

#[test]
fn without_a_known_package_manager_the_note_names_the_package() {
    if cfg!(target_os = "macos") {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    program(&directory.path().join("brew"), 0o755);
    let path = path_of(&[directory.path(), Path::new("relative")]);
    let expected = "bash completion needs the package `bash-completion` of your distribution";
    assert_eq!(expected, bash_completion_note(Some(path.as_os_str())));
    assert_eq!(
        expected,
        bash_completion_note(Some(std::ffi::OsStr::new("")))
    );
    assert_eq!(expected, bash_completion_note(None));
}

#[test]
fn on_macos_the_note_names_the_homebrew_formula_whatever_is_on_the_path() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    program(&directory.path().join("apt-get"), 0o755);
    let path = path_of(&[directory.path()]);
    let expected = "bash completion needs the bash-completion package (on macOS: `brew install bash-completion@2`)";
    assert_eq!(expected, bash_completion_note(Some(path.as_os_str())));
    assert_eq!(expected, bash_completion_note(None));
}

#[test]
fn the_bash_completion_note_comes_only_where_the_package_is_missing() {
    let (shell, human) = text_shell();
    let installed = InstallTarget::new(
        InstallScope::User,
        None,
        account(PathBuf::from("/home/ros")),
        Environment {
            bash_completion: true,
            ..Environment::default()
        },
    );
    activation_hint(&installed, CompletionShell::Bash, false, &shell);
    assert!(human.text().is_empty(), "{}", human.text());

    // One line, whichever package manager this machine has.
    activation_hint(
        &target(InstallScope::User, None),
        CompletionShell::Bash,
        true,
        &shell,
    );
    assert!(
        human.text().contains("bash completion needs"),
        "{}",
        human.text()
    );
    assert_eq!(
        1,
        human.text().trim_end().lines().count(),
        "{}",
        human.text()
    );
}
