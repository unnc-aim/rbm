//! `rbm set wsl`: systemd on in WSL, by `[boot]` with `systemd=true` in
//! `/etc/wsl.conf`.
//!
//! WSL runs no systemd by default, so `rbm apply` has nothing to start the
//! services with until the file says so and WSL has been started again. The
//! file is edited by Windows tools as well: its line endings, its comments and
//! every line but the one key stay as they are. On WSL the panel of `rbm set`
//! has the key as a row, written by the same code.

use std::path::{Path, PathBuf};

use crate::cli::args::Options;
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::terminal::prompt::Prompts;
use crate::cli::shell::Shell;

use super::super::require_writable;

/// Whether this machine is WSL: its kernel says so, or `/run/WSL` is there,
/// as WSL 0.67 and later keep it. False on macOS, and on Linux with neither.
///
/// `RBM_WSL_CONF` set stands in for WSL, as `RBM_SYSTEMCTL` does for systemd:
/// a test reaches the file it names on any machine, where systemd counts as
/// not running, so that the file alone says.
pub(in crate::cli) fn is_wsl() -> bool {
    wsl_conf_from_environment().is_some()
        || ["/proc/sys/kernel/osrelease", "/proc/version"]
            .iter()
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .any(|text| says_wsl(&text))
        || Path::new("/run/WSL").exists()
}

/// Whether what the kernel says of itself names WSL, as the release
/// `5.15.90.1-microsoft-standard-WSL2` does, in either case.
fn says_wsl(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("microsoft") || text.contains("wsl")
}

/// `/etc/wsl.conf`, or the file `RBM_WSL_CONF` names for the tests: a stand-in
/// for a file of the machine, as `RBM_SYSTEMCTL` is for its manager, so that
/// nothing under `/etc` is ever written by a test.
pub(in crate::cli) fn wsl_conf() -> PathBuf {
    wsl_conf_from_environment().unwrap_or_else(|| PathBuf::from("/etc/wsl.conf"))
}

/// The file `RBM_WSL_CONF` names, where it names one.
fn wsl_conf_from_environment() -> Option<PathBuf> {
    std::env::var_os("RBM_WSL_CONF")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// What a line of the file says of the key, in the section it is read in:
/// the value as written, trimmed, where the line assigns the key; `None` for
/// every other line. Spaces around the `=` are allowed, as Windows tools and
/// the examples of Microsoft write them.
fn assigned(line: &str, section: &str) -> Option<String> {
    let line = line.trim_end_matches(['\r', '\n']).trim();
    if line.starts_with('#') || line.starts_with(';') || section != SECTION {
        return None;
    }
    let (name, value) = line.split_once('=')?;
    (name.trim().eq_ignore_ascii_case(KEY)).then(|| value.trim().to_string())
}

/// The section a line opens, where it opens one: by its letters, as WSL
/// reads it, so that `[Boot]` is another section.
fn opens(line: &str) -> Option<String> {
    let line = line.trim_end_matches(['\r', '\n']).trim();
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    let name = inner.trim();
    (!name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_'))
    .then(|| name.to_string())
}

/// What `/etc/wsl.conf` says of systemd in its `[boot]` section, and what
/// `rbm set` makes of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::cli) enum Systemd {
    /// `systemd=true`: WSL starts systemd.
    On,
    /// The key is there with any other value, which WSL reads as off.
    Off,
    /// The file says nothing of it, which is off as well.
    Unset,
}

impl Systemd {
    /// As a row of the panel spells it.
    pub(in crate::cli) fn name(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
            Self::Unset => "unset",
        }
    }

    /// What a row spells, as a row stages it; `None` where it is no value of it.
    pub(in crate::cli) fn named(staged: Option<&str>) -> Option<Self> {
        match staged {
            Some("on") => Some(Self::On),
            Some("off") => Some(Self::Off),
            None => Some(Self::Unset),
            Some(_) => None,
        }
    }
}

/// What the file says of systemd: the last line of the key in `[boot]`, as
/// a reader of the file ends with it; nothing where there is no such line.
pub(in crate::cli) fn state(text: &str) -> Systemd {
    let lines = split_lines(text);
    boot(&lines)
        .and_then(|(_, keys)| keys.last().map(|&at| assigned(lines[at], SECTION)))
        .map_or(Systemd::Unset, |value| {
            if value.is_some_and(|value| value.eq_ignore_ascii_case("true")) {
                Systemd::On
            } else {
                Systemd::Off
            }
        })
}

