use std::fs;
use std::os::unix::fs::PermissionsExt;

use tempfile::TempDir;

use super::*;

fn path_hook(shell: CompletionShell, directory: &str, home: &Path) -> Hook {
    Hook::path(shell, Path::new(directory), Path::new(home))
}

#[test]
fn block_is_added_after_the_users_content_and_replaces_an_older_block() {
    let first = with_block("export EDITOR=vim", "code one");
    assert_eq!(
        "export EDITOR=vim\n\n# >>> rbm >>>\ncode one\n# <<< rbm <<<\n",
        first
    );
    // A missing final newline is fixed, and reinstalling does not pile up blocks.
    let again = with_block(&first, "code two");
    assert_eq!(
        "export EDITOR=vim\n\n# >>> rbm >>>\ncode two\n# <<< rbm <<<\n",
        again
    );
    assert_eq!(again, with_block(&again, "code two"));
    // A file that held nothing else is not given a leading blank line.
    assert_eq!(
        "# >>> rbm >>>\ncode two\n# <<< rbm <<<\n",
        with_block("# >>> rbm >>>\ncode one\n# <<< rbm <<<\n", "code two")
    );
}

#[test]
fn block_removal_restores_the_original_text() {
    let original = "export EDITOR=vim\nalias ll='ls -l'\n";
    assert_eq!(original, without_block(&with_block(original, "code")));
    // A block that once followed the user's lines leaves no blank lines behind,
    // and a block in the middle of the file is cut out cleanly.
    assert_eq!(
        "before\n",
        without_block("before\n\n\n# >>> rbm >>>\nx\n# <<< rbm <<<\n")
    );
    assert_eq!(
        "before\nafter\n",
        without_block("before\n# >>> rbm >>>\nx\n# <<< rbm <<<\nafter\n")
    );
    // A file that did not end with a newline gets one when it is edited.
    assert_eq!(
        "before\n",
        without_block("before\n# >>> rbm >>>\nx\n# <<< rbm <<<")
    );
    // Line endings other than LF survive.
    let dos = "set EDITOR=vim\r\n# >>> rbm >>>\r\nx\r\n# <<< rbm <<<\r\n";
    assert_eq!("set EDITOR=vim\r\n", without_block(dos));
    // Text that merely mentions the markers is kept.
    let intact = "# >>> rbm >>> is managed elsewhere\n";
    assert!(!contains_block(intact));
    assert_eq!(intact, without_block(intact));
}

#[test]
fn startup_files_follow_where_each_shell_reads_them() {
    let home = Path::new("/home/ros");
    assert_eq!(
        vec![PathBuf::from("/home/ros/.zshenv")],
        startup_files(CompletionShell::Zsh, home, None)
    );
    assert_eq!(
        vec![PathBuf::from("/home/ros/.config/fish/config.fish")],
        startup_files(CompletionShell::Fish, home, None)
    );
    // No login file yet: .profile is the one that will be created.
    let files = startup_files(CompletionShell::Bash, home, None);
    assert_eq!(
        vec![
            PathBuf::from("/home/ros/.bashrc"),
            PathBuf::from("/home/ros/.profile"),
        ],
        files
    );
    assert!(!files.contains(&PathBuf::from("/home/ros/.zshrc")));
}

#[test]
fn fish_reads_its_config_file_under_xdg_config_home() {
    let home = Path::new("/home/ros");
    let config = Path::new("/tmp/probe/.config");
    // fish reads $XDG_CONFIG_HOME/fish/config.fish then, and nothing else.
    assert_eq!(
        vec![PathBuf::from("/tmp/probe/.config/fish/config.fish")],
        startup_files(CompletionShell::Fish, home, Some(config))
    );
    // The variable may have changed since a block was written.
    assert_eq!(
        vec![
            PathBuf::from("/tmp/probe/.config/fish/config.fish"),
            PathBuf::from("/home/ros/.config/fish/config.fish"),
        ],
        every_startup_file(CompletionShell::Fish, home, Some(config))
    );
    // The default directory named by the variable is one place, not two.
    assert_eq!(
        vec![PathBuf::from("/home/ros/.config/fish/config.fish")],
        every_startup_file(
            CompletionShell::Fish,
            home,
            Some(Path::new("/home/ros/.config"))
        )
    );
}

#[test]
fn bash_hook_prefers_the_login_file_that_exists() {
    let home = TempDir::new().unwrap();
    fs::write(home.path().join(".bash_profile"), "echo hi\n").unwrap();
    let files = startup_files(CompletionShell::Bash, home.path(), None);
    assert_eq!(
        vec![
            home.path().join(".bashrc"),
            home.path().join(".bash_profile"),
        ],
        files
    );
}

