//! The settings of a scene as numbers, while some of them follow values.
//!
//! Values come rarely, and no picture is drawn more often for them than its shader asks for: one that moves takes its frames to get to the new
//! numbers, and one that stands still is drawn once.
use launcher_shader::Header;
use launcher_shader::follow::{between, followed, jumps, numbers, step};
use std::collections::BTreeMap;

/// Seconds from the old number to a new one, at most.
const WAY: f32 = 2.0;
/// A still picture that changes by less than this part of a setting's range needs no soft change.
const LITTLE: f32 = 0.05;

/// How a picture gets to its new numbers.
#[derive(Debug, PartialEq)]
pub enum Change {
    /// Nobody would see it.
    Nothing,
    /// By and by, with the frames that are drawn anyway.
    Glide,
    /// One new picture.
    Redraw,
    /// The new picture fades in.
    Fade,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Numbers {
    /// What the user has set, and what the user lets follow a value.
    pub params: BTreeMap<String, f32>,
    pub follow: BTreeMap<String, String>,
    /// As they are drawn.
    now: BTreeMap<String, f32>,
    to: BTreeMap<String, f32>,
    /// Where they come from, how far they are, from 0 to 1, and how many seconds the whole way takes.
    way: Option<(BTreeMap<String, f32>, f32, f32)>,
}

impl Numbers {
    pub fn new(
        header: &Header,
        params: BTreeMap<String, f32>,
        follow: BTreeMap<String, String>,
        values: &BTreeMap<String, f32>,
    ) -> Numbers {
        let now = numbers(header, &params, &follow, values);
        Numbers { params, follow, to: now.clone(), now, way: None }
    }

    pub fn now(&self) -> &BTreeMap<String, f32> {
        &self.now
    }

    pub fn follows(&self, header: &Header, value: &str) -> bool {
        header.params.iter().any(|p| followed(p, &self.params, &self.follow).is_some_and(|f| f.value == value))
    }

    /// What there is to do when the values are these. Changes nothing yet, because a soft change needs the old picture first.
    pub fn plan(&self, header: &Header, values: &BTreeMap<String, f32>, moves: bool) -> (Change, BTreeMap<String, f32>) {
        let to = numbers(header, &self.params, &self.follow, values);
        let change = match step(header, &self.to, &to) {
            0.0 => Change::Nothing,
            _ if jumps(header, &self.to, &to) => Change::Fade,
            _ if moves => Change::Glide,
            far if far < LITTLE => Change::Redraw,
            _ => Change::Fade,
        };
        (change, to)
    }

    pub fn jump(&mut self, to: BTreeMap<String, f32>) {
        (self.now, self.to, self.way) = (to.clone(), to, None);
    }

    /// Seconds from here to there, `WAY` at most.
    pub fn glide(&mut self, to: BTreeMap<String, f32>, seconds: f32) {
        (self.to, self.way) = (to, Some((self.now.clone(), 0.0, seconds.clamp(0.001, WAY))));
    }

    /// There may be no picture after this one.
    pub fn arrive(&mut self) {
        if self.way.take().is_some() {
            self.now = self.to.clone();
        }
    }

    /// Another picture is drawn, so many seconds after the last one.
    pub fn go_on(&mut self, header: &Header, seconds: f32) {
        let Some((from, t, whole)) = &mut self.way else { return };
        *t += seconds / *whole;
        if *t >= 1.0 {
            return self.arrive();
        }
        self.now = between(header, from, &self.to, *t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rain(v: f32) -> BTreeMap<String, f32> {
        [("rain".to_string(), v)].into()
    }

    #[test]
    fn softly_and_never_twice() {
        let h = Header::parse("// @param a 0.0..1.0 = 0.5 A @follow rain\n// @param n 0..9 = 1 N");
        let mut n = Numbers::new(&h, BTreeMap::new(), [("n".into(), "drops".into())].into(), &rain(0.2));
        assert_eq!((n.now()["a"], n.now()["n"], n.follows(&h, "rain"), n.follows(&h, "wind")), (0.2, 1.0, true, false));
        assert_eq!(n.plan(&h, &rain(0.2005), true).0, Change::Nothing);
        // Still pictures: a small step is only drawn, a large one fades.
        assert_eq!((n.plan(&h, &rain(0.22), false).0, n.plan(&h, &rain(0.9), false).0), (Change::Redraw, Change::Fade));
        // Whole numbers can't glide.
        assert_eq!(n.plan(&h, &[("drops".to_string(), 3.0)].into(), true).0, Change::Fade);
        let (change, to) = n.plan(&h, &rain(0.8), true);
        assert_eq!(change, Change::Glide);
        n.glide(to, f32::MAX);
        assert_eq!(n.plan(&h, &rain(0.8), true).0, Change::Nothing, "on the way there already");
        n.go_on(&h, 1.0);
        assert!((n.now()["a"] - 0.5).abs() < 1e-5, "{:?}", n.now());
        // Another value on the way begins from here.
        n.glide(n.plan(&h, &rain(0.1), true).1, f32::MAX);
        n.go_on(&h, 0.0);
        assert!((n.now()["a"] - 0.5).abs() < 1e-5);
        n.go_on(&h, 5.0);
        assert_eq!((n.now()["a"], n.way.is_none()), (0.1, true));
        // In a quick row of them it keeps up.
        for i in 0..20 {
            n.glide(n.plan(&h, &rain(0.1 + i as f32 * 0.02), true).1, 0.1);
            (0..3).for_each(|_| n.go_on(&h, 1.0 / 30.0));
        }
        assert!((n.now()["a"] - 0.48).abs() < 0.01, "{:?}", n.now());
        n.glide(n.plan(&h, &rain(0.7), true).1, f32::MAX);
        n.arrive();
        assert_eq!(n.now()["a"], 0.7, "the last picture has it all");
        n.jump(n.plan(&h, &rain(0.1), false).1);
        // A long time passes in many small steps, and none of them gets lost.
        let mut drawn = 0;
        for i in 0..1000 {
            let (change, to) = n.plan(&h, &rain(0.1 + i as f32 * 0.0005), false);
            if change != Change::Nothing {
                assert_eq!(change, Change::Redraw);
                n.jump(to);
                drawn += 1;
            }
        }
        assert!((n.now()["a"] - 0.6).abs() < 0.003 && drawn < 260, "{:?} after {drawn}", n.now());
    }
}
