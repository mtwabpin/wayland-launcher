//! Keys and passwords. They are only in the keyring of the desktop (the Secret Service), never in a file of the launcher, the log, the history
//! or the backup. The crate `launcher-secrets` talks to the keyring; everybody else gets an `Arc<dyn Secrets>`.
use std::collections::BTreeMap;
use std::sync::Mutex;
use zeroize::Zeroize;

/// Its text doesn't show up in a message for programmers, and it is wiped from memory at the end.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: String) -> Secret {
        Secret(text)
    }
    /// Look at every place that calls this: from there on nothing protects it.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Secret(…)")
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// `owner` is the part of the launcher that a secret belongs to: "codes", "assistant", "calendar", or "plugin:weather". Nobody passes on an
/// owner that comes from a plugin or from the user. All of these may take long, because the user may have to unlock the keyring: never call
/// them on the window's thread, or while holding a lock that others need.
pub trait Secrets: Send + Sync + 'static {
    fn get(&self, owner: &str, name: &str) -> Result<Option<Secret>, String>;
    fn set(&self, owner: &str, name: &str, secret: &Secret) -> Result<(), String>;
    /// Fine when there is none.
    fn remove(&self, owner: &str, name: &str) -> Result<(), String>;
    /// The names of all that this owner has, without unlocking anything if possible.
    fn names(&self, owner: &str) -> Result<Vec<String>, String>;
}

/// For a desktop without a keyring.
pub struct NoSecrets;

impl NoSecrets {
    fn no<T>() -> Result<T, String> {
        Err("there is no keyring to keep it in: no Secret Service, such as GNOME Keyring or KeePassXC, is running".into())
    }
}
impl Secrets for NoSecrets {
    fn get(&self, _: &str, _: &str) -> Result<Option<Secret>, String> {
        NoSecrets::no()
    }
    fn set(&self, _: &str, _: &str, _: &Secret) -> Result<(), String> {
        NoSecrets::no()
    }
    fn remove(&self, _: &str, _: &str) -> Result<(), String> {
        NoSecrets::no()
    }
    fn names(&self, _: &str) -> Result<Vec<String>, String> {
        NoSecrets::no()
    }
}

/// Forgets everything at the end. For tests: they never touch the keyring of the user.
#[derive(Default)]
pub struct InMemory(Mutex<BTreeMap<(String, String), Secret>>);

impl Secrets for InMemory {
    fn get(&self, owner: &str, name: &str) -> Result<Option<Secret>, String> {
        Ok(self.0.lock().unwrap().get(&(owner.into(), name.into())).cloned())
    }
    fn set(&self, owner: &str, name: &str, secret: &Secret) -> Result<(), String> {
        self.0.lock().unwrap().insert((owner.into(), name.into()), secret.clone());
        Ok(())
    }
    fn remove(&self, owner: &str, name: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(&(owner.into(), name.into()));
        Ok(())
    }
    fn names(&self, owner: &str) -> Result<Vec<String>, String> {
        Ok(self.0.lock().unwrap().keys().filter(|k| k.0 == owner).map(|k| k.1.clone()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_stays_one() {
        let (all, key) = (InMemory::default(), Secret::new("abc123".into()));
        all.set("codes", "mail", &key).unwrap();
        assert_eq!(format!("{key:?} {:?}", all.get("codes", "mail")), "Secret(…) Ok(Some(Secret(…)))");
        assert_eq!(all.get("codes", "mail").unwrap().unwrap().reveal(), "abc123");
        assert_eq!((all.get("plugin:codes", "mail"), all.names("assistant")), (Ok(None), Ok(vec![])));
        all.remove("codes", "mail").unwrap();
        assert_eq!(all.names("codes"), Ok(vec![]));
        assert!(NoSecrets.get("codes", "mail").unwrap_err().contains("no keyring"));
    }
}
