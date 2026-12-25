//! `--name value`, `--flag` and plain words. A name the command doesn't ask for is an error.
use std::ffi::OsString;

pub struct Args(Vec<String>);

impl Args {
    pub fn new(args: impl Iterator<Item = String>) -> Args {
        // `--name=value` is the same as `--name value`.
        Args(
            args.flat_map(|a| match a.split_once('=') {
                Some((n, v)) if n.starts_with("--") => vec![n.to_string(), v.to_string()],
                _ => vec![a],
            })
            .collect(),
        )
    }
    /// The words for a process that goes on in place of this one: as they were, but with `value` for `name`.
    pub fn again(words: impl Iterator<Item = OsString>, name: &str, value: String) -> Vec<OsString> {
        let mut words: Vec<OsString> = words.collect();
        if words.is_empty() {
            words.push("run".into()); // An option can't come first.
        }
        while let Some(i) = words.iter().position(|w| w == name) {
            words.drain(i..words.len().min(i + 2));
        }
        words.extend([name.into(), value.into()]);
        words
    }
    pub fn flag(&mut self, name: &str) -> bool {
        let found = self.0.iter().position(|a| a == name);
        found.map(|i| self.0.remove(i)).is_some()
    }
    pub fn text(&mut self, name: &str) -> Result<Option<String>, String> {
        let Some(i) = self.0.iter().position(|a| a == name) else { return Ok(None) };
        if i + 1 >= self.0.len() {
            return Err(format!("{name} needs a value"));
        }
        self.0.remove(i);
        Ok(Some(self.0.remove(i)))
    }
    pub fn all(&mut self, name: &str) -> Result<Vec<String>, String> {
        std::iter::from_fn(|| self.text(name).transpose()).collect()
    }
    /// A number in `min..=max`.
    pub fn number(&mut self, name: &str, min: f64, max: f64) -> Result<Option<f64>, String> {
        let Some(v) = self.text(name)? else { return Ok(None) };
        let n = v.parse().ok().filter(|n| (min..=max).contains(n));
        n.map(Some).ok_or_else(|| format!("{name} is a number from {min} to {max}, not “{v}”"))
    }
    pub fn word(&mut self) -> Option<String> {
        let i = self.0.iter().position(|a| !a.starts_with("--"))?;
        Some(self.0.remove(i))
    }
    pub fn finish(self) -> Result<(), String> {
        self.0.first().map_or(Ok(()), |a| Err(format!("“{a}” isn't known here")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_process_gets_the_same_words_and_newer_numbers() {
        let again = |words: &[&str]| Args::again(words.iter().map(|w| w.into()), "--after-reset", r#"{"a=b":2}"#.into());
        let new = ["--after-reset", r#"{"a=b":2}"#];
        assert_eq!(again(&["run", "--seconds", "5"]), [&["run", "--seconds", "5"], &new[..]].concat());
        assert_eq!(again(&["run", "--after-reset", r#"{"a=b":1}"#, "--seconds", "5"]), [&["run", "--seconds", "5"], &new[..]].concat());
        assert_eq!((again(&[]), again(&["run", "--after-reset"])), (again(&["run"]), again(&["run"])));
        let mut a = Args::new(again(&["run"]).into_iter().skip(1).map(|w| w.into_string().unwrap()));
        assert_eq!((a.text("--after-reset"), a.finish()), (Ok(Some(r#"{"a=b":2}"#.into())), Ok(())));
    }
}