/// The `[boot]` section of the file: its header, and the lines of it that
/// assign the key; `None` where the file has no such section.
fn boot(lines: &[&str]) -> Option<(usize, Vec<usize>)> {
    let mut section = String::new();
    let (mut header, mut keys) = (None, Vec::new());
    for (index, line) in lines.iter().enumerate() {
        match opens(line) {
            Some(opened) => {
                // The first `[boot]` section ends where the next one opens.
                if header.is_some() {
                    break;
                }
                if opened == SECTION {
                    header = Some(index);
                }
                section = opened;
            }
            None if header.is_some() && assigned(line, &section).is_some() => keys.push(index),
            None => {}
        }
    }
    header.map(|header| (header, keys))
}

/// The lines of `text` as it has them, each with its own line ending: a
/// file may end every line with CRLF, as Windows tools write it.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(['\n', '\r']) {
        let end = if rest.as_bytes()[at] == b'\r' && rest[at + 1..].starts_with('\n') {
            at + 2
        } else {
            at + 1
        };
        lines.push(&rest[..end]);
        rest = &rest[end..];
    }
    if !rest.is_empty() {
        lines.push(rest);
    }
    lines
}

/// The line ending the file has: CRLF where it has one, LF otherwise, and LF
/// for a file without any line ending, or without any line.
fn ending_of(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// A line in two: what it says, and the ending that ends it, which the last
/// line of a file may lack.
fn parts(line: &str) -> (&str, &str) {
    let body = line.trim_end_matches(['\r', '\n']);
    (body, &line[body.len()..])
}

/// The value the key gets for `wanted`.
fn value(wanted: Systemd) -> &'static str {
    match wanted {
        Systemd::On => "true",
        Systemd::Off | Systemd::Unset => "false",
    }
}

