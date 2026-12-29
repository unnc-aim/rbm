//! `rbm upgrade` against an index of releases on this machine: rbm installed
//! for one user in a home of the test, and a release served as GitHub serves
//! one, which takes the place of the rbm that runs; a feed of the releases
//! serves the betas.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

mod support;

use support::{program, stderr, stdout};

/// What the release served says of itself when asked.
const NEW: &str = "rbm 9.9.9";

/// The version of the rbm of this build, as `rbm --version` says it.
const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn current() -> String {
    format!("rbm {CURRENT}\n")
}

fn new() -> String {
    format!("{NEW}\n")
}

/// A release index on this machine, at the address a `RBM_RELEASES_URL`
/// names, and a home beside it with the rbm of this build installed for one
/// user, as `install.sh --user` does.
struct Index {
    home: tempfile::TempDir,
    _build: tempfile::TempDir,
    releases: String,
    served: Arc<Mutex<Served>>,
}

/// What the index answers with.
#[derive(Clone)]
struct Served {
    /// Where `latest` leads, below `/releases` of this index: `tag/v9.9.9`,
    /// anywhere else, or nothing where there is no release.
    latest: String,
    /// What `SHA256SUMS` says of the archive.
    checksum: String,
    archive: Vec<u8>,
    /// What the feed of the releases, `releases.atom`, names, the newest
    /// first; nothing served where it is `None`.
    feed: Option<String>,
}

impl Index {
    /// An index whose `latest` leads to `latest`, and a home with rbm installed.
    fn new(latest: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());

        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_rbm"), bin.join("rbm")).unwrap();

        // A release as release-stage.sh lays one out, with a binary that only
        // says its version.
        let build = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(build.path().join("bin")).unwrap();
        let binary = build.path().join("bin/rbm");
        std::fs::write(&binary, format!("#!/bin/sh\necho '{NEW}'\n")).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(
            build.path().join("install.sh"),
            include_str!("../scripts/install.sh"),
        )
        .unwrap();
        std::fs::write(
            build.path().join("uninstall.sh"),
            include_str!("../scripts/uninstall.sh"),
        )
        .unwrap();
        let path = build.path().join("release.tar.gz");
        let tar = Command::new("tar")
            .arg("-czf")
            .arg(&path)
            .arg("-C")
            .arg(build.path())
            .args(["bin", "install.sh", "uninstall.sh"])
            .status()
            .unwrap();
        assert!(tar.success());
        let archive = std::fs::read(&path).unwrap();

        let index = Self {
            home,
            _build: build,
            releases: format!("{base}/releases"),
            served: Arc::new(Mutex::new(Served {
                latest: latest.to_string(),
                checksum: sha256(&path),
                archive,
                feed: Some(feed(&["v9.9.9"])),
            })),
        };
        let served = Arc::clone(&index.served);
        std::thread::spawn(move || answer(listener, served, base));
        index
    }

    /// Where rbm is installed in the home.
    fn installed(&self) -> PathBuf {
        self.home.path().join(".local/bin/rbm")
    }

    /// What the rbm installed says of itself.
    fn version(&self) -> String {
        stdout(
            &Command::new(self.installed())
                .arg("--version")
                .output()
                .unwrap(),
        )
    }

    /// The rbm installed, run in its home as its user, with the index in its
    /// environment.
    fn upgrade(&self, arguments: &[&str]) -> Output {
        self.run(arguments, true, &[])
    }

    /// The same, with the index left out of the environment.
    fn without_index(&self, arguments: &[&str]) -> Output {
        self.run(arguments, false, &[])
    }

    /// The same as `upgrade`, on a pseudo-terminal, with `variables` in the
    /// environment: what the terminal showed, as it came.
    fn upgrade_on_a_terminal(&self, variables: &[(&str, &str)]) -> String {
        let line = format!("'{}' upgrade", self.installed().display());
        // The PATH of the run may hold nothing but what the download takes,
        // so `script` is named by where it is.
        let script = support::which("script").expect("script is needed to run on a terminal");
        // util-linux returns the exit status of the command with -e; the BSD
        // script of macOS has no such option.
        let util_linux = Command::new(&script)
            .arg("--version")
            .output()
            .is_ok_and(|version| String::from_utf8_lossy(&version.stdout).contains("util-linux"));
        let mut script = Command::new(&script);
        if util_linux {
            script.args(["-q", "-e", "-c", &line, "/dev/null"]);
        } else {
            script.args(["-q", "/dev/null", &line]);
        }
        script
            .env("HOME", self.home.path())
            .env("RBM_RELEASES_URL", &self.releases)
            .current_dir(self.home.path())
            .stdin(Stdio::null());
        for (key, value) in variables {
            script.env(key, value);
        }
        let output = script.output().unwrap();
        assert_eq!(Some(0), output.status.code(), "{}", shown(&output));
        shown(&output)
    }

    fn run(
        &self,
        arguments: &[&str],
        index_in_environment: bool,
        variables: &[(&str, &str)],
    ) -> Output {
        let mut command = Command::new(self.installed());
        command
            .arg("upgrade")
            .args(arguments)
            .env("HOME", self.home.path())
            .current_dir(self.home.path())
            .stdin(Stdio::null());
        if index_in_environment {
            command.env("RBM_RELEASES_URL", &self.releases);
        }
        for (key, value) in variables {
            command.env(key, value);
        }
        command.output().unwrap()
    }

    /// What `SHA256SUMS` is to say of the archive from now on.
    fn claim(&self, checksum: &str) {
        self.served.lock().unwrap().checksum = checksum.to_string();
    }

    /// What the feed of the releases names from now on, the newest first.
    fn serve_feed(&self, tags: &[&str]) {
        self.served.lock().unwrap().feed = Some(feed(tags));
    }
}

