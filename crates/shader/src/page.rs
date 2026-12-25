//! The page “Wallpaper”: a gallery, a preview, settings and buttons. Only what is on it; `provider` does what the user asks for there.
use crate::gallery::Entry;
use crate::header::NO_PAGE;
use crate::{Choice, Saved, photo, thumbs::Small};
use launcher_core::page::{Body, Button, Card, Field, Input, Page, Picture, Tile};
use launcher_core::{Line, Tone};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const ID: u64 = 1;
const EVERY: &str = "All monitors";
/// The shader that shows a picture of the user's.
const PHOTO: &str = "photo";

/// What a change on the page means for the rest.
#[derive(Debug, PartialEq)]
pub enum Change {
    Nothing,
    /// Of the shader: the preview is another one now.
    Look,
    Monitor,
    Moves(bool),
}

pub struct State {
    list: Vec<(Entry, Small)>,
    pictures: Vec<Option<Picture>>,
    monitors: Vec<String>,
    /// Where it goes. None: on every monitor.
    monitor: Option<String>,
    saved: Saved,
    values: BTreeMap<String, f32>,
    /// The shader the user looks at.
    at: usize,
    /// The one that was sent as selected. It stays the same, because the window takes another one for a wish to move the user there.
    sent: usize,
    /// What the user changed here, by shader.
    changed: BTreeMap<String, Choice>,
    /// Part of the names of the settings, so that after a reset they are new ones for the window and it forgets what was set before.
    round: u32,
    message: Option<(String, Tone)>,
}

/// The shader in the list that this is.
fn id(c: &Choice) -> &str {
    if c.shader.starts_with("photo:") { PHOTO } else { &c.shader }
}

impl State {
    pub fn new(list: Vec<(Entry, Small)>, monitors: Vec<String>, saved: Saved, values: BTreeMap<String, f32>) -> State {
        let mut s = State {
            pictures: vec![None; list.len()],
            list,
            monitors,
            monitor: None,
            saved,
            values,
            at: 0,
            sent: 0,
            changed: BTreeMap::new(),
            round: 0,
            message: None,
        };
        if !s.saved.monitors.is_empty() {
            s.monitor = s.monitors.iter().find(|m| s.saved.wanted(m).is_some()).cloned();
        }
        s.at = s.now().and_then(|c| s.list.iter().position(|e| e.0.id == id(c))).unwrap_or(0);
        s.new_pictures();
        s
    }

    /// Other shaders, or another theme. What the user did stays.
    pub fn new_list(&mut self, list: Vec<(Entry, Small)>) {
        let at = self.entry().map(|e| e.id.clone()).unwrap_or_default();
        self.pictures = vec![None; list.len()];
        self.list = list;
        self.at = self.list.iter().position(|e| e.0.id == at).unwrap_or(0);
        self.new_pictures();
    }

    /// True when there are new ones.
    pub fn new_pictures(&mut self) -> bool {
        let (mut new, photo) = (false, self.photo().and_then(|p| Small::of_photo(&p)));
        for ((e, small), picture) in self.list.iter().zip(&mut self.pictures).filter(|p| p.1.is_none()) {
            let small = if e.id == PHOTO { photo.as_ref() } else { Some(small) };
            *picture = small.and_then(Small::read).map(|bytes| Picture(bytes.into()));
            new |= picture.is_some();
        }
        new
    }

    /// The photo behind the tile of the same name: the one chosen here, else the one that is on.
    pub fn photo(&self) -> Option<PathBuf> {
        self.choice_of(&self.list.iter().find(|e| e.0.id == PHOTO)?.0).photo
    }

    /// What has a tile here and isn't in the gallery, as `Gallery::find` wants it: shaders from elsewhere, and the photo.
    pub fn others(&self) -> Vec<String> {
        let elsewhere = self.list.iter().map(|e| &e.0.id).filter(|id| id.contains(['/', ':'])).cloned();
        elsewhere.chain(self.photo().map(|p| format!("photo:{}", p.display()))).collect()
    }

    /// True when the page has to say something else now.
    pub fn new_monitors(&mut self, monitors: Vec<String>) -> bool {
        if self.monitors == monitors {
            return false;
        }
        self.monitor = self.monitor.take().filter(|m| monitors.contains(m));
        self.monitors = monitors;
        true
    }

    /// The wallpaper remembers something else now.
    pub fn new_saved(&mut self, saved: Saved) {
        self.saved = saved;
    }

