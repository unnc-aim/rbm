use super::*;
use crate::cli::completions::paths::InstallScope;

fn environment(fish_complete_path: Option<&[&str]>) -> Environment {
    Environment {
        fish_complete_path: fish_complete_path
            .map(|paths| paths.iter().map(PathBuf::from).collect::<Vec<_>>()),
        ..Environment::default()
    }
}

fn system_file(shell: CompletionShell, environment: &Environment) -> PathBuf {
    system_completion_directories(shell, environment)[0].join(file_name(shell))
}

fn user_file(
    shell: CompletionShell,
    data_home: Option<&Path>,
    config_home: Option<&Path>,
) -> PathBuf {
    user_completion_directories(shell, Path::new("/home/ros"), data_home, config_home)[0]
        .join(file_name(shell))
}

#[test]
fn system_directories_are_the_same_on_every_platform() {
    // No distribution detection beyond the one bash makes: these
    // directories are searched on every Linux distribution and on macOS.
    for (shell, expected) in [
        (CompletionShell::Bash, bash_system_directory().join("rbm")),
        (
            CompletionShell::Zsh,
            PathBuf::from("/usr/local/share/zsh/site-functions/_rbm"),
        ),
        (
            CompletionShell::Fish,
            PathBuf::from("/etc/fish/completions/rbm.fish"),
        ),
    ] {
        assert_eq!(
            expected,
            system_file(shell, &Environment::default()),
            "{shell:?}"
        );
    }
    // A file put in the other bash directory is still found on removal.
    let directories = system_completion_directories(CompletionShell::Bash, &Environment::default());
    assert_eq!(2, directories.len());
    assert!(directories.contains(&PathBuf::from(BASH_SYSTEM_DIR)));
    assert!(directories.contains(&PathBuf::from(BASH_PACKAGE_DIR)));
}

#[test]
fn fish_follows_its_own_search_path_when_it_is_not_the_stock_layout() {
    // Homebrew builds fish with its own configuration directory.
    let homebrew = environment(Some(&[
        "/opt/homebrew/etc/fish/completions",
        "/opt/homebrew/share/fish/vendor_completions.d",
    ]));
    assert_eq!(
        PathBuf::from("/opt/homebrew/etc/fish/completions/rbm.fish"),
        system_file(CompletionShell::Fish, &homebrew)
    );
    // The stock directory is still searched when the file has to be removed.
    assert_eq!(
        vec![
            PathBuf::from("/opt/homebrew/etc/fish/completions"),
            PathBuf::from("/etc/fish/completions"),
        ],
        system_completion_directories(CompletionShell::Fish, &homebrew)
    );
    assert!(
        !homebrew.searches_by_default(CompletionShell::Fish, Path::new("/etc/fish/completions"))
    );
}

#[test]
fn fish_skips_user_directories_and_its_builtin_completions() {
    let stock = environment(Some(&[
        "/tmp/probe/.config/fish/completions",
        "/etc/fish/completions",
        "/tmp/probe/.local/share/fish/vendor_completions.d",
        "/usr/share/fish/vendor_completions.d",
        "/usr/share/fish/completions",
    ]));
    assert_eq!(
        PathBuf::from("/etc/fish/completions/rbm.fish"),
        system_file(CompletionShell::Fish, &stock)
    );

    let vendor_only = environment(Some(&[
        "/Users/someone/.config/fish/completions",
        "/usr/local/share/fish/vendor_completions.d",
        "/usr/share/fish/completions",
    ]));
    assert_eq!(
        PathBuf::from("/usr/local/share/fish/vendor_completions.d/rbm.fish"),
        system_file(CompletionShell::Fish, &vendor_only)
    );
}

#[test]
fn a_missing_shell_is_assumed_to_search_its_default_directories() {
    // Nothing can be configured for a shell that is not installed, and the
    // upstream defaults all include the system directories used here.
    let environment = Environment::default();
    for shell in CompletionShell::ALL {
        let directory = system_completion_directories(shell, &environment).remove(0);
        assert!(
            environment.searches_by_default(shell, &directory),
            "{shell:?}"
        );
    }

    // Homebrew's zsh was built with another site directory.
    let homebrew = Environment {
        zsh_fpath: Some(vec![PathBuf::from(
            "/opt/homebrew/share/zsh/site-functions",
        )]),
        ..Environment::default()
    };
    assert!(!homebrew.searches_by_default(
        CompletionShell::Zsh,
        Path::new("/usr/local/share/zsh/site-functions")
    ));
    assert!(homebrew.searches_by_default(
        CompletionShell::Zsh,
        Path::new("/opt/homebrew/share/zsh/site-functions")
    ));
}