/// The file with systemd as `wanted` says in its `[boot]` section, and what
/// was done to it: the key changed where the section has it (`set`), the line
/// added at the end of the section, or of the file where there is none
/// (`add`), or taken out (`unset`); `None` where the file says it already.
/// Every other line stays byte for byte, the line endings included: CRLF
/// stays CRLF, and a final newline is there as it was, or is not.
pub(in crate::cli) fn updated(
    text: &str,
    wanted: Systemd,
) -> (String, Option<(&'static str, String)>) {
    if state(text) == wanted {
        return (text.to_string(), None);
    }
    let ending = ending_of(text);
    let lines = split_lines(text);
    let Some((header, keys)) = boot(&lines) else {
        // No `[boot]` section: one goes at the end of the file, on a line of
        // its own, and ends the file as the last line did.
        let mut fresh = text.to_string();
        if !fresh.is_empty() && !fresh.ends_with('\n') {
            fresh.push_str(ending);
        }
        let trailing = text.is_empty() || text.ends_with('\n');
        let line = format!("{KEY}={}", value(wanted));
        fresh.push_str(&format!("[{SECTION}]{ending}{line}"));
        if trailing {
            fresh.push_str(ending);
        }
        return (fresh, Some(("add", line)));
    };
    let mut fresh = String::new();
    if wanted == Systemd::Unset {
        // Taken out from wherever the section has it.
        let had = parts(lines[keys[0]]).0.trim().to_string();
        for (index, line) in lines.iter().enumerate() {
            if !keys.contains(&index) {
                fresh.push_str(line);
            }
        }
        return (fresh, Some(("unset", had)));
    }
    let line = format!("{KEY}={}", value(wanted));
    if !keys.is_empty() {
        // Changed where it is, with the ending of its own line; a line that
        // said it twice says it once.
        for (index, kept) in lines.iter().enumerate() {
            if keys.contains(&index) {
                if index == keys[0] {
                    fresh.push_str(&format!("{line}{}", parts(kept).1));
                }
            } else {
                fresh.push_str(kept);
            }
        }
        return (fresh, Some(("set", line)));
    }
    // The last line of the section that says something, the header itself
    // where none does; the new line follows it with its ending.
    let end = lines[header + 1..]
        .iter()
        .position(|line| opens(line).is_some())
        .map_or(lines.len(), |at| header + 1 + at);
    let last = (header + 1..end)
        .rev()
        .find(|&at| !parts(lines[at]).0.trim().is_empty())
        .unwrap_or(header);
    let (body, own) = parts(lines[last]);
    fresh.push_str(&lines[..last].concat());
    fresh.push_str(body);
    // A line without an ending gets the file's; the new line ends the file as
    // the one before it did.
    fresh.push_str(if own.is_empty() { ending } else { own });
    fresh.push_str(&line);
    fresh.push_str(own);
    fresh.push_str(&lines[last + 1..].concat());
    (fresh, Some(("add", line)))
}

/// `rbm set wsl`: systemd on in WSL. Where this is not WSL the command is
/// refused, `--force` apart; where systemd is on already, in the file or as
/// the first process, that is said and nothing is written. Otherwise the one
/// line is shown, asked about unless `--force`, and written as root where
/// only root may; a dry run lists it and writes nothing, for anyone.
pub(in crate::cli) fn run(options: &Options, shell: &Shell) -> CliResult<()> {
    let path = wsl_conf();
    if options.global {
        return Err(CliError::with_help(
            format!(
                "`rbm set wsl` writes {}, the file of the machine",
                path.display()
            ),
            "leave `--global` out: there is no file of a user for it".to_string(),
        ));
    }
    if !is_wsl() && !options.force {
        return Err(CliError::with_help(
            format!(
                "this machine is not WSL, and {} is its file",
                path.display()
            ),
            "run it on WSL, or give `--force` to write the file here".to_string(),
        ));
    }
    // Before the question: the answer would be asked for again as root.
    check(options, shell)?;
    let text = read(&path)?;
    let shown = state(&text);
    let running = systemd_runs();
    if shown == Systemd::On || running {
        shell.status(
            "Unchanged",
            if running {
                "systemd runs on this WSL already".to_string()
            } else {
                format!("systemd is on for WSL already, in {}", path.display())
            },
        );
        // On in the file, and not running: WSL has not been started again since.
        if !running && !options.dry_run {
            shell.note(RESTART);
        }
        return Ok(());
    }
    if options.dry_run {
        write(Systemd::On, options, shell)?;
        return Ok(());
    }
    shell.note(format!(
        "{KEY}=true goes into [{SECTION}] in {}",
        path.display()
    ));
    if !Prompts::new(shell, options.force, false).yes_no("Turn systemd on in WSL?", true)? {
        shell.note("nothing was changed");
        return Ok(());
    }
    if write(Systemd::On, options, shell)? {
        shell.status(
            "Finished",
            format!("systemd on for WSL in {}", path.display()),
        );
        shell.note(RESTART);
    }
    Ok(())
}

/// What is left to do after the file says so.
pub(in crate::cli) const RESTART: &str =
    "restart WSL for it: `wsl --shutdown` in PowerShell, then open this shell again";

/// The file only root may write: asked for as by every writer of a file of
/// the machine, before the first question. A dry run needs no root.
pub(in crate::cli) fn check(options: &Options, shell: &Shell) -> CliResult<()> {
    require_writable(options, shell, &wsl_conf())
}

/// The file with systemd as `wanted`: planned on a dry run, else written when
/// it says something else. Whether it was changed, or would be; the lines
/// are left to the caller, who knows what the file was for.
pub(in crate::cli) fn write(wanted: Systemd, options: &Options, shell: &Shell) -> CliResult<bool> {
    check(options, shell)?;
    let path = wsl_conf();
    let (fresh, change) = updated(&read(&path)?, wanted);
    let Some((verb, line)) = change else {
        return Ok(false);
    };
    if options.dry_run {
        shell.status("Planned", path.display());
        shell.human(format!("      {verb}: {line}"));
        return Ok(true);
    }
    if let Some(parent) = path.parent().filter(|parent| !parent.exists()) {
        std::fs::create_dir_all(parent).map_err(|error| {
            anyhow::Error::new(error).context(format!("could not create {}", parent.display()))
        })?;
    }
    std::fs::write(&path, fresh).map_err(|error| {
        if error.kind() == std::io::ErrorKind::PermissionDenied {
            CliError::with_help(
                format!("cannot write {}", path.display()),
                "it needs root; rerun the command with sudo".to_string(),
            )
        } else {
            anyhow::Error::new(error)
                .context(format!("could not write {}", path.display()))
                .into()
        }
    })?;
    Ok(true)
}

/// The file as it is; no file yet is a file with nothing in it.
fn read(path: &Path) -> CliResult<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(anyhow::Error::new(error)
            .context(format!("could not read {}", path.display()))
            .into()),
    }
}

