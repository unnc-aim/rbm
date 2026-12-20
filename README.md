# rbm

Boot Manager for ROS projects.

`rbm` is a single binary that replaces the per-workspace Makefile wrappers of
`ros2-systemd-manager`. It runs on Linux distributions and on macOS, and ships
its own shell completion: the installed script calls back into `rbm` on every
Tab, so new subcommands and dynamic values work without regenerating any file.

> Status: framework only. The service management commands are still to come.

## Install

### Install script

```bash
curl -fsSL https://raw.githubusercontent.com/unnc-aim/rbm/main/scripts/install.sh | bash
```

The installer asks which scope to use and defaults to a system-wide install
under `/usr/local`. It downloads the latest release for the current platform,
verifies it against `SHA256SUMS`, installs the binary together with its shell
completions, and is safe to rerun. The same command works on Linux, on macOS
with Apple Silicon, and on macOS with Intel.

| Option             | Effect                                                 |
| ------------------ | ------------------------------------------------------ |
| `--system`         | Install for all users under `/usr/local` (default)     |
| `--user`           | Install for the current user under `~/.local`          |
| `--no-completions` | Skip the shell completion files                        |
| `--no-modify-rc`   | Never edit shell startup files                         |
| `--shell SHELL`    | Configure only this shell: `bash`, `zsh`, or `fish`    |
| `--version TAG`    | Install a specific release, for example `v0.1.0`       |
| `--root DIR`       | Stage everything under `DIR` instead of the real root  |
| `--yes`            | Accept the defaults without prompting                  |
| `--dry-run`        | Print the planned steps without changing anything      |

`--shell` may be repeated; by default every installed shell is configured.
Set `RBM_RELEASES_URL` to install from a GitHub mirror.

On macOS the script runs with the bash 3.2 that ships with the system, and it
installs for zsh, the default login shell, without any extra setup.

### Distribution packages

Every release carries `.deb`, `.rpm`, `.apk` and Arch Linux packages for
`x86_64` and `aarch64`. They install `rbm` to `/usr/bin` with the completion
files at the conventional paths of that distribution.

```bash
sudo apt install ./rbm_0.1.0-1_amd64.deb
```

### Compatibility

| System                                     | `x86_64` | `aarch64` | How it is checked                                     |
| ------------------------------------------ | -------- | --------- | ----------------------------------------------------- |
| Ubuntu 22.04, Ubuntu 24.04, Debian 12      | Yes      | Yes       | Package and installer run in a container per release  |
| Fedora 41, Rocky Linux 9, openSUSE Leap 15 | Yes      | Yes       | Package and installer run in a container per release  |
| Arch Linux, Alpine 3.21                    | Yes      | Yes       | Package and installer run in a container per release  |
| macOS 11 and later                         | Yes      | Yes       | Installer run on Mac runners when a release is built  |

The Linux binaries are static, so no particular glibc version is required.

| Shell | Completion is loaded by                              | Needs the framework                               |
| ----- | ---------------------------------------------------- | ------------------------------------------------- |
| bash  | bash-completion, on the next Tab                     | `bash-completion` (Homebrew: `bash-completion@2`) |
| zsh   | `$fpath`, in a new session                           | none; it is the macOS default shell               |
| fish  | the completion directory, in a new session           | none                                              |

`rbm` asks the installed zsh and fish where they look for completion files, so
shells installed by Homebrew or MacPorts work as well as the system ones.

## Shell completion

Completion is dynamic. Each installed file is a small registration script that
asks `rbm` for the current candidates, which keeps it in sync with the binary.

| Shell | Works after install                |
| ----- | ---------------------------------- |
| bash  | Immediately, on the next Tab       |
| zsh   | A new zsh session, or `exec zsh`   |
| fish  | A new fish session, or `exec fish` |

Where a shell does not look by itself, `rbm` adds a small managed block to the
startup file of each installed shell and removes it again on uninstall:

