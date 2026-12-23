//! Game parameters: named values from 0 to 1 that the program around the engine sets while
//! the music plays, and *Game parameter* nodes read.
//!
//! The engine keeps when each value changed, on the timeline the graph is evaluated in, so
//! a node can work out a glide or wait for a bar line from the history alone, and the same
//! tick always gives the same value.

use std::collections::{HashMap, VecDeque};

use componium_theory::Ticks;

use crate::graph::section_key;

/// One parameter's recent past.
#[derive(Clone, Debug, Default)]
struct Track {
    /// The value before the first change below.
    base: f64,
    /// Changes: the play tick each takes effect at, and the value from then on.
    changes: VecDeque<(Ticks, f64)>,
}

impl Track {
    fn latest(&self) -> f64 {
        self.changes.back().map_or(self.base, |c| c.1)
    }
}

/// The value of every parameter, and how it got there. Names are compared as section names
/// are: case and surrounding spaces don't matter.
#[derive(Clone, Debug, Default)]
pub struct GameParams {
    tracks: HashMap<u64, Track>,
    /// Goes up with every change, so previews know when to refresh.
    pub(crate) generation: u64,
}

impl GameParams {
    /// Sets a value from play tick `at` on (`None`: from the start, when stopped). Changes
    /// more than `keep` ticks old are forgotten.
    pub(crate) fn set(&mut self, name: &str, value: f64, at: Option<Ticks>, keep: Ticks) {
        let track = self.tracks.entry(section_key(name)).or_default();
        if track.latest() == value {
            return;
        }
        self.generation += 1;
        let Some(at) = at else {
            *track = Track {
                base: value,
                changes: VecDeque::new(),
            };
            return;
        };
        while track.changes.back().is_some_and(|c| c.0 >= at) {
            track.changes.pop_back();
        }
        track.changes.push_back((at, value));
        // The value before the window is the last change ahead of it.
        while track.changes.get(1).is_some_and(|c| c.0 + keep < at) {
            track.base = track.changes.pop_front().expect("two changes").1;
        }
    }

    /// Forgets how the values got there, when play ticks start again.
    pub(crate) fn settle(&mut self) {
        for track in self.tracks.values_mut() {
            track.base = track.latest();
            track.changes.clear();
        }
    }

    /// The value set last (0 if it never was).
    pub fn latest(&self, name: &str) -> f64 {
        self.tracks
            .get(&section_key(name))
            .map_or(0.0, Track::latest)
    }

    /// The value at play tick `t` when changes wait for the next multiple of `grid` ticks
    /// and then take `glide` ticks to get there, in a straight line.
    fn at(&self, key: u64, t: i64, grid: Ticks, glide: Ticks) -> f64 {
        let Some(track) = self.tracks.get(&key) else {
            return 0.0;
        };
        let changes = track
            .changes
            .iter()
            .map(|&(at, v)| (at.next_multiple_of(grid.max(1)) as i64, v));
        // A straight glide is the average of the value over the last `glide` ticks: it
        // also behaves when the value changes again on the way.
        let from = t - glide as i64;
        let mut value = track.base;
        let (mut sum, mut since) = (0.0, from);
        for (at, v) in changes.take_while(|c| c.0 <= t) {
            if at > since {
                sum += value * (at - since) as f64;
                since = at;
            }
            value = v;
        }
        if glide == 0 {
            return value;
        }
        (sum + value * (t - since) as f64) / glide as f64
    }
}

/// The parameters as one evaluation sees them.
#[derive(Clone, Copy)]
pub struct GameCtx<'a> {
    pub params: &'a GameParams,
    /// The play tick at the evaluation's tick 0. `None` away from playback (exports, the
    /// song overview): the latest values throughout.
    pub offset: Option<i64>,
}

impl GameCtx<'_> {
    /// The value of the parameter with this [`section_key`] at a tick of the evaluation
    /// (see [`GameParams::at`]).
    pub fn value(&self, key: u64, tick: Ticks, grid: Ticks, glide: Ticks) -> f64 {
        match self.offset {
            Some(offset) => self.params.at(key, tick as i64 + offset, grid, glide),
            None => self.params.tracks.get(&key).map_or(0.0, Track::latest),
        }
    }
}

impl std::fmt::Debug for GameCtx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GameCtx {{ offset: {:?} }}", self.offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEEP: Ticks = 1000;

    fn at(p: &GameParams, t: i64, grid: Ticks, glide: Ticks) -> f64 {
        p.at(section_key("x"), t, grid, glide)
    }

    #[test]
    fn values_change_from_their_tick() {
        let mut p = GameParams::default();
        assert_eq!(at(&p, 0, 1, 0), 0.0);
        p.set(" X ", 0.5, None, KEEP);
        p.set("x", 1.0, Some(100), KEEP);
        assert_eq!((at(&p, 99, 1, 0), at(&p, 100, 1, 0)), (0.5, 1.0));
        // Setting it again before that tick is evaluated replaces it.
        p.set("x", 0.2, Some(100), KEEP);
        assert_eq!((at(&p, 99, 1, 0), at(&p, 100, 1, 0)), (0.5, 0.2));
        assert_eq!(p.latest("x"), 0.2);
        p.settle();
        assert_eq!(at(&p, 0, 1, 0), 0.2);
    }

    #[test]
    fn changes_wait_for_the_grid() {
        let mut p = GameParams::default();
        p.set("x", 0.3, Some(10), KEEP);
        p.set("x", 0.6, Some(90), KEEP);
        p.set("x", 0.9, Some(200), KEEP);
        assert_eq!((at(&p, 99, 100, 0), at(&p, 100, 100, 0)), (0.0, 0.6));
        assert_eq!((at(&p, 199, 100, 0), at(&p, 200, 100, 0)), (0.6, 0.9));
    }

    #[test]
    fn glides_run_straight_and_can_turn() {
        let mut p = GameParams::default();
        p.set("x", 1.0, Some(100), KEEP);
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} {b}");
        near(at(&p, 100, 1, 200), 0.0);
        near(at(&p, 150, 1, 200), 0.25);
        near(at(&p, 300, 1, 200), 1.0);
        near(at(&p, 9999, 1, 200), 1.0);
        // Sent back half way: it turns without a jump.
        p.set("x", 0.0, Some(200), KEEP);
        near(at(&p, 200, 1, 200), 0.5);
        for t in 100..500 {
            let step = at(&p, t + 1, 1, 200) - at(&p, t, 1, 200);
            assert!(step.abs() < 0.0051, "{step} at {t}");
        }
        near(at(&p, 400, 1, 200), 0.0);
        // Waiting for the bar, then gliding.
        let mut p = GameParams::default();
        p.set("x", 1.0, Some(110), KEEP);
        near(at(&p, 200, 200, 100), 0.0);
        near(at(&p, 250, 200, 100), 0.5);
    }

    #[test]
    fn old_changes_are_forgotten() {
        let mut p = GameParams::default();
        for i in 1..5000u32 {
            p.set("x", (i % 7) as f64 / 7.0, Some(10 * i), KEEP);
        }
        let track = &p.tracks[&section_key("x")];
        assert!(track.changes.len() < 105, "{}", track.changes.len());
        // What is kept still covers the window.
        let t = 10 * 4999i64;
        assert_eq!(at(&p, t - 995, 1, 0), (4899 % 7) as f64 / 7.0);
    }
}