#[test]
fn user_directories_follow_xdg_on_every_platform() {
    // No ~/Library: bash-completion and fish read the same XDG directories on macOS.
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
            user_file(shell, None, None),
            "{shell:?}"
        );
    }
    // fish reads XDG_CONFIG_HOME; the other two read XDG_DATA_HOME.
    let data = Some(Path::new("/data"));
    let config = Some(Path::new("/config"));
    assert_eq!(
        PathBuf::from("/data/zsh/site-functions/_rbm"),
        user_file(CompletionShell::Zsh, data, config)
    );
    assert_eq!(
        PathBuf::from("/data/bash-completion/completions/rbm"),
        user_file(CompletionShell::Bash, data, config)
    );
    assert_eq!(
        PathBuf::from("/config/fish/completions/rbm.fish"),
        user_file(CompletionShell::Fish, data, config)
    );
}

#[test]
fn user_removal_covers_both_the_xdg_and_the_default_directory() {
    let data = Some(Path::new("/data"));
    assert_eq!(
        vec![
            PathBuf::from("/data/bash-completion/completions"),
            PathBuf::from("/home/ros/.local/share/bash-completion/completions"),
        ],
        user_completion_directories(CompletionShell::Bash, Path::new("/home/ros"), data, None)
    );
    // An XDG directory equal to the default is not listed twice.
    assert_eq!(
        vec![PathBuf::from(
            "/home/ros/.local/share/bash-completion/completions"
        )],
        user_completion_directories(
            CompletionShell::Bash,
            Path::new("/home/ros"),
            Some(Path::new("/home/ros/.local/share")),
            None,
        )
    );
}

#[test]
fn zsh_completion_directory_matches_the_scope() {
    assert_eq!(
        PathBuf::from("/usr/local/share/zsh/site-functions"),
        zsh_completion_directory(InstallScope::System, Path::new("/home/ros"), None)
    );
    assert_eq!(
        PathBuf::from("/home/ros/.local/share/zsh/site-functions"),
        zsh_completion_directory(InstallScope::User, Path::new("/home/ros"), None)
    );
    assert_eq!(
        PathBuf::from("/data/zsh/site-functions"),
        zsh_completion_directory(
            InstallScope::User,
            Path::new("/home/ros"),
            Some(Path::new("/data")),
        )
    );
}

#[test]
fn private_directories_are_recognized() {
    for private in [
        "/home/ros/.config/fish/completions",
        "/Users/ros/x",
        "/root/x",
        "/var/root/x",
        // $HOME pointing somewhere unusual, as it does while fish is asked.
        "/tmp/probe/.config/fish/completions",
        "/tmp/probe/.local/share/fish/vendor_completions.d",
    ] {
        assert!(is_private_directory(Path::new(private)), "{private}");
    }
    assert!(!is_private_directory(Path::new("/etc/fish/completions")));
    assert!(!is_private_directory(Path::new("/opt/homebrew/etc/fish")));
    assert!(!is_private_directory(Path::new("/rootless/x")));
}

#[test]
fn installed_shells_put_the_login_shell_first() {
    let login_shell = crate::cli::completions::startup::current_account()
        .unwrap()
        .login_shell;
    let probe = Environment::probe(&login_shell);
    for shell in &probe.installed {
        assert!(
            shell_program(*shell, &login_shell).is_some(),
            "{shell:?} is listed but not installed"
        );
    }
    // Every CI image and desktop has bash; nothing else can be assumed.
    assert!(probe.installed.contains(&CompletionShell::Bash));
    if let Some(login) = probe
        .installed
        .iter()
        .find(|shell| is_login_shell(**shell, &login_shell))
    {
        assert_eq!(probe.installed.first(), Some(login));
    }
}

#[test]
fn zsh_is_asked_for_one_directory_per_line() {
    let Some(zsh) = shell_program(CompletionShell::Zsh, Path::new("/nonexistent")) else {
        eprintln!("skipped: zsh is not installed");
        return;
    };
    let fpath = zsh_fpath(&zsh).expect("zsh answers");
    // Joined output would arrive as one entry with spaces in it.
    assert!(fpath.len() > 1, "{fpath:?}");
    assert!(
        fpath
            .iter()
            .all(|path| path.is_absolute() && !path.to_string_lossy().contains(' ')),
        "{fpath:?}"
    );
}

#[test]
fn fish_is_asked_without_its_user_configuration() {
    let Some(fish) = shell_program(CompletionShell::Fish, Path::new("/nonexistent")) else {
        eprintln!("skipped: fish is not installed");
        return;
    };
    let paths = fish_complete_path(&fish).expect("fish answers");
    assert!(
        paths
            .iter()
            .all(|path| !is_private_directory(path))
            .then_some(())
            .is_some(),
        "user directories leaked in: {paths:?}"
    );
    assert!(
        fish_system_directory(&paths).is_some_and(|directory| directory.is_absolute()),
        "{paths:?}"
    );
}

#[test]
fn a_shell_that_reports_nothing_is_treated_as_missing() {
    assert_eq!(None, parse_paths(b""));
    assert_eq!(None, parse_paths(b"banner from config.fish\n"));
    assert_eq!(
        Some(vec![PathBuf::from("/a"), PathBuf::from("/b")]),
        parse_paths(b"/a\r\nrelative\n/b\n")
    );
}
