//! Concrete note events.

use crate::pitch::Pitch;
use crate::time::Ticks;

/// A note event: the material every output (instrument, MIDI, CV) accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Note {
    /// Absolute start time.
    pub start: Ticks,
    pub duration: Ticks,
    pub pitch: Pitch,
    /// 1 to 127.
    pub velocity: u8,
    /// Which voice of a part produced it (used to split counterpoint voices to channels).
    pub voice: u8,
    /// Nonzero while the key that played it is still held on a live input: the note
    /// lasts until that key is released, whatever `duration` says.
    pub held: u16,
    /// How the pitch moves while the note sounds (bends, vibrato); flat by default.
    pub expression: Expression,
}

/// How a note's pitch moves while it sounds, in cents from its written pitch: a starting
/// offset, up to two glides to new offsets, and vibrato on top. Glide positions are in
/// ticks from the note's start; their lengths and the vibrato are in real time, as a
/// player would bend or shake a note whatever the tempo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Expression {
    /// Offset at the start of the note.
    pub start: i16,
    /// Glides from the offset reached so far, in order; unused ones have `on` false.
    pub glides: [Glide; 2],
    pub vibrato: Vibrato,
}

/// A move to a new pitch offset partway through a note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Glide {
    pub on: bool,
    /// When it begins, in ticks from the note's start.
    pub at: Ticks,
    /// The offset it arrives at, in cents.
    pub to: i16,
    /// How long it takes, in milliseconds.
    pub ms: u16,
}

/// A periodic wobble in pitch, faded in after a delay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Vibrato {
    /// Depth in cents either side (0 = none).
    pub depth: u8,
    /// Rate in tenths of a hertz.
    pub rate: u8,
    /// Milliseconds before it starts fading in.
    pub delay: u16,
}

impl Expression {
    /// No movement: the note stays on its written pitch.
    pub const NONE: Expression = Expression {
        start: 0,
        glides: [Glide {
            on: false,
            at: 0,
            to: 0,
            ms: 0,
        }; 2],
        vibrato: Vibrato {
            depth: 0,
            rate: 0,
            delay: 0,
        },
    };

    /// Whether the pitch never moves.
    pub fn is_flat(&self) -> bool {
        self.start == 0 && self.glides.iter().all(|g| !g.on || g.to == 0) && self.vibrato.depth == 0
    }

    /// Adds a glide after any already set; does nothing if both are used.
    pub fn glide(mut self, at: Ticks, to: i16, ms: u16) -> Expression {
        if let Some(g) = self.glides.iter_mut().find(|g| !g.on) {
            *g = Glide {
                on: true,
                at,
                to,
                ms,
            };
        }
        self
    }

    /// The largest offset from the written pitch it reaches, in cents (vibrato included).
    pub fn reach(&self) -> i32 {
        let glides = self
            .glides
            .iter()
            .filter(|g| g.on)
            .map(|g| (g.to as i32).abs());
        glides.fold((self.start as i32).abs(), i32::max) + self.vibrato.depth as i32
    }
}

impl Note {
    /// The tick at which the note ends.
    pub fn end(&self) -> Ticks {
        self.start + self.duration
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expressions_build_and_measure() {
        assert!(Expression::NONE.is_flat());
        assert_eq!(Note::default().expression, Expression::NONE);
        let e = Expression {
            start: -100,
            ..Expression::NONE
        }
        .glide(0, 0, 80)
        .glide(240, 200, 120)
        .glide(480, 0, 50);
        assert!(!e.is_flat());
        assert_eq!(e.glides[1].to, 200);
        // Only two glides fit; the third is ignored.
        assert_eq!(e.glides.iter().filter(|g| g.on).count(), 2);
        let wobble = Expression {
            vibrato: Vibrato {
                depth: 15,
                rate: 55,
                delay: 300,
            },
            ..e
        };
        assert_eq!(wobble.reach(), 215);
    }
}
