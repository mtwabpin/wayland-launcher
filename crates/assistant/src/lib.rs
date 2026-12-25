//! A page to ask an assistant, with a key of the user's own. Off until the user switches it on. Nothing is sent without a key and a press of Enter.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
use launcher_core::{Provider, Secrets};
use std::sync::Arc;

pub struct Assistant {
    _secrets: Arc<dyn Secrets>,
}

impl Assistant {
    pub fn new(secrets: Arc<dyn Secrets>) -> Assistant {
        Assistant { _secrets: secrets }
    }
}

impl Provider for Assistant {
    fn id(&self) -> &str {
        "assistant"
    }
}
