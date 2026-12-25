//! What has a time of its own: an event of a calendar, a reminder, a todo that is due. Each provider says what it has, and `agenda` shows it all.
use crate::Action;

#[derive(Clone, Debug, PartialEq)]
pub struct Due {
    /// Stable, so that the selection can stay on it.
    pub id: String,
    pub title: String,
    pub kind: DueKind,
    /// Milliseconds since 1970. For a whole day its first moment, by the clock of the user.
    pub from: i64,
    /// None: a moment and not a length of time.
    pub to: Option<i64>,
    pub whole_day: bool,
    /// The place of an event, the tags of a todo.
    pub note: String,
    /// Which calendar, or which plugin: "Work", "todo".
    pub source: String,
    /// Whose it is, for `Action::Activate`. `Engine::due` fills it in.
    pub provider: String,
    /// What Enter does. None: nothing.
    pub action: Option<Action>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DueKind {
    Event,
    Reminder,
    Todo,
}
