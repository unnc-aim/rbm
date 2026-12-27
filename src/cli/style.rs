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
//! - the name of rbm over the help page, and the line under it, use [`LOGO`],
//!   the one color of rbm's own logo.

use anstyle::{AnsiColor, Effects, RgbColor, Style};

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

/// The name of rbm over the help page: the color of the gear in the logo of
/// rbm, `#d34516`, whatever the colors of the terminal are. A terminal without
/// so many colors takes the nearest of its own.
pub const LOGO: Style = RgbColor(211, 69, 22).on_default();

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

    #[test]
    fn the_logo_is_the_color_of_the_logo() {
        // 211, 69, 22 is #d34516, as the file of the logo has it.
        assert_eq!("\x1b[38;2;211;69;22m", LOGO.render().to_string());
        assert_eq!("\x1b[0m", LOGO.render_reset().to_string());
    }
}
