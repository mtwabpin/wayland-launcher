//! The Exec line of a desktop entry: words, quotes and field codes. Nothing here goes through a shell.
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// One word of the line: text, and field codes to replace. The specification leaves open what a code inside quotes means. Here it counts, but see
/// `harmless`.
#[derive(Debug, PartialEq)]
enum Part {
    Text(String),
    Code(char),
}

/// Splits the line, after the escapes of the desktop file itself are gone. What the specification leaves open is read the way GLib reads it, because
/// that is what the files are tested with: quotes may start inside a word, single quotes count, and a backslash protects the next character.
fn words(line: &str) -> Result<Vec<Vec<Part>>, String> {
    let mut words = vec![];
    let mut word: Option<Vec<Part>> = None;
    let mut quote = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\0' {
            return Err("a zero byte in the Exec line".into());
        }
        if quote.is_none() && matches!(c, ' ' | '\t' | '\n' | '\r') {
            words.extend(word.take());
            continue;
        }
        let word = word.get_or_insert_default();
        let mut push = |c| match word.last_mut() {
            Some(Part::Text(t)) => t.push(c),
            _ => word.push(Part::Text(String::from(c))),
        };
        match c {
            '"' | '\'' if quote == Some(c) => quote = None,
            '"' | '\'' if quote.is_none() => quote = Some(c),
            '\\' if quote == Some('"') => match chars.next_if(|n| matches!(n, '"' | '`' | '$' | '\\')) {
                Some(n) => push(n),
                None => push('\\'),
            },
            '\\' if quote.is_none() => push(chars.next().ok_or("the Exec line ends with a backslash")?),
            '%' => match chars.next() {
                Some('%') => push('%'),
                Some(code @ ('f' | 'F' | 'u' | 'U' | 'i' | 'c' | 'k' | 'd' | 'D' | 'n' | 'N' | 'v' | 'm')) => word.push(Part::Code(code)),
                other => return Err(format!("the Exec line has %{}, which has no meaning", other.unwrap_or(' ')).trim().into()),
            },
            _ => push(c),
        }
    }
    if quote.is_some() {
        return Err("a quote in the Exec line isn't closed".into());
    }
    words.extend(word);
    Ok(words)
}

/// Checks a line and gives the program it starts.
pub fn parse(line: &str) -> Result<String, String> {
    let program = expand(line, &Fields::default())?.swap_remove(0);
    // The specification: a full path or just a name. "../x" or "~/x" would depend on where the launcher runs.
    if program.contains('/') && !program.starts_with('/') {
        return Err(format!("the Exec line starts {program}, which is neither a name nor a full path"));
    }
    Ok(program)
}

/// What people call the program: "firefox" for `env MOZ=1 /opt/firefox/firefox %u`. For the search only.
pub fn program_name(line: &str) -> String {
    let words = expand(line, &Fields::default()).unwrap_or_default();
    let mut words = words.iter().map(|w| w.as_str()).peekable();
    let base = |w: &str| w.rsplit('/').next().unwrap_or_default().to_string();
    if words.next_if(|w| base(w) == "env").is_some() {
        while words.next_if(|w| w.contains('=') || w.starts_with('-')).is_some() {}
    }
    words.next().map(base).unwrap_or_default()
}

/// What the field codes stand for.
#[derive(Default)]
pub struct Fields<'a> {
    pub icon: &'a str,
    pub name: &'a str,
    pub file: &'a str,
    pub opens: Option<Opens<'a>>,
}

/// What the program should open.
#[derive(Clone, Copy)]
pub enum Opens<'a> {
    Link(&'a str),
    /// By its address, and by its path for programs that only know those. None when the path isn't text.
    File(&'a str, Option<&'a str>),
}

impl<'a> Opens<'a> {
    fn address(self) -> &'a str {
        match self {
            Opens::Link(address) | Opens::File(address, _) => address,
        }
    }
    fn path(self) -> Result<&'a str, String> {
        match self {
            Opens::Link(address) => Ok(address),
            Opens::File(_, path) => {
                path.ok_or_else(|| "its path has signs that aren't text, and this app can't be given such a path".into())
            }
        }
    }
}

