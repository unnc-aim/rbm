//! The terminal palette, taken from Cargo's own `style.rs`.
//!
//! Everything a person reads is drawn from these few styles, so `rbm` looks
//! like the tool it is used next to:
//!
//! - the status column (`    Installing`) and `note:` use [`HEADER`]
//! - `warning:` uses [`WARN`], `error:` uses [`ERROR`]
//! - clap paints the titles of its help with [`HEADER`] and [`USAGE`], what the
//!   user types with [`LITERAL`], what they fill in with [`PLACEHOLDER`], and
//!   its errors with [`ERROR`], [`VALID`] and [`INVALID`].

use anstyle::{AnsiColor, Effects, Style};

/// Status verbs and the titles of a help page: bright green and bold.
pub const HEADER: Style = AnsiColor::BrightGreen.on_default().effects(Effects::BOLD);

/// The `Usage:` title of a help page.
pub const USAGE: Style = HEADER;

/// Flags, subcommands, and anything else the user types as it is.
pub const LITERAL: Style = AnsiColor::BrightCyan.on_default().effects(Effects::BOLD);

/// Values the user supplies, such as `<SHELL>`.
pub const PLACEHOLDER: Style = AnsiColor::Cyan.on_default();

/// `error:`, and what clap marks as the wrong input.
pub const ERROR: Style = AnsiColor::BrightRed.on_default().effects(Effects::BOLD);

/// `warning:`, and what clap marks as an invalid choice.
pub const WARN: Style = AnsiColor::Yellow.on_default().effects(Effects::BOLD);

/// `note:`, a remark that follows a status line.
pub const NOTE: Style = HEADER;

/// What clap marks as a valid choice.
pub const VALID: Style = LITERAL;

/// What clap marks as rejected.
pub const INVALID: Style = WARN;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_is_cargo_s() {
        // The escape codes of `cargo --color always` on a terminal.
        assert_eq!("\x1b[1m\x1b[92m", HEADER.render().to_string());
        assert_eq!("\x1b[1m\x1b[91m", ERROR.render().to_string());
        assert_eq!("\x1b[1m\x1b[33m", WARN.render().to_string());
        assert_eq!("\x1b[1m\x1b[96m", LITERAL.render().to_string());
        assert_eq!("\x1b[36m", PLACEHOLDER.render().to_string());
    }
}
