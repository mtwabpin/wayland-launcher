//! Lines above the log that stay until whoever sent them takes them back: "Backup is running", "2 updates". Only an empty prompt shows them.
use crate::home;
use crate::look::{Look, mono, px};
use crate::panel::Panel;
use gpui_kit::{prelude::*, *};
use launcher_core::{Action, Icon, Item, Kind, Status};

/// More of them would push the log away. The last line says how many are missing, and a click on it shows them.
const MOST: usize = 3;

#[derive(Default)]
pub struct Statuses {
    all: Vec<Status>,
    /// Whose line the keys are about.
    chosen: Option<(String, String)>,
    /// The user wants to see all of them, until the window hides.
    whole: bool,
}

impl Statuses {
    /// What the launcher itself has to say is in `trouble.rs`.
    pub fn set(&mut self, all: &[Status]) {
        self.all = all.iter().filter(|s| !s.trouble).cloned().collect();
        if self.at().is_none() {
            self.chosen = None;
        }
    }

    /// For a window that hides.
    pub fn fresh(&mut self) {
        (self.chosen, self.whole) = (None, false);
    }

    pub fn any(&self) -> bool {
        !self.all.is_empty()
    }

    fn shown(&self) -> &[Status] {
        &self.all[..if self.whole { self.all.len() } else { self.all.len().min(MOST) }]
    }

    fn at(&self) -> Option<usize> {
        let (provider, id) = self.chosen.as_ref()?;
        self.shown().iter().position(|s| s.provider == *provider && s.id == *id && s.action.is_some())
    }

    /// Chooses the next line that does something, or without a chosen one the first or the last of them. False: there is none in this direction.
    pub fn step(&mut self, down: bool) -> bool {
        let at = self.at();
        let shown = self.shown();
        let some = |i: &usize| shown[*i].action.is_some();
        let to = match down {
            true => (at.map_or(0, |at| at + 1)..shown.len()).find(some),
            false => (0..at.unwrap_or(shown.len())).rev().find(some),
        };
        self.chosen = to.map(|i| (shown[i].provider.clone(), shown[i].id.clone()));
        to.is_some()
    }

    pub fn is_chosen(&self) -> bool {
        self.at().is_some()
    }
}

fn item(status: &Status, action: Action) -> Item {
    Item {
        id: status.id.clone(),
        title: status.line.text(),
        subtitle: String::new(),
        icon: Icon::None,
        kind: Kind::Plugin,
        matched: vec![],
        score: 0,
        action,
        more: vec![],
        choice: Default::default(),
        provider: status.provider.clone(),
    }
}

impl Panel {
    /// A key while one of the lines is chosen. False: it is for the prompt, and no line is chosen any longer.
    pub fn status_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.status.at() else { return false };
        match key {
            "up" => drop(self.status.step(false)),
            // Below the last one is the log.
            "down" => return self.status.step(true),
            "escape" => self.status.chosen = None,
            "enter" => self.status_take(at, window, cx),
            _ => {
                self.status.chosen = None;
                return false;
            }
        }
        true
    }

    fn status_take(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((status, action)) = self.status.shown().get(at).and_then(|s| Some((s, s.action.clone()?))) {
            let item = item(status, action);
            self.status.chosen = None;
            self.activate(item, 0, window, cx);
        }
    }

    pub fn status_lines(&self, look: &Look, cx: &mut Context<Self>) -> Option<Div> {
        let (shown, at) = (self.status.shown(), self.status.at());
        let line = |(i, status): (usize, &Status)| {
            let (provider, id) = (status.provider.clone(), status.id.clone());
            let line = quiet(&format!("status {provider} {id}"), look)
                .child(div().flex_1().min_w_0().truncate().child(home::text(&status.line, look)))
                .child(div().flex_none().font_family(mono()).text_size(px(13.)).child(status.id.clone()));
            if status.action.is_none() {
                return line;
            }
            line.role(Role::Button)
                .aria_label(status.line.text())
                .aria_selected(at == Some(i))
                .cursor_pointer()
                .when(at == Some(i), |l| l.bg(look.surface))
                .when(self.pointing(), |l| l.hover(|l| l.bg(look.hover)))
                // Not by its number: another one may have gone away while the button was down.
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(at) = this.status.shown().iter().position(|s| s.provider == provider && s.id == id) {
                        this.status_take(at, window, cx);
                    }
                }))
        };
        let lines: Vec<_> = shown.iter().enumerate().map(line).collect();
        let missing = self.status.all.len() - shown.len();
        let more = (missing > 0).then(|| {
            quiet("more statuses", look)
                .role(Role::Button)
                .cursor_pointer()
                .child(format!("and {missing} more"))
                .when(self.pointing(), |l| l.hover(|l| l.bg(look.hover)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.status.whole = true;
                    cx.notify();
                }))
        });
        (!lines.is_empty()).then(|| div().px(px(18.)).pb(px(10.)).children(lines).children(more))
    }
}

fn quiet(id: &str, look: &Look) -> Stateful<Div> {
    div()
        .id(SharedString::from(id.to_string()))
        .flex()
        .items_baseline()
        .gap(px(10.))
        .mx(px(-10.))
        .px(px(10.))
        .py(px(3.))
        .rounded(px(10.))
        .text_size(px(14.))
        .line_height(px(21.))
        .text_color(look.dim)
}

#[cfg(test)]
mod tests {
    use super::Statuses; // Not everything: the toolkit has a `test` of its own.
    use launcher_core::{Action, Line, Status};

    /// "a" does nothing, "A" does something.
    fn some(ids: &str) -> Vec<Status> {
        let one = |c: char| Status {
            provider: "plugins".into(),
            id: c.to_string(),
            line: Line::plain("x"),
            action: c.is_uppercase().then(|| Action::Run("x".into())),
            trouble: false,
        };
        ids.chars().map(one).collect()
    }

    #[test]
    fn what_the_launcher_says_is_no_line_of_a_plugin() {
        let mut lines = Statuses::default();
        let mut all = some("ab");
        all[0].trouble = true;
        lines.set(&all);
        assert_eq!(lines.shown().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn keys_choose_only_what_does_something() {
        let mut lines = Statuses::default();
        assert!(!lines.step(true) && !lines.step(false));
        lines.set(&some("aBCdE"));
        let chosen = |l: &Statuses| l.at().map(|i| l.shown()[i].id.clone()).unwrap_or_default();
        assert!(lines.step(true) && chosen(&lines) == "B");
        assert!(lines.step(true) && chosen(&lines) == "C");
        assert!(!lines.step(true) && !lines.is_chosen(), "E isn't shown");
        assert!(lines.step(false) && chosen(&lines) == "C", "from below");
        // Others come and go, and the same one stays chosen.
        lines.set(&some("C"));
        assert_eq!(chosen(&lines), "C");
        lines.set(&some("Bc"));
        assert!(!lines.is_chosen(), "it does nothing any more");
        lines.set(&some("aBCdE"));
        lines.whole = true;
        assert!(lines.step(false) && chosen(&lines) == "E");
        lines.fresh();
        assert_eq!((lines.is_chosen(), lines.shown().len()), (false, 3));
    }
}
