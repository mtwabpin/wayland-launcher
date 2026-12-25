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
    /// Older versions saved something else as `trying`: they counted every photo, so two of them were enough to refuse a shader.
    #[serde(rename = "unproven")]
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
/// Every start counts a shader before it is compiled, and saves that, since afterwards it may be too late. What runs well is forgotten, and
/// what happens to the rest depends on how the process ends:
/// - by a signal or `quit` (`end`): it is forgotten.
/// - The compositor is gone (`lost`), mostly because the user logs out: what has run well is forgotten, for the rest the count stays.
/// - The graphics card was reset (`reset`): those that were on are counted once more.
/// - In a crash nobody calls anything any more, so the count stays.
///
/// Each function that changes a number says so, because then it has to be saved.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Trying {
    starts: BTreeMap<String, u32>,
    /// Those that this process has compiled. It isn't saved, so all others were counted by earlier ones.
    #[serde(skip)]
    tried: BTreeSet<String>,
    /// Those of them that have run well since they were compiled last.
    #[serde(skip)]
    good: BTreeSet<String>,
    /// The process before this one has ended with a reset of the graphics card.
    #[serde(skip)]
    after_reset: bool,
}

/// What is on a monitor.
#[derive(Clone, Copy, Debug)]
pub struct Shown<'a> {
    /// The shader that is wanted there.
    pub chosen: &'a str,
    /// The one that is there in its place, because it isn't ready or doesn't work.
    pub stand_in: Option<&'a str>,
}

impl<'a> Shown<'a> {
    /// The shader whose pictures are drawn there.
    pub fn drawn(&self) -> &'a str {
        self.stand_in.unwrap_or(self.chosen)
    }
}

/// So long everything has to run before a first bad end is forgotten. Most of what a driver doesn't like shows at once.
const GOOD: Duration = Duration::from_secs(2);
/// After two bad ends or more, a shader needs so much time in which pictures of it are drawn. 2 seconds would prove nothing: one that
/// resets the graphics card after 10 would be forgotten each time, and start again for ever.
const VERY_GOOD: Duration = Duration::from_secs(600);

impl Trying {
    /// For a process that goes on after a reset, with what the one before got from `hand_over`. In it time can't prove enough: whatever
    /// time we choose, there may be a shader that resets the graphics card a little later, and nobody is there to stop it.
    pub fn after_reset(numbers: &str) -> Result<Trying, String> {
        let t: Trying = serde_json::from_str(numbers).map_err(|e| format!("Can't read the numbers from before the reset: {e}"))?;
        Ok(Trying { after_reset: true, ..t })
    }

