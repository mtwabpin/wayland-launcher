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

/// Whether a password in an address may be on its way. For what plugins see while somebody types: the “@” comes last, or the password is put in front
/// of a site that is there already. A port isn't one, as in “http://localhost:8080”. It says yes too often, but only until the line is finished.
pub fn may_become_key(line: &str) -> bool {
    any_site(line, |site| {
        let word = site.split_once(':').map_or("", |(_, word)| word);
        let port = word.len() <= 5 && word.bytes().all(|b| b.is_ascii_digit());
        // Some sites have long names as well, but nobody writes them with big letters.
        let token = has_token(site) && (!site.contains('.') || site.bytes().any(|b| b.is_ascii_uppercase()));
        !port || token || has_login(site)
    })
}

fn has_address(text: &str) -> bool {
    let small = text.to_ascii_lowercase();
    let forms = ["otpauth://", "otpauth%3a", "otpauth:\\/", "otpauth-migration://", "otpauth-migration%3a", "otpauth-migration:\\/"];
    forms.iter().any(|a| small.contains(a))
}

/// A line for the shell is kept with its password, as shells do: “$ git clone https://name:password@…”. See docs/DECISIONS.md.
fn shows_password(line: &str) -> bool {
    !line.trim_start().starts_with('$') && has_password(line)
}

/// Whether there is an address such as “https://name:password@www.example.org” in this text, for any program. The name can be missing, and a token can
/// stand in its place. What is behind the first “/” is no password, as in “http://localhost:8080/@name”.
fn has_password(text: &str) -> bool {
    any_site(text, has_login)
}

/// Looks at what is between “://” and the next “/” in each address, also in one that is a part of another address or of JSON. Each letter is looked at
/// only a few times, because this runs while somebody types.
fn any_site(text: &str, is: impl Fn(&str) -> bool) -> bool {
    let end = |c: char| c.is_whitespace() || c.is_control() || "/\\?#\"<>".contains(c);
    let any = |text: &str| text.split("://").skip(1).any(|rest| is(rest.split(end).next().unwrap_or_default()));
    any(text) || (text.contains(['%', '\\']) && any(&unwrapped(text)))
}

