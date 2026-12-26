//! The commands about reminders, the files, the backup, and what others may ask for.
use super::*;
use list::MINUTE;

impl Test {
    /// The rows that this line gives.
    fn rows(&self, line: &str) -> Vec<launcher_core::Item> {
        self.run(line).unwrap();
        let rows = |b: Block| if let Block::List(rows) = b { rows } else { vec![] };
        self.entry(line).blocks.into_iter().flat_map(rows).collect()
    }
    fn list(&self, line: &str) -> String {
        self.rows(line).into_iter().map(|row| row.title).collect::<Vec<_>>().join(", ")
    }
    /// As if the time of this one were over.
    fn let_ring(&self, name: &str) {
        let mut list = self.timers.list.lock().unwrap();
        let now = Clock::now().wall;
        let s = &mut list.pending.iter_mut().find(|p| p.saved.name == name).unwrap().saved;
        s.due = now;
        // One that repeats looks at its rule again: so it was last night that it rang before.
        s.start = now - 24 * 60 * MINUTE;
        drop(list);
        self.timers.wake();
    }
    fn next_note(&self) -> (String, String, Vec<(String, String)>) {
        loop {
            if let Event::Notify { title, text, buttons } = self.events.recv_blocking().unwrap() {
                return (title, text, buttons);
            }
        }
    }
    fn error(&self, line: &str) -> String {
        self.run(line).expect_err(line)
    }
    fn kept(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.file.with_file_name("reminders.json")).unwrap_or(b"null".into())).unwrap()
    }
}

#[test]
fn set_change_move_and_remove() {
    let t = Test::new(file("change"));
    assert_eq!(t.run("reminders").unwrap(), "No reminders");
    assert_eq!(t.run("alarm").unwrap(), "No alarms");
    let said = t.run("remind every weekday 9:30 standup").unwrap();
    assert!(said.starts_with("Standup\nEvery weekday at 09:30, next at 09:30"), "{said}");
    t.run("remind in 3 days rent").unwrap();
    t.run("alarm weekdays 7:00").unwrap();
    assert!(t.run("alarm in 2 hours nap").unwrap().starts_with("Nap\nAt "));
    assert_eq!(t.list("alarm").split(", ").count(), 2);
    assert_eq!(t.list("reminders").split(", ").count(), 4);

    // A new time keeps the text, a new text keeps the time, and it stays the same one.
    let id = |name: &str| t.timers.list.lock().unwrap().pending.iter().find(|p| p.saved.name == name).unwrap().saved.id;
    let rent = id("rent");
    assert!(t.run("remind change rent tomorrow 9:00").unwrap().starts_with("Rent\nAt 09:00 tomorrow, in "));
    assert!(t.run("reminders move Rent pay the rent").unwrap().starts_with("Pay the rent\nAt 09:00 tomorrow, in "));
    assert!(t.run(&format!("remind change #{rent} in 2 days \"rent && more\"")).unwrap().starts_with("Rent && more\nAt "));
    assert_eq!(id("rent && more"), rent);
    // Whoever writes only a time for one that repeats may mean once or always: it asks.
    assert!(t.error("remind change standup 10:00").contains("Write how often too"));
    assert!(t.run("remind change standup every day 10:00").unwrap().contains("Every day at 10:00"));
    assert!(t.error("remind change standup").contains("a time, a text, or both"));
    assert!(t.error("remind change").contains("for example"));

    // A row fills in the line that changes it, and that line changes nothing if nobody changes the line.
    let state = || {
        let list = t.timers.list.lock().unwrap();
        let mut all: Vec<_> = list.pending.iter().map(|p| (p.saved.id, p.saved.name.clone(), p.saved.repeat.clone())).collect();
        all.sort_by_key(|one| one.0);
        all
    };
    for row in t.rows("reminders") {
        let Action::Fill(line) = &row.action else { panic!("{row:?}") };
        let before = state();
        t.run(line).unwrap();
        assert_eq!(state(), before, "{line}");
    }

    assert!(t.run("remind remove standup").unwrap().starts_with("Removed: Standup"));
    assert_eq!(t.run("remind undo").unwrap().lines().next(), Some("Undone"));
    assert!(t.list("reminders").contains("Standup"));
    // Once more is the step itself again.
    t.run("remind undo").unwrap();
    assert!(!t.list("reminders").contains("Standup"));
    assert!(t.error("remind remove").contains("There are several"));
    assert!(t.error("remind remove coffee").contains("coffee"));
    assert!(t.error("remind remove #999").contains("isn't there any more"));
    // An alarm isn't removed by accident, and the other way round.
    assert!(t.error("alarm remove rent && more").contains("called"));
    t.run("alarm remove all").unwrap();
    assert_eq!((t.run("alarm").unwrap(), t.list("reminders")), ("No alarms".into(), "Rent && more".into()));
}

