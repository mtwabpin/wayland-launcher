//! The panel: prompt, results, the log and key hints. One for the whole life of the program; its window comes and goes.
//! How it looks is in `panel/draw.rs`, and what a key does in `panel/key.rs`.
mod draw;
mod key;

use crate::dialog::Dialog;
use crate::folded::Fold;
use crate::icons::{APPS, Icons};
use crate::keys::{Found, Keys};
use crate::log::Log;
use crate::look::{self, mono, sans, zoom};
use crate::menu::Menu;
use crate::search::Searches;
use crate::short::Short;
use crate::status::Statuses;
use crate::steady::Steady;
use crate::trouble::Troubles;
use crate::untold::Untold;
use crate::wanted::{Wanted, is_there};
use crate::wayland::{Shape, Wayland};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::{prelude::*, *};
use launcher_core::config::{self, Apps, Config, Place, Shown};
use launcher_core::{Action, Activation, Choice, Engine, EntryId, Event, Item, Kind, NAME, Source, State};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) use draw::{all_hints, hints};

const HEIGHT: f32 = 620.;
pub(crate) const RADIUS: f32 = 16.;
/// Room around the panel for its shadow.
const EDGE: f32 = 64.;
/// The least distance to the edge of the screen.
const MARGIN: f32 = 20.;
/// At the top of the screen there may be a bar, about 40 pixels high whatever the size of our letters. The panel begins a little below it.
const BAR: f32 = 52.;
pub(crate) const ROW: f32 = 46.;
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
    wanted: Arc<Wanted>,
    keys: Option<Keys>,
    finds: async_channel::Receiver<Found>,
    /// What came before the window was there, with the time it belongs to.
    early: Vec<(u32, Came)>,
    /// Keys that the window before it still heard. They were typed first.
    earlier: Vec<(u32, Came)>,
    /// A window has been opened, and with it the graphics have been loaded.
    loaded: bool,
    opening: bool,
    /// The newest time it was asked for while it was opening.
    next: Option<u32>,
    window: Option<Open>,
    /// The window of this time is gone, but only because it moves (`Wanted::moved`). What was in it waits for the next one.
    moving: Option<u32>,

    pub text: String,
    /// The newest search, and the one the results belong to.
    search: u64,
    answered: u64,
    /// All quick providers have answered, or have had their time. Until then the first result may still change.
    whole: bool,
    pub items: Vec<Item>,
    below: Below,
    /// The highlighted result. None when there is only a search of the web, which nobody asked for yet.
    selected: Option<usize>,
    /// The user has chosen it, so it stays when more results come.
    picked: bool,
    marked: Marked,
    /// The key at hand was typed before its results could be seen.
    blind: bool,
    asked: key::Asked,
    /// Since when the rows that ask for care have been on the screen, by their places in the results of this search.
    drawn: (u64, Vec<(usize, Instant)>),
    /// Since when a text that the launcher itself put into the prompt is there.
    filled: Option<Instant>,
    /// Enter, or another key that needs the results, was pressed before they were there. It waits, and so does what came after it.
    waiting: Vec<Came>,
    /// Something was activated, and since then the window hasn't hidden and the prompt is as it was. A second Enter must not start it twice, whatever
    /// comes into the log meanwhile.
    pub sent: bool,
    /// Empties the prompt after that, if the window is still there and this text still in it.
    emptying: Option<(String, Task<()>)>,
    /// What an empty prompt has found: the apps below it, or only one for the examples. And the one of those below it that Tab has chosen.
    pins: Vec<Item>,
    pub pin: Option<usize>,
    /// Typed lines, newest first, and the one the Up key has brought back.
    history: Vec<String>,
    recalled: Option<usize>,
    pub log: Log,
    /// After a window that hung, only the prompt and one line are there until the user asks for the rest.
    pub fold: Fold,
    pub short: Short,
    pub troubles: Troubles,
    pub untold: Untold,
    /// How high the panel was in the last frame, and why it stays so for a moment.
    pub high: Rc<Cell<Pixels>>,
    pub steady: Option<Steady>,
    pub status: Statuses,
    pub searches: Searches,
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
    /// Escape has pressed the button of the page that leads back, and nothing was done since. The next one leads to the prompt.
    pub page_left_once: bool,
    pub dialog: Dialog,
    pub loading: bool,
    #[cfg(debug_assertions)]
    pub slow: Duration,
}

/// What comes to the prompt, when its order counts: an Enter is for the text that was there when it was pressed.
enum Came {
    Key(Keystroke),
    /// From `launcher show <text>`.
    Text(String),
}

/// What is below the prompt. After the first letter it stays as it was until there are results, or the window would be small for a moment, or show
/// what an earlier text has found.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Below {
    /// Not even that yet: the window has opened with a text in its prompt.
    Nothing,
    /// What belongs to an empty prompt, and the log when a search in it is typed.
    Home,
    Results,
}