| Shell | Startup file                         | The block arranges                               |
| ----- | ------------------------------------ | ------------------------------------------------ |
| bash  | `~/.bashrc` and `~/.bash_profile`    | `~/.local/bin` on `PATH` (user install)          |
| zsh   | `~/.zshenv`                          | `PATH`, and the completion directory on `$fpath` |
| fish  | `~/.config/fish/config.fish`         | `PATH` (user install)                            |

Completions can also be managed by hand:

```bash
rbm completions generate bash             # print the script
rbm completions install --user            # user directories, plus startup files
rbm completions install --user --no-rc    # files only
rbm completions install --user --shell zsh --shell fish
rbm completions install --system          # /usr/local/share, /etc/fish (root)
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

The integration tests run the installed hooks in the real shells of the
machine: bash always, and zsh and fish when they are installed.

`scripts/verify-install.sh <binary>` installs a build into a temporary home as a
plain user, checks that a new shell finds `rbm` and completes with it, and
uninstalls again. It runs on Linux and macOS and touches nothing outside the
temporary directory. Set `RBM_TEST_BASH` to run the installers with another
bash, such as a build of Apple's bash 3.2.

### Layout

| Path                             | Purpose                                                 |
| -------------------------------- | ------------------------------------------------------- |
| `src/cli/args.rs`                | Command-line definition and parsing                     |
| `src/cli/shell.rs`               | Cargo-style terminal output boundary                    |
| `src/cli/style.rs`               | Cargo's terminal palette                                |
| `src/cli/error.rs`               | Errors and exit codes                                   |
| `src/cli/completions/mod.rs`     | Embedded dynamic completion, install and uninstall      |
| `src/cli/completions/paths.rs`   | Where each shell looks for completion files             |
| `src/cli/completions/startup.rs` | Managed blocks in shell startup files                   |
| `scripts/install.sh`             | Installer for Linux and macOS                           |
| `scripts/release-stage.sh`       | Builds one platform into `dist/`                        |
| `scripts/release-package.sh`     | Builds the distribution packages from `dist/`           |
| `scripts/verify-install.sh`      | Installs a build as a user and completes in real shells |
| `scripts/verify-packages.sh`     | Installs and checks a release inside a container        |
| `packaging/nfpm.yaml`            | Package metadata for deb, rpm, apk and Arch Linux       |

### Adding a command

Add a variant to `Commands` in `src/cli/args.rs` and a branch to `dispatch` in
`src/cli/mod.rs`, then write the command in its own module and use the `Shell`
for output: status and diagnostics go to stderr, results go to stdout. Report
progress with `status`, remarks with `note`, and failures through `CliError`,
which takes a `help` line whenever there is something to do instead.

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

The same snippet is kept as a compiled doctest in `src/cli/completions/mod.rs`.

### Release

Push a tag, or run the **Release** workflow with a version such as `0.1.0`.
The workflow bumps `Cargo.toml` and `Cargo.lock`, commits the bump to the
branch it ran on, tags `v0.1.0`, and publishes:

1. Builds `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`,
   `aarch64-apple-darwin` and `x86_64-apple-darwin`, each with its `install.sh`
   tarball, and runs the installer on the build machine
1. Packages `.deb`, `.rpm`, `.apk` and Arch Linux archives
1. Installs them in Ubuntu, Debian, Fedora, Rocky Linux, Arch Linux, openSUSE
   and Alpine containers and checks that completion works in bash, zsh and fish
1. Publishes the GitHub Release with `SHA256SUMS`

A release stops before publishing if any check fails, and rerunning a failed
release resumes it.

The container checks can also be run locally:

```bash
scripts/release-stage.sh x86_64-unknown-linux-musl linux-x64
scripts/release-package.sh                      # needs nfpm on PATH
scripts/verify-in-docker.sh ubuntu              # also: ubuntu22 debian fedora rocky arch opensuse alpine
```

## License

Apache-2.0