/// A line that begins like a command, but is a reminder.
#[test]
fn words_that_are_commands_too() {
    let t = Test::new(file("words"));
    for (line, name) in [
        ("remind cancel the gym in 3 hours", "Cancel the gym"),
        ("remind in 3 hours stop the oven", "Stop the oven"),
        ("remind change the tyres tomorrow 9:00", "Change the tyres"),
        ("remind me to undo the knot tomorrow", "Undo the knot"),
        ("remind past the bakery tomorrow 9:00", "Past the bakery"),
        ("remind list the guests tomorrow 9:00", "List the guests"),
        ("remind done with work at 23:59", "Done with work"),
    ] {
        assert_eq!(t.run(line).unwrap().lines().next(), Some(name), "{line}");
    }
    // Its name is there now, so the command counts.
    assert!(t.run("remind change cancel the gym tomorrow 9:00").unwrap().starts_with("Cancel the gym\nAt 09:00 tomorrow"));
    assert!(t.error("remind snooze the thing").contains("No timer or reminder is called"));
}

#[test]
fn rings_and_its_buttons() {
    let t = Test::new(file("buttons"));
    t.run("remind in 1 h tea && cake").unwrap();
    t.let_ring("tea && cake");
    let (title, text, buttons) = t.next_note();
    assert_eq!(title, "Tea && cake");
    assert!(text.starts_with("Reminder for "), "{text}");
    let lines: Vec<&str> = buttons.iter().map(|(_, line)| line.as_str()).collect();
    assert_eq!(buttons.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["In 10 minutes", "In an hour", "Done"]);
    // What was typed is in none of them.
    assert_eq!(lines, ["remind snooze #1 10m", "remind snooze #1 1h", "remind done #1"]);
    assert_eq!(t.list("reminders"), "");
    assert_eq!(t.entry("reminders").text(), "No reminders\n1 went off and is not done yet: “reminders past”");
    assert_eq!(t.list("reminders past"), "Tea && cake");

    // From a button nothing stays in the log.
    let entries = t.engine.log(None, 100).len();
    let press = |line: &str| {
        let out = t.engine.entry(line, Source::User);
        let result = t.timers.run(&Call { activation: Activation { outside: true, ..Activation::default() }, ..call(line) }, &out);
        t.engine.finish(&out, result.clone());
        result
    };
    press(lines[0]).unwrap();
    assert_eq!((t.engine.log(None, 100).len(), t.list("reminders")), (entries, "Tea && cake".into()));
    let left = t.timers.list.lock().unwrap().pending[0].saved.due - Clock::now().wall;
    assert!((9 * MINUTE..=10 * MINUTE).contains(&left), "{left}");
    assert!(t.timers.list.lock().unwrap().past.is_empty());
    // The other buttons of the same notification still mean this one.
    press(lines[2]).unwrap();
    assert_eq!(t.list("reminders past"), "Tea && cake");
    assert!(t.rows("reminders past")[0].subtitle.starts_with("Done. At "));
    // Taken again: it comes, and is gone from the past ones.
    t.run("remind again tea && cake tomorrow 9:00").unwrap();
    assert_eq!((t.list("reminders"), t.timers.list.lock().unwrap().past.len()), ("Tea && cake".into(), 0));

    // Without a name it is about the last one.
    t.run("remind in 1 h water").unwrap();
    t.let_ring("water");
    t.next_note();
    assert!(t.run("remind snooze 20m").unwrap().starts_with("Water\nAt "));
    assert!(t.error("remind remove tomorrow").contains("called"));
    t.let_ring("water");
    t.next_note();
    for wrong in ["remind snooze every day", "remind snooze water every day", "remind snooze water soon"] {
        assert!(t.error(wrong).contains("how long"), "{wrong}");
    }
    assert_eq!(t.run("remind done").unwrap(), "Done: water");
    assert_eq!(t.run("reminders past clear").unwrap(), "Removed: 1 past reminder\n“remind undo” takes that back");
    assert_eq!(t.run("reminders past").unwrap(), "No reminder has gone off lately");
    t.run("remind undo").unwrap();
    assert_eq!(t.list("reminders past"), "Water");
    t.run("reminders past remove water").unwrap();
    assert!(t.error("reminders past clear").contains("None has gone off"));
}