/// Answer as GitHub does: `latest` leads to the release, which has its
/// `SHA256SUMS` and its archive under `download`.
fn answer(listener: TcpListener, served: Arc<Mutex<Served>>, base: String) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            break;
        };
        let asked = asked(&mut stream);
        let served = served.lock().unwrap().clone();
        let releases = format!("{base}/releases");
        let (status, reason, headers, body): (u16, &str, String, Vec<u8>) =
            match asked.strip_prefix("/releases") {
                Some("/latest") => {
                    let to = if served.latest.is_empty() {
                        releases.clone()
                    } else {
                        format!("{releases}/{}", served.latest)
                    };
                    (302, "Found", format!("Location: {to}\r\n"), Vec::new())
                }
                Some(path) if path.starts_with("/download/") => {
                    if let Some(tag) = path
                        .strip_prefix("/download/")
                        .and_then(|rest| rest.strip_suffix("/SHA256SUMS"))
                    {
                        (
                            200,
                            "OK",
                            String::new(),
                            format!("{}  rbm-{tag}-{}.tar.gz\n", served.checksum, platform())
                                .into_bytes(),
                        )
                    } else if path.ends_with(".tar.gz") {
                        (200, "OK", String::new(), served.archive.clone())
                    } else {
                        (404, "Not Found", String::new(), Vec::new())
                    }
                }
                Some(".atom") => match served.feed {
                    Some(body) => (200, "OK", String::new(), body.into_bytes()),
                    None => (404, "Not Found", String::new(), Vec::new()),
                },
                // The page of a tag, the list of releases, or any other page.
                Some(_) => (200, "OK", String::new(), Vec::new()),
                None => (404, "Not Found", String::new(), Vec::new()),
            };
        let head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&body);
        let _ = stream.flush();
    }
}

