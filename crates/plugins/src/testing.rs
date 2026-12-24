//! For tests only: something happens at a moment that they couldn't hit otherwise.
use std::sync::Mutex;

type Action = Box<dyn Fn(&str) + Send>;
/// A search has taken a parked worker of this plugin, and nobody can stop it yet.
pub static TAKEN: Mutex<Option<Action>> = Mutex::new(None);

pub(crate) fn taken(plugin: &str) {
    if let Some(action) = &*TAKEN.lock().unwrap() {
        action(plugin);
    }
}
