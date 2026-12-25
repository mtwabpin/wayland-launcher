//! The panel: prompt, results, the log and key hints. One for the whole life of the program; its window comes and goes.
use crate::examples::{self, Did};
use crate::icons::{APPS, Icons, Picture, Room};
use crate::keys::{Found, Keys};
use crate::log::{Log, items};
use crate::look::{Look, MONO, SANS, icon};
use crate::menu::Menu;
use crate::wayland::{Shape, Wayland};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::layer_shell::{KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::{prelude::*, *};
use launcher_core::{Action, Activation, Choice, Engine, EntryId, Event, Icon, Item, Kind, NAME, Source, State};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::{
    cell::RefCell,
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const WIDTH: f32 = 840.;
const HEIGHT: f32 = 620.;
pub(crate) const RADIUS: f32 = 16.;
/// Room around the panel for its shadow.
const EDGE: f32 = 64.;
/// The least distance to the edge of the screen.
const MARGIN: f32 = 20.;
pub(crate) const ROW: f32 = 46.;
/// A key that is about the results waits for them this long.
const LONGEST: Duration = Duration::from_millis(500);
/// Nobody reads a new row in less time. A key or a click that comes sooner was meant for something else.
const READ: Duration = Duration::from_millis(250);
/// How many entries of the log are read at once.
const PAGE: usize = 60;

pub struct Panel {
    pub engine: Arc<Engine>,
    keyboard: KeyboardInteractivity,
    pub wayland: Option<Arc<Wayland>>,
    pub icons: Icons,
    /// Whether the window should be there. It opens with a delay, and may be wanted no more by then.
    wanted: Arc<AtomicBool>,
    keys: Option<Keys>,
    finds: async_channel::Receiver<Found>,
    /// Keys from before the window was there.
    early: Vec<Keystroke>,
    opening: bool,
    /// The count of `Keys::grabs` when it opened.
    grab: u32,
    window: Option<Open>,

    pub text: String,
    /// The newest search, and the one the results belong to.
    search: u64,
    answered: u64,
    /// All quick providers have answered, or have had their time. Until then the first result may still change.
    whole: bool,
    items: Vec<Item>,
    /// The highlighted result. None when there is only a search of the web, which nobody asked for yet.
    selected: Option<usize>,
    /// The user has chosen it, so it stays when more results come.
    picked: bool,
    /// The key at hand was typed before its results could be seen.
    blind: bool,
    /// Since when the rows that ask for care have been on the screen, by their places in the results of this search.
    drawn: (u64, Vec<(usize, Instant)>),
    /// Since when a text that the launcher itself put into the prompt is there.
    filled: Option<Instant>,
    /// Enter, or another key that needs the results, was pressed before they were there. It waits, and so does what was typed after it.
    waiting: Vec<Keystroke>,
    /// Something was activated, and neither has the window hidden nor an answer come. A second Enter must not start it twice.
    pub sent: bool,
    /// Empties the prompt after that, if the window is still there and nothing new is in it.
    emptying: Option<Task<()>>,
    /// Most used apps, shown while the prompt is empty, and the one chosen with Tab.
    pub pins: Vec<Item>,
    pub pin: Option<usize>,
    /// Typed lines, newest first, and the one the Up key has brought back.
    history: Vec<String>,
    recalled: Option<usize>,
    pub log: Log,
    /// The entry of the log that the keys are about, and perhaps one of the items in it.
    pub entry: Option<(EntryId, Option<usize>)>,
    /// The chosen one of the examples that an empty log shows.
    pub example: Option<usize>,
    /// The last one that was copied, to say so.
    pub copied: Option<EntryId>,
    pub menu: Option<Menu>,
    /// A plugin's page, which takes the place of the prompt and the log. Hiding the window keeps it.
    pub page: Option<crate::page::Open>,
    /// Another one, which came while the user was busy with the first.
    pub behind: Option<crate::page::Open>,
    loading: bool,
}

struct Open {
    handle: AnyWindowHandle,
    input: Entity<InputState>,
    shape: Option<Rc<RefCell<Shape>>>,
    results: UniformListScrollHandle,
    size: Size<Pixels>,
    had_focus: bool,
    /// The window has the keyboard, and all keys from before.
    settled: bool,
    /// Where the pointer was last seen.
    pointer: Option<Point<Pixels>>,
    /// It has moved since the last key. One that only lies there marks nothing, whatever comes to lie below it.
    pointing: bool,
    _subscriptions: Vec<Subscription>,
}

/// Everything the engine reports. With the window, when there is one.
pub fn event(panel: &Entity<Panel>, event: Event, cx: &mut App) {
    match event {
        Event::Show { text, .. } => {
            if text.is_some() && panel.read(cx).awake() {
                panel.update(cx, |p, cx| p.page_close(true, None, cx)); // It is for the prompt.
            }
            return show(panel, text, cx);
        }
        Event::Notify { .. } | Event::Open { .. } => return launcher_assembly::outside(&event),
        _ => {}
    }
    let handle = panel.read(cx).window.as_ref().map(|w| w.handle);
    match handle {
        Some(handle) => {
            let _ = handle.update(cx, |_, window, cx| panel.update(cx, |p, cx| p.event(event, Some(window), cx)));
        }
        None => panel.update(cx, |p, cx| p.event(event, None, cx)),
    }
}

/// A key from the time before the window had the keyboard, or a click beside it.
pub fn found(panel: &Entity<Panel>, found: Found, cx: &mut App) {
    if let Found::StillThere = found {
        return panel.read(cx).keys.iter().for_each(Keys::answer);
    }
    let handle = panel.read(cx).window.as_ref().map(|w| w.handle);
    match (handle, found) {
        (_, Found::StillThere) => {}
        (None, Found::Key(key)) => panel.update(cx, |p, _| p.early.push(key)),
        (None, Found::Outside) => panel.update(cx, |p, cx| p.hide(None, cx)),
        (Some(handle), found) => {
            let _ = handle.update(cx, |_, window, cx| {
                panel.update(cx, |p, cx| match found {
                    Found::Key(key) => p.caught(&key, window, cx),
                    Found::Outside => p.hide(Some(window), cx),
                    Found::StillThere => {}
                })
            });
        }
    }
}

pub fn show(panel: &Entity<Panel>, text: Option<String>, cx: &mut App) {
    let text = text.or(renew(panel, cx));
    let (opening, handle, keyboard) = panel.update(cx, |p, _| {
        let opening = p.opening || p.window.is_some();
        p.opening = true;
        if !opening {
            p.grab = p.keys.as_ref().map_or(0, Keys::grabs);
        }
        (opening, p.window.as_ref().map(|w| w.handle), p.keyboard)
    });
    if opening {
        panel.update(cx, |p, _| p.opening = p.window.is_none());
        if let (Some(handle), Some(text)) = (handle, text) {
            let _ = handle.update(cx, |_, window, cx| panel.update(cx, |p, cx| p.refill(&text, window, cx)));
        }
        return;
    }
    // On the smallest monitor, because the compositor decides where the window goes.
    let mut screens: Vec<_> = panel.read(cx).keys.iter().flat_map(|k| k.screens()).map(|(w, h)| size(px(w as f32), px(h as f32))).collect();
    if screens.is_empty() {
        // Too small when the scale isn't a whole number, because GPUI rounds it up.
        screens = cx.displays().iter().map(|d| d.bounds().size).filter(|s| s.height > px(0.)).collect();
    }
    let fit = |most: f32, side: fn(&Size<Pixels>) -> Pixels| {
        let least = screens.iter().map(|s| f32::from(side(s)) - 2. * MARGIN).fold(most, f32::min);
        px(least.max(200.).floor())
    };
    let panel_size = size(fit(WIDTH, |s| s.width), fit(HEIGHT, |s| s.height));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(0.), px(0.)),
            size: size(panel_size.width + px(2. * EDGE), panel_size.height + px(2. * EDGE)),
        })),
        titlebar: None,
        is_resizable: false,
        inactive_frame_interval: None,
        window_background: WindowBackgroundAppearance::Transparent,
        // The window always has the largest size the panel may get, and no edge, so that the compositor centers it. The panel grows
        // inside without a word to the compositor, and its top stays where it is.
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: NAME.into(),
            layer: Layer::Overlay,
            exclusive_zone: Some(px(-1.)),
            keyboard_interactivity: keyboard,
            ..Default::default()
        }),
        ..Default::default()
    };
    let view = panel.clone();
    crate::trace("opening");
    let task = cx.open_window(options, move |window, cx| {
        view.update(cx, |p, cx| p.opened(panel_size, text, window, cx));
        view
    });
    let panel = panel.clone();
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let handle = panel.update(cx, |p, _| {
                p.opening = false;
                if let Err(e) = &result {
                    launcher_core::complain(format!("can't open the window: {e:#}"));
                    p.window = None;
                    p.unwanted();
                }
                p.window.as_ref().map(|w| w.handle).filter(|_| !p.wanted.load(Relaxed))
            });
            if let Some(handle) = handle {
                let _ = handle.update(cx, |_, window, cx| panel.update(cx, |p, cx| p.hide(Some(window), cx)));
            }
            if let Some(text) = renew(&panel, cx) {
                show(&panel, Some(text), cx);
            }
        });
    })
    .detach();
}

