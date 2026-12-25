//! When to draw the next frame. All times are nanoseconds of the monotonic clock.

pub type Ns = i64;
pub const MS: Ns = 1_000_000;

pub fn now() -> Ns {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: fills in `t`, and this clock always exists.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec * 1_000_000_000 + t.tv_nsec
}

/// Keeps an even rhythm at or below a frame rate.
///
/// A monitor only shows new pictures at its refresh. 25 fps on 60 Hz can't be even: frames would stay for 2 or 3
/// refreshes in turn, which looks like stutter. So the rate goes down to the next one that divides the refresh.
#[derive(Debug, Clone, Default)]
pub struct Pace {
    /// Shortest time between frames, from the frame-rate cap.
    pub cap: Ns,
    /// Time between two refreshes, 0 when unknown.
    pub refresh: Ns,
    /// A moment the monitor did refresh, if the compositor reports real ones.
    pub vblank: Option<Ns>,
    /// When the last frame was meant to be drawn.
    last: Option<Ns>,
}

impl Pace {
    /// Refreshes per frame. Allows 5% so that 59.94 Hz still counts as 60.
    fn every(&self) -> Ns {
        ((self.cap as f64 / self.refresh as f64 - 0.05).ceil() as Ns).max(1)
    }

    pub fn last(&self) -> Option<Ns> {
        self.last
    }

    pub fn period(&self) -> Ns {
        if self.vblank.is_some() && self.refresh > 0 { self.refresh * self.every() } else { self.cap }
    }

    /// The moment to draw. Shortly after a refresh, to leave the most time until the next one.
    pub fn next(&self) -> Ns {
        let Some(last) = self.last else { return 0 };
        let ideal = last + self.period();
        match self.vblank {
            Some(v) if self.refresh > 0 => {
                let slack = MS.min(self.refresh / 8);
                let k = ((ideal - slack - v) as f64 / self.refresh as f64).round() as Ns;
                v + k * self.refresh + slack
            }
            _ => ideal,
        }
    }

    /// Call when a frame is drawn. Returns how far the animation moves on: one period after a pause, so nothing jumps.
    pub fn drawn(&mut self, now: Ns) -> Ns {
        let planned = self.next();
        let period = self.period();
        let late = now - planned;
        let step = match self.last {
            None => 0,
            Some(_) if late > (4 * period).max(250 * MS) => period,
            Some(last) if late > period / 2 => now - last,
            Some(last) => planned - last,
        };
        // Stay on the plan when slightly late, so small delays don't add up. Start a new one after a real delay.
        self.last = Some(if self.last.is_none() || late > period / 2 { now } else { planned });
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws 200 frames on a monitor and returns the refresh each was shown at. `delay` is how late the timer fires.
    fn shown(hz: f64, fps: f64, vsync: bool, delay: impl Fn(i64) -> Ns) -> (Vec<Ns>, Ns) {
        let refresh = (1e9 / hz) as Ns;
        let mut p = Pace { cap: (1e9 / fps) as Ns, refresh, vblank: vsync.then_some(0), last: None };
        let (mut t, mut out, mut animation) = (5 * MS, vec![], 0);
        for i in 0..200 {
            t = p.next().max(t) + delay(i);
            animation += p.drawn(t);
            let vblank = (t / refresh + 1) * refresh;
            out.push(if vsync { vblank } else { t });
            if vsync {
                p.vblank = Some(vblank);
            }
        }
        (out, animation)
    }
    fn gaps(v: &[Ns]) -> Vec<Ns> {
        v.windows(2).skip(1).map(|w| w[1] - w[0]).collect()
    }

    #[test]
    fn even_spacing_on_every_monitor() {
        // Monitor, cap, refreshes each frame should stay.
        for (hz, fps, every) in [
            (120.0, 30.0, 4),
            (120.0, 60.0, 2),
            (120.0, 20.0, 6),
            (120.0, 25.0, 5),
            (60.0, 30.0, 2),
            (60.0, 60.0, 1),
            (59.94, 60.0, 1),
            (60.0, 25.0, 3),
            (144.0, 60.0, 3),
            (60.0, 120.0, 1),
            (165.0, 30.0, 6),
        ] {
            let refresh = (1e9 / hz) as Ns;
            let (v, _) = shown(hz, fps, true, |i| 50_000 + i % 7 * 200_000);
            assert!(gaps(&v).iter().all(|g| *g == every * refresh), "{hz} Hz at {fps} fps: {:?}", &gaps(&v)[..8]);
        }
    }

    #[test]
    fn timer_alone_keeps_the_average() {
        let (v, animation) = shown(60.0, 30.0, false, |i| 100_000 + i % 5 * 300_000);
        let mean = (v[199] - v[0]) / 199;
        assert!((mean - 33_333_333).abs() < 20_000, "{mean}");
        assert!((animation - (v[199] - v[0])).abs() < 3 * MS);
    }

    #[test]
    fn a_pause_moves_the_animation_by_one_frame() {
        let mut p = Pace { cap: 33 * MS, ..Pace::default() };
        assert_eq!(p.drawn(1000 * MS), 0);
        assert_eq!(p.drawn(1033 * MS), 33 * MS);
        assert_eq!(p.drawn(60_000 * MS), 33 * MS); // almost a minute later
        assert_eq!(p.drawn(60_033 * MS), 33 * MS);
        assert_eq!(p.drawn(60_133 * MS), 100 * MS); // a slow frame is not a pause: motion keeps its speed
    }
}
