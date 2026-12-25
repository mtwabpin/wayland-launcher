//! What the computer can say about itself without root: details of an app, room on the disks, data that went over the network.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
use launcher_core::Provider;

#[derive(Default)]
pub struct System {}

impl Provider for System {
    fn id(&self) -> &str {
        "system"
    }
}
