use std::io::Write;
use std::sync::{Arc, Mutex};

use super::shell::{ColorChoice, ShellOptions};
use super::{Shell, Verbosity};

#[derive(Clone, Default)]
// Shared capture clones and assertion readers need coherent append/snapshot
// access to bytes. Shell may hold its writer lock before this guard; never
// call Shell while holding it.
pub(crate) struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    pub(super) fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }

    pub(super) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A shell whose status and result streams are both captured.
pub(crate) fn captured_shell() -> (Shell, SharedWriter, SharedWriter) {
    let human = SharedWriter::default();
    let result = SharedWriter::default();
    let shell = Shell::with_writers(
        ShellOptions {
            color: ColorChoice::Never,
            verbosity: Verbosity::Normal,
        },
        false,
        false,
        None,
        None,
        Box::new(human.clone()),
        Box::new(result.clone()),
    );
    (shell, human, result)
}

pub(crate) fn text_shell() -> (Shell, SharedWriter) {
    let human = SharedWriter::default();
    let shell = Shell::with_writers(
        ShellOptions {
            color: ColorChoice::Never,
            verbosity: Verbosity::Normal,
        },
        false,
        false,
        None,
        None,
        Box::new(human.clone()),
        Box::new(std::io::sink()),
    );
    (shell, human)
}
