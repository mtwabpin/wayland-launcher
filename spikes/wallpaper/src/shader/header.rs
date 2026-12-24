//! Settings in a shader's header comments: `// @fps 20`, `// @param birds 0..7 = 5 Birds`.

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub id: String,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// Both the range and the default are whole numbers, so a slider should step by one.
    pub integer: bool,
    pub label: String,
    /// `@follow battery`: the live value this parameter tracks.
    pub follow: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Header {
    pub name: Option<String>,
    pub author: Option<String>,
    pub license: Option<String>,
    pub fps: Option<f64>,
    pub animated: bool,
    pub params: Vec<Param>,
    /// Lines that look like a setting but can't be read, with their line number.
    pub problems: Vec<(usize, String)>,
}

impl Header {
    pub fn parse(src: &str) -> Header {
        let mut h = Header::default();
        for (i, line) in src.lines().enumerate() {
            let Some(rest) = line.trim_start().strip_prefix("//").map(str::trim_start) else { continue };
            let Some(rest) = rest.strip_prefix('@') else { continue };
            let (key, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let value = value.trim();
            match key {
                "name" => h.name = Some(value.into()),
                "author" => h.author = Some(value.into()),
                "license" => h.license = Some(value.into()),
                "animated" => h.animated = true,
                "fps" => match value.parse::<f64>() {
                    Ok(f) if f > 0.0 && f <= 1000.0 => h.fps = Some(f),
                    _ => h.problems.push((i + 1, format!("@fps needs a number above 0, not '{value}'"))),
                },
                "param" => match param(value) {
                    Some(p) => h.params.push(p),
                    None => h.problems.push((i + 1, format!("@param needs 'name min..max = default Label', not '{value}'"))),
                },
                _ => {}
            }
        }
        h
    }
}

fn param(s: &str) -> Option<Param> {
    let (id, rest) = s.split_once(' ')?;
    let (range, rest) = rest.split_once('=')?;
    let (min, max) = range.trim().split_once("..")?;
    let rest = rest.trim();
    let (default, label) = rest.split_once(' ').unwrap_or((rest, ""));
    let (label, follow) = match label.split_once("@follow") {
        Some((l, f)) => (l.trim(), Some(f.trim().to_string())),
        None => (label.trim(), None),
    };
    let p = Param {
        id: id.into(),
        min: min.parse().ok()?,
        max: max.parse().ok()?,
        default: default.parse().ok()?,
        integer: ![min, max, default].iter().any(|n| n.contains('.')),
        label: label.into(),
        follow,
    };
    let valid = id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && p.min.is_finite() && p.min <= p.max && (p.min..=p.max).contains(&p.default);
    valid.then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_gallery_header() {
        for (name, src) in crate::shader::GALLERY {
            let h = Header::parse(src);
            assert_eq!(h.problems, vec![], "{name}");
            assert!(h.name.is_some() && h.license.as_deref() == Some("MIT"), "{name}");
            // Every parameter in the header has a uniform to go with it.
            for p in &h.params {
                assert!(src.contains(&format!("uniform float {};", p.id)), "{name}: {}", p.id);
            }
        }
        let koi = Header::parse(crate::shader::GALLERY.iter().find(|s| s.0 == "koi").unwrap().1);
        assert_eq!((koi.fps, koi.animated), (Some(20.0), true));
        assert_eq!(koi.params[0].follow.as_deref(), Some("away * 1"));
        assert_eq!((koi.params[0].default, koi.params[0].integer, koi.params[1].integer), (480.0, true, false));
    }

    #[test]
    fn reports_bad_lines_and_goes_on() {
        let h = Header::parse("// @fps fast\n// @param x 1..0 = 5 Broken\n//@param y -1..1 = 0 Fine\n// just a comment\n// @animated");
        assert_eq!(h.problems.iter().map(|p| p.0).collect::<Vec<_>>(), [1, 2]);
        assert_eq!((h.fps, h.animated, h.params.len(), h.params[0].min), (None, true, 1, -1.0));
    }
}
