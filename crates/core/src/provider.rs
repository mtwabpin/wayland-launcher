//! How a part of the launcher adds commands and search results.
use crate::entry::{Block, Line, Tone};
use crate::saved::undo::Keep;
use crate::{Item, engine::Running};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Apps, tools, windows, the plugin host: each is one provider.
///
/// Most calls come from background threads. But `id`, `slow`, `keeps` and `private` are also called on the window's thread, which stands
/// still until they return: so they must be quick and never wait for a disk or another program. `start`, `configure` and `commands` are
/// called for the first time on the thread that makes the engine, and the window comes only after that.
pub trait Provider: Send + Sync + 'static {
    fn id(&self) -> &str;

    /// Called once, before anything else, for providers that write to the log on their own: timers, plugins. Keep the `Weak`.
    fn start(&self, _engine: std::sync::Weak<crate::Engine>) {}
    /// The settings, once after `start` and again after each change.
    fn configure(&self, _config: &Arc<crate::config::Config>) {}

    /// Results for the text in the prompt, best first, for each key press. An empty text means the prompt is empty: return what is worth
    /// showing then, such as the most used apps. Aim for a few milliseconds and stop early when `query.cancelled()`.
    fn search(&self, _query: &Query) -> Vec<Item> {
        vec![]
    }
    /// Which of `config::RESULTS` its searches return, if they never return anything else. While the settings hide all of these, it isn't asked.
    fn finds(&self) -> &'static [&'static str] {
        &[]
    }
    /// True when a search may take longer than 10 ms. The window shows the others first.
    fn slow(&self) -> bool {
        false
    }

    /// Commands by their first word. When the list changes later, call `Engine::refresh_commands`.
    fn commands(&self) -> Vec<CommandInfo> {
        vec![]
    }
    /// What the user can do about a line that nobody runs, as a whole sentence: how to add the plugin for it, or how to switch it on. None if it
    /// means nothing to you either. Only asked about lines that nobody runs, not while the user types, so it may take a moment. A line without a
    /// hint may be a password that was meant for another window, and never reaches the disk: so only answer what you are sure of.
    fn hint(&self, _line: &str) -> Option<String> {
        None
    }
    /// Lines without a command word that this provider runs: "$ ls", "18 * 1.21". Asked in the order the providers were added.
    /// They are kept in the log, so say no to what only looks a little like it.
    fn accepts(&self, _line: &str) -> bool {
        false
    }
    /// False for a line that must not come back with the Up key, such as "poweroff now". It is still in the log. The window asks too, so only
    /// compare text here.
    fn keeps(&self, _line: &str) -> bool {
        true
    }
    /// True for a command that must never reach the disk, not in the history and not in the log, because of what is typed after it. The window
    /// still shows it. The engine asks for each command of a line, also for those behind an alias, and then none of the line is saved.
    fn private(&self, _command: &str) -> bool {
        false
    }
    /// Run a command, on a thread of its own. Return when it is finished; write to `out` meanwhile. An error becomes a red line.
    fn run(&self, _call: &Call, _out: &Output) -> Result<(), String> {
        Err("this can't be run".into())
    }

    /// Enter on an item with `Action::Activate`.
    fn activate(&self, _data: &Value, _activation: &Activation) -> Result<After, String> {
        Err("this can't be opened".into())
    }

    /// The window is about to show. A good moment to look for new apps or to start plugin workers.
    fn opened(&self) {}
    /// The window has hidden itself. Runs beside `opened`, so ask `Engine::visible` what is true now.
    fn closed(&self) {}

    /// What it has between these two times, in milliseconds since 1970, for `agenda`. On a thread that may wait, but not for the internet.
    /// What is open and overdue counts as of now: it comes, with the time it was due, whenever now lies between the two.
    fn due(&self, _from: i64, _to: i64) -> Vec<crate::Due> {
        vec![]
    }
    /// Put what the user would miss into this empty folder, which becomes a part of the backup. The text says what is left out and why, for
    /// the user to read: "The keys for your codes stay in the keyring". Never write a secret there. A database is copied with `VACUUM INTO`.
    fn save(&self, _folder: &std::path::Path) -> Result<Option<String>, String> {
        Ok(None)
    }
    /// What `restore` would find there, for the question before it. Changes nothing, and believes nothing in it.
    fn look(&self, _folder: &std::path::Path) -> Result<Vec<Found>, String> {
        Ok(vec![])
    }
    /// Bring back the pieces with these ids of `look`: what `save` wrote, perhaps an older version, or somebody who has changed it: believe
    /// nothing in it. Either all of it or nothing. The text says what came back: "12 reminders". What isn't restored: permissions of plugins, and
    /// anything that switches on by itself. What no backup may have stays as it is here.
    ///
    /// Before anything changes, write into `keep` what `undo` needs, and then call `Keep::ready`.
    fn restore(&self, _folder: &std::path::Path, _wanted: &[String], _keep: &Keep) -> Result<Option<String>, String> {
        Ok(None)
    }
    /// `from` is what `restore` or `undo` itself has kept. Everything that was replaced is exactly as before, and what was added is gone, unless the
    /// user has changed it since: then it stays, and the text says so. After a crash it is called for something that was done by half or not at
    /// all, so whatever is as before already stays as it is, and needs no room on the disk. None: nothing was different.
    fn undo(&self, _from: &std::path::Path, _keep: &Keep) -> Result<Option<String>, String> {
        // Not None: then the only copy of something would be thrown away, by a stand-in for the part that has kept it.
        Err("this part of the launcher isn't there now".into())
    }
    /// Another part of the launcher asks for something, such as "reminders". None: that isn't mine. The one who asks says who may do that.
    fn answer(&self, _what: &str, _data: &Value) -> Option<Result<Value, String>> {
        None
    }
    /// The numbers that others give away, by name, after each change: "weather.rain" = 0.4. A shader can follow them. Must be quick.
    fn values(&self, _values: &std::collections::BTreeMap<String, f32>) {}

    /// The user did something on a page of this provider. Whoever opens another page as the answer needs the `Activation` for it.
    fn page_event(&self, _page: u64, _event: crate::PageEvent, _activation: &Activation) {}
}

