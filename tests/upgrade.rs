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
        self.run(arguments, true)
    }

    /// The same, with the index left out of the environment.
    fn without_index(&self, arguments: &[&str]) -> Output {
        self.run(arguments, false)
    }

    fn run(&self, arguments: &[&str], index_in_environment: bool) -> Output {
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
    // The installer says where it put the release, and leaves the completion
    // files alone: they ask rbm itself.
    assert!(
        stdout(&output).contains(&format!(
            "Installed {NEW} to {}",
            index.installed().display()
        )),
        "{}",
        shown(&output)
    );
    assert!(
        stdout(&output).contains("Completions: skipped"),
        "{}",
        shown(&output)
    );
    assert_eq!(new(), index.version());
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

    // An address nothing answers on.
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
