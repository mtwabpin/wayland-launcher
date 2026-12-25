//! What the wallpaper process remembers between two starts, in the state folder.
use launcher_core::{config::Power, entry::clean, paths, theme::Theme};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    /// As for `Gallery::find`, or "off".
    pub shader: String,
    #[serde(default)]
    pub params: BTreeMap<String, f32>,
    #[serde(default)]
    pub photo: Option<PathBuf>,
}

impl Choice {
    pub fn off(&self) -> bool {
        self.shader == "off"
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// For every monitor without a choice of its own. None: the user never chose a wallpaper.
    pub all: Option<Choice>,
    /// By the monitor's name, such as "eDP-1".
    pub monitors: BTreeMap<String, Choice>,
    pub theme: Option<Theme>,
    pub power: Power,
    /// The user wants pictures that stand still.
    pub still: bool,
    pub trying: Trying,
}

impl Saved {
    pub fn path() -> PathBuf {
        paths::state().join("wallpaper.json")
    }

    /// Nothing saved yet and an unreadable file both give the defaults.
    pub fn load(path: &Path) -> Saved {
        std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    /// For the wallpaper process, the only one that writes this file. One that can't be read is put aside, because the next `save` would
    /// replace it and with it everything the user has chosen. Then there is a text that says so.
    pub fn open(path: &Path) -> (Saved, Option<String>) {
        let why = match std::fs::read(path) {
            Ok(text) => match serde_json::from_slice(&text) {
                Ok(saved) => return (saved, None),
                Err(e) => clean(&e.to_string()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Saved::default(), None),
            Err(e) => crate::why(&e),
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let aside = path.with_file_name(format!("wallpaper-damaged-{now}.json"));
        let where_to = match std::fs::rename(path, &aside) {
            Ok(()) => format!("The old file is {}.", aside.display()),
            Err(e) => format!("The old file can't be put aside: {}.", crate::why(&e)),
        };
        (Saved::default(), Some(format!("The settings of the wallpaper can't be read ({why}), so they start afresh. {where_to}")))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let part = path.with_extension("part");
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().unwrap_or(Path::new("/")))?;
            std::fs::write(&part, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(&part, path)
        };
        write().map_err(|e| format!("Can't save the wallpaper settings in {}: {}", path.display(), crate::why(&e)))
    }

    pub fn wanted(&self, monitor: &str) -> Option<&Choice> {
        self.monitors.get(monitor).or(self.all.as_ref()).filter(|c| !c.off())
    }

    /// Whether any monitor has a wallpaper, so whether the process is needed.
    pub fn any(&self) -> bool {
        self.all.iter().chain(self.monitors.values()).any(|c| !c.off())
    }
}

/// Counts for each shader how many starts in a row ended badly with it. One that takes the wallpaper down twice stays off, or the computer
/// would crash at every login.
///
/// Every start counts a shader before it is compiled, and saves that, since afterwards it may be too late. What runs well is forgotten.
/// Each function that changes a number says so, because then it has to be saved.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Trying {
    starts: BTreeMap<String, u32>,
    /// Those that this process has counted. It isn't saved, so all others were counted by earlier ones.
    #[serde(skip)]
    tried: BTreeSet<String>,
}

/// So long a shader has to run before a first bad end is forgotten. Most of what a driver doesn't like shows at once.
const GOOD: Duration = Duration::from_secs(2);
/// The same after two bad ends or more. In 2 seconds it could prove nothing: a shader that resets the graphics card after 10 would be
/// forgotten each time, and start again for ever.
const VERY_GOOD: Duration = Duration::from_secs(600);

impl Trying {
    /// It is about to be compiled. Once for each process, however many photos, monitors and new versions of the file there are: they all
    /// end together, so that is one bad end.
    pub fn count(&mut self, shader: &str) -> bool {
        let first = self.tried.insert(shader.into());
        if first {
            self.add(shader);
        }
        first
    }

    fn add(&mut self, shader: &str) {
        let n = self.starts.entry(shader.into()).or_default();
        *n = n.saturating_add(1);
    }