#[test]
fn hooks_are_home_relative_and_quote_what_the_shell_would_expand() {
    let home = Path::new("/home/ros");
    let user = path_hook(CompletionShell::Bash, "/home/ros/.local/bin", home);
    assert_eq!(
        "case \":$PATH:\" in *\":$HOME/.local/bin:\"*) ;; *) export PATH=\"$HOME/.local/bin:$PATH\" ;; esac",
        user.code
    );
    assert_eq!("PATH", user.effect);

    let elsewhere = path_hook(CompletionShell::Bash, "/opt/tools/$bin \"x\"", home);
    assert_eq!(
        "case \":$PATH:\" in *\":/opt/tools/\\$bin \\\"x\\\":\"*) ;; *) export PATH=\"/opt/tools/\\$bin \\\"x\\\":$PATH\" ;; esac",
        elsewhere.code
    );
    // Outside the home directory nothing may be spelled relative to it.
    assert!(!elsewhere.code.contains("$HOME/"));

    let fish = path_hook(CompletionShell::Fish, "/home/ros/.local/bin", home);
    assert_eq!("fish_add_path \"$HOME/.local/bin\"", fish.code);

    let fpath = Hook::zsh_fpath(Path::new("/home/ros/.local/share/zsh/site-functions"), home);
    assert_eq!(
        "case \" $fpath \" in *\" $HOME/.local/share/zsh/site-functions \"*) ;; *) fpath=(\"$HOME/.local/share/zsh/site-functions\" $fpath) ;; esac",
        fpath.code
    );
    assert_eq!("fpath", fpath.effect);
}

#[test]
fn startup_file_round_trip_keeps_the_rest_of_the_file() {
    let home = TempDir::new().unwrap();
    let zshenv = StartupFile::new(home.path().join(".zshenv"), None);
    let hooks = [Hook::zsh_fpath(Path::new("/tmp/completions"), home.path())];
    fs::write(zshenv.path(), "export EDITOR=vim\n").unwrap();
    fs::set_permissions(zshenv.path(), fs::Permissions::from_mode(0o640)).unwrap();

    assert!(zshenv.upsert(&hooks).unwrap());
    assert!(
        !zshenv.upsert(&hooks).unwrap(),
        "a second run changes nothing"
    );
    let text = fs::read_to_string(zshenv.path()).unwrap();
    assert!(
        text.starts_with(
            "export EDITOR=vim\n\n# >>> rbm >>>\n# Let zsh find the rbm completion file.\n"
        ),
        "{text}"
    );
    assert!(text.ends_with("# <<< rbm <<<\n"));
    // Existing permissions are kept, whatever the umask is.
    assert_eq!(
        0o640,
        fs::metadata(zshenv.path()).unwrap().permissions().mode() & 0o777
    );

    assert_eq!(Removal::Updated, zshenv.remove().unwrap());
    assert_eq!(
        "export EDITOR=vim\n",
        fs::read_to_string(zshenv.path()).unwrap()
    );
    assert_eq!(Removal::NotFound, zshenv.remove().unwrap());
}

#[test]
fn a_file_that_only_held_the_block_is_deleted_on_removal() {
    let home = TempDir::new().unwrap();
    let config = StartupFile::new(home.path().join(".config/fish/config.fish"), None);

    assert!(
        config
            .upsert(&[path_hook(
                CompletionShell::Fish,
                "/home/ros/.local/bin",
                Path::new("/home/ros")
            )])
            .unwrap()
    );
    // Directories created on the way are traversable and the file readable.
    assert_eq!(
        0o755,
        fs::metadata(home.path().join(".config/fish"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    );
    assert_eq!(
        0o644,
        fs::metadata(config.path()).unwrap().permissions().mode() & 0o777
    );

    assert_eq!(Removal::Deleted, config.remove().unwrap());
    assert!(!config.path().exists());
    assert_eq!(Removal::NotFound, config.remove().unwrap());
}

#[test]
fn a_startup_file_behind_a_symlink_is_edited_at_its_target() {
    let home = TempDir::new().unwrap();
    let dotfiles = home.path().join("dotfiles");
    fs::create_dir(&dotfiles).unwrap();
    fs::write(dotfiles.join("zshenv"), "# mine\n").unwrap();
    std::os::unix::fs::symlink(dotfiles.join("zshenv"), home.path().join(".zshenv")).unwrap();

    StartupFile::new(home.path().join(".zshenv"), None)
        .upsert(&[Hook::zsh_fpath(Path::new("/tmp/completions"), home.path())])
        .unwrap();

    assert!(
        fs::read_to_string(dotfiles.join("zshenv"))
            .unwrap()
            .contains(BLOCK_BEGIN)
    );
    assert!(
        home.path()
            .join(".zshenv")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn a_file_is_in_place_only_as_write_text_would_leave_it() {
    let home = TempDir::new().unwrap();
    let path = home.path().join("rbm");
    assert!(!holds(&path, "script\n", None), "what is not there");

    write_text(&path, "script\n", None).unwrap();
    assert!(holds(&path, "script\n", None));
    assert!(
        !holds(&path, "another\n", None),
        "another script is to be written"
    );

    // Written for someone: only theirs is in place.
    let other = Owner { uid: 1, gid: 1 };
    assert!(!holds(&path, "script\n", Some(other)));
    let own = Owner {
        uid: uzers::get_effective_uid(),
        gid: uzers::get_effective_gid(),
    };
    assert!(holds(&path, "script\n", Some(own)));
}

#[test]
fn current_account_resolves_to_a_real_home() {
    let account = current_account().unwrap();
    assert!(account.home.is_absolute(), "{}", account.home.display());
    assert!(
        account.login_shell.is_absolute(),
        "{}",
        account.login_shell.display()
    );
    if uzers::get_effective_uid() != 0 {
        // Running as a plain user, files belong to that user already.
        assert_eq!(None, account.owner);
    }
}
