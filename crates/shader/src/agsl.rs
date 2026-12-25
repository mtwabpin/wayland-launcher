//! AGSL, Android's shader language, as GLSL that our renderer takes. For the shaders of Kolahal, an Android app: `.agsl` files.
//!
//! Text in, text out: no graphics card, no files. Whether the result is harmless isn't decided here: `guard` and `check` look at it afterwards,
//! as at every file of the user's. Every word stays in its line, so the driver's messages name the line of the original.
//!
//! The languages differ in names of types, in words that are taken, and in a few habits of AGSL: `1` may stand where `1.0` is meant, `c.rgb1`
//! is a colour without its alpha, a picture is read with `photo.eval(p)`, and y counts from the top. For the first of these one has to know what
//! type an expression has. So `Translator` reads the code like a compiler does, but it never complains: what it doesn't understand stays as it
//! is, and the driver says what is wrong.
use crate::Header;
use crate::tokens::{Token, is_name, tokens};
use launcher_core::entry::clean;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Many times more words than a real shader has, and twice what `guard` lets through.
const MOST: usize = 200_000;
/// Brackets inside brackets.
const DEEP: usize = 100;
/// Pictures that go into a shader. Each gets a function, also one that is there twice.
const PICTURES: usize = 16;
/// Functions with the same name that are looked at.
const SAME_NAME: usize = 64;

pub fn is_agsl(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "agsl")
}

/// A shader for our renderer.
#[derive(Debug)]
pub struct Glsl {
    pub text: String,
    /// Inputs that have another name now, with their old one behind it.
    pub renamed: Vec<(String, String)>,
}

/// An error names the line of `source`.
pub fn translate(source: &str) -> Result<Glsl, String> {
    // A line can end in three ways, and only one of them is left for everything below.
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut t = Translator::new(&source)?;
    t.find_inputs()?;
    t.rename()?;
    t.words();
    t.walk();
    match t.too_deep {
        Some(i) => Err(t.odd(i, "too much inside each other")),
        None => Ok(t.finish()),
    }
}

// ---------- settings ----------

/// The settings in the comments of a Kolahal file. They are written like ours, but two things mean something else: `@follow`, and `required`
/// at the end of `@image`.
pub fn header(source: &str) -> Header {
    #[cfg(test)]
    assert!(source != MISTAKE);
    let mut follows = HashMap::new();
    let lines = source.lines().map(|line| match line.split_once("@follow") {
        Some((start, value)) if start.contains("@param") => {
            if let Some(id) = start.split_whitespace().skip_while(|w| !w.ends_with("@param")).nth(1) {
                follows.insert(id, value.trim());
            }
            start
        }
        _ => line,
    });
    let text = lines.collect::<Vec<_>>().join("\n");
    let mut h = Header::parse(&text);
    h.needs_page = said(source, "text").is_some();
    // There a shader never moves faster than this.
    h.fps = Some(h.fps.unwrap_or(30.0).min(30.0));
    for p in &mut h.params {
        p.follow = follows.get(p.id.as_str()).and_then(|value| follow(value, p.min, p.max));
    }
    if let Some(label) = h.photo.as_ref().and_then(|l| l.strip_suffix("required")).map(str::trim) {
        h.photo = Some(if label.is_empty() { "Photo".into() } else { label.into() });
        h.needs_photo = true;
    }
    h
}

/// The live value and its factor. Kolahal spreads a value over the whole range of a setting, unless there is a sum behind its name. None for
/// what only a phone has, such as how often it was unlocked, and for sums we can't do: then it is a slider like any other.
fn follow(value: &str, min: f32, max: f32) -> Option<(String, f32)> {
    let (name, factor) = match value.split_once(['*', '/']) {
        Some((name, n)) => {
            let n = n.trim().parse::<f32>().ok()?;
            (name.trim(), Some(if value.contains('/') { 1.0 / n } else { n }))
        }
        None => (value, None),
    };
    // Those of a plugin have a dot, and go from 0 to 1.
    let most = match name.split_once('.') {
        None if name == "battery" => 100.0,
        None if name == "charging" => 1.0,
        Some((plugin, _)) if plugin != "screen" && plugin != "unlocks" => 1.0,
        _ => return None,
    };
    let factor = factor.or((min == 0.0).then_some(max / most)).filter(|f| f.is_finite())?;
    (!name.contains(char::is_whitespace) && clean(name) == name).then(|| (name.to_string(), factor))
}

/// What a line such as `// @image photo Photo` says.
fn said<'a>(source: &'a str, word: &str) -> Option<&'a str> {
    source.lines().find_map(|l| {
        let rest = l.trim_start().strip_prefix("//")?.trim_start().strip_prefix('@')?.strip_prefix(word)?;
        (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
    })
}

/// Stands for a file that shows a mistake in here, for the tests of what happens then.
#[cfg(test)]
pub const MISTAKE: &str = "// our own mistake";

// ---------- names ----------

/// Words that GLSL ES 3.00 keeps for itself, or that a driver does, and that AGSL allows as names, at least in some version of Android.
const RESERVED: &[&str] = &[
    "active", "asm", "atomic_uint", "attribute", "buffer", "cast", "centroid", "class", "coherent", "common", "double", "enum", "extern",
    "external", "filter", "fixed", "flat", "goto", "iimage1D", "iimage1DArray", "iimage2D", "iimage2DArray", "iimage3D", "iimageBuffer",
    "iimageCube", "image1D", "image1DArray", "image1DArrayShadow", "image1DShadow", "image2D", "image2DArray", "image2DArrayShadow",
    "image2DShadow", "image3D", "imageBuffer", "imageCube", "inline", "input", "interface", "invariant", "isampler1D", "isampler1DArray",
    "isampler2D", "isampler2DArray", "isampler2DMS", "isampler2DMSArray", "isampler2DRect", "isampler3D", "isamplerBuffer", "isamplerCube",
    "long", "namespace", "noinline", "noperspective", "output", "partition", "patch", "precise", "precision", "public", "readonly",
    "resource", "restrict", "sample", "sampler1D", "sampler1DArray", "sampler1DArrayShadow", "sampler1DShadow", "sampler2D",
    "sampler2DArray", "sampler2DArrayShadow", "sampler2DMS", "sampler2DMSArray", "sampler2DRect", "sampler2DRectShadow", "sampler2DShadow",
    "sampler3D", "sampler3DRect", "samplerBuffer", "samplerCube", "samplerCubeShadow", "shared", "sizeof", "smooth", "static",
    "subroutine", "superp", "template", "this", "typedef", "uimage1D", "uimage1DArray", "uimage2D", "uimage2DArray", "uimage3D",
    "uimageBuffer", "uimageCube", "union", "unsigned", "usampler1D", "usampler1DArray", "usampler2D", "usampler2DArray", "usampler2DMS",
    "usampler2DMSArray", "usampler2DRect", "usampler3D", "usamplerBuffer", "usamplerCube", "using", "varying", "volatile", "writeonly",
];

/// Names that the launcher puts into a shader, or takes out of one: those of the budget, of Shadertoy, and of the last lines.
const OURS: &[&str] = &[
    "main", "mainImage", "photoAt", "sk_height", "_offset", "_o", "_left", "_go", "_mouse", "iTime", "iGlobalTime", "iResolution", "iDate",
    "iMouse",
];

/// Those of them that the renderer sets, so an input of the file with such a name must not get in the way. All others may be settings.
const SET: &[&str] = &["sk_height", "_offset", "_mouse"];

/// Inputs that the renderer adds to a shader that uses the word. A function or a structure must not have such a name.
const INPUTS: &[&str] = &[
    "resolution", "time", "date", "dark", "scale", "battery", "photo", "photoSize", "bg", "surface", "fg", "dim", "accent", "good", "warn",
    "error", "info", "pointer", "pointerAge", "pressed",
];

/// Functions of GLSL ES 3.00 that AGSL doesn't have, so a shader can have its own with the same name. GLSL allows no second one.
const ONLY_GLSL: &[&str] = &[
    "sinh", "cosh", "tanh", "asinh", "acosh", "atanh", "trunc", "round", "roundEven", "modf", "isnan", "isinf", "floatBitsToInt",
    "floatBitsToUint", "intBitsToFloat", "uintBitsToFloat", "packSnorm2x16", "unpackSnorm2x16", "packUnorm2x16", "unpackUnorm2x16",
    "packHalf2x16", "unpackHalf2x16", "outerProduct", "transpose", "determinant", "textureSize", "texture", "textureProj", "textureLod",
    "textureOffset", "texelFetch", "texelFetchOffset", "textureProjOffset", "textureLodOffset", "textureProjLod", "textureProjLodOffset",
    "textureGrad", "textureGradOffset", "textureProjGrad", "textureProjGradOffset", "dFdx", "dFdy", "fwidth",
];

