//! Pitch movement within a note (bends and vibrato), in real time. Each pitched voice
//! evaluates its note's shape at control rate and retunes.

use crate::dsp::TAU;

/// How long vibrato takes to fade in once its delay has passed, in seconds.
const VIBRATO_FADE: f32 = 0.25;

/// A move to a new offset partway through a note.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShapeGlide {
    pub on: bool,
    /// Seconds from the note's start.
    pub at: f32,
    /// Offset reached, in cents.
    pub to: f32,
    /// Seconds it takes.
    pub time: f32,
}

/// A note's pitch movement, in cents from its written pitch: a starting offset, up to two
/// glides (each an S-curve from the offset reached so far), and vibrato on top.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PitchShape {
    pub start: f32,
    pub glides: [ShapeGlide; 2],
    /// Vibrato depth in cents either side.
    pub vibrato_depth: f32,
    pub vibrato_rate: f32,
    /// Seconds before the vibrato starts fading in.
    pub vibrato_delay: f32,
}

impl PitchShape {
    /// No movement.
    pub const FLAT: PitchShape = PitchShape {
        start: 0.0,
        glides: [ShapeGlide {
            on: false,
            at: 0.0,
            to: 0.0,
            time: 0.0,
        }; 2],
        vibrato_depth: 0.0,
        vibrato_rate: 0.0,
        vibrato_delay: 0.0,
    };

    /// Whether the pitch never moves.
    pub fn is_flat(&self) -> bool {
        self.start == 0.0
            && self.glides.iter().all(|g| !g.on || g.to == 0.0)
            && self.vibrato_depth == 0.0
    }

    /// The offset in cents `t` seconds into the note.
    pub fn cents_at(&self, t: f32) -> f32 {
        let mut v = self.start;
        for g in self.glides.iter().filter(|g| g.on) {
            if t <= g.at {
                break;
            }
            let x = if g.time <= 0.0 {
                1.0
            } else {
                ((t - g.at) / g.time).min(1.0)
            };
            if x < 1.0 {
                v += (g.to - v) * x * x * (3.0 - 2.0 * x);
                break;
            }
            v = g.to;
        }
        v + self.vibrato(t)
    }

    fn vibrato(&self, t: f32) -> f32 {
        if self.vibrato_depth == 0.0 || t <= self.vibrato_delay {
            return 0.0;
        }
        let since = t - self.vibrato_delay;
        let fade = (since / VIBRATO_FADE).min(1.0);
        self.vibrato_depth * fade * (TAU * self.vibrato_rate * since).sin()
    }

    /// The frequency ratio `t` seconds into the note.
    pub fn ratio_at(&self, t: f32) -> f32 {
        (self.cents_at(t) / 1200.0).exp2()
    }
}

/// A voice's place in its note's pitch shape, advanced at control rate.
#[derive(Clone, Copy, Debug)]
pub struct ShapeClock {
    pub shape: PitchShape,
    /// Seconds since the note started.
    pub t: f32,
    /// The current frequency ratio.
    pub ratio: f32,
}

impl Default for ShapeClock {
    fn default() -> Self {
        ShapeClock::start(PitchShape::FLAT)
    }
}

impl ShapeClock {
    pub fn start(shape: PitchShape) -> ShapeClock {
        ShapeClock {
            shape,
            t: 0.0,
            ratio: shape.ratio_at(0.0),
        }
    }

    /// Moves on by `dt` seconds; returns whether the ratio changed.
    #[inline]
    pub fn advance(&mut self, dt: f32) -> bool {
        if self.shape.is_flat() {
            return false;
        }
        self.t += dt;
        let ratio = self.shape.ratio_at(self.t);
        let changed = ratio != self.ratio;
        self.ratio = ratio;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glide(at: f32, to: f32, time: f32) -> ShapeGlide {
        ShapeGlide {
            on: true,
            at,
            to,
            time,
        }
    }

    #[test]
    fn glides_run_in_order_with_an_s_curve() {
        let s = PitchShape {
            start: -100.0,
            glides: [glide(0.0, 0.0, 0.1), glide(0.5, 200.0, 0.2)],
            ..PitchShape::FLAT
        };
        let near = |t: f32, cents: f32| (s.cents_at(t) - cents).abs() < 1e-3;
        assert!(near(0.0, -100.0) && near(0.05, -50.0) && near(0.3, 0.0));
        assert!(near(0.6, 100.0) && near(1.0, 200.0));
        assert!(!s.is_flat());
        assert!(PitchShape::FLAT.is_flat());
    }

    #[test]
    fn vibrato_waits_then_fades_in() {
        let s = PitchShape {
            vibrato_depth: 20.0,
            vibrato_rate: 5.0,
            vibrato_delay: 0.3,
            ..PitchShape::FLAT
        };
        assert_eq!(s.cents_at(0.2), 0.0);
        let peak = (0..1000)
            .map(|i| s.cents_at(1.0 + i as f32 * 0.001).abs())
            .fold(0.0, f32::max);
        assert!((peak - 20.0).abs() < 0.1, "{peak}");
        assert!(s.cents_at(0.35).abs() < 20.0 * 0.2 + 1e-3);
    }
}