/// `sh -c "browser %u"` hands the address to a shell, and one with `$(...)` in it would run commands. Quotes can't help, because the line may have its
/// own around the code. So an address or a path that becomes part of a longer argument may only have signs that mean nothing to a shell.
fn harmless(what: &str) -> Result<(), String> {
    match what.chars().find(|c| !c.is_ascii_alphanumeric() && !":/?=._~%+,@#-".contains(*c)) {
        Some(c) => {
            Err(format!("its desktop file puts the name into a longer command, where the “{}” in it could do harm", c.escape_debug()))
        }
        None => Ok(()),
    }
}

/// The program and its arguments, never empty. With nothing to open %f, %F, %u and %U go away.
pub fn expand(line: &str, fields: &Fields) -> Result<Vec<String>, String> {
    let mut out = vec![];
    let mut opens = fields.opens;
    for word in words(line)? {
        // A word of only codes disappears with them. An empty one that was written as "" stays.
        let codes = !word.is_empty() && word.iter().all(|p| matches!(p, Part::Code(_)));
        let alone = word.len() == 1;
        let mut text = String::new();
        for part in word {
            match part {
                Part::Text(t) => text.push_str(&t),
                Part::Code('c') => text.push_str(fields.name),
                Part::Code('k') => text.push_str(fields.file),
                Part::Code('i') if alone && !fields.icon.is_empty() => {
                    out.push("--icon".into());
                    text.push_str(fields.icon);
                }
                Part::Code(code @ ('f' | 'F' | 'u' | 'U')) => {
                    let Some(opens) = opens.take() else { continue }; // Only one of these codes is allowed, so only the first counts.
                    let what = if matches!(code, 'f' | 'F') { opens.path()? } else { opens.address() };
                    if !alone {
                        harmless(what)?;
                    }
                    text.push_str(what);
                }
                Part::Code(_) => {} // Codes that are no longer in use.
            }
        }
        if !codes || !text.is_empty() {
            out.push(text);
        }
    }
    if out.first().is_none_or(String::is_empty) {
        return Err("the Exec line names no program".into());
    }
    if let Some(opens) = opens {
        out.push(opens.path()?.into()); // It has no code for it. GLib adds it at the end too.
    }
    Ok(out)
}

/// The file of a program, given by name or full path.
pub fn find(program: &str, path: &[PathBuf]) -> Result<PathBuf, Missing> {
    let name = Path::new(program);
    if name.is_absolute() {
        return if runnable(name) { Ok(name.into()) } else { Err(if name.exists() { Missing::NotAProgram } else { Missing::NotThere }) };
    }
    if program.is_empty() || program.contains('/') {
        return Err(Missing::NotThere);
    }
    path.iter().map(|dir| dir.join(name)).find(|p| runnable(p)).ok_or(Missing::NotThere)
}

#[derive(Debug, PartialEq)]
pub enum Missing {
    NotThere,
    NotAProgram,
}