    /// The user has chosen it and wants to see it, whatever happened before.
    pub fn afresh(&mut self, shader: &str) {
        self.starts.remove(shader);
        self.tried.remove(shader);
    }

    /// It took the wallpaper down twice, and this process hasn't touched it.
    pub fn refuses(&self, shader: &str) -> bool {
        self.starts.get(shader).is_some_and(|n| *n >= 2) && !self.tried.contains(shader)
    }

    /// It has a mistake, so there is an answer and no crash. That says nothing about what happened before.
    pub fn answered(&mut self, shader: &str) -> bool {
        let forget = self.starts.get(shader) == Some(&1) && self.tried.remove(shader);
        forget && self.starts.remove(shader).is_some()
    }

    /// All monitors that show something have run well for this long. `on` says whether a shader is on one of them.
    pub fn ran(&mut self, time: Duration, on: impl Fn(&str) -> bool) -> bool {
        let before = self.starts.len();
        let tried = &self.tried;
        self.starts.retain(|shader, n| !tried.contains(shader) || needs(*n, on(shader)).is_none_or(|t| time <= t));
        self.starts.len() < before
    }

    /// How long they have to run until `ran` forgets something. None: never, so nobody has to wait for it.
    pub fn next(&self, on: impl Fn(&str) -> bool) -> Option<Duration> {
        self.starts.iter().filter(|(shader, _)| self.tried.contains(*shader)).filter_map(|(shader, n)| needs(*n, on(shader))).min()
    }

    /// The graphics card was reset while these were on, and the process starts again. Together with `count` one reset is enough in the
    /// first two seconds, and two later: each of them stops the whole screen for a moment.
    pub fn reset(&mut self, shaders: BTreeSet<&str>) {
        shaders.into_iter().for_each(|s| self.add(s));
    }

