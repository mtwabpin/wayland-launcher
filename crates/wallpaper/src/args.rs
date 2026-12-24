//! `--name value`, `--flag` and plain words. A name the command doesn't ask for is an error.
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
