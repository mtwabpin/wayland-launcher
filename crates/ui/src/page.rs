//! A plugin's page, which takes the place of the prompt and the log until it is closed. state.rs knows what is on it and what the keys do,
//! view.rs draws it, and here is what connects them with the window and the engine.
mod chart;
mod fit;
mod form;
mod graphic;
mod picture;
mod shader;
mod state;
mod view;

use crate::panel::Panel;
use ashpd::desktop::file_chooser::{FileChooserProxy, SelectedFiles};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::{prelude::*, *};
use launcher_core::Event;
use launcher_core::page::{Input, PageEvent};
use picture::Pictures;
use shader::Shaders;
use state::{Did, Name, State, Stop};
use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc, time::Duration};

/// Text is reported to the plugin when nothing was typed for this long.
const PAUSE: Duration = Duration::from_millis(300);

pub struct Open {
    state: State,
    /// Has the keyboard when no text field has it.
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Lists and tables that are long enough to scroll by themselves, by the id of their card.
    lists: HashMap<String, UniformListScrollHandle>,
    texts: HashMap<Name, Text>,
    /// Text the plugin doesn't know yet.
    unsent: HashMap<Name, Task<()>>,
    pictures: Pictures,
    shaders: Shaders,
    /// Bring what has the focus into view with the next frame.
    reveal: Rc<Cell<bool>>,
    /// The slider or chart that follows the pointer.
    drag: Option<Stop>,
}

/// A text field of the Kit. It belongs to one window, so there are new ones each time the launcher is shown.
struct Text {
    input: Field,
    _events: Subscription,
}
enum Field {
    One(Entity<InputState>),
    Many(Entity<TextareaState>),
}

/// The same for both kinds.
macro_rules! each {
    ($field:expr, $input:ident => $act:expr) => {
        match $field {
            Field::One($input) => $act,
            Field::Many($input) => $act,
        }
    };
}
impl Field {
    fn value(&self, cx: &App) -> SharedString {
        each!(self, i => i.read(cx).value())
    }
    fn composing(&self, cx: &App) -> bool {
        each!(self, i => i.read(cx).is_composing())
    }
    fn set(&self, text: String, window: &mut Window, cx: &mut App) {
        each!(self, i => i.update(cx, |i, cx| i.set_value(text, window, cx)))
    }
    fn insert(&self, text: String, window: &mut Window, cx: &mut App) {
        each!(self, i => i.update(cx, |i, cx| i.insert(text, window, cx)))
    }
    fn focus(&self, window: &mut Window, cx: &mut App) {
        each!(self, i => i.update(cx, |i, cx| i.focus(window, cx)))
    }
}

impl Open {
    fn is(&self, provider: &str, page: u64) -> bool {
        self.state.page.provider == provider && self.state.page.id == page
    }
    /// The text field with the focus.
    fn text(&self) -> Option<&Text> {
        self.texts.get(&self.state.name(self.state.focus?)?)
    }
}

impl Panel {
    /// `Event::Page`, `Event::Card` and `Event::ClosePage`.
    pub fn page_changed(&mut self, event: Event, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let before = self.page_place();
        match event {
            Event::Page(page) => {
                let page = Arc::unwrap_or_clone(page);
                match &mut self.page {
                    Some(open) if open.is(&page.provider, page.id) => open.state.replace(page),
                    _ => {
                        self.page_end(true, cx);
                        self.page = Some(Open {
                            state: State::new(page),
                            focus: cx.focus_handle(),
                            scroll: ScrollHandle::new(),
                            lists: HashMap::new(),
                            texts: HashMap::new(),
                            unsent: HashMap::new(),
                            pictures: Pictures::default(),
                            shaders: Shaders::default(),
                            reveal: Rc::default(),
                            drag: None,
                        });
                    }
                }
            }
            Event::Card { provider, page, card } => match &mut self.page {
                Some(open) if open.is(&provider, page) => open.state.card(card),
                _ => return,
            },
            Event::ClosePage { provider, page } => match &self.page {
                Some(open) if open.is(&provider, page) => return self.page_close(false, window, cx),
                _ => return,
            },
            _ => return,
        }
        self.page_pictures(cx);
        if let Some(window) = window {
            self.page_sync(window, cx);
        }
        // News from a plugin may come every second. It must not take back what the user has scrolled.
        if self.page_place() != before {
            self.page_reveal();
        }
    }

    /// The page and what has the focus on it.
    fn page_place(&self) -> Option<(String, u64, Option<Stop>)> {
        let state = &self.page.as_ref()?.state;
        Some((state.page.provider.clone(), state.page.id, state.focus))
    }

