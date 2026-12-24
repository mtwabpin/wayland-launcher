//! Puts the parts together, without a window. New providers are added here and nowhere else.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
use launcher_core::{Commands, Database, Engine, Event, Line, Provider, Tone, paths, server};
use std::sync::Arc;

/// Things the window can't do itself: `Event::Notify` and `Event::Open`.
pub fn outside(event: &Event) {
    match event {
        Event::Open { url, activation } => {
            // Finding the browser reads files, so it must not hold up the window.
            let (url, token) = (url.clone(), activation.token.clone());
            let open = move || {
                if let Err(why) = launcher_apps::open_url(&url, token.as_deref()) {
                    launcher_desktop::notify("The link didn't open", &launcher_core::sentence(&why));
                }
            };
            if let Err(e) = std::thread::Builder::new().spawn(open) {
                launcher_core::complain(e);
            }
        }
        Event::Notify { title, text } => launcher_desktop::notify(title, text),
        _ => {}
    }
}

/// Start the launcher and its socket. `Error::Running` when there is one in this Wayland session already: say so and end.
/// Call `Engine::end` at the very end.
pub fn start() -> Result<(Arc<Engine>, async_channel::Receiver<Event>), server::Error> {
    let claim = server::claim("")?;
    let commands = Commands::default();
    let config = commands.config();
    let apps = Arc::new(launcher_apps::Apps::new());
    let mut providers: Vec<Arc<dyn Provider>> = vec![Arc::new(commands), Arc::new(launcher_tools::Tools::default()), apps.clone()];
    providers.extend(launcher_desktop::providers(Box::new(move |id| apps.of_window(id))));
    providers.push(Arc::new(launcher_files::Files::default()));
    providers.push(Arc::new(launcher_shader::Shaders::default()));
    // Last, so that no plugin can take the name of a command of our own.
    let plugins = if config.plugins {
        launcher_plugins::Plugins::new(launcher_plugins::Options::default()).map(|p| providers.push(Arc::new(p)))
    } else {
        providers.push(Arc::new(launcher_plugins::Off));
        Ok(())
    };
    let (log, problem) = Database::open(&paths::state());
    let (engine, events) = Engine::new(config, Arc::new(log), providers);
    if let Some(p) = problem {
        engine.notice("log", vec![Line::toned(&p, Tone::Warn)]);
    }
    if let Err(why) = plugins {
        engine.notice("plugins", vec![Line::toned(&format!("Plugins are off: {why}"), Tone::Warn)]);
    }
    server::start(claim, &engine)?;
    Ok((engine, events))
}
