//! 2FA codes. Off until the user switches it on. The keys are only in the keyring: never in the log, the backup, the clipboard history or a message.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
use launcher_core::{Provider, Secrets};
use std::sync::Arc;

pub struct Codes {
    _secrets: Arc<dyn Secrets>,
}

impl Codes {
    pub fn new(secrets: Arc<dyn Secrets>) -> Codes {
        Codes { _secrets: secrets }
    }
}

impl Provider for Codes {
    fn id(&self) -> &str {
        "codes"
    }
}