    /// Scroll to what has the focus.
    fn page_reveal(&self) {
        let Some(open) = &self.page else { return };
        if let Some((card, at)) = open.state.focus.and_then(|s| open.state.position(s))
            && let Some(list) = open.lists.get(&card)
        {
            list.scroll_to_item(at, ScrollStrategy::Nearest);
        }
        open.reveal.set(true);
    }

    /// In a new window: make its text fields, and give the page the keyboard.
    pub fn page_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.page {
            open.texts.clear();
            open.drag = None;
            open.state.reopened();
            self.page_sync(window, cx);
            self.page_reveal();
        }
    }

    /// True when the key was used. All others go to the text field with the focus.
    pub fn page_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = &mut self.page else { return false };
        let (m, letter) = (key.modifiers, key.key.chars().count() == 1);
        if m.alt || m.function || (m.platform && !letter) || open.text().is_some_and(|t| t.input.composing(cx)) {
            return false;
        }
        let did = open.state.key(m.control, m.shift, &key.key);
        // The key that opens the launcher may still be held. We have no shortcuts with it, so a letter is a letter.
        if did == Did::Pass
            && m.platform
            && !m.control
            && let Some(text) = open.text()
        {
            let typed = if m.shift { key.key.to_uppercase() } else { key.key.clone() };
            text.input.insert(key.key_char.clone().unwrap_or(typed), window, cx);
            return true;
        }
        self.page_did(did, window, cx)
    }

    /// Something on the page was clicked.
    fn page_click(&mut self, stop: Stop, act: impl FnOnce(&mut State) -> Did, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.page.as_mut().filter(|o| !o.state.guarded()) {
            open.state.focus = Some(stop);
            let did = act(&mut open.state);
            self.page_did(did, window, cx);
        }
    }

    fn page_did(&mut self, did: Did, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match did {
            Did::Pass => return false,
            Did::Nothing => {}
            Did::Send(event) => self.page_tell(event),
            Did::Close => {
                self.page_close(true, Some(window), cx);
                return true;
            }
            Did::Scroll(by) => {
                if let Some(open) = &self.page {
                    let to = open.scroll.offset().y - open.scroll.bounds().size.height * by;
                    open.scroll.set_offset(point(px(0.), to.clamp(-open.scroll.max_offset().y.abs(), px(0.))));
                }
                cx.notify();
                return true;
            }
            Did::Pick(card, field) => self.page_pick(card, field, cx),
        }
        self.page_sync(window, cx);
        self.page_reveal();
        true
    }

    /// The plugin gets what was typed before it gets anything else.
    fn page_tell(&mut self, event: PageEvent) {
        let Some(open) = &mut self.page else { return };
        let mut typed: Vec<Name> = open.unsent.drain().map(|(name, _)| name).collect();
        typed.sort();
        for name in typed {
            if let Some(Stop::Field(card, field)) = open.state.find(&name)
                && let Did::Send(change) = open.state.change(card, field)
            {
                self.engine.page_event(&open.state.page, change);
            }
        }
        self.engine.page_event(&open.state.page, event);
    }

    /// Back to the prompt.
    fn page_close(&mut self, tell: bool, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.page_end(tell, cx);
        if let Some(window) = window {
            self.fill("", window, cx);
        }
        cx.notify();
    }
    pub fn page_end(&mut self, tell: bool, cx: &mut Context<Self>) {
        if tell {
            self.page_tell(PageEvent::Closed);
        }
        if let Some(open) = self.page.take() {
            open.pictures.drop(cx);
            open.shaders.drop(cx);
        }
    }

    /// Make the window agree with the state: text fields, their text, the focus.
    fn page_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.page else { return };
        let stops: Vec<(Name, Stop)> = open.state.texts().into_iter().filter_map(|s| Some((open.state.name(s)?, s))).collect();
        open.texts.retain(|name, _| stops.iter().any(|(n, _)| n == name));
        for (name, stop) in stops {
            let (text, many) = (open.state.text(stop), open.state.typing(stop) == Some(true));
            match open.texts.get(&name).filter(|t| matches!(t.input, Field::Many(_)) == many) {
                Some(t) if t.input.value(cx) == text => {}
                Some(t) => t.input.set(text, window, cx),
                None => {
                    let made = make(name.clone(), text, open.state.placeholder(stop), many, window, cx);
                    open.texts.insert(name, made);
                }
            }
        }
        match open.text() {
            Some(t) => t.input.focus(window, cx),
            None => open.focus.focus(window, cx),
        }
        self.page_left(cx);
    }

    /// Text of a field that no longer has the focus doesn't have to wait.
    fn page_left(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.page else { return };
        let here = open.state.focus.and_then(|s| open.state.name(s));
        let left: Vec<Name> = open.unsent.keys().filter(|n| Some(*n) != here.as_ref()).cloned().collect();
        left.iter().for_each(|name| self.page_text_done(name));
        cx.notify();
    }

    fn page_typed(&mut self, name: &Name, text: &str, cx: &mut Context<Self>) {
        let Some(open) = &mut self.page else { return };
        let Some(stop) = open.state.find(name) else { return };
        if open.state.typed(stop, text) {
            let own = name.clone();
            let wait = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let _ = this.update(cx, |this, _| this.page_text_done(&own));
            });
            open.unsent.insert(name.clone(), wait);
        }
        cx.notify();
    }
    fn page_text_done(&mut self, name: &Name) {
        let Some(open) = &mut self.page else { return };
        // Kept until the end, because this can run inside of it.
        let Some(_wait) = open.unsent.remove(name) else { return };
        if let Some(Stop::Field(card, field)) = open.state.find(name)
            && let Did::Send(event) = open.state.change(card, field)
        {
            self.engine.page_event(&open.state.page, event);
        }
    }

    /// Ask for a file or folder. The launcher lies above every window and holds the keyboard, so it hides until there is an answer.
    fn page_pick(&mut self, card: usize, field: usize, cx: &mut Context<Self>) {
        let Some(open) = &self.page else { return };
        let Some(name) = open.state.name(Stop::Field(card, field)) else { return };
        let folder = open.state.field(card, field).is_some_and(|f| matches!(f.input, Input::Folder(_)));
        let id = (open.state.page.provider.clone(), open.state.page.id);
        let engine = self.engine.clone();
        let answer = cx.background_executor().spawn(async move { choose(folder, || engine.send(Event::Hide)).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                let Some(open) = this.page.as_mut().filter(|o| o.is(&id.0, id.1)) else { return };
                let Some(stop) = open.state.find(&name) else { return };
                match answer {
                    Ok(Some(path)) => {
                        this.page_typed(&name, &path, cx);
                        this.page_text_done(&name);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        launcher_core::complain(format!("no dialog for files: {e}"));
                        open.state.warn(stop, "Type the path here. No program that shows files has answered.");
                        open.reveal.set(true);
                    }
                }
                this.engine.send(Event::Show { token: None, text: None });
                cx.notify();
            });
        })
        .detach();
    }
}

