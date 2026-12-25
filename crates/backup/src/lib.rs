//! One file with what the user would miss: settings, log, plugins and their data, without secrets. `backup` makes it, now or on a schedule, and brings it back.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
mod archive;
#[cfg(test)]
mod testing;

use launcher_core::Provider;

#[derive(Default)]
pub struct Backup {}

impl Provider for Backup {
    fn id(&self) -> &str {
        "backup"
    }
}