/// Closes a window that was hidden and shown again before it was there: it lies below the new surface of `keys`. Its text goes to the next one.
fn renew(panel: &Entity<Panel>, cx: &mut App) -> Option<String> {
    let p = panel.read(cx);
    let (handle, text) = (p.window.as_ref()?.handle, p.text.clone());
    if p.keys.as_ref()?.grabs() == p.grab {
        return None;
    }
    let _ = handle.update(cx, |_, window, cx| panel.update(cx, |p, cx| p.close(Some(window), cx)));
    Some(text)
}

/// The first window of a program loads the graphics driver, the fonts and the shaders, which can take seconds. So this one, a pixel
/// without color below everything else, comes and goes at the start, and the first real one is as quick as the others.
pub fn warm_up(keys: Option<Keys>, cx: &mut App) {
    struct Warm;
    impl Render for Warm {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let text = |font, weight| div().font_family(font).font_weight(weight).child("App ›");
            let weights = [FontWeight::NORMAL, FontWeight::MEDIUM, FontWeight::SEMIBOLD];
            div().size_full().opacity(0.).children(weights.map(|w| text(SANS, w))).children(weights.map(|w| text(MONO, w)))
        }
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: size(px(1.), px(1.)) })),
        titlebar: None,
        focus: false,
        window_background: WindowBackgroundAppearance::Transparent,
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: format!("{NAME}-start"),
            layer: Layer::Background,
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    crate::trace("warming up");
    cx.open_window(options, move |window, cx| {
        window.on_next_frame(move |window, _| {
            crate::trace("warm");
            keys.iter().for_each(Keys::warm);
            window.remove_window();
        });
        cx.new(|_| Warm)
    })
    .detach();
}

impl Panel {
    pub fn new(
        engine: Arc<Engine>,
        keyboard: KeyboardInteractivity,
        keys: Option<Keys>,
        finds: async_channel::Receiver<Found>,
        wanted: Arc<AtomicBool>,
        icons: Icons,
        cx: &mut Context<Self>,
    ) -> Panel {
        // Keys that belong to the list and the window, seen before the prompt sees them.
        let me = cx.weak_entity();
        cx.intercept_keystrokes(move |event, window, cx| {
            let taken = me.update(cx, |p, cx| p.key(&event.keystroke, window, cx)).unwrap_or(false);
            if taken {
                cx.stop_propagation();
            }
        })
        .detach();
        let mut panel = Panel {
            engine,
            keyboard,
            wayland: None,
            icons,
            wanted,
            keys,
            finds,
            early: vec![],
            opening: false,
            grab: 0,
            window: None,
            text: String::new(),
            search: 0,
            answered: 0,
            whole: false,
            items: vec![],
            selected: None,
            picked: false,
            blind: false,
            drawn: (0, vec![]),
            filled: None,
            waiting: vec![],
            sent: false,
            emptying: None,
            pins: vec![],
            pin: None,
            history: vec![],
            recalled: None,
            log: Log::new(vec![], true),
            entry: None,
            example: None,
            copied: None,
            menu: None,
            page: None,
            behind: None,
            loading: false,
        };
        panel.load_older(cx);
        panel.load_history(cx);
        panel.ask("");
        panel
    }

    // ---------- the window ----------

