//! A tuned drum (modal synthesis of a circular membrane): taiko, toms, frame drums and
//! timpani, at the pitch of each note.
//!
//! Each voice is a drum head: eight resonators at the modes of a circular membrane, struck
//! by a short pulse with a burst of skin noise. Where the head is struck sets how much
//! each mode sounds (a mode's shape across the head is a Bessel function: the centre
//! sounds only the round modes, nearer the rim brings in the rest). Harmonic moves the
//! modes from an ideal membrane's inharmonic spacing to a kettledrum's, where the air in
//! the kettle pulls them nearly into a harmonic series and the second mode is the pitch.
//! A hard hit stretches the head, so the pitch starts high and falls as it rings.

use crate::dsp::{time_coef, Gain, Noise, Svf, TAU};
use crate::expression::ShapeClock;
use crate::{NoteEvent, Start};

const MODES: usize = 8;
const CONTROL_RATE: usize = 16;
const SILENT: f32 = 1e-4;

/// The modes in order: (m, n) is m nodal diameters and n nodal circles.
/// Bessel order m of each mode, and the zero of J_m that tunes it.
const ORDER: [u32; MODES] = [0, 1, 2, 0, 3, 1, 4, 2];
const ZERO: [f64; MODES] = [
    2.4048, 3.8317, 5.1356, 5.5201, 6.3802, 7.0156, 7.5883, 8.4172,
];
/// An ideal membrane: frequencies relative to the lowest mode, which is the pitch.
const NATURAL_RATIO: [f32; MODES] = [1.0, 1.594, 2.136, 2.296, 2.653, 2.918, 3.156, 3.501];
const NATURAL_DECAY: [f32; MODES] = [1.0, 0.8, 0.65, 0.5, 0.5, 0.4, 0.4, 0.3];
/// A kettledrum: relative to the (1,1) mode, which is the pitch. The round modes radiate
/// well and die quickly.
const TIMPANI_RATIO: [f32; MODES] = [0.85, 1.0, 1.51, 1.68, 1.99, 2.09, 2.44, 2.75];
const TIMPANI_DECAY: [f32; MODES] = [0.12, 1.0, 0.9, 0.15, 0.8, 0.35, 0.65, 0.3];
/// Each mode's level before the strike position, falling gently with mode number.
const BASE_LEVEL: [f32; MODES] = [1.0, 0.8, 0.7, 0.6, 0.55, 0.5, 0.45, 0.4];

/// Tuned drum settings. Fractions are 0..1, times in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MembraneParams {
    /// From an ideal membrane (0: taiko, toms) to a kettledrum's near-harmonic modes (1).
    pub harmonic: f32,
    /// Soft beater (0) to hard stick (1).
    pub hardness: f32,
    /// Where the head is struck: the centre (0) to near the rim (1).
    pub position: f32,
    /// Time for the pitch of a drum at 100 Hz to fall 60 dB; others scale gently.
    pub decay: f32,
    /// How far sharp a full-strength hit starts, in cents, settling as it rings.
    pub drop: f32,
    /// The slap of the stick on the skin: a burst of noise.
    pub skin: f32,
    /// How quickly note-off damps the head: 0 lets it ring, 1 stops it in ~40 ms.
    pub mute: f32,
    /// Linear output gain.
    pub level: f32,
}

impl Default for MembraneParams {
    fn default() -> Self {
        MembraneParams {
            harmonic: 0.0,
            hardness: 0.4,
            position: 0.3,
            decay: 1.2,
            drop: 60.0,
            skin: 0.3,
            mute: 0.0,
            level: 0.5,
        }
    }
}

impl MembraneParams {
    fn t60(&self, freq: f32) -> f32 {
        (self.decay * (100.0 / freq).powf(0.3)).clamp(0.02, 30.0)
    }

    /// Each mode's frequency ratio, decay ratio and level, for these settings.
    fn modes(&self) -> [(f32, f32, f32); MODES] {
        let h = self.harmonic.clamp(0.0, 1.0);
        // Struck exactly at the rim, nothing would move; the edge of a real stroke.
        let r = self.position.clamp(0.0, 1.0) as f64 * 0.92;
        let mut out = [(0.0, 0.0, 0.0); MODES];
        let mut energy = 0.0;
        for (k, o) in out.iter_mut().enumerate() {
            let ratio = NATURAL_RATIO[k] + (TIMPANI_RATIO[k] - NATURAL_RATIO[k]) * h;
            let decay = NATURAL_DECAY[k] + (TIMPANI_DECAY[k] - NATURAL_DECAY[k]) * h;
            let shape = bessel_j(ORDER[k], ZERO[k] * r).abs() as f32;
            let level = BASE_LEVEL[k] * shape;
            energy += level * level;
            *o = (ratio, decay, level);
        }
        // Keep the overall loudness about the same wherever the head is struck.
        let norm = 1.0 / energy.sqrt().max(0.2);
        for o in out.iter_mut() {
            o.2 *= norm;
        }
        out
    }
}

