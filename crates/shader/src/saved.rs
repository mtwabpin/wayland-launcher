//! What the wallpaper process remembers between two starts, in the state folder.
use launcher_core::{config::Power, entry::clean, ipc::Wallpaper, paths, theme::Theme};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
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
    /// What the user lets follow a value, by setting, as `Follow::read` takes it. An empty text: nothing, whatever the file says.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub follow: BTreeMap<String, String>,
}

impl Choice {
    pub fn off(&self) -> bool {
        self.shader == "off"
    }

    /// For the wallpaper: show this, on one monitor or on all.
    pub fn message(self, output: Option<String>) -> Wallpaper {
        let Choice { shader, params, photo, follow } = self;
        Wallpaper::Set { output, shader, params, photo, follow }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// For every monitor without a choice of its own. None: the user never chose a wallpaper.
    pub all: Option<Choice>,
    /// By the monitor's name, such as "eDP-1".
    pub monitors: BTreeMap<String, Choice>,
    /// What plugins said last, and only what a shader follows: after a start it can take long until they say something again.
    pub values: BTreeMap<String, f32>,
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
        paths::read(path, paths::OURS).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    /// For the wallpaper process, the only one that writes this file. One that can't be read is put aside, because the next `save` would
    /// replace it and with it everything the user has chosen. Then there is a text that says so.
    pub fn open(path: &Path) -> (Saved, Option<String>) {
        let why = match paths::read(path, paths::OURS) {
            Ok(text) => match serde_json::from_str(&text) {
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
        self.write(path, false)
    }
    /// The same, and a power cut right after it can't take it back any more, once the folder is on the disk as well.
    pub fn save_on_disk(&self, path: &Path) -> Result<(), String> {
        self.write(path, true)?;
        launcher_core::saved::undo::sync(path.parent().unwrap_or(Path::new("/")))
    }
    fn write(&self, path: &Path, on_disk: bool) -> Result<(), String> {
        let part = path.with_extension("part");
        let write = || -> std::io::Result<()> {
            paths::private(path.parent().unwrap_or(Path::new("/")))?;
            // Nobody else needs to know which photo is on, or how much there is to do.
            let _ = std::fs::remove_file(&part);
            let mut file = std::fs::File::options().write(true).create_new(true).mode(0o600).open(&part)?;
            file.write_all(&serde_json::to_vec_pretty(self)?)?;
            if on_disk {
                file.sync_all()?;
            }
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

/// Counts for each shader how many bad ends the wallpaper had with it since the last good one. After two of them it stays off, or the
/// computer would crash at every login.
///
/// Every start counts a shader in advance, before it is compiled, and saves that, since afterwards it may be too late. After two good
/// seconds it takes back this one count, and never more: what earlier starts have left stays. What happens to that depends on how the
/// process ends:
/// - by a signal or `quit` (`end`): it is cleared.
/// - The compositor is gone (`lost`), mostly because the user logs out: the same for what has run well. For the rest the count stays.
/// - The graphics card was reset (`reset`): one more for the shader that did it.
/// - In a crash nobody calls anything any more, so the numbers are as they were saved last.
///
/// Ten minutes with pictures clear it as well, because some computers are never switched off.
///
/// Each function that changes a number says so, because then it has to be saved.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Trying {
    bad_ends: BTreeMap<String, u32>,
    /// Those that this process has compiled. It isn't saved, so all others are from earlier ones.
    #[serde(skip)]
    tried: BTreeSet<String>,
    /// Those of them that are counted in advance: they haven't run well yet since they were compiled last.
    #[serde(skip)]
    counted: BTreeSet<String>,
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

/// So long everything has to run until a start takes back its count. Most of what a driver doesn't like shows at once.
const GOOD: Duration = Duration::from_secs(2);
/// In so much time with pictures of it, a shader clears what earlier starts have left. 2 seconds would prove nothing: one that resets the
/// graphics card after 10 would be cleared each time, and start again for ever.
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

    /// It is about to be compiled. Once, however many photos, monitors and new versions of the file there are: they all end together, so
    /// that is one bad end. After two good seconds the next version counts again.
    pub fn count(&mut self, shader: &str) -> bool {
        self.tried.insert(shader.into());
        let first = self.counted.insert(shader.into());
        if first {
            self.add(shader);
        }
        first
    }

    /// The same for the one that stands in while another isn't ready or doesn't work. It isn't counted in advance, because a crash is far
    /// more likely the fault of the other one. Only a reset counts against it.
    pub fn stand_in(&mut self, shader: &str) {
        self.tried.insert(shader.into());
    }

    fn add(&mut self, shader: &str) {
        let n = self.bad_ends.entry(shader.into()).or_default();
        *n = n.saturating_add(1);
    }

    /// The user has chosen it and wants to see it, whatever happened before.
    pub fn afresh(&mut self, shader: &str) {
        self.bad_ends.remove(shader);
        self.tried.remove(shader);
        self.counted.remove(shader);
    }

    /// It took the wallpaper down twice, and this process hasn't touched it.
    pub fn refuses(&self, shader: &str) -> bool {
        self.bad_ends.get(shader).is_some_and(|n| *n >= 2) && !self.tried.contains(shader)
    }

    /// It has a mistake, so there is an answer and no crash. That is as if nobody had tried it.
    pub fn answered(&mut self, shader: &str) -> bool {
        self.tried.remove(shader);
        let counted = self.counted.remove(shader);
        if counted {
            self.take_back(shader);
        }
        counted
    }

    /// Everything has run well for `time`, since the last shader was ready. `drawn` says for how long pictures of a shader were drawn,
    /// without the time in which it stood still.
    pub fn ran(&mut self, time: Duration, drawn: impl Fn(&str) -> Duration) -> bool {
        let good = if time > GOOD { std::mem::take(&mut self.counted) } else { BTreeSet::new() };
        good.iter().for_each(|s| self.take_back(s));
        let proven = |shader: &str| !self.after_reset && self.has_run_well(shader) && drawn(shader) > VERY_GOOD;
        let proven: Vec<String> = self.bad_ends.keys().filter(|s| proven(s)).cloned().collect();
        self.clear(&proven) || !good.is_empty()
    }

    /// How long everything has to run until `ran` learns something new. None: nobody has to wait for it. The longer proof needs pictures,
    /// and they come by themselves.
    pub fn next(&self) -> Option<Duration> {
        (!self.counted.is_empty()).then_some(GOOD)
    }

    fn has_run_well(&self, shader: &str) -> bool {
        self.tried.contains(shader) && !self.counted.contains(shader)
    }

    /// The graphics card was reset while `compiling` was in the compiler and `shown` on the monitors. Those that are most likely to blame
    /// count once more. Together with `count` one reset is enough in the first two seconds, and two later: each of them stops the whole
    /// screen for a moment. False: nobody is to blame, so nothing would ever put an end to it.
    pub fn reset(&mut self, compiling: Option<&str>, shown: &[Shown]) -> bool {
        let blamed = self.to_blame(compiling, shown);
        // For the others this is no bad end.
        let others: Vec<String> = self.counted.difference(&blamed).cloned().collect();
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
        let new: BTreeSet<String> = on.intersection(&self.counted).cloned().collect();
        if new.is_empty() { on } else { new }
    }

    /// The opposite of `add`.
    fn take_back(&mut self, shader: &str) {
        if let Some(n) = self.bad_ends.get_mut(shader) {
            *n = n.saturating_sub(1);
        }
        self.bad_ends.retain(|_, n| *n > 0);
    }

    /// The compositor is gone, as after every logout. So that is a good end for what has run well. If it was gone sooner, nobody knows
    /// why, and the count stays.
    pub fn lost(&mut self) -> bool {
        let good: Vec<String> = self.tried.difference(&self.counted).cloned().collect();
        self.clear(&good)
    }

    /// A good end, by a signal or `quit`: whatever this process has tried did no harm. What it refused still may.
    pub fn end(&mut self) -> bool {
        let all: Vec<String> = self.tried.iter().cloned().collect();
        self.clear(&all)
    }

    /// Whether there was anything to clear.
    fn clear(&mut self, shaders: &[String]) -> bool {
        shaders.iter().filter(|s| self.bad_ends.remove(*s).is_some()).count() > 0
    }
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

    fn bad_ends(t: &Trying) -> u32 {
        t.bad_ends.get("a").copied().unwrap_or(0)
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
        assert_eq!((bad_ends(&t), t.count("a"), bad_ends(&t)), (0, true, 1));
        let mut full = numbers(r#"{"a":4294967295}"#);
        assert!(full.count("a") && bad_ends(&full) == u32::MAX);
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
        assert!(run(&mut t, 3) && bad_ends(&t) == 0);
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
        assert!(!t.refuses("a") && t.count("a") && bad_ends(&t) == 1);
    }

    #[test]
    fn a_good_start_takes_back_its_own_count_and_no_other() {
        // The first start.
        let mut t = Trying::default();
        t.count("a");
        assert_eq!(t.next(), Some(GOOD));
        assert!(!t.ran(GOOD, |_| GOOD) && run(&mut t, 3) && bad_ends(&t) == 0);
        assert_eq!(t.next(), None, "nothing to wait for");
        // One bad end before. It needs a good end now, or ten minutes.
        for how in 0..3 {
            let mut t = numbers(r#"{"a":1}"#);
            t.count("a");
            assert!(bad_ends(&t) == 2 && run(&mut t, 3) && bad_ends(&t) == 1 && t.next().is_none());
            assert!([t.clone().end(), t.clone().lost(), run(&mut t, 601)][how]);
            assert_eq!(bad_ends(&t), 0);
        }
        // Crashes after that count neither for it nor against it. Mostly it isn't its fault: the power goes, or the memory was needed.
        let mut t = numbers(r#"{"a":1}"#);
        for _ in 0..5 {
            assert!(!t.refuses("a") && t.count("a"));
            run(&mut t, 300);
            t = next_start(&t);
        }
        t.count("a");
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
            assert_eq!(bad_ends(&t), then, "after {time} seconds");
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
        assert!(t.ran(seconds(3), |_| seconds(3)) && t.ran(seconds(5000), drawn));
        assert_eq!((serde_json::to_string(&t).unwrap(), t.next()), (r#"{"b":1,"c":1}"#.into(), None));
        assert!(t.end());
        assert_eq!(serde_json::to_string(&t).unwrap(), r#"{"c":1}"#);
    }

    #[test]
    fn a_mistake_in_the_file_is_no_crash() {
        let mut t = Trying::default();
        t.count("a");
        assert!(t.answered("a") && bad_ends(&t) == 0 && !t.answered("a"));
        // The next compile is one as any other.
        assert!(t.count("a") && bad_ends(&t) == 1);
        // It doesn't make up for a crash.
        let mut t = next_start(&t);
        t.count("a");
        assert!(t.answered("a") && bad_ends(&t) == 1 && !t.end() && !t.lost() && bad_ends(&t) == 1);
        // And what an earlier start counted isn't an answer to this one.
        let mut t = numbers(r#"{"a":1}"#);
        assert!(!t.answered("a") && bad_ends(&t) == 1);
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
        t.stand_in("ours");
        let instead = |stand_in| Shown { chosen: "mine", stand_in: Some(stand_in) };
        assert_eq!(reset(t.clone(), None, &[instead("ours")]), blamed(r#"{"ours":1}"#));
        assert_eq!(reset(t, None, &[instead("a plain colour")]), (false, "{}".into()));
    }

    #[test]
    fn one_that_stands_in_is_blamed_for_resets_and_not_for_crashes() {
        let mut t = Trying::default();
        for _ in 0..5 {
            assert!(!t.refuses("a"));
            t.stand_in("a");
            t = next_start(&t);
        }
        for resets in 0..2 {
            assert!(!t.refuses("a"), "after {resets}");
            t.stand_in("a");
            run(&mut t, 700);
            assert!(t.reset(None, &[Shown { chosen: "b", stand_in: Some("a") }]));
            t = Trying::after_reset(&t.hand_over()).unwrap();
        }
        assert!(t.refuses("a"));
        assert_eq!(serde_json::to_string(&t).unwrap(), r#"{"a":2}"#);
    }

    /// Everything that can happen, in every order, however long: it goes on until no step leads to anything new. Next to it is the same
    /// rule in other words: how many bad ends there were since the last good one.
    #[test]
    fn it_is_refused_after_two_bad_ends_and_never_else() {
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
                        (r.compiled, r.good) = (true, false);
                        t.count("a")
                    }
                    Mistake => t.count("a") | t.answered("a"),
                    Chosen => {
                        (r.bad_ends, r.compiled, r.good) = (0, true, false);
                        t.afresh("a");
                        t.count("a")
                    }
                    TwoSeconds | TenMinutes | TenMinutesPaused => {
                        r.good = r.compiled;
                        if let (TenMinutes, true, false) = (now, r.compiled, r.after_reset) {
                            r.bad_ends = 0;
                        }
                        match now {
                            TwoSeconds => run(&mut t, 3),
                            TenMinutes => run(&mut t, 601),
                            _ => t.ran(seconds(601), |_| seconds(1)),
                        }
                    }
                    CleanEnd | LoggedOut => {
                        let clean = matches!(now, CleanEnd);
                        if r.good || clean && r.compiled {
                            (r.bad_ends, r.good) = (0, true);
                        }
                        if clean { t.end() } else { t.lost() }
                    }
                    ResetByFirstPicture => {
                        (r.bad_ends, r.compiled) = (r.bad_ends + 2, false);
                        t.count("a");
                        t.reset(Some("a"), &[])
                    }
                    Reset | ResetOfAll => {
                        // If it isn't on, another one is there in its place, and is to blame.
                        let stand_in = (!r.compiled).then_some("ours");
                        r.bad_ends += if !r.compiled { 0 } else { 1 + !r.good as u32 };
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
                    r.in_file = r.bad_ends + (r.compiled && !r.good) as u32;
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
                        r = Rule { after_reset: true, compiled: false, good: false, ..r };
                    }
                    _ => {}
                }
                let story = [&story[..], &[now]].concat();
                todo.push_back((t, file, r, story));
            }
        }
        assert!(seen.len() > 50, "only {} states", seen.len());
    }

    /// Nobody may lose a wallpaper that does no harm. Two things speak against a shader: an end of any kind before it has run well for two
    /// seconds, and a reset of the graphics card while it was on. If there was only one of them since the last good end, it isn't refused,
    /// in whatever order the rest happens. The rest is everything else: any number of crashes and power cuts later than that, resets by the
    /// first picture of another shader, and all that is done with the other one.
    #[test]
    fn nothing_is_refused_for_one_bad_end() {
        #[derive(Clone, Copy, Debug)]
        enum Now {
            Compiled(usize),
            Mistake(usize),
            Chosen(usize),
            ResetByFirstPicture(usize),
            TwoSeconds,
            TenMinutes,
            CleanEnd,
            LoggedOut,
            PowerCut,
            Reset,
        }
        use Now::*;
        #[derive(Clone, Copy, Debug, Default)]
        struct Life {
            compiled: bool,
            good: bool,
            /// So much speaks against it. More than two is as bad as two.
            against: u32,
        }
        const SHADERS: [&str; 2] = ["a", "b"];
        let mut seen = BTreeSet::new();
        let mut todo = VecDeque::from([(Trying::default(), [Life::default(); 2], vec![])]);
        while let Some((t, lives, story)) = todo.pop_front() {
            for (shader, life) in SHADERS.into_iter().zip(lives) {
                assert!(life.against >= 2 || !t.refuses(shader), "{shader} after {story:?}: {t:?}");
            }
            if !seen.insert(format!("{t:?} {lives:?}")) {
                continue;
            }
            let of_one = [Compiled as fn(usize) -> Now, Mistake, Chosen, ResetByFirstPicture].into_iter().flat_map(|now| [now(0), now(1)]);
            for now in of_one.chain([TwoSeconds, TenMinutes, CleanEnd, LoggedOut, PowerCut, Reset]) {
                let (mut t, mut lives) = (t.clone(), lives);
                match now {
                    Compiled(i) | Mistake(i) | ResetByFirstPicture(i) if t.refuses(SHADERS[i]) => continue,
                    Mistake(i) if lives[i].compiled => continue,
                    Mistake(i) => {
                        t.count(SHADERS[i]);
                        t.answered(SHADERS[i]);
                    }
                    Compiled(i) => {
                        t.count(SHADERS[i]);
                        (lives[i].compiled, lives[i].good) = (true, false);
                    }
                    Chosen(i) => {
                        t.afresh(SHADERS[i]);
                        t.count(SHADERS[i]);
                        lives[i] = Life { compiled: true, ..Life::default() };
                    }
                    TwoSeconds | TenMinutes => {
                        run(&mut t, if let TwoSeconds = now { 3 } else { 601 });
                        lives.iter_mut().for_each(|l| l.good = l.compiled);
                    }
                    CleanEnd => {
                        t.end();
                        lives.iter_mut().filter(|l| l.compiled).for_each(|l| (l.good, l.against) = (true, 0));
                    }
                    LoggedOut => {
                        t.lost();
                        lives.iter_mut().filter(|l| l.good).for_each(|l| l.against = 0);
                    }
                    PowerCut => {}
                    ResetByFirstPicture(i) => {
                        t.count(SHADERS[i]);
                        let on = SHADERS.map(on);
                        t.reset(Some(SHADERS[i]), &on);
                        // It did that itself, and the other one had nothing to do with it.
                        (lives[i].against, lives[1 - i].good) = (2, true);
                    }
                    Reset => {
                        t.reset(None, &SHADERS.map(on));
                        lives.iter_mut().filter(|l| l.compiled).for_each(|l| l.against += 1);
                    }
                }
                if let CleanEnd | LoggedOut | PowerCut | Reset | ResetByFirstPicture(_) = now {
                    let early = |l: &Life| (l.compiled && !l.good) as u32;
                    lives = lives.map(|l| Life { against: (l.against + early(&l)).min(2), ..Life::default() });
                    t = if let Reset | ResetByFirstPicture(_) = now {
                        Trying::after_reset(&t.hand_over()).unwrap()
                    } else {
                        next_start(&t)
                    };
                }
                todo.push_back((t, lives, [&story[..], &[now]].concat()));
            }
        }
        assert!(seen.len() > 300, "only {} states", seen.len());
    }

    #[test]
    fn survives_a_restart_and_a_broken_file() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("saved-{}/wallpaper.json", std::process::id()));
        let mut s = Saved::load(&path);
        assert_eq!((&s, s.any()), (&Saved::default(), false));
        s.all = Some(Choice { shader: "koi".into(), params: [("speed".into(), 0.5)].into(), ..Choice::default() });
        s.monitors.insert("DP-1".into(), Choice { shader: "off".into(), ..Choice::default() });
        s.save(&path).unwrap();
        // What is on, and how much there is to do, is for nobody else to read.
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&path), mode(path.parent().unwrap())), (0o600, 0o700));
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
