//! `--name value`, `--flag` and plain words. A name the command doesn't ask for is an error.

pub struct Args(Vec<String>);

impl Args {
    pub fn new(args: impl Iterator<Item = String>) -> Args {
        // `--name=value` is the same as `--name value`.
        Args(args.flat_map(|a| match a.split_once('=') {
            Some((n, v)) if n.starts_with("--") => vec![n.to_string(), v.to_string()],
            _ => vec![a],
        }).collect())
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
        let mut out = vec![];
        while let Some(v) = self.text(name)? {
            out.push(v);
        }
        Ok(out)
    }
    /// A number in `min..=max`.
    pub fn number(&mut self, name: &str, min: f64, max: f64) -> Result<Option<f64>, String> {
        self.text(name)?.map(|v| parse(name, &v, min, max)).transpose()
    }
    pub fn word(&mut self) -> Option<String> {
        let i = self.0.iter().position(|a| !a.starts_with("--"))?;
        Some(self.0.remove(i))
    }
    pub fn finish(self) -> Result<(), String> {
        if self.0.is_empty() { Ok(()) } else { Err(format!("don't know what to do with {}", self.0.join(" "))) }
    }
}

pub fn parse(name: &str, v: &str, min: f64, max: f64) -> Result<f64, String> {
    v.parse().ok().filter(|n| (min..=max).contains(n)).ok_or_else(|| format!("{name} must be a number from {min} to {max}, not {v}"))
}

pub fn size(v: &str) -> Result<(u32, u32), String> {
    v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).ok_or_else(|| format!("a size looks like 3840x2160, not {v}"))
}

/// `name=value` pairs from `--param`.
pub fn params(args: &mut Args) -> Result<Vec<(String, f32)>, String> {
    args.all("--param")?.iter().map(|p| {
        let (n, v) = p.split_once('=').ok_or_else(|| format!("--param looks like amount=0.5, not {p}"))?;
        Ok((n.to_string(), parse(n, v, f32::MIN as f64, f32::MAX as f64)? as f32))
    }).collect()
}