    /// The numbers for the process that takes the place of this one. The file isn't enough for that, because it may be impossible to save.
    pub fn hand_over(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// It is about to be compiled. Once for each process, however many photos, monitors and new versions of the file there are: they all
    /// end together, so that is one bad end. Only what was forgotten since then counts again, because the file may be another one now.
    pub fn count(&mut self, shader: &str) -> bool {
        self.good.remove(shader);
        let counts = self.tried.insert(shader.into()) || !self.starts.contains_key(shader);
        if counts {
            self.add(shader);
        }
        counts
    }

    /// The same for the one that stands in while another isn't ready or doesn't work. A crash is far more likely the fault of the other
    /// one, so it isn't counted before it has reset the graphics card.
    pub fn count_stand_in(&mut self, shader: &str) -> bool {
        if self.starts.contains_key(shader) {
            return self.count(shader);
        }
        self.tried.insert(shader.into());
        false
    }

    fn add(&mut self, shader: &str) {
        let n = self.starts.entry(shader.into()).or_default();
        *n = n.saturating_add(1);
    }

    /// The user has chosen it and wants to see it, whatever happened before.
    pub fn afresh(&mut self, shader: &str) {
        self.starts.remove(shader);
        self.tried.remove(shader);
        self.good.remove(shader);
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

    /// Everything has run well for `time`, since the last shader was ready. `drawn` says for how long pictures of a shader were drawn,
    /// without the time in which it stood still.
    pub fn ran(&mut self, time: Duration, drawn: impl Fn(&str) -> Duration) -> bool {
        if time > GOOD && self.good.len() < self.tried.len() {
            self.good.clone_from(&self.tried);
        }
        let (good, after_reset) = (&self.good, self.after_reset);
        forget(&mut self.starts, |shader, n| good.contains(shader) && (n < 2 || !after_reset && drawn(shader) > VERY_GOOD))
    }

    /// How long everything has to run until `ran` learns something new. None: nobody has to wait for it. The longer proof needs pictures,
    /// and they come by themselves.
    pub fn next(&self) -> Option<Duration> {
        (self.good.len() < self.tried.len()).then_some(GOOD)
    }

    /// The graphics card was reset while `compiling` was in the compiler and `shown` on the monitors. Those that are most likely to blame
    /// count once more. Together with `count` one reset is enough in the first two seconds, and two later: each of them stops the whole
    /// screen for a moment. False: nobody is to blame, so nothing would ever put an end to it.
    pub fn reset(&mut self, compiling: Option<&str>, shown: &[Shown]) -> bool {
        let blamed = self.to_blame(compiling, shown);
        // For the others this is no bad end, so what this process has counted for them doesn't stay.
        let others: Vec<String> = self.tried.difference(&self.good).filter(|s| !blamed.contains(*s)).cloned().collect();
        others.iter().for_each(|s| self.take_back(s));
        blamed.iter().for_each(|s| self.add(s));
        !blamed.is_empty()
    }

    /// A shader draws its first picture while it is still in the compiler, so that one comes first. Then come those on the monitors that
    /// haven't run well yet, and only then the others there. A plain colour is no shader that anybody counts.
    fn to_blame(&self, compiling: Option<&str>, shown: &[Shown]) -> BTreeSet<String> {
        if let Some(shader) = compiling {
            return [shader.to_string()].into();
        }
        let on: BTreeSet<String> = shown.iter().map(Shown::drawn).filter(|s| self.tried.contains(*s)).map(String::from).collect();
        let new: BTreeSet<String> = on.difference(&self.good).cloned().collect();
        if new.is_empty() { on } else { new }
    }

    /// The opposite of `add`.
    fn take_back(&mut self, shader: &str) {
        if let Some(n) = self.starts.get_mut(shader) {
            *n = n.saturating_sub(1);
        }
        self.starts.retain(|_, n| *n > 0);
    }

    /// The compositor is gone, as after every logout. So that is a clean end for what has run well. If it was gone sooner, nobody knows
    /// why, and the count stays.
    pub fn lost(&mut self) -> bool {
        forget(&mut self.starts, |shader, _| self.good.contains(shader))
    }

    /// A clean end, by a signal or `quit`: whatever this process has tried did no harm. What it refused still may.
    pub fn end(&mut self) -> bool {
        forget(&mut self.starts, |shader, _| self.tried.contains(shader))
    }
}

/// Whether there was any for which `which` is true.
fn forget(starts: &mut BTreeMap<String, u32>, which: impl Fn(&str, u32) -> bool) -> bool {
    let before = starts.len();
    starts.retain(|shader, n| !which(shader, *n));
    starts.len() < before
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn seconds(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn numbers(text: &str) -> Trying {
        serde_json::from_str(text).unwrap()
    }

    /// What the next process finds in the file.
    fn next_start(t: &Trying) -> Trying {
        numbers(&serde_json::to_string(t).unwrap())
    }

    fn starts(t: &Trying) -> u32 {
        t.starts.get("a").copied().unwrap_or(0)
    }

    fn on(chosen: &str) -> Shown<'_> {
        Shown { chosen, stand_in: None }
    }

    /// Everything runs so long, and is drawn all the time.
    fn run(t: &mut Trying, time: u64) -> bool {
        t.ran(seconds(time), |_| seconds(time))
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
        let mut full = numbers(r#"{"a":4294967295}"#);
        assert!(full.count("a") && starts(&full) == u32::MAX);
        // What ran well before it was chosen again is no reason not to wait for the next one.
        let mut t = Trying::default();
        t.count("a");
        run(&mut t, 3);
        t.afresh("a");
        assert!(t.count("b") && t.next() == Some(GOOD));
    }

    #[test]
    fn a_new_version_of_a_proven_file_can_crash_twice_and_not_three_times() {
        let (mut t, mut crashes) = (Trying::default(), 0);
        t.count("a");
        assert!(run(&mut t, 3) && starts(&t) == 0);
        while !t.refuses("a") {
            t.count("a");
            crashes += 1;
            t = next_start(&t);
        }
        assert_eq!(crashes, 2);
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
        assert!(!run(&mut t, 5000) && !t.lost() && !t.end() && t.next().is_none() && t.refuses("a"));
        t.afresh("a");
        assert!(!t.refuses("a") && t.count("a") && starts(&t) == 1);
    }

    #[test]
    fn a_good_start_forgets_one_bad_end() {
        // The first start.
        let mut t = Trying::default();
        t.count("a");
        assert_eq!(t.next(), Some(GOOD));
        assert!(!t.ran(GOOD, |_| GOOD) && run(&mut t, 3) && starts(&t) == 0);
        assert_eq!(t.next(), None, "nothing to wait for");
        // One bad end before. It needs a clean end now, or ten minutes.
        for clean in [true, false] {
            let mut t = numbers(r#"{"a":1}"#);
            t.count("a");
            assert!(!run(&mut t, 3) && starts(&t) == 2 && !t.refuses("a") && t.next().is_none());
            assert!(if clean { t.end() } else { run(&mut t, 601) });
            assert!(starts(&t) == 0 && !next_start(&t).refuses("a"));
        }
        // An end that is neither: then two starts in a row had no good end.
        let mut t = numbers(r#"{"a":1}"#);
        t.count("a");
        run(&mut t, 300);
        assert!(next_start(&t).refuses("a"));
    }

    /// The compositor ends first, and then the wallpaper can only guess why.
    #[test]
    fn logging_out_is_no_crash() {
        let mut t = Trying::default();
        for (time, then) in [(1, 1), (20, 0), (1, 1), (20, 0), (20, 0)] {
            assert!(!t.refuses("a"));
            t.count("a");
            run(&mut t, time);
            t.lost();
            assert_eq!(starts(&t), then, "after {time} seconds");
            t = next_start(&t);
        }
        // A shader that ends the compositor right away looks like that, and mustn't do it at every login.
        for _ in 0..2 {
            t.count("a");
            assert!(!t.lost());
            t = next_start(&t);
        }
        assert!(t.refuses("a"));
        // Only what was compiled a moment ago isn't proven.
        let mut t = numbers(r#"{"a":1,"b":1}"#);
        t.count("a");
        run(&mut t, 3);
        t.count("b");
        assert!(t.lost());
        assert_eq!(serde_json::to_string(&t).unwrap(), r#"{"b":2}"#);
    }

    #[test]
    fn ten_minutes_count_only_with_pictures() {
        let mut t = numbers(r#"{"a":1,"b":1,"c":1}"#);
        t.count("a");
        t.count("b");
        let drawn = |shader: &str| seconds(if shader == "a" { 601 } else { 0 });
        // "b" stood still all the time or was on a monitor that is gone, "c" is from an earlier start and for one that isn't there.
        assert!(t.ran(seconds(5000), drawn));
        assert_eq!((serde_json::to_string(&t).unwrap(), t.next()), (r#"{"b":2,"c":1}"#.into(), None));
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
        let mut t = numbers(r#"{"a":1}"#);
        assert!(!t.answered("a") && starts(&t) == 1);
    }

    /// Nobody is there to stop it: the process starts itself again after each reset. That it gets the numbers from the one before and not
    /// from the file is why nothing is saved here.
    #[test]
    fn resets_of_the_graphics_card_end_soon() {
        for (after, most) in [(1, 1), (10, 2), (500, 2), (660, 2), (100_000, 2)] {
            for bad_ends in 0..2 {
                let (mut t, mut resets) = (Trying::default(), 0);
                (0..bad_ends).for_each(|_| t.add("a"));
                while !t.refuses("a") {
                    // On two monitors, with a photo each.
                    t.count("a");
                    t.count("a");
                    run(&mut t, 3.min(after));
                    run(&mut t, after);
                    assert!(t.reset(None, &[on("a"), on("a")]));
                    t = Trying::after_reset(&t.hand_over()).unwrap();
                    resets += 1;
                    assert!(resets <= most, "a reset {after} seconds after each start, {bad_ends} bad ends before");
                }
            }
        }
        assert!(Trying::after_reset("{").is_err());
    }

    #[test]
    fn a_reset_is_blamed_on_the_most_likely_one() {
        let of = |before: &str, old: &[&str], new: &[&str]| {
            let mut t = numbers(before);
            for s in old {
                t.count(s);
            }
            run(&mut t, 3);
            for s in new {
                t.count(s);
            }
            t
        };
        let reset = |mut t: Trying, compiling: Option<&str>, shown: &[Shown]| (t.reset(compiling, shown), t.hand_over());
        let blamed = |after: &str| (true, after.to_string());
        // "koi" is on, and the first picture of "mine" hangs. That is drawn before it is on any monitor.
        assert_eq!(reset(of("{}", &["koi"], &["mine"]), Some("mine"), &[on("koi")]), blamed(r#"{"mine":2}"#));
        // The same at the start: "koi" has been on for a moment, and "next" waits for the compiler. They have done nothing.
        assert_eq!(reset(of("{}", &[], &["koi", "mine", "next"]), Some("mine"), &[on("koi")]), blamed(r#"{"mine":2}"#));
        // That doesn't make up for what was before.
        assert_eq!(reset(of(r#"{"koi":1}"#, &[], &["koi", "mine"]), Some("mine"), &[on("koi")]), blamed(r#"{"koi":1,"mine":2}"#));
        // Nothing is in the compiler. The one that was on for a moment, or both.
        assert_eq!(reset(of("{}", &["koi"], &["mine"]), None, &[on("koi"), on("mine")]), blamed(r#"{"mine":2}"#));
        assert_eq!(reset(of("{}", &["koi", "mine"], &[]), None, &[on("koi"), on("mine")]), blamed(r#"{"koi":1,"mine":1}"#));
        // One that isn't on any more can't have done it.
        assert_eq!(reset(of("{}", &["koi", "mine"], &[]), None, &[on("koi")]), blamed(r#"{"koi":1}"#));
        // What stands in did it, and not the one that it is there for.
        let mut t = of("{}", &["koi"], &[]);
        t.count_stand_in("ours");
        let instead = |stand_in| Shown { chosen: "mine", stand_in: Some(stand_in) };
        assert_eq!(reset(t.clone(), None, &[on("koi"), instead("ours")]), blamed(r#"{"ours":1}"#));
        assert_eq!(reset(t, None, &[instead("a plain colour")]), (false, "{}".into()));
    }

    #[test]
    fn one_that_stands_in_is_blamed_for_resets_and_not_for_crashes() {
        let mut t = Trying::default();
        for _ in 0..5 {
            assert!(!t.refuses("a") && !t.count_stand_in("a"));
            t = next_start(&t);
        }
        for resets in 0..2 {
            assert!(!t.refuses("a"), "after {resets}");
            t.count_stand_in("a");
            run(&mut t, 700);
            assert!(t.reset(None, &[Shown { chosen: "b", stand_in: Some("a") }]));
            t = Trying::after_reset(&t.hand_over()).unwrap();
        }
        assert!(t.refuses("a"));
        assert_eq!(serde_json::to_string(&t).unwrap(), r#"{"a":3}"#);
    }

    /// Everything that can happen, in every order, however long: it goes on until no step leads to anything new. Next to it is the same
    /// rule in other words: how many starts in a row ended badly.
    #[test]
    fn it_is_refused_after_two_bad_ends_in_a_row_and_never_else() {
        #[derive(Clone, Copy, Debug)]
        enum Now {
            Compiled,
            Mistake,
            Chosen,
            TwoSeconds,
            TenMinutes,
            TenMinutesPaused,
            CleanEnd,
            LoggedOut,
            Crash,
            /// The first picture hangs the graphics card, and that is drawn in the compiler.
            ResetByFirstPicture,
            Reset,
            /// The compositor doesn't survive it, so nobody hands anything over.
            ResetOfAll,
            /// From now on nothing can be saved any more.
            DiskFull,
        }
        use Now::*;
        #[derive(Clone, Debug, Default)]
        struct Rule {
            bad_ends: u32,
            /// The same as the next process finds it, if this one crashes now.
            in_file: u32,
            disk_full: bool,
            after_reset: bool,
            /// By this process.
            compiled: bool,
            /// Has run for two seconds since then.
            good: bool,
            /// A crash isn't its fault any more.
            proven: bool,
        }
        impl Rule {
            fn if_it_ends_badly(&self) -> u32 {
                self.bad_ends + (self.compiled && !self.proven) as u32
            }
            fn ran(&mut self, proven: bool) {
                self.good = self.compiled;
                if self.compiled && (self.bad_ends == 0 || proven) {
                    (self.bad_ends, self.proven) = (0, true);
                }
            }
        }
        let mut seen = BTreeSet::new();
        let mut todo = VecDeque::from([(Trying::default(), "{}".to_string(), Rule::default(), vec![])]);
        while let Some((t, file, rule, story)) = todo.pop_front() {
            assert_eq!(t.refuses("a"), rule.bad_ends >= 2 && !rule.compiled, "{story:?}: {t:?}, {rule:?}");
            if !seen.insert(format!("{t:?} {file} {rule:?}")) {
                continue;
            }
            for now in [
                Compiled, Mistake, Chosen, TwoSeconds, TenMinutes, TenMinutesPaused, CleanEnd, LoggedOut, Crash, ResetByFirstPicture,
                Reset, ResetOfAll, DiskFull,
            ] {
                let (mut t, mut file, mut r) = (t.clone(), file.clone(), rule.clone());
                let changed = match now {
                    Compiled | Mistake | ResetByFirstPicture if t.refuses("a") => continue,
                    // The wallpaper says so only if the shader isn't at work already.
                    Mistake if r.compiled => continue,
                    Compiled => {
                        (r.compiled, r.good, r.proven) = (true, false, false);
                        t.count("a")
                    }
                    Mistake => {
                        // Not even a start, unless there was a bad end before.
                        r.compiled = r.bad_ends > 0;
                        t.count("a") | t.answered("a")
                    }
                    Chosen => {
                        (r.bad_ends, r.compiled, r.good, r.proven) = (0, true, false, false);
                        t.afresh("a");
                        t.count("a")
                    }
                    TwoSeconds => {
                        r.ran(false);
                        run(&mut t, 3)
                    }
                    TenMinutes => {
                        r.ran(!r.after_reset);
                        run(&mut t, 601)
                    }
                    TenMinutesPaused => {
                        r.ran(false);
                        t.ran(seconds(601), |_| seconds(1))
                    }
                    CleanEnd => {
                        r.ran(true);
                        t.end()
                    }
                    LoggedOut => {
                        if r.good {
                            r.ran(true);
                        }
                        t.lost()
                    }
                    ResetByFirstPicture => {
                        (r.compiled, r.proven) = (true, false);
                        r.bad_ends = r.if_it_ends_badly() + 1;
                        r.compiled = false;
                        t.count("a");
                        t.reset(Some("a"), &[])
                    }
                    Reset | ResetOfAll => {
                        r.bad_ends = r.if_it_ends_badly() + r.compiled as u32;
                        // Another one is there in its place then, and is to blame.
                        let stand_in = (!r.compiled).then_some("ours");
                        r.compiled = false;
                        t.reset(None, &[Shown { chosen: "a", stand_in }])
                    }
                    Crash => false,
                    DiskFull => {
                        r.disk_full = true;
                        false
                    }
                };
                if !r.disk_full {
                    r.in_file = r.if_it_ends_badly();
                    if changed {
                        file = serde_json::to_string(&t).unwrap();
                    }
                }
                match now {
                    CleanEnd | LoggedOut | Crash | ResetOfAll => {
                        t = numbers(&file);
                        r = Rule { bad_ends: r.in_file, in_file: r.in_file, disk_full: r.disk_full, ..Rule::default() };
                    }
                    Reset | ResetByFirstPicture => {
                        t = Trying::after_reset(&t.hand_over()).unwrap();
                        r = Rule { after_reset: true, compiled: false, good: false, proven: false, ..r };
                    }
                    _ => {}
                }
                let story = [&story[..], &[now]].concat();
                todo.push_back((t, file, r, story));
            }
        }
        assert!(seen.len() > 50, "only {} states", seen.len());
    }

    /// Nobody may lose a wallpaper that never did any harm. In a life without a crash and without a reset there are only good ends and
    /// logouts. Of two starts in a row that have compiled a shader, one has to have run well for two seconds since then, or ended well.
    /// Then nothing is ever refused, in whatever order the rest happens.
    #[test]
    fn without_a_crash_nothing_is_refused() {
        #[derive(Clone, Copy, Debug)]
        enum Now {
            Compiled(usize),
            Mistake(usize),
            Chosen(usize),
            TwoSeconds,
            TenMinutes,
            CleanEnd,
            LoggedOut,
        }
        use Now::*;
        /// What this start and the one before know of a shader.
        #[derive(Clone, Copy, Debug, Default)]
        struct Life {
            compiled: bool,
            good: bool,
            short_before: bool,
        }
        const SHADERS: [&str; 2] = ["a", "b"];
        let mut seen = BTreeSet::new();
        let mut todo = VecDeque::from([(Trying::default(), [Life::default(); 2], vec![])]);
        while let Some((t, lives, story)) = todo.pop_front() {
            assert!(!SHADERS.iter().any(|s| t.refuses(s)), "{story:?}: {t:?}");
            if !seen.insert(format!("{t:?} {lives:?}")) {
                continue;
            }
            let of_one = [Compiled as fn(usize) -> Now, Mistake, Chosen].into_iter().flat_map(|now| [now(0), now(1)]);
            for now in of_one.chain([TwoSeconds, TenMinutes, CleanEnd, LoggedOut]) {
                let (mut t, mut lives) = (t.clone(), lives);
                match now {
                    Mistake(i) if lives[i].compiled => continue,
                    Compiled(i) | Mistake(i) | Chosen(i) => {
                        if let Chosen(_) = now {
                            t.afresh(SHADERS[i]);
                        }
                        t.count(SHADERS[i]);
                        if let Mistake(_) = now {
                            t.answered(SHADERS[i]);
                        }
                        (lives[i].compiled, lives[i].good) = (true, false);
                    }
                    TwoSeconds | TenMinutes => {
                        run(&mut t, if let TwoSeconds = now { 3 } else { 601 });
                        lives.iter_mut().for_each(|l| l.good = l.compiled);
                    }
                    CleanEnd => {
                        t.end();
                        lives.iter_mut().for_each(|l| l.good = l.compiled);
                    }
                    LoggedOut => drop(t.lost()),
                }
                if let CleanEnd | LoggedOut = now {
                    let short = |l: &Life| l.compiled && !l.good;
                    if lives.iter().any(|l| l.short_before && short(l)) {
                        continue; // Two short ones in a row: not such a life.
                    }
                    lives = lives.map(|l| Life { short_before: if l.compiled { short(&l) } else { l.short_before }, ..Life::default() });
                    t = next_start(&t);
                }
                todo.push_back((t, lives, [&story[..], &[now]].concat()));
            }
        }
        assert!(seen.len() > 100, "only {} states", seen.len());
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
        // What the older versions counted was something else, but nothing is wrong with the rest of the file.
        std::fs::write(&path, r#"{"all":{"shader":"rain"},"trying":{"rain":2}}"#).unwrap();
        let mut s = Saved::load(&path);
        assert!(s.any() && !s.trying.refuses("rain"));
        s.trying.count("rain");
        s.save(&path).unwrap();
        assert_eq!(Saved::load(&path).trying, numbers(r#"{"rain":1}"#));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