/// Functions of both that work on each number of a vector, and give back as many.
const EACH: &[&str] = &[
    "radians", "degrees", "sin", "cos", "tan", "asin", "acos", "atan", "pow", "exp", "log", "exp2", "log2", "sqrt", "inversesqrt", "abs",
    "sign", "floor", "ceil", "fract", "mod", "min", "max", "clamp", "mix", "step", "smoothstep", "normalize", "faceforward", "reflect",
    "refract",
];

/// Functions of AGSL that GLSL doesn't have. `@` is their name. The working colours here are sRGB, as on most phones.
const ONLY_AGSL: &[(&str, &str)] = &[
    (
        "saturate",
        "float @(float x){return clamp(x,0.,1.);}vec2 @(vec2 x){return clamp(x,0.,1.);}vec3 @(vec3 x){return clamp(x,0.,1.);}\
         vec4 @(vec4 x){return clamp(x,0.,1.);}",
    ),
    ("unpremul", "vec4 @(vec4 c){return vec4(c.rgb/max(c.a,.0001),c.a);}"),
    ("premul", "vec4 @(vec4 c){return vec4(c.rgb*c.a,c.a);}"),
    ("toLinearSrgb", "vec3 @(vec3 c){vec3 a=abs(c);return sign(c)*mix(a/12.92,pow((a+.055)/1.055,vec3(2.4)),step(.04045,a));}"),
    ("fromLinearSrgb", "vec3 @(vec3 c){vec3 a=abs(c);return sign(c)*mix(a*12.92,1.055*pow(a,vec3(1./2.4))-.055,step(.0031308,a));}"),
];

/// Inputs that mean something else there, by name and type, and what they are here. The last two are the usual names in Android's own examples.
const OTHER: &[(&str, Type, &str)] = &[
    ("battery", FLOAT, "battery*.01"),
    // Something that plays once shows the middle of it.
    ("progress", FLOAT, ".45"),
    ("iTime", FLOAT, "time"),
    ("iResolution", Type::Plain(Kind::Float, 2), "resolution"),
    ("iResolution", Type::Plain(Kind::Float, 3), "vec3(resolution,1.)"),
];

/// What a scene is drawn over in Kolahal's own live wallpaper: the colour of the theme, a step under opaque. That is how it knows the empty page
/// from text.
const PAGE: &str = "vec4(bg.rgb,1.)*(254./255.)";
/// Without a photo its size is 0 there, and 1 here.
const PHOTO_SIZE: &str = "photoSize*step(1.5,photoSize.x)";

// ---------- types ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Float,
    Int,
    Unsigned,
    Bool,
    /// A whole number as it is written, `1`. AGSL also takes it for a `float`.
    Written,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Type<'a> {
    /// Then nothing is changed.
    Unknown,
    /// One number, or a vector of up to four.
    Plain(Kind, u8),
    /// Columns and rows.
    Matrix(u8, u8),
    Struct(&'a str),
}

const FLOAT: Type = Type::Plain(Kind::Float, 1);
const BOOL: Type = Type::Plain(Kind::Bool, 1);
const WRITTEN: Type = Type::Plain(Kind::Written, 1);

/// The type that a word of AGSL names: `half`, `float2`, `mat3`, `half2x2`, `ivec4`.
fn type_of(word: &str) -> Option<Type<'static>> {
    let (name, size) = word.split_at(word.find(|c: char| c.is_ascii_digit()).unwrap_or(word.len()));
    let number = |b: u8| (b'2'..=b'4').contains(&b).then(|| b - b'0');
    let (kind, vector) = match name {
        "float" | "half" => (Kind::Float, false),
        "int" | "short" => (Kind::Int, false),
        "uint" | "ushort" => (Kind::Unsigned, false),
        "bool" => (Kind::Bool, false),
        "vec" | "mat" => (Kind::Float, true),
        "ivec" => (Kind::Int, true),
        "uvec" => (Kind::Unsigned, true),
        "bvec" => (Kind::Bool, true),
        _ => return None,
    };
    match *size.as_bytes() {
        [] => (!vector).then_some(Type::Plain(kind, 1)),
        [n] if name == "mat" => number(n).map(|n| Type::Matrix(n, n)),
        [n] => number(n).map(|n| Type::Plain(kind, n)),
        [c, b'x', r] if matches!(name, "float" | "half" | "mat") => Some(Type::Matrix(number(c)?, number(r)?)),
        _ => None,
    }
}

impl Type<'_> {
    /// In GLSL. AGSL has half precision, which a desktop doesn't need.
    fn name(self) -> String {
        match self {
            Type::Plain(kind, n) => {
                let (one, many) = match kind {
                    Kind::Float => ("float", "vec"),
                    Kind::Int | Kind::Written => ("int", "ivec"),
                    Kind::Unsigned => ("uint", "uvec"),
                    Kind::Bool => ("bool", "bvec"),
                };
                if n == 1 { one.into() } else { format!("{many}{n}") }
            }
            Type::Matrix(c, r) if c == r => format!("mat{c}"),
            Type::Matrix(c, r) => format!("mat{c}x{r}"),
            Type::Struct(name) => name.into(),
            Type::Unknown => "void".into(),
        }
    }

    fn is_float(self) -> bool {
        matches!(self, Type::Plain(Kind::Float, _) | Type::Matrix(..))
    }
}

/// An expression: its words from `from` up to `end`, and what comes out of it.
#[derive(Clone, Copy, Debug)]
struct Value<'a> {
    from: usize,
    end: usize,
    of: Type<'a>,
    array: bool,
}

impl Value<'_> {
    /// Whether it can be given to a function that takes `other`.
    fn fits(&self, other: Type) -> bool {
        match (self.of, other) {
            _ if self.array => other == Type::Unknown,
            (Type::Unknown, _) | (_, Type::Unknown) => true,
            (WRITTEN, Type::Plain(kind, 1)) => kind != Kind::Bool,
            (a, b) => a == b,
        }
    }
}

#[derive(Clone)]
struct Function<'a> {
    takes: Vec<Type<'a>>,
    gives: Type<'a>,
}

// ---------- the translation ----------

struct Translator<'a> {
    tokens: Vec<Token<'a>>,
    /// For each word its line and its column.
    places: Vec<(usize, usize)>,
    /// What stands in its place in the end. None: the word itself.
    new: Vec<Option<String>>,
    /// What comes in front of a word and behind it.
    before: HashMap<usize, String>,
    behind: HashMap<usize, String>,

    /// All words of the file, and the new names: nothing may be called like one of these.
    taken: HashSet<String>,
    number: usize,
    names: HashMap<&'a str, String>,
    /// The names of members of structures.
    members: HashSet<&'a str>,
    /// Shader inputs, with the function that is asked instead.
    shaders: HashMap<&'a str, String>,
    /// The input for the photo, and what all others give.
    photo: Option<&'a str>,
    page: &'static str,
    /// Without `@animated` the time stands still there.
    animated: bool,
    settings: HashSet<String>,
    /// Functions of the launcher's own: what goes before the code of the file, and what goes behind it.
    head: String,
    foot: String,
    /// What the inputs in `OTHER` are at the beginning of each picture.
    first: String,
    renamed: Vec<(String, String)>,

    // While `walk` reads the code:
    at: usize,
    too_deep: Option<usize>,
    /// All variables that can be seen, the newest last, and in which order they came.
    variables: HashMap<&'a str, Vec<(Type<'a>, bool)>>,
    order: Vec<&'a str>,
    /// For each open block how many variables there were before it. And the same for one that is about to open, after `for (...)`.
    blocks: Vec<usize>,
    soon: Option<usize>,
    functions: HashMap<&'a str, Vec<Function<'a>>>,
    structures: HashMap<&'a str, Vec<Type<'a>>>,
    fields: HashMap<(&'a str, &'a str), (Type<'a>, bool)>,
    /// What the function around gives back.
    gives: Type<'a>,
    /// Swizzles with a 0 or a 1 in them, by type and letters, and the function for each.
    swizzles: HashMap<(Kind, usize, String), String>,
}

fn is_open(word: &str) -> bool {
    matches!(word, "(" | "[" | "{")
}

fn is_close(word: &str) -> bool {
    matches!(word, ")" | "]" | "}")
}

