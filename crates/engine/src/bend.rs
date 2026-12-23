//! A note's pitch expression in real time: as a shape for the built-in instruments, and as
//! the MIDI pitch-bend messages that play it on a channel.

use componium_synth::expression::ShapeGlide;
use componium_synth::PitchShape;
use componium_theory::Expression;

/// Pitch-bend centre (no bend), of the 14-bit range 0–16383.
pub const CENTRE: u16 = 8192;

/// How often a moving bend is sent, in seconds.
const STEP: f64 = 0.01;

/// The note's expression in seconds, given how long one tick lasts where it plays.
pub fn pitch_shape(e: &Expression, seconds_per_tick: f64) -> PitchShape {
    if e.is_flat() {
        return PitchShape::FLAT;
    }
    let mut glides = [ShapeGlide::default(); 2];
    for (out, g) in glides.iter_mut().zip(&e.glides) {
        *out = ShapeGlide {
            on: g.on,
            at: (g.at as f64 * seconds_per_tick) as f32,
            to: g.to as f32,
            time: g.ms as f32 / 1000.0,
        };
    }
    PitchShape {
        start: e.start as f32,
        glides,
        vibrato_depth: e.vibrato.depth as f32,
        vibrato_rate: e.vibrato.rate as f32 / 10.0,
        vibrato_delay: e.vibrato.delay as f32 / 1000.0,
    }
}

/// The 14-bit pitch-bend value for an offset in cents, with the receiving synth's bend
/// range in semitones either way (offsets beyond it are clamped).
pub fn bend_value(cents: f32, range: f32) -> u16 {
    let x = (cents / (100.0 * range.max(0.01))).clamp(-1.0, 1.0);
    (CENTRE as f32 + x * if x < 0.0 { 8192.0 } else { 8191.0 }).round() as u16
}

/// The bend values that play `shape` over a note `length` seconds long: (seconds from
/// the note's start, value), starting with the value at its start and then one every
/// 10 ms while it changes.
pub fn bend_curve(shape: &PitchShape, length: f64, range: f32) -> Vec<(f64, u16)> {
    let mut out = vec![(0.0, bend_value(shape.cents_at(0.0), range))];
    if shape.is_flat() {
        return out;
    }
    let mut t = STEP;
    while t < length {
        let v = bend_value(shape.cents_at(t as f32), range);
        if out.last().is_some_and(|&(_, last)| last != v) {
            out.push((t, v));
        }
        t += STEP;
    }
    out
}

/// The MIDI bytes of a pitch-bend message.
pub fn bend_message(channel: u8, value: u16) -> Vec<u8> {
    vec![
        0xe0 | (channel & 0x0f),
        (value & 0x7f) as u8,
        (value >> 7 & 0x7f) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use componium_theory::PPQ;

    #[test]
    fn values_cover_the_range() {
        assert_eq!(bend_value(0.0, 2.0), CENTRE);
        assert_eq!(bend_value(200.0, 2.0), 16383);
        assert_eq!(bend_value(-200.0, 2.0), 0);
        assert_eq!(bend_value(100.0, 2.0), 12288);
        assert_eq!(bend_value(900.0, 2.0), 16383, "clamped");
        assert_eq!(bend_message(2, 16383), vec![0xe2, 0x7f, 0x7f]);
    }

    #[test]
    fn a_bend_becomes_a_rising_curve() {
        // Up a whole tone halfway through a one-beat note at 120 bpm (0.5 s), over 100 ms.
        let e = Expression::NONE.glide(PPQ / 2, 200, 100);
        let shape = pitch_shape(&e, 0.5 / PPQ as f64);
        assert!((shape.glides[0].at - 0.25).abs() < 1e-6);
        let curve = bend_curve(&shape, 0.5, 2.0);
        assert_eq!(curve[0], (0.0, CENTRE));
        let (last_t, last_v) = *curve.last().unwrap();
        assert_eq!(last_v, 16383);
        assert!((0.34..0.37).contains(&last_t), "{last_t}");
        assert!(curve.windows(2).all(|w| w[1].1 >= w[0].1), "rises steadily");
        // A flat note is just the centre.
        assert_eq!(bend_curve(&PitchShape::FLAT, 1.0, 2.0), vec![(0.0, CENTRE)]);
    }
}