    pub fn say(&mut self, message: Option<(String, Tone)>) {
        self.message = message.filter(|m| !m.0.is_empty());
    }

    fn entry(&self) -> Option<&Entry> {
        self.list.get(self.at).map(|e| &e.0)
    }

    pub fn select(&mut self, index: usize) {
        self.at = index.min(self.list.len().saturating_sub(1));
        self.message = None;
    }

    pub fn select_id(&mut self, id: &str) {
        if let Some(i) = self.list.iter().position(|e| e.0.id == id) {
            self.select(i);
        }
    }

    /// What is on now where the user is looking.
    fn now(&self) -> Option<&Choice> {
        match &self.monitor {
            Some(m) => self.saved.wanted(m),
            None => self.saved.all.iter().chain(self.saved.monitors.values()).find(|c| !c.off()),
        }
    }

    pub fn monitor(&self) -> Option<String> {
        self.monitor.clone()
    }

    pub fn anything_on(&self) -> bool {
        self.saved.any()
    }

    /// Whether a change of the settings is a change of the wallpaper.
    pub fn in_use(&self) -> bool {
        let Some(e) = self.entry() else { return false };
        let same = |c: &Choice| id(c) == e.id;
        match &self.monitor {
            Some(m) => self.saved.wanted(m).is_some_and(same),
            None => self.saved.all.as_ref().is_some_and(same) && self.saved.monitors.values().all(same),
        }
    }

    /// The shader the user looks at, with its settings: those made here, else those it is shown with.
    fn choice(&self) -> Choice {
        self.entry().map(|e| self.choice_of(e)).unwrap_or_default()
    }

    fn choice_of(&self, e: &Entry) -> Choice {
        let mut c = self.changed.get(&e.id).cloned().unwrap_or_else(|| {
            let saved = || self.now().into_iter().chain(&self.saved.all).chain(self.saved.monitors.values());
            saved().find(|c| id(c) == e.id).cloned().unwrap_or_default()
        });
        c.photo = photo::chosen(&c.shader, c.photo.as_deref());
        c.shader = e.id.clone();
        c
    }

    /// The same as the wallpaper wants it, or what is missing.
    pub fn wish(&self) -> Result<Choice, String> {
        let e = self.entry().ok_or("There is no shader")?;
        match self.choice() {
            Choice { photo: None, .. } if e.header.needs_photo => Err("Choose a photo first, in the settings below.".into()),
            _ if e.header.needs_page => Err(NO_PAGE.into()),
            // As the command `wallpaper` does it, so that both mean the same picture.
            Choice { photo: Some(p), params, .. } if e.id == PHOTO => {
                Ok(Choice { shader: format!("photo:{}", p.display()), params, photo: None })
            }
            c => Ok(c),
        }
    }

    pub fn reset(&mut self) {
        let Choice { shader, photo, .. } = self.choice();
        self.changed.insert(shader.clone(), Choice { shader, photo, params: BTreeMap::new() });
        self.round += 1;
        self.message = None;
    }

    pub fn change(&mut self, field: &str, value: &Value) -> Change {
        match (field, value) {
            ("monitor", Value::String(m)) => {
                self.monitor = self.monitors.iter().find(|n| *n == m).cloned();
                return Change::Monitor;
            }
            ("animate", Value::Bool(on)) => return Change::Moves(*on),
            _ => {}
        }
        // A late one may belong to the shader before.
        let mut parts = field.splitn(3, '/');
        let (round, name, param) = (parts.next(), parts.next(), parts.next());
        let mut choice = self.choice();
        if round != Some(&self.round.to_string()) || name != Some(&choice.shader) {
            return Change::Nothing;
        }
        let Some(e) = self.entry() else { return Change::Nothing };
        match (param, value) {
            (Some("photo"), Value::String(path)) => {
                choice.photo = (!path.trim().is_empty()).then(|| crate::provider::full(path));
                if e.id == PHOTO {
                    self.pictures[self.at] = None;
                }
            }
            (Some(param), value) => {
                let Some(p) = e.header.params.iter().find(|p| p.id == param) else { return Change::Nothing };
                let number = match value {
                    Value::String(name) => p.choices.iter().position(|c| c == name).map(|i| i as f32),
                    v => v.as_f64().map(|v| (v as f32).clamp(p.min, p.max)),
                };
                let Some(number) = number else { return Change::Nothing };
                choice.params.insert(p.id.clone(), number);
            }
            _ => return Change::Nothing,
        }
        self.changed.insert(choice.shader.clone(), choice);
        self.message = None;
        self.new_pictures();
        Change::Look
    }