/// “https%3A%2F%2Fwww.example.org” and “https:\/\/www.example.org” as they are meant.
fn unwrapped(text: &str) -> String {
    let (bytes, mut out, mut i) = (text.as_bytes(), Vec::with_capacity(text.len()), 0);
    while let Some(&byte) = bytes.get(i) {
        let hex = |n: usize| bytes.get(i + n).and_then(|b| char::from(*b).to_digit(16));
        let (byte, long) = match (byte, hex(1), hex(2)) {
            (b'%', Some(a), Some(b)) => ((a * 16 + b) as u8, 3),
            _ => (byte, 1),
        };
        while byte == b'/' && out.last() == Some(&b'\\') {
            out.pop();
        }
        out.push(byte);
        i += long;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether there is a password in “name:password@site”, or a token in “token@site”.
fn has_login(site: &str) -> bool {
    let login = site.rsplit_once('@').map_or("", |(login, _)| login);
    login.split_once(':').is_some_and(|(_, word)| !word.is_empty()) || has_token(login)
}

/// Whether a part of this looks like a token: 20 or more letters and digits, some of each. The name of a person or of a program is no secret.
fn has_token(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || "-_".contains(c))).any(|part| {
        let digits = part.bytes().filter(u8::is_ascii_digit).count();
        let letters = part.bytes().filter(u8::is_ascii_alphabetic).count();
        digits > 0 && letters > 0 && digits + letters >= 20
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
            "https://ada:hunter2@a.example/feed",
            "HTTPS://ada:hunter2@a.example",
            "https://:hunter2@a.example",
            "https://ada%40b.example:h%75nter%3A2@a.example:8443/x?y#z",
            "postgres://ada:hunter2@localhost,b.example/db",
            "git+ssh://ada:hunter2@a.example",
            "smb://ada:it's@a.example",
            "https://ada:h@unter2@a.example",
            "https://ada:h:unter2@a.example",
            "https://ada:пароль@a.example",
            "https://a.example/ and\nhttps://ada:hunter2@b.example",
            "https://a.example/?to=ftp://ada:hunter2@b.example",
            "://://ada:hunter2@a.example",
            // In another address, and in JSON, also when that is in JSON itself.
            "https://a.example/?to=https%3A%2F%2Fada%3Ahunter2%40b.example%2Fx",
            "https%3a%2f%2fada%3ahunter2%40b.example",
            "https%3A//:hunter2@b.example",
            r#"{"url":"https:\/\/ada:hunter2@a.example\/x"}"#,
            r"https:\\/\\/ada:hunter2@a.example",
            // A token in place of the name.
            "https://made0up1made2up3made4@a.example/x.git",
            "https://MADE_up-MADE_up-MADE_up-MADE_1@a.example",
            "https://made0up1made2up3made4:@a.example",
            "https%3A%2F%2Fmade0up1made2up3made4%40a.example",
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
            "",
            "://",
            "://@",
            "://:@",
            "mailto:ada@a.example",
            "mailto:ada:x@a.example",
            "git@a.example:ada/x.git",
            "ssh://git@a.example:22/x",
            "https://ada@a.example",
            "https://ada:@a.example",
            "http://localhost:8080/@name",
            "http://localhost:8080?mail=ada@a.example",
            "http://localhost:8080#ada@a.example",
            "http://[::1]:8080/@name",
            "a://b c:d@e",
            "a://b:c\nd@e",
            r#"{"url":"https://a.example:80","mail":"ada@a.example"}"#,
            "<https://a.example:80>ada@a.example",
            "12:30 lunch with @ada, see https://a.example",
            // Names, however long, and an address of mail as a name.
            "https://ada.lovelace.the.first%40mail.a.example@b.example",
            "ssh://a-very-long-name-of-a-program@a.example",
            "https://1234567890123456789012@a.example",
            "https://made0up1made2up3mad@a.example",
            "https://made0up1made2up3made4.a.example/@ada",
            "https://a.example/?to=https%3A%2F%2Fb.example%3A8080%2F%40ada",
            r#"{"url":"https:\/\/a.example:8080\/@ada"}"#,
            r"C:\\a:b@c",
            "100%@",
            "%",
            "%3A%2F%2F%40",
            "https://%zz:@a.example",
        ] {
            assert!(!has_password(text) && !holds_key(text) && !names_key(text), "{text}");
        }
        // The rules for the other keys don't change behind a “$”.
        assert!(names_key("$ qr otpauth://totp/a?secret=b") && names_key("$ x https://ada:hunter2@a.example HXDMVJECJJWSRB3H"));
        let start = std::time::Instant::now();
        for long in ["://", "a:b", "https://a:", "://:@", "@", " ", "https://a.example:80/@b ", "%3A%2F%2F", "\\", ":\\/\\/", "%5C%5C/"] {
            assert!(!has_password(&long.repeat(300_000)), "{long}");
        }
        assert!(!has_password(&("https://".to_string() + &"a:".repeat(500_000))));
        assert!(has_password(&("https://".to_string() + &"a:@".repeat(500_000))));
        assert!(start.elapsed().as_millis() < 900, "{:?}", start.elapsed());
        for key in ["otpauth-migration%3A%2F%2Foffline%3Fdata=x", r#"{"a":"otpauth:\/\/totp\/a"}"#, r"OTPAUTH-MIGRATION:\/\/x"] {
            assert!(holds_key(key) && names_key(key), "{key}");
        }
    }

    #[test]
    fn a_password_that_is_not_finished() {
        // Letter by letter: nobody hears of the first one.
        for (start, rest) in [
            ("https://ada:", "plover@a.example"),
            ("feeds add https://ada:", "plo/ver?@a.example/feed"),
            ("$ curl ftp://:", "plover 1"),
            ("http://localhost:8080 https%3A%2F%2Fada%3A", "plover%40a.example"),
            (r#"{"a":"https:\/\/ada:"#, r#"plover@a.example"}"#),
        ] {
            assert!(!may_become_key(start), "{start}");
            for i in 1..=rest.len() {
                assert!(may_become_key(&format!("{start}{}", &rest[..i])), "{start} {i}");
            }
        }
        for line in [
            // It can be a port until the sixth digit.
            "https://ada:123456", "https://ada:12345@", "https://ada:12345x",
            // Put in front of a site that is there already.
            "web https://ada:pa.example/feed", "https://ada:p@a.example", "https://ada:1@a.example", "https://ada:pa.example:8080/",
            // A token, often as a whole and before its “@”.
            "https://made0up1made2up3made4", "https://MADE_up-MADE_up-MADE_up-MADE_1a.example/x", "https://made0up1made2up3made4@a.example",
        ] {
            assert!(may_become_key(line), "{line}");
        }
        for line in [
            "", "://", "https://ada", "https://ada@a.example", "https://a.example", "http://localhost:", "http://localhost:80",
            "http://localhost:65535/a:b", "http://a.example:8080/x?y=z:w#a:b", "ssh://git@a.example:22/x", "git@a.example:ada/x.git",
            "a://b c:d@e", "mailto:ada@a.example", "12:30 https://a.example 13:30", "remind 12:30 call ada: now",
            "https://a-long-name-of-a-program-git-main-1a2b.a.example/", "https://a.example/made0up1made2up3made4",
            "https://a.example/?to=https%3A%2F%2Fb.example%3A8080%2Fx",
        ] {
            assert!(!may_become_key(line), "{line}");
        }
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