/// The Bessel function of the first kind J_m(x), by its power series (plenty accurate
/// for x below 10).
fn bessel_j(m: u32, x: f64) -> f64 {
    let half = x / 2.0;
    let mut term = half.powi(m as i32) / (1..=m).map(f64::from).product::<f64>();
    let mut sum = term;
    for k in 1..40 {
        term *= -half * half / (k as f64 * (k + m) as f64);
        sum += term;
        if term.abs() < 1e-12 {
            break;
        }
    }
    sum
}

#[derive(Clone, Copy, Debug, Default)]
struct Mode {
    a1: f32,
    a2: f32,
    b: f32,
    y1: f32,
    y2: f32,
    /// Frequency (radians per sample) at the written pitch.
    w: f32,
    r: f32,
    decay: f32,
    on: bool,
}

impl Mode {
    fn set_decay(&mut self, t60: f32, sr: f32, ratio: f32) {
        self.r = 10f32.powf(-3.0 / (t60.max(0.005) * sr));
        self.retune(ratio);
    }

    fn retune(&mut self, ratio: f32) {
        let w = (self.w * ratio).min(0.95 * std::f32::consts::PI);
        self.a1 = 2.0 * self.r * w.cos();
        self.a2 = self.r * self.r;
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Voice {
    id: u64,
    age: u64,
    active: bool,
    released: bool,
    freq: f32,
    modes: [Mode; MODES],
    pulse_pos: u32,
    pulse_len: u32,
    pulse_height: f32,
    t60: f32,
    quiet: u32,
    pitch: ShapeClock,
    /// The stretched head's extra pitch in cents, and how fast it settles per chunk.
    bend: f32,
    bend_coef: f32,
    /// Skin noise level, decaying per sample.
    skin: f32,
    skin_coef: f32,
    skin_filter: Svf,
    noise: Noise,
}

impl Voice {
    /// Strikes the head. With `again`, the head is already ringing at this pitch and
    /// keeps ringing under the new stroke.
    fn strike(&mut self, n: Start, p: &MembraneParams, sr: f32, again: bool) {
        let Start {
            id,
            freq,
            velocity,
            shape,
        } = n;
        let vel = velocity as f32 / 127.0;
        self.id = id;
        self.active = true;
        self.released = false;
        self.quiet = 0;
        self.freq = freq;
        self.pitch = ShapeClock::start(shape);
        self.t60 = p.t60(freq);
        let bend = p.drop.max(0.0) * vel * vel;
        self.bend = if again { self.bend.max(bend) } else { bend };
        // The pitch follows the head's stretch, which goes as the square of the
        // fundamental's amplitude: twice as fast as the amplitude decays.
        let settle = (self.t60 / 13.8).clamp(0.02, 0.6);
        self.bend_coef = time_coef(settle, sr / CONTROL_RATE as f32);
        let ratio = self.ratio();
        for (mode, (r, decay, level)) in self.modes.iter_mut().zip(p.modes()) {
            let (y1, y2) = (mode.y1, mode.y2);
            *mode = Mode::default();
            if again {
                (mode.y1, mode.y2) = (y1, y2);
            }
            let f = freq * r;
            if level < 1e-4 || f >= sr * 0.45 {
                continue;
            }
            mode.on = true;
            mode.w = TAU * f / sr;
            mode.decay = decay;
            mode.b = level * mode.w.sin();
            mode.set_decay(self.t60 * decay, sr, ratio);
        }
        // Contact time: about 8 ms for a soft beater down to 0.3 ms for a hard stick.
        let hard = (p.hardness.clamp(0.0, 1.0) * 0.8 + vel * 0.2).clamp(0.0, 1.0);
        let contact = 0.008 * (0.3f32 / 8.0).powf(hard);
        self.pulse_len = ((contact * sr).round() as u32).max(1);
        self.pulse_pos = 0;
        self.pulse_height = 2.0 / self.pulse_len as f32 * (0.25 + 0.75 * vel);
        // The slap: brighter and shorter from a harder stick.
        self.skin = p.skin.clamp(0.0, 1.0) * (0.3 + 0.7 * vel);
        self.skin_coef = time_coef(0.04 - 0.03 * hard, sr);
        self.skin_filter
            .set((freq * 6.0).clamp(500.0, 2000.0 + 5000.0 * hard), 0.2, sr);
    }

    /// The current frequency ratio: the note's expression and the head's stretch.
    fn ratio(&self) -> f32 {
        self.pitch.ratio * (self.bend / 1200.0).exp2()
    }

    fn release(&mut self, p: &MembraneParams, sr: f32) {
        if !self.active || self.released {
            return;
        }
        self.released = true;
        let mute = p.mute.clamp(0.0, 1.0);
        if mute > 0.0 {
            let t60 = (self.t60.ln() * (1.0 - mute) + 0.04f32.ln() * mute).exp();
            let ratio = self.ratio();
            for mode in self.modes.iter_mut().filter(|m| m.on) {
                mode.set_decay(t60 * mode.decay, sr, ratio);
            }
        }
    }

    fn render_add(&mut self, out: &mut [f32], sr: f32) {
        if !self.active {
            return;
        }
        let mut peak = 0.0f32;
        for chunk in out.chunks_mut(CONTROL_RATE) {
            let mut retune = self.pitch.advance(chunk.len() as f32 / sr);
            if self.bend > 0.0 {
                self.bend *= self.bend_coef;
                if self.bend < 0.05 {
                    self.bend = 0.0;
                }
                retune = true;
            }
            if retune {
                let ratio = self.ratio();
                for m in self.modes.iter_mut().filter(|m| m.on) {
                    m.retune(ratio);
                }
            }
            let mut modes = self.modes;
            for sample in chunk.iter_mut() {
                let mut x = if self.pulse_pos < self.pulse_len {
                    let phase = (self.pulse_pos as f32 + 0.5) / self.pulse_len as f32;
                    self.pulse_pos += 1;
                    0.5 * self.pulse_height * (1.0 - (TAU * phase).cos())
                } else {
                    0.0
                };
                // The skin noise is heard directly and roughens the head's own ring.
                let mut slap = 0.0;
                if self.skin > 0.0 {
                    let n = self.noise.next() * self.skin;
                    slap = self.skin_filter.tick(n).1;
                    x += 0.02 * n;
                    self.skin *= self.skin_coef;
                    if self.skin < 1e-6 {
                        self.skin = 0.0;
                    }
                }
                let mut y = 0.0;
                for m in modes.iter_mut() {
                    let v = m.a1 * m.y1 - m.a2 * m.y2 + m.b * x;
                    m.y2 = m.y1;
                    m.y1 = v;
                    y += v;
                }
                let y = y + 0.5 * slap;
                *sample += y;
                peak = peak.max(y.abs());
            }
            self.modes = modes;
        }
        if peak < SILENT && self.pulse_pos >= self.pulse_len && self.skin == 0.0 {
            self.quiet += 1;
            if self.quiet > 1 {
                self.active = false;
                for m in self.modes.iter_mut() {
                    m.y1 = 0.0;
                    m.y2 = 0.0;
                }
            }
        } else {
            self.quiet = 0;
        }
    }
}

pub const MEMBRANE_VOICES: usize = 16;

/// A 16-voice tuned drum. A note at the pitch of a head still ringing strikes that head
/// again, as on a real drum, rather than starting another.
pub struct MembraneSynth {
    pub params: MembraneParams,
    sr: f32,
    gain: Gain,
    voices: Vec<Voice>,
    age: u64,
}

impl MembraneSynth {
    pub fn new(params: MembraneParams, sr: f32) -> Self {
        let voices = (0..MEMBRANE_VOICES as u32)
            .map(|i| Voice {
                noise: Noise::seeded(0xd2u32.wrapping_mul(7919).wrapping_add(i * 104_729)),
                ..Voice::default()
            })
            .collect();
        MembraneSynth {
            params,
            sr,
            gain: Gain::new(params.level, sr),
            voices,
            age: 0,
        }
    }

    /// New settings apply from the next stroke.
    pub fn set_params(&mut self, params: MembraneParams) {
        self.gain.set(params.level);
        self.params = params;
    }

    pub fn note(&mut self, event: &NoteEvent) {
        match *event {
            NoteEvent::On {
                id,
                freq,
                velocity,
                shape,
                ..
            } => {
                self.age += 1;
                let same = self
                    .voices
                    .iter()
                    .position(|v| v.active && (v.freq / freq - 1.0).abs() < 1e-3);
                let (i, again) = match same {
                    Some(i) => (i, true),
                    None => (self.pick_voice(), false),
                };
                let (p, sr, age) = (self.params, self.sr, self.age);
                let v = &mut self.voices[i];
                v.age = age;
                let n = Start {
                    id,
                    freq,
                    velocity,
                    shape,
                };
                v.strike(n, &p, sr, again);
            }
            NoteEvent::Off { id } => {
                let (p, sr) = (self.params, self.sr);
                for v in self.voices.iter_mut().filter(|v| v.id == id) {
                    v.release(&p, sr);
                }
            }
        }
    }

    /// An idle voice, else the oldest released one, else the oldest.
    fn pick_voice(&self) -> usize {
        if let Some(i) = self.voices.iter().position(|v| !v.active) {
            return i;
        }
        let oldest = |released_only: bool| {
            self.voices
                .iter()
                .enumerate()
                .filter(|(_, v)| v.released || !released_only)
                .min_by_key(|(_, v)| v.age)
                .map(|(i, _)| i)
        };
        oldest(true).or_else(|| oldest(false)).unwrap_or(0)
    }

    pub fn release_all(&mut self) {
        let (p, sr) = (self.params, self.sr);
        for v in self.voices.iter_mut() {
            v.release(&p, sr);
        }
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.active).count()
    }

    /// Renders mono into `out` (overwriting it).
    pub fn render(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        for v in self.voices.iter_mut() {
            v.render_add(out, self.sr);
        }
        self.gain.apply(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PitchShape;

    const SR: f32 = 48_000.0;

    fn hit(s: &mut MembraneSynth, id: u64, freq: f32, velocity: u8) {
        s.note(&NoteEvent::On {
            id,
            freq,
            key: 45,
            velocity,
            shape: PitchShape::FLAT,
        });
    }

    fn render(s: &mut MembraneSynth, seconds: f32) -> Vec<f32> {
        let mut out = vec![0.0; (seconds * SR) as usize];
        for c in out.chunks_mut(64) {
            s.render(c);
        }
        out
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// Magnitude at `f` over `x`, by correlation.
    fn level_at(x: &[f32], f: f32) -> f32 {
        let (mut re, mut im) = (0.0f32, 0.0f32);
        for (i, &v) in x.iter().enumerate() {
            let ph = TAU * f * i as f32 / SR;
            re += v * ph.cos();
            im += v * ph.sin();
        }
        (re * re + im * im).sqrt() / x.len() as f32
    }

    #[test]
    fn bessel_values() {
        assert!((bessel_j(0, 0.0) - 1.0).abs() < 1e-12);
        assert!(bessel_j(1, 0.0).abs() < 1e-12);
        for k in 0..MODES {
            assert!(bessel_j(ORDER[k], ZERO[k]).abs() < 1e-3, "zero of mode {k}");
        }
        assert!((bessel_j(1, 1.0) - 0.440_050_6).abs() < 1e-6);
    }

    #[test]
    fn the_centre_sounds_only_round_modes() {
        let centre = MembraneParams {
            position: 0.0,
            ..Default::default()
        }
        .modes();
        for k in 0..MODES {
            assert_eq!(centre[k].2 > 1e-3, ORDER[k] == 0, "mode {k}");
        }
        let edge = MembraneParams {
            position: 0.8,
            ..Default::default()
        }
        .modes();
        assert!(edge.iter().filter(|m| m.2 > 0.05).count() >= 6);
    }

    #[test]
    fn rings_at_the_note_and_settles_from_a_hard_hit() {
        // Natural: the lowest mode is the pitch. A full-strength hit starts sharp by the
        // whole drop and settles.
        let p = MembraneParams {
            skin: 0.0,
            drop: 100.0,
            decay: 5.0,
            ..Default::default()
        };
        let mut s = MembraneSynth::new(p, SR);
        hit(&mut s, 1, 110.0, 127);
        let cents = |s: &MembraneSynth| 1200.0 * s.voices[0].ratio().log2();
        assert!((cents(&s) - 100.0).abs() < 0.5);
        render(&mut s, 0.3);
        let mid = cents(&s);
        assert!(mid > 5.0 && mid < 80.0, "{mid}");
        let x = render(&mut s, 1.5);
        assert!(x.iter().all(|v| v.is_finite()));
        assert!(cents(&s) < 1.0);
        let late = &x[SR as usize / 2..];
        let near = |f: f32| level_at(late, f);
        assert!(near(110.0) > 5.0 * near(110.0 * 1.03), "rings at the note");

        // Timpani: the (1,1) mode is the pitch, and the overtones sit near 1.5 and 2.
        let p = MembraneParams {
            harmonic: 1.0,
            position: 0.6,
            skin: 0.0,
            drop: 0.0,
            ..Default::default()
        };
        let mut s = MembraneSynth::new(p, SR);
        hit(&mut s, 1, 110.0, 100);
        render(&mut s, 0.2);
        let x = render(&mut s, 0.5);
        let fund = level_at(&x, 110.0);
        assert!(
            fund > 3.0 * level_at(&x, 110.0 * 0.85),
            "the (0,1) thud is gone"
        );
        assert!(level_at(&x, 165.0) > 0.1 * fund && level_at(&x, 220.0) > 0.1 * fund);
    }

    #[test]
    fn several_pitches_ring_and_the_same_pitch_restrikes() {
        let mut s = MembraneSynth::new(MembraneParams::default(), SR);
        hit(&mut s, 1, 80.0, 100);
        hit(&mut s, 2, 120.0, 100);
        render(&mut s, 0.2);
        assert_eq!(s.active_voices(), 2);
        hit(&mut s, 3, 80.0, 100);
        assert_eq!(s.active_voices(), 2, "struck the ringing head again");
        let x = render(&mut s, 0.5);
        assert!(x.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn decays_and_mutes_and_goes_idle() {
        let mut s = MembraneSynth::new(MembraneParams::default(), SR);
        hit(&mut s, 1, 100.0, 100);
        let a = rms(&render(&mut s, 0.1));
        render(&mut s, 0.3);
        let b = rms(&render(&mut s, 0.1));
        assert!(a > 2.0 * b, "decays: {a} then {b}");
        render(&mut s, 8.0);
        assert_eq!(s.active_voices(), 0);

        let mut s = MembraneSynth::new(
            MembraneParams {
                mute: 1.0,
                decay: 5.0,
                ..Default::default()
            },
            SR,
        );
        hit(&mut s, 1, 100.0, 100);
        render(&mut s, 0.1);
        s.note(&NoteEvent::Off { id: 1 });
        render(&mut s, 0.5);
        assert_eq!(s.active_voices(), 0, "muted");
    }

    #[test]
    fn loudness_holds_across_positions_and_pitch_shapes_apply() {
        let level = |position: f32| {
            let mut s = MembraneSynth::new(
                MembraneParams {
                    position,
                    skin: 0.0,
                    ..Default::default()
                },
                SR,
            );
            hit(&mut s, 1, 100.0, 100);
            rms(&render(&mut s, 0.3))
        };
        let (c, m, r) = (level(0.0), level(0.5), level(1.0));
        for v in [m, r] {
            let db = 20.0 * (v / c).log10();
            assert!(db.abs() < 6.0, "{db:.1} dB from the centre");
        }

        let shape = PitchShape {
            start: 700.0,
            ..PitchShape::FLAT
        };
        let p = MembraneParams {
            skin: 0.0,
            drop: 0.0,
            ..Default::default()
        };
        let mut s = MembraneSynth::new(p, SR);
        s.note(&NoteEvent::On {
            id: 1,
            freq: 100.0,
            key: 43,
            velocity: 100,
            shape,
        });
        let x = render(&mut s, 0.5);
        assert!(level_at(&x, 149.83) > 5.0 * level_at(&x, 100.0));
    }

    #[test]
    fn stays_finite_and_skin_stops() {
        let p = MembraneParams {
            harmonic: 0.5,
            hardness: 1.0,
            position: 1.0,
            drop: 1200.0,
            skin: 1.0,
            ..Default::default()
        };
        let mut s = MembraneSynth::new(p, 44_100.0);
        for (i, key) in (24..=96).step_by(6).enumerate() {
            hit(
                &mut s,
                i as u64,
                440.0 * ((key as f32 - 69.0) / 12.0).exp2(),
                127,
            );
        }
        let mut out = vec![0.0; 44_100];
        for c in out.chunks_mut(64) {
            s.render(c);
        }
        assert!(out.iter().all(|v| v.is_finite() && v.abs() < 4.0));
        assert!(s.voices.iter().all(|v| v.skin == 0.0));
    }
}