impl Below {
    /// `home`: nothing is typed, or something that only the log answers. `found`: there are results, or there will be none.
    fn next(self, home: bool, found: bool) -> Below {
        match self {
            _ if home => Below::Home,
            _ if found => Below::Results,
            before => before,
        }
    }
}

struct Open {
    handle: AnyWindowHandle,
    /// Which time this is, see `wanted.rs`.
    turn: u32,
    input: Entity<InputState>,
    shape: Option<Rc<RefCell<Shape>>>,
    results: UniformListScrollHandle,
    size: Size<Pixels>,
    place: Place,
    had_focus: bool,
    /// The window has the keyboard, and all keys from before.
    settled: bool,
    /// Where in the window the pointer was last seen, and how large the window was then: in another size, one that rests has another place.
    pointer: Option<(Point<Pixels>, Size<Pixels>)>,
    /// It has moved since the last key. One that only lies there marks nothing, whatever comes to lie below it.
    pointing: bool,
    _subscriptions: Vec<Subscription>,
}

/// Everything the engine reports. With the window, when there is one.
pub fn event(panel: &Entity<Panel>, turn: u32, event: Event, cx: &mut App) {
    match event {
        Event::Show { text, .. } => return show(panel, turn, text, cx),
        // Only what is older: it may be wanted again since then.
        Event::Hide => {
            let there = panel.read(cx).window_there();
            hide(panel, turn, cx);
            return if !there {
                panel.update(cx, |p, _| p.left())
            };
        }
        // The names are read now, and only when somebody asks.
        Event::Fonts(answer) => return drop(answer.try_send(cx.text_system().all_font_names())),
        Event::Notify { .. } | Event::Open { .. } | Event::CopySecret(_) => {
            let engine = panel.read(cx).engine.clone();
            return launcher_assembly::outside(&event, &engine);
        }
        _ => {}
    }
    // With the settings the window may have got another place (`wanted::decide`), and that takes another window.
    let moves = matches!(event, Event::Config(_)) && is_there(turn) && panel.read(cx).window.as_ref().is_none_or(|w| w.turn < turn);
    let handle = panel.read(cx).window.as_ref().map(|w| w.handle);
    match handle {
        Some(handle) => {
            let _ = handle.update(cx, |_, window, cx| panel.update(cx, |p, cx| p.event(event, Some(window), cx)));
        }
        None => panel.update(cx, |p, cx| p.event(event, None, cx)),
    }
    if moves {
        show(panel, turn, None, cx);
    }
}

/// A key from the time before the window had the keyboard, or a click beside it.
pub fn found(panel: &Entity<Panel>, found: Found, cx: &mut App) {
    if let Found::StillThere = found {
        return panel.read(cx).keys.iter().for_each(Keys::answer);
    }
    match panel.read(cx).window.as_ref().map(|w| w.handle) {
        Some(handle) => {
            let _ = handle.update(cx, |_, window, cx| panel.update(cx, |p, cx| p.heard(found, Some(window), cx)));
        }
        None => panel.update(cx, |p, cx| p.heard(found, None, cx)),
    }
}

/// Closes a window from before this time.
fn hide(panel: &Entity<Panel>, turn: u32, cx: &mut App) {
    let old = panel.update(cx, |p, _| {
        p.keep_keys(turn);
        p.window.as_ref().filter(|w| w.turn < turn).map(|w| w.handle)
    });
    if let Some(handle) = old {
        let _ = handle.update(cx, |_, window, cx| panel.update(cx, |p, cx| p.close(window, cx)));
    }
    panel.update(cx, |p, _| p.moves_no_more());
}

/// The most that the panel can fill: the width in the settings and the height of the mockup, but no more than fits on the smallest monitor, because
/// the compositor decides where the window goes. Both grow with the letters, so that as much fits into a line.
fn room(keys: Option<&Keys>, wanted: &config::Window, cx: &App) -> Size<Pixels> {
    let mut screens: Vec<_> = keys.iter().flat_map(|k| k.screens()).map(|(w, h)| size(px(w as f32), px(h as f32))).collect();
    if screens.is_empty() {
        // Too small when the scale isn't a whole number, because GPUI rounds it up.
        screens = cx.displays().iter().map(|d| d.bounds().size).filter(|s| s.height > px(0.)).collect();
    }
    let fit = |most: f32, side: fn(&Size<Pixels>) -> Pixels, around: f32| {
        let least = screens.iter().map(|s| f32::from(side(s)) - around).fold(most * zoom(), f32::min);
        px(least.max(200.).floor())
    };
    let above = if wanted.place == Place::Top { BAR } else { MARGIN };
    size(fit(wanted.width as f32, |s| s.width, 2. * MARGIN), fit(HEIGHT, |s| s.height, above + MARGIN))
}

