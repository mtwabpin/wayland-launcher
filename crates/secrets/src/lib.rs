//! Keeps keys and passwords in the keyring of the desktop, over the Secret Service. Nobody else talks to it.
//!
//! **What it protects against:** whoever reads the files of the launcher, its log, a backup, or messages on the bus that somebody recorded.
//! **What it doesn't:** another program of the same user. It can ask the keyring as we do, pretend to be the keyring, or read our memory. Only the
//! keyring can put something against the first of these, and KeePassXC does, with a question.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
mod crypto;
mod service;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use launcher_core::{Secret, Secrets};
use service::{Link, Patience, Talk, Trouble};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Connects only when somebody asks for a secret: whoever keeps none pays nothing for this.
pub fn keyring() -> Arc<dyn Secrets> {
    Arc::new(Keyring::new(address, Patience::default()))
}

struct Keyring {
    address: Box<dyn Fn() -> Option<String> + Send + Sync>,
    patience: Patience,
    /// One at a time: two questions of the keyring beside each other would only confuse.
    link: Mutex<Option<Link>>,
    asking: AtomicBool,
}

impl Keyring {
    fn new(address: impl Fn() -> Option<String> + Send + Sync + 'static, patience: Patience) -> Keyring {
        Keyring { address: Box::new(address), patience, link: Mutex::default(), asking: AtomicBool::new(false) }
    }

    fn talk<T>(&self, work: impl AsyncFn(&Talk) -> Result<T, Trouble>) -> Result<T, String> {
        // It is replaced as a whole, so a crash with the lock leaves nothing half done.
        let mut link = launcher_core::lock(&self.link);
        self.asking.store(false, Ordering::Relaxed);
        let result = zbus::block_on(async {
            // The keyring may have been started again since the last time.
            if let Some(old) = &*link {
                match work(&Talk::new(old, self.patience, &self.asking)).await {
                    Err(Trouble::Gone) => *link = None,
                    other => return other,
                }
            }
            let new = Link::new(&(self.address)().ok_or(Trouble::Nobody)?, self.patience).await?;
            work(&Talk::new(link.insert(new), self.patience, &self.asking)).await
        });
        if matches!(result, Err(Trouble::Gone | Trouble::Died | Trouble::Silent | Trouble::Strange)) {
            *link = None;
        }
        result.map_err(|trouble| trouble.to_string())
    }

    /// Everything this owner has, with one question to the user at most.
    fn all(&self, owner: &str) -> Result<Vec<(String, Secret)>, String> {
        self.talk(async |talk| talk.all(owner).await)
    }

    /// Whether the user would have to unlock something, or say yes, before this owner's secrets can be read. Never asks them.
    fn locked(&self, owner: &str) -> Result<bool, String> {
        // Somebody else waits for the user right now, perhaps for minutes.
        if self.asking.load(Ordering::Relaxed) {
            return Ok(true);
        }
        self.talk(async |talk| talk.locked(owner).await)
    }
}

impl Secrets for Keyring {
    fn get(&self, owner: &str, name: &str) -> Result<Option<Secret>, String> {
        self.talk(async |talk| talk.get(owner, name).await)
    }
    fn set(&self, owner: &str, name: &str, secret: &Secret) -> Result<(), String> {
        self.talk(async |talk| talk.set(owner, name, secret).await)
    }
    fn remove(&self, owner: &str, name: &str) -> Result<(), String> {
        self.talk(async |talk| talk.remove(owner, name).await)
    }
    fn names(&self, owner: &str) -> Result<Vec<String>, String> {
        self.talk(async |talk| talk.names(owner).await)
    }
}

/// The message bus of the session the launcher runs in.
fn address() -> Option<String> {
    // Never the user's own keyring in a test.
    if cfg!(test) {
        return None;
    }
    let set = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    set("DBUS_SESSION_BUS_ADDRESS").or_else(|| set("XDG_RUNTIME_DIR").map(|dir| format!("unix:path={dir}/bus")))
}