    fn opened(&mut self, size: Size<Pixels>, text: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        crate::trace("opened");
        if self.wayland.is_none() {
            self.wayland = Wayland::new(window);
        }
        window.set_rem_size(px(16.));
        let shape = self.wayland.as_ref().and_then(|w| Shape::new(w, window)).map(|s| Rc::new(RefCell::new(s)));
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("App, command or sum"));
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    this.recalled = None;
                    let text = input.read(cx).value().to_string();
                    this.changed(text, cx);
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                let active = window.is_window_active();
                let Some(open) = &mut this.window else { return };
                if active {
                    crate::trace("active");
                    open.had_focus = true;
                    this.settle(window, cx);
                } else if open.had_focus {
                    this.hide(Some(window), cx);
                }
            }),
        ];
        self.window = Some(Open {
            handle: window.window_handle(),
            input,
            shape,
            results: UniformListScrollHandle::new(),
            size,
            had_focus: false,
            settled: false,
            pointer: None,
            pointing: false,
            _subscriptions: subscriptions,
        });
        self.log.fresh();
        self.watch_scrolling(cx);
        if let Some(apps) = self.icons.prepared(self.search) {
            self.pins = apps; // The first window has them in its first picture.
        }
        self.engine.opened();
        self.fill(&text.unwrap_or_default(), window, cx);
        self.page_focus(window, cx);
        for key in std::mem::take(&mut self.early) {
            self.caught(&key, window, cx);
        }
        self.take_found(window, cx);
        if let (Some(wayland), Some(open)) = (&self.wayland, &self.window)
            && let Some(shape) = &open.shape
        {
            let surface = &shape.borrow().surface;
            wayland.tell_when_shown(surface);
            wayland.forget_enters();
        }
        self.settle_when_shown(window, cx);
    }

    /// Only a window that is on the screen can take the keyboard. Letting go of it earlier would give it to the program below. Compositors
    /// that move it to the newest window by themselves are quicker, and then we notice at `had_focus`.
    fn settle_when_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.window.as_ref().is_none_or(|w| w.settled) {
            return;
        }
        if self.wayland.as_ref().is_none_or(|w| w.shown()) {
            crate::trace("on screen");
            return self.settle(window, cx);
        }
        let me = cx.weak_entity();
        window.on_next_frame(move |window, cx| drop(me.update(cx, |this, cx| this.settle_when_shown(window, cx))));
    }

    /// Lets go of the keyboard for the window, after taking what was typed before.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.window else { return };
        if let Some(keys) = &self.keys
            && !std::mem::replace(&mut open.settled, true)
        {
            keys.settle();
            crate::trace("settled");
            self.take_found(window, cx);
        }
    }

    fn take_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Ok(found) = self.finds.try_recv() {
            match found {
                Found::Key(key) => self.caught(&key, window, cx),
                Found::Outside => return self.hide(Some(window), cx),
                Found::StillThere => self.keys.iter().for_each(Keys::answer),
            }
        }
    }

    /// A key that didn't come through the window.
    fn caught(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        self.blind = true;
        self.catch(key, window, cx);
        self.blind = false;
    }

    fn catch(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if self.awake() {
            // As if it had been typed into the window, once this one is drawn and can take it.
            let key = key.clone();
            return window.defer(cx, move |window, cx| {
                window.dispatch_keystroke(key, cx);
            });
        }
        if self.window.is_none() || self.key(key, window, cx) {
            return;
        }
        let mut text = self.text.clone();
        match &key.key_char {
            _ if key.key == "backspace" => drop(text.pop()),
            Some(typed) if !key.modifiers.control && !key.modifiers.alt => text.push_str(typed),
            _ => return,
        }
        self.recalled = None;
        self.fill(&text, window, cx);
    }

    fn unwanted(&mut self) {
        self.wanted.store(false, Relaxed);
        if let Some(keys) = &self.keys {
            keys.release();
        }
    }

    fn hide(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.unwanted();
        self.close(window, cx);
    }

    fn close(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.early.clear();
        let Some(window) = window else { return };
        if self.window.take().is_some() {
            window.remove_window();
            self.text.clear();
            self.items.clear();
            self.waiting.clear();
            (self.pin, self.entry, self.example, self.copied, self.menu) = (None, None, None, None, None);
            (self.emptying, self.sent) = (None, false);
            self.engine.closed();
            if let Some(w) = &self.wayland {
                w.drain();
            }
            cx.notify();
        }
    }

    fn event(&mut self, event: Event, window: Option<&mut Window>, cx: &mut Context<Self>) {
        match event {
            Event::Results { search, items, whole } => self.results(search, items, whole, window, cx),
            Event::Entry(entry) => {
                self.sent = false;
                self.log.entry(Arc::unwrap_or_clone(entry))
            }
            Event::Lines { id, block, lines, dropped, replaced } => self.log.lines(id, block, lines, dropped, replaced),
            Event::Removed(id) => {
                let next = self.entry.filter(|e| e.0 == id).and_then(|_| self.log.find(id).ok());
                self.log.remove(id);
                if let Some(next) = next {
                    self.entry = None;
                    self.choose_entry(next.min(self.log.entries.len().saturating_sub(1)), cx);
                }
            }
            Event::Cleared => {
                self.entry = None;
                self.log.clear()
            }
            Event::Fill(text) => {
                if let Some(window) = window {
                    self.refill(&text, window, cx);
                    self.filled = Some(Instant::now());
                }
            }
            Event::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            // Not `hide`: it may be wanted again since then.
            Event::Hide => self.close(window, cx),
            Event::Page(_) | Event::Card { .. } | Event::ClosePage { .. } => self.page_changed(event, window, cx),
            Event::Config(config) => crate::look::apply(&config, cx),
            _ => return, // The others don't get here: `event` above or main.rs has dealt with them.
        }
        cx.notify();
    }

    // ---------- the prompt ----------

    fn ask(&mut self, text: &str) {
        self.search = self.engine.search(text);
        self.whole = false;
    }

    fn changed(&mut self, text: String, cx: &mut Context<Self>) {
        if text == self.text && self.search > 0 && !text.is_empty() {
            return;
        }
        if !text.is_empty() {
            self.engine.typed();
        }
        self.ask(&text);
        self.text = text;
        self.picked = false;
        self.selected = self.first();
        self.pin = None;
        self.entry = None;
        self.example = None;
        self.copied = None;
        self.menu = None;
        self.filled = None;
        self.sent = false;
        if let Some(w) = &self.wayland {
            w.drain();
        }
        cx.notify();
    }

    /// The most that the panel can fill.
    pub fn room(&self) -> Size<Pixels> {
        self.window.as_ref().map(|w| w.size).unwrap_or_default()
    }

    /// Text that isn't the user's own. What was to happen to the one before doesn't happen to it, also if it is the same.
    fn refill(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        (self.emptying, self.sent) = (None, false);
        self.fill(text, window, cx);
    }

    /// Puts text into the prompt, with the caret at its end.
    pub fn fill(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(open), awake) = (&self.window, self.awake()) else { return };
        open.input.update(cx, |input, cx| {
            input.set_value(text.to_string(), window, cx);
            if !awake {
                input.focus(window, cx);
            }
        });
        self.changed(text.to_string(), cx);
    }

    fn results(&mut self, search: u64, items: Vec<Item>, whole: bool, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if search != self.search {
            return;
        }
        if self.text.trim().is_empty() {
            self.pins = items.into_iter().filter(|i| i.kind == Kind::App).take(APPS).collect();
            self.answered = search;
            return;
        }
        // More results for the same text: stay on the item that was chosen.
        let chosen = self.selected.filter(|_| self.answered == search && self.picked).and_then(|i| self.items.get(i)).map(|i| i.id.clone());
        let same = |i: &usize| self.items.get(*i).map(|o| &o.id) == items.get(*i).map(|n| &n.id);
        self.drawn.1.retain(|(i, _)| same(i));
        self.items = items;
        let kept = chosen.and_then(|id| self.items.iter().position(|i| i.id == id));
        self.picked = kept.is_some();
        self.selected = kept.or_else(|| self.first());
        if self.answered != search
            && let Some(open) = &self.window
        {
            open.results.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.answered = search;
        self.whole |= whole;
        if let Some(window) = window {
            self.go_on(window, cx);
        }
    }

    /// The keys that waited for results.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for key in std::mem::take(&mut self.waiting) {
            self.caught(&key, window, cx);
        }
    }

    /// Keeps a key until the results it is about have come, but not for ever.
    fn wait(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        self.waiting.push(key.clone());
        if self.waiting.len() > 1 {
            return;
        }
        let search = self.search;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LONGEST).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.search == search && !this.whole {
                    this.whole = true;
                    this.go_on(window, cx);
                }
            });
        })
        .detach();
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.text.trim().is_empty() {
            if let Some(item) = self.pin.and_then(|i| self.pins.get(i)).cloned() {
                self.activate(item, 0, window, cx);
            }
            return;
        }
        // The launcher has put this text here, perhaps a question. Without its results nobody knows what it would do.
        if self.filled.is_some() && self.answered != self.search {
            return;
        }
        if let Some(row) = self.selected.filter(|_| self.answered == self.search)
            && self.items.get(row).is_some_and(careful)
            && !self.read(row)
        {
            return;
        }
        // Results of another text say nothing about this one. And a line that is run as it stands keeps the space it may start with, which
        // leaves it out of the history.
        let itself = |item: &Item| matches!(&item.action, Action::Run(line) if line.trim() == self.text.trim());
        // What was typed is sent to a search engine only by those who have chosen that row.
        let meant = |item: &Item| item.kind != Kind::Web || self.picked;
        let chosen = self.selected.and_then(|i| self.items.get(i));
        match chosen.filter(|item| self.answered == self.search && meant(item) && !itself(item)).cloned() {
            Some(item) if !self.text.trim_start().starts_with('$') => self.activate(item, 0, window, cx),
            _ => {
                let (engine, line, token) = (self.engine.clone(), self.text.clone(), self.token());
                let (own, press) = (line.clone(), engine.press());
                let run = move || {
                    engine.submit_with(&own, Activation { token: token.and_then(|t| t()), press });
                };
                cx.background_executor().spawn(async move { run() }).detach();
                self.ran(line, window, cx);
            }
        }
    }

    /// A line was run: the prompt is empty again and the log shows what comes of it.
    fn ran(&mut self, line: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.engine.keeps(&line) {
            self.history.retain(|l| *l != line);
            self.history.insert(0, line);
        }
        self.recalled = None;
        self.fill("", window, cx);
        if let Some(page) = &mut self.page {
            page.aside = true;
        }
    }

    /// Asks the compositor for a token with which a program may take the focus from us. To be called off the window's thread.
    fn token(&self) -> Option<impl FnOnce() -> Option<String> + Send + use<>> {
        let surface = self.window.as_ref()?.shape.as_ref()?.borrow().surface.clone();
        let wayland = self.wayland.clone()?;
        Some(move || wayland.token(&surface))
    }

    /// Enter or a click on an item.
    /// `which` 0 is what Enter does, the others are in the menu.
    pub fn activate(&mut self, item: Item, which: usize, window: &mut Window, cx: &mut Context<Self>) {
        let action = if which == 0 { Some(&item.action) } else { item.more.get(which - 1).map(|m| &m.1) };
        let (engine, Some(action)) = (self.engine.clone(), action.cloned()) else { return };
        if self.sent {
            return;
        }
        // An answer to a question may come too early for the one who asked. Then the question stays.
        let answer = item.choice == Choice::Careful;
        self.sent = matches!(action, Action::Activate(_)) && !answer;
        // Only what may open a window needs a token.
        let token = self.token().filter(|_| !matches!(action, Action::Fill(_) | Action::Copy(_)));
        let press = if matches!(action, Action::Run(_) | Action::Activate(_)) { engine.press() } else { 0 };
        let run = move || engine.activate(&item, which, Activation { token: token.and_then(|t| t()), press });
        cx.background_executor().spawn(async move { run() }).detach();
        match action {
            Action::Run(line) => self.ran(line, window, cx),
            Action::Activate(_) if answer => {}
            // The window usually hides now. If not, the prompt is ready for the next line.
            Action::Activate(_) => {
                let text = self.text.clone();
                self.emptying = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(400)).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.text.is_empty() {
                            this.sent = false;
                        }
                        if this.text == text && !text.is_empty() {
                            this.fill("", window, cx);
                        }
                    });
                }));
            }
            Action::Fill(_) | Action::Copy(_) => {}
        }
    }

    /// The result to begin with. None when the best one waits to be chosen by hand: Enter then runs the line, and nothing further down.
    fn first(&self) -> Option<usize> {
        self.items.first().filter(|i| i.kind != Kind::Web && i.choice != Choice::ByHand).map(|_| 0)
    }

    /// Since when this row has been on the screen.
    fn drawn(&self, row: usize) -> Option<Instant> {
        self.drawn.1.iter().find(|d| self.drawn.0 == self.search && d.0 == row).map(|d| d.1)
    }

    /// Whether the user can have read this row.
    fn read(&self, row: usize) -> bool {
        !self.blind && self.drawn(row).is_some_and(|since| since.elapsed() >= READ)
    }

    /// The next or the previous result, around the end. `arrow`: only the arrow keys get to the search of the web.
    fn step(&mut self, down: bool, arrow: bool, cx: &mut Context<Self>) {
        let row = self.items.iter().position(|i| i.kind == Kind::Web);
        // Until it can have been read, it is as if it weren't there.
        let web = arrow && row.is_some_and(|row| self.read(row));
        let open: Vec<usize> = (0..self.items.len()).filter(|i| web || self.items[*i].kind != Kind::Web).collect();
        let at = open.iter().position(|i| Some(*i) == self.selected);
        // It may also lie below what is shown. Then this key shows it, and the next one can choose it.
        let edge = if down { at.is_none_or(|at| at + 1 == open.len()) } else { at.is_none_or(|at| at == 0) };
        if arrow
            && edge
            && let Some(row) = row
            && self.drawn(row).is_none()
            && let Some(open) = &self.window
        {
            open.results.scroll_to_item(row, ScrollStrategy::Nearest);
            return cx.notify();
        }
        let to = match (at, down) {
            (Some(at), true) => (at + 1) % open.len(),
            (Some(at), false) => (at + open.len() - 1) % open.len(),
            (None, true) => 0,
            (None, false) => open.len().saturating_sub(1),
        };
        if let Some(to) = open.get(to) {
            self.choose(*to, cx);
        }
    }

    fn page(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(last) = self.items.iter().rposition(|i| i.kind != Kind::Web) else { return };
        let (at, page) = (self.selected.unwrap_or(0), self.shown());
        self.choose(if down { (at + page).min(last) } else { at.saturating_sub(page) }, cx);
    }

    fn choose(&mut self, to: usize, cx: &mut Context<Self>) {
        (self.selected, self.picked) = (Some(to), true);
        if let Some(open) = &self.window {
            open.results.scroll_to_item(to, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn recall(&mut self, older: bool, window: &mut Window, cx: &mut Context<Self>) {
        let to = match (self.recalled, older) {
            (None, true) => Some(0),
            (None, false) | (Some(0), false) => None,
            (Some(i), true) => Some(i + 1),
            (Some(i), false) => Some(i - 1),
        };
        let to = to.map(|i| i.min(self.history.len().saturating_sub(1))).filter(|_| !self.history.is_empty());
        let text = to.map(|i| self.history[i].clone()).unwrap_or_default();
        self.fill(&text, window, cx);
        self.recalled = to;
    }

    /// True when the key was ours.
    fn key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(open) = &mut self.window {
            open.pointing = false;
        }
        let Some(open) = self.window.as_ref().filter(|w| w.handle == window.window_handle()) else { return false };
        // An Enter held down counts once, and none counts for a text that nobody can have read yet.
        if key.key == "enter" && !self.blind {
            let held = self.wayland.as_ref().is_some_and(|w| !w.entered());
            if held || self.filled.is_some_and(|at| at.elapsed() < READ) {
                return true;
            }
        }
        if self.awake() {
            return self.page_key(key, window, cx);
        }
        let field = open.input.clone();
        let input = field.read(cx);
        if input.is_composing() {
            return false;
        }
        let selection = !input.selected_value().is_empty();
        let at_end = !selection && input.cursor() == input.value().len();
        let mut m = key.modifiers;
        if m.alt || m.function {
            return false;
        }
        let text = self.text.trim();
        let any = self.whole || self.answered == self.search;
        let results = match key.key.as_str() {
            // What was chosen with the arrows stays. The first one may still give way to a better one.
            "enter" => text.starts_with('$') || self.whole || any && self.picked,
            "tab" => self.whole || any && self.picked,
            // Through the history they need no results.
            "up" | "down" => any || self.recalled.is_some(),
            "n" | "p" if m.control => any || self.recalled.is_some(),
            "pageup" | "pagedown" => any,
            _ => true,
        };
        if (!results && !text.is_empty() || !self.waiting.is_empty()) && key.key != "escape" {
            self.wait(key, window, cx);
            return true;
        }
        self.waiting.clear();
        if self.page_late_key(key, window, cx) {
            return true;
        }
        // The key that opens the launcher may still be held. We have no shortcuts with it, so a letter is a letter.
        let letter = (key.key.chars().count() == 1).then(|| if m.shift { key.key.to_uppercase() } else { key.key.clone() });
        if std::mem::take(&mut m.platform)
            && !m.control
            && let Some(typed) = key.key_char.clone().or(letter)
        {
            let text = field.update(cx, |input, cx| {
                input.insert(typed, window, cx);
                input.value().to_string()
            });
            self.recalled = None;
            self.changed(text, cx);
            return true;
        }
        if self.menu_key(m, &key.key, window, cx) {
            cx.notify();
            return true;
        }
        if self.entry.is_some() && !matches!(key.key.as_str(), "pageup" | "pagedown") {
            if self.entry_key(m, &key.key, window, cx) {
                cx.notify();
                return true;
            }
            self.entry = None;
        }
        if let Some(at) = self.example.filter(|_| !m.control && !m.shift) {
            let all = self.examples();
            match examples::key(at, all.len(), &key.key) {
                Did::Pass => {}
                Did::Choose(to) => {
                    self.example = to;
                    cx.notify();
                    return true;
                }
                Did::Take => {
                    self.take_example(&all[at].0, window, cx);
                    return true;
                }
            }
        }
        self.example = None;
        let list = !self.text.trim().is_empty() && self.recalled.is_none();
        match (m.control, m.shift, key.key.as_str()) {
            (false, _, "enter") => self.enter(window, cx),
            (false, false, "escape") if self.pin.is_some() => self.pin = None,
            (false, false, "escape") if !self.text.is_empty() => {
                self.recalled = None;
                self.fill("", window, cx)
            }
            (false, false, "escape") => self.hide(Some(window), cx),
            (false, false, "up") | (true, false, "p") if list => self.step(false, !m.control, cx),
            (false, false, "down") | (true, false, "n") if list => self.step(true, !m.control, cx),
            (false, false, "down") if self.text.is_empty() && self.recalled.is_none() && !self.log.entries.is_empty() => {
                self.choose_entry(0, cx)
            }
            (false, false, "down") if self.text.is_empty() && self.recalled.is_none() && !self.examples().is_empty() => {
                (self.pin, self.example) = (None, Some(0));
            }
            (false, false, "up") | (true, false, "p") => self.recall(true, window, cx),
            (false, false, "down") | (true, false, "n") => self.recall(false, window, cx),
            (false, false, "pageup" | "pagedown") if !self.text.is_empty() => self.page(key.key == "pagedown", cx),
            (false, false, "pageup" | "pagedown") => {
                let page = self.log.list.viewport_bounds().size.height * 0.85;
                self.log.follow = None;
                self.log.list.scroll_by(if key.key == "pageup" { -page } else { page });
            }
            (false, _, "tab") if self.text.trim().is_empty() => self.next_pin(!m.shift),
            (false, false, "left" | "right") if self.pin.is_some() => self.next_pin(key.key == "right"),
            (false, false, "right") if list && at_end => {
                let chosen = self.selected.and_then(|i| self.items.get(i)).cloned();
                return chosen.is_some_and(|item| self.open_menu(item, cx));
            }
            (false, false, "tab") => {
                let chosen = self.selected.and_then(|i| self.items.get(i));
                if let Some(item) = chosen.filter(|item| self.answered == self.search && item.kind != Kind::Web) {
                    let text = match &item.action {
                        Action::Run(line) | Action::Fill(line) => line.clone(),
                        _ => item.title.clone(),
                    };
                    self.recalled = None;
                    self.fill(&text, window, cx);
                }
            }
            (true, false, "c") if !selection => {
                if let Some(id) = self.log.running() {
                    let engine = self.engine.clone();
                    cx.background_executor().spawn(async move { engine.stop(id) }).detach();
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Puts an example into the prompt, and starts nothing. Neither does a second Enter or click that comes too soon.
    pub fn take_example(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.fill(text, window, cx);
        self.filled = Some(Instant::now());
    }

    fn next_pin(&mut self, right: bool) {
        let n = self.pins.len();
        self.pin = match self.pin {
            _ if n == 0 => None,
            None => Some(if right { 0 } else { n - 1 }),
            Some(i) => Some((i + if right { 1 } else { n - 1 }) % n),
        };
    }

    // ---------- the log ----------

    fn choose_entry(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(e) = self.log.entries.get(at) {
            self.entry = Some((e.id, None));
            (self.pin, self.copied) = (None, None);
            self.log.reveal(at, None);
        }
        if at + 5 > self.log.entries.len() {
            self.load_older(cx);
        }
    }

    /// Keys while an entry is chosen. False: back to the prompt, which the key is for.
    fn entry_key(&mut self, m: Modifiers, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((id, item)) = self.entry else { return false };
        let Ok(at) = self.log.find(id) else { return false };
        let entry = &self.log.entries[at];
        match (m.control, m.shift, key) {
            (false, false, "down") => self.choose_entry(at + 1, cx),
            (false, false, "up") if at > 0 => self.choose_entry(at - 1, cx),
            (false, false, "up" | "escape") => self.entry = None,
            (false, _, "enter") => match item.and_then(|n| items(entry).nth(n)).cloned() {
                Some(item) => self.activate(item, 0, window, cx),
                None => self.fill(&entry.input.clone(), window, cx),
            },
            (false, _, "tab") => {
                let n = items(entry).count();
                if n > 0 {
                    let to = match item {
                        Some(i) => (i + if m.shift { n - 1 } else { 1 }) % n,
                        None if m.shift => n - 1,
                        None => 0,
                    };
                    self.entry = Some((id, Some(to)));
                    self.log.reveal(at, Some(to));
                }
            }
            (false, false, "delete") => {
                let engine = self.engine.clone();
                cx.background_executor().spawn(async move { engine.remove(id) }).detach();
            }
            (true, false, "c") if entry.state == State::Running => {
                let engine = self.engine.clone();
                cx.background_executor().spawn(async move { engine.stop(id) }).detach();
            }
            (true, false, "c") => self.copy_entry(id, cx),
            _ => return false,
        }
        true
    }

    fn load_history(&mut self, cx: &mut Context<Self>) {
        let engine = self.engine.clone();
        let lines = cx.background_executor().spawn(async move { engine.history(500) });
        cx.spawn(async move |this, cx| {
            let lines = lines.await;
            let _ = this.update(cx, |this, _| {
                // What was typed meanwhile is newer.
                let older = lines.into_iter().filter(|l| !this.history.contains(l)).collect::<Vec<_>>();
                this.history.extend(older);
            });
        })
        .detach();
    }

    fn load_older(&mut self, cx: &mut Context<Self>) {
        if self.loading || !self.log.more {
            return;
        }
        self.loading = true;
        let (engine, before) = (self.engine.clone(), self.log.entries.last().map(|e| e.id));
        let older = cx.background_executor().spawn(async move { engine.log(before, PAGE) });
        cx.spawn(async move |this, cx| {
            let older = older.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                let more = older.len() == PAGE;
                this.log.older(older, more);
                cx.notify();
            });
        })
        .detach();
    }

    fn watch_scrolling(&mut self, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        self.log.list.set_scroll_handler(move |event, _, cx| {
            let near_end = event.visible_range.end + 30 > event.count;
            let _ = me.update(cx, |this, cx| {
                this.log.follow = None;
                if near_end {
                    this.load_older(cx);
                }
            });
        });
    }

    // ---------- drawing ----------

    pub fn width(&self) -> Pixels {
        self.window.as_ref().map_or(px(WIDTH), |w| w.size.width)
    }

    /// How many results fit.
    fn shown(&self) -> usize {
        let most = self.window.as_ref().map_or(HEIGHT, |w| f32::from(w.size.height));
        let page = if self.page.is_some() { 38. } else { 0. }; // The line about it.
        let room = ((most - 65. - 38. - 28. - page) / ROW) as usize;
        self.engine.config().results.clamp(1, room.max(1))
    }

    fn bar(&self, input: &Entity<InputState>, look: &Look) -> impl IntoElement + use<> {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(18.))
            .py(px(8.))
            .border_b_1()
            .border_color(look.line)
            .font_family(MONO)
            .child(div().text_size(px(24.)).font_weight(FontWeight::MEDIUM).text_color(look.accent).child("›"))
            .child(div().flex_1().min_w_0().child(Input::new(input).appearance(false).px_0().h(px(48.)).text_size(px(21.))))
    }

    fn list(&self, scroll: &UniformListScrollHandle, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let rows = cx.processor(|this: &mut Self, range: Range<usize>, window, cx| {
            range.filter_map(|i| this.result(i, window, cx)).collect::<Vec<_>>()
        });
        let height = self.items.len().min(self.shown()) as f32 * ROW;
        div()
            .flex_none()
            .px(px(8.))
            .pt(px(10.))
            .pb(px(18.))
            .when(self.nothing(), |d| d.child(div().px(px(10.)).text_color(Look::of(cx).dim).child("Nothing found")))
            .child(
                div()
                    .id("list")
                    .role(Role::ListBox)
                    .aria_label("Results")
                    .child(uniform_list("results", self.items.len(), rows).track_scroll(scroll).h(px(height))),
            )
    }

    fn result(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let item = self.items.get(i)?.clone();
        let look = Look::of(cx);
        let chosen = self.selected == Some(i);
        let web = item.kind == Kind::Web;
        if careful(&item) && self.answered == self.search && self.drawn(i).is_none() {
            if self.drawn.0 != self.search {
                self.drawn = (self.search, vec![]);
            }
            self.drawn.1.push((i, Instant::now()));
        }
        let answer = item.kind == Kind::Answer;
        let kind = match item.kind {
            Kind::App => "App",
            Kind::Command if self.text.trim_start().starts_with('$') => "Shell",
            Kind::Command => "Command",
            Kind::Answer => "Keep in log",
            Kind::File => "File",
            Kind::Window => "Window",
            Kind::History => "History",
            Kind::Plugin => "Plugin",
            Kind::Web => "Web",
            Kind::Wallpaper => "Wallpaper",
        };
        let title = div()
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .when(answer, |t| t.font_family(MONO).font_weight(FontWeight::NORMAL).text_size(px(26.)).line_height(relative(1.2)))
            .child(highlighted(&item, &look));
        let row = div()
            // Not its number: a click that began on one result must not end on another.
            .id(SharedString::from(format!("{} {}", item.provider, item.id)))
            .role(Role::ListBoxOption)
            .aria_label(format!("{}, {kind}", item.title))
            .aria_description(item.subtitle.clone())
            .aria_selected(chosen)
            .aria_position_in_set(i + 1)
            .aria_size_of_set(self.items.len())
            .h(px(ROW))
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(10.))
            .rounded(px(10.))
            .cursor_pointer()
            .when(chosen, |r| r.bg(look.surface))
            .when(web && !chosen && self.pointing(), |r| r.hover(|r| r.bg(look.hover)))
            .child(self.tile(&item, 32., 8., if chosen { look.bg } else { look.surface }, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(title)
                    .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(look.dim).child(item.subtitle.clone())),
            )
            .child(div().flex_none().text_size(px(13.)).text_color(look.dim).child(kind))
            // Only when the pointer really moves. One that rests where the window or the list appears also reports itself, and Enter would
            // then open what happens to be there.
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                // The pointer may lie there by chance, which is no reason to send something to the web. A click is.
                if this.pointer_moved(event, cx) && !web && this.selected != Some(i) {
                    (this.selected, this.picked) = (Some(i), true);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    if let Some(item) = this.items.get(i).cloned() {
                        this.open_menu(item, cx);
                    }
                }),
            )
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                // The second click of two that were meant for what was here before.
                if this.filled.is_some() && click.click_count() > 1 {
                    return;
                }
                if let Some(item) = this.items.get(i).filter(|item| !careful(item) || this.read(i)).cloned() {
                    this.activate(item, 0, window, cx);
                }
            }));
        Some(row.into_any_element())
    }

    pub fn pointer_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) -> bool {
        let Some(open) = &mut self.window else { return false };
        let moved = open.pointer.replace(event.position).is_some_and(|p| p != event.position);
        if moved && !std::mem::replace(&mut open.pointing, true) {
            cx.notify();
        }
        moved
    }
    pub fn pointing(&self) -> bool {
        self.window.as_ref().is_some_and(|w| w.pointing)
    }

    /// The icon of an item on its rounded square. Icons from files bring their own shape.
    pub fn tile(&self, item: &Item, side: f32, radius: f32, bg: Hsla, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let empty = || div().size(px(side)).flex_none().into_any_element();
        let name = match &item.icon {
            // A picture that is on its way comes into an empty place. Another one in between would only flash.
            Icon::File(path) => match self.icons.get(path, Room::Square((side * window.scale_factor()).round() as u32)) {
                Picture::Ready(image) => return img(image).size(px(side)).flex_none().into_any_element(),
                Picture::Reading => return empty(),
                Picture::None => "app",
            },
            // Not looked for yet.
            Icon::Builtin(name) if name.is_empty() => return empty(),
            Icon::Builtin(name) => name.as_str(),
            Icon::None => match item.kind {
                Kind::App => "app",
                Kind::Command => "command",
                Kind::Answer => "sum",
                Kind::File => "file",
                Kind::Window => "window",
                Kind::History => "history",
                Kind::Plugin => "plugin",
                Kind::Web => "search",
                Kind::Wallpaper => "app",
            },
        };
        let line = if side > 36. { 24. } else { 20. };
        let fg = Look::of(cx).fg;
        div()
            .size(px(side))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .bg(bg)
            .child(svg().path(icon(name)).size(px(line)).text_color(fg))
            .into_any_element()
    }

    /// The search is over and has found nothing.
    fn nothing(&self) -> bool {
        self.items.is_empty() && self.answered == self.search && self.whole
    }

    fn foot(&self, look: &Look) -> impl IntoElement + use<> {
        if self.menu.is_some() {
            return hints(&[("↑ ↓", "choose"), ("Enter", "do it"), ("←", "back")], look);
        }
        if let Some((id, item)) = self.entry
            && let Ok(at) = self.log.find(id)
        {
            let entry = &self.log.entries[at];
            let enter = if item.is_some() { "open" } else { "use it again" };
            let copy = match self.copied == Some(id) {
                _ if entry.state == State::Running => "stop",
                true => "copied",
                false => "copy",
            };
            let some =
                [("↑ ↓", "choose"), ("Enter", enter), ("Tab", "what is in it"), ("Ctrl+C", copy), ("Del", "remove"), ("Esc", "back")];
            let some: Vec<_> = some.into_iter().filter(|(key, _)| *key != "Tab" || items(entry).next().is_some()).collect();
            return hints(&some, look);
        }
        if self.example.is_some() {
            return hints(&[("↑ ↓", "choose"), ("Enter", "into the prompt"), ("Esc", "back")], look);
        }
        if self.pin.is_some() {
            return hints(&[("← →", "choose"), ("Enter", "open"), ("Esc", "back")], look);
        }
        if self.text.trim().is_empty() {
            let last = (!self.history.is_empty()).then_some(("↑", "last command"));
            let help = Some(("help", "everything you can type"));
            let (down, help) = match self.log.entries.is_empty() {
                false => (Some(("↓", "the log")), help),
                true if !self.examples().is_empty() => (Some(("↓", "the examples")), None), // "help" is one of them.
                true => (None, help),
            };
            let some: Vec<_> = [last, down, help, Some(("Esc", "close"))].into_iter().flatten().collect();
            return hints(&some, look);
        }
        let chosen = self.selected.and_then(|i| self.items.get(i));
        let enter = match chosen.map(|item| item.kind) {
            Some(Kind::Answer) => "keep in log",
            Some(Kind::Web) => "search the web",
            Some(Kind::App | Kind::File | Kind::Window) => "open",
            _ => "run",
        };
        if self.nothing() {
            return hints(&[("Esc", "clear")], look);
        }
        if self.items.iter().all(|i| i.kind == Kind::Web) {
            let key = if self.selected.is_some() { "Enter" } else { "↓ Enter" };
            return hints(&[(key, "search the web"), ("Esc", "clear")], look);
        }
        let more = chosen.is_some_and(|i| !i.more.is_empty()).then_some(("→", "more"));
        let some = [Some(("↑ ↓", "choose")), Some(("Enter", enter)), Some(("Tab", "complete")), more, Some(("Esc", "clear"))];
        hints(&some.into_iter().flatten().collect::<Vec<_>>(), look)
    }
}