/// What is above the panel in its window: room for the shadow, or at the top of the screen for a bar, where the shadow has enough of that.
fn above(place: Place) -> Pixels {
    if place == Place::Top { px(BAR) } else { look::px(EDGE) }
}

fn with_edge(panel: Size<Pixels>, place: Place) -> Size<Pixels> {
    size(panel.width + look::px(2. * EDGE), panel.height + above(place) + look::px(EDGE))
}

/// Opens the window, or puts the text into the one that is there. What a window that opens shall have in its prompt comes with the first keys.
pub fn show(panel: &Entity<Panel>, turn: u32, text: Option<String>, cx: &mut App) {
    hide(panel, turn, cx); // It would lie below the new surface of `keys`.
    let (handle, wanted) = (panel.read(cx).window.as_ref().map(|w| w.handle), panel.read(cx).wanted.now() == turn);
    if handle.is_none()
        && let Some(text) = text
    {
        panel.update(cx, |p, _| p.early.push((turn, Came::Text(text))));
        return show(panel, turn, None, cx);
    }
    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, cx| {
            panel.update(cx, |p, cx| {
                if let Some(text) = text {
                    p.put(text, window, cx)
                }
            })
        });
        return;
    }
    // It is hidden again, or even shown again, and the event that says so is on its way.
    if !wanted {
        // The program was started to show it, so nothing has loaded the graphics.
        if !panel.read(cx).loaded && !is_there(panel.read(cx).wanted.now()) {
            warm_up(panel, cx);
        }
        return panel.update(cx, |p, _| p.left());
    }
    let (opening, keyboard) = panel.update(cx, |p, _| {
        p.loaded = true;
        if p.opening {
            p.next = Some(turn);
        }
        (std::mem::replace(&mut p.opening, true), p.keyboard)
    });
    if opening {
        return;
    }
    let config = panel.read(cx).engine.config();
    let (panel_size, place) = (room(panel.read(cx).keys.as_ref(), &config.window, cx), config.window.place);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: with_edge(panel_size, place) })),
        titlebar: None,
        is_resizable: false,
        inactive_frame_interval: None,
        window_background: WindowBackgroundAppearance::Transparent,
        // The window always has the largest size the panel may get, and no edge, so that the compositor centers it. The panel grows
        // inside without a word to the compositor, and its top stays where it is. At the top of the screen it has that edge.
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: NAME.into(),
            layer: Layer::Overlay,
            anchor: if place == Place::Top { Anchor::TOP } else { Anchor::empty() },
            exclusive_zone: Some(px(-1.)),
            keyboard_interactivity: keyboard,
            ..Default::default()
        }),
        ..Default::default()
    };
    let view = panel.clone();
    crate::trace(&format!("opening {turn}"));
    let task = cx.open_window(options, move |window, cx| {
        view.update(cx, |p, cx| p.opened(turn, (panel_size, place), window, cx));
        view
    });
    let panel = panel.clone();
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let (old, next) = panel.update(cx, |p, _| {
                p.opening = false;
                if let Err(e) = &result {
                    launcher_core::complain(format!("can't open the window: {e:#}"));
                    p.window = None;
                    p.unwanted(turn);
                    p.left();
                }
                (p.window.as_ref().filter(|w| w.turn != p.wanted.now()).map(|w| w.handle), p.next.take())
            });
            if let Some(handle) = old {
                let _ = handle.update(cx, |_, window, cx| panel.update(cx, |p, cx| p.close(window, cx)));
            }
            if let Some(turn) = next {
                show(&panel, turn, None, cx);
            }
        });
    })
    .detach();
}

