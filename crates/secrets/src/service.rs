//! The calls to the Secret Service, as in <https://specifications.freedesktop.org/secret-service-spec/latest/>.
//!
//! Whatever answers here may be broken or lie: each call has a limit in time and in size, and what a search finds is looked at again. It is
//! still the keyring, though. What it gets to keep, it knows.
use crate::crypto::{ALGORITHM, Half, Key};
use launcher_core::{NAME, Secret};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use zbus::connection::Builder;
use zbus::export::futures_core::Stream;
use zbus::message::Type as Sort;
use zbus::{Connection, DynamicType, MatchRule, MessageStream, ObjectPath, OwnedObjectPath, OwnedVariant, Type, Variant, fdo};

const NAMED: &str = "org.freedesktop.secrets";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const ITEM: &str = "org.freedesktop.Secret.Item";
const PROMPT: &str = "org.freedesktop.Secret.Prompt";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Longer ones are neither kept nor read. A key has some 50 letters.
pub const LONGEST: usize = 64 << 10;
/// Of one answer, in bytes. The bus itself would let 128 MB through.
const LARGEST: usize = 1 << 20;
/// How many entries of one owner, at most.
const MOST: usize = 1000;
/// How many collections of a keyring are looked at.
const COLLECTIONS: usize = 50;
/// How often to look whether the keyring is still there, while the user reads its question.
const LOOK: Duration = Duration::from_secs(2);

/// How long to wait, at most.
#[derive(Clone, Copy, Debug)]
pub struct Patience {
    /// For one answer.
    pub call: Duration,
    /// For everything together, without the time that the user takes.
    pub all: Duration,
    /// For the user, who has to find a password.
    pub user: Duration,
    /// A no that comes sooner isn't from the user. GNOME Keyring says it by itself when the program for its questions isn't installed.
    pub reads: Duration,
}

impl Default for Patience {
    fn default() -> Patience {
        Patience {
            call: Duration::from_secs(10),
            all: Duration::from_secs(30),
            user: Duration::from_secs(120),
            reads: Duration::from_millis(300),
        }
    }
}

/// Why something didn't work. Never with a word of what the keyring wrote about it, which may repeat what was sent.
#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// No keyring, or no bus.
    Nobody,
    /// The connection or the keyring from before isn't there any more.
    Gone,
    /// It went away while the user was asked. Not to be tried again, or they are asked twice.
    Died,
    Silent,
    /// Still, although the user was asked or could have been.
    Locked,
    /// It has nothing that could be unlocked.
    Empty,
    /// It isn't in what is open, and something else is still locked.
    Unseen,
    No,
    /// It wanted to ask the user, and couldn't.
    Mute,
    Unanswered,
    /// The entry was there a moment ago.
    Missing,
    /// An answer that doesn't fit the question.
    Strange,
    TooLong,
    /// It said that it is kept, or removed, and it isn't.
    Lied(&'static str),
    /// With the name of its error.
    Refused(String),
    /// Something in this computer.
    System(String),
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Trouble::Nobody => {
                "there is no keyring to keep it in: no Secret Service, such as GNOME Keyring or KeePassXC, is running and answers"
            }
            Trouble::Gone | Trouble::Died => "the keyring went away. Is it still running?",
            Trouble::Silent => "the keyring doesn't answer",
            Trouble::Locked => "the keyring is locked",
            Trouble::Unseen => "there is nothing in what is open of the keyring, and another part of it is still locked. It may be in there",
            Trouble::Empty => "no keyring is open. With KeePassXC, open your database first",
            Trouble::No => "the keyring asked you, and the answer was no",
            Trouble::Mute => {
                "the keyring is locked, and its window for the password didn't open. For GNOME Keyring that window comes from the package “gcr”"
            }
            Trouble::Unanswered => "the keyring asked you something, and there was no answer",
            Trouble::Missing => "this entry isn't in the keyring any more",
            Trouble::Strange => "the keyring sent something that makes no sense",
            Trouble::TooLong => "this is too long for a password or a key",
            Trouble::Lied(what) => what,
            Trouble::Refused(name) => return write!(f, "the keyring refused: {name}"),
            Trouble::System(why) => why,
        })
    }
}

