# rbm

Boot Manager for ROS projects.

`rbm` is a single static binary that replaces the per-workspace Makefile
wrappers of `ros2-systemd-manager`. It ships its own shell completion: the
installed script calls back into `rbm` on every Tab, so new subcommands and
dynamic values work without regenerating any file.

> Status: framework only. The service management commands are still to come.

## Install

### Install script

```bash
curl -fsSL https://raw.githubusercontent.com/unnc-aim/rbm/main/scripts/install.sh | bash
```

The installer asks which scope to use and defaults to a system-wide install
under `/usr/local`. It downloads the latest release, verifies it against
`SHA256SUMS`, installs the binary together with its shell completions, and is
safe to rerun.

| Option             | Effect                                            |
| ------------------ | ------------------------------------------------- |
| `--system`         | Install for all users under `/usr/local`          |
| `--user`           | Install for the current user under `~/.local`     |
| `--no-completions` | Skip the shell completion files                   |
| `--no-modify-rc`   | Never edit shell startup files                    |
| `--version TAG`    | Install a specific release, for example `v0.1.0`  |
| `--yes`            | Accept the defaults without prompting             |
| `--dry-run`        | Print the planned steps without changing anything |

Set `RBM_RELEASES_URL` to install from a GitHub mirror.

### Distribution packages

Every release carries `.deb`, `.rpm`, `.apk` and Arch Linux packages for
`x86_64` and `aarch64`. They install `rbm` to `/usr/bin` with the completion
files at the conventional paths of that distribution.

```bash
sudo apt install ./rbm_0.1.0-1_amd64.deb
```

## Shell completion

Completion is dynamic. Each installed file is a small registration script that
asks `rbm` for the current candidates, which keeps it in sync with the binary.

| Shell | Works after install                |
| ----- | ---------------------------------- |
| bash  | Immediately, on the next Tab       |
| zsh   | A new zsh session, or `exec zsh`   |
| fish  | A new fish session, or `exec fish` |

For a user-level install the installer updates the startup file of the login
shell so that `rbm` is on `PATH` and zsh finds its completion file.

Completions can also be managed by hand:

```bash
rbm completions generate bash      # print the script
rbm completions install --user     # write it to the user directories
rbm completions install --system   # write it to the system directories (root)
rbm completions uninstall --user
```

To load the script from a startup file instead, without installing anything:

```bash
source <(RBM_COMPLETE=bash rbm)    # bash
source <(RBM_COMPLETE=zsh rbm)    # zsh, after compinit
RBM_COMPLETE=fish rbm | source    # fish
```

## Uninstall

An install made by `install.sh` is removed by the `uninstall.sh` shipped in the
same release archive. Packages are removed by the package manager.

```bash
./uninstall.sh            # detects the scope of the existing install
sudo apt remove rbm
```

## Development

```bash
cargo build
cargo test                # unit and integration tests
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
shellcheck scripts/*.sh
```

Releases are built for the `x86_64-unknown-linux-musl` and
`aarch64-unknown-linux-musl` targets, so no particular glibc version is
required on the target machine.

### Layout

| Path                         | Purpose                                           |
| ---------------------------- | ------------------------------------------------- |
| `src/cli/args.rs`            | Command-line definition and parsing               |
| `src/cli/shell.rs`           | Cargo-style terminal output boundary              |
| `src/cli/error.rs`           | Errors and exit codes                             |
| `src/cli/completions.rs`     | Embedded dynamic completion                       |
| `scripts/install.sh`         | Interactive installer                             |
| `scripts/release-stage.sh`   | Builds one architecture into `dist/`              |
| `scripts/release-package.sh` | Builds the distribution packages from `dist/`     |
| `scripts/verify-packages.sh` | Installs and checks a release inside a container  |
| `packaging/nfpm.yaml`        | Package metadata for deb, rpm, apk and Arch Linux |

### Adding a command

Add a variant to `Commands` in `src/cli/args.rs` and a branch to `dispatch` in
`src/cli/mod.rs`, then write the command in its own module and use the `Shell`
for output: status and diagnostics go to stderr, results go to stdout.

Dynamic values, such as service names read from the workspace configuration, are
completed by attaching a custom completer to the argument:

```rust
use clap_complete::engine::{ArgValueCompleter, CompletionCandidate};

fn complete_services(current: &std::ffi::OsStr) -> Vec<CompletionCandidate> {
    let current = current.to_string_lossy();
    ["chassis", "vision-autoaim", "foxglove-bridge"]
        .into_iter()
        .filter(|name| name.starts_with(current.as_ref()))
        .map(CompletionCandidate::new)
        .collect()
}

#[arg(add = ArgValueCompleter::new(complete_services))]
service: String,
```

The same snippet is kept as a compiled doctest in `src/cli/completions.rs`.

### Release

Push a tag, or run the **Release** workflow with a version such as `0.1.0`.
The workflow bumps `Cargo.toml` and `Cargo.lock`, commits the bump to the
branch it ran on, tags `v0.1.0`, and publishes:

1. Builds both architectures and the `install.sh` tarballs
1. Packages `.deb`, `.rpm`, `.apk` and Arch Linux archives
1. Installs them in Ubuntu, Debian, Fedora, Arch Linux and Alpine containers and
   checks that completion works in bash, zsh and fish
1. Publishes the GitHub Release with `SHA256SUMS`

A release stops before publishing if any check fails, and rerunning a failed
release resumes it.

The container checks can also be run locally:

```bash
scripts/release-stage.sh x86_64-unknown-linux-musl x64
scripts/release-package.sh                      # needs nfpm on PATH
scripts/verify-in-docker.sh ubuntu              # also: debian fedora arch alpine
```

## License

Apache-2.0
