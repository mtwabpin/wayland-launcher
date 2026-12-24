//! Keeps a shader that is too heavy for the machine from taking the graphics card away from everything else: first fewer frames, then
//! fewer pixels, then a still picture. Goes back up when there is room again.
use crate::pace::{MS, Ns};

/// The most of the graphics card's time a wallpaper may use.
const SHARE: f64 = 0.5;
/// The rate doesn't go below this. Fewer pixels look better than single pictures.
const SLOWEST: f64 = 8.0;
/// Frames a second and size, both as a part of what was asked for.
const LEVELS: [(f64, f64); 6] = [(1.0, 1.0), (0.5, 1.0), (0.25, 1.0), (0.25, 0.7), (0.25, 0.5), (0.25, 0.35)];
const WINDOW: Ns = 1500 * MS;
const PATIENCE: Ns = 60_000 * MS;

#[derive(Clone, Debug)]
pub struct Governor {
    level: usize,
    gpu_ms: f64,
    frames: u32,
    window: Option<Ns>,
    /// How long it has had room for the level above.
    calm: Option<Ns>,
    patience: Ns,
}

impl Default for Governor {
    fn default() -> Governor {
        Governor { level: 0, gpu_ms: 0.0, frames: 0, window: None, calm: None, patience: PATIENCE }
    }
}

impl Governor {
    pub fn fps(&self, asked: f64) -> f64 {
        (asked * LEVELS[self.level.min(LEVELS.len() - 1)].0).max(asked.min(SLOWEST))
    }
    pub fn scale(&self) -> f64 {
        LEVELS[self.level.min(LEVELS.len() - 1)].1
    }
    /// Even the smallest size was too much.
    pub fn stopped(&self) -> bool {
        self.level == LEVELS.len()
    }
    /// The next picture isn't part of a row: after a pause, or with another shader.
    pub fn interrupted(&mut self) {
        (self.gpu_ms, self.frames, self.window) = (0.0, 0, None);
    }

    /// One frame took this long on the graphics card. True when something changes.
    pub fn frame(&mut self, now: Ns, gpu_ms: f64, asked: f64) -> bool {
        let start = *self.window.get_or_insert(now);
        self.gpu_ms += gpu_ms;
        self.frames += 1;
        if now - start < WINDOW || self.frames < 4 {
            return false;
        }
        // What it needs, not what it got: a card that can't keep up draws fewer frames than planned.
        let share = self.gpu_ms / self.frames as f64 * self.fps(asked) / 1000.0;
        self.interrupted();
        if share > SHARE {
            // It just went up and that was too much: wait longer the next time.
            if self.calm.is_some_and(|c| c > now) {
                self.patience = (self.patience * 2).min(60 * PATIENCE);
            }
            self.calm = None;
            self.lower(asked, share);
            return true;
        }
        if self.level == 0 {
            return false;
        }
        let cost = |level: usize| {
            let g = Governor { level, ..self.clone() };
            g.fps(asked) * g.scale() * g.scale()
        };
        if share * cost(self.level - 1) / cost(self.level) > SHARE * 0.8 {
            self.calm = None;
            return false;
        }
        self.raise(now, asked)
    }

    /// While stopped there are no frames to judge by, so the main loop asks now and then. True when it is worth another try.
    pub fn retry(&mut self, now: Ns, asked: f64) -> bool {
        self.stopped() && self.raise(now, asked)
    }

    fn raise(&mut self, now: Ns, asked: f64) -> bool {
        if now - *self.calm.get_or_insert(now) < self.patience {
            return false;
        }
        let before = (self.fps(asked), self.scale(), self.stopped());
        while self.level > 0 && before == (self.fps(asked), self.scale(), self.stopped()) {
            self.level -= 1;
        }
        // In the future: on probation.
        self.calm = Some(now + PATIENCE);
        true
    }

    fn lower(&mut self, asked: f64, share: f64) {
        let before = self.fps(asked) * self.scale() * self.scale();
        // Far too much goes down in one go, but never straight to a still picture.
        let enough = |g: &Governor| g.fps(asked) * g.scale() * g.scale() <= before * (SHARE / share).max(0.02);
        while !self.stopped() {
            self.level += 1;
            if self.level + 1 >= LEVELS.len() || enough(self) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs a shader that takes `ms` at full size for some seconds. Returns the fps and scale it ends with.
    fn run(g: &mut Governor, from: &mut Ns, seconds: i64, asked: f64, ms: f64) -> (f64, f64, bool) {
        let end = *from + seconds * 1000 * MS;
        while *from < end {
            if g.stopped() {
                *from += 1000 * MS;
                g.retry(*from, asked);
                continue;
            }
            // A card that is busy all the time draws later than planned.
            *from += ((1e9 / g.fps(asked)) as Ns).max((ms * g.scale() * g.scale() * 1e6) as Ns);
            g.frame(*from, ms * g.scale() * g.scale(), asked);
        }
        (g.fps(asked), g.scale(), g.stopped())
    }

    #[test]
    fn light_ones_are_left_alone() {
        for (fps, ms) in [(60.0, 5.0), (10.0, 40.0), (120.0, 2.0), (1.0, 300.0)] {
            assert_eq!(run(&mut Governor::default(), &mut 0, 600, fps, ms), (fps, 1.0, false));
        }
    }

    #[test]
    fn first_the_rate_then_the_size_then_a_still_picture() {
        for (fps, ms, want) in [
            (60.0, 12.0, (30.0, 1.0, false)),
            (60.0, 25.0, (15.0, 1.0, false)),
            (60.0, 60.0, (15.0, 0.7, false)),
            (10.0, 70.0, (8.0, 0.7, false)),
            (30.0, 400.0, (8.0, 0.35, false)),
            (30.0, 1500.0, (8.0, 0.35, true)),
        ] {
            let mut g = Governor::default();
            assert_eq!(run(&mut g, &mut 0, 20, fps, ms), want, "{fps} fps, {ms} ms");
        }
    }

    #[test]
    fn goes_back_up_but_does_not_swing() {
        let (mut g, mut t) = (Governor::default(), 0);
        assert_eq!(run(&mut g, &mut t, 10, 60.0, 25.0).0, 15.0);
        // The other program is gone: all of it comes back, a step every two minutes at most.
        assert_eq!(run(&mut g, &mut t, 300, 60.0, 4.0), (60.0, 1.0, false));
        // Right at the edge: it may try again, but less and less often.
        let mut changes = 0;
        let mut last = 60.0;
        for _ in 0..3600 {
            let fps = run(&mut g, &mut t, 1, 60.0, if last > 30.0 { 9.0 } else { 6.0 }).0;
            changes += (fps != last) as u32;
            last = fps;
        }
        assert!((2..16).contains(&changes), "{changes} changes in an hour");
        // Stopped for good only as long as it stays that slow.
        let mut g = Governor::default();
        assert!(run(&mut g, &mut 0, 20, 30.0, 1500.0).2);
        assert_eq!(run(&mut g, &mut (30_000 * MS), 900, 30.0, 3.0), (30.0, 1.0, false));
    }
}
