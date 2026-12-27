//! What an empty log shows instead, if the user wants hints: a few lines to begin with. A click or Enter puts one into the prompt, where its results say what it does.
use crate::log::Log;
use crate::look::{Look, mono, px};
use crate::panel::Panel;
use gpui_kit::{prelude::*, *};
use launcher_core::{CommandInfo, Item};

/// What to type, and what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct Example(pub String, pub &'static str);

/// None before the log has been read, or when there is something in it.
pub fn examples(log: &Log, app: Option<&Item>, commands: &[CommandInfo]) -> Vec<Example> {
    if log.more || !log.entries.is_empty() {
        return vec![];
    }
    let app = app.map(|app| Example(app.title.clone(), "opens an app, a few letters are enough"));
    let known = |(name, what): &(&str, &'static str)| commands.iter().any(|c| c.name == *name).then(|| Example(name.to_string(), *what));
    let some = [("wallpaper", "changes the picture behind your windows"), ("help", "shows everything you can type")];
    app.into_iter().chain([Example("12 * 7.5".into(), "works something out")]).chain(some.iter().filter_map(known)).collect()
}

#[derive(Debug, PartialEq)]
pub enum Did {
    /// The key isn't about the examples.
    Pass,
    /// Another one is chosen, or none.
    Choose(Option<usize>),
    /// Into the prompt with the chosen one.
    Take,
}

/// A key while one of the examples is chosen.
pub fn key(at: usize, of: usize, key: &str) -> Did {
    match key {
        _ if at >= of => Did::Pass,
        "down" => Did::Choose(Some((at + 1).min(of - 1))),
        "up" => Did::Choose(at.checked_sub(1)),
        "escape" => Did::Choose(None),
        "enter" => Did::Take,
        _ => Did::Pass,
    }
}

impl Panel {
    pub fn examples(&self) -> Vec<Example> {
        if self.folded() || !self.engine.config().window.hints {
            return vec![];
        }
        examples(&self.log, self.example_app(), &self.engine.commands())
    }

    pub fn empty(&self, look: &Look, cx: &mut Context<Self>) -> AnyElement {
        let line = |(i, Example(text, what)): (usize, Example)| {
            let own = text.clone();
            div()
                .id(("example", i))
                .role(Role::Button)
                .aria_label(text.clone())
                .aria_description(what)
                .aria_selected(self.example == Some(i))
                .flex()
                .items_center()
                .gap(px(10.))
                .mx(px(-10.))
                .px(px(10.))
                .py(px(4.))
                .rounded(px(10.))
                .line_height(px(21.))
                .cursor_pointer()
                .when(self.example == Some(i), |l| l.bg(look.surface))
                .when(self.pointing(), |l| l.hover(|l| l.bg(look.hover)))
                .child(div().font_family(mono()).text_size(px(14.)).text_color(look.accent).child("›"))
                .child(div().flex_none().w(px(170.)).truncate().font_family(mono()).text_size(px(14.)).child(text))
                .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(look.dim).child(what))
                .on_click(cx.listener(move |this, _, window, cx| this.take_example(&own, window, cx)))
        };
        let lines: Vec<_> = self.examples().into_iter().enumerate().map(line).collect();
        let text = match lines.is_empty() {
            true => "The log is empty. What you run shows up here.",
            false => "The log is empty. What you run shows up here. To begin with:",
        };
        let text = div().text_color(look.dim).when(!lines.is_empty(), |t| t.pb(px(6.))).child(text);
        div().px(px(18.)).pb(px(18.)).child(text).children(lines).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{CommandInfo, Did, Item, Log, examples, key}; // Not everything: the toolkit has a `test` of its own.
    use launcher_core::{Action, Entry, Kind, Source, State};

    fn app(title: &str) -> Item {
        let (id, action) = (format!("{title}.desktop"), Action::Fill(String::new()));
        Item {
            id,
            title: title.into(),
            subtitle: String::new(),
            icon: launcher_core::Icon::None,
            kind: Kind::App,
            matched: vec![],
            score: 0,
            action,
            more: vec![],
            choice: Default::default(),
            provider: "apps".into(),
        }
    }

    fn texts(log: &Log, pins: &[Item], commands: &[&str]) -> Vec<String> {
        let info = |name: &&str| CommandInfo { name: name.to_string(), usage: String::new(), about: String::new() };
        examples(log, pins.first(), &commands.iter().map(info).collect::<Vec<_>>()).into_iter().map(|e| e.0).collect()
    }

    #[test]
    fn only_what_is_there_and_only_while_the_log_is_empty() {
        let mut log = Log::new(vec![], true);
        let (pins, all) = ([app("Zebra"), app("Quagga")], ["clear", "help", "wallpaper"]);
        assert!(texts(&log, &pins, &all).is_empty(), "nobody knows yet whether the log is empty");
        log.older(vec![], false);
        assert_eq!(texts(&log, &pins, &all), ["Zebra", "12 * 7.5", "wallpaper", "help"]);
        assert_eq!(texts(&log, &[], &["help"]), ["12 * 7.5", "help"]);

        log.entry(Entry { id: 1, at: 0, input: "help".into(), source: Source::User, state: State::Done, blocks: vec![] });
        assert!(texts(&log, &pins, &all).is_empty());
        log.clear();
        assert_eq!(texts(&log, &pins, &all).len(), 4, "they come back");
    }

    #[test]
    fn keys_lead_through_them() {
        assert_eq!([key(0, 4, "down"), key(3, 4, "down")], [Did::Choose(Some(1)), Did::Choose(Some(3))]);
        assert_eq!([key(2, 4, "up"), key(0, 4, "up"), key(2, 4, "escape")], [Did::Choose(Some(1)), Did::Choose(None), Did::Choose(None)]);
        assert_eq!([key(1, 4, "enter"), key(1, 4, "a"), key(1, 4, "tab")], [Did::Take, Did::Pass, Did::Pass]);
        assert_eq!([key(0, 0, "enter"), key(2, 1, "down")], [Did::Pass, Did::Pass], "they went away meanwhile");
    }
}
