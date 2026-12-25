//! Events from calendar files (.ics), only for reading: `agenda` with what is due in all parts of the launcher, and `cal` for a month.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
use launcher_core::Provider;

#[derive(Default)]
pub struct Agenda {}

impl Provider for Agenda {
    fn id(&self) -> &str {
        "agenda"
    }
}