fn is_qualifier(word: &str) -> bool {
    matches!(word, "const" | "uniform" | "in" | "out" | "inout" | "highp" | "mediump" | "lowp")
}

impl<'a> Translator<'a> {
    fn new(source: &'a str) -> Result<Translator<'a>, String> {
        let tokens = tokens(source);
        let (mut places, mut line, mut start, mut seen) = (Vec::with_capacity(tokens.len()), 1, 0, 0);
        for t in &tokens {
            for (i, _) in source[seen..t.at].match_indices('\n') {
                (line, start) = (line + 1, seen + i + 1);
            }
            seen = t.at;
            places.push((line, t.at - start));
        }
        if tokens.len() > MOST {
            return Err(format!("it is too large: more than {MOST} words"));
        }
        for (t, (line, _)) in tokens.iter().zip(&places) {
            if t.directive > 0 {
                return Err(format!("line {line}: Android's shader language has no lines that begin with “#”"));
            }
            if !t.text.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.+-/*%<>[](){}^|&~=!:;,?".contains(&c)) {
                return Err(format!("line {line}: “{}” isn't part of the language", t.text.escape_debug()));
            }
        }
        // One that plays only once is drawn over other apps too, and gets nothing there. So a picture of it has the rest clear.
        let page = if said(source, "once").is_some() { "vec4(0.)" } else { PAGE };
        Ok(Translator {
            photo: said(source, "image").and_then(|s| s.split_whitespace().next()),
            page,
            animated: said(source, "animated").is_some(),
            settings: header(source).params.into_iter().map(|p| p.id).collect(),
            new: vec![None; tokens.len()],
            taken: tokens.iter().filter(|t| is_name(t.text)).map(|t| t.text.to_string()).collect(),
            tokens,
            places,
            number: 0,
            before: HashMap::new(),
            behind: HashMap::new(),
            names: HashMap::new(),
            members: HashSet::new(),
            shaders: HashMap::new(),
            head: "uniform float sk_height;".into(),
            foot: String::new(),
            first: String::new(),
            renamed: vec![],
            at: 0,
            too_deep: None,
            variables: HashMap::new(),
            order: vec![],
            blocks: vec![],
            soon: None,
            functions: HashMap::new(),
            structures: HashMap::new(),
            fields: HashMap::new(),
            gives: Type::Unknown,
            swizzles: HashMap::new(),
        })
    }

    fn text(&self, i: usize) -> &'a str {
        self.tokens.get(i).map_or("", |t| t.text)
    }

    fn previous(&self, i: usize) -> &'a str {
        i.checked_sub(1).map_or("", |i| self.text(i))
    }

    fn odd(&self, i: usize, why: &str) -> String {
        format!("line {}: {why}", self.places.get(i).or(self.places.last()).map_or(1, |p| p.0))
    }

    /// A name that nobody uses yet.
    fn fresh(&mut self, base: &str) -> String {
        // Two underscores together are reserved, and so is `gl_` at the beginning.
        let mut base = base.split('_').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("_");
        if base.starts_with("gl_") || !base.starts_with(|c: char| c.is_ascii_alphabetic()) {
            base.insert_str(0, "my_");
        }
        // The number goes on with every name, so that this ends soon whatever is in the file.
        loop {
            self.number += 1;
            let name = format!("{base}_{}", self.number);
            if self.taken.insert(name.clone()) {
                return name;
            }
        }
    }

    /// The `uniform` lines. Reads the names of all others outside of functions too.
    fn find_inputs(&mut self) -> Result<(), String> {
        let (photo, page) = (self.photo, self.page);
        let (mut i, mut pictures) = (0, 0);
        while i < self.tokens.len() {
            if self.text(i) != "uniform" {
                i += 1;
                continue;
            }
            let end = (i..self.tokens.len()).find(|&k| self.text(k) == ";").ok_or_else(|| self.odd(i, "this line has no “;”"))?;
            let kind = (i + 1..end).find(|&k| !is_qualifier(self.text(k))).unwrap_or(end);
            if matches!(self.text(kind), "colorFilter" | "blender") {
                return Err(self.odd(i, &format!("a “{}” comes from an Android app, and there is none here", self.text(kind))));
            }
            let names: Vec<usize> =
                (kind + 1..end).filter(|&k| is_name(self.text(k)) && (k == kind + 1 || matches!(self.previous(k), "," | "]"))).collect();
            if self.text(kind) == "shader" {
                pictures += names.len();
                if pictures > PICTURES {
                    return Err(self.odd(i, &format!("more than {PICTURES} pictures go into it")));
                }
                (i..=end).for_each(|k| self.new[k] = Some(String::new()));
                for &k in &names {
                    let name = self.text(k);
                    let function = self.fresh(name);
                    self.head += &format!("vec4 {function}(vec2 p);");
                    if photo == Some(name) {
                        self.new[i] = Some("uniform sampler2D photo;".into());
                        self.foot += &format!("vec4 {function}(vec2 p){{return texture(photo,p/max(photoSize,vec2(1.)));}}");
                    } else {
                        self.foot += &format!("vec4 {function}(vec2 p){{return {page};}}");
                    }
                    self.shaders.insert(name, function);
                }
            }
            for k in names {
                let (name, of) = (self.text(k), type_of(self.text(kind)));
                let size = photo.is_some_and(|p| name.strip_suffix("Size") == Some(p)).then_some(PHOTO_SIZE);
                let still = (name == "time" && of == Some(FLOAT) && !self.animated).then_some("0.");
                let other = || OTHER.iter().find(|o| o.0 == name && Some(o.1) == of).map(|o| o.2);
                let is = size.or(still).or_else(other).filter(|_| !self.settings.contains(name));
                if let (Some(is), Some(of)) = (is, of) {
                    // The input itself stays, and everything else in the file means the new variable.
                    let new = self.fresh(name);
                    self.head += &format!("{} {new};", of.name());
                    self.first += &format!("{new}={is};");
                    self.names.insert(name, new);
                    self.new[k] = Some(if size.is_some() { "photoSize".into() } else { name.into() });
                } else if RESERVED.contains(&name) || name.contains("__") || name.starts_with("gl_") || OURS.contains(&name) {
                    let new = self.fresh(name);
                    if !SET.contains(&name) {
                        self.renamed.push((new.clone(), name.into()));
                    }
                    self.names.insert(name, new);
                } else {
                    // The renderer knows it, or a setting has this name.
                    self.names.insert(name, name.into());
                }
            }
            i = end;
        }
        Ok(())
    }

    /// Finds new names for those that would mean something else.
    fn rename(&mut self) -> Result<(), String> {
        let (mut deep, mut structure, mut outside, mut main) = (0usize, None, HashSet::new(), None);
        for i in 0..self.tokens.len() {
            let word = self.text(i);
            if is_open(word) {
                deep += 1;
            } else if is_close(word) {
                deep = deep.saturating_sub(1);
                structure = structure.filter(|d| *d <= deep);
            } else if word == "struct" {
                structure = Some(deep + 1);
            } else if is_name(word) && self.previous(i) != "." {
                if structure == Some(deep) {
                    self.members.insert(word);
                } else if deep == 0 {
                    outside.insert(word);
                    if word == "main" && self.text(i + 1) == "(" {
                        main = Some(i);
                    }
                }
            }
        }
        let main = main.ok_or("there is no “half4 main(float2 p)”, which draws the picture")?;
        let close = (main..self.tokens.len()).find(|&k| self.text(k) == ")").unwrap_or(main);
        if (main..close).any(|k| self.text(k) == ",") {
            return Err(self.odd(main, "a “main” that takes more than a place is a filter for an Android app, and not a picture"));
        }
        for i in 0..self.tokens.len() {
            let word = self.text(i);
            if !is_name(word) || self.names.contains_key(word) {
                continue;
            }
            let outside = outside.contains(word) && (INPUTS.contains(&word) || ONLY_GLSL.contains(&word));
            if outside || RESERVED.contains(&word) || OURS.contains(&word) || word.starts_with("gl_") || word.contains("__") {
                let new = self.fresh(word);
                self.names.insert(word, new);
            }
        }
        let (main, color, place) = (self.names["main"].clone(), self.fresh("color"), self.fresh("place"));
        // Kolahal counts from the top.
        self.foot += &format!(
            "void mainImage(out vec4 {color},in vec2 {place}){{{}{color}={main}(vec2({place}.x,sk_height-{place}.y));}}",
            self.first
        );
        Ok(())
    }

    /// Everything that can be done word by word: types, names, `photo.eval`, `layout(color)`.
    fn words(&mut self) {
        let mut own = HashMap::new();
        for i in 0..self.tokens.len() {
            let word = self.text(i);
            if self.new[i].is_some() || !is_name(word) {
                continue;
            }
            if self.previous(i) == "." {
                if self.members.contains(word) {
                    self.new[i] = self.names.get(word).cloned();
                }
                continue;
            }
            if word == "layout" && self.text(i + 1) == "(" {
                let end = (i..i + 6).find(|&k| self.text(k) == ")").unwrap_or(i);
                (i..=end).for_each(|k| self.new[k] = Some(String::new()));
            } else if let Some(of) = type_of(word) {
                self.new[i] = Some(of.name());
            } else if let Some(function) = self.shaders.get(word).filter(|_| self.is_eval(i + 1)) {
                self.new[i] = Some(function.clone());
                (i + 1..i + 3).for_each(|k| self.new[k] = Some(String::new()));
            } else if let Some(new) = self.names.get(word) {
                self.new[i] = Some(new.clone()).filter(|n| n != word);
            } else if let Some((_, code)) = ONLY_AGSL.iter().find(|f| f.0 == word && self.text(i + 1) == "(") {
                // A file can have a function of its own with that name: then a type comes before it somewhere.
                let new = own.entry(word).or_insert_with(|| {
                    let theirs =
                        (1..self.tokens.len()).any(|k| self.text(k) == word && is_name(self.previous(k)) && self.previous(k) != "return");
                    if theirs { None } else { Some(code) }
                });
                if new.is_some() {
                    let name = self.fresh(word);
                    self.head += &code.replace('@', &name);
                    self.names.insert(word, name.clone());
                    self.new[i] = Some(name);
                }
            }
        }
    }

    fn is_eval(&self, i: usize) -> bool {
        self.text(i) == "." && self.text(i + 1) == "eval" && self.text(i + 2) == "("
    }

    /// All words in their lines and mostly in their columns, with ours around them.
    fn finish(self) -> Glsl {
        let mut out = self.head;
        let (mut line, mut column) = (1, out.len());
        for (i, t) in self.tokens.iter().enumerate() {
            let (before, behind) = (self.before.get(&i).map_or("", String::as_str), self.behind.get(&i).map_or("", String::as_str));
            let text = self.new[i].as_deref().unwrap_or(t.text);
            if text.is_empty() && before.is_empty() && behind.is_empty() {
                continue;
            }
            let (its_line, its_column) = self.places[i];
            while line < its_line {
                out.push('\n');
                (line, column) = (line + 1, 0);
            }
            // Only what touched before may touch again: two words must not become one.
            let touches = before.is_empty() && i.checked_sub(1).is_some_and(|b| self.tokens[b].at + self.tokens[b].text.len() == t.at);
            let gap = its_column.saturating_sub(column).max(!(touches || column == 0) as usize);
            let from = out.len();
            out.extend(std::iter::repeat_n(' ', gap));
            [before, text, behind].into_iter().for_each(|s| out.push_str(s));
            column += out.len() - from;
        }
        out.push('\n');
        out += &self.foot;
        out.push('\n');
        Glsl { text: out, renamed: self.renamed }
    }

    // ---------- the code, statement by statement ----------

    fn walk(&mut self) {
        while self.at < self.tokens.len() && self.too_deep.is_none() {
            // What was taken out isn't a statement.
            if self.new[self.at].as_deref().is_some_and(|n| n.is_empty() || n.ends_with(';')) {
                self.at += 1;
                continue;
            }
            let start = self.at;
            if self.statement().is_none() {
                // Not understood. The next one may be.
                self.at = self.at.max(start + 1);
                while !matches!(self.text(self.at), ";" | "{" | "}" | "") {
                    self.at += 1;
                }
            }
        }
    }

    fn expect(&mut self, word: &str) -> Option<()> {
        (self.text(self.at) == word).then(|| self.at += 1)
    }

    /// None when it can't be read, here and in everything below.
    fn statement(&mut self) -> Option<()> {
        match self.text(self.at) {
            "{" => {
                let from = self.soon.take().unwrap_or(self.order.len());
                self.blocks.push(from);
                self.at += 1;
            }
            "}" => {
                if let Some(from) = self.blocks.pop() {
                    self.forget(from);
                }
                self.at += 1;
            }
            ";" => {
                if let Some(from) = self.soon.take() {
                    self.forget(from);
                }
                self.at += 1;
            }
            ":" | "else" | "do" | "default" | "break" | "continue" | "discard" => self.at += 1,
            "if" | "while" | "switch" => {
                self.at += 1;
                self.expect("(")?;
                self.value(0, 0)?;
                self.expect(")")?;
            }
            "for" => {
                self.soon.get_or_insert(self.order.len());
                self.at += 1;
                self.expect("(")?;
                for end in [";", ";", ")"] {
                    if self.text(self.at) != end {
                        self.simple()?;
                    }
                    self.expect(end)?;
                }
            }
            "case" => {
                self.at += 1;
                self.value(0, 0)?;
            }
            "return" => {
                self.at += 1;
                if self.text(self.at) != ";" {
                    let v = self.value(0, 0)?;
                    self.fit(&v, self.gives);
                }
            }
            "struct" => self.structure()?,
            _ => self.simple()?,
        }
        Some(())
    }

    /// A declaration, or expressions with commas between them.
    fn simple(&mut self) -> Option<()> {
        self.at = self.after_qualifiers(self.at);
        if let Some(of) = self.named(self.text(self.at)).filter(|_| is_name(self.text(self.at + 1)) || self.text(self.at + 1) == "[") {
            self.at += 1;
            return self.declaration(of);
        }
        loop {
            self.value(0, 0)?;
            if self.text(self.at) != "," {
                return Some(());
            }
            self.at += 1;
        }
    }

    fn after_qualifiers(&self, mut i: usize) -> usize {
        // What was taken out, such as `layout(color)`, isn't there any more.
        while is_qualifier(self.text(i)) || self.new.get(i).is_some_and(|n| n.as_deref() == Some("")) {
            i += 1;
        }
        i
    }

    fn named(&self, word: &'a str) -> Option<Type<'a>> {
        let structure = || self.structures.contains_key(word).then_some(Type::Struct(word));
        type_of(word).or_else(structure).or((word == "void").then_some(Type::Unknown))
    }

    fn declaration(&mut self, of: Type<'a>) -> Option<()> {
        let each = self.brackets(0)?;
        loop {
            let name = self.text(self.at);
            if !is_name(name) {
                return None;
            }
            self.at += 1;
            if self.text(self.at) == "(" && self.blocks.is_empty() {
                return self.function(name, of);
            }
            let array = self.brackets(0)? || each;
            if self.text(self.at) == "=" {
                self.at += 1;
                let v = self.value(0, 0)?;
                self.fit(&v, if array { Type::Unknown } else { of });
            }
            self.declare(name, of, array);
            if self.text(self.at) != "," {
                return Some(());
            }
            self.at += 1;
        }
    }

    /// Goes over the `[8]` of an array. True if there is one. `deep` goes on counting: a value can have brackets with a value in them.
    fn brackets(&mut self, deep: usize) -> Option<bool> {
        let mut any = false;
        while self.text(self.at) == "[" {
            self.at += 1;
            if self.text(self.at) != "]" {
                self.value(0, deep + 1)?;
            }
            self.expect("]")?;
            any = true;
        }
        Some(any)
    }

    fn declare(&mut self, name: &'a str, of: Type<'a>, array: bool) {
        self.variables.entry(name).or_default().push((of, array));
        self.order.push(name);
    }

    /// The end of a block, with all variables that came after `from`.
    fn forget(&mut self, from: usize) {
        for name in self.order.drain(from.min(self.order.len())..) {
            self.variables.get_mut(name).and_then(Vec::pop);
        }
    }

    fn function(&mut self, name: &'a str, gives: Type<'a>) -> Option<()> {
        let (from, mut takes) = (self.order.len(), vec![]);
        self.expect("(")?;
        while self.text(self.at) != ")" {
            self.at = self.after_qualifiers(self.at);
            let word = self.text(self.at);
            let of = self.named(word)?;
            self.at += 1;
            let each = self.brackets(0)?;
            let name = self.text(self.at);
            if is_name(name) {
                self.at += 1;
                let array = self.brackets(0)? || each;
                self.declare(name, of, array);
                takes.push(if array { Type::Unknown } else { of });
            } else if word != "void" {
                takes.push(of);
            }
            if self.text(self.at) == "," {
                self.at += 1;
            } else if self.text(self.at) != ")" {
                return None;
            }
        }
        self.at += 1;
        self.functions.entry(name).or_default().push(Function { takes, gives });
        if self.text(self.at) == "{" {
            (self.soon, self.gives) = (Some(from), gives);
        } else {
            self.forget(from);
        }
        Some(())
    }

    fn structure(&mut self) -> Option<()> {
        self.at += 1;
        let name = self.text(self.at);
        self.at += 1;
        self.expect("{")?;
        let mut all = vec![];
        while self.text(self.at) != "}" {
            self.at = self.after_qualifiers(self.at);
            let of = self.named(self.text(self.at))?;
            self.at += 1;
            let each = self.brackets(0)?;
            loop {
                let field = self.text(self.at);
                if !is_name(field) {
                    return None;
                }
                self.at += 1;
                let array = self.brackets(0)? || each;
                self.fields.insert((name, field), (of, array));
                all.push(if array { Type::Unknown } else { of });
                if self.text(self.at) != "," {
                    break;
                }
                self.at += 1;
            }
            self.expect(";")?;
        }
        self.at += 1;
        self.structures.insert(name, all);
        // `struct Fish {...} fish;` declares a variable as well.
        if is_name(self.text(self.at)) { self.declaration(Type::Struct(name)) } else { Some(()) }
    }

    // ---------- expressions ----------

    /// An expression up to a sign that binds no closer than `above`. A comma ends it.
    fn value(&mut self, above: u8, deep: usize) -> Option<Value<'a>> {
        let mut left = self.one(deep)?;
        loop {
            let sign = self.text(self.at);
            let level = match sign {
                "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>=" => 1,
                "?" => 2,
                "||" => 3,
                "^^" => 4,
                "&&" => 5,
                "|" => 6,
                "^" => 7,
                "&" => 8,
                "==" | "!=" => 9,
                "<" | ">" | "<=" | ">=" => 10,
                "<<" | ">>" => 11,
                "+" | "-" => 12,
                "*" | "/" | "%" => 13,
                _ => return Some(left),
            };
            if level <= above {
                return Some(left);
            }
            self.at += 1;
            let of = match level {
                // These two are read from the right.
                1 => {
                    let right = self.value(0, deep + 1)?;
                    if left.of.is_float() && !left.array {
                        self.float(&right);
                    }
                    left.of
                }
                2 => {
                    let yes = self.value(0, deep + 1)?;
                    self.expect(":")?;
                    let no = self.value(1, deep + 1)?;
                    self.balance(&yes, &no)
                }
                _ => {
                    let right = self.value(level, deep + 1)?;
                    let of = self.balance(&left, &right);
                    match (left.of, right.of) {
                        _ if level <= 5 || (9..=10).contains(&level) => BOOL,
                        // Columns on the left with rows on the right, and what is left of them.
                        (Type::Matrix(_, r), Type::Matrix(c, _)) if sign == "*" => Type::Matrix(c, r),
                        (Type::Matrix(_, r), Type::Plain(_, n)) if n > 1 => Type::Plain(Kind::Float, r),
                        (Type::Plain(_, n), Type::Matrix(c, _)) if n > 1 => Type::Plain(Kind::Float, c),
                        _ => of,
                    }
                }
            };
            left = Value { from: left.from, end: self.at, of, array: left.array && level <= 2 };
        }
    }

    /// Two that stand beside each other: `x * 2`. What they give together.
    fn balance(&mut self, a: &Value<'a>, b: &Value<'a>) -> Type<'a> {
        if a.of.is_float() {
            self.float(b);
        } else if b.of.is_float() {
            self.float(a);
        }
        match (a.of, b.of) {
            (Type::Unknown, _) | (_, Type::Unknown) => Type::Unknown,
            (WRITTEN, other) | (other, WRITTEN) => other,
            (Type::Plain(kind, n), Type::Plain(_, m)) => Type::Plain(kind, n.max(m)),
            (Type::Matrix(..), _) => a.of,
            _ => b.of,
        }
    }

    /// One number, name, call or pair of brackets, with the signs before it and all that belongs to it behind.
    fn one(&mut self, deep: usize) -> Option<Value<'a>> {
        if deep > DEEP {
            self.too_deep.get_or_insert(self.at);
            return None;
        }
        let (from, word) = (self.at, self.text(self.at));
        self.at += 1;
        let (mut of, mut array) = (Type::Unknown, false);
        match word {
            "-" | "+" | "!" | "~" | "++" | "--" => {
                let v = self.one(deep + 1)?;
                return Some(Value { from, ..v });
            }
            "(" => {
                let v = self.value(0, deep + 1)?;
                self.expect(")")?;
                (of, array) = (v.of, v.array);
            }
            "true" | "false" => of = BOOL,
            _ if word.starts_with(|c: char| c.is_ascii_digit() || c == '.') && word.len() > (word == ".") as usize => {
                let whole = word.bytes().all(|c| c.is_ascii_digit()) || word.starts_with("0x") || word.starts_with("0X");
                of = if whole {
                    WRITTEN
                } else if word.ends_with(['u', 'U']) {
                    Type::Plain(Kind::Unsigned, 1)
                } else {
                    FLOAT
                };
            }
            _ if !is_name(word) => return None,
            _ if self.shaders.contains_key(word) && self.is_eval(self.at) => {
                self.at += 2;
                self.list(deep)?;
                of = Type::Plain(Kind::Float, 4);
            }
            _ if self.text(self.at) == "(" => {
                let given = self.list(deep)?;
                of = self.call(word, &given);
            }
            _ => match self.variables.get(word).and_then(|v| v.last()) {
                Some(v) => (of, array) = *v,
                // `float[2](1., 2.)`
                None => {
                    if let Some(each) = self.named(word) {
                        self.brackets(deep)?;
                        self.list(deep)?.iter().for_each(|v| self.fit(v, each));
                        (of, array) = (each, true);
                    }
                }
            },
        }
        // What belongs to it: `[1]`, `.xy`, `++`.
        for _ in 0..DEEP {
            let sign = self.text(self.at);
            match sign {
                "[" => {
                    self.at += 1;
                    self.value(0, deep + 1)?;
                    self.expect("]")?;
                    of = match of {
                        _ if array => of,
                        Type::Matrix(_, r) => Type::Plain(Kind::Float, r),
                        Type::Plain(kind, _) => Type::Plain(kind, 1),
                        _ => Type::Unknown,
                    };
                    array = false;
                }
                "." => {
                    let name = self.text(self.at + 1);
                    self.at += 2;
                    if let Some(field) = Some(of).and_then(|of| if let Type::Struct(s) = of { self.fields.get(&(s, name)) } else { None }) {
                        (of, array) = *field;
                    } else {
                        of = self.swizzle(from, self.at - 1, name, of);
                    }
                }
                "++" | "--" => self.at += 1,
                // The two signs of `.000r` are one number for whoever cuts a text into words.
                _ if sign.len() > 1 && sign.starts_with('.') => {
                    self.at += 1;
                    of = self.swizzle(from, self.at - 1, &sign[1..], of);
                }
                _ => return Some(Value { from, end: self.at, of, array }),
            }
        }
        self.too_deep.get_or_insert(from);
        None
    }

    /// What is in the brackets of a call.
    fn list(&mut self, deep: usize) -> Option<Vec<Value<'a>>> {
        self.expect("(")?;
        let mut out = vec![];
        while self.text(self.at) != ")" {
            out.push(self.value(0, deep + 1)?);
            if self.text(self.at) != "," {
                break;
            }
            self.at += 1;
        }
        self.expect(")")?;
        Some(out)
    }

    /// What a function or a type with brackets gives back. Whole numbers among the values become what it takes.
    fn call(&mut self, name: &'a str, given: &[Value<'a>]) -> Type<'a> {
        if let Some(of) = type_of(name) {
            return of;
        }
        if let Some(takes) = self.structures.get(name).filter(|takes| takes.len() == given.len()).cloned() {
            given.iter().zip(takes).for_each(|(v, of)| self.fit(v, of));
            return Type::Struct(name);
        }
        if let Some(all) = self.functions.get(name) {
            let fits = |f: &&Function| f.takes.len() == given.len() && f.takes.iter().zip(given).all(|(of, v)| v.fits(*of));
            let fitting: Vec<Function> = all.iter().take(SAME_NAME).filter(fits).cloned().collect();
            let Some(first) = fitting.first() else { return Type::Unknown };
            for (i, v) in given.iter().enumerate() {
                if fitting.iter().all(|f| f.takes[i] == FLOAT) {
                    self.float(v);
                }
            }
            return if fitting.iter().all(|f| f.gives == first.gives) { first.gives } else { Type::Unknown };
        }
        let each = EACH.contains(&name) || name == "saturate";
        let gives = match name {
            "length" | "distance" | "dot" | "determinant" => FLOAT,
            "cross" | "toLinearSrgb" | "fromLinearSrgb" => Type::Plain(Kind::Float, 3),
            "premul" | "unpremul" => Type::Plain(Kind::Float, 4),
            "any" | "all" => BOOL,
            "inverse" | "matrixCompMult" => given.first().map_or(Type::Unknown, |v| v.of),
            "lessThan" | "lessThanEqual" | "greaterThan" | "greaterThanEqual" | "equal" | "notEqual" | "not" => {
                match given.first().map(|v| v.of) {
                    Some(Type::Plain(_, n)) => Type::Plain(Kind::Bool, n),
                    _ => Type::Unknown,
                }
            }
            _ if each => {
                // The longest: `smoothstep(0, 1, v)` gives as many numbers as `v` has.
                let plain = || given.iter().filter_map(|v| if let Type::Plain(kind, n) = v.of { Some((kind, n)) } else { None });
                let whole = plain().map(|v| v.0).find(|k| matches!(k, Kind::Int | Kind::Unsigned));
                plain().map(|v| v.1).max().map_or(Type::Unknown, |n| Type::Plain(whole.unwrap_or(Kind::Float), n))
            }
            _ => return Type::Unknown,
        };
        // With whole numbers in variables it is another function, which takes no others.
        if !given.iter().any(|v| matches!(v.of, Type::Plain(Kind::Int | Kind::Unsigned, _))) {
            given.iter().for_each(|v| self.float(v));
        }
        gives
    }

    /// A value that goes into something of a known type.
    fn fit(&mut self, v: &Value<'a>, of: Type) {
        if of == FLOAT {
            self.float(v);
        }
    }

    /// `1` becomes `1.`, and `1 + 2` becomes `float(1 + 2)`. Nothing happens to anything else.
    fn float(&mut self, v: &Value<'a>) {
        if v.of != WRITTEN || v.array {
            return;
        }
        let mut numbers = (v.from..v.end).filter(|&i| self.text(i).starts_with(|c: char| c.is_ascii_digit()));
        match (numbers.next(), numbers.next()) {
            (Some(i), None) if self.text(i) == "0" || (!self.text(i).starts_with('0') && self.new[i].is_none()) => {
                self.new[i] = Some(format!("{}.", self.text(i)));
            }
            _ => self.wrap(v.from, v.end, "float"),
        }
    }

    fn wrap(&mut self, from: usize, end: usize, function: &str) {
        // What is further inside was wrapped before, so this goes around it.
        let before = self.before.entry(from).or_default();
        before.insert(0, '(');
        before.insert_str(0, function);
        self.behind.entry(end - 1).or_default().push(')');
    }

    /// `.rgb1`, `.LT` and `.xxx` of a single number are only in AGSL. `at` is the word with the letters, and `from` where all of it begins.
    fn swizzle(&mut self, from: usize, at: usize, letters: &str, of: Type<'a>) -> Type<'a> {
        let (kind, size) = match of {
            Type::Plain(kind, n) => (kind, n),
            // Then it can only be a vector, if there is something in it that nothing else has.
            Type::Unknown if !self.members.contains(letters) && letters.contains(['0', '1', 'L', 'T', 'R', 'B']) => (Kind::Float, 4),
            _ => return Type::Unknown,
        };
        let known = |c: char| "xyzwrgbastpqLTRB01".contains(c);
        if letters.is_empty() || letters.len() > 4 || !letters.chars().all(known) {
            return Type::Unknown;
        }
        let as_usual = |c| match c {
            'L' => 'x',
            'T' => 'y',
            'R' => 'z',
            'B' => 'w',
            c => c,
        };
        let usual: String = letters.chars().map(as_usual).collect();
        let given: String = usual.chars().filter(|c| !matches!(c, '0' | '1')).collect();
        let result = Type::Plain(kind, letters.len() as u8);
        // The point and the letters are two words, or one that begins with the point.
        let point = if self.text(at).starts_with('.') { "." } else { "" };
        if size > 1 && !given.is_empty() {
            if point == "." || given != letters {
                self.new[at] = Some(format!("{point}{given}"));
            }
        } else {
            // A single number has no letters in GLSL.
            self.new[at] = Some(String::new());
            if point.is_empty() {
                self.new[at - 1] = Some(String::new());
            }
        }
        if given.len() < letters.len() {
            let function = self.with_constants(kind, if size > 1 { given.len() } else { 1 }, &usual);
            self.wrap(from, at + 1, &function);
        } else if size == 1 && letters.len() > 1 {
            self.wrap(from, at + 1, &result.name());
        }
        result
    }

    /// The function for a swizzle with a 0 or a 1 in it, which takes `n` numbers and puts them at the places of the letters.
    fn with_constants(&mut self, kind: Kind, n: usize, letters: &str) -> String {
        let pattern: String = letters.chars().map(|c| if matches!(c, '0' | '1') { c } else { '_' }).collect();
        if let Some(name) = self.swizzles.get(&(kind, n, pattern.clone())) {
            return name.clone();
        }
        let name = self.fresh("swizzle");
        let mut places = "xyzw".chars();
        let parts: Vec<String> = pattern
            .chars()
            .map(|c| match c {
                '_' if n > 1 => format!("v.{}", places.next().unwrap()),
                '_' => "v".into(),
                c => c.to_string(),
            })
            .collect();
        let (gives, takes) = (Type::Plain(kind, letters.len() as u8).name(), Type::Plain(kind, n.max(1) as u8).name());
        self.head += &format!("{gives} {name}({takes} v){{return {gives}({});}}", parts.join(","));
        self.swizzles.insert((kind, n, pattern), name.clone());
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// The code between the first line, where everything of ours is, and the last one. `code` is what is inside `main`.
    fn inside(code: &str) -> String {
        let text = translate(&format!("\n{code}\nhalf4 main(float2 p) {{ return half4(1); }}")).unwrap().text;
        let lines: Vec<&str> = text.lines().collect();
        lines[1..lines.len() - 2].join("\n")
    }

    /// The same without the spaces that keep the columns.
    fn line(code: &str) -> String {
        let text = inside(&format!("void f(vec2 p, float x, vec4 c, int n) {{ {code} }}"));
        let text = text
            .strip_prefix("void f(vec2 p, float x, vec4 c, int n) { ")
            .and_then(|t| t.strip_suffix(" }"))
            .unwrap_or_else(|| panic!("{text}"));
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn words(text: &str) -> HashSet<&str> {
        tokens(text).into_iter().map(|t| t.text).collect()
    }

    #[test]
    fn types_have_other_names() {
        for (theirs, ours) in [
            ("half", "float"),
            ("half2", "vec2"),
            ("float3", "vec3"),
            ("vec4", "vec4"),
            ("int2", "ivec2"),
            ("short3", "ivec3"),
            ("ushort", "uint"),
            ("uint4", "uvec4"),
            ("bool2", "bvec2"),
            ("bvec3", "bvec3"),
            ("float2x2", "mat2"),
            ("half4x3", "mat4x3"),
            ("mat3", "mat3"),
            ("mat2x4", "mat2x4"),
        ] {
            assert_eq!(type_of(theirs).unwrap().name(), ours);
        }
        for not in ["halfway", "half5", "half1", "float2x", "float2x5", "bool2x2", "vec", "mat", "floaty2", "half22", "int2x2", ""] {
            assert_eq!(type_of(not), None, "{not}");
        }
        // Only words, and not what looks like one.
        assert_eq!(inside("float half2(float halfway) { return halfway; } // half"), "float vec2 (float halfway) { return halfway; }");
        assert_eq!(inside("const half2 a[2] = half2[2](half2(1), half2(2));"), "const vec2  a[2] = vec2 [2](vec2 (1), vec2 (2));");
    }

    #[test]
    fn every_word_stays_in_its_line() {
        let source = "// @name A\r\n/* two\n lines */ uniform shader content;\n\nlayout(color) uniform half4 bg;\n// ends with \\\nhalf4 main(float2 p) {\n\n\
                      return bg *\n content.eval(p); }";
        let ours = translate(source).unwrap().text;
        let line_of = |text: &str, word: &str| text.lines().position(|l| words(l).contains(word)).unwrap();
        // Ours are all in the first line and behind the last one.
        let (theirs, rest) = (source.split_once("content;").unwrap().1, ours.splitn(3, '\n').nth(2).unwrap());
        for word in ["uniform", "return", "bg", "*", "}"] {
            assert_eq!(line_of(rest, word), line_of(theirs, word), "{word}\n{ours}");
        }
        assert!(!ours.contains(['\\', '\r', '#']) && !ours.contains("//") && !words(&ours).contains("layout"), "{ours}");
        // The columns stay too, as long as there is room.
        assert_eq!(inside("half4   a() { return\thalf4(1); }"), "vec4    a() { return vec4 (1); }");
    }

    #[test]
    fn whole_numbers_become_floats_where_one_is_needed() {
        for (theirs, ours) in [
            ("float a = 1;", "float a = 1.;"),
            ("float a = -1, b = 2, d[2];", "float a = -1., b = 2., d[2];"),
            ("float a = 1 + 2;", "float a = float(1 + 2);"),
            ("float a = 0x10;", "float a = float(0x10);"),
            ("int a = 1;", "int a = 1;"),
            ("x = 1; x += 2; p *= 2; c.a = 0;", "x = 1.; x += 2.; p *= 2.; c.a = 0.;"),
            ("x = x * 2 - (1 - p.y) / 3;", "x = x * 2. - (1. - p.y) / 3.;"),
            ("if (x > 0 && 1 < p.x) x = n > 0 ? 1 : x;", "if (x > 0. && 1. < p.x) x = n > 0 ? 1. : x;"),
            ("n = n * 2 + min(n, 3); n %= 4;", "n = n * 2 + min(n, 3); n %= 4;"),
            ("x = float(n) / 2;", "x = float(n) / 2.;"),
            ("p = max(p, 0); x = pow(x, 2); c = mix(c, c, 1);", "p = max(p, 0.); x = pow(x, 2.); c = mix(c, c, 1.);"),
            ("x = smoothstep(0, 1, x); x = length(p) * 2;", "x = smoothstep(0., 1., x); x = length(p) * 2.;"),
            (
                "for (int i = 0; i < 4; i++) x += 1; for (float i = 0; i < 3; i += 1) {}",
                "for (int i = 0; i < 4; i++) x += 1.; for (float i = 0.; i < 3.; i += 1.) {}",
            ),
            (
                "half2x2 m = half2x2(1, 0, 0, 1); p = m * p * 2; x = m[0][1] * 2;",
                "mat2 m = mat2 (1, 0, 0, 1); p = m * p * 2.; x = m[0][1] * 2.;",
            ),
            // What it doesn't know stays.
            ("x = unknown * 2;", "x = unknown * 2;"),
            ("float a[2] = float[2](1, 2);", "float a[2] = float[2](1., 2.);"),
        ] {
            assert_eq!(line(theirs), ours, "{theirs}");
        }
        let own = inside(
            "struct Ray { half2 at; float far, near; };\nfloat cut(float x, int n) { return 1; }\nint cut(int n) { return 1; }\n\
             Ray f() { Ray r = Ray(half2(0), 1, 2); r.far = cut(1, 2) * 3; float cut = 1; { int cut = 2; cut = cut * 2; } cut = cut * 2; return r; }",
        );
        let own = own.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(
            own,
            "struct Ray { vec2 at; float far, near; }; float cut(float x, int n) { return 1.; } int cut(int n) { return 1; } \
             Ray f() { Ray r = Ray(vec2 (0), 1., 2.); r.far = cut(1., 2) * 3.; float cut = 1.; { int cut = 2; cut = cut * 2; } cut = cut * 2.; return r; }"
        );
    }

    #[test]
    fn letters_behind_a_colour_can_be_numbers() {
        assert_eq!(line("p = c.LT; x = c.B; c.xy = c.ga;"), "p = c.xy; x = c.w; c.xy = c.ga;");
        assert_eq!(line("c = x.xxxx; p = p.x.xx * 2; x = x.x;"), "c = vec4(x); p = vec2(p.x) * 2.; x = x;");
        let text =
            translate("half4 main(float2 p) { half4 c = p.xyx1; c = c.000a; c = c.1gb0 * 2; return c.rgb1 + p.yxy1; }").unwrap().text;
        let plain = text.replace(' ', "");
        assert!(plain.contains("vec4swizzle_") && plain.contains("(vec3v){returnvec4(v.x,v.y,v.z,1);}"), "{text}");
        assert!(plain.contains("(floatv){returnvec4(0,0,0,v);}") && plain.contains("(vec2v){returnvec4(1,v.x,v.y,0);}"), "{text}");
        assert!(
            plain.contains("(p.xyx);") && plain.contains("(c.a);") && plain.contains("(c.gb)*2.;") && plain.contains("(c.rgb)+"),
            "{text}"
        );
        // One function for the same letters.
        assert_eq!(text.matches("return vec4(v.x,v.y,v.z,1)").count(), 1, "{text}");
    }

    #[test]
    fn names_that_are_taken_get_new_ones() {
        let source = "uniform float patch;\nuniform float2 filter;\nstruct S { float sample; float bg; };\nconst float time = 1.;\nfloat round(float x) { return x + time; }\n\
                      half4 main(float2 p) { S s = S(patch, 1.); float shared = s.sample, a__b = s.bg, gl_x = filter.x, _left = 1.; float patch_1 = round(shared);\n\
                      return half4(shared + a__b + gl_x + _left + patch_1 + patch); }";
        let t = translate(source).unwrap();
        let all = words(&t.text);
        for bad in ["patch", "filter", "sample", "time", "round", "shared", "a__b", "gl_x", "_left", "main"] {
            assert!(!all.contains(bad), "{bad} in {}", t.text);
        }
        assert!(all.contains("bg") && all.iter().all(|w| !w.contains("__") && !w.starts_with("gl_")), "{}", t.text);
        // The renderer still finds the inputs, and no new name is one that was there.
        let old: Vec<&str> = t.renamed.iter().map(|r| r.1.as_str()).collect();
        assert_eq!(old, ["patch", "filter"]);
        // But one with the name of something that the launcher sets itself doesn't get in its way.
        let renamed =
            |name: &str| translate(&format!("uniform float {name};\nhalf4 main(float2 p) {{ return half4({name}); }}")).unwrap().renamed;
        for ours in ["sk_height", "_offset", "_mouse"] {
            assert!(renamed(ours).is_empty(), "{ours}");
        }
        // All others can be settings.
        for theirs in ["photoAt", "iMouse", "iGlobalTime", "mainImage", "_left"] {
            assert_eq!(renamed(theirs).iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), [theirs]);
        }
        assert!(t.renamed.iter().all(|r| all.contains(r.0.as_str()) && r.0 != "patch_1"), "{:?}", t.renamed);
    }