/// A piece of a backup that can come back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub id: String,
    /// "14 aliases"
    pub title: String,
    /// "in place of the 3 that are here"
    pub text: String,
    /// Why this isn't chosen until the user does it. Empty: chosen.
    pub warn: String,
    /// The lines that have no room in `text`, which says how many they are. See `saved::listing`.
    pub more: Vec<String>,
}

pub struct Query {
    pub text: String,
    pub(crate) number: u64,
    pub(crate) round: u64,
    pub(crate) latest: Arc<AtomicU64>,
}

impl Query {
    pub fn new(text: &str) -> Query {
        Query { text: text.into(), number: 0, round: 0, latest: Arc::default() }
    }
    /// Another key was pressed: nobody wants this answer any more.
    pub fn cancelled(&self) -> bool {
        self.latest.load(Ordering::Relaxed) != self.number
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommandInfo {
    pub name: String,
    /// "[<city>]"
    pub usage: String,
    pub about: String,
}

/// One command to run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    /// The whole line, with aliases already replaced.
    pub line: String,
    /// The command word, or empty when the provider accepted the line itself.
    pub name: String,
    pub args: Vec<String>,
    /// Everything after the command word, untouched.
    pub rest: String,
    /// The text of the command before the pipe.
    pub input: Option<String>,
    /// For what this command opens.
    pub activation: Activation,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Activation {
    /// An xdg-activation token, so that the compositor lets the new window have the focus.
    pub token: Option<String>,
    /// Which Enter or click of the user this comes from, for `Page::press`. 0: none.
    pub press: u64,
    /// The line came through the socket, from another program or a key of the compositor. Also with a `press`, nobody has seen it in the prompt
    /// before it ran. What costs money or can't be undone asks once more then.
    pub outside: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    Hide,
    Stay,
}

/// Where a running command writes, and the id of the provider that runs it, or "". Cheap to clone and usable from any thread. Block numbers count from 0 in the order they were added.
#[derive(Clone)]
pub struct Output(pub(crate) Arc<Running>, pub(crate) Arc<str>);

impl Output {
    pub fn text(&self, text: &str) {
        self.block(Block::Text(text.lines().map(Line::plain).collect()));
    }
    pub fn dim(&self, text: &str) {
        self.block(Block::Text(text.lines().map(|l| Line::toned(l, Tone::Dim)).collect()));
    }
    pub fn big(&self, text: &str) {
        self.block(Block::Big(crate::entry::clean(text)));
    }
    /// Several providers can write into one entry, as in “theme && windows”.
    pub(crate) fn of(&self, provider: &str) -> Output {
        Output(self.0.clone(), provider.into())
    }
    /// Enter on a row of a list goes to the provider that made it.
    fn signed(&self, mut block: Block) -> Block {
        if let Block::List(items) = &mut block {
            items.iter_mut().filter(|i| i.provider.is_empty()).for_each(|i| i.provider = self.1.to_string());
        }
        block
    }
    /// Add a block and get its number, for `set` and `append`.
    pub fn block(&self, block: Block) -> usize {
        self.0.block(self.signed(block))
    }
    /// Replace a block, for progress and lines that update in place.
    pub fn set(&self, number: usize, block: Block) {
        self.0.set(number, self.signed(block));
    }
    /// Add lines to a Text or Output block. The engine keeps the last 10,000 lines and sends updates in batches, so call it freely.
    pub fn append(&self, number: usize, lines: Vec<Line>) {
        self.0.rewrite(number, 0, lines);
    }
    /// Take the last `last` lines of a Text or Output block away, then add these. For a line that is still changing.
    pub fn rewrite(&self, number: usize, last: usize, lines: Vec<Line>) {
        self.0.rewrite(number, last, lines);
    }
    /// Leave no trace in the log, as `clear` does. What is written later goes nowhere.
    pub fn forget(&self) {
        self.0.hide();
    }
    /// For a command before a "|": only the next one sees what it writes, but it is stopped together with this one.
    pub(crate) fn scratch(&self) -> Output {
        let scratch = Output(self.0.scratch(), self.1.clone());
        let running = scratch.0.clone();
        self.on_stop(move || running.stop());
        scratch
    }
    /// Nothing of this entry reaches the disk: the line began with a space, or holds something private. If you save the line yourself, start it
    /// again later, or make another entry about it, keep that promise.
    pub fn private(&self) -> bool {
        self.0.private()
    }
    /// Who ran the line that writes here. A plugin or a timer isn't the user: some commands are only for `Source::User`.
    pub fn source(&self) -> crate::Source {
        self.0.source()
    }
    /// The user asked to stop.
    pub fn stopped(&self) -> bool {
        self.0.stopped()
    }
    /// Called once when the user asks to stop, or at once if they already did: kill the program, close the connection.
    pub fn on_stop(&self, action: impl FnOnce() + Send + 'static) {
        self.0.on_stop(Box::new(action));
    }
}
