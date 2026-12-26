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

/// Whether there is an address with the key for 2FA codes in this text, as sites show it, or the whole text is such a key. It is never kept then,
/// wherever it was typed or copied.
pub fn holds_key(text: &str) -> bool {
    let small = text.to_ascii_lowercase();
    small.contains("otpauth://") || small.contains("otpauth-migration://") || small.contains("otpauth%3a") || is_key(text.trim())
}

/// The same for a line with other words in it: one of them is such a key, or its end in groups of 4 is. A long name with a digit can look like
/// one. Then the line isn't saved, which does no harm.
pub fn names_key(line: &str) -> bool {
    let words = line.split(|c: char| c.is_whitespace() || "\"'`=,;|&<>()".contains(c));
    // This runs while somebody types, and a pasted line can be long. No key is.
    let starts = |i: usize| line.len() - i <= 200 && line[..i].ends_with([' ', '"', '\'', '=']);
    let ends = line.char_indices().filter(|(i, _)| starts(*i)).map(|(i, _)| line[i..].trim_end_matches(['"', '\'']));
    holds_key(line) || words.chain(ends).any(is_key)
}

/// Whether a part of this line could be a key, or an address that has one. Only for a line that is private anyway: most addresses are no secret.
pub fn could_hold_key(line: &str) -> bool {
    line.contains("://") || names_key(line)
}

/// A key alone, as sites show it: 16 or more letters and digits of Base32, all in one case, in one piece or in groups of 4. Small letters count only
/// with a digit among them, or long words would, too.
fn is_key(text: &str) -> bool {
    let groups: Vec<&str> = text.trim_end_matches('=').split(' ').collect();
    let last = groups.last().map_or(0, |g| g.len());
    if groups.len() > 1 && (groups[..groups.len() - 1].iter().any(|g| g.len() != 4) || !(1..=4).contains(&last)) {
        return false;
    }
    let all = || groups.iter().flat_map(|g| g.bytes());
    let any = |what: fn(&u8) -> bool| all().any(|b| what(&b));
    let (big, small, digit) = (any(u8::is_ascii_uppercase), any(u8::is_ascii_lowercase), any(u8::is_ascii_digit));
    all().count() >= 16 && all().all(|b| b.is_ascii_alphabetic() || (b'2'..=b'7').contains(&b)) && big != small && (big || digit)
}

