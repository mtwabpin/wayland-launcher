//! Completes the text of a shader before the driver compiles it: what the file leaves out, such as `uniform` lines and `main`, and the
//! budget of `guard`. And it turns the driver's errors into places in the file. Compiling and drawing are in `renderer`, so nothing here
//! needs a graphics card.
use crate::guard::{Trust, count, prelude, verify};
use crate::preprocess::{Joined, Word, write};
use crate::tokens::{declared, tokens};
use crate::{Header, Source, agsl};
use launcher_core::entry::clean;

/// What a shader can use without declaring it.
#[rustfmt::skip]
const OFFERED: [(&str, &str); 25] = [
    ("resolution", "vec2"), ("time", "float"), ("date", "vec4"), ("dark", "float"), ("scale", "float"), ("battery", "float"),
    ("photo", "sampler2D"), ("photoSize", "vec2"), ("bg", "vec4"), ("surface", "vec4"), ("fg", "vec4"), ("dim", "vec4"), ("accent", "vec4"),
    ("good", "vec4"), ("warn", "vec4"), ("error", "vec4"), ("info", "vec4"), ("pointer", "vec2"), ("pointerAge", "float"), ("pressed", "float"),
    ("_mouse", "vec4"), ("progress", "float"), ("charging", "float"), ("day", "float"), ("night", "float"),
];

/// Names from Shadertoy, so that many shaders from there work as they are.
const SHADERTOY: [(&str, &str); 5] =
    [("iTime", "time"), ("iGlobalTime", "time"), ("iResolution", "vec3(resolution,1.)"), ("iDate", "date"), ("iMouse", "_mouse")];

/// The photo at a point of the picture: it fills the screen, cropped from the middle.
const PHOTO_AT: &str = "vec4 photoAt(vec2 p){vec2 s=resolution/photoSize;vec2 q=(p-.5*resolution)/(max(s.x,s.y)*photoSize);\
return texture(photo,vec2(.5+q.x,.5-q.y));}";

/// Big images are made in pieces: this place counts from the corner of the whole picture.
const PLACE: (&str, &str) = ("gl_FragCoord", "(gl_FragCoord+vec4(_offset,0.,0.))");

pub(crate) struct Ready {
    /// For the driver.
    pub(crate) full: String,
    pub(crate) most: f64,
    /// The translation of a shader in Android's language. From there on it is one like any other: this is tried, counted and compiled.
    pub(crate) ours: Option<Source>,
    pub(crate) renamed: Vec<(String, String)>,
}

pub(crate) fn ready(source: &Source, header: &Header, trust: Trust) -> Result<Ready, String> {
    if source.builtin && source.text.starts_with("#version") {
        return Ok(Ready { full: offset(&source.text), most: 0.0, ours: None, renamed: vec![] });
    }
    if !source.is_agsl() {
        let (full, most) = complete(source, header, trust)?;
        return Ok(Ready { full, most, ours: None, renamed: vec![] });
    }
    let t = agsl::translate(&source.text).map_err(|e| format!("{}: {e}", source.name))?;
    let ours = Source { name: source.name.clone(), text: t.text, path: None, builtin: false };
    // The settings are in it as uniforms already.
    let (full, most) = complete(&ours, &Header::default(), trust)?;
    Ok(Ready { full, most, ours: Some(ours), renamed: t.renamed })
}

