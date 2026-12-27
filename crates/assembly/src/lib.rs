//! Puts the parts together, without a window. New providers are added here and nowhere else.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
use launcher_core::{Activation, Commands, Database, Engine, Event, Line, Provider, Tone, paths, server};
use std::sync::Arc;

// A released program must never take its plugins from somewhere else.
#[cfg(all(feature = "testing", not(debug_assertions)))]
compile_error!("only for tests");

/// The list of plugins is a part of the program, and their files come from GitHub. So crates/ui/catalogue.sh, which looks at the page for an update in
/// a real window, has no other way to a made-up list and to a server on this computer. Without its two variables all is as always.
#[cfg(feature = "testing")]
fn made_up() -> launcher_plugins::Http {
    let (Ok(list), Ok(web)) = (std::env::var("MADE_UP_LIST"), std::env::var("MADE_UP_WEB")) else { return Default::default() };
    *launcher_plugins::LIST.lock().unwrap() = Some(std::fs::read_to_string(list).expect("the file with the made-up list"));
    launcher_plugins::Http::with_server(web.parse().expect("the address of the made-up web"))
}

/// Things the window can't do itself: `Event::Notify` and `Event::Open`. A button on a notification runs a line of the engine.
pub fn outside(event: &Event, engine: &Arc<Engine>) {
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
        Event::Notify { title, text, buttons } => {
            // It may be on the screen when the launcher ends, so it must not hold the engine.
            let engine = Arc::downgrade(engine);
            launcher_desktop::notify_with(title, text, buttons, move |line| {
                if let Some(engine) = engine.upgrade() {
                    engine.submit_with(line, Activation { outside: true, ..Activation::default() });
                }
            });
        }
        _ => {}
    }
}

/// What the launcher says ends up in a file, and the message of a crash may have in it what the user has typed. So only those are written that
/// are the same every time.
fn crashes_tell_no_secrets() {
    std::panic::set_hook(Box::new(|crash| {
        let what = crash
            .payload()
            .downcast_ref::<&str>()
            .unwrap_or(&"the message isn't written down, because it may have something in it that was typed");
        let place = crash.location().map(|l| l.to_string()).unwrap_or_default();
        launcher_core::complain(format!("crashed at {place}: {what}"));
    }));
}

/// Start the launcher and its socket. `Error::Running` when there is one in this Wayland session already: say so and end.
/// Call `Engine::end` at the very end.
pub fn start() -> Result<(Arc<Engine>, async_channel::Receiver<Event>), server::Error> {
    crashes_tell_no_secrets();
    let claim = server::claim("")?;
    let backup = launcher_backup::Backup::default();
    let begin = backup.begin(); // Before anything is read.
    let commands = Commands::default();
    let config = commands.config();
    let apps = Arc::new(launcher_apps::Apps::new());
    let all_apps = apps.clone();
    let mut providers: Vec<Arc<dyn Provider>> = vec![Arc::new(commands), Arc::new(launcher_tools::Tools::default()), apps.clone()];
    providers.extend(launcher_desktop::providers(Box::new(move |id| apps.of_window(id))));
    providers.push(Arc::new(launcher_files::Files::default()));
    providers.push(Arc::new(launcher_shader::Shaders::default()));
    let secrets = launcher_secrets::keyring();
    providers.push(Arc::new(launcher_core::Find::default()));
    providers.push(Arc::new(launcher_calendar::Agenda::new(secrets.clone())));
    providers.push(Arc::new(backup.clone()));
    providers.push(Arc::new(launcher_codes::Codes::new(secrets.clone())));
    providers.push(Arc::new(launcher_system::System::new(Box::new(move |app| all_apps.details(app)))));
    // Last, so that no plugin can take the name of a command of our own.
    // With `plugins = false` it reads and starts nothing, until the setting changes.
    let options = launcher_plugins::Options {
        secrets,
        #[cfg(feature = "testing")]
        http: made_up(),
        ..Default::default()
    };
    let plugins = launcher_plugins::Plugins::new(options).map(|p| providers.push(Arc::new(p)));
    if plugins.is_err() {
        providers.push(Arc::new(launcher_plugins::Off));
    }
    let (log, problem) = Database::open(&paths::state());
    let (engine, events) = Engine::new(config, Arc::new(log), providers);
    backup.settle(begin); // Before anything gets a line in the log.
    if let Some(p) = problem {
        engine.notice("log", vec![Line::toned(&p, Tone::Warn)]);
        engine.trouble("log", Some(Line::toned("The log couldn't be opened, so this one began empty", Tone::Warn)));
    }
    if let Err(why) = plugins {
        engine.notice(launcher_core::PLUGINS, vec![Line::toned(&format!("Plugins are off: {why}"), Tone::Warn)]);
        engine.trouble(
            launcher_core::PLUGINS,
            Some(Line::toned("Plugins are off, because something of theirs couldn't be opened", Tone::Warn)),
        );
    }
    server::start(claim, &engine)?;
    Ok((engine, events))
}
