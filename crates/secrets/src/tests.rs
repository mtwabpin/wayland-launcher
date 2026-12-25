use crate::testing::{Says, TestBus, World, Wrong, next, secret};
use crate::{Keyring, service};
use launcher_core::Secrets;
use std::time::{Duration, Instant};
use zbus::MessageStream;

const NAMED: [(&str, &str); 3] = [("application", "launcher"), ("owner", "codes"), ("name", "mail")];

fn text(keyring: &Keyring, owner: &str, name: &str) -> Result<Option<String>, String> {
    keyring.get(owner, name).map(|s| s.map(|s| s.reveal().to_string()))
}

#[test]
fn keeps_what_it_gets() {
    let bus = TestBus::start();
    let service = bus.serve(World::default());
    let keyring = bus.keyring();
    assert_eq!(keyring.names("codes"), Ok(vec![]));
    keyring.set("codes", "mail", &secret("first")).unwrap();
    keyring.set("codes", "bank", &secret("ä 🔑\n")).unwrap();
    keyring.set("plugin:codes", "mail", &secret("other")).unwrap();
    keyring.set("codes", "mail", &secret("second")).unwrap();
    assert_eq!(text(&keyring, "codes", "mail"), Ok(Some("second".into())));
    assert_eq!((text(&keyring, "codes", "bank"), text(&keyring, "codes", "none")), (Ok(Some("ä 🔑\n".into())), Ok(None)));
    assert_eq!(keyring.names("codes"), Ok(vec!["bank".into(), "mail".into()]));
    let all: Vec<_> = keyring.all("codes").unwrap().into_iter().map(|(n, s)| format!("{n}={}", s.reveal().trim())).collect();
    assert_eq!(all, ["bank=ä 🔑", "mail=second"]);
    keyring.remove("codes", "mail").unwrap();
    keyring.remove("codes", "mail").unwrap();
    assert_eq!((text(&keyring, "codes", "mail"), text(&keyring, "plugin:codes", "mail")), (Ok(None), Ok(Some("other".into()))));
    let world = service.world();
    assert_eq!((world.asked, world.items.len()), (0, 2));
    // What anybody can read says whose it is, and nothing of what it is.
    let bank = world.items.values().find(|i| i.attributes["name"] == "bank").unwrap();
    assert_eq!((bank.label.as_str(), bank.attributes.len()), ("launcher: codes, bank", 3));
    assert_eq!(world.calls.iter().filter(|c| *c == "OpenSession").count(), 1, "one connection for everything");
}