impl From<zbus::Error> for Trouble {
    fn from(error: zbus::Error) -> Trouble {
        use fdo::Error as E;
        match error {
            zbus::Error::FDO(e) => match *e {
                E::ServiceUnknown(_) | E::NameHasNoOwner(_) | E::NoReply(_) | E::Disconnected(_) => Trouble::Gone,
                E::Timeout(_) | E::TimedOut(_) => Trouble::Silent,
                E::UnknownObject(_) => Trouble::Missing,
                E::ZBus(e) => e.into(),
                e => Trouble::Refused(last(zbus::DBusError::name(&e).as_str())),
            },
            zbus::Error::MethodError(name, ..) => match name.as_str() {
                "org.freedesktop.Secret.Error.IsLocked" => Trouble::Locked,
                "org.freedesktop.Secret.Error.NoSession" => Trouble::Gone,
                "org.freedesktop.Secret.Error.NoSuchObject" => Trouble::Missing,
                name => Trouble::Refused(last(name)),
            },
            // zbus has a limit too, and it may be the first of the two.
            zbus::Error::InputOutput(e) if e.kind() == std::io::ErrorKind::TimedOut => Trouble::Silent,
            zbus::Error::InputOutput(_) | zbus::Error::Connection(..) => Trouble::Gone,
            _ => Trouble::Strange,
        }
    }
}

/// "org.freedesktop.DBus.Error.NotSupported" without what is the same in all.
fn last(name: &str) -> String {
    name.rsplit('.').next().unwrap_or_default().chars().take(60).collect()
}

/// None when it takes longer.
async fn within<F: Future>(time: Duration, work: F) -> Option<F::Output> {
    zruntime::SharedRuntime::current().ok()?.timeout(time, work).await.ok()
}

/// A connection to a keyring, with a key for what goes over it. It stays, because some keyrings remember for each connection what the user has
/// allowed, and it costs nothing while nobody asks for anything.
pub struct Link {
    bus: Connection,
    /// The address of the program that answered first. Nobody else gets what was encrypted for it.
    keyring: String,
    session: OwnedObjectPath,
    key: Key,
}

impl Link {
    pub async fn new(address: &str, patience: Patience) -> Result<Link, Trouble> {
        // The limit is for what zbus does by itself, such as the rules for signals.
        let build = Builder::address(address).method_timeout(patience.call).build();
        let bus = within(patience.call, build).await.ok_or(Trouble::Silent)?.map_err(|_| Trouble::Nobody)?;
        let half = Half::new().map_err(Trouble::System)?;
        let body = (ALGORITHM, Variant::from(half.public()));
        let call = bus.call_method(Some(NAMED), "/org/freedesktop/secrets", Some(SERVICE), "OpenSession", &body);
        let reply = match within(patience.call, call).await.ok_or(Trouble::Silent)? {
            Ok(reply) => reply,
            // Nobody has the name, or the program that should start for it doesn't.
            Err(zbus::Error::FDO(e)) if !matches!(*e, fdo::Error::NotSupported(_) | fdo::Error::AccessDenied(_)) => {
                return Err(Trouble::Nobody);
            }
            Err(e) => return Err(e.into()),
        };
        let body = reply.body();
        if body.len() > LARGEST {
            return Err(Trouble::Strange);
        }
        let (theirs, session): (OwnedVariant, OwnedObjectPath) = body.deserialize().map_err(|_| Trouble::Strange)?;
        let theirs = Vec::<u8>::try_from(theirs).map_err(|_| Trouble::Strange)?;
        let key = half.key(&theirs).ok_or(Trouble::Strange)?;
        let keyring = reply.header().sender().ok_or(Trouble::Strange)?.to_string();
        Ok(Link { bus, keyring, session, key })
    }
}

/// An entry that can be read now.
struct Found {
    path: OwnedObjectPath,
    name: String,
    modified: u64,
}

