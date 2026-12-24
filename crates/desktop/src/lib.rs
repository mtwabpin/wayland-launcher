//! Controls the desktop: windows, media, sound, network, session, clipboard and notifications. See docs/PLAN.md.
mod bus;
mod compositor;
mod notify;
#[cfg(test)]
mod testing;
mod windows;

pub use notify::notify;
pub use windows::AppOf;

use launcher_core::Provider;
use std::sync::Arc;

/// Everything of this crate. `app_of` finds the name and icon of an app by the app id of its windows.
pub fn providers(app_of: AppOf) -> Vec<Arc<dyn Provider>> {
    vec![Arc::new(windows::Windows::new(app_of))]
}
