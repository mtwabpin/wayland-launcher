//! A keyring to test with, on a message bus of its own. It keeps nothing, and can be made to misbehave. Nothing here knows the user's bus.
use crate::crypto::{ALGORITHM, Half, Key};
use crate::service::Patience;
use crate::{Keyring, Secret};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use zbus::connection::Builder;
use zbus::message::{Header, Type};
use zbus::{Connection, Message, MessageStream, ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

pub struct TestBus {
    daemon: Child,
    dir: PathBuf,
    pub address: String,
}

impl TestBus {
    pub fn start() -> TestBus {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("keyring-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&dir).unwrap();
        // Without a folder for services: the usual configuration would start the user's keyring when somebody asks for it.
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
            dir.display()
        );
        std::fs::write(dir.join("config"), config).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", dir.join("config").display()))
            .args(["--nofork", "--nopidfile", "--nosyslog", "--print-address=1"])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("these tests need the program dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.as_mut().unwrap()).read_line(&mut address).unwrap();
        assert!(address.starts_with(&format!("unix:path={}/bus", dir.display())), "not the bus of this test: {address}");
        TestBus { daemon, dir, address: address.trim().into() }
    }

    /// What the launcher uses, with less patience.
    pub fn keyring(&self) -> Keyring {
        let (address, short) = (self.address.clone(), Duration::from_millis(400));
        Keyring::new(
            move || Some(address.clone()),
            Patience { call: short, all: Duration::from_secs(5), user: short, reads: Duration::ZERO },
        )
    }

    pub fn serve(&self, world: World) -> Pretended {
        let world = Arc::new(Mutex::new(world));
        let shared = world.clone();
        let builder = Builder::address(self.address.as_str()).name("org.freedesktop.secrets");
        // The stream is there before the name is, so that no call is lost.
        let mut calls = zbus::block_on(builder.build_message_stream()).unwrap();
        let bus = Connection::from(&calls);
        std::thread::spawn(move || {
            zbus::block_on(async {
                while let Some(Ok(message)) = next(&mut calls).await {
                    if message.message_type() == Type::MethodCall {
                        answer(&shared, &Connection::from(&calls), &message).await;
                    }
                }
            })
        });
        Pretended { world, bus }
    }
}

impl Drop for TestBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub async fn next(stream: &mut MessageStream) -> Option<zbus::Result<Message>> {
    use zbus::export::futures_core::Stream;
    std::future::poll_fn(|cx| std::pin::Pin::new(&mut *stream).poll_next(cx)).await
}

pub struct Pretended {
    world: Arc<Mutex<World>>,
    bus: Connection,
}

impl Pretended {
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }
    /// How often the user was asked, and how often a question was taken back.
    pub fn asked(&self) -> (usize, usize) {
        let world = self.world();
        (world.asked, world.dismissed)
    }
    /// The keyring ends, as after a crash.
    pub fn end(self) {
        zbus::block_on(self.bus.close()).unwrap();
    }
}

/// What the user says to the next questions.
#[derive(Clone, Copy, PartialEq)]
pub enum Says {
    Yes,
    No,
    /// They are somewhere else.
    Nothing,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Wrong {
    /// It gets this call and never answers.
    Hangs(&'static str),
    /// This call fails with an error that repeats what was sent.
    Fails(&'static str),
    /// It sends back what doesn't fit, as the encryption of a secret.
    Iv,
    Padding,
    Huge,
    OtherSession,
    /// The public number for the key is 1.
    WeakKey,
    /// Everything has another type than it should.
    Types,
    /// It says that it kept something, or removed it, and did nothing.
    Forgets,
    /// It finds everything, whatever was asked for.
    FindsAll,
    /// Ends in the middle of a question.
    Ends,
}

pub struct Kept {
    pub attributes: HashMap<String, String>,
    pub label: String,
    pub text: String,
    pub modified: u64,
}

pub struct World {
    pub items: BTreeMap<String, Kept>,
    pub locked: bool,
    /// As GNOME Keyring does it with a file that was never opened.
    pub hides_attributes: bool,
    /// None: the user has no keyring yet.
    pub home: Option<&'static str>,
    pub says: Says,
    pub wrong: Option<Wrong>,
    /// As KeePassXC: it adds marks of its own to every entry, has no collection that is always open, and leaves out in a search what is locked. When
    /// nothing is open, it shows a window of its own for a search and lets the caller wait.
    pub passxc: bool,
    /// A second collection, if there is one, and whether it is locked.
    pub work: Option<bool>,
    /// How many questions the user got.
    pub asked: usize,
    pub dismissed: usize,
    pub calls: Vec<String>,
    pub keys: HashMap<String, Key>,
    /// What happens after a yes.
    pub pending: Option<(String, Pending)>,
    pub count: u64,
}

pub enum Pending {
    Unlock(Vec<OwnedObjectPath>),
    Home,
}

impl Default for World {
    fn default() -> World {
        World {
            items: BTreeMap::new(),
            locked: false,
            hides_attributes: false,
            home: Some("/org/freedesktop/secrets/collection/login"),
            says: Says::Yes,
            wrong: None,
            passxc: false,
            work: None,
            asked: 0,
            dismissed: 0,
            calls: vec![],
            keys: HashMap::new(),
            pending: None,
            count: 0,
        }
    }
}

impl World {
    /// Puts an entry there that the launcher didn't make.
    pub fn plant(&mut self, attributes: &[(&str, &str)], text: &str, modified: u64) -> String {
        self.plant_in("/org/freedesktop/secrets/collection/other", attributes, text, modified)
    }
    /// The second collection.
    pub fn plant_at_work(&mut self, attributes: &[(&str, &str)], text: &str) -> String {
        self.plant_in(WORK, attributes, text, 1)
    }
    /// Whether this collection, or the one of this entry, is locked.
    fn shut(&self, path: &str) -> bool {
        match path {
            SESSION => false,
            _ if path.starts_with(WORK) => self.work == Some(true),
            _ => self.locked,
        }
    }
    fn plant_in(&mut self, collection: &str, attributes: &[(&str, &str)], text: &str, modified: u64) -> String {
        self.count += 1;
        let path = format!("{collection}/{}", self.count);
        let attributes = attributes.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        self.items.insert(path.clone(), Kept { attributes, label: String::new(), text: text.into(), modified });
        path
    }
    pub fn texts(&self) -> Vec<&str> {
        self.items.values().map(|i| i.text.as_str()).collect()
    }
}

const WORK: &str = "/org/freedesktop/secrets/collection/work";
const SESSION: &str = "/org/freedesktop/secrets/collection/session";
const ERROR: &str = "org.freedesktop.Secret.Error";

fn path(text: &str) -> OwnedObjectPath {
    ObjectPath::try_from(text.to_string()).unwrap().into()
}

async fn answer(world: &Mutex<World>, bus: &Connection, message: &Message) {
    let head = message.header();
    let (at, method) = (head.path().unwrap().to_string(), head.member().unwrap().to_string());
    let wrong = {
        let mut world = world.lock().unwrap();
        world.calls.push(method.clone());
        world.wrong
    };
    match wrong {
        Some(Wrong::Hangs(name)) if name == method => return,
        Some(Wrong::Fails(name)) if name == method => {
            let _ = bus.reply_error(&head, format!("{ERROR}.Broken"), &format!("{message:?} {:?}", message.body())).await;
            return;
        }
        Some(Wrong::Types) if method != "OpenSession" => {
            let _ = bus.reply(&head, &("no", 7u8)).await;
            return;
        }
        _ => {}
    }
    let sent = match method.as_str() {
        "Prompt" => prompt(world, bus, &head, &at).await,
        _ => reply(world, bus, message, &head, &at, &method).await,
    };
    // The one who asked may have gone meanwhile.
    drop(sent);
}

async fn prompt(world: &Mutex<World>, bus: &Connection, head: &Header<'_>, at: &str) -> zbus::Result<()> {
    bus.reply(head, &()).await?;
    let (says, wrong) = {
        let mut world = world.lock().unwrap();
        world.asked += 1;
        (world.says, world.wrong)
    };
    if wrong == Some(Wrong::Ends) {
        return bus.clone().close().await;
    }
    if says == Says::Nothing {
        return Ok(());
    }
    let result = {
        let mut world = world.lock().unwrap();
        match world.pending.take().filter(|p| says == Says::Yes && p.0 == at) {
            Some((_, Pending::Unlock(paths))) => {
                if paths.iter().any(|p| p.starts_with(WORK)) {
                    world.work = Some(false);
                }
                if paths.iter().any(|p| !p.starts_with(WORK)) {
                    world.locked = false;
                }
                Variant::from(Vec::<OwnedObjectPath>::new())
            }
            Some((_, Pending::Home)) => {
                world.home = Some("/org/freedesktop/secrets/collection/new");
                Variant::from(path(world.home.unwrap()))
            }
            None => Variant::from(""),
        }
    };
    bus.emit_signal(None::<&str>, at, "org.freedesktop.Secret.Prompt", "Completed", &(says == Says::No, result)).await
}

async fn reply(world: &Mutex<World>, bus: &Connection, message: &Message, head: &Header<'_>, at: &str, method: &str) -> zbus::Result<()> {
    let body = message.body();
    let (locked, mute) = {
        let world = world.lock().unwrap();
        (world.shut(at), world.passxc && (world.locked || world.home.is_none()) && world.work != Some(false))
    };
    let nothing = path("/");
    let question = |what| {
        let mut world = world.lock().unwrap();
        world.count += 1;
        let at = format!("/org/freedesktop/secrets/prompt/{}", world.count);
        world.pending = Some((at.clone(), what));
        path(&at)
    };
    match method {
        "OpenSession" => {
            let (algorithm, theirs): (String, OwnedVariant) = body.deserialize()?;
            assert_eq!(algorithm, ALGORITHM);
            let half = Half::new().unwrap();
            let (session, wrong) = {
                let mut world = world.lock().unwrap();
                world.count += 1;
                let session = format!("/org/freedesktop/secrets/session/{}", world.count);
                world.keys.insert(session.clone(), half.key(&Vec::<u8>::try_from(theirs)?).unwrap());
                (session, world.wrong)
            };
            let ours = if wrong == Some(Wrong::WeakKey) { vec![1] } else { half.public() };
            bus.reply(head, &(Variant::from(ours), path(&session))).await
        }
        "SearchItems" if mute => Ok(()),
        "SearchItems" => {
            let wanted: HashMap<String, String> = body.deserialize()?;
            let found = {
                let world = world.lock().unwrap();
                let fits = |i: &Kept| wanted.iter().all(|(k, v)| i.attributes.get(k) == Some(v));
                let all = world.items.iter().filter(|(_, i)| world.wrong == Some(Wrong::FindsAll) || fits(i));
                let (shut, open): (Vec<_>, Vec<_>) = all.map(|(p, _)| path(p)).partition(|p| world.shut(p));
                (open, if world.passxc { vec![] } else { shut })
            };
            bus.reply(head, &found).await
        }
        "GetAll" => {
            let all = {
                let world = world.lock().unwrap();
                world.items.get(at).map(|item| {
                    let mut attributes = item.attributes.clone();
                    if world.passxc {
                        attributes.extend([("Uuid".to_string(), at.to_string()), ("Title".into(), item.label.clone())]);
                    }
                    if locked && world.hides_attributes {
                        attributes.clear();
                    }
                    HashMap::from([
                        ("Attributes", Variant::from(attributes)),
                        ("Modified", Variant::from(item.modified)),
                        ("Label", Variant::from(item.label.clone())),
                    ])
                })
            };
            match all {
                Some(all) => bus.reply(head, &all).await,
                None => bus.reply_error(head, "org.freedesktop.DBus.Error.UnknownObject", &"").await,
            }
        }
        "Get" => {
            let (_, name): (String, String) = body.deserialize()?;
            let answer = {
                let world = world.lock().unwrap();
                let all = world.home.into_iter().chain(world.work.map(|_| WORK)).chain((!world.passxc).then_some(SESSION));
                if name == "Collections" { Variant::from(all.map(path).collect::<Vec<_>>()) } else { Variant::from(locked) }
            };
            bus.reply(head, &answer).await
        }
        "ReadAlias" => {
            let alias: String = body.deserialize()?;
            let found = {
                let world = world.lock().unwrap();
                if alias == "default" { world.home } else { (alias == "session" && !world.passxc).then_some(SESSION) }
            };
            bus.reply(head, &path(found.unwrap_or("/"))).await
        }
        "Unlock" => {
            let paths: Vec<OwnedObjectPath> = body.deserialize()?;
            bus.reply(head, &(Vec::<OwnedObjectPath>::new(), question(Pending::Unlock(paths)))).await
        }
        "CreateCollection" => bus.reply(head, &(nothing, question(Pending::Home))).await,
        "Dismiss" => {
            world.lock().unwrap().dismissed += 1;
            bus.reply(head, &()).await
        }
        _ if locked => bus.reply_error(head, format!("{ERROR}.IsLocked"), &"locked").await,
        "CreateItem" => {
            type Wire = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);
            let (mut about, secret, replace): (HashMap<String, OwnedVariant>, Wire, bool) = body.deserialize()?;
            let attributes = about.remove("org.freedesktop.Secret.Item.Attributes").unwrap();
            let attributes = HashMap::<String, String>::try_from(attributes)?;
            let label = String::try_from(about.remove("org.freedesktop.Secret.Item.Label").unwrap())?;
            let made = {
                let mut world = world.lock().unwrap();
                let text = world.keys[secret.0.as_str()].decrypt(&secret.1, &secret.2).unwrap().to_string();
                world.count += 1;
                let home = world.home.unwrap();
                let same = world.items.iter().find(|(p, i)| p.starts_with(home) && i.attributes == attributes).map(|(p, _)| p.clone());
                let at = same.filter(|_| replace).unwrap_or_else(|| format!("{home}/{}", world.count));
                if world.wrong != Some(Wrong::Forgets) {
                    let modified = 1_000_000 + world.count;
                    world.items.insert(at.clone(), Kept { attributes, label, text, modified });
                }
                path(&at)
            };
            bus.reply(head, &(made, nothing)).await
        }
        "GetSecret" => {
            let session: OwnedObjectPath = body.deserialize()?;
            let answer = {
                let world = world.lock().unwrap();
                let key = world.keys.get(session.as_str());
                key.zip(world.items.get(at)).map(|(key, item)| {
                    let (iv, data) = key.encrypt(&item.text).unwrap();
                    match world.wrong {
                        Some(Wrong::Iv) => (session.clone(), iv[..3].to_vec(), data),
                        Some(Wrong::Padding) => (session.clone(), iv, vec![5; 32]),
                        Some(Wrong::Huge) => (session.clone(), iv, vec![0; 3 << 20]),
                        Some(Wrong::OtherSession) => (path("/other"), iv, data),
                        _ => (session.clone(), iv, data),
                    }
                })
            };
            match answer {
                Some((session, iv, data)) => bus.reply(head, &((session, iv, data, "text/plain"),)).await,
                None => bus.reply_error(head, format!("{ERROR}.NoSuchObject"), &"").await,
            }
        }
        "Delete" => {
            {
                let mut world = world.lock().unwrap();
                if world.wrong != Some(Wrong::Forgets) {
                    world.items.remove(at);
                }
            }
            bus.reply(head, &nothing).await
        }
        other => panic!("the launcher called {other}, which the keyring for tests doesn't know"),
    }
}

pub fn secret(text: &str) -> Secret {
    Secret::new(text.into())
}