    // ---------- cards ----------

    pub fn page(&mut self) -> Page {
        self.sent = self.at;
        let button = |id: &str, label: &str, tone| Button { id: id.into(), label: label.into(), tone };
        Page {
            id: ID,
            title: "Wallpaper".into(),
            columns: 2,
            cards: vec![self.gallery(), self.about(), self.preview(), self.settings()],
            buttons: vec![
                button("use", "Use as wallpaper", Tone::Accent),
                button("image", "Make an image", Tone::Normal),
                button("desktop", "See the desktop", Tone::Normal),
                button("reset", "Reset the settings", Tone::Normal),
                button("off", "Turn off", Tone::Normal),
            ],
            ..Page::default()
        }
    }

    pub fn gallery(&self) -> Card {
        let tiles = self.list.iter().zip(&self.pictures).map(|((e, _), picture)| Tile {
            id: e.id.clone(),
            title: e.title.clone(),
            picture: picture.clone(),
            note: self.note(e),
        });
        card("gallery", 0, "", Body::Gallery { tiles: tiles.collect(), selected: Some(self.sent) })
    }

    fn note(&self, e: &Entry) -> String {
        let shader = e.id.as_str();
        let on = |c: Option<&Choice>| c.is_some_and(|c| id(c) == shader);
        let names: Vec<&str> = self.monitors.iter().filter(|m| on(self.saved.wanted(m))).map(String::as_str).collect();
        let every = if self.monitors.is_empty() { on(self.saved.all.as_ref()) } else { names.len() == self.monitors.len() };
        if every {
            "In use".into()
        } else if names.is_empty() {
            // Without a picture its tile would look like one that failed to load.
            match shader {
                PHOTO => "Your own".into(),
                _ if e.header.needs_page => "Needs text".into(),
                _ => String::new(),
            }
        } else {
            format!("On {}", names.join(", "))
        }
    }

    pub fn about(&self) -> Card {
        let Some(e) = self.entry() else { return card("about", 1, "", Body::Text(vec![])) };
        let h = &e.header;
        let mut lines: Vec<Line> = h.description.iter().map(|d| Line::plain(d)).collect();
        let by = [h.author.as_ref().map(|a| format!("By {a}")), h.license.clone()];
        let by: Vec<String> = by.into_iter().flatten().collect();
        if !by.is_empty() {
            lines.push(Line::toned(&by.join(", "), Tone::Dim));
        }
        if let Some((text, tone)) = &self.message {
            lines.extend(text.lines().map(|l| Line::toned(l, *tone)));
        }
        card("about", 1, &e.title, Body::Text(lines))
    }

    /// `launcher-wallpaper preview` understands a photo after the name.
    pub fn preview(&self) -> Card {
        let c = self.choice();
        let source = match &c.photo {
            Some(p) if c.shader == PHOTO => format!("photo:{}", p.display()),
            Some(p) => format!("{} photo:{}", c.shader, p.display()),
            None => c.shader,
        };
        card("preview", 1, "", Body::Shader { source, params: c.params })
    }

    pub fn settings(&self) -> Card {
        let (choice, mut fields) = (self.choice(), vec![]);
        let mut field = |id: &str, label: &str, help: String, input| {
            fields.push(Field { id: id.into(), label: label.into(), help, warn: String::new(), input })
        };
        if self.monitors.len() > 1 {
            let options = std::iter::once(EVERY.to_string()).chain(self.monitors.iter().cloned()).collect();
            field("monitor", "Where", String::new(), Input::Choice { value: self.monitor.clone().unwrap_or(EVERY.into()), options });
        }
        if let Some(e) = self.entry() {
            let name = |param: &str| format!("{}/{}/{param}", self.round, e.id);
            if e.header.photo.is_some() || e.header.needs_photo {
                let path = choice.photo.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                field(&name("photo"), e.header.photo.as_deref().unwrap_or("Photo"), String::new(), Input::File(path));
            }
            for p in &e.header.params {
                let own = choice.params.get(&p.id);
                let live = p.follow.as_ref().filter(|_| own.is_none());
                let value =
                    own.copied().or_else(|| live.and_then(|(value, factor)| Some(self.values.get(value)? * factor))).unwrap_or(p.default);
                let value = value.clamp(p.min, p.max);
                let help = live.map(|(value, _)| format!("Follows “{value}” until you change it")).unwrap_or_default();
                let input = if p.choices.is_empty() {
                    Input::Slider { value, min: p.min, max: p.max, step: if p.integer { 1.0 } else { step(p.max - p.min) } }
                } else {
                    Input::Choice { value: p.choices[(value as usize).min(p.choices.len() - 1)].clone(), options: p.choices.clone() }
                };
                field(&name(&p.id), &p.label, help, input);
            }
            if self.saved.any() {
                let help =
                    if e.header.animated { format!("Up to {} pictures a second", e.header.fps.unwrap_or(30.0)) } else { String::new() };
                field("animate", "Animate", help, Input::Switch(!self.saved.still));
            }
        }
        let title = if fields.is_empty() { "" } else { "Settings" };
        card("settings", 1, title, Body::Form { fields, submit: String::new() })
    }
}