/// `owner` is the part of the launcher that a secret belongs to: "codes", "assistant", "calendar", or "plugin:weather". Nobody passes on an
/// owner that comes from a plugin or from the user. All of these may take long, because the user may have to unlock the keyring: never call
/// them on the window's thread, or while holding a lock that others need. The question for that is a window of the keyring, and the launcher
/// has the keyboard: `Engine::with_keyring` hides it first.
pub trait Secrets: Send + Sync + 'static {
    fn get(&self, owner: &str, name: &str) -> Result<Option<Secret>, String>;
    fn set(&self, owner: &str, name: &str, secret: &Secret) -> Result<(), String>;
    /// Fine when there is none.
    fn remove(&self, owner: &str, name: &str) -> Result<(), String>;
    /// The names of all that this owner has, without unlocking anything if possible.
    fn names(&self, owner: &str) -> Result<Vec<String>, String>;
    /// Whether the user would have to unlock something, or say yes, before this owner's secrets can be read, or a first one kept. Never asks them.
    /// What runs by itself, such as a plugin on a timer, looks here first and gives up: a question that comes out of nowhere is no good.
    fn locked(&self, _owner: &str) -> Result<bool, String> {
        Ok(false)
    }
    /// Whether the user is asked before something is removed, also when nothing is locked, as KeePassXC may, without a recycle bin. Never asks them.
    fn confirms(&self) -> bool {
        false
    }
    /// Everything this owner has, with one question to the user at most.
    fn all(&self, owner: &str) -> Result<Vec<(String, Secret)>, String> {
        let one = |name: String| Some(self.get(owner, &name).transpose()?.map(|secret| (name, secret)));
        self.names(owner)?.into_iter().filter_map(one).collect()
    }
    /// The names of the parts of the keyring that are locked while others are open, such as a second database in KeePassXC. What is in them is
    /// missing in `names` and `all`, and `locked` doesn't say so. Empty when everything is locked. Never asks the user.
    fn unseen(&self) -> Result<Vec<String>, String> {
        Ok(vec![])
    }
    /// Asks the user to unlock those parts. Fine when there are none.
    fn unlock(&self) -> Result<(), String> {
        Ok(())
    }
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
    fn a_key_is_known_without_its_address() {
        for key in [
            "HXDMVJECJJWSRB3H", " hxdm vjec jjws rb3h\n", "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", "GEZDGNBVGY3TQOJQGEZDGNBVGY======",
            "OTPAUTH://totp/a?secret=b", "https://a.example/qr?data=otpauth%3A%2F%2Ftotp",
        ] {
            assert!(holds_key(key), "{key}");
        }
        for text in [
            "", " ", "internationalization", "Internationalization", "4539 5787 6362 1486", "a5de9448bf57bf87cb0732a875321a189701bc31",
            "HXDMVJECJJWSRB", "note HXDMVJECJJWSRB3H", "sign here with your name", "2234567223456722",
        ] {
            assert!(!holds_key(text), "{text}");
        }
        for line in [
            "codes add HXDMVJECJJWSRB3H mail", "codes add mail hxdm vjec jjws rb3h", "agenda add https://a.example/b", "é HXDMVJECJJWSRB3H",
        ] {
            assert!(could_hold_key(line), "{line}");
        }
        for line in [
            "$ oathtool --totp -b HXDMVJECJJWSRB3H", "echo HXDMVJECJJWSRB3H|codes add", "x --totp=hxdmvjecjjwsrb3h",
            "echo 'HXDM VJEC JJWS RB3H'", "web GEZDGNBVGY3TQOJQGEZDGNBVGY======", "remind 10m codes add HXDM VJEC JJWS RB3H",
            "help OTPAUTH%3A%2F%2Ftotp", "\"HXDMVJECJJWSRB3H\"",
        ] {
            assert!(names_key(line), "{line}");
        }
        for line in [
            "open ~/holidaypictures23.jpg",
            "git show a5de9448bf57bf87cb0732a875321a189701bc31",
            "https://a.example/watch?v=HXDMVJECJJ",
            "note sign here",
            "echo 4539 5787 6362 1486",
            "$ ls /nix/store/0pyz2yqh3dicxn8sgiqgbvp052rxm42h-bash-5.3p20",
            "internationalization = 2",
            "é=é 'é",
        ] {
            assert!(!names_key(line), "{line}");
        }
        let start = std::time::Instant::now();
        assert!(!names_key(&"abcd ".repeat(200_000)) && names_key(&("abcd ".repeat(200_000) + "HXDM VJEC JJWS RB3H")));
        assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
        assert!(["codes add", "find tax", "", "ask sum this up in three words"].iter().all(|line| !could_hold_key(line)));
    }

    #[test]
    fn a_secret_stays_one() {
        let (all, key) = (InMemory::default(), Secret::new("abc123".into()));
        all.set("codes", "mail", &key).unwrap();
        assert_eq!(format!("{key:?} {:?}", all.get("codes", "mail")), "Secret(…) Ok(Some(Secret(…)))");
        assert_eq!(all.get("codes", "mail").unwrap().unwrap().reveal(), "abc123");
        assert_eq!((all.all("codes").unwrap(), all.locked("codes")), (vec![("mail".into(), key)], Ok(false)));
        assert_eq!((all.get("plugin:codes", "mail"), all.names("assistant")), (Ok(None), Ok(vec![])));
        all.remove("codes", "mail").unwrap();
        assert_eq!(all.names("codes"), Ok(vec![]));
        assert!(NoSecrets.get("codes", "mail").unwrap_err().contains("no keyring"));
    }
}
