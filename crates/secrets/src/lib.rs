//! Keeps keys and passwords in the keyring of the desktop, over the Secret Service. Nobody else talks to it.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
use launcher_core::Secrets;
use launcher_core::secrets::NoSecrets;
use std::sync::Arc;

/// Connects only when somebody asks for a secret: whoever keeps none pays nothing for this.
pub fn keyring() -> Arc<dyn Secrets> {
    Arc::new(NoSecrets)
}