    /// A clean end, by a signal or `quit`: whatever this process has tried did no harm. What it refused still may.
    pub fn end(&mut self) -> bool {
        let before = self.starts.len();
        self.starts.retain(|shader, _| !self.tried.contains(shader));
        self.starts.len() < before
    }
}

/// How long a shader with so many starts has to run well. One that isn't on proves nothing by that.
fn needs(starts: u32, on: bool) -> Option<Duration> {
    match starts {
        0 | 1 => Some(GOOD),
        _ => on.then_some(VERY_GOOD),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// What the next process finds.
    fn next_start(t: &Trying) -> Trying {
        serde_json::from_str(&serde_json::to_string(t).unwrap()).unwrap()
    }

    fn starts(t: &Trying) -> u32 {
        t.starts.get("a").copied().unwrap_or(0)
    }

    #[test]
    fn a_start_counts_a_shader_once() {
        let mut t = Trying::default();
        // Two photos on two monitors, and then a new version of the file.
        assert_eq!([t.count("a"), t.count("a"), t.count("b"), t.count("a")], [true, false, true, false]);
        assert_eq!(serde_json::to_string(&t).unwrap(), r#"{"a":1,"b":1}"#);
        // Chosen again, it is as if nothing had been.
        t.afresh("a");
        assert_eq!((starts(&t), t.count("a"), starts(&t)), (0, true, 1));
        let mut full: Trying = serde_json::from_str(r#"{"a":4294967295}"#).unwrap();
        assert!(full.count("a") && starts(&full) == u32::MAX);
    }

    #[test]
    fn two_bad_ends_in_a_row_keep_it_off() {
        let mut t = Trying::default();
        for _ in 0..2 {
            assert!(!t.refuses("a"));
            t.count("a");
            // It is at work now, and stays so whatever else happens in this process.
            assert!(!t.refuses("a"));
            t = next_start(&t);
        }
        assert!(t.refuses("a") && !t.refuses("b"));
        // Neither time nor a clean end changes that, only the user.
        assert!(!t.ran(seconds(5000), |_| true) && !t.end() && t.next(|_| true).is_none() && t.refuses("a"));
        t.afresh("a");
        assert!(!t.refuses("a") && t.count("a") && starts(&t) == 1);
    }

    #[test]
    fn a_good_start_forgets_one_bad_end() {
        // The first start.
        let mut t = Trying::default();
        t.count("a");
        assert_eq!(t.next(|_| true), Some(GOOD));
        assert!(!t.ran(GOOD, |_| true) && t.ran(GOOD + seconds(1), |_| true) && starts(&t) == 0);
        assert_eq!(t.next(|_| true), None, "nothing to wait for");
        // One bad end before. It needs a clean end now, or ten minutes.
        for clean in [true, false] {
            let mut t: Trying = serde_json::from_str(r#"{"a":1}"#).unwrap();
            t.count("a");
            assert!(!t.ran(seconds(3), |_| true) && starts(&t) == 2 && !t.refuses("a"));
            assert_eq!(t.next(|_| true), Some(VERY_GOOD));
            assert!(if clean { t.end() } else { t.ran(seconds(601), |_| true) });
            assert!(starts(&t) == 0 && !next_start(&t).refuses("a"));
        }
        // An end that is neither: then two starts in a row had no good end.
        let mut t: Trying = serde_json::from_str(r#"{"a":1}"#).unwrap();
        t.count("a");
        t.ran(seconds(300), |_| true);
        assert!(next_start(&t).refuses("a"));
    }

    #[test]
    fn ten_minutes_prove_nothing_about_one_that_is_not_on() {
        let mut t: Trying = serde_json::from_str(r#"{"a":1,"b":1,"c":1}"#).unwrap();
        t.count("a");
        t.count("b");
        let on = |shader: &str| shader == "a";
        // "b" was on a monitor that is gone, "c" is from an earlier start and for one that isn't there.
        assert!(t.ran(seconds(601), on));
        assert_eq!((serde_json::to_string(&t).unwrap(), t.next(on)), (r#"{"b":2,"c":1}"#.into(), None));
        assert!(t.end());
        assert_eq!(serde_json::to_string(&t).unwrap(), r#"{"c":1}"#);
    }

    #[test]
    fn a_mistake_in_the_file_is_no_crash() {
        let mut t = Trying::default();
        t.count("a");
        assert!(t.answered("a") && starts(&t) == 0 && !t.answered("a"));
        // The next compile is one as any other.
        assert!(t.count("a") && starts(&t) == 1);
        // It doesn't make up for a crash.
        let mut t = next_start(&t);
        t.count("a");
        assert!(!t.answered("a") && starts(&t) == 2);
        // And what an earlier start counted isn't an answer to this one.
        let mut t: Trying = serde_json::from_str(r#"{"a":1}"#).unwrap();
        assert!(!t.answered("a") && starts(&t) == 1);
    }

    /// Nobody is there to stop it: the process starts itself again after each reset.
    #[test]
    fn resets_of_the_graphics_card_end_soon() {
        for (after, most) in [(1, 1), (10, 2), (500, 2)] {
            for bad_ends in 0..2 {
                let (mut t, mut resets) = (Trying::default(), 0);
                (0..bad_ends).for_each(|_| t.add("a"));
                while !t.refuses("a") {
                    // On two monitors, with a photo each.
                    t.count("a");
                    t.count("a");
                    t.ran(seconds(after), |_| true);
                    t.reset(["a"].into());
                    t = next_start(&t);
                    resets += 1;
                    assert!(resets <= most, "a reset {after} seconds after each start, {bad_ends} bad ends before");
                }
            }
        }
    }

    /// Everything that can happen, in every order of seven steps, next to the same rule in other words: how many starts in a row ended
    /// badly.
    #[test]
    fn it_is_refused_after_two_bad_ends_in_a_row_and_never_else() {
        #[derive(Clone, Copy, Debug)]
        enum Now {
            Compiled,
            Mistake,
            Chosen,
            TwoSeconds,
            TenMinutes,
            CleanEnd,
            BadEnd,
        }
        use Now::*;
        #[derive(Clone, Copy, Default)]
        struct Rule {
            bad_ends: u32,
            /// By this process.
            compiled: bool,
            proven: bool,
        }
        fn go_on(t: &Trying, rule: Rule, story: &mut Vec<Now>) {
            assert_eq!(t.refuses("a"), rule.bad_ends >= 2 && !rule.compiled, "{story:?}");
            if story.len() == 7 {
                return;
            }
            for now in [Compiled, Mistake, Chosen, TwoSeconds, TenMinutes, CleanEnd, BadEnd] {
                let (mut t, mut r) = (t.clone(), rule);
                match now {
                    Compiled | Mistake if t.refuses("a") => continue,
                    // The wallpaper says so only if the shader isn't at work already.
                    Mistake if r.compiled => continue,
                    Compiled => {
                        t.count("a");
                        r.compiled = true;
                    }
                    Mistake => {
                        t.count("a");
                        t.answered("a");
                        // Not even a start, unless there was a bad end before.
                        r.compiled = r.bad_ends > 0;
                    }
                    Chosen => {
                        t.afresh("a");
                        t.count("a");
                        r = Rule { bad_ends: 0, compiled: true, proven: false };
                    }
                    TwoSeconds => {
                        t.ran(seconds(3), |_| true);
                        r.proven |= r.compiled && r.bad_ends == 0;
                    }
                    TenMinutes => {
                        t.ran(seconds(601), |_| true);
                        r = if r.compiled { Rule { bad_ends: 0, compiled: true, proven: true } } else { r };
                    }
                    CleanEnd => {
                        t.end();
                        t = next_start(&t);
                        r = Rule { bad_ends: if r.compiled { 0 } else { r.bad_ends }, ..Rule::default() };
                    }
                    BadEnd => {
                        t = next_start(&t);
                        r = Rule { bad_ends: r.bad_ends + (r.compiled && !r.proven) as u32, ..Rule::default() };
                    }
                }
                story.push(now);
                go_on(&t, r, story);
                story.pop();
            }
        }
        go_on(&Trying::default(), Rule::default(), &mut vec![]);
    }

    #[test]
    fn survives_a_restart_and_a_broken_file() {
        let path = std::env::temp_dir().join(format!("saved-{}/wallpaper.json", std::process::id()));
        let mut s = Saved::load(&path);
        assert_eq!((&s, s.any()), (&Saved::default(), false));
        s.all = Some(Choice { shader: "koi".into(), params: [("speed".into(), 0.5)].into(), photo: None });
        s.monitors.insert("DP-1".into(), Choice { shader: "off".into(), ..Choice::default() });
        s.save(&path).unwrap();
        let s = Saved::load(&path);
        assert_eq!((s.wanted("eDP-1").unwrap().params["speed"], s.wanted("DP-1"), s.any()), (0.5, None, true));
        std::fs::write(&path, "{\"all\": 5").unwrap();
        assert_eq!(Saved::load(&path), Saved::default());
        // The process that writes to it puts such a file aside first.
        let (s, why) = Saved::open(&path);
        let why = why.unwrap();
        let aside = std::fs::read_dir(path.parent().unwrap()).unwrap().next().unwrap().unwrap().path();
        assert!(s == Saved::default() && !path.exists() && why.contains(&aside.display().to_string()), "{why}");
        assert_eq!(std::fs::read_to_string(aside).unwrap(), "{\"all\": 5");
        assert_eq!(Saved::open(&path), (Saved::default(), None), "no file is no mistake");
        std::fs::write(&path, "{\"new\": 5}").unwrap(); // from a later version
        assert_eq!(Saved::load(&path), Saved::default());
        // From an earlier one, whose themes had fewer colours. A missing one isn't black.
        std::fs::write(&path, r#"{"all":{"shader":"koi"},"theme":{"name":"old","light":false,"bg":1118481}}"#).unwrap();
        let s = Saved::load(&path);
        assert_eq!(
            (s.all.map(|c| c.shader), s.theme),
            (Some("koi".into()), Some(Theme { name: "old".into(), bg: 0x111111, ..Theme::default() }))
        );
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
