//! The page of the wallpaper while it is open: what happens when the user chooses, moves a slider or presses a button. How the page looks
//! is in `page.rs`. The commands, and what starts the wallpaper process, are in `provider.rs`.
use super::{ID, Monitor, Shared};
use crate::page::{self, Change};
use crate::{Choice, Look};
use launcher_core::ipc::Wallpaper;
use launcher_core::page::Card;
use launcher_core::{Event, Page, PageEvent, Tone};
use std::collections::BTreeMap;
use std::sync::Arc;

impl Shared {
    pub(super) fn open_page(self: &Arc<Shared>, press: u64) -> Result<(), String> {
        let engine = self.engine().ok_or("The launcher is about to end")?;
        let config = engine.config();
        self.read_shaders(&config);
        let names = |monitors: &[Monitor]| monitors.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        let (saved, monitors, values) = (self.saved(), names(&self.monitors.lock().unwrap()), self.known());
        let mut state = page::State::new(self.shaders(&saved, &Look::from(&config.theme)), monitors, saved, values);
        let mut page = self.page.lock().unwrap();
        engine.page(ID, Page { press, ..state.page() });
        *page = Some(state);
        drop(page);
        self.clone().picture();
        let monitors = names(&self.look_at_monitors());
        self.update(|p| if p.new_monitors(monitors) { vec![p.gallery(), p.settings()] } else { vec![] });
        Ok(())
    }

    /// Changes the page, if it is open, and sends the cards that are different now.
    pub(super) fn update(&self, change: impl FnOnce(&mut page::State) -> Vec<Card>) {
        let mut page = self.page.lock().unwrap();
        if let (Some(state), Some(engine)) = (page.as_mut(), self.engine()) {
            change(state).into_iter().for_each(|c| engine.card(ID, page::ID, c));
        }
    }

    /// Runs on a thread of the engine, one event after the other.
    pub(super) fn page_event(self: &Arc<Shared>, event: PageEvent) {
        let all = |p: &page::State| vec![p.about(), p.preview(), p.settings()];
        match event {
            PageEvent::Closed => *self.page.lock().unwrap() = None,
            PageEvent::Select { index, .. } => self.update(|p| {
                p.select(index);
                all(p)
            }),
            PageEvent::Row { row, .. } => {
                self.update(|p| {
                    p.select_id(&row);
                    all(p)
                });
                self.wish(true);
            }
            PageEvent::Change { field, value, .. } => {
                let (mut change, mut new_photo) = (Change::Nothing, false);
                self.update(|p| {
                    let before = p.photo();
                    change = p.change(&field, &value);
                    new_photo = p.photo() != before;
                    let look = matches!(change, Change::Look | Change::Follow).then(|| p.preview());
                    let settings = matches!(change, Change::Settings | Change::Follow).then(|| p.settings());
                    look.into_iter().chain(settings).chain(new_photo.then(|| p.gallery())).collect()
                });
                if new_photo {
                    self.clone().picture();
                }
                match change {
                    Change::Look | Change::Follow => self.wish(false),
                    Change::Moves(true) => self.still(false),
                    Change::Moves(false) => self.still(true),
                    Change::Monitor | Change::Settings | Change::Nothing => {}
                }
            }
            PageEvent::Button(button) => match button.as_str() {
                "use" => self.wish(true),
                "off" => self.wish_off(),
                "reset" => {
                    self.update(|p| {
                        p.reset();
                        all(p)
                    });
                    self.wish(false);
                }
                "desktop" => drop(self.engine().map(|e| e.send(Event::Hide))),
                "image" => self.image(),
                _ => {}
            },
            _ => {}
        }
    }

    fn say_on_page(&self, text: &str, tone: Tone) {
        self.update(|p| {
            p.say(Some((text.into(), tone)));
            vec![p.about()]
        });
    }

    /// Shows what is chosen on the page. Without `new` only if it is the wallpaper already, and has other settings now.
    fn wish(self: &Arc<Shared>, new: bool) {
        let mut wish = None;
        self.update(|p| {
            if !new && !p.in_use() {
                return vec![];
            }
            match p.wish() {
                Ok(choice) => wish = Some((p.monitor(), choice)),
                Err(e) => p.say(Some((e, Tone::Warn))),
            }
            match (&wish, new) {
                (Some(_), false) => return vec![],
                (Some(_), true) => p.say(Some(("One moment…".into(), Tone::Dim))),
                (None, _) => {}
            }
            vec![p.about()]
        });
        if let Some((monitor, choice)) = wish {
            self.put(monitor, choice);
        }
    }

    fn wish_off(self: &Arc<Shared>) {
        let mut monitor = None;
        self.update(|p| {
            monitor = p.anything_on().then(|| p.monitor());
            vec![]
        });
        match monitor {
            Some(monitor) => self.put(monitor, Choice { shader: "off".into(), ..Choice::default() }),
            None => self.say_on_page("There is no wallpaper to turn off.", Tone::Dim),
        }
    }

    /// A slider wants more than there is time for, so only the newest wish for a monitor counts.
    fn put(self: &Arc<Shared>, monitor: Option<String>, choice: Choice) {
        let mut wishes = self.wishes.lock().unwrap();
        if monitor.is_none() {
            wishes.next.clear();
        }
        wishes.next.insert(monitor, choice);
        if std::mem::replace(&mut wishes.busy, true) {
            return;
        }
        drop(wishes);
        let shared = self.clone();
        let work = move || {
            loop {
                let mut wishes = shared.wishes.lock().unwrap();
                let Some((output, choice)) = wishes.next.pop_first() else {
                    wishes.busy = false;
                    return;
                };
                drop(wishes);
                let message = match shared.show(&choice.message(output)) {
                    Ok(problems) => (problems, Tone::Warn),
                    Err(e) => (e, Tone::Error),
                };
                let saved = shared.saved();
                shared.update(|p| {
                    let switch = p.anything_on() != saved.any();
                    p.new_saved(saved);
                    p.say(Some(message));
                    let mut cards = vec![p.gallery(), p.about()];
                    cards.extend(switch.then(|| p.settings()));
                    cards
                });
            }
        };
        if std::thread::Builder::new().name("wallpaper-page".into()).spawn(work).is_err() {
            self.wishes.lock().unwrap().busy = false;
        }
    }

    fn still(&self, still: bool) {
        let why = "user".into();
        self.say(&if still { Wallpaper::Pause { why } } else { Wallpaper::Resume { why } });
        let saved = self.saved();
        self.update(|p| {
            p.new_saved(saved);
            vec![]
        });
    }

    /// The image comes into the log, so the page makes room for that.
    fn image(&self) {
        let (mut wish, mut numbers) = (None, BTreeMap::new());
        self.update(|p| {
            wish = p.wish().map_err(|e| p.say(Some((e, Tone::Warn)))).ok();
            numbers = p.changed_numbers();
            vec![p.about()]
        });
        let (Some(choice), Some(engine)) = (wish, self.engine()) else { return };
        let quoted = |text: String| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
        let mut line = format!("shader export {}", if choice.shader.contains(['/', ' ']) { quoted(choice.shader) } else { choice.shader });
        // What follows a value is in the image as it is now.
        numbers.iter().for_each(|(k, v)| line += &format!(" {k}={v}"));
        line.extend(choice.photo.map(|p| format!(" --photo {}", quoted(p.to_string_lossy().into_owned()))));
        *self.page.lock().unwrap() = None;
        engine.close_page(ID, page::ID);
        engine.submit(&line);
    }
}
