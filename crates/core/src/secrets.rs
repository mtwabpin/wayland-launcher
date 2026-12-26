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

/// Whether there is an address with a password or with the key for 2FA codes in this text, as sites show it, or the whole text is such a key. It is
/// never kept then, wherever it was typed or copied.
pub fn holds_key(text: &str) -> bool {
    has_address(text) || has_password(text) || keys(text).1
}

/// The same for a line that the user wants to keep, as an alias.
pub fn line_holds_key(line: &str) -> bool {
    has_address(line) || shows_password(line) || keys(line).1
}

/// The same for a line with other words in it. A long name with a digit can look like a key. Then the line isn't saved, which does no harm.
pub fn names_key(line: &str) -> bool {
    has_address(line) || shows_password(line) || keys(line).0
}

/// Whether a part of this line could be a key, or an address that has one. Only for a line that is private anyway: most addresses are no secret.
pub fn could_hold_key(line: &str) -> bool {
    line.contains("://") || names_key(line)
}

fn has_address(text: &str) -> bool {
    let small = text.to_ascii_lowercase();
    ["otpauth://", "otpauth-migration://", "otpauth%3a"].iter().any(|a| small.contains(a))
}

/// A line for the shell is kept with its password, as shells do: “$ git clone https://name:password@…”. See docs/DECISIONS.md.
fn shows_password(line: &str) -> bool {
    !line.trim_start().starts_with('$') && has_password(line)
}

/// Whether there is an address such as “https://name:password@www.example.org” in this text, for any program. The name can be missing. What is behind
/// the first “/” is no password, as in “http://localhost:8080/@name”. Each letter is looked at only a few times, because this runs while somebody types.
fn has_password(text: &str) -> bool {
    text.split("://").skip(1).any(|rest| {
        let end = |c: char| c.is_whitespace() || c.is_control() || "/\\?#\"<>".contains(c);
        let site = rest.split(end).next().unwrap_or_default();
        let password = site.rsplit_once('@').and_then(|(login, _)| login.split_once(':'));
        password.is_some_and(|(_, word)| !word.is_empty())
    })
}

/// Is there a key somewhere in this text, and is all of it one? Sites show 16 or more letters and digits of Base32, in one piece or in groups of 4.
/// Between them can be anything else. Each letter is looked at once, because this runs while somebody types, and a pasted text can be long.
fn keys(text: &str) -> (bool, bool) {
    let (mut any, mut word, mut before) = (false, Part::default(), 0);
    // The last groups of 4, one behind the other, and everything so far, as long as it can be one key.
    let (mut groups, mut row, mut whole) = ([Part::default(); 4], 0, Some(Part::default()));
    for c in text.chars().chain([' ']) {
        match c {
            // Nobody sees these, and they come along when something is copied from a website.
            '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}' => {}
            c if c.is_alphanumeric() => word.add(c),
            _ if word.letters == 0 => {}
            _ => {
                word.digit &= word.inside || word.letters <= 4; // "holidaypictures23"
                any |= word.is_key();
                if word.letters == 4 && !word.other {
                    groups[row % 4] = word;
                    row += 1;
                    any |= row >= 4 && (0..4).map(|i| groups[(row + i) % 4]).reduce(Part::and).is_some_and(Part::is_key);
                } else {
                    row = 0;
                }
                whole = match whole {
                    _ if before == 0 => Some(word),
                    Some(all) if before == 4 && word.letters <= 4 => Some(all.and(word)),
                    _ => None,
                };
                before = word.letters;
                word = Part::default();
            }
        }
    }
    (any, whole.is_some_and(Part::is_key))
}

