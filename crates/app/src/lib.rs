//! Puts the parts together, without a window. New providers are added here and nowhere else.
use launcher_core::{Engine, Event, Provider, config::Config, store::Memory};
use std::sync::Arc;

pub fn start() -> (Arc<Engine>, async_channel::Receiver<Event>) {
    let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(launcher_tools::Tools), Arc::new(launcher_apps::Apps)];
    Engine::new(Config::default(), Arc::new(Memory::default()), providers)
}
