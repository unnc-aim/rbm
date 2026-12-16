use std::sync::LazyLock;

use args::{Cli, Commands};
use context::CommandContext;
pub use error::{CliError, CliResult};
use shell::ShellOptions;
pub use shell::{ColorChoice, Shell, StatusStyle, Verbosity};

pub const VERSION: &str = match option_env!("RBM_RELEASE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

static LONG_VERSION: LazyLock<String> = LazyLock::new(format_version);

mod args;
mod color;
mod completions;
mod context;
mod error;
mod shell;
#[cfg(test)]
mod test_support;

pub mod style {
    use anstyle::*;

    pub const HEADER: Style = AnsiColor::Green.on_default().effects(Effects::BOLD);
    pub const USAGE: Style = AnsiColor::Green.on_default().effects(Effects::BOLD);
    pub const LITERAL: Style = AnsiColor::Cyan.on_default().effects(Effects::BOLD);
    pub const PLACEHOLDER: Style = AnsiColor::Cyan.on_default();
    pub const ERROR: Style = AnsiColor::Red.on_default().effects(Effects::BOLD);
}

/// `ColorText` is returned by the `Shell` accessors.
pub use color::ColorText;

pub fn run() -> i32 {
    // Shell completion callbacks short-circuit before normal argument parsing.
    completions::handle_complete_env();

    let cli = match args::parse() {
        Ok(cli) => cli,
        Err(error) => {
            let exit_code = error.exit_code();
            let _ = error.print();
            return exit_code;
        }
    };

    let context = CommandContext::new(ShellOptions {
        color: cli.color,
        verbosity: verbosity(&cli),
    });

    let result = dispatch(&cli, &context);
    if let Err(error) = &result {
        error.render(context.shell());
    }

    result.map_or_else(|error| error.exit_code(), |()| 0)
}

fn dispatch(cli: &Cli, context: &CommandContext) -> CliResult {
    match &cli.command {
        Commands::Completions { command } => completions::run(command, context.shell()),
    }
}

fn verbosity(cli: &Cli) -> Verbosity {
    if cli.quiet {
        Verbosity::Quiet
    } else if cli.verbose > 0 {
        Verbosity::Verbose
    } else {
        Verbosity::Normal
    }
}

fn format_version() -> String {
    let Some(timestamp) = option_env!("BUILD_TIMESTAMP_SECS") else {
        return VERSION.to_string();
    };
    let seconds = timestamp.parse().unwrap_or(0);
    let Ok(datetime) = time::OffsetDateTime::from_unix_timestamp(seconds) else {
        return VERSION.to_string();
    };
    let offset = time::UtcOffset::local_offset_at(datetime).unwrap_or(time::UtcOffset::UTC);
    let datetime = datetime.to_offset(offset);
    let sign = if offset.is_negative() { '-' } else { '+' };
    let hours = offset.whole_hours().unsigned_abs();
    let minutes = offset.minutes_past_hour().unsigned_abs();

    format!(
        "{} (built {:04}-{:02}-{:02} {:02}:{:02}:{:02} {sign}{hours:02}{minutes:02})",
        VERSION,
        datetime.year(),
        u8::from(datetime.month()),
        datetime.day(),
        datetime.hour(),
        datetime.minute(),
        datetime.second(),
    )
}