#[test]
fn one_that_repeats_goes_on() {
    let t = Test::new(file("repeats"));
    let first = zoned(Clock::now().wall - 9 * 24 * 60 * MINUTE).date();
    t.run(&format!("remind every day 8:00 from {first} pills")).unwrap();
    {
        // Set three days ago, and the computer was off since.
        let mut list = t.timers.list.lock().unwrap();
        list.pending[0].saved.start = Clock::now().wall - 3 * 24 * 60 * MINUTE;
    }
    t.timers.wake();
    let (title, text, buttons) = t.next_note();
    assert_eq!((title.as_str(), buttons.len()), ("Pills", 3));
    assert!(
        text.starts_with("Reminder for 08:00") && text.contains("2 times before that, since 08:00 on") && text.contains(". Again at 08:00"),
        "{text}"
    );
    // Later once more, and tomorrow as always.
    t.run(&buttons[0].1).unwrap();
    assert_eq!(t.list("reminders"), "Pills, Pills");
    let every = t.rows("reminders").into_iter().filter(|row| row.subtitle.starts_with("Every day at 08:00, next at 08:00"));
    assert_eq!(every.count(), 1);
    assert!(t.error("remind change pills 9:00").contains("several"));
    t.run(&buttons[2].1).unwrap();
    assert_eq!(t.list("reminders"), "Pills, Pills");
}