/// The first window of a program loads the graphics driver, the fonts and the shaders, which can take seconds. So this one, a pixel
/// without color below everything else, comes and goes at the start, and the first real one is as quick as the others.
pub fn warm_up(panel: &Entity<Panel>, cx: &mut App) {
    struct Warm;
    impl Render for Warm {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let text = |font, weight| div().font_family(font).font_weight(weight).child("App ›");
            let weights = [FontWeight::NORMAL, FontWeight::MEDIUM, FontWeight::SEMIBOLD];
            div().size_full().opacity(0.).children(weights.map(|w| text(sans(), w))).children(weights.map(|w| text(mono(), w)))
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
    let keys = panel.update(cx, |p, _| {
        p.loaded = true;
        p.keys.clone()
    });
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
        wanted: Arc<Wanted>,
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
            earlier: vec![],
            loaded: false,
            opening: false,
            next: None,
            window: None,
            moving: None,
            text: String::new(),
            search: 0,
            answered: 0,
            whole: false,
            items: vec![],
            below: Below::Nothing,
            selected: None,
            picked: false,
            marked: Marked::default(),
            blind: false,
            asked: key::Asked::default(),
            drawn: (0, vec![]),
            filled: None,
            waiting: vec![],
            sent: false,
            emptying: None,
            pins: vec![],
            status: Statuses::default(),
            searches: Searches::default(),
            pin: None,
            history: vec![],
            recalled: None,
            log: Log::new(vec![], true),
            fold: Fold::at_start(),
            short: Short::default(),
            troubles: Troubles::default(),
            untold: Untold::default(),
            high: Rc::default(),
            steady: None,
            entry: None,
            example: None,
            copied: None,
            menu: None,
            page: None,
            behind: None,
            page_left_once: false,
            dialog: Dialog::default(),
            loading: false,
            #[cfg(debug_assertions)]
            slow: Duration::ZERO,
        };
        panel.load_older(cx);
        panel.load_history(cx);
        panel.untold_read(cx);
        panel.ask("");
        panel
    }

    // ---------- the window ----------

    fn opened(&mut self, turn: u32, (size, place): (Size<Pixels>, Place), window: &mut Window, cx: &mut Context<Self>) {
        crate::trace(&format!("opened {turn}"));
        let moved = self.moving.take().is_some();
        if self.wayland.is_none() {
            self.wayland = Wayland::new(window);
        }
        window.set_rem_size(look::px(16.));
        let shape = self.wayland.as_ref().and_then(|w| Shape::new(w, window)).map(|s| Rc::new(RefCell::new(s)));
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(self.placeholder()));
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
                    crate::trace(&format!("active {}", open.turn));
                    open.had_focus = true;
                    this.settle(window, cx);
                } else if open.had_focus {
                    this.hide(window, cx);
                }
            }),
        ];
        #[cfg(debug_assertions)]
        if !self.slow.is_zero() {
            crate::trace("still opening");
            std::thread::sleep(self.slow);
        }
        while let Ok(found) = self.finds.try_recv() {
            self.heard(found, None, cx);
        }
        // Usually the text comes first, and then the prompt needs only one search.
        let mut first = std::mem::take(&mut self.early).into_iter().peekable();
        let text = match first.next_if(|f| f.0 == turn && self.earlier.is_empty() && matches!(f.1, Came::Text(_))) {
            Some((_, Came::Text(text))) => Some(text),
            _ => None,
        };
        if text.is_some() {
            self.make_room(cx);
        }
        self.window = Some(Open {
            handle: window.window_handle(),
            turn,
            input,
            shape,
            results: UniformListScrollHandle::new(),
            size,
            place,
            had_focus: false,
            settled: false,
            pointer: None,
            pointing: false,
            _subscriptions: subscriptions,
        });
        if !moved {
            self.log.fresh();
            self.fold.log_mut().into_iter().for_each(Log::fresh);
        }
        self.short.begin(self.engine.config().window.log, &self.log); // Does nothing after a move.
        self.watch_scrolling(&self.listed().list, cx);
        self.fold_try(cx);
        if let Some(apps) = self.icons.prepared(self.search) {
            self.pins = apps; // The first window has them in its first picture.
        }
        if self.dialog.tell_shown() && !moved {
            self.engine.opened();
        }
        if moved && text.is_none() {
            self.put_back(window, cx);
        } else {
            self.fill(text.as_deref().unwrap_or_default(), window, cx);
            self.filled = text.map(|_| Instant::now());
        }
        self.page_focus(window, cx);
        if moved {
            // Their timers have ended with the window before. An Enter whose results came in between goes on now.
            if let Some((text, _)) = self.emptying.take() {
                self.empty_soon(text, window, cx);
            }
            self.go_on(window, cx);
        }
        for (of, what) in std::mem::take(&mut self.earlier).into_iter().chain(first) {
            let found = match what {
                Came::Key(key) => Found::Key(of, key),
                Came::Text(text) => Found::Text(of, text),
            };
            self.heard(found, Some(window), cx);
        }
        self.take_found(window, cx);
        if !self.text.trim().is_empty() && self.below == Below::Home && !self.searching() {
            self.below = Below::Nothing; // Nobody has seen the empty prompt.
        }
        if let (Some(wayland), Some(open)) = (&self.wayland, &self.window)
            && let Some(shape) = &open.shape
        {
            let surface = &shape.borrow().surface;
            wayland.tell_when_shown(surface);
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
        #[cfg(debug_assertions)]
        if !open.settled && !self.slow.is_zero() {
            crate::trace("held back");
            std::thread::sleep(self.slow);
        }
        // One that is out of date gets no keyboard: the next one needs it.
        if self.wanted.now() != open.turn || std::mem::replace(&mut open.settled, true) {
            return;
        }
        if let Some(keys) = &self.keys {
            keys.settle(open.turn);
            crate::trace(&format!("settled {}", open.turn));
        }
        self.filled = self.filled.map(|_| Instant::now()); // Only now can anybody read it.
        self.take_found(window, cx);
    }

    /// Text from `launcher show <text>` takes the place of what is there. It has to wait for what came before it: an Enter that still needs results is for
    /// the old text, and keys for a page are on their way to it (`catch`).
    fn put(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.waiting.is_empty() {
            return self.waiting.push(Came::Text(text));
        }
        if self.awake() {
            let me = cx.weak_entity();
            return window.defer(cx, move |window, cx| {
                let _ = me.update(cx, |p, cx| {
                    p.make_room(cx);
                    p.refill(&text, window, cx)
                });
            });
        }
        self.refill(&text, window, cx);
    }

    /// The launcher has put a text into the prompt, and nobody can have read it yet, nor has typed anything after it.
    fn unread(&self) -> bool {
        self.filled.is_some_and(|at| at.elapsed() < READ || self.window.as_ref().is_some_and(|w| !w.settled))
    }

    /// Text is coming for the prompt, so a page can't keep the keyboard.
    fn make_room(&mut self, cx: &mut Context<Self>) {
        if self.awake() {
            self.page_close(true, None, cx);
        }
    }

    pub(super) fn take_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Ok(found) = self.finds.try_recv() {
            self.heard(found, Some(window), cx);
        }
    }

    fn heard(&mut self, found: Found, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let own = self.window.as_ref().map(|w| w.turn);
        let found = match found {
            Found::Key(turn, key) => Found::Key(self.wanted.goes_on(turn), key),
            Found::Text(turn, text) => Found::Text(self.wanted.goes_on(turn), text),
            other => other,
        };
        match (found, window) {
            (Found::StillThere, _) => self.keys.iter().for_each(Keys::answer),
            (Found::Key(turn, key), Some(window)) if own == Some(turn) => self.caught(&key, window, cx),
            (Found::Text(turn, text), Some(window)) if own == Some(turn) => self.put(text, window, cx),
            // For a window that is still to come. If it has been there already, nobody wants the key any more.
            (Found::Key(turn, key), _) if own.is_none_or(|own| own < turn) => self.early.push((turn, Came::Key(key))),
            (Found::Text(turn, text), _) if own.is_none_or(|own| own < turn) => self.early.push((turn, Came::Text(text))),
            (Found::Key(..) | Found::Text(..), _) => {}
            (Found::Outside(turn), Some(window)) if own == Some(turn) => self.hide(window, cx),
            (Found::Outside(turn), _) => self.unwanted(turn),
        }
    }

    /// The window, if there is one now.
    pub fn handle(&self) -> Option<AnyWindowHandle> {
        self.window.as_ref().map(|w| w.handle)
    }

    pub fn window_there(&self) -> bool {
        self.window.is_some()
    }
    /// The window was hidden for a dialog, and may not come back.
    pub fn left(&mut self) {
        if self.dialog.left(self.window.is_some()) {
            self.engine.closed();
        }
    }
    /// The program ends, perhaps with a dialog still open.
    pub fn over(&mut self) {
        if self.dialog.over(self.window.is_some()) {
            self.engine.closed();
        }
    }

    /// Forgets the keys for windows from before this time.
    fn keep_keys(&mut self, turn: u32) {
        let wanted = &self.wanted;
        [&mut self.earlier, &mut self.early].into_iter().for_each(|keys| keys.retain(|(t, _)| wanted.goes_on(*t) >= turn));
    }

    fn unwanted(&mut self, turn: u32) {
        self.wanted.end(turn);
        self.keep_keys(turn + 1);
        if let Some(keys) = &self.keys {
            keys.release(turn);
        }
        self.moves_no_more();
    }

    fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(turn) = self.window.as_ref().map(|w| w.turn) {
            self.unwanted(turn);
        }
        self.close(window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.window.take() {
            window.remove_window();
            self.page_without_window();
            if self.wanted.moved(open.turn) {
                self.moving = Some(open.turn);
            } else {
                self.forget();
            }
            if let Some(w) = &self.wayland {
                w.drain();
            }
            cx.notify();
        }
    }

    /// The window is hidden. The next one begins anew.
    fn forget(&mut self) {
        self.moving = None;
        (self.emptying, self.sent) = (None, false);
        self.text.clear();
        self.items.clear();
        self.below = Below::Nothing;
        self.waiting.clear();
        (self.pin, self.entry, self.example, self.copied, self.menu) = (None, None, None, None, None);
        self.status.fresh();
        self.short = Short::default();
        self.steady = None;
        self.search_end();
        self.page_hidden();
        if self.dialog.tell_hidden() {
            self.engine.closed();
        }
    }

    /// The window has lost the keyboard to the one that takes its place, or will.
    pub fn moves(&self) -> bool {
        self.window.as_ref().is_some_and(|w| self.wanted.moved(w.turn))
    }
    /// The launcher was hidden while its window moved, and perhaps shown again since.
    fn moves_no_more(&mut self) {
        if self.moving.is_some_and(|turn| !self.wanted.moved(turn)) {
            self.forget();
        }
    }

    fn event(&mut self, event: Event, mut window: Option<&mut Window>, cx: &mut Context<Self>) {
        match event {
            Event::Results { search, items, whole } => self.results(search, items, whole, window, cx),
            Event::Entry(entry) => {
                self.search_entry(&entry);
                self.fold.entry(&entry, &self.log);
                self.short.entry(&entry);
                // One that is brought back from a backup has failed long ago.
                let ran = self.log.find(entry.id).is_ok_and(|at| self.log.entries[at].state == State::Running);
                // Whoever has the whole log is told by that.
                if ran && self.engine.config().window.log != Shown::Whole {
                    self.troubles.entry(&entry, self.engine.failed_privately(entry.id));
                }
                if entry.state != State::Running || !entry.blocks.is_empty() {
                    self.steady_until(entry.id);
                }
                self.log.entry(Arc::unwrap_or_clone(entry))
            }
            Event::Lines { id, block, lines, dropped, replaced } => {
                self.steady_until(id);
                self.logs().for_each(|l| l.lines(id, block, lines.clone(), dropped, replaced))
            }
            Event::Removed(id) => {
                let next = self.entry.filter(|e| e.0 == id).and_then(|_| self.listed().find(id).ok());
                self.logs().for_each(|l| l.remove(id));
                self.short.read(&self.log);
                self.troubles.removed(id);
                if let Some(next) = next {
                    self.entry = None;
                    self.choose_entry(next.min(self.listed().entries.len().saturating_sub(1)), cx);
                }
            }
            Event::Cleared => {
                self.entry = None;
                self.logs().for_each(Log::clear);
                self.troubles.cleared();
                self.unfold(cx); // The user has emptied it, or brought another one back, and wants to see that.
            }
            Event::Filter(filter) => self.search_kept(filter, cx),
            Event::Fill(text) => {
                if !self.waiting.is_empty() {
                    self.waiting.push(Came::Text(text));
                } else if let Some(window) = window {
                    self.refill(&text, window, cx);
                }
            }
            Event::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Event::Page(_) | Event::Card { .. } | Event::ClosePage { .. } => self.page_changed(event, window, cx),
            Event::Status(all) => {
                self.troubles.set(&all);
                self.status.set(&all, &self.engine.config().window)
            }
            Event::Config(config) => {
                self.reshow(window.as_deref_mut(), cx);
                self.restyle(&config, window, cx)
            }
            _ => return, // The others don't get here: `event` above or main.rs has dealt with them.
        }
        self.untold_keep(cx);
        cx.notify();
    }

    /// The settings may say something else now about what an empty prompt shows.
    fn reshow(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        (self.pin, self.example) = (None, None);
        let shown = self.engine.config().window.log;
        if shown == Shown::Whole {
            self.troubles.cleared();
        }
        if self.short.change(shown, &self.log) {
            self.entry = None;
            self.log.fresh();
            self.watch_scrolling(&self.listed().list, cx);
        }
        if let (Some(open), Some(window)) = (&self.window, window) {
            let (input, text) = (open.input.clone(), self.placeholder());
            input.update(cx, |input, cx| input.set_placeholder(text, window, cx));
        }
    }

    /// The grey text in an empty prompt.
    fn placeholder(&self) -> &'static str {
        if self.engine.config().window.hints { "App, command or sum" } else { "" }
    }

    /// Those in the row below the empty prompt.
    pub fn apps(&self) -> &[Item] {
        if self.engine.config().window.apps == Apps::Off { &[] } else { &self.pins }
    }
    pub fn example_app(&self) -> Option<&Item> {
        self.pins.first()
    }

    /// New settings. With other letters or another width the window has another size, and the rows of the log have another height.
    fn restyle(&mut self, config: &Config, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let letters = look::apply(config, cx);
        let most = room(self.keys.as_ref(), &config.window, cx);
        // One that moves is about to go.
        let there = self.window.as_mut().filter(|w| !self.wanted.moved(w.turn));
        if !letters && there.as_ref().is_none_or(|w| w.size == most) {
            return;
        }
        if let (Some(open), Some(window)) = (there, window) {
            open.size = most;
            window.set_rem_size(look::px(16.));
            window.resize(with_edge(most, open.place));
        }
        self.logs().for_each(|l| l.list.remeasure());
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
        if self.text.trim().is_empty() {
            self.items.clear(); // Or the next letter would bring them back until it has some of its own.
        }
        self.below = self.below.next(self.text.trim().is_empty() || self.searching(), false);
        self.search_typed(cx);
        self.picked = false;
        self.selected = first(&self.items);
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

    /// Width and height of every screen.
    pub fn screens(&self) -> Vec<(i32, i32)> {
        self.keys.as_ref().map(Keys::screens).unwrap_or_default()
    }

    /// The most that the panel can fill.
    pub fn room(&self) -> Size<Pixels> {
        self.window.as_ref().map(|w| w.size).unwrap_or_default()
    }

    /// Text that isn't the user's own. What was to happen to the one before doesn't happen to it, also if it is the same, and Enter doesn't count until
    /// it can have been read.
    fn refill(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        (self.emptying, self.sent) = (None, false);
        self.fill(text, window, cx);
        self.filled = Some(Instant::now());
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

    /// After the window has moved: its prompt is new, and what was in it isn't.
    fn put_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.window.as_ref().filter(|_| !self.text.is_empty()) {
            let text = self.text.clone(); // For `changed` nothing has.
            open.input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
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
        // More results for the same text: stay on the item that was chosen. With an order of the user's own, slow ones may come in above the one
        // that is marked, and Enter does what the user has seen marked.
        let ordered = !self.engine.config().window.order.is_empty();
        let stays = |item: &&Item| self.picked || ordered && self.marked.read(search, &item.id, Instant::now());
        let chosen = self.selected.filter(|_| self.answered == search).and_then(|i| self.items.get(i)).filter(stays).map(|i| i.id.clone());
        let same = |i: &usize| self.items.get(*i).map(|o| &o.id) == items.get(*i).map(|n| &n.id);
        self.drawn.1.retain(|(i, _)| same(i));
        self.items = items;
        let kept = chosen.and_then(|id| self.items.iter().position(|i| i.id == id));
        self.picked &= kept.is_some(); // Never because of the order: a search of the web has to be chosen by the user.
        self.selected = kept.or_else(|| first(&self.items));
        if self.answered != search
            && let Some(open) = &self.window
        {
            open.results.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.answered = search;
        self.whole |= whole;
        self.below = self.below.next(self.searching(), self.whole || !self.items.is_empty());
        if let Some(window) = window {
            self.go_on(window, cx);
        }
    }

    /// A line was run: the prompt is empty again and the log shows what comes of it.
    fn ran(&mut self, line: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.engine.keeps(&line) {
            self.history.retain(|l| *l != line);
            self.history.insert(0, line);
        }
        self.recalled = None;
        self.steady(cx);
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
        let run = move || engine.activate(&item, which, Activation { token: token.and_then(|t| t()), press, outside: false });
        cx.background_executor().spawn(async move { run() }).detach();
        match action {
            Action::Run(line) => self.ran(line, window, cx),
            Action::Activate(_) if answer => {}
            // The window usually hides now. If not, the prompt is ready for the next line.
            Action::Activate(_) => self.empty_soon(self.text.clone(), window, cx),
            Action::Fill(_) | Action::Copy(_) => {}
        }
    }

    fn empty_soon(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let sent = text.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.emptying = None;
                if this.text.is_empty() {
                    this.sent = false;
                }
                if this.text == sent && !sent.is_empty() {
                    this.fill("", window, cx);
                }
            });
        });
        self.emptying = Some((text, task));
    }

    /// Since when this row has been on the screen.
    fn drawn(&self, row: usize) -> Option<Instant> {
        self.drawn.1.iter().find(|d| self.drawn.0 == self.search && d.0 == row).map(|d| d.1)
    }

    /// Whether the user can have read this row.
    fn read(&self, row: usize) -> bool {
        !self.blind && self.drawn(row).is_some_and(|since| since.elapsed() >= READ)
    }

    /// Puts an example into the prompt, and starts nothing. Neither does a second Enter or click that comes too soon.
    pub fn take_example(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.fill(text, window, cx);
        self.filled = Some(Instant::now());
    }

    // ---------- the log ----------

    pub fn choose_entry(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(e) = self.listed().entries.get(at) {
            self.entry = Some((e.id, None));
            (self.pin, self.copied) = (None, None);
            self.listed_mut().reveal(at, None);
        }
        if at + 5 > self.listed().entries.len() {
            self.load_older(cx);
        }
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

    pub fn load_older(&mut self, cx: &mut Context<Self>) {
        let enough = self.folded() || self.short.log().is_some() && !self.log.entries.is_empty();
        if self.search_on(cx) || enough || self.loading || !self.log.more {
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
                this.short.read(&this.log);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn watch_scrolling(&self, list: &ListState, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        list.set_scroll_handler(move |event, _, cx| {
            let near_end = event.visible_range.end + 30 > event.count;
            let _ = me.update(cx, |this, cx| {
                this.listed_mut().follow = None;
                if near_end {
                    this.load_older(cx);
                }
            });
        });
    }
}

/// The result to begin with. None when the best one waits to be chosen by hand: Enter then runs the line, and nothing further down.
fn first(items: &[Item]) -> Option<usize> {
    items.first().filter(|i| i.kind != Kind::Web && i.choice != Choice::ByHand).map(|_| 0)
}

/// The result that is highlighted on the screen: of which search, which one, and since when. It may move to another place meanwhile.
#[derive(Default)]
struct Marked(Option<(u64, String, Instant)>);

impl Marked {
    fn drawn(&mut self, search: u64, id: &str, now: Instant) {
        if self.since(search, id).is_none() {
            self.0 = Some((search, id.into(), now));
        }
    }
    /// Whether the user can have read it.
    fn read(&self, search: u64, id: &str, now: Instant) -> bool {
        self.since(search, id).is_some_and(|since| now.duration_since(since) >= READ)
    }
    fn since(&self, search: u64, id: &str) -> Option<Instant> {
        self.0.as_ref().filter(|m| m.0 == search && m.1 == id).map(|m| m.2)
    }
}

/// Counts only when it can have been read: it sends something away, or does what can't be undone.
fn careful(item: &Item) -> bool {
    item.kind == Kind::Web || item.choice == Choice::Careful
}

/// Whether an entry came from someone other than the user, and who.
pub fn author(source: &Source) -> Option<String> {
    match source {
        Source::User => None,
        Source::Timer => Some("timer".into()),
        Source::App { name, .. } => Some(name.clone()),
        Source::Plugin { id, why } if why.is_empty() => Some(id.clone()),
        Source::Plugin { id, why } => Some(format!("{id}, {why}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{Below, Marked, READ, first}; // Not everything: the toolkit has a `test` of its own.
    use launcher_core::{Action, Choice, Icon, Item, Kind};
    use std::time::{Duration, Instant};

    fn item(kind: Kind, choice: Choice) -> Item {
        Item {
            id: String::new(),
            title: String::new(),
            subtitle: String::new(),
            icon: Icon::None,
            kind,
            matched: vec![],
            score: 0,
            action: Action::Fill(String::new()),
            more: vec![],
            choice,
            provider: String::new(),
        }
    }

    #[test]
    fn a_marked_result_is_read_after_a_moment_wherever_it_is() {
        let (mut marked, start) = (Marked::default(), Instant::now());
        let soon = start + READ - Duration::from_millis(1);
        assert!(!marked.read(1, "firefox", start + READ), "never drawn");
        marked.drawn(1, "firefox", start);
        assert!(!marked.read(1, "firefox", soon));
        marked.drawn(1, "firefox", soon);
        assert!(marked.read(1, "firefox", start + READ), "the next frame doesn't begin anew");
        assert!(!marked.read(1, "files", start + READ));
        assert!(!marked.read(2, "firefox", start + READ), "another text");
        marked.drawn(1, "files", soon);
        marked.drawn(1, "firefox", start + READ);
        assert!(!marked.read(1, "firefox", start + READ), "another one was marked in between");
    }

    #[test]
    fn what_is_below_the_prompt_stays_until_there_are_results() {
        let typed = Below::Home.next(false, false);
        assert_eq!(typed, Below::Home, "after the first letter");
        assert_eq!(typed.next(false, true), Below::Results);
        assert_eq!(Below::Results.next(false, false), Below::Results, "the next letter keeps those of the one before");
        assert_eq!(Below::Results.next(true, false), Below::Home, "but the empty prompt doesn't wait");
        assert_eq!(
            [Below::Nothing.next(false, false), Below::Nothing.next(false, true)],
            [Below::Nothing, Below::Results],
            "opened with a text"
        );
    }

    /// What was typed may be a password, so it goes to a search engine only when the user has chosen that row.
    #[test]
    fn a_search_of_the_web_is_never_chosen_by_itself() {
        let (web, app) = (item(Kind::Web, Choice::default()), item(Kind::App, Choice::default()));
        assert_eq!(first(std::slice::from_ref(&web)), None);
        assert_eq!(first(&[web.clone(), app.clone()]), None, "nor is what lies below it");
        assert_eq!(first(&[app, web]), Some(0));
        assert_eq!(first(&[item(Kind::App, Choice::ByHand)]), None);
        assert_eq!(first(&[]), None);
    }
}
