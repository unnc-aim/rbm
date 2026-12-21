//! Library entry point of the `rbm` command-line interface.
//!
//! The executable in `main.rs` is a thin shim over [`cli::run`]. Keeping the
//! CLI in a library target lets integration tests reuse the framework directly
//! instead of only spawning the binary.

pub mod cli;
