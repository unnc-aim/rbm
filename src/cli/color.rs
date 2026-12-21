//! Terminal styling using anstyle.
//!
//! Provides color methods that return ANSI-styled strings, all drawn from the
//! Cargo palette in [`super::style`].

use anstyle::{Effects, Style};

/// Color text formatter that returns ANSI-styled strings.
///
/// Used by the CLI Shell for static status lines, diagnostics, dynamic
/// progress, and Clap's cross-platform terminal styling.
///
/// Use Shell methods (error, warning, status, etc.) for semantic output.
/// Use ColorText for raw color strings when needed for formatting.
pub struct ColorText {
    enable_color: bool,
}

impl ColorText {
    pub fn new(enable_color: bool) -> Self {
        Self { enable_color }
    }

    pub fn is_enabled(&self) -> bool {
        self.enable_color
    }

    fn style(&self, text: &str, style: Style) -> String {
        if self.enable_color {
            format!("{style}{text}{style:#}")
        } else {
            text.to_string()
        }
    }

    pub fn green_bold(&self, text: &str) -> String {
        self.style(text, super::style::HEADER)
    }

    pub fn yellow_bold(&self, text: &str) -> String {
        self.style(text, super::style::WARN)
    }

    pub fn red_bold(&self, text: &str) -> String {
        self.style(text, super::style::ERROR)
    }

    pub fn cyan_bold(&self, text: &str) -> String {
        self.style(text, super::style::LITERAL)
    }

    pub fn dim(&self, text: &str) -> String {
        self.style(text, Style::new().effects(Effects::DIMMED))
    }
}