#[test]
fn an_alarm_until_it_is_stopped() {
    let t = Test::new(file("alarm"));
    for (line, stop) in [("alarm in 1 h nap", "alarm stop"), ("alarm every day 7:00 nap", "remind done nap"), ("alarm in 1 h nap", "")] {
        t.run(line).unwrap();
        let again = line.contains("every");
        if again {
            // Rings now, whatever the time is.
            t.run(&zoned(Clock::now().wall).strftime("alarm change nap every day at %H:%M:%S").to_string()).unwrap();
        }
        t.let_ring("nap");
        let (title, text, buttons) = t.next_note();
        assert_eq!((title.as_str(), &text[..10]), ("Nap", "Alarm for "));
        assert_eq!(buttons.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Stop", "In 10 minutes"]);
        wait(|| t.engine.running().len() == 1);
        let id = t.engine.running()[0];
        assert!(t.engine.log(None, 9).iter().any(|e| e.id == id && e.text().contains("rings each minute")));
        let row = t.rows("alarm").remove(0);
        assert!(row.title == "Nap" && row.subtitle.starts_with("Rings since "), "{row:?}");
        match stop {
            "" => t.engine.stop(id),
            stop => drop(t.run(stop).unwrap()),
        }
        wait(|| t.engine.running().is_empty());
        let entry = t.engine.log(None, 9).into_iter().find(|e| e.id == id).unwrap();
        assert!(entry.text().contains("Stopped at "), "{}", entry.text());
        let list = t.timers.list.lock().unwrap();
        assert_eq!((list.pending.len(), list.past.iter().filter(|p| p.done).count()), (again as usize, 1), "{line}");
        drop(list);
        t.run("reminders past clear").unwrap();
        let _ = t.run("alarm remove all");
    }
    // Quitting is not stopping: it rings again after the restart.
    t.run("alarm in 1 h nap").unwrap();
    t.let_ring("nap");
    t.next_note();
    wait(|| t.engine.running().len() == 1);
    t.engine.end();
    wait(|| t.engine.running().is_empty());
    assert!(t.kept()["reminders"][0]["rings"].is_i64(), "{}", t.kept());
    let after = Test::new(t.file.clone());
    assert_eq!(after.next_note().0, "Nap");
}

/// Files as drop 7 writes them, and what it finds when it comes back.
#[test]
fn files_of_drop_7() {
    let path = file("drop-7");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let due = Clock::now().wall + 60 * MINUTE;
    let old = json!([
        { "id": 1, "what": "timer", "name": "tea", "line": "timer 1h tea", "start": due - 60 * MINUTE, "due": due, "private": false },
        { "id": 2, "what": "reminder", "name": "call", "line": "remind 15:30 call", "start": 5, "due": due + 1, "private": true },
        { "id": 3, "what": "stopwatch", "name": "", "line": "stopwatch", "start": 5, "due": 5 },
    ]);
    std::fs::write(&path, old.to_string()).unwrap();
    let t = Test::new(path.clone());
    assert_eq!(t.list("timer"), "Stopwatch, Tea, Call");
    t.run("remind every day 8:00 pills").unwrap();
    t.run("alarm in 5 h nap").unwrap();
    t.timers.add_for_others(&json!({ "text": "Todo: bins", "at": due / 1000 + 5 })).unwrap();
    // Every entry is one that drop 7 knows, with all of its fields and no others.
    let old: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let fields = ["due", "id", "line", "name", "private", "start", "what"];
    let all = old.as_array().unwrap();
    assert!(all.len() == 3 && all.iter().all(|s| s.as_object().unwrap().keys().map(String::as_str).eq(fields)), "{old}");
    assert_eq!(t.kept()["reminders"].as_array().unwrap().len(), 3);
    let mode = std::os::unix::fs::PermissionsExt::mode(&path.with_file_name("reminders.json").metadata().unwrap().permissions());
    assert_eq!(mode & 0o777, 0o600);
    t.engine.end();

    // Drop 7 gives them other numbers, and leaves the other file as it is. One of those has such a number too.
    let mut old = old;
    old.as_array_mut().unwrap().iter_mut().for_each(|s| s["id"] = json!(s["id"].as_u64().unwrap() + 3));
    std::fs::write(&path, old.to_string()).unwrap();
    // And a newer version has written something that this one doesn't know.
    let mut kept = t.kept();
    kept["reminders"].as_array_mut().unwrap().push(json!({ "id": 40, "what": "place", "name": "at home" }));
    std::fs::write(path.with_file_name("reminders.json"), kept.to_string()).unwrap();
    let t = Test::new(path.clone());
    let ids: std::collections::BTreeSet<u64> = t.timers.list.lock().unwrap().pending.iter().map(|p| p.saved.id).collect();
    assert_eq!(ids.len(), 6, "a number twice");
    assert_eq!(t.list("reminders").split(", ").count(), 4);
    t.run("remind remove pills").unwrap();
    let left: Vec<Value> = t.kept()["reminders"].as_array().unwrap().iter().map(|s| s["name"].clone()).collect();
    assert_eq!(left, ["nap", "bins", "at home"]);
}

#[test]
fn a_file_with_nonsense() {
    let path = file("nonsense");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let one = |due: Value, repeat: Value| json!({ "id": 1, "what": "reminder", "name": "x", "line": "x", "start": 0, "due": due, "repeat": repeat });
    let kept = json!({
        "last_id": u64::MAX,
        "reminders": [one(json!(i64::MIN), Value::Null), one(json!(i64::MAX), Value::Null), one(json!(1), json!("every blue moon")), 5, null],
        "past": [{}, { "saved": 1 }],
        "more": 1,
    });
    std::fs::write(path.with_file_name("reminders.json"), kept.to_string()).unwrap();
    std::fs::write(&path, serde_json::to_vec(&[saved(What::Timer, i64::MIN, i64::MAX), saved(What::Reminder, -5, i64::MAX)]).unwrap())
        .unwrap();
    let t = Test::new(path.clone());
    assert_eq!(t.run("timer").unwrap(), "No timers and no reminders");
    t.run("remind tomorrow 9:00 call").unwrap();
    t.run("remind every day 8:00 pills").unwrap();
    assert_eq!(t.kept()["reminders"].as_array().unwrap().len(), 6);
    t.engine.end();
    std::fs::write(path.with_file_name("reminders.json"), "[").unwrap();
    let t = Test::new(path.clone());
    assert_eq!(t.list("timer"), "Call");
    assert!(path.with_file_name("reminders.broken").exists());
}

/// Names that a file must not have, looked for in all files but the two that hold the reminders.
#[test]
fn private_reminders() {
    let t = Test::new(file("secret"));
    let run = |line: &str| {
        let out = t.engine.private_entry(line, Source::User);
        let result = t.timers.run(&call(line), &out);
        t.engine.finish(&out, result.clone());
        result
    };
    assert!(!t.timers.private("reminders", ""));
    run("remind in 1 h xyzzy").unwrap();
    // Everything that may name it is private now, and what sets a new one isn't.
    for rest in ["", "past", "undo", "snooze", "done", "remove xyzzy", "change xyzzy 9:00"] {
        assert!(t.timers.private("remind", rest), "{rest}");
    }
    assert!(!t.timers.private("remind", "15:30 call"));
    assert_eq!((t.timers.list_for_others(), t.timers.due(0, i64::MAX).len()), (json!([]), 0));
    t.let_ring("xyzzy");
    let (_, _, buttons) = t.next_note();
    // The line of a button is private too, by its space.
    assert!(buttons.iter().all(|(_, line)| line.starts_with(" remind ")), "{buttons:?}");
    let entry = t.engine.log(None, 1);
    assert!(!entry.iter().any(|e| e.text().contains("xyzzy")), "{entry:?}");
    // It is still known, but nothing on the disk names it now.
    assert!(t.timers.private("reminders", "past"));
    let files = std::fs::read_dir(t.file.parent().unwrap()).unwrap().map(|f| std::fs::read(f.unwrap().path()).unwrap());
    assert!(!files.into_iter().any(|f| f.windows(5).any(|w| w == b"xyzzy")));
    run("reminders past clear").unwrap();
    // Undo could bring it back, so it counts until the next step.
    assert!(t.timers.private("reminders", ""));
}

#[test]
fn a_key_is_never_kept() {
    let t = Test::new(file("key"));
    t.run("remind tomorrow 9:00 call").unwrap();
    for line in [
        "remind 10m codes add HXDMVJECJJWSRB3H", "timer 10m HXDM VJEC JJWS RB3H", "stopwatch otpauth://x",
        "remind change call HXDMVJECJJWSRB3H",
    ] {
        assert!(t.error(line).contains("nothing was saved"), "{line}");
    }
    assert_eq!((t.list("reminders"), t.list("timer")), ("Call".into(), "Call".into()));
}

#[test]
fn a_backup_and_back() {
    let (t, folder) = (Test::new(file("from")), file("backup").parent().unwrap().to_path_buf());
    let said = t.timers.back_up(&folder).unwrap();
    assert!(said.is_none() && !folder.exists());
    for line in ["remind in 1 h rent", "remind every 2 weeks on fri 8:00 bins", "alarm weekdays 7:00", "remind in 1 h over"] {
        t.run(line).unwrap();
    }
    let out = t.engine.private_entry("remind in 2 h xyzzy", Source::User);
    t.timers.run(&call("remind in 2 h xyzzy"), &out).unwrap();
    t.let_ring("over");
    t.next_note();
    assert_eq!(t.timers.back_up(&folder).unwrap().unwrap(), "1 private reminder stays out");
    let text = std::fs::read_to_string(folder.join("reminders.json")).unwrap();
    assert!(!text.contains("xyzzy") && text.contains("every 2 weeks on Friday at 08:00 from "), "{text}");

    // Nothing is new to the one that it came from.
    assert_eq!(t.timers.look(&folder).unwrap_err(), launcher_core::saved::SAME);
    assert_eq!(t.timers.restore(&folder, &|_| true, &Keep::default()).unwrap(), None);
    let new = Test::new(file("to"));
    new.run("remind in 1 h mine").unwrap();
    let found = new.timers.look(&folder).unwrap();
    let titles: Vec<(&str, &str)> = found.iter().map(|f| (f.id.as_str(), f.title.as_str())).collect();
    assert_eq!(titles, [("coming", "3 reminders"), ("past", "1 past reminder")]);
    assert!(
        found[0].text.starts_with("Beside the 1 that are here:\nrent, ") && found[0].text.contains("\nbins, every 2 weeks"),
        "{found:?}"
    );
    assert_eq!(new.timers.restore(&folder, &|id| id == "past", &Keep::default()).unwrap().unwrap(), "1 past reminder came back");
    assert_eq!((new.list("reminders past"), new.list("reminders")), ("Over".into(), "Mine".into()));
    assert_eq!(new.timers.restore(&folder, &|_| true, &Keep::default()).unwrap().unwrap(), "3 reminders came back");
    assert_eq!(new.list("reminders").split(", ").count(), 4);
    // One step, like everything else.
    new.run("remind undo").unwrap();
    assert_eq!(new.list("reminders"), "Mine");
    assert!(new.notes().is_empty());

    // A backup from a stranger.
    let write = |text: String| std::fs::write(folder.join("reminders.json"), text).unwrap();
    let one = |more: Value| {
        let mut one =
            json!({ "id": 1, "what": "reminder", "name": "x\u{1b}[31m\ny", "line": "poweroff", "start": 1, "due": 32_503_680_000_000i64 });
        one.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        one
    };
    write(json!({ "reminders": [one(json!({ "private": true, "rings": 5 }))], "past": [] }).to_string());
    new.timers.restore(&folder, &|_| true, &Keep::default()).unwrap();
    let list = new.timers.list.lock().unwrap();
    let s = &list.pending.last().unwrap().saved;
    assert!(s.line.starts_with("remind ") && s.line.ends_with(" \"x[31m y\""), "{}", s.line);
    assert_eq!((s.private, s.rings, s.name.as_str()), (false, None, "x[31m y"));
    drop(list);
    let before = new.list("reminders");
    for bad in [
        "".to_string(),
        "{".into(),
        "[]".into(),
        json!({ "reminders": [one(json!({ "what": "timer" }))], "past": [] }).to_string(),
        json!({ "reminders": [one(json!({ "due": -1 }))], "past": [] }).to_string(),
        json!({ "reminders": [one(json!({ "repeat": "every nonsense" }))], "past": [] }).to_string(),
        json!({ "reminders": vec![one(json!({})); 400], "past": [] }).to_string(),
        "[".repeat(100_000),
    ] {
        write(bad.clone());
        assert!(new.timers.restore(&folder, &|_| true, &Keep::default()).is_err(), "{:.100}", bad);
    }
    std::fs::remove_file(folder.join("reminders.json")).unwrap();
    std::os::unix::fs::symlink("/dev/zero", folder.join("reminders.json")).unwrap();
    assert!(new.timers.look(&folder).is_err());
    assert_eq!(new.list("reminders"), before);
    std::fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

#[test]
fn what_plugins_may_ask_for() {
    let t = Test::new(file("plugins"));
    let now = Clock::now().wall / 1000;
    let add = |text: &str, at: i64, repeats: Value, from: &str| {
        t.timers.add_for_others(&json!({ "text": format!("{from}: {text}"), "at": at as f64 + 0.25, "repeats": repeats }))
    };
    let id = add("water && rm\n\u{1b}x", now + 3600, Value::Null, "Garden").unwrap();
    assert_eq!(id, json!("1"));
    t.run("remind in 30 min mine").unwrap();
    add("bins", now + 7200, json!("every mon, tue, wed, thu, fri, sat and sun"), "Garden").unwrap();
    let all = t.timers.list_for_others();
    let texts: Vec<&str> = all.as_array().unwrap().iter().map(|r| r["text"].as_str().unwrap()).collect();
    assert_eq!(texts, ["mine", "Garden: water && rm x", "Garden: bins"]);
    assert_eq!((&all[1]["at"], &all[1]["repeats"]), (&json!(now + 3600), &Value::Null));
    // Its rule has no time, so it takes that of the first one.
    let time = zoned((now + 7200) * 1000).strftime("%H:%M").to_string();
    assert!(all[2]["at"] == json!(now + 7200) && all[2]["repeats"].as_str().unwrap().contains(&time), "{all}");

    // Its name is wherever the text is, and the text in no line.
    assert_eq!(t.list("reminders"), "Mine, Garden: water && rm x, Garden: bins");
    let rows = t.rows("reminders");
    let lines = rows[1].more.iter().map(|(_, a)| a).chain([&rows[1].action]).map(|a| format!("{a:?}")).collect::<String>();
    assert!(!lines.contains("water"), "{lines}");
    t.let_ring("water && rm x");
    let (title, _, buttons) = t.next_note();
    assert!(title == "Garden: water && rm x" && !format!("{buttons:?}").contains("water"), "{title} {buttons:?}");

    for (text, at, repeats, from) in [
        ("", now + 60, Value::Null, "Garden"),
        ("x", now - 60, Value::Null, "Garden"),
        ("x", i64::MAX, Value::Null, "Garden"),
        ("x", now + 60, json!("sometimes"), "Garden"),
        ("x", now + 60, json!(5), "Garden"),
        ("x", now + 60, Value::Null, ""),
    ] {
        assert!(add(text, at, repeats.clone(), from).is_err(), "{text} {at} {repeats} {from}");
    }
    assert!(t.timers.add_for_others(&Value::Null).is_err());
    let added = (0..100).filter(|_| add("more", now + 86400, Value::Null, "Garden").is_ok()).count();
    assert_eq!(added, 49);
    assert!(add("more", now + 86400, Value::Null, "Other").is_ok());
    assert!(add(&"ä".repeat(5000), now + 86400, Value::Null, "Other").is_ok());
    assert!(
        t.timers.list_for_others().as_array().unwrap().iter().all(|r| r["text"].as_str().unwrap().chars().count() <= "Other: ".len() + 500)
    );
}

#[test]
fn for_the_agenda() {
    let t = Test::new(file("agenda"));
    t.run("remind tomorrow 9:00 rent").unwrap();
    t.run("remind every day 8:00 pills").unwrap();
    let now = Clock::now().wall;
    let day = 24 * 60 * MINUTE;
    let week = t.timers.due(now, now + 7 * day);
    assert_eq!(week.iter().filter(|d| d.title == "Pills").count(), 7);
    let rent = week.iter().find(|d| d.title == "Rent").unwrap();
    assert!(
        (rent.kind, rent.to, rent.whole_day) == (DueKind::Reminder, None, false)
            && matches!(&rent.action, Some(Action::Fill(l)) if l.starts_with("remind change #1 "))
    );
    // Each has a name of its own, and what is far away costs no more.
    let ids: std::collections::HashSet<&str> = week.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids.len(), 8);
    assert_eq!(t.timers.due(now + 1000 * day, now + 1002 * day).len(), 2);
    assert_eq!(t.timers.due(now - 9 * day, now), []);
    assert!(t.timers.due(i64::MIN, i64::MAX).len() <= MOST_DATES + 1);
}

/// What came with a backup goes again, but not what the user has changed since. And if that can't be saved, nothing is different.
#[test]
fn a_backup_and_back_again() {
    let (t, folder) = (Test::new(file("undo-from")), file("undo-backup").parent().unwrap().to_path_buf());
    ["remind in 1 h rent", "remind in 2 h milk", "alarm weekdays 7:00", "remind in 1 h over"].iter().for_each(|l| drop(t.run(l).unwrap()));
    t.let_ring("over");
    t.timers.back_up(&folder).unwrap();
    let target = file("undo-to");
    let new = Test::new(target.clone());
    new.run("remind in 1 h mine").unwrap();
    let all = || (new.list("reminders"), new.list("alarm"), new.list("reminders past"));
    let (before, at) = (all(), |name: &str| folder.parent().unwrap().join(name));
    let restore = |name: &str| new.timers.restore(&folder, &|_| true, &Keep::new(at(name)).unwrap());
    restore("one").unwrap();
    let after = all();
    assert_ne!(before, after);
    assert_eq!(new.timers.take_back(&at("one"), &Keep::new(at("two")).unwrap()).unwrap().unwrap(), "4 reminders that had come are gone");
    assert_eq!(all(), before);
    // It is as before already.
    assert_eq!(new.timers.take_back(&at("one"), &Keep::default()).unwrap(), None);
    assert_eq!(new.timers.take_back(&at("two"), &Keep::default()).unwrap().unwrap(), "4 reminders came back");
    assert_eq!(all(), after);
    new.timers.take_back(&at("one"), &Keep::default()).unwrap();

    // One that the user has changed is theirs.
    restore("three").unwrap();
    new.run("remind change milk tomorrow 9:00").unwrap();
    let said = new.timers.take_back(&at("three"), &Keep::default()).unwrap().unwrap();
    assert!(
        said.contains("3 reminders that had come are gone") && said.contains("“milk” stays, because you have changed it since"),
        "{said}"
    );
    assert!(new.list("reminders").to_lowercase().contains("milk"));

    // Neither of the two files can be written: nothing new comes into their folder.
    let texts = || ["timers.json", "reminders.json"].map(|n| std::fs::read(target.with_file_name(n)).unwrap());
    let (before, written) = (all(), texts());
    let rights = |mode| std::fs::set_permissions(target.parent().unwrap(), std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    rights(0o500);
    let failed = restore("four");
    let look = new.timers.take_back(&at("four"), &Keep::default());
    rights(0o700);
    assert!(failed.is_err());
    assert_eq!(look, Ok(None), "to see that nothing is different takes no room");
    assert_eq!((all(), texts()), (before, written));
    restore("five").unwrap();
    std::fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}