/// A PATH with `program` first on it that writes its arguments to the log
/// `$RBM_DOWNLOAD_LOG` before it runs the real one.
fn logging_to(program: &str, directory: &Path, real: &Path) -> String {
    std::fs::create_dir_all(directory).unwrap();
    let stub = directory.join(program);
    std::fs::write(
        &stub,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$RBM_DOWNLOAD_LOG\"\nexec '{}' \"$@\"\n",
            real.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    format!(
        "{}:{}",
        directory.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

/// The PATH of [`logging_to`] with everything but its first directory
/// replaced by links to the programs a download by wget and an install for
/// one user take: the installer finds no `curl` there and takes the way of
/// wget, as a machine with wget alone does.
fn without_curl(directory: &Path, path: &str) -> String {
    std::fs::create_dir_all(directory).unwrap();
    let programs = [
        "bash",
        "tar",
        "gzip",
        "mktemp",
        "awk",
        "sha256sum",
        "shasum",
        "mkdir",
        "dirname",
        "install",
        "rm",
        "uname",
    ];
    for program in programs {
        if let Some(found) = support::which(program) {
            std::os::unix::fs::symlink(found, directory.join(program)).unwrap();
        }
    }
    format!(
        "{}:{}",
        path.split(':').next().unwrap(),
        directory.display()
    )
}

/// A feed as GitHub writes one, with `tags` newest first.
fn feed(tags: &[&str]) -> String {
    tags.iter()
        .map(|tag| {
            format!(
                "<entry>\n<id>tag:github.com,2008:Repository/1/{tag}</id>\n<link rel=\"alternate\" type=\"text/html\" href=\"https://github.com/unnc-aim/rbm/releases/tag/{tag}\"/>\n<title>rbm {tag}</title>\n</entry>\n"
            )
        })
        .collect()
}

/// The path a request asked for, read to the end of its head.
fn asked(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut buffer = [0; 1024];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let Ok(read) = stream.read(&mut buffer) else {
            break;
        };
        if read == 0 {
            break;
        }
        head.extend_from_slice(&buffer[..read]);
    }
    String::from_utf8_lossy(&head)
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or_default()
        .to_string()
}

/// The archive the index serves, by its name as the installer asks for it.
fn archive() -> String {
    format!("rbm-v9.9.9-{}.tar.gz", platform())
}

/// `linux-x64`, as the installer names a release asset.
fn platform() -> String {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    format!("{}-{arch}", std::env::consts::OS)
}

/// The SHA-256 of a file, by the program of this platform that says it.
fn sha256(path: &Path) -> String {
    let programs: [(&str, &[&str]); 2] = [("sha256sum", &[]), ("shasum", &["-a", "256"])];
    for (program, arguments) in programs {
        if let Ok(output) = Command::new(program).args(arguments).arg(path).output()
            && output.status.success()
        {
            return String::from_utf8_lossy(&output.stdout)
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_string();
        }
    }
    panic!("sha256sum or shasum is required to serve a release");
}

/// Whether the machine has what a download takes; without it the tests say so
/// and stand back.
fn ready() -> bool {
    let there = |programs: &[&str]| {
        programs
            .iter()
            .any(|program| support::which(program).is_some())
    };
    if there(&["curl", "wget"]) && there(&["tar"]) && there(&["sha256sum", "shasum"]) {
        true
    } else {
        eprintln!("skipped: curl or wget, tar and sha256sum are needed to serve a release");
        false
    }
}

/// What rbm printed on either stream.
fn shown(output: &Output) -> String {
    format!("{}{}", stdout(output), stderr(output))
}

/// An address of this machine that nothing answers on.
fn closed() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
}

#[test]
fn the_latest_release_takes_the_place_of_the_rbm_that_runs() {
    if !ready() {
        return;
    }
    let index = Index::new("tag/v9.9.9");
    assert_eq!(current(), index.version());
    let output = index.upgrade(&[]);
    assert_eq!(Some(0), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains(&format!(
            "Checking rbm {CURRENT} against the latest release"
        )),
        "{}",
        shown(&output)
    );
    assert!(
        stderr(&output).contains(&format!("Updating rbm {CURRENT} to 9.9.9 at")),
        "{}",
        shown(&output)
    );
    // The installer's plan says which version takes the place of which and
    // leaves the completion files alone: they ask rbm itself. rbm was there,
    // so there is nothing to do next and nothing is said about it.
    assert!(
        stdout(&output).contains(&format!(
            "Replaces:      rbm {CURRENT} at {}",
            index.installed().display()
        )),
        "{}",
        shown(&output)
    );
    assert!(
        stdout(&output).contains("Completions:   none (--no-completions)"),
        "{}",
        shown(&output)
    );
    assert!(
        stdout(&output).contains(&format!("Installed {NEW} to "))
            && !stdout(&output).contains("Next steps"),
        "{}",
        shown(&output)
    );
    assert_eq!(new(), index.version());
}

#[test]
fn a_first_install_by_the_installer_says_what_to_do_next() {
    if !ready() {
        return;
    }
    let index = Index::new("tag/v9.9.9");
    let home = tempfile::tempdir().unwrap();
    // The installer as `rbm upgrade` runs it: from the index, without a
    // release beside it, into a home that has no rbm.
    let installer = || {
        Command::new("bash")
            .arg("-c")
            .arg(include_str!("../scripts/install.sh"))
            .arg("rbm-test")
            .args(["--yes", "--user", "--no-completions"])
            .env("HOME", home.path())
            .env("RBM_RELEASES_URL", &index.releases)
            .output()
            .unwrap()
    };
    let output = installer();
    assert_eq!(Some(0), output.status.code(), "{}", shown(&output));
    assert!(home.path().join(".local/bin/rbm").is_file());
    let out = stdout(&output);
    assert!(out.contains("for the current user"), "{out}");
    assert!(out.contains("Next steps:\n  rbm init --demo"), "{out}");
    assert!(
        out.contains("Documentation: https://github.com/unnc-aim/rbm#readme"),
        "{out}"
    );
    assert!(
        !shown(&output).contains("[Y/n]"),
        "nothing is asked with --yes"
    );

    // Again, with rbm in place: the plan says so, and nothing about what to do next.
    let output = installer();
    assert_eq!(Some(0), output.status.code(), "{}", shown(&output));
    let out = stdout(&output);
    assert!(
        out.contains(&format!(
            "In place:      {NEW} at {}",
            home.path().join(".local/bin/rbm").display()
        )),
        "{out}"
    );
    assert!(!out.contains("Next steps"), "{out}");
}

#[test]
fn nothing_is_upgraded_where_the_latest_release_is_no_newer() {
    if !ready() {
        return;
    }
    for (latest, note) in [
        (
            format!("tag/v{CURRENT}"),
            format!("nothing to upgrade: rbm {CURRENT} is the latest release"),
        ),
        (
            "tag/v0.0.1".to_string(),
            format!("nothing to upgrade: rbm {CURRENT} is newer than the latest release, 0.0.1"),
        ),
    ] {
        let index = Index::new(&latest);
        let output = index.upgrade(&[]);
        assert_eq!(
            Some(0),
            output.status.code(),
            "{latest}: {}",
            shown(&output)
        );
        assert!(
            stderr(&output).contains(&format!("note: {note}")),
            "{latest}: {}",
            shown(&output)
        );
        assert!(
            !stdout(&output).contains("Installed"),
            "{latest}: {}",
            shown(&output)
        );
        assert_eq!(current(), index.version(), "{latest}");
    }
}

#[test]
fn a_dry_run_says_what_would_happen_and_changes_nothing() {
    if !ready() {
        return;
    }
    let index = Index::new("tag/v9.9.9");
    let output = index.upgrade(&["--dry-run"]);
    assert_eq!(Some(0), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains(&format!(
            "Planned update of rbm {CURRENT} to 9.9.9 at {}",
            index.installed().display()
        )),
        "{}",
        shown(&output)
    );
    assert!(!stderr(&output).contains("Updating"), "{}", shown(&output));
    assert_eq!(current(), index.version());
}

#[test]
fn the_latest_beta_comes_from_the_feed_of_the_index() {
    if !ready() {
        return;
    }
    let index = Index::new("tag/v9.9.9");
    index.serve_feed(&["v9.9.9", "v9.9.9-beta.7", "v9.9.9-beta.6"]);
    // The first pre-release of the feed.
    let output = index.upgrade(&["--beta", "--dry-run"]);
    assert_eq!(Some(0), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains(&format!("Checking rbm {CURRENT} against the latest beta")),
        "{}",
        shown(&output)
    );
    assert!(
        stderr(&output).contains(&format!(
            "Planned update of rbm {CURRENT} to 9.9.9-beta.7 at {}",
            index.installed().display()
        )),
        "{}",
        shown(&output)
    );
    assert_eq!(current(), index.version());

    let output = index.upgrade(&["--beta"]);
    assert_eq!(Some(0), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains(&format!("Updating rbm {CURRENT} to 9.9.9-beta.7 at")),
        "{}",
        shown(&output)
    );
    assert_eq!(new(), index.version());
}

#[test]
fn the_latest_release_is_brought_to_a_newer_rbm_when_it_is_named() {
    if !ready() {
        return;
    }
    // A plain upgrade leaves the newer rbm alone; `--release` does not.
    let index = Index::new("tag/v0.0.1");
    let planned = index.upgrade(&["--release", "--dry-run"]);
    assert_eq!(Some(0), planned.status.code(), "{}", shown(&planned));
    assert!(
        stderr(&planned).contains(&format!(
            "Planned update of rbm {CURRENT} to 0.0.1 at {}",
            index.installed().display()
        )),
        "{}",
        shown(&planned)
    );
    assert_eq!(current(), index.version());

    let output = index.upgrade(&["--release"]);
    assert_eq!(Some(0), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains(&format!("Updating rbm {CURRENT} to 0.0.1 at")),
        "{}",
        shown(&output)
    );
    assert_eq!(new(), index.version());
}

#[test]
fn an_index_with_no_beta_leaves_rbm_as_it_is() {
    if !ready() {
        return;
    }
    // Releases only.
    let releases = Index::new("tag/v9.9.9");
    releases.serve_feed(&["v9.9.9", "v9.9.8"]);
    let output = releases.upgrade(&["--beta"]);
    assert_eq!(Some(101), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains(&format!(
            "error: no rbm beta has been published at {}",
            releases.releases
        )),
        "{}",
        shown(&output)
    );
    assert_eq!(current(), releases.version());

    // No feed at all.
    let none = Index::new("tag/v9.9.9");
    none.served.lock().unwrap().feed = None;
    let output = none.upgrade(&["--beta"]);
    assert_eq!(Some(101), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains(&format!(
            "error: could not read the releases at {}.atom",
            none.releases
        )),
        "{}",
        shown(&output)
    );
    assert_eq!(current(), none.version());

    // Both channels at once.
    let both = Index::new("tag/v9.9.9");
    let output = both.upgrade(&["--beta", "--release"]);
    assert_eq!(Some(2), output.status.code(), "{}", shown(&output));
    assert!(
        shown(&output).contains("cannot be used with"),
        "{}",
        shown(&output)
    );
    assert_eq!(current(), both.version());
}

#[test]
fn the_download_draws_its_progress_on_a_terminal_only() {
    if !ready() {
        return;
    }
    let Some(real) = support::which("curl") else {
        eprintln!("skipped: curl is needed to see what the installer asks of it");
        return;
    };
    let index = Index::new("tag/v9.9.9");
    let log = index.home.path().join("download.log");
    let log = log.to_str().unwrap();
    let path = logging_to("curl", &index.home.path().join("stubs"), &real);
    let variables = [("PATH", path.as_str()), ("RBM_DOWNLOAD_LOG", log)];

    // On a terminal the archive is drawn, as curl draws it; the checksums,
    // which are small, are not.
    index.upgrade_on_a_terminal(&variables);
    let asked = std::fs::read_to_string(log).unwrap();
    let drawn: Vec<&str> = asked
        .lines()
        .filter(|line| line.contains("--progress-bar"))
        .collect();
    assert_eq!(1, drawn.len(), "{asked}");
    assert!(drawn[0].contains(&archive()), "{}", drawn[0]);
    let checksums: Vec<&str> = asked
        .lines()
        .filter(|line| line.contains("SHA256SUMS"))
        .collect();
    assert_eq!(1, checksums.len(), "{asked}");
    assert!(checksums[0].contains("--silent"), "{}", checksums[0]);
    assert_eq!(new(), index.version());

    // With a program reading the output, nothing is drawn.
    std::fs::copy(env!("CARGO_BIN_EXE_rbm"), index.installed()).unwrap();
    std::fs::write(log, "").unwrap();
    let output = index.run(&[], true, &variables);
    assert_eq!(Some(0), output.status.code(), "{}", shown(&output));
    let asked = std::fs::read_to_string(log).unwrap();
    assert!(!asked.contains("--progress-bar"), "{asked}");
    assert!(asked.contains("--silent"), "{asked}");
    assert_eq!(new(), index.version());
}

#[test]
fn the_download_by_wget_draws_its_progress_the_same_way() {
    if !ready() {
        return;
    }
    let Some(real) = support::which("wget") else {
        eprintln!("skipped: wget is needed to see what the installer asks of it");
        return;
    };
    // Only GNU wget draws a bar beside its quiet output.
    let gnu = Command::new(&real)
        .arg("--version")
        .output()
        .is_ok_and(|version| String::from_utf8_lossy(&version.stdout).contains("GNU Wget"));
    if !gnu {
        eprintln!("skipped: GNU wget is needed to see what the installer asks of it");
        return;
    }
    let index = Index::new("tag/v9.9.9");
    let log = index.home.path().join("download.log");
    let log = log.to_str().unwrap();
    let stubs = index.home.path().join("stubs");
    let path = logging_to("wget", &stubs, &real);
    let path = without_curl(&index.home.path().join("tools"), &path);
    let variables = [("PATH", path.as_str()), ("RBM_DOWNLOAD_LOG", log)];

    // On a terminal the archive is drawn, under its own name, and the
    // checksums are not.
    index.upgrade_on_a_terminal(&variables);
    let asked = std::fs::read_to_string(log).unwrap();
    let drawn: Vec<&str> = asked
        .lines()
        .filter(|line| line.contains("--show-progress"))
        .collect();
    assert_eq!(1, drawn.len(), "{asked}");
    assert!(
        drawn[0].contains(&format!("--output-document={}", archive())),
        "{}",
        drawn[0]
    );
    let checksums: Vec<&str> = asked
        .lines()
        .filter(|line| line.contains("SHA256SUMS"))
        .collect();
    assert_eq!(1, checksums.len(), "{asked}");
    assert!(
        !checksums[0].contains("--show-progress"),
        "{}",
        checksums[0]
    );
    assert_eq!(new(), index.version());

    // With a program reading the output, nothing is drawn.
    std::fs::copy(env!("CARGO_BIN_EXE_rbm"), index.installed()).unwrap();
    std::fs::write(log, "").unwrap();
    let output = index.run(&[], true, &variables);
    assert_eq!(Some(0), output.status.code(), "{}", shown(&output));
    let asked = std::fs::read_to_string(log).unwrap();
    assert!(!asked.contains("--show-progress"), "{asked}");
    assert_eq!(new(), index.version());
}

#[test]
fn the_index_is_named_on_the_command_line_too() {
    if !ready() {
        return;
    }
    let index = Index::new("tag/v9.9.9");
    let output = index.without_index(&["--releases", &index.releases]);
    assert_eq!(Some(0), output.status.code(), "{}", shown(&output));
    assert_eq!(new(), index.version());
}

#[test]
fn an_index_with_no_release_to_take_leaves_rbm_as_it_is() {
    if !ready() {
        return;
    }
    // No release has been published: the index answers with its list.
    let empty = Index::new("");
    let output = empty.upgrade(&[]);
    assert_eq!(Some(101), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains(&format!(
            "error: no rbm release has been published at {}",
            empty.releases
        )),
        "{}",
        shown(&output)
    );
    assert_eq!(current(), empty.version());

    // Somewhere else than a release.
    let elsewhere = Index::new("elsewhere");
    let output = elsewhere.upgrade(&[]);
    assert_eq!(Some(101), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains(&format!(
            "error: the release index led to {}/elsewhere, where no release is",
            elsewhere.releases
        )),
        "{}",
        shown(&output)
    );
    assert_eq!(current(), elsewhere.version());

    // A tag that is no version.
    let nightly = Index::new("tag/nightly");
    let output = nightly.upgrade(&[]);
    assert_eq!(Some(101), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains("error: nightly is not a release of rbm"),
        "{}",
        shown(&output)
    );
    assert_eq!(current(), nightly.version());

    // An address nothing answers on: the error says what to do instead, as
    // the installer does, and names the mirror variable and its flag.
    let closed = closed();
    let index = Index::new("tag/v9.9.9");
    let output = index.upgrade(&["--releases", &format!("http://{closed}/releases")]);
    assert_eq!(Some(101), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains(&format!(
            "error: could not find the latest rbm release at http://{closed}/releases/latest"
        )),
        "{}",
        shown(&output)
    );
    let help = "help: set `RBM_RELEASES_URL` to an index that mirrors the releases, for example `RBM_RELEASES_URL=https://mirrors.example.org/rbm`, or name one with `--releases URL`";
    assert!(stderr(&output).contains(help), "{}", shown(&output));
    assert_eq!(current(), index.version());
}

#[test]
fn an_archive_that_fails_its_checksum_takes_nothing_in_place() {
    if !ready() {
        return;
    }
    let index = Index::new("tag/v9.9.9");
    index.claim(&"0".repeat(64));
    let output = index.upgrade(&[]);
    assert_eq!(Some(1), output.status.code(), "{}", shown(&output));
    assert!(
        shown(&output).contains("the downloaded archive failed SHA-256 verification"),
        "{}",
        shown(&output)
    );
    assert_eq!(current(), index.version());
}

#[test]
fn an_rbm_the_installer_did_not_put_there_is_left_to_how_it_was_installed() {
    // This build runs from the directory cargo put it in.
    let output = program()
        .args(["upgrade", "--releases", "http://127.0.0.1:9/releases"])
        .output()
        .unwrap();
    assert_eq!(Some(101), output.status.code(), "{}", shown(&output));
    assert!(
        stderr(&output).contains("is not where the installer of rbm puts it"),
        "{}",
        shown(&output)
    );
    assert!(
        stderr(&output).contains("upgrade it as it was installed"),
        "{}",
        shown(&output)
    );
}