    #[test]
    fn inputs_mean_what_they_mean_there() {
        let head = "// @image back Photo\nuniform shader content;\nuniform shader back;\nuniform float2 backSize;\nuniform float battery;\nuniform float time;\nuniform half3 iResolution;\n";
        let main = "half4 main(float2 p) { return content.eval(p) + back.eval(p * backSize) + battery + time + iResolution.x; }";
        let t = translate(&format!("{head}{main}")).unwrap().text;
        let all = words(&t);
        assert!(!all.contains("shader") && !all.contains("eval") && !all.contains("back") && !all.contains("backSize"), "{t}");
        assert!(
            t.contains("uniform sampler2D photo;") && t.contains("texture(photo,") && t.contains(PAGE) && t.contains("=battery*.01;"),
            "{t}"
        );
        // Kolahal's time only moves with this line, and the pictures over other apps have nothing behind them.
        assert!(t.contains("=0.;"), "{t}");
        let moving = translate(&format!("// @animated\n// @once 1\n{head}{main}")).unwrap().text;
        assert!(!moving.contains("=0.;") && moving.contains("return vec4(0.);") && !moving.contains(PAGE), "{moving}");
        // A setting with such a name is one.
        assert!(
            !translate("// @param battery 0..1 = 1\nuniform float battery;\nhalf4 main(float2 p) { return half4(battery); }")
                .unwrap()
                .text
                .contains("*.01")
        );
        // Its own function wins.
        let helper = |own: &str| {
            translate(&format!("{own} half4 main(float2 p) {{ return saturate(half4(p, 0, 1)); }}")).unwrap().text.contains("clamp")
        };
        assert!(helper("") && !helper("half4 saturate(half4 c) { return c; }"));
    }

