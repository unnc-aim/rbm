use super::shell::{Shell, ShellOptions};

/// Shared per-invocation context passed to command handlers.
///
/// Owns the terminal `Shell` and serves as the extension point for lazily
/// initialized resources (configuration, systemd client, workspace state) as
/// future subcommands are added.
pub struct CommandContext {
    shell: Shell,
}

impl CommandContext {
    pub fn new(options: ShellOptions) -> Self {
        Self {
            shell: Shell::new(options),
        }
    }

    pub fn shell(&self) -> &Shell {
        &self.shell
    }
}
