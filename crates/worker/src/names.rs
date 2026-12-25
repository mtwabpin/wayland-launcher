//! Everything a plugin can ask of the launcher, by name. The preludes make a function of each, in both languages, and `api` answers them.
pub const ALL: &[&str] = &[
    "log", "out.set", "out.text", "out.big", "out.table", "out.list", "out.progress", "store.get", "store.set", "store.remove",
    "store.keys", "store.add", "store.all", "http.request", "http.get", "http.post", "http.json", "time.now", "time.format", "time.parts",
    "time.from", "time.parse", "files.folders", "files.list", "files.read", "files.write", "page.open", "page.card", "page.close", "exec",
    "copy", "open", "notify", "status", "give", "run", "agenda.set", "agenda.remove", "schedule.at", "schedule.list", "schedule.cancel",
    "secrets.get", "lists.todos", "lists.notes", "lists.reminders", "lists.events", "lists.unread", "lists.add", "lists.done", "db.query",
    "db.exec", "db.batch", "db.size", "db.transaction", "device.battery", "device.network",
];