fn runnable(file: &Path) -> bool {
    let Ok(c) = CString::new(file.as_os_str().as_bytes()) else { return false };
    // SAFETY: a valid C string that lives through the call.
    file.is_file() && unsafe { libc::access(c.as_ptr(), libc::X_OK) } == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(line: &str) -> Vec<String> {
        expand(line, &Fields { icon: "my icon", name: "Größe; $(x) \"y\"", file: "/a b/c.desktop", opens: None }).unwrap()
    }

    #[test]
    fn splits_by_the_specification() {
        assert_eq!(run("firefox"), ["firefox"]);
        assert_eq!(run("  a   b\tc "), ["a", "b", "c"]);
        assert_eq!(run(r#""/opt/my app/run" "a b" "" x"#), ["/opt/my app/run", "a b", "", "x"]);
        assert_eq!(run(r#"a "q\"q" "b\`b" "d\$d" "s\\s" "n\n""#), ["a", "q\"q", "b`b", "d$d", "s\\s", "n\\n"]);
        // Shell syntax is just text.
        assert_eq!(
            run("a ; rm $HOME `x` $(y) > z | w && ~ * #c"),
            ["a", ";", "rm", "$HOME", "`x`", "$(y)", ">", "z", "|", "w", "&&", "~", "*", "#c"]
        );
    }

    #[test]
    fn reads_what_wine_and_others_write() {
        assert_eq!(
            run(r#"env WINEPREFIX="/w p/.wine" wine C:\\windows\\start.exe /Unix"#),
            ["env", "WINEPREFIX=/w p/.wine", "wine", r"C:\windows\start.exe", "/Unix"]
        );
        assert_eq!(run(r#"sh -c 'echo "a b"; exec c'"#), ["sh", "-c", "echo \"a b\"; exec c"]);
    }

    #[test]
    fn replaces_field_codes() {
        assert_eq!(run("a %f %F %u %U b"), ["a", "b"]);
        assert_eq!(run("a --open=%u 100%% %d%n %i%f"), ["a", "--open=", "100%"]);
        assert_eq!(run("a %i --name %c %k"), ["a", "--icon", "my icon", "--name", "Größe; $(x) \"y\"", "/a b/c.desktop"]);
        assert_eq!(run("a --file=%k"), ["a", "--file=/a b/c.desktop"]);
        assert_eq!(expand("a %i %c %k", &Fields::default()).unwrap(), ["a"]);
        assert_eq!(run("a %%f \"%%u\""), ["a", "%f", "%u"]);
    }

    #[test]
    fn puts_the_address_in() {
        let url = "https://example.org/?a=%u b;$(x)\"";
        let with = |line: &str| expand(line, &Fields { opens: Some(Opens::Link(url)), ..Fields::default() }).unwrap();
        assert_eq!(with("a %u b"), ["a", url, "b"]);
        assert_eq!(with("a b"), ["a", "b", url]);

        let file = |line: &str, path| expand(line, &Fields { opens: Some(Opens::File("file:///a%20b", path)), ..Fields::default() });
        for (line, last) in [("a %u", "file:///a%20b"), ("a --x=%U", "--x=file:///a%20b"), ("a %f", "/a b"), ("a", "/a b")] {
            assert_eq!(file(line, Some("/a b")).unwrap(), ["a", last], "{line}");
        }
        assert!(file("a --x=%f", Some("/a b")).is_err(), "a space");
        assert_eq!((file("a %u", None).is_ok(), file("a %F", None).is_err(), file("a", None).is_err()), (true, true, true));
    }

    #[test]
    fn an_address_inside_a_longer_argument_has_to_be_harmless() {
        let with = |line: &str, url: &str| expand(line, &Fields { opens: Some(Opens::Link(url)), ..Fields::default() });
        let good = "https://user@a.example:80/a-b_c~d/%20,+x?q=1.5#top";
        assert_eq!(with("a --open=%U %u", good).unwrap(), ["a", &format!("--open={good}")]);
        assert_eq!(with(r#"sh -c "b '%u' c""#, good).unwrap()[2], format!("b '{good}' c"));
        for c in " \t\n$`'\"\\;&|<>()[]{}*!^\u{a0}\u{3000}ü".chars() {
            let url = format!("https://a.example/{c}x");
            for line in [r#"sh -c "b %u""#, "sh -c 'b %u'", "a --open=%u", "a %u%u", "a %u%i", r#"a %u"" "#, "a x%f"] {
                assert_eq!(with(line, &url).is_err(), line != r#"a %u"" "#, "{line} {url}");
            }
            assert_eq!(with("a %u", &url).unwrap(), ["a", &url]);
        }
    }

    #[test]
    fn refuses_nonsense() {
        for line in ["", "  ", "%f", "\"\"", "%u firefox\0", "a \"b", "a 'b", "a \\", "a %x", "a %", "a %1", "a\0b"] {
            assert!(expand(line, &Fields::default()).is_err(), "{line:?}");
        }
        for line in ["./a", "../a b", "~/a", "a/b"] {
            assert!(parse(line).is_err(), "{line:?}");
        }
        assert_eq!(parse("/bin/a b").unwrap(), "/bin/a");
    }

    #[test]
    fn names_the_program() {
        for (line, name) in
            [("/opt/a/x --y", "x"), ("\"/opt/a b/x y\" --z", "x y"), ("/bin/env -i A=/b/c prog", "prog"), ("env", ""), ("a \"", "")]
        {
            assert_eq!(program_name(line), name, "{line}");
        }
    }

    #[test]
    fn finds_programs() {
        let path = [PathBuf::from("/nowhere"), PathBuf::from("/bin")];
        assert_eq!(find("sh", &path).unwrap(), Path::new("/bin/sh"));
        assert_eq!(find("/etc/passwd", &path), Err(Missing::NotAProgram));
        for name in ["", "..", "../bin/sh", "bin/sh", "not-there", "/bin", "/bin/not-there", "s\0h"] {
            assert!(find(name, &path).is_err(), "{name:?}");
        }
    }
}