    #[test]
    fn errors_name_the_line() {
        for (source, line, why) in [
            ("\n#define A 1\nhalf4 main(float2 p) { return half4(1); }", "line 2: ", "“#”"),
            ("\n\n\nfloat \u{e9} = 1;", "line 4: ", "“\u{e9}”"),
            ("\"", "line 1: ", ""),
            ("\n@", "line 2: ", ""),
            ("\nuniform colorFilter f;\nhalf4 main(float2 p) { return half4(1); }", "line 2: ", "Android app"),
            ("\r\rhalf4 main(float2 p, half4 c) { return c; }", "line 3: ", "filter"),
            ("\nuniform float x", "line 2: ", "“;”"),
            // Each line makes a function, also when it says the same as the one before.
            (&"uniform shader a;\n".repeat(PICTURES + 1), "line 17: ", "pictures"),
            ("", "", "half4 main(float2 p)"),
            ("float main;", "", "half4 main(float2 p)"),
        ] {
            let e = translate(source).unwrap_err();
            assert!(e.starts_with(line) && e.contains(why), "{source:?}: {e}");
        }
    }

    #[test]
    fn settings_are_read_as_there() {
        let h = header(
            "// @name A\n// @image pic Your photo required\n// @param a 0..20 = 5 Level @follow battery\n// @param b 0..100 = 5 B @follow battery / 20\n\
             // @param c 0..1 = 0 C @follow weather.rain\n// @param d 0..1 = 0 D @follow screen.usual\n// @param e 1..3 = 1 E @follow battery\n\
             // @param f 0..9 = 1 F @follow (day - 1) * 2\n// @param g 0..2 = 0 @follow charging\n// @fps 60",
        );
        assert_eq!((h.problems.len(), h.params.len(), h.fps), (0, 7, Some(30.0)));
        let follow = |i: usize| h.params[i].follow.clone().map(|f| (f.0, (f.1 * 100.0).round()));
        assert_eq!([follow(0), follow(1)], [Some(("battery".into(), 20.0)), Some(("battery".into(), 5.0))]);
        assert_eq!([follow(2), follow(6)], [Some(("weather.rain".into(), 100.0)), Some(("charging".into(), 200.0))]);
        assert_eq!([follow(3), follow(4), follow(5)], [None, None, None]);
        assert_eq!((h.photo.as_deref(), h.needs_photo, h.needs_page, h.draws_alone()), (Some("Your photo"), true, false, false));
        assert!(header("// @text").needs_page && header("// @textual").draws_alone() && header("a // @text").draws_alone());
    }