/// Counts only when it can have been read: it sends something away, or does what can't be undone.
fn careful(item: &Item) -> bool {
    item.kind == Kind::Web || item.choice == Choice::Careful
}

/// The last line of the panel: keys, and what they do.
pub(crate) fn hints(keys: &[(&str, &str)], look: &Look) -> Div {
    let hint = |(key, text): &(&str, &str)| {
        let key = div().font_family(MONO).font_weight(FontWeight::MEDIUM).text_color(look.fg).child(key.to_string());
        div().flex().items_baseline().gap(px(5.)).child(key).child(text.to_string())
    };
    div()
        .flex()
        .flex_none()
        .gap(px(18.))
        .px(px(18.))
        .py(px(8.))
        .border_t_1()
        .border_color(look.line)
        .text_size(px(13.))
        .text_color(look.dim)
        .children(keys.iter().map(hint))
}

fn highlighted(item: &Item, look: &Look) -> StyledText {
    let style = HighlightStyle { color: Some(look.accent), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let mut ranges: Vec<Range<usize>> = vec![];
    for (n, (at, c)) in item.title.char_indices().enumerate() {
        if item.matched.contains(&(n as u32)) {
            let end = at + c.len_utf8();
            match ranges.last_mut().filter(|r| r.end == at) {
                Some(last) => last.end = end,
                None => ranges.push(at..end),
            }
        }
    }
    StyledText::new(item.title.clone()).with_highlights(ranges.into_iter().map(|r| (r, style)))
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = &self.window else { return div() };
        crate::trace("draw");
        let (input, results, shape, most) = (open.input.clone(), open.results.clone(), open.shape.clone(), open.size);
        let look = Look::of(cx);
        let content = div()
            .id("panel")
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.pointer_moved(event, cx);
            }))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(look.border)
            .bg(look.glass);
        let late = self.page_late(cx);
        let content = match (self.awake(), self.text.trim().is_empty()) {
            (true, _) => content.child(self.page_view(window, cx)),
            _ if self.page_below() => content.child(self.bar(&input, &look)).child(self.page_view(window, cx)),
            _ if let Some(menu) = self.menu.take() => {
                let view = self.menu_view(&menu, self.shown(), window, cx);
                self.menu = Some(menu);
                content.child(self.bar(&input, &look)).child(view).children(late).child(self.foot(&look))
            }
            (_, true) => content.child(self.bar(&input, &look)).child(self.home(cx)).children(late).child(self.foot(&look)),
            (_, false) => content.child(self.bar(&input, &look)).child(self.list(&results, cx)).children(late).child(self.foot(&look)),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .p(px(EDGE))
            .font_family(SANS)
            .text_size(px(15.))
            .line_height(relative(1.45))
            .text_color(look.fg)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .w(most.width)
                    .max_h(most.height)
                    .child(
                        canvas(
                            move |panel, _, _| {
                                if let Some(shape) = &shape {
                                    shape.borrow_mut().set(panel, RADIUS);
                                }
                            },
                            |panel, _, window, _| shadow(panel, window),
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(content),
            )
    }
}