/// What is in a word, or in several groups together.
#[derive(Clone, Copy, Default)]
struct Part {
    letters: usize,
    /// The first letter is a big one, as a telephone writes it by itself.
    first: bool,
    big: bool,
    small: bool,
    digit: bool,
    /// There is a letter behind a digit. Names of files have theirs at the end.
    inside: bool,
    /// Something that isn't Base32.
    other: bool,
}
impl Part {
    fn add(&mut self, c: char) {
        self.inside |= self.digit && c.is_ascii_alphabetic();
        match c {
            'A'..='Z' if self.letters == 0 => self.first = true,
            'A'..='Z' => self.big = true,
            'a'..='z' => self.small = true,
            '2'..='7' => self.digit = true,
            _ => self.other = true,
        }
        self.letters += 1;
    }
    /// A digit counts only beside a letter: "call john from work 5" is no key.
    fn and(self, next: Part) -> Part {
        let digit = |p: Part| p.digit && (p.first || p.big || p.small);
        Part {
            letters: self.letters + next.letters,
            first: self.first,
            big: self.big || next.big || next.first,
            small: self.small || next.small,
            digit: digit(self) || digit(next),
            inside: self.inside || next.inside,
            other: self.other || next.other,
        }
    }
    /// All in one case. Small letters count only with a digit among them, or long words would, too.
    fn is_key(self) -> bool {
        self.letters >= 16 && !self.other && if self.small { !self.big && self.digit } else { self.big || self.first }
    }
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
            "OTPAUTH://totp/a?secret=b", "https://a.example/qr?data=otpauth%3A%2F%2Ftotp", "HXDM-VJEC-JJWS-RB3H",
            "\u{feff}HXDMVJECJJWSRB3H.", "Hxdm vjec jjws rb3h gq", "HXDM VJEC JJWS RBHH G",
        ] {
            assert!(holds_key(key), "{key}");
        }
        for text in [
            "", " ", "internationalization", "Internationalization", "4539 5787 6362 1486", "a5de9448bf57bf87cb0732a875321a189701bc31",
            "HXDMVJECJJWSRB", "note HXDMVJECJJWSRB3H", "sign here with your name", "2234567223456722", "2234 5672 2345 6722",
            "HXDM VJEC JJWS RB3H mail", "HXDM VJE CJJW SRB3H",
        ] {
            assert!(!holds_key(text), "{text}");
        }
        for line in [
            "codes add HXDMVJECJJWSRB3H mail", "codes add mail hxdm vjec jjws rb3h", "agenda add https://a.example/b", "é HXDMVJECJJWSRB3H",
        ] {
            assert!(could_hold_key(line), "{line}");
        }
        for line in [
            "$ oathtool --totp -b HXDMVJECJJWSRB3H",
            "echo HXDMVJECJJWSRB3H|codes add",
            "x --totp=hxdmvjecjjwsrb3h",
            "echo 'HXDM VJEC JJWS RB3H'",
            "web GEZDGNBVGY3TQOJQGEZDGNBVGY======",
            "remind 10m codes add HXDM VJEC JJWS RB3H",
            "help OTPAUTH%3A%2F%2Ftotp",
            "\"HXDMVJECJJWSRB3H\"",
            // However a site, a chat or a hand writes it.
            "help HXDM VJEC JJWS RB3H mail",
            "help hxdm vjec jjws rb3h for my mail",
            "help \"HXDM VJEC JJWS RB3H\" mail",
            "help mail HXDM VJEC JJWS RB3H.",
            "help HXDM-VJEC-JJWS-RB3H",
            "help HXDM  VJEC  JJWS  RB3H",
            "help HXDM\tVJEC\tJJWS\tRB3H",
            "help HXDM\u{a0}VJEC\u{a0}JJWS\u{a0}RB3H",
            "help the key is HXDMVJECJJWSRB3H.",
            concat!("help secret", ":HXDMVJECJJWSRB3H"),
            "help mail/HXDMVJECJJWSRB3H",
            "help [HXDMVJECJJWSRB3H]",
            "help “HXDMVJECJJWSRB3H”",
            "help HXDMVJECJJWSRB3H\u{200b}",
            "help \u{feff}HXDMVJEC\u{200b}JJWSRB3H",
            "help Hxdmvjecjjwsrb3h",
            "help steam://HXDMVJECJJWSRB3H",
            "help secret=HXDMVJECJJWSRB3H&issuer=x",
            "help ?secret=HXDMVJECJJWSRB3H#x",
            "secret_HXDMVJECJJWSRB3H",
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
            "remind 10m call john from work 5",
            "remind tomorrow take pill with food 2",
            "timer 25m turn oven down soon 3",
            "remind 10m read this long text from page 42",
            "alias work = open code && open mail",
            "find holidayphotos2024",
            "find screenrecording2",
            "theme catppuccinmocha",
        ] {
            assert!(!names_key(line), "{line}");
        }
        let start = std::time::Instant::now();
        assert!(!names_key(&"abcd ".repeat(200_000)) && names_key(&("abcd ".repeat(200_000) + "HXDM VJEC JJWS RB3H")));
        assert!(names_key(&("HXDM VJEC JJWS RB3H ".to_string() + &"word ".repeat(60))));
        assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
        assert!(["codes add", "find tax", "", "ask sum this up in three words"].iter().all(|line| !could_hold_key(line)));
    }

    #[test]
    fn a_password_in_an_address() {
        for text in [
            "https://ada:hunter2@a.example/feed", "HTTPS://ada:hunter2@a.example", "https://:hunter2@a.example",
            "https://ada%40b.example:h%75nter%3A2@a.example:8443/x?y#z", "postgres://ada:hunter2@localhost,b.example/db",
            "git+ssh://ada:hunter2@a.example", "smb://ada:it's@a.example", "https://ada:h@unter2@a.example",
            "https://ada:h:unter2@a.example", "https://ada:пароль@a.example", "https://a.example/ and\nhttps://ada:hunter2@b.example",
            "https://a.example/?to=ftp://ada:hunter2@b.example", "://://ada:hunter2@a.example",
        ] {
            assert!(has_password(text) && holds_key(text) && names_key(text) && line_holds_key(text), "{text}");
            for line in [format!("feeds add {text}"), format!("web \"{text}\""), format!("x={text}&& y"), format!("copy ({text})")] {
                assert!(names_key(&line) && could_hold_key(&line), "{line}");
            }
            // The user says that it is for the shell. What a backup takes along is another question.
            for line in [format!("$ curl {text}"), format!("$curl '{text}' | sort"), format!(" $ x && y {text}")] {
                assert!(!names_key(&line) && !line_holds_key(&line) && holds_key(&line), "{line}");
            }
            assert!(names_key(&format!("alias x = $ curl {text}")) && names_key(&format!("echo $HOME {text}")));
        }
        for text in [
            "", "://", "://@", "://:@", "mailto:ada@a.example", "mailto:ada:x@a.example", "git@a.example:ada/x.git",
            "ssh://git@a.example:22/x", "https://ada@a.example", "https://ada:@a.example", "http://localhost:8080/@name",
            "http://localhost:8080?mail=ada@a.example", "http://localhost:8080#ada@a.example", "http://[::1]:8080/@name", "a://b c:d@e",
            "a://b:c\nd@e", r#"{"url":"https://a.example:80","mail":"ada@a.example"}"#, "<https://a.example:80>ada@a.example",
            "12:30 lunch with @ada, see https://a.example",
        ] {
            assert!(!has_password(text) && !holds_key(text) && !names_key(text), "{text}");
        }
        // The rules for the other keys don't change behind a “$”.
        assert!(names_key("$ qr otpauth://totp/a?secret=b") && names_key("$ x https://ada:hunter2@a.example HXDMVJECJJWSRB3H"));
        let start = std::time::Instant::now();
        for long in ["://", "a:b", "https://a:", "://:@", "@", " ", "https://a.example:80/@b "] {
            assert!(!has_password(&long.repeat(300_000)), "{long}");
        }
        assert!(!has_password(&("https://".to_string() + &"a:".repeat(500_000))));
        assert!(has_password(&("https://".to_string() + &"a:@".repeat(500_000))));
        assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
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
