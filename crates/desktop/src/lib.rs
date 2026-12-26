//! Controls the desktop: windows, media, sound, network, session, clipboard and notifications. See docs/PLAN.md.
mod appearance;
mod bus;
mod clipboard;
mod compositor;
mod controls;
mod media;
mod network;
mod notify;
mod program;
mod selection;
mod session;
mod sound;
#[cfg(test)]
mod testing;
mod windows;

pub use notify::{notify, notify_with};
pub use windows::AppOf;

use launcher_core::Provider;
use std::sync::Arc;

/// Everything of this crate. `app_of` finds the name and icon of an app by the app id of its windows.
pub fn providers(app_of: AppOf) -> Vec<Arc<dyn Provider>> {
    let buses = bus::Buses::current();
    let controls = controls::Controls(vec![
        Box::new(media::Media::new(&buses)),
        Box::new(sound::Sound::new()),
        Box::new(session::Session::new(&buses)),
        Box::new(network::Network::new(&buses)),
    ]);
    vec![
        Arc::new(windows::Windows::new(app_of)),
        Arc::new(controls),
        Arc::new(clipboard::Clipboard::default()),
        Arc::new(appearance::Appearance::new(&buses)),
    ]
}