    /// Whatever is in a file, this ends soon, takes little memory and doesn't stop the program.
    #[test]
    fn hostile_files_end_soon() {
        let main = "half4 main(float2 p) { return half4(1); }\n";
        let mut slowest = (Duration::ZERO, 0);
        let many = |s: &str, n: usize| s.repeat(n);
        // With more of them the file has too many words, and nobody looks at the brackets.
        let deep = |a: &str, b: &str| {
            let text = format!("{main}float x = {}1{};", many(a, 45_000), many(b, 45_000));
            assert!(!translate(&text).is_err_and(|e| e.contains("too large")), "{a}");
            text
        };
        let names: String = (0..60_000).map(|i| format!("a_b_{i} ")).collect();
        let lines: String = (1..700).map(|i| format!("a{}b ", "_".repeat(i))).collect();
        let functions: String = (0..12_000).map(|i| format!("float f(float a) {{ return f({i}); }}\n")).collect();
        let cases = [
            deep("(", ")"),
            deep("f(", ")"),
            deep("a[", "]"),
            deep("float[", "]"),
            deep("half4[", ""),
            deep("void[", "]"),
            deep("-", ""),
            deep("- ", ""),
            deep("{", "}"),
            deep("1?", ":1"),
            deep("x=", ""),
            deep("1?1:", ""),
            format!("{main}float x = 1{};", many("+1", 400_000)),
            format!("{main}void f(float x) {{ x{}; }}", many(".xxx", 200_000)),
            format!("{main}void f(float x) {{ x{}; }}", many(".x1", 90_000)),
            format!("{main}void f(float x[9]) {{ x{}; }}", many("[1]", 90_000)),
            format!("{main}{}", many("layout(", 90_000)),
            format!("{main}{}", many("uniform shader a;", 25_000)),
            format!("{main}uniform shader {}b;", many("a,", 95_000)),
            (0..48_000).map(|i| format!("// @param a{i} 0..1 = 1 A\n")).collect(),
            format!("{main}{names}{lines}"),
            format!("{main}{functions}"),
            format!("{main}{}", many("for(", 60_000)),
            format!("{main}{}", many("struct a{", 60_000)),
            format!("{main}{}", many("float main;", 60_000)),
            format!("{main}uniform float {};", many("a,", 90_000)),
            many("half4 main(", 60_000),
            many("\n", 1_000_000),
            many("/*", 500_000),
            many("\u{1F600}", 250_000),
            many("x", 1_000_000),
            format!("{main}float x = {};", many("9", 1_000_000)),
            format!("{main}float gl_{} = 1;", many("_", 1_000_000)),
            format!("{main}{}", many("if(1)", 60_000)),
            format!("// @param {} 0..1 = 1 A", many("é", 500_000)),
            format!("// @image {}\n{main}", many("語 ", 250_000)),
            format!("// {}", many("@param @follow ", 60_000)),
            many("// @param a 0..1 = 1 @follow b\n", 30_000),
        ];
        for text in &cases {
            let (start, end) = (Instant::now(), text.char_indices().nth(40).map_or(text.len(), |c| c.0));
            let out = translate(text).map_or_else(|e| e.len(), |t| t.text.len());
            header(text);
            let (took, about) = (start.elapsed(), &text[..end]);
            // Alone it takes a tenth of this.
            assert!(took < Duration::from_secs(4), "{took:?} for {about:?}");
            assert!(out < 16 << 20, "{out} bytes for {about:?}");
            slowest = slowest.max((took, out));
        }
        eprintln!("the slowest took {:?} and gave {} bytes", slowest.0, slowest.1);
        // Words that make sense alone, in an order that doesn't. Always the same ones, so that a mistake can be found again.
        let some: Vec<&str> = "half4 float2 float int main ( ) { } [ ] ; , . = + - * / ? : < && ! ++ 1 0 .5 1. 0x 1e9 .rgb1 .x .000r x p c for if while return \
                               struct S uniform shader content .eval layout color const in out patch gl_x a__b saturate max // /* */ \\ # \n \r é 語 \u{1F600} \" \
                               @param @follow @image @text 0..1 a|b = battery required * _left void bool2x2 half2x2"
            .split(' ')
            .collect();
        let mut seed = 1u64;
        for round in 0..20_000 {
            let mut text = String::from(if round % 2 == 0 { "// " } else { "half4 main(float2 p) { " });
            for _ in 0..round % 60 {
                // The generator of Knuth's MMIX.
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                text += some[(seed >> 33) as usize % some.len()];
                text += if seed >> 63 == 0 { " " } else { "" };
            }
            let start = Instant::now();
            header(&text);
            let out = translate(&text).map_or_else(|e| e.len(), |t| t.text.len());
            assert!(out < 20_000 && start.elapsed() < Duration::from_secs(1), "{out} bytes, {:?} for {text:?}", start.elapsed());
        }
        // Every file that is cut off somewhere, and with a word too many or too few.
        let good = "// @animated\nuniform shader content; uniform float time; struct S { float a[2], b; };\nfloat f(S s, float x) { return s.a[1] * 2 + x.xxx.y; }\n\
                    half4 main(float2 p) { S s; half4 c = content.eval(p); for (int i = 0; i < 3; i++) { c += c.rgb1 * f(s, 1) ? 1 : 2; } return c; } // é";
        for (i, _) in good.char_indices() {
            for part in [&good[..i], &good[i..]] {
                header(part);
                let _ = translate(part);
            }
            for with in
                ["(", ")", "{", "}", ";", ".", "[", "]", ",", "=", "1", "?", "struct ", "uniform ", "float ", "for", "\u{e9}", "\\\n", "/*"]
            {
                let _ = translate(&format!("{}{with}{}", &good[..i], &good[i..]));
            }
        }
        let all = tokens(good);
        for i in 0..all.len() {
            let _ = translate(&format!("{}{}", &good[..all[i].at], &good[all[i].at + all[i].text.len()..]));
        }
    }
}