/// What a search can see. KeePassXC leaves out what is locked. And when nothing is open, it shows a window of its own and doesn't answer before the
/// user has unlocked something: so nobody may search then.
struct Sight {
    open: bool,
    /// The locked collections that a search leaves out.
    unseen: Vec<OwnedObjectPath>,
}

/// What a search finds.
struct Finds {
    open: Vec<Found>,
    /// With the name, if the keyring tells it before it is unlocked.
    shut: Vec<(OwnedObjectPath, Option<String>)>,
}

impl Finds {
    /// The newest of each name. There can be several, for example from another program that brought two files together.
    fn newest(self) -> Vec<Found> {
        let mut all = self.open;
        all.sort_by(|a, b| a.name.cmp(&b.name).then(b.modified.cmp(&a.modified)));
        all.dedup_by(|a, b| a.name == b.name);
        all
    }
}

/// One thing that somebody wants of the keyring.
pub struct Talk<'a> {
    link: &'a Link,
    patience: Patience,
    until: Cell<Instant>,
    /// The user is being asked something.
    asking: &'a AtomicBool,
}

type Reply<T> = Result<T, Trouble>;

impl<'a> Talk<'a> {
    pub fn new(link: &'a Link, patience: Patience, asking: &'a AtomicBool) -> Talk<'a> {
        Talk { link, patience, until: (Instant::now() + patience.all).into(), asking }
    }

    async fn call<B, R>(&self, path: &ObjectPath<'_>, interface: &str, method: &str, body: &B) -> Reply<R>
    where
        B: Serialize + DynamicType,
        R: DeserializeOwned + Type,
    {
        self.call_to(&self.link.keyring, path, interface, method, body).await
    }
    async fn call_to<B, R>(&self, to: &str, path: &ObjectPath<'_>, interface: &str, method: &str, body: &B) -> Reply<R>
    where
        B: Serialize + DynamicType,
        R: DeserializeOwned + Type,
    {
        let left = self.until.get().saturating_duration_since(Instant::now()).min(self.patience.call);
        let call = self.link.bus.call_method(Some(to), path, Some(interface), method, body);
        let body = within(left, call).await.ok_or(Trouble::Silent)??.body();
        if body.len() > LARGEST {
            return Err(Trouble::Strange);
        }
        body.deserialize().map_err(|_| Trouble::Strange)
    }
    async fn service<B: Serialize + DynamicType, R: DeserializeOwned + Type>(&self, method: &str, body: &B) -> Reply<R> {
        self.call(&ObjectPath::from_static_str_unchecked("/org/freedesktop/secrets"), SERVICE, method, body).await
    }

    // ---------- the user ----------

    /// Lets the keyring ask the user, if it wants to. `path` is what it gave for that: "/" when there is nothing to ask.
    async fn ask(&self, path: &OwnedObjectPath) -> Reply<Option<OwnedVariant>> {
        if path.as_str() == "/" {
            return Ok(None);
        }
        let began = Instant::now();
        self.asking.store(true, Ordering::Relaxed);
        let answer = self.answer(path).await;
        self.asking.store(false, Ordering::Relaxed);
        self.until.set(self.until.get() + began.elapsed());
        answer.map(Some)
    }

    async fn answer(&self, path: &OwnedObjectPath) -> Reply<OwnedVariant> {
        let (began, end) = (Instant::now(), Instant::now() + self.patience.user);
        let rule = MatchRule::builder().msg_type(Sort::Signal).sender(self.link.keyring.as_str());
        let rule = rule.path(path.as_str()).interface(PROMPT).member("Completed").build().map_err(|_| Trouble::Strange)?;
        // Before the question, so that no answer is missed.
        let mut answers = pin!(MessageStream::for_match_rule(rule, &self.link.bus, None).await?);
        let () = self.call(path, PROMPT, "Prompt", &"").await?;
        loop {
            let next = std::future::poll_fn(|cx| Pin::new(&mut answers).poll_next(cx));
            match within(LOOK.min(end.saturating_duration_since(Instant::now())), next).await {
                Some(Some(Ok(message))) => {
                    let body = message.body();
                    if body.len() > LARGEST {
                        return Err(Trouble::Strange);
                    }
                    let (dismissed, result): (bool, OwnedVariant) = body.deserialize().map_err(|_| Trouble::Strange)?;
                    return match dismissed {
                        true if began.elapsed() < self.patience.reads => Err(Trouble::Mute),
                        true => Err(Trouble::No),
                        false => Ok(result),
                    };
                }
                Some(_) => return Err(Trouble::Died),
                None if Instant::now() >= end => {
                    self.until.set(self.until.get().max(Instant::now() + LOOK));
                    let _: Reply<()> = self.call(path, PROMPT, "Dismiss", &()).await;
                    return Err(Trouble::Unanswered);
                }
                None => {}
            }
            // The bus knows, also when the keyring does nothing else while it asks.
            let bus = ObjectPath::from_static_str_unchecked("/org/freedesktop/DBus");
            self.until.set(self.until.get().max(Instant::now() + LOOK));
            let there = self.call_to("org.freedesktop.DBus", &bus, "org.freedesktop.DBus", "NameHasOwner", &self.link.keyring).await;
            if !there.unwrap_or(false) {
                return Err(Trouble::Died);
            }
        }
    }

    async fn unlock(&self, paths: Vec<OwnedObjectPath>) -> Reply<()> {
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = self.service("Unlock", &(paths,)).await?;
        self.ask(&prompt).await.map(drop)
    }

    // ---------- looking ----------

    async fn sight(&self) -> Reply<Sight> {
        let service = ObjectPath::from_static_str_unchecked("/org/freedesktop/secrets");
        let all: OwnedVariant = self.call(&service, PROPERTIES, "Get", &(SERVICE, "Collections")).await?;
        let all = Vec::<OwnedObjectPath>::try_from(all).map_err(|_| Trouble::Strange)?;
        let mut sight = Sight { open: false, unseen: vec![] };
        for collection in all.into_iter().take(COLLECTIONS) {
            match self.shut(&collection).await {
                Ok(true) => sight.unseen.push(collection),
                Ok(false) => sight.open = true,
                Err(Trouble::Missing) => {}
                Err(e) => return Err(e),
            }
        }
        // GNOME Keyring finds entries that are locked as well. It is known by the collection for the session, which the others don't have.
        if sight.open && !sight.unseen.is_empty() && self.alias("session").await?.as_str() != "/" {
            sight.unseen.clear();
        }
        Ok(sight)
    }
    async fn alias(&self, name: &str) -> Reply<OwnedObjectPath> {
        self.service("ReadAlias", &name).await
    }
    async fn shut(&self, collection: &OwnedObjectPath) -> Reply<bool> {
        let locked: OwnedVariant = self.call(collection, PROPERTIES, "Get", &(COLLECTION, "Locked")).await?;
        bool::try_from(locked).map_err(|_| Trouble::Strange)
    }

    /// Everything that has our marks, this owner, and this name if there is one.
    async fn look(&self, owner: &str, name: Option<&str>) -> Reply<Finds> {
        let wanted = marks(owner, name);
        let (open, shut): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = self.service("SearchItems", &(&wanted,)).await?;
        if open.len() + shut.len() > MOST {
            return Err(Trouble::Strange);
        }
        let mut finds = Finds { open: vec![], shut: vec![] };
        for (path, locked) in open.into_iter().map(|p| (p, false)).chain(shut.into_iter().map(|p| (p, true))) {
            let all: Reply<HashMap<String, OwnedVariant>> = self.call(&path, PROPERTIES, "GetAll", &ITEM).await;
            let mut all = match all {
                Ok(all) => all,
                Err(Trouble::Missing) => continue, // Removed in this moment.
                Err(_) if locked => HashMap::new(),
                Err(e) => return Err(e),
            };
            let has = all.remove("Attributes").and_then(|a| HashMap::<String, String>::try_from(a).ok()).unwrap_or_default();
            // Some keyrings add marks of their own, so there may be more than ours.
            let ours = wanted.iter().all(|(k, v)| has.get(*k).is_some_and(|h| h == v));
            let called = has.get("name").filter(|_| ours).cloned();
            match called {
                // GNOME Keyring has only traces of the marks before it is unlocked. Then they are looked at afterwards.
                name if locked => finds.shut.push((path, name)),
                Some(name) => {
                    let modified = all.remove("Modified").and_then(|m| u64::try_from(m).ok()).unwrap_or_default();
                    finds.open.push(Found { path, name, modified });
                }
                None => {}
            }
        }
        Ok(finds)
    }

    /// The same, after the user has unlocked what is locked. `enough`: that isn't necessary.
    async fn look_inside(&self, owner: &str, name: Option<&str>, enough: impl Fn(&Finds) -> bool) -> Reply<Finds> {
        let mut sight = self.sight().await?;
        if !sight.open {
            let home = self.alias("default").await?;
            let one = sight.unseen.iter().find(|c| **c == home).or(sight.unseen.first()).ok_or(Trouble::Empty)?;
            self.unlock(vec![one.clone()]).await?;
            sight = self.sight().await?;
            if !sight.open {
                return Err(Trouble::Locked);
            }
        }
        let mut finds = self.look(owner, name).await?;
        if finds.open.is_empty() && finds.shut.is_empty() && !sight.unseen.is_empty() {
            // Never say that there is nothing, while it may be where nobody can look. Whoever believes it makes a new key, or thinks theirs is lost.
            match self.unlock(sight.unseen).await {
                Ok(()) | Err(Trouble::No | Trouble::Mute | Trouble::Unanswered) => {}
                Err(e) => return Err(e),
            }
            finds = self.look(owner, name).await?;
            if finds.open.is_empty() && finds.shut.is_empty() && !self.sight().await?.unseen.is_empty() {
                return Err(Trouble::Unseen);
            }
        }
        if finds.shut.is_empty() || enough(&finds) {
            return Ok(finds);
        }
        self.unlock(finds.shut.into_iter().map(|s| s.0).collect()).await?;
        let finds = self.look(owner, name).await?;
        // The user may have allowed only some of them.
        if finds.open.is_empty() && !finds.shut.is_empty() { Err(Trouble::Locked) } else { Ok(finds) }
    }

    async fn read(&self, path: &OwnedObjectPath) -> Reply<Secret> {
        type Wire = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);
        let (session, iv, data, _): Wire = self.call(path, ITEM, "GetSecret", &self.link.session).await?;
        if session != self.link.session || data.len() > LONGEST + 16 {
            return Err(Trouble::Strange);
        }
        let mut text = self.link.key.decrypt(&iv, &data).ok_or(Trouble::Strange)?;
        Ok(Secret::new(std::mem::take(&mut *text)))
    }

    // ---------- what the launcher wants ----------

    pub async fn get(&self, owner: &str, name: &str) -> Reply<Option<Secret>> {
        let finds = self.look_inside(owner, Some(name), |f| !f.open.is_empty()).await?;
        match finds.newest().first() {
            Some(found) => self.read(&found.path).await.map(Some),
            None => Ok(None),
        }
    }

    pub async fn all(&self, owner: &str) -> Reply<Vec<(String, Secret)>> {
        let mut all = vec![];
        for found in self.look_inside(owner, None, |_| false).await?.newest() {
            match self.read(&found.path).await {
                Ok(secret) => all.push((found.name, secret)),
                Err(Trouble::Missing) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(all)
    }

    pub async fn names(&self, owner: &str) -> Reply<Vec<String>> {
        let finds = self.look_inside(owner, None, |f| f.shut.iter().all(|s| s.1.is_some())).await?;
        let mut names: Vec<_> = finds.open.into_iter().map(|f| f.name).chain(finds.shut.into_iter().filter_map(|s| s.1)).collect();
        names.sort();
        names.dedup();
        Ok(names)
    }

    /// Also when there is nothing yet, and the user would be asked before the first one is kept, or when it may be where nobody can look.
    pub async fn locked(&self, owner: &str) -> Reply<bool> {
        let sight = self.sight().await?;
        if !sight.open {
            return Ok(true);
        }
        let finds = self.look(owner, None).await?;
        if !finds.shut.is_empty() || !finds.open.is_empty() {
            return Ok(!finds.shut.is_empty());
        }
        if !sight.unseen.is_empty() {
            return Ok(true);
        }
        let home = self.alias("default").await?;
        if home.as_str() == "/" { Ok(true) } else { self.shut(&home).await }
    }

    /// Where new entries go. The user may be asked to make a first keyring.
    async fn home(&self) -> Reply<OwnedObjectPath> {
        let path = self.alias("default").await?;
        if path.as_str() != "/" {
            if self.shut(&path).await? {
                self.unlock(vec![path.clone()]).await?;
            }
            return Ok(path);
        }
        let label = HashMap::from([("org.freedesktop.Secret.Collection.Label", Variant::from("Default"))]);
        let (path, prompt): (OwnedObjectPath, OwnedObjectPath) = self.service("CreateCollection", &(label, "default")).await?;
        self.made(path, &prompt).await
    }
    /// Something new is there at once, or after a question to the user.
    async fn made(&self, path: OwnedObjectPath, prompt: &OwnedObjectPath) -> Reply<OwnedObjectPath> {
        let path = match self.ask(prompt).await? {
            Some(answer) => OwnedObjectPath::try_from(answer).map_err(|_| Trouble::Strange)?,
            None => path,
        };
        if path.as_str() == "/" { Err(Trouble::Strange) } else { Ok(path) }
    }

    pub async fn set(&self, owner: &str, name: &str, secret: &Secret) -> Reply<()> {
        if secret.reveal().len() > LONGEST {
            return Err(Trouble::TooLong);
        }
        let home = self.home().await?;
        let (iv, data) = self.link.key.encrypt(secret.reveal()).map_err(Trouble::System)?;
        let label = format!("{NAME}: {owner}, {name}");
        let about = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Variant::from(label)),
            ("org.freedesktop.Secret.Item.Attributes", Variant::from(marks(owner, Some(name)))),
        ]);
        let body = (about, (&self.link.session, iv, data, "text/plain"), true);
        let (path, prompt): (OwnedObjectPath, OwnedObjectPath) = self.call(&home, COLLECTION, "CreateItem", &body).await?;
        let path = self.made(path, &prompt).await?;
        // Whoever sets a key throws the paper away that it was on.
        match self.read(&path).await {
            Ok(kept) if kept == *secret => {}
            Err(Trouble::Locked) => {}
            Ok(_) | Err(Trouble::Missing) => return Err(Trouble::Lied("the keyring didn't keep it")),
            Err(e) => return Err(e),
        }
        // An older one with this name, in another collection, must not come back later. What doesn't let itself be removed is older all the same.
        for old in self.look(owner, Some(name)).await?.open.into_iter().filter(|f| f.path != path) {
            let _ = self.delete(&old.path).await;
        }
        Ok(())
    }

    async fn delete(&self, path: &OwnedObjectPath) -> Reply<()> {
        match self.call(path, ITEM, "Delete", &()).await {
            Ok(prompt) => self.ask(&prompt).await.map(drop),
            Err(Trouble::Missing) => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub async fn remove(&self, owner: &str, name: &str) -> Reply<()> {
        let finds = self.look_inside(owner, Some(name), |_| false).await?;
        for found in finds.open {
            self.delete(&found.path).await?;
        }
        let left = self.look(owner, Some(name)).await?;
        if left.open.is_empty() && left.shut.is_empty() { Ok(()) } else { Err(Trouble::Lied("it is still in the keyring")) }
    }
}

/// What our entries can be found by. Anybody on this computer can read it, also while the keyring is locked: so never a value.
fn marks<'a>(owner: &'a str, name: Option<&'a str>) -> HashMap<&'a str, &'a str> {
    let mut marks = HashMap::from([("application", NAME), ("owner", owner)]);
    marks.extend(name.map(|name| ("name", name)));
    marks
}
