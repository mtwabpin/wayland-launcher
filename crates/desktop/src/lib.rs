//! Controls the desktop: windows, media, sound, network, session, clipboard and notifications. See docs/PLAN.md.
mod bus;
mod notify;
#[cfg(test)]
mod testing;

pub use notify::notify;
