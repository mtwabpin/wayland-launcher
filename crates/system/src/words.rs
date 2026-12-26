//! Numbers as people read them.
use launcher_core::entry::clean;
use launcher_core::{Line, Span, Tone};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

/// A desktop file or a program can say as much as it wants. Nobody reads more than this.
const LONGEST: usize = 400;

/// "542 GB". In thousands, as disks are sold and file managers count.
pub fn size(bytes: u64) -> String {
    const NAMES: [&str; 7] = ["bytes", "kB", "MB", "GB", "TB", "PB", "EB"];
    let (mut value, mut unit) = (bytes as f64, 0);
    while value >= 999.5 && unit + 1 < NAMES.len() {
        value /= 1000.0;
        unit += 1;
    }
    // A digit behind the point says something only for small numbers of large units.
    if unit >= 3 && value < 99.95 { format!("{value:.1} {}", NAMES[unit]) } else { format!("{value:.0} {}", NAMES[unit]) }
}

/// "3 min 20 s", "2 h 5 min", "4 days 3 h".
pub fn time(time: Duration) -> String {
    let s = time.as_secs();
    let days = |n: u64| if n == 1 { "1 day".into() } else { format!("{n} days") };
    match s {
        0..60 => format!("{s} s"),
        60..3600 if s.is_multiple_of(60) => format!("{} min", s / 60),
        60..3600 => format!("{} min {} s", s / 60, s % 60),
        3600..86400 if (s / 60).is_multiple_of(60) => format!("{} h", s / 3600),
        3600..86400 => format!("{} h {} min", s / 3600, s / 60 % 60),
        _ if (s / 3600).is_multiple_of(24) => days(s / 86400),
        _ => format!("{} {} h", days(s / 86400), s / 3600 % 24),
    }
}

/// "1 process", "12 processes"
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "Version  1.2", the first word dim.
pub fn fact(label: &str, value: &str) -> Line {
    let dim = Span { text: format!("{label}  "), tone: Tone::Dim, bold: false };
    Line(vec![dim, Span { text: cut(value, LONGEST), ..Span::default() }])
}

/// Cleaned, and only the beginning of what is too long.
pub fn cut(text: &str, most: usize) -> String {
    // What `clean` takes away doesn't count, but nobody goes through megabytes of it.
    let text = clean(&text.chars().take(most * 10).collect::<String>());
    if text.chars().count() <= most { text } else { text.chars().take(most - 1).chain(['…']).collect() }
}

/// A path for a terminal, with every sign that can't be seen or isn't text written out: $'/a\x0ab'. Whoever pastes it starts nothing.
pub fn escaped(path: &Path) -> String {
    let mut out = String::from("$'");
    for part in path.as_os_str().as_bytes().utf8_chunks() {
        for c in part.valid().chars() {
            match c {
                '\'' | '\\' => out.extend(['\\', c]),
                c if c == ' ' || (!c.is_whitespace() && clean(&c.to_string()) == c.to_string()) => out.push(c),
                c => c.encode_utf8(&mut [0; 4]).bytes().for_each(|b| out += &format!("\\x{b:02x}")),
            }
        }
        part.invalid().iter().for_each(|b| out += &format!("\\x{b:02x}"));
    }
    out + "'"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        let sizes =
            [0, 999, 1000, 999_499, 999_500, 5_440_000_000, 99_940_000_000, 99_960_000_000, 996_432_412_672, 1_610_099_192_000, u64::MAX];
        let text = ["0 bytes", "999 bytes", "1 kB", "999 kB", "1 MB", "5.4 GB", "99.9 GB", "100 GB", "996 GB", "1.6 TB", "18.4 EB"];
        assert_eq!(sizes.map(size), text);
        let times = [0, 59, 60, 200, 3600, 7500, 86_400, 100_000, 356_400];
        let text = ["0 s", "59 s", "1 min", "3 min 20 s", "1 h", "2 h 5 min", "1 day", "1 day 3 h", "4 days 3 h"];
        assert_eq!(times.map(|s| time(Duration::from_secs(s))), text);
        assert_eq!((cut("abc", 3), cut("a\u{202e}bcd", 3), cut("", 3)), ("abc".into(), "ab…".into(), String::new()));
        assert_eq!((count(1, "file", "files"), count(0, "file", "files")), ("1 file".into(), "0 files".into()));
    }

    #[test]
    fn odd_names_can_be_pasted() {
        use std::os::unix::ffi::OsStringExt;
        let path = |bytes: &[u8]| escaped(Path::new(&std::ffi::OsString::from_vec(bytes.to_vec())));
        assert_eq!(path(b"/a b/it's \\"), r"$'/a b/it\'s \\'");
        assert_eq!(path("/\n; reboot\r\u{1b}[1m\u{202e}é\t".as_bytes()), r"$'/\x0a; reboot\x0d\x1b[1m\xe2\x80\xaeé\x09'");
        assert_eq!(path(b"\xff\xfea"), r"$'\xff\xfea'");
    }
}
