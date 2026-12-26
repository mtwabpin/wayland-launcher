//! What the launcher does for a plugin costs processor time of the launcher. Each plugin has a stock of it, which is more than any that we know
//! needs at once. When that is used up, its answers wait a little: the plugin gets slower, and nothing of it is lost. What comes back in a second is
//! for all plugins together, however many there are.
//!
//! This is only a sum with a time beside it. No thread and no timer belongs to it.
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// So much a plugin can use without waiting: as much as a whole run may take. The most that we know of is half of it, for 45 feeds with 1000 articles.
const STOCK: Duration = Duration::from_secs(5);
/// What comes back, as a part of the time on the clock: 4 % of one processor core.
const SHARE: f64 = 0.04;
/// Whoever waits, waits until so much can be done in one go. Otherwise it would wake up for each single call.
const STEP: Duration = Duration::from_millis(2);

#[derive(Default)]
pub struct Pace(Mutex<Used>);

#[derive(Default)]
struct Used {
    /// When something came back last.
    at: Option<Instant>,
    /// What each plugin has used and hasn't got back yet. One that isn't here has its whole stock.
    all: BTreeMap<String, Duration>,
}

impl Pace {
    /// The launcher has worked so long for this plugin. How long does it wait now?
    pub fn uses(&self, plugin: &str, time: Duration) -> Duration {
        launcher_core::lock(&self.0).uses(plugin, time, Instant::now())
    }
    /// How long it would have to wait now, without using anything.
    pub fn owes(&self, plugin: &str) -> Duration {
        let mut all = launcher_core::lock(&self.0);
        all.come_back(Instant::now());
        all.wait(plugin)
    }
    /// Has it used so much of its stock that its runs go one after the other? Beside each other they would all have to wait before they are done.
    pub fn low(&self, plugin: &str) -> bool {
        self.used(plugin) > STOCK / 2
    }
    /// What it has used and hasn't got back yet.
    pub fn used(&self, plugin: &str) -> Duration {
        launcher_core::lock(&self.0).all.get(plugin).copied().unwrap_or_default()
    }
}

impl Used {
    fn uses(&mut self, plugin: &str, time: Duration, now: Instant) -> Duration {
        self.come_back(now);
        if !self.all.contains_key(plugin) {
            self.all.insert(plugin.into(), Duration::ZERO);
        }
        *self.all.get_mut(plugin).expect("just put there") += time;
        self.wait(plugin)
    }
    fn wait(&self, plugin: &str) -> Duration {
        let over = self.all.get(plugin).map_or(Duration::ZERO, |used| used.saturating_sub(STOCK));
        if over.is_zero() { over } else { (over + STEP).mul_f64(self.all.len() as f64 / SHARE) }
    }
    /// In equal parts for all that have used something. What one doesn't need goes to the others.
    fn come_back(&mut self, now: Instant) {
        let mut rest = now.saturating_duration_since(self.at.unwrap_or(now)).mul_f64(SHARE);
        self.at = Some(now);
        while !rest.is_zero() && !self.all.is_empty() {
            let part = rest / self.all.len() as u32;
            rest = Duration::ZERO;
            self.all.retain(|_, used| {
                rest += part.saturating_sub(*used);
                *used = used.saturating_sub(part);
                !used.is_zero()
            });
        }
    }
}

/// What a call costs beside the time of the thread that answers it, because other parts of the launcher have something to do with it: the window
/// draws the line above the log, a notification goes to the desktop, and the thread behind the timers looks at all plans.
pub fn price(name: &str) -> Duration {
    Duration::from_micros(match name {
        "status" => 3000,
        "notify" => 5000,
        name if name.starts_with("http.") => 500,
        name if name.starts_with("schedule.") => 100,
        _ => 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    /// So many plugins that ask without a pause, each as soon as it may, for five minutes. What each of them gets of the launcher.
    fn greedy(plugins: usize) -> Vec<Duration> {
        let (mut used, start) = (Used::default(), Instant::now());
        let (mut free, mut got) = (vec![start; plugins], vec![Duration::ZERO; plugins]);
        let cost = Duration::from_micros(50);
        loop {
            let next = (0..plugins).min_by_key(|i| free[*i]).unwrap();
            let now = free[next];
            if now > start + 300 * SECOND {
                return got;
            }
            got[next] += cost;
            free[next] = now + cost + used.uses(&next.to_string(), cost, now);
        }
    }

    #[test]
    fn many_get_no_more_than_one() {
        let most = |plugins: u32| STOCK * plugins + (300 * SECOND).mul_f64(SHARE) + 100 * STEP;
        for plugins in [1, 5, 14] {
            let got = greedy(plugins);
            let all: Duration = got.iter().sum();
            assert!(all <= most(plugins as u32) && all >= most(plugins as u32).mul_f64(0.9), "{plugins}: {all:?}");
            let (least, best) = (got.iter().min().unwrap(), got.iter().max().unwrap());
            assert!(*best - *least < 20 * STEP, "{got:?}");
        }
    }

    #[test]
    fn a_plugin_within_its_stock_never_waits() {
        let (mut used, start) = (Used::default(), Instant::now());
        // Another one is always over its own.
        used.uses("greedy", 100 * SECOND, start);
        for i in 0..1000 {
            // 30 pictures a second, as a screen full of moving characters needs them.
            let now = start + SECOND.mul_f64(i as f64 / 30.0);
            assert_eq!(used.uses("rain", Duration::from_micros(800), now), Duration::ZERO, "picture {i}");
        }
        assert!(used.uses("greedy", Duration::ZERO, start + 40 * SECOND) > 1000 * SECOND);
    }

    #[test]
    fn nothing_stays_when_everything_came_back() {
        let (mut used, start) = (Used::default(), Instant::now());
        for plugin in ["a", "b", "c"] {
            used.uses(plugin, SECOND, start);
        }
        used.come_back(start + 74 * SECOND);
        assert_eq!(used.all.len(), 3);
        used.come_back(start + 76 * SECOND);
        assert!(used.all.is_empty());
    }
}
