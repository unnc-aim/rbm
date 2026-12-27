//! The terminal, beyond printing a line: [`prompt`] asks the person at it,
//! [`panel`] asks for many settings at once, and [`diff`] shows what changed.

pub(super) mod diff;
pub(super) mod panel;
pub(super) mod prompt;

pub(in crate::cli::ros) use panel::{Done, Row};
pub(in crate::cli::ros) use prompt::Terminal;