/// The shadow, only around the panel. GPUI draws shadows below the whole box too, where they would darken the glass.
fn shadow(panel: Bounds<Pixels>, window: &mut Window) {
    let size = window.viewport_size();
    let cast = [BoxShadow {
        color: black().opacity(0.5),
        offset: point(px(0.), px(16.)),
        blur_radius: px(20.),
        spread_radius: px(0.),
        inset: false,
    }];
    // In whole pixels of the screen, so that no pixel is left out or painted twice.
    let scale = window.scale_factor();
    let whole = |v: Pixels| (f32::from(v) * scale).round();
    let mut part = |left: f32, top: f32, right: f32, bottom: f32| {
        let at = |v: f32| px(v / scale);
        let bounds = Bounds::from_corners(point(at(left + 0.1), at(top + 0.1)), point(at(right - 0.1), at(bottom - 0.1)));
        window.with_content_mask(Some(ContentMask { bounds }), |w| w.paint_drop_shadows(panel, Corners::all(px(RADIUS)), &cast));
    };
    let (width, height) = (whole(size.width), whole(size.height));
    let (left, top, right, bottom) = (whole(panel.left()), whole(panel.top()), whole(panel.right()), whole(panel.bottom()));
    let radius = (RADIUS * scale).ceil();
    part(0., 0., width, top);
    part(0., bottom, width, height);
    part(0., top + radius, left, bottom - radius);
    part(right, top + radius, width, bottom - radius);
    // Beside the round corners, one line of pixels at a time.
    for y in 0..radius as i32 {
        let y = y as f32;
        let up = radius - y - 0.5;
        let inset = (radius - (radius * radius - up * up).sqrt()).round();
        for line in [top + y, bottom - y - 1.] {
            part(0., line, left + inset, line + 1.);
            part(right - inset, line, width, line + 1.);
        }
    }
}

/// Whether an entry came from someone other than the user, and who.
pub fn author(source: &Source) -> Option<String> {
    match source {
        Source::User => None,
        Source::Timer => Some("timer".into()),
        Source::Plugin { id, why } if why.is_empty() => Some(id.clone()),
        Source::Plugin { id, why } => Some(format!("{id}, {why}")),
    }
}