/// Whether systemd is the first process, as it is once WSL has started with
/// the file saying so. The stand-in of the file means a test, which runs on
/// any machine: there the file alone says.
fn systemd_runs() -> bool {
    if wsl_conf_from_environment().is_some() {
        return false;
    }
    std::fs::read_to_string("/proc/1/comm").is_ok_and(|name| name.trim() == "systemd")
}

/// The section and the key, as `/etc/wsl.conf` spells them.
const SECTION: &str = "boot";
const KEY: &str = "systemd";

#[cfg(test)]
mod tests {
    use super::*;

    /// What writing `wanted` does: the file and the change, where there is one.
    fn written(text: &str, wanted: Systemd) -> (String, Option<(&'static str, String)>) {
        updated(text, wanted)
    }

    fn change<'a>(done: &'a Option<(&'static str, String)>) -> (&'a str, &'a str) {
        let (verb, line) = done.as_ref().expect("a change");
        (verb, line)
    }

    #[test]
    fn what_the_file_says_of_systemd_is_read_as_wsl_reads_it() {
        assert_eq!(Systemd::Unset, state(""), "no file");
        assert_eq!(Systemd::Unset, state("[network]\nhostname = WSL\n"));
        assert_eq!(
            Systemd::Unset,
            state("[boot]\nsystemd-else = true\n"),
            "another key"
        );
        for text in [
            "[boot]\nsystemd=true\n",
            "[boot]\nsystemd = true\n",
            "[boot]\n systemd = TRUE\r\n",
            "[boot]\nsystemd=false\nsystemd=true\n",
            "[automount]\n[boot]\nSystemd=True\n",
        ] {
            assert_eq!(Systemd::On, state(text), "{text:?}");
        }
        for text in [
            "[boot]\nsystemd=false\n",
            "[boot]\nsystemd = False\n",
            "[boot]\nsystemd =\n",
            "[boot]\nsystemd=true\nsystemd=false\n",
        ] {
            assert_eq!(Systemd::Off, state(text), "{text:?}");
        }
        // A comment, another section, or a section of another case: nothing of it.
        for text in [
            "[boot]\n#systemd=true\n",
            "[boot]\n;systemd = true\n",
            "[network]\nsystemd=true\n",
            "[Boot]\nsystemd=true\n",
        ] {
            assert_eq!(Systemd::Unset, state(text), "{text:?}");
        }
    }

    #[test]
    fn a_file_that_is_not_there_is_created_with_the_two_lines() {
        let (fresh, done) = written("", Systemd::On);
        assert_eq!("[boot]\nsystemd=true\n", fresh);
        assert_eq!(("add", "systemd=true"), change(&done));
        // Once more: nothing to do.
        assert_eq!((fresh.clone(), None), written(&fresh, Systemd::On));
    }

    #[test]
    fn a_boot_section_without_the_key_gets_the_line_at_its_end() {
        // In the middle of the file.
        let (fresh, done) = written(
            "[boot]\n# a comment\n[automount]\nenabled = true\n",
            Systemd::On,
        );
        assert_eq!(
            "[boot]\n# a comment\nsystemd=true\n[automount]\nenabled = true\n",
            fresh
        );
        assert_eq!(("add", "systemd=true"), change(&done));

        // At the end, and after a blank line that stays before the section's end.
        let (fresh, _) = written("[user]\ndefault = ros\n\n[boot]\n", Systemd::On);
        assert_eq!("[user]\ndefault = ros\n\n[boot]\nsystemd=true\n", fresh);
        let (fresh, _) = written("[boot]\n", Systemd::On);
        assert_eq!("[boot]\nsystemd=true\n", fresh);
        // The blank lines at the end of a section are left after the new line.
        let (fresh, _) = written("[boot]\n\n\n[user]\n", Systemd::On);
        assert_eq!("[boot]\nsystemd=true\n\n\n[user]\n", fresh);
    }

    #[test]
    fn the_key_is_changed_where_the_section_has_it() {
        for had in [
            "systemd=false\n",
            "systemd = false\n",
            " systemd = FALSE \n",
            "systemd = 0\n",
            "systemd=\n",
        ] {
            let text = format!("# wsl\n[boot]\n{had}[user]\ndefault=ros\n");
            let (fresh, done) = written(&text, Systemd::On);
            assert_eq!(
                "# wsl\n[boot]\nsystemd=true\n[user]\ndefault=ros\n", fresh,
                "{had:?}"
            );
            assert_eq!(("set", "systemd=true"), change(&done), "{had:?}");
        }
        // Said twice, as false and as true: read as true, so there is nothing to write.
        assert_eq!(
            (
                String::from("[boot]\nsystemd=false\nsystemd = true\n"),
                None
            ),
            written("[boot]\nsystemd=false\nsystemd = true\n", Systemd::On)
        );
        // Said twice, as true and as false: changed on the first line, the second goes.
        assert_eq!(
            "[boot]\nsystemd=true\n",
            written("[boot]\nsystemd=true\nsystemd=false\n", Systemd::On).0
        );
    }

    #[test]
    fn a_file_with_crlf_keeps_crlf_and_one_without_a_final_newline_keeps_that() {
        let text = "[boot]\r\nsystemd=false\r\n[user]\r\ndefault=ros\r\n";
        assert_eq!(
            "[boot]\r\nsystemd=true\r\n[user]\r\ndefault=ros\r\n",
            written(text, Systemd::On).0
        );
        // The line added to a CRLF file ends with CRLF, and ends the file as it did.
        let text = "[user]\r\ndefault=ros\r\n";
        assert_eq!(
            "[user]\r\ndefault=ros\r\n[boot]\r\nsystemd=true\r\n",
            written(text, Systemd::On).0
        );
        let text = "[user]\r\ndefault=ros";
        assert_eq!(
            "[user]\r\ndefault=ros\r\n[boot]\r\nsystemd=true",
            written(text, Systemd::On).0
        );
        // No section, no final newline: the last line gets one, the new one none.
        assert_eq!(
            "[user]\ndefault=ros\n[boot]\nsystemd=true",
            written("[user]\ndefault=ros", Systemd::On).0
        );
        // A header that ends the file without a newline: the line goes under it, and ends the file as the header did.
        assert_eq!("[boot]\nsystemd=true", written("[boot]", Systemd::On).0);
    }

    #[test]
    fn every_other_line_stays_byte_for_byte() {
        let text = "# added by Windows\r\n[automount]\r\n; a remark\r\nenabled=true\r\n\r\n[boot]\r\n\
                    systemd = false   # changed by hand\r\n\r\n[user]\r\ndefault = ros\r\n";
        let (fresh, _) = written(text, Systemd::On);
        // The one line is written as WSL documents it; the rest is as it was.
        assert_eq!(
            "# added by Windows\r\n[automount]\r\n; a remark\r\nenabled=true\r\n\r\n[boot]\r\n\
             systemd=true\r\n\r\n[user]\r\ndefault = ros\r\n",
            fresh
        );
    }

    #[test]
    fn unset_takes_the_key_out_and_off_writes_false() {
        let (fresh, done) = written(
            "[boot]\nsystemd=true\n[user]\ndefault=ros\n",
            Systemd::Unset,
        );
        assert_eq!("[boot]\n[user]\ndefault=ros\n", fresh);
        assert_eq!(("unset", "systemd=true"), change(&done));
        // Where the section has nothing of it, there is nothing to take out.
        assert_eq!(
            ("[user]\n".to_string(), None),
            written("[user]\n", Systemd::Unset)
        );
        let (fresh, _) = written("[boot]\nsystemd=true\n", Systemd::Off);
        assert_eq!("[boot]\nsystemd=false\n", fresh);
    }

    #[test]
    fn the_line_is_split_as_the_file_has_its_endings() {
        assert_eq!(vec!["a\r\n", "b\n", "c"], split_lines("a\r\nb\nc"));
        assert_eq!(Vec::<&str>::new(), split_lines(""));
        assert_eq!(vec!["a\n"], split_lines("a\n"));
        assert_eq!("\r\n", ending_of("a\r\nb"));
        assert_eq!("\n", ending_of("ab"));
    }

    #[test]
    fn the_kernel_names_wsl_in_either_case_or_does_not() {
        assert!(says_wsl("5.15.167.4-microsoft-standard-WSL2"));
        assert!(says_wsl(
            "Linux version 5.15.90.1-microsoft-standard-WSL2 (root@…)"
        ));
        assert!(says_wsl("Microsoft-Windows-Subsystem-Linux"));
        assert!(!says_wsl("6.8.0-45-generic"));
        assert!(!says_wsl("Linux version 6.8.0 (ubuntu) #44-Ubuntu SMP"));
        assert!(!says_wsl(""));
    }
}