/// About a hundred steps, of a size people would choose.
fn step(range: f32) -> f32 {
    [0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5].into_iter().find(|s| range / s <= 200.0).unwrap_or(1.0)
}

fn card(id: &str, column: u8, title: &str, body: Body) -> Card {
    Card { id: id.into(), title: title.into(), column, body }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Gallery, Look};
    use launcher_core::theme::Theme;
    use serde_json::json;

    fn state(monitors: &[&str], saved: Saved) -> State {
        let (gallery, look) = (Gallery { folders: vec![] }, Look::from(&Theme::default()));
        let list = gallery.list().into_iter().map(|e| (e.clone(), Small::find(&gallery, &e.id, &look).unwrap())).collect();
        State::new(list, monitors.iter().map(|m| m.to_string()).collect(), saved, BTreeMap::new())
    }

    #[test]
    fn one_that_needs_text_behind_it_says_so() {
        let (gallery, look) = (Gallery { folders: vec![] }, Look::from(&Theme::default()));
        let small = Small::find(&gallery, "koi", &look).unwrap();
        let e = Entry { id: "old-tube".into(), title: "Old tube".into(), header: crate::agsl::header("// @text"), path: None };
        let s = State::new(vec![(e, small)], vec!["DP-1".into()], Saved::default(), BTreeMap::new());
        assert_eq!((notes(&s), s.wish()), (vec![("old-tube".into(), "Needs text".into())], Err(NO_PAGE.into())));
        // No heading over nothing.
        assert_eq!(s.settings().title, "");
    }

    fn choice(shader: &str, params: &[(&str, f32)]) -> Choice {
        Choice { shader: shader.into(), params: params.iter().map(|(k, v)| (k.to_string(), *v)).collect(), photo: None }
    }
    fn fields(s: &State) -> Vec<(String, Input)> {
        let Body::Form { fields, .. } = s.settings().body else { panic!() };
        fields.into_iter().map(|f| (f.id, f.input)).collect()
    }
    fn notes(s: &State) -> Vec<(String, String)> {
        let Body::Gallery { tiles, .. } = s.gallery().body else { panic!() };
        tiles.into_iter().filter(|t| !t.note.is_empty() && t.note != "Your own").map(|t| (t.id, t.note)).collect()
    }

    #[test]
    fn opens_at_the_wallpaper_and_changes_it_only_where_it_is() {
        let mut s = state(&["eDP-1"], Saved { all: Some(choice("koi", &[("speed", 0.5)])), ..Saved::default() });
        assert_eq!((s.entry().unwrap().id.as_str(), s.in_use(), notes(&s)), ("koi", true, vec![("koi".into(), "In use".into())]));
        assert!(fields(&s).iter().any(|f| f.0 == "0/koi/speed" && matches!(f.1, Input::Slider { value: 0.5, .. })), "{:?}", fields(&s));
        assert_eq!(s.change("0/koi/speed", &json!(0.75)), Change::Look);
        assert_eq!(s.wish().unwrap(), choice("koi", &[("speed", 0.75)]));
        // Another shader starts with its own settings, and a late change of the one before does nothing.
        s.select_id("pond");
        assert_eq!((s.change("0/koi/speed", &json!(0.1)), s.in_use(), s.wish().unwrap()), (Change::Nothing, false, choice("pond", &[])));
        s.select_id("koi");
        assert_eq!(s.wish().unwrap().params["speed"], 0.75);
        s.reset();
        assert_eq!(s.wish().unwrap(), choice("koi", &[]));
        assert!(fields(&s).iter().any(|f| f.0 == "1/koi/speed"));
    }

    #[test]
    fn broken_values_change_nothing() {
        let mut s = state(&[], Saved::default());
        s.select_id("koi");
        for (field, value) in [
            ("0/koi/nope", json!(1)),
            ("0/koi/speed", json!("fast")),
            ("0/koi/speed", json!(null)),
            ("", json!(1)),
            ("0/koi", json!(1)),
            ("monitor", json!(5)),
        ] {
            assert_eq!(s.change(field, &value), Change::Nothing, "{field} {value}");
        }
        s.change("0/koi/speed", &json!(1e9));
        let max = s.entry().unwrap().header.params.iter().find(|p| p.id == "speed").unwrap().max;
        assert_eq!(s.wish().unwrap().params["speed"], max);
        s.select(1000);
        assert_eq!(s.at, s.list.len() - 1);
        assert!(!state(&[], Saved::default()).page().cards.is_empty());
        State::new(vec![], vec![], Saved::default(), BTreeMap::new()).page();
    }

    #[test]
    fn a_photo_is_the_same_as_with_the_command() {
        let mut s = state(&[], Saved { all: Some(choice("photo:/x/sky.jpg", &[])), ..Saved::default() });
        assert_eq!((s.entry().unwrap().id.as_str(), s.in_use()), ("photo", true));
        assert_eq!(s.wish().unwrap(), choice("photo:/x/sky.jpg", &[]));
        assert!(matches!(s.preview().body, Body::Shader { source, .. } if source == "photo:/x/sky.jpg"));
        assert_eq!(s.change("0/photo/photo", &json!("")), Change::Look);
        assert!(s.wish().unwrap_err().contains("photo first"));
        s.select_id("rain");
        s.change("0/rain/photo", &json!("/x/a b.png"));
        assert_eq!(s.wish().unwrap().photo, Some("/x/a b.png".into()));
        assert!(matches!(s.preview().body, Body::Shader { source, .. } if source == "rain photo:/x/a b.png"));
    }

    #[test]
    fn every_tile_has_its_picture_at_once() {
        let mut s = state(&[], Saved::default());
        let tiles = |s: &State| {
            let Body::Gallery { tiles, .. } = s.gallery().body else { panic!() };
            tiles
        };
        let empty: Vec<_> = tiles(&s).into_iter().filter(|t| t.picture.is_none()).map(|t| (t.id, t.note)).collect();
        assert_eq!(empty, [("photo".into(), "Your own".into())]);
        assert!(s.others().is_empty() && !s.new_pictures());
        // Its tile shows the photo, as soon as somebody has made it small.
        let photo = std::env::temp_dir().join(format!("tile-{}.jpg", std::process::id()));
        std::fs::write(&photo, "a photo").unwrap();
        s.select_id("photo");
        assert_eq!(s.change("0/photo/photo", &json!(photo.to_str().unwrap())), Change::Look);
        assert_eq!(s.others(), [format!("photo:{}", photo.display())]);
        std::fs::remove_file(photo).unwrap();
        // A photo in another shader isn't one of its own.
        s.select_id("rain");
        s.change("0/rain/photo", &json!("/x/b.png"));
        assert_eq!(s.others().len(), 1);
        assert!(tiles(&s).iter().all(|t| t.picture.is_some() || t.id == "photo"));
    }

    #[test]
    fn each_monitor_can_have_its_own() {
        let mut s = state(
            &["A", "B"],
            Saved { all: Some(choice("koi", &[])), monitors: [("B".into(), choice("pond", &[]))].into(), ..Saved::default() },
        );
        assert_eq!(notes(&s), [("koi".into(), "On A".into()), ("pond".into(), "On B".into())]);
        assert_eq!((s.monitor(), s.entry().unwrap().id.as_str(), s.in_use()), (Some("A".into()), "koi", true));
        assert_eq!(s.change("monitor", &json!(EVERY)), Change::Monitor);
        assert_eq!((s.monitor(), s.in_use()), (None, false));
        assert!(s.new_monitors(vec!["B".into()]) && !s.new_monitors(vec!["B".into()]));
        assert!(!fields(&s).iter().any(|f| f.0 == "monitor"), "one monitor needs no choice");
    }
}