#[test]
fn nothing_readable_goes_over_the_bus() {
    let bus = TestBus::start();
    let service = bus.serve(World::default());
    // Another program that sees every message, as `dbus-monitor` does.
    let (tell, told) = std::sync::mpsc::channel();
    let mut seen = zbus::block_on(async {
        let bus = zbus::connection::Builder::address(bus.address.as_str()).build().await.unwrap();
        let at = (Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus.Monitoring"));
        let seen = MessageStream::from(&bus);
        bus.call_method(at.0, at.1, at.2, "BecomeMonitor", &(Vec::<String>::new(), 0u32)).await.unwrap();
        seen
    });
    std::thread::spawn(move || {
        zbus::block_on(async {
            while let Some(Ok(message)) = next(&mut seen).await {
                if tell.send(message.data().bytes().to_vec()).is_err() {
                    return;
                }
            }
        })
    });
    let keyring = bus.keyring();
    keyring.set("codes", "mail", &secret("JBSWY3DPEHPK3PXP")).unwrap();
    assert_eq!(text(&keyring, "codes", "mail"), Ok(Some("JBSWY3DPEHPK3PXP".into())));
    let has = |all: &[Vec<u8>], word: &str| all.iter().filter(|m| m.windows(word.len()).any(|w| w == word.as_bytes())).count();
    let mut all = vec![];
    // Once to read it back, once for `get`.
    while has(&all, "GetSecret") < 2 {
        all.push(told.recv_timeout(Duration::from_secs(5)).unwrap());
    }
    // The answer to the last one.
    all.extend(std::iter::from_fn(|| told.recv_timeout(Duration::from_millis(100)).ok()));
    assert!(has(&all, "CreateItem") == 1 && has(&all, "mail") > 0);
    assert_eq!((has(&all, "JBSWY3"), has(&all, "HPK3PXP")), (0, 0));
    assert_eq!(service.world().texts(), ["JBSWY3DPEHPK3PXP"]);
}

#[test]
fn nothing_there() {
    for keyring in [Keyring::new(|| None, Default::default()), Keyring::new(|| Some("unix:path=/nowhere/bus".into()), Default::default())] {
        assert!(keyring.get("codes", "mail").unwrap_err().contains("there is no keyring"));
        assert!(keyring.set("codes", "mail", &secret("abc")).unwrap_err().contains("there is no keyring"));
    }
    // What the launcher really uses finds nothing in a test.
    assert!(crate::keyring().names("codes").unwrap_err().contains("there is no keyring"));
    let bus = TestBus::start();
    assert!(bus.keyring().names("codes").unwrap_err().contains("there is no keyring"));
}

#[test]
fn a_locked_keyring() {
    let bus = TestBus::start();
    let service = bus.serve(World::default());
    let keyring = bus.keyring();
    keyring.set("codes", "mail", &secret("abc")).unwrap();
    for hides in [false, true] {
        let lock = |says| {
            let mut world = service.world();
            (world.locked, world.hides_attributes, world.says, world.asked, world.dismissed) = (true, hides, says, 0, 0);
        };
        lock(Says::No);
        assert_eq!((keyring.locked("codes"), keyring.locked("assistant")), (Ok(true), Ok(true)));
        assert_eq!(service.world().asked, 0, "looking asks nobody");
        assert!(text(&keyring, "codes", "mail").unwrap_err().contains("the answer was no"));
        assert!(keyring.set("codes", "new", &secret("abc")).unwrap_err().contains("the answer was no"));
        assert!(keyring.remove("codes", "mail").unwrap_err().contains("the answer was no"));
        assert_eq!(service.world().asked, 3);
        lock(Says::Nothing);
        let began = Instant::now();
        assert!(text(&keyring, "codes", "mail").unwrap_err().contains("no answer"));
        assert!(began.elapsed() < Duration::from_secs(4));
        assert_eq!(service.asked(), (1, 1), "the question doesn't stay on the screen");
        lock(Says::Yes);
        // GNOME Keyring doesn't know the names before it is unlocked.
        assert_eq!((keyring.names("codes"), service.world().asked), (Ok(vec!["mail".into()]), hides as usize));
        assert_eq!((keyring.all("codes").unwrap().len(), service.world().asked), (1, 1));
        assert_eq!((keyring.locked("codes"), text(&keyring, "codes", "mail")), (Ok(false), Ok(Some("abc".into()))));
        assert_eq!(service.world().asked, 1);
        lock(Says::Yes);
        keyring.set("codes", "mail", &secret("abc")).unwrap();
        assert_eq!((service.asked(), service.world().items.len()), ((1, 0), 1));
        lock(Says::Yes);
        assert_eq!((text(&keyring, "assistant", "key"), service.world().asked), (Ok(None), 0), "no question about nothing");
    }
}

/// KeePassXC finds nothing before its database is open, or shows a window of its own and doesn't answer until then.
#[test]
fn a_keyring_that_cannot_be_searched_while_locked() {
    let bus = TestBus::start();
    let service = bus.serve(World { passxc: true, locked: true, says: Says::No, ..World::default() });
    service.world().plant(&NAMED, "abc", 1);
    let keyring = bus.keyring();
    assert_eq!(keyring.locked("codes"), Ok(true));
    for error in [text(&keyring, "codes", "mail").unwrap_err(), keyring.names("codes").unwrap_err(), keyring.all("codes").err().unwrap()] {
        assert!(error.contains("the answer was no"), "and not that there is nothing: {error}");
    }
    assert!(!service.world().calls.iter().any(|c| c == "SearchItems"));
    service.world().says = Says::Yes;
    assert_eq!((text(&keyring, "codes", "mail"), keyring.locked("codes")), (Ok(Some("abc".into())), Ok(false)));
    // It runs, but without a database.
    service.world().home = None;
    assert_eq!(keyring.locked("codes"), Ok(true));
    assert!(text(&keyring, "codes", "mail").unwrap_err().contains("no keyring is open"));
}

/// One database is open and the other isn't. A search says nothing about the second one.
#[test]
fn two_databases() {
    let bus = TestBus::start();
    let service = bus.serve(World { passxc: true, work: Some(true), says: Says::No, ..World::default() });
    service.world().plant_at_work(&NAMED, "abc");
    let keyring = bus.keyring();
    let unseen = |error: String| assert!(error.contains("still locked"), "{error}");
    assert_eq!((keyring.locked("codes"), service.asked()), (Ok(true), (0, 0)));
    unseen(text(&keyring, "codes", "mail").unwrap_err());
    unseen(keyring.names("codes").unwrap_err());
    unseen(keyring.all("codes").err().unwrap());
    unseen(keyring.remove("codes", "mail").unwrap_err());
    // One more is kept all the same, where it is open, and then there is something.
    keyring.set("codes", "bank", &secret("def")).unwrap();
    assert_eq!((keyring.locked("codes"), keyring.names("codes")), (Ok(false), Ok(vec!["bank".into()])));
    unseen(text(&keyring, "codes", "mail").unwrap_err());
    service.world().says = Says::Yes;
    assert_eq!(text(&keyring, "codes", "mail"), Ok(Some("abc".into())));
    assert_eq!((keyring.locked("assistant"), text(&keyring, "assistant", "key")), (Ok(false), Ok(None)), "now it is sure");

    // GNOME Keyring finds them, so nobody is asked about nothing.
    let bus = TestBus::start();
    let service = bus.serve(World { work: Some(true), says: Says::No, ..World::default() });
    let keyring = bus.keyring();
    assert_eq!((keyring.locked("codes"), text(&keyring, "codes", "mail"), service.asked()), (Ok(false), Ok(None), (0, 0)));
    service.world().plant_at_work(&NAMED, "abc");
    assert_eq!(keyring.locked("codes"), Ok(true));
    assert!(text(&keyring, "codes", "mail").unwrap_err().contains("the answer was no"));
}

/// It says no before anybody could have read the question.
#[test]
fn a_keyring_that_cannot_ask() {
    let bus = TestBus::start();
    let service = bus.serve(World { locked: true, says: Says::No, ..World::default() });
    service.world().plant(&NAMED, "abc", 1);
    let patience = service::Patience { reads: Duration::from_secs(60), ..bus.keyring().patience };
    let keyring = Keyring { patience, ..bus.keyring() };
    assert!(text(&keyring, "codes", "mail").unwrap_err().contains("didn't open"));
}

#[test]
fn the_first_keyring() {
    let bus = TestBus::start();
    let service = bus.serve(World { home: None, says: Says::No, ..World::default() });
    let keyring = bus.keyring();
    assert_eq!((keyring.names("codes"), keyring.locked("codes")), (Ok(vec![]), Ok(true)), "the first one needs the user");
    assert!(keyring.set("codes", "mail", &secret("abc")).unwrap_err().contains("the answer was no"));
    service.world().says = Says::Yes;
    keyring.set("codes", "mail", &secret("abc")).unwrap();
    assert_eq!(keyring.locked("codes"), Ok(false));
    assert_eq!((service.asked(), service.world().texts()), ((2, 0), vec!["abc"]));
}

#[test]
fn entries_of_others() {
    let bus = TestBus::start();
    let service = bus.serve(World { passxc: true, ..World::default() });
    let keyring = bus.keyring();
    service.world().plant(&NAMED[..2], "without a name", 1);
    service.world().plant(&[NAMED[0], NAMED[1], ("name", "mail2")], "another one", 1);
    service.world().plant(&[("application", "firefox"), NAMED[1], NAMED[2]], "from firefox", 9);
    assert_eq!(text(&keyring, "codes", "mail"), Ok(None));
    // Twice the same: the newest counts, whichever comes first.
    let old = service.world().plant(&NAMED, "old", 5);
    service.world().plant(&NAMED, "new", 7);
    service.world().plant(&NAMED, "older", 3);
    assert_eq!((text(&keyring, "codes", "mail"), keyring.all("codes").unwrap().len()), (Ok(Some("new".into())), 2));
    service.world().items.get_mut(&old).unwrap().modified = 8;
    assert_eq!(text(&keyring, "codes", "mail"), Ok(Some("old".into())));
    // A new value replaces all of them, so that none comes back later. The others stay.
    keyring.set("codes", "mail", &secret("mine")).unwrap();
    assert_eq!(service.world().items.len(), 4);
    assert_eq!(text(&keyring, "codes", "mail"), Ok(Some("mine".into())));
    service.world().plant(&NAMED, "again", 1);
    keyring.remove("codes", "mail").unwrap();
    let mut left: Vec<_> = service.world().texts().iter().map(|t| t.to_string()).collect();
    left.sort();
    assert_eq!(left, ["another one", "from firefox", "without a name"]);
    // One that gives out more than it was asked for.
    service.world().wrong = Some(Wrong::FindsAll);
    assert_eq!((text(&keyring, "codes", "mail"), keyring.names("codes")), (Ok(None), Ok(vec!["mail2".into()])));
}

#[test]
fn a_keyring_that_misbehaves() {
    let bus = TestBus::start();
    let service = bus.serve(World::default());
    let keyring = bus.keyring();
    keyring.set("codes", "mail", &secret("JBSWY3DPEHPK3PXP")).unwrap();
    for (wrong, says) in [
        (Wrong::Hangs("SearchItems"), "doesn't answer"),
        (Wrong::Hangs("GetSecret"), "doesn't answer"),
        (Wrong::Fails("GetSecret"), "refused: Broken"),
        (Wrong::Fails("SearchItems"), "refused: Broken"),
        (Wrong::Iv, "makes no sense"),
        (Wrong::Padding, "makes no sense"),
        (Wrong::Huge, "makes no sense"),
        (Wrong::OtherSession, "makes no sense"),
        (Wrong::Types, "makes no sense"),
    ] {
        service.world().wrong = Some(wrong);
        let began = Instant::now();
        let error = text(&keyring, "codes", "mail").unwrap_err();
        assert!(error.contains(says) && !error.contains("JBSWY3") && !error.contains("mail"), "{error}");
        assert!(began.elapsed() < Duration::from_secs(4), "{error}");
        service.world().wrong = None;
        assert_eq!(text(&keyring, "codes", "mail"), Ok(Some("JBSWY3DPEHPK3PXP".into())), "after {error}");
    }
    for wrong in [Wrong::Hangs("CreateItem"), Wrong::Fails("CreateItem"), Wrong::Forgets, Wrong::Hangs("ReadAlias"), Wrong::Types] {
        service.world().wrong = Some(wrong);
        let error = keyring.set("codes", "new", &secret("HVR4CFHAFOWFGGFA")).unwrap_err();
        assert!(!error.contains("HVR4") && !error.contains("new"), "{error}");
    }
    assert!(keyring.remove("codes", "mail").is_err());
    service.world().wrong = Some(Wrong::Forgets);
    assert!(keyring.remove("codes", "mail").unwrap_err().contains("still in the keyring"));
    service.world().wrong = None;
    let long = secret(&"x".repeat(service::LONGEST + 1));
    assert!(keyring.set("codes", "long", &long).unwrap_err().contains("too long"));
    keyring.set("codes", "long", &secret(&"x".repeat(service::LONGEST))).unwrap();
    assert_eq!(text(&keyring, "codes", "long").unwrap().unwrap().len(), service::LONGEST);
    // A key that anybody could guess.
    service.world().wrong = Some(Wrong::WeakKey);
    let fresh = bus.keyring();
    assert!(fresh.set("codes", "mail", &secret("abc")).unwrap_err().contains("makes no sense"));
    service.world().wrong = Some(Wrong::Hangs("OpenSession"));
    assert!(fresh.names("codes").unwrap_err().contains("doesn't answer"));
}

#[test]
fn a_keyring_that_ends() {
    let bus = TestBus::start();
    let keyring = bus.keyring();
    for (round, name) in ["one", "two"].into_iter().enumerate() {
        let service = bus.serve(World::default());
        // A new one after the old one: no error in between.
        keyring.set("codes", name, &secret("abc")).unwrap();
        assert_eq!(keyring.names("codes"), Ok(vec![name.into()]), "round {round}");
        service.end();
    }
    assert!(keyring.names("codes").unwrap_err().contains("there is no keyring"));
    let service = bus.serve(World::default());
    // With a minute for the user, and a keyring that is gone.
    let patience = service::Patience { user: Duration::from_secs(60), ..keyring.patience };
    let patient = Keyring { patience, ..bus.keyring() };
    patient.set("codes", "mail", &secret("abc")).unwrap();
    {
        let mut world = service.world();
        (world.locked, world.wrong) = (true, Some(Wrong::Ends));
    }
    let began = Instant::now();
    assert!(text(&patient, "codes", "mail").unwrap_err().contains("went away"));
    assert!(began.elapsed() < Duration::from_secs(5));
    // Then the bus itself.
    let service = bus.serve(World::default());
    assert_eq!(patient.names("codes"), Ok(vec![]));
    drop((bus, service));
    assert!(patient.names("codes").unwrap_err().contains("there is no keyring"));
}

/// Whoever only looks doesn't wait for the user, whom somebody else is asking.
#[test]
fn looking_while_the_user_is_asked() {
    let bus = TestBus::start();
    let service = bus.serve(World::default());
    let patience = service::Patience { user: Duration::from_secs(1), ..bus.keyring().patience };
    let keyring = Keyring { patience, ..bus.keyring() };
    keyring.set("codes", "mail", &secret("abc")).unwrap();
    {
        let mut world = service.world();
        (world.locked, world.says) = (true, Says::Nothing);
    }
    std::thread::scope(|scope| {
        let asked = scope.spawn(|| text(&keyring, "codes", "mail"));
        while service.world().asked == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let began = Instant::now();
        assert_eq!(keyring.locked("assistant"), Ok(true));
        assert!(began.elapsed() < Duration::from_millis(500));
        assert!(asked.join().unwrap().unwrap_err().contains("no answer"));
    });
    service.world().locked = false;
    assert_eq!(keyring.locked("assistant"), Ok(false));
}

/// With a real keyring instead of ours, on the bus that `LAUNCHER_TEST_BUS` names. Never the one of the session: this writes and removes.
/// `LAUNCHER_TEST_LOCKED`: it is locked, and nobody is there to unlock it. The value is a part of what the launcher says then.
#[test]
#[ignore = "needs a keyring that was started for it"]
fn a_real_one() {
    let bus = std::env::var("LAUNCHER_TEST_BUS").unwrap();
    assert_ne!(Some(&bus), std::env::var("DBUS_SESSION_BUS_ADDRESS").ok().as_ref());
    let patience = service::Patience { user: Duration::from_secs(5), ..Default::default() };
    let keyring = Keyring::new(move || Some(bus.clone()), patience);
    if let Ok(says) = std::env::var("LAUNCHER_TEST_LOCKED") {
        let (began, locked) = (Instant::now(), keyring.locked("codes"));
        assert!(locked == Ok(true) && began.elapsed() < Duration::from_secs(2), "it looks and asks nobody: {locked:?}");
        let error = text(&keyring, "codes", "mail").unwrap_err();
        assert!(error.contains(&says), "{error}");
        eprintln!("names: {:?}", keyring.names("codes"));
        eprintln!("set: {:?}, then {:?}", keyring.set("codes", "new", &secret("abc")), text(&keyring, "codes", "new"));
        return;
    }
    assert_eq!((keyring.locked("codes"), keyring.names("codes")), (Ok(false), Ok(vec![])));
    for (owner, name, value) in
        [("codes", "mail", "first"), ("codes", "mail", "ä 🔑\n"), ("codes", "bank", ""), ("plugin:codes", "mail", "other")]
    {
        keyring.set(owner, name, &secret(value)).unwrap();
        assert_eq!(text(&keyring, owner, name), Ok(Some(value.into())));
    }
    assert_eq!(keyring.names("codes"), Ok(vec!["bank".into(), "mail".into()]));
    assert_eq!(keyring.all("codes").unwrap().len(), 2);
    let long = "x".repeat(service::LONGEST);
    keyring.set("codes", "long", &secret(&long)).unwrap();
    assert_eq!(text(&keyring, "codes", "long"), Ok(Some(long)));
    for name in ["bank", "long", "nothing"] {
        keyring.remove("codes", name).unwrap();
    }
    assert_eq!(keyring.names("codes"), Ok(vec!["mail".into()]));
}