/// The text for the driver: with all that a shader leaves out, and with the budget in its loops. The guard counts the same words that are
/// written here, with those of the launcher among them, and nothing changes the text afterwards. The macros are gone by then.
fn complete(source: &Source, header: &Header, trust: Trust) -> Result<(String, f64), String> {
    let name = &source.name;
    let said = |e: String| format!("{name}: {e}");
    let joined = Joined::new(&source.text);
    let plain = joined.words(&[]).map_err(said)?;
    let texts: Vec<&str> = plain.iter().map(|w| w.text).collect();
    let version = plain.iter().find(|w| w.is_directive() && w.text.contains("version"));
    let (whole, own) = (version.is_some(), declared(&texts));
    if version.is_some_and(|v| tokens(v.text).get(2).is_none_or(|t| t.text != "300")) {
        return Err(said("only “#version 300 es” works here, or leave the line out".into()));
    }
    if !whole && !texts.contains(&"mainImage") {
        return Err(said("there is no “void mainImage(out vec4 color, in vec2 p)”, which draws the picture".into()));
    }
    let toys = SHADERTOY.iter().filter(|s| !whole && !own.contains(s.0));
    // On Shadertoy the alpha means nothing and is often left at 0.
    let alpha = if toys.clone().any(|s| texts.contains(&s.0)) { "vec4(c.rgb,1.)" } else { "c" };
    let macros: Vec<_> = toys.copied().chain([PLACE]).collect();
    let words = joined.words(&macros).map_err(said)?;

    let (mut head, mut foot) = (String::from("uniform highp vec2 _offset;"), String::new());
    if !whole {
        let used = |word: &str| words.iter().any(|w| w.text == word);
        let photo_at = if used("photoAt") && !own.contains("photoAt") { PHOTO_AT } else { "" };
        head += "precision highp float;precision highp int;precision highp sampler2D;out vec4 _o;";
        for (word, kind) in OFFERED.iter().filter(|o| (used(o.0) || photo_at.contains(o.0)) && !own.contains(o.0)) {
            head += &format!("uniform {kind} {word};");
        }
        for p in header.params.iter().filter(|p| !own.contains(p.id.as_str()) && !OFFERED.iter().any(|o| o.0 == p.id)) {
            head += &format!("uniform float {};", p.id);
        }
        head += photo_at;
        foot = format!("void main(){{vec4 c=vec4(0,0,0,1);mainImage(c,{}.xy);_o={alpha};}}", PLACE.1);
    }
    let (head, foot) = (Joined::new(&head), Joined::new(&foot));
    // Lines such as `#version` have to come first.
    let first = words.iter().rposition(Word::is_directive).map_or(0, |i| i + 1);
    let mut all = words[..first].to_vec();
    all.extend(head.words(&[]).map_err(said)?);
    let (from, to) = (all.len(), all.len() + words.len() - first);
    all.extend_from_slice(&words[first..]);
    all.extend(foot.words(&[]).map_err(said)?);
    let counted = count(&all, trust).map_err(said)?;
    let part = |from: usize, to: usize| {
        let extra: Vec<_> = counted.extra.iter().filter(|e| (from..to).contains(&e.0)).map(|e| (e.0 - from, e.1.clone())).collect();
        write(&all[from..to], &extra)
    };
    // `#line` makes the numbers of the lines those of the file again.
    let text = format!(
        "{}{}\n{}{}\n#line 1\n{}\n{}",
        if whole { "" } else { "#version 300 es\n" },
        part(0, first),
        part(first, from),
        prelude(),
        part(from, to),
        part(to, all.len())
    );
    if trust == Trust::NoLoop {
        verify(&text).map_err(said)?;
    }
    Ok((text, counted.most))
}

/// For our own whole shaders, which don't need the budget.
fn offset(text: &str) -> String {
    let own = format!("uniform highp vec2 _offset;\n#define _frag {}", PLACE.1);
    let text = text.replace(PLACE.0, "_frag");
    let version = text.find("#version").unwrap_or(0);
    let last = text.match_indices("#extension").last().map_or(version, |m| m.0);
    insert_after(&text, last.max(version), &own)
}

/// Puts code after the line that holds `at`. The lines behind it keep their numbers.
fn insert_after(text: &str, at: usize, code: &str) -> String {
    let end = text[at..].find('\n').map_or(text.len(), |n| at + n);
    let next = text[..end].matches('\n').count() + 2;
    format!("{}\n{code}\n#line {next}{}", &text[..end], &text[end..])
}