/// GPUI's own way makes our window the parent of the dialog. Only a normal window may be one, and for ours the compositor ends the connection.
async fn choose(folder: bool, hide: impl FnOnce()) -> Result<Option<String>, ashpd::Error> {
    // Without a program that shows dialogs, this is what fails.
    FileChooserProxy::new().await?.get_property::<u32>("version").await?;
    hide();
    let title = if folder { "Choose a folder" } else { "Choose a file" };
    let request = SelectedFiles::open_file().title(title).directory(folder).multiple(false).send().await?;
    Ok(request.response().ok().and_then(|files| path(files.uris().first()?.as_str())))
}

/// The path in the address of a file.
fn path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = rest[rest.find('/')?..].bytes();
    let mut out = vec![];
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'%' => u8::from_str_radix(str::from_utf8(&[bytes.next()?, bytes.next()?]).ok()?, 16).ok()?,
            other => other,
        });
    }
    String::from_utf8(out).ok()
}

fn make(name: Name, text: String, hint: String, many: bool, window: &mut Window, cx: &mut Context<Panel>) -> Text {
    // What the user does in the field itself: typing, or a click that brings the focus.
    fn heard(this: &mut Panel, name: &Name, event: &InputEvent, text: SharedString, cx: &mut Context<Panel>) {
        match event {
            InputEvent::Change => this.page_typed(name, &text, cx),
            InputEvent::Focus => {
                if let Some(open) = &mut this.page {
                    open.state.focus = open.state.find(name).or(open.state.focus);
                    this.page_left(cx);
                }
            }
            _ => {}
        }
    }
    let end = text.len();
    if many {
        let input = cx.new(|cx| TextareaState::new(window, cx).placeholder(hint).default_value(text));
        input.update(cx, |i, cx| i.set_selected_range(end..end, cx));
        let events = cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
            let text = input.read(cx).value();
            heard(this, &name, event, text, cx);
        });
        Text { input: Field::Many(input), _events: events }
    } else {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text));
        input.update(cx, |i, cx| i.set_selected_range(end..end, cx));
        let events = cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
            let text = input.read(cx).value();
            heard(this, &name, event, text, cx);
        });
        Text { input: Field::One(input), _events: events }
    }
}

#[cfg(test)]
mod tests {
    use super::path;

    #[test]
    fn addresses_of_files() {
        assert_eq!(path("file:///home/a%20b/%C3%A4.png").as_deref(), Some("/home/a b/ä.png"));
        assert_eq!(path("file://host/tmp/x").as_deref(), Some("/tmp/x"));
        for bad in ["https://example.org/x", "file://", "file:///x%2", "file:///x%zz", "file:///%ff"] {
            assert_eq!(path(bad), None, "{bad}");
        }
    }
}