/// The trial only knows the translation, so an error of it shows lines from there. Shows those of the file instead.
pub(crate) fn in_the_file(source: &Source, error: &str) -> String {
    let (lines, place, mut line) = (source.text.lines().collect::<Vec<_>>(), format!("  {}:", source.name), None);
    let each = error.lines().map(|l| {
        if let Some(text) = line.take().filter(|_| l.starts_with("    ")) {
            return format!("    {}", clean(text));
        }
        let number = l.strip_prefix(&place).and_then(|rest| rest.split(':').next()?.parse::<usize>().ok());
        line = number.and_then(|n| lines.get(n.checked_sub(1)?)).map(|text| text.trim());
        l.to_string()
    });
    each.collect::<Vec<_>>().join("\n")
}

/// Turns the driver's `0:12(5): error: ...` into `file:12:5: ...` with the line under it. A terminal shows this, and it would obey what a
/// file can have in a comment.
pub(crate) fn readable(source: &Source, log: &str) -> String {
    let name = &source.name;
    let lines: Vec<&str> = source.text.lines().collect();
    let mut out = format!("{name} did not compile");
    for entry in log.lines().filter(|l| !l.trim().is_empty() && !l.contains("warning:")) {
        let entry = clean(entry);
        let place = entry.strip_prefix("0:").and_then(|s| s.split_once("): ")).and_then(|(at, message)| {
            let (line, column) = at.split_once('(')?;
            Some((line.parse::<usize>().ok()?, column.parse::<usize>().ok()?, message))
        });
        match place {
            Some((line, column, message)) => {
                let message = message.strip_prefix("error: ").unwrap_or(message);
                out += &format!("\n  {name}:{line}:{column}: {message}");
                if let Some(text) = line.checked_sub(1).and_then(|i| lines.get(i)) {
                    out += &format!("\n    {}", clean(text.trim()));
                }
            }
            None => out += &format!("\n  {entry}"),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agsl::MISTAKE;
    use crate::careful;

    fn text_of(name: &str, text: &str) -> Result<Ready, String> {
        let source = Source { name: name.into(), text: text.into(), path: Some(name.into()), builtin: false };
        careful(|| ready(&source, &Header::default(), Trust::NoLoop))
    }

    /// Without a graphics card: what it would get.
    #[test]
    fn a_translated_shader_is_one_like_any_other() {
        let turns = "half4 main(float2 p) { while (true) {} return half4(1); }";
        let r = text_of("a.agsl", turns).unwrap();
        // The budget is in the loop of the translation, and the trial gets the translation.
        let budget = &r.full[r.full.find("while").unwrap()..];
        assert!(budget.contains("_go(") && !r.full.contains("half4"), "{}", r.full);
        assert!(!r.ours.unwrap().is_agsl());
        // The same words in a file of ours are no shader, and too many words are too many here too.
        assert!(text_of("a.frag", turns).is_err());
        let many = format!("half4 main(float2 p) {{ float x = 0; {} return half4(x); }}", "x += 1; ".repeat(45_000));
        let e = text_of("a.agsl", &many).err().unwrap();
        assert!(e.starts_with("a.agsl: ") && e.contains("written out"), "{e}");
    }

    /// What the driver would get for this file, without spaces.
    fn dense(text: &str) -> String {
        text_of("a.frag", text).unwrap().full.split_whitespace().collect()
    }

    #[test]
    fn only_what_a_shader_uses_and_does_not_declare_is_declared() {
        // A name that is offered, but the file has one of its own, with another type. A second line for it would be an error.
        let full = dense("uniform vec3 bg;\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(bg, time); }");
        assert_eq!((full.matches("uniformvec3bg;").count(), full.matches("uniformvec4bg;").count()), (1, 0), "{full}");
        assert_eq!((full.matches("uniformfloattime;").count(), full.matches("uniformfloatdark;").count()), (1, 0), "{full}");
        // The same for a constant. Inside a function a variable hides the uniform, so there the name doesn't matter.
        let full = dense("const float time = 1.;\nvoid mainImage(out vec4 c, in vec2 p) { float dark = 0.; c = vec4(time + dark); }");
        assert!(!full.contains("uniformfloattime;") && full.contains("uniformfloatdark;"), "{full}");
    }

    #[test]
    fn a_shader_from_shadertoy_works_as_it_is() {
        let full = dense("void mainImage(out vec4 c, in vec2 p) { c = vec4(p / iResolution.xy, iTime, 0.); }");
        assert!(full.contains("c=vec4(p/vec3(resolution,1.).xy,time,0.);"), "{full}");
        assert!(full.contains("uniformvec2resolution;") && full.contains("uniformfloattime;") && !full.contains("iTime"), "{full}");
        // The alpha is often 0 there and means nothing. In a shader without such names it counts.
        assert!(full.contains("_o=vec4(c.rgb,1.);"), "{full}");
        assert!(dense("void mainImage(out vec4 c, in vec2 p) { c = vec4(time); }").contains("_o=c;"));
        // A name that the file declares itself stays what it is.
        let own = dense("const float iTime = 1.;\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(iTime); }");
        assert!(own.contains("floatiTime=1.;") && own.contains("c=vec4(iTime);") && !own.contains("uniformfloattime;"), "{own}");
    }

    #[test]
    fn the_driver_counts_the_lines_of_the_file() {
        // The number the driver gives to the line with this word. After `#line 7` comes line 7.
        let line_of = |full: &str, word: &str| {
            let mut number = 0;
            for line in full.lines() {
                match line.strip_prefix("#line ") {
                    Some(next) => number = next.trim().parse::<usize>().unwrap() - 1,
                    None => number += 1,
                }
                if line.contains(word) {
                    return number;
                }
            }
            panic!("{word} is not in {full}")
        };
        // Comments, a macro in two lines and a loop come before the mistake.
        let code = "/* one\n two */\n#define TWO(x) \\\n (x * 2.)\n";
        let body = "{\n for (int i = 0; i < 9; i++) { c.x += TWO(p.x); }\n c = mistake;\n}\n";
        let part = format!("{code}void mainImage(out vec4 c, in vec2 p) {body}");
        let whole =
            format!("#version 300 es\n#extension GL_X : enable\nprecision highp float;\nout vec4 c;\nvec2 p;\n{code}void main() {body}");
        for (text, builtin) in [(&part, false), (&whole, false), (&part, true), (&whole, true)] {
            let source = Source { name: "a.frag".into(), text: text.clone(), path: None, builtin };
            let full = ready(&source, &Header::default(), Trust::NoLoop).unwrap().full;
            let line = line_of(&full, "mistake");
            assert_eq!(line, line_of(text, "mistake"), "{full}");
            // So the message for people can show that line.
            let error = readable(&source, &format!("0:{line}(6): error: `mistake' undeclared"));
            assert_eq!(error, format!("a.frag did not compile\n  a.frag:{line}:6: `mistake' undeclared\n    c = mistake;"));
        }
    }

    #[test]
    fn errors_of_the_trial_show_the_file() {
        let ours = Source { name: "a:b".into(), text: "\nvec4  x;".into(), path: None, builtin: false };
        let source = Source { text: "\n  half4 x;".into(), ..ours.clone() };
        let log = "0:2(7): error: odd\n0:9(1): error: no such line\nmore";
        assert!(readable(&ours, log).contains("vec4  x;"));
        assert_eq!(in_the_file(&source, &readable(&ours, log)), readable(&source, log));
        // Errors are printed in a terminal, and it would do what stands behind an escape.
        let odd = Source { text: "\n  half4 x; // \u{1b}[2J\u{202e}é".into(), ..ours.clone() };
        for e in [readable(&odd, "0:2(7): error: odd \u{1b}[2J\nmore \u{1b}[2J"), in_the_file(&odd, &readable(&ours, log))] {
            assert!(e.contains("half4 x; // [2Jé") && !e.contains(['\u{1b}', '\u{202e}']), "{e:?}");
        }
    }

    #[test]
    fn our_own_mistake_is_an_error_of_the_file() {
        assert!(text_of("a.agsl", MISTAKE).err().unwrap().contains("made a mistake with this file"));
        assert_eq!(careful(|| Ok(1)), Ok(1));
    }
}
