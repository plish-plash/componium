//! A plucked-string synth (extended Karplus-Strong): each voice is a delay line one
//! period long, excited by a short noise burst and fed back through a loss filter.
//!
//! Tuning is exact: the loop's total phase delay at the fundamental (whole samples, a
//! first-order allpass for the fraction, and the loss filter's own delay) equals one
//! period. Decay is set as a T60 per note, so every register rings about as long as the
//! setting says.

use crate::dsp::{Gain, Noise, Svf, TAU};
use crate::expression::ShapeClock;
use crate::{NoteEvent, Start};

/// Delay line length per voice (a power of two). At 48 kHz the lowest note is ~12 Hz.
const LINE: usize = 4096;
const MASK: usize = LINE - 1;
const CONTROL_RATE: u32 = 16;
/// A voice goes idle once its output stays below this level for a period.
const SILENT: f32 = 1e-4;

/// A resonant body under the strings, from none to large.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Body {
    None,
    Small,
    #[default]
    Medium,
    Large,
}

impl Body {
    /// Centre frequencies of the body's three resonances, in Hz.
    fn modes(self) -> Option<[f32; 3]> {
        match self {
            Body::None => None,
            Body::Small => Some([520.0, 1250.0, 3000.0]),
            Body::Medium => Some([280.0, 700.0, 1900.0]),
            Body::Large => Some([140.0, 420.0, 1200.0]),
        }
    }
}

/// String synth settings. Fractions are 0..1, times in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StringParams {
    /// Brightness of the pluck: soft finger (0) to hard pick (1).
    pub hardness: f32,
    /// Where the string is plucked, as a fraction of its length (0.5 is the middle).
    pub position: f32,
    /// Time for a note at middle C to fall 60 dB; other notes are scaled gently by pitch.
    pub decay: f32,
    /// How fast high partials die compared with the fundamental.
    pub damping: f32,
    /// How quickly note-off stops the string: 0 lets it ring, 1 damps it in ~50 ms.
    pub mute: f32,
    /// Cents sharp at the attack, settling to pitch (a tension bend).
    pub bend: f32,
    pub body: Body,
    /// Body resonance level.
    pub body_mix: f32,
    /// Linear output gain.
    pub level: f32,
}

impl Default for StringParams {
    fn default() -> Self {
        StringParams {
            hardness: 0.5,
            position: 0.2,
            decay: 3.0,
            damping: 0.4,
            mute: 0.3,
            bend: 0.0,
            body: Body::Medium,
            body_mix: 0.5,
            level: 0.5,
        }
    }
}

impl StringParams {
    /// Loss-filter coefficient (one-pole low-pass in the loop).
    fn loss(&self) -> f32 {
        0.05 + 0.6 * self.damping.clamp(0.0, 1.0)
    }

    /// The T60 for a note: `decay` at middle C, a little shorter higher up.
    fn t60(&self, freq: f32) -> f32 {
        (self.decay * (261.6 / freq).powf(0.3)).clamp(0.02, 60.0)
    }
}

struct Voice {
    id: u64,
    age: u64,
    active: bool,
    released: bool,
    line: Box<[f32; LINE]>,
    write: usize,
    /// Whole-sample part of the loop delay.
    delay: usize,
    /// Allpass coefficient for the fractional part.
    ap: f32,
    ap_x1: f32,
    ap_y1: f32,
    /// Loss filter coefficient and state.
    loss: f32,
    lp: f32,
    /// Loop gain per pass.
    gain: f32,
    freq: f32,
    /// Current attack bend in cents, decaying to 0.
    bend: f32,
    bend_coef: f32,
    /// The note's pitch movement (bends, vibrato), on top of the attack bend.
    pitch: ShapeClock,
    t60: f32,
    counter: u32,
    quiet: u32,
    noise: Noise,
}

impl Voice {
    fn new(seed: u32) -> Voice {
        Voice {
            id: 0,
            age: 0,
            active: false,
            released: false,
            line: Box::new([0.0; LINE]),
            write: 0,
            delay: 2,
            ap: 0.0,
            ap_x1: 0.0,
            ap_y1: 0.0,
            loss: 0.0,
            lp: 0.0,
            gain: 0.0,
            freq: 440.0,
            bend: 0.0,
            bend_coef: 0.0,
            t60: 1.0,
            counter: 0,
            quiet: 0,
            noise: Noise::seeded(seed),
            pitch: ShapeClock::default(),
        }
    }

    /// Sets the loop delay and gain for `freq` (with the current bend) and `t60`.
    fn tune(&mut self, sr: f32) {
        let freq = (self.freq * (self.bend / 1200.0).exp2() * self.pitch.ratio)
            .clamp(sr / (LINE as f32 - 8.0), sr / 8.0);
        let w = TAU * freq / sr;
        let d = self.loss;
        // Phase delay of the loss filter y = (1-d)x + d·y[n-1] at the fundamental.
        let (sin, cos) = w.sin_cos();
        let lp_delay = (d * sin).atan2(1.0 - d * cos) / w;
        let rem = sr / freq - lp_delay;
        let whole = (rem - 0.5).floor().max(1.0);
        let frac = rem - whole;
        self.delay = whole as usize;
        // A first-order allpass with exactly `frac` samples of phase delay at `w`.
        self.ap = (w * (1.0 - frac) / 2.0).sin() / (w * (1.0 + frac) / 2.0).sin();
        let mag = (1.0 - d) / (1.0 - 2.0 * d * cos + d * d).sqrt();
        let target = 10f32.powf(-3.0 / (freq * self.t60));
        self.gain = (target / mag).min(0.99995);
    }

    /// Plucks the string. `scratch` holds at least `2 * LINE` samples.
    fn start(&mut self, n: Start, p: &StringParams, sr: f32, scratch: &mut [f32]) {
        let Start {
            id,
            freq,
            velocity,
            shape,
        } = n;
        let freq = freq.clamp(sr / (LINE as f32 - 8.0), sr / 8.0);
        let vel = velocity as f32 / 127.0;
        self.id = id;
        self.active = true;
        self.released = false;
        self.freq = freq;
        self.loss = p.loss();
        self.t60 = p.t60(freq);
        self.bend = p.bend.max(0.0);
        self.bend_coef = crate::dsp::time_coef(0.06, sr / CONTROL_RATE as f32);
        self.ap_x1 = 0.0;
        self.ap_y1 = 0.0;
        self.lp = 0.0;
        self.counter = 0;
        self.quiet = 0;
        self.pitch = ShapeClock::start(shape);
        // Tune without the attack bend first: the burst fills one period at the note's
        // starting pitch (which a scoop or pre-bend moves).
        let bend = self.bend;
        self.bend = 0.0;
        self.tune(sr);
        let n = self.delay + 1;
        self.bend = bend;
        self.tune(sr);

        // The burst: noise, low-passed by hardness and velocity, then combed at the
        // pick position (circularly, as the burst repeats every period).
        let (burst, combed) = scratch.split_at_mut(LINE);
        let cutoff = (300.0 * (p.hardness.clamp(0.0, 1.0) * 5.0 + vel * 1.5).exp2()).min(sr * 0.45);
        let k = 1.0 - (-TAU * cutoff / sr).exp();
        let mut s = 0.0;
        // Run the filter over a period first so the burst starts in steady state.
        for _ in 0..n {
            s += k * (self.noise.next() - s);
        }
        for x in burst[..n].iter_mut() {
            s += k * (self.noise.next() - s);
            *x = s;
        }
        let shift = ((p.position.clamp(0.02, 0.5) * n as f32).round() as usize).clamp(1, n - 1);
        for i in 0..n {
            combed[i] = burst[i] - burst[(i + n - shift) % n];
        }
        let mean = combed[..n].iter().sum::<f32>() / n as f32;
        let rms = (combed[..n]
            .iter()
            .map(|x| (x - mean) * (x - mean))
            .sum::<f32>()
            / n as f32)
            .sqrt()
            .max(1e-9);
        let amp = 0.35 * (0.25 + 0.75 * vel) / rms;
        // The next `n` reads come from the `n` samples behind the write head. Clear the
        // rest, so a bend that lengthens the loop never reads an earlier note.
        self.line.fill(0.0);
        for i in 0..n {
            self.line[(self.write + LINE - n + i) & MASK] = (combed[i] - mean) * amp;
        }
    }

    fn release(&mut self, p: &StringParams, sr: f32) {
        if !self.active || self.released {
            return;
        }
        self.released = true;
        let mute = p.mute.clamp(0.0, 1.0);
        if mute > 0.0 {
            // Interpolate the T60 on a log scale towards 50 ms, and darken as a finger
            // or damper would.
            self.t60 = (self.t60.ln() * (1.0 - mute) + 0.05f32.ln() * mute).exp();
            self.loss += (0.85 - self.loss) * mute * 0.5;
            self.tune(sr);
        }
    }

    fn render_add(&mut self, sr: f32, out: &mut [f32]) {
        if !self.active {
            return;
        }
        let mut peak = 0.0f32;
        for sample in out.iter_mut() {
            if self.counter.is_multiple_of(CONTROL_RATE) && self.counter > 0 {
                let mut retune = self.pitch.advance(CONTROL_RATE as f32 / sr);
                if self.bend > 0.01 {
                    self.bend *= self.bend_coef;
                    if self.bend <= 0.01 {
                        self.bend = 0.0;
                    }
                    retune = true;
                }
                if retune {
                    self.tune(sr);
                }
            }
            self.counter = self.counter.wrapping_add(1);
            let x = self.line[(self.write + LINE - self.delay) & MASK];
            let y = self.ap * x + self.ap_x1 - self.ap * self.ap_y1;
            self.ap_x1 = x;
            self.ap_y1 = y;
            self.lp = (1.0 - self.loss) * y + self.loss * self.lp;
            // Flush tiny values so the loop never runs on denormals.
            if self.lp.abs() < 1e-20 {
                self.lp = 0.0;
            }
            self.line[self.write] = self.gain * self.lp;
            self.write = (self.write + 1) & MASK;
            *sample += y;
            peak = peak.max(y.abs());
        }
        // Idle once a whole block and period have been quiet.
        if peak < SILENT {
            self.quiet += out.len() as u32;
            if self.quiet as usize > self.delay + out.len() {
                self.active = false;
            }
        } else {
            self.quiet = 0;
        }
    }
}

pub const STRING_VOICES: usize = 16;

/// A 16-voice plucked-string synth with an optional resonant body.
pub struct StringSynth {
    pub params: StringParams,
    sr: f32,
    gain: Gain,
    voices: Vec<Voice>,
    age: u64,
    /// Room to build a pluck's burst without allocating on the audio thread.
    scratch: Vec<f32>,
    body: [Svf; 3],
    /// Body applied to the current block (None skips it).
    modes: Option<[f32; 3]>,
}

impl StringSynth {
    pub fn new(params: StringParams, sr: f32) -> Self {
        let voices = (0..STRING_VOICES as u32)
            .map(|i| Voice::new(0x5eed_0000 + i * 7919))
            .collect();
        let mut s = StringSynth {
            params,
            sr,
            gain: Gain::new(params.level, sr),
            voices,
            age: 0,
            scratch: vec![0.0; 2 * LINE],
            body: [Svf::default(); 3],
            modes: None,
        };
        s.set_params(params);
        s
    }

    pub fn set_params(&mut self, params: StringParams) {
        self.gain.set(params.level);
        let modes = params.body.modes();
        if modes != self.modes {
            if let Some(m) = modes {
                for (f, hz) in self.body.iter_mut().zip(m) {
                    f.set(hz, 0.6, self.sr);
                }
            }
            if self.modes.is_none() {
                for f in self.body.iter_mut() {
                    f.reset();
                }
            }
            self.modes = modes;
        }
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
                let i = self.pick_voice();
                let (p, sr, age) = (self.params, self.sr, self.age);
                let v = &mut self.voices[i];
                v.age = age;
                let n = Start {
                    id,
                    freq,
                    velocity,
                    shape,
                };
                v.start(n, &p, sr, &mut self.scratch);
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
        let oldest = |released: bool| {
            self.voices
                .iter()
                .enumerate()
                .filter(|(_, v)| v.released || !released)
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
            v.render_add(self.sr, out);
        }
        let p = self.params;
        if self.modes.is_some() {
            let mix = p.body_mix.clamp(0.0, 1.0);
            for s in out.iter_mut() {
                let x = *s;
                let mut b = 0.0;
                for f in self.body.iter_mut() {
                    b += f.tick(x).1;
                }
                *s = x * (1.0 - 0.5 * mix) + b * 0.6 * mix;
            }
        }
        self.gain.apply(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Up a whole tone 50 ms in, over 50 ms.
    const BEND: crate::PitchShape = crate::PitchShape {
        start: 0.0,
        glides: [
            crate::expression::ShapeGlide {
                on: true,
                at: 0.05,
                to: 200.0,
                time: 0.05,
            },
            crate::expression::ShapeGlide {
                on: false,
                at: 0.0,
                to: 0.0,
                time: 0.0,
            },
        ],
        ..crate::PitchShape::FLAT
    };

    fn dry() -> StringParams {
        StringParams {
            body: Body::None,
            damping: 0.2,
            decay: 4.0,
            ..Default::default()
        }
    }

    fn render(synth: &mut StringSynth, seconds: f32) -> Vec<f32> {
        let mut out = vec![0.0; (seconds * synth.sr) as usize];
        for chunk in out.chunks_mut(64) {
            synth.render(chunk);
        }
        out
    }

    fn pluck(p: StringParams, sr: f32, key: u8) -> (StringSynth, f32) {
        let mut s = StringSynth::new(p, sr);
        let freq = 440.0 * ((key as f32 - 69.0) / 12.0).exp2();
        s.note(&NoteEvent::On {
            id: 1,
            freq,
            key,
            velocity: 100,
            shape: crate::PitchShape::FLAT,
        });
        (s, freq)
    }

    /// The period in samples, from the autocorrelation peak near a whole number of
    /// expected periods spanning at least 1000 samples (parabolic interpolation around
    /// the best lag), divided back down. Short periods are too coarse to read alone.
    fn measure_period(x: &[f32], expected: f32) -> f32 {
        let corr = |lag: usize| -> f32 {
            x[..x.len() - lag]
                .iter()
                .zip(&x[lag..])
                .map(|(a, b)| a * b)
                .sum()
        };
        let m = (1000.0 / expected).ceil().max(1.0);
        let span = expected * m;
        let lo = (span - expected * 0.1).floor() as usize;
        let hi = (span + expected * 0.1).ceil() as usize;
        let best = (lo..=hi)
            .max_by(|&a, &b| corr(a).total_cmp(&corr(b)))
            .unwrap();
        let (a, b, c) = (corr(best - 1), corr(best), corr(best + 1));
        (best as f32 + 0.5 * (a - c) / (a - 2.0 * b + c)) / m
    }

    #[test]
    fn follows_a_pitch_bend() {
        let sr = 48_000.0;
        let mut s = StringSynth::new(dry(), sr);
        let freq = 220.0;
        s.note(&NoteEvent::On {
            id: 1,
            freq,
            key: 57,
            velocity: 100,
            shape: BEND,
        });
        let x = render(&mut s, 0.5);
        assert!(x.iter().all(|v| v.is_finite()));
        // Up a whole tone after 0.1 s.
        let bent = freq * (200.0f32 / 1200.0).exp2();
        let period = measure_period(&x[sr as usize / 5..], sr / bent);
        let cents = 1200.0 * (sr / period / bent).log2();
        assert!(cents.abs() < 2.0, "{cents:.2} cents off the bent pitch");
    }

    #[test]
    fn in_tune_across_the_range() {
        for sr in [44_100.0, 48_000.0] {
            for key in (24..=96).step_by(6) {
                let (mut s, freq) = pluck(dry(), sr, key);
                let skip = render(&mut s, 0.05);
                assert!(skip.iter().all(|x| x.is_finite()));
                let x = render(&mut s, 0.3);
                let period = measure_period(&x, sr / freq);
                let cents = 1200.0 * (sr / period / freq).log2();
                assert!(
                    cents.abs() < 1.0,
                    "key {key} at {sr} Hz is {cents:.2} cents off"
                );
            }
        }
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn decays_at_the_set_rate() {
        let sr = 48_000.0;
        let p = StringParams {
            decay: 2.0,
            ..dry()
        };
        let (mut s, freq) = pluck(p, sr, 60);
        let t60 = p.t60(freq);
        render(&mut s, 0.1);
        let a = rms(&render(&mut s, 0.1));
        render(&mut s, t60 / 3.0 - 0.1);
        let b = rms(&render(&mut s, 0.1));
        // After a third of the T60, about 20 dB down (the fundamental dominates by then;
        // upper partials have gone faster).
        let drop = 20.0 * (a / b).log10();
        assert!((16.0..32.0).contains(&drop), "dropped {drop:.1} dB");
    }

    #[test]
    fn mute_stops_the_string_and_voice_goes_idle() {
        let sr = 48_000.0;
        let p = StringParams { mute: 1.0, ..dry() };
        let (mut s, _) = pluck(p, sr, 48);
        render(&mut s, 0.2);
        s.note(&NoteEvent::Off { id: 1 });
        render(&mut s, 0.5);
        assert!(rms(&render(&mut s, 0.05)) < 1e-4);
        assert_eq!(s.active_voices(), 0);

        // With no mute, note-off leaves it ringing.
        let (mut s, _) = pluck(StringParams { mute: 0.0, ..dry() }, sr, 48);
        render(&mut s, 0.2);
        s.note(&NoteEvent::Off { id: 1 });
        render(&mut s, 0.5);
        assert!(rms(&render(&mut s, 0.05)) > 1e-3);
    }

    #[test]
    fn bend_settles_and_body_stays_finite() {
        let sr = 48_000.0;
        let p = StringParams {
            bend: 40.0,
            body: Body::Large,
            body_mix: 1.0,
            ..dry()
        };
        let (mut s, freq) = pluck(p, sr, 57);
        let x = render(&mut s, 0.6);
        assert!(x.iter().all(|v| v.is_finite() && v.abs() < 4.0));
        let period = measure_period(&x[sr as usize / 2..], sr / freq);
        let cents = 1200.0 * (sr / period / freq).log2();
        assert!(cents.abs() < 5.0, "{cents:.2} cents after the bend");
    }

    #[test]
    fn steals_the_oldest_voice_when_full() {
        let mut s = StringSynth::new(dry(), 48_000.0);
        for id in 0..STRING_VOICES as u64 + 4 {
            s.note(&NoteEvent::On {
                id,
                freq: 220.0,
                key: 57,
                velocity: 90,
                shape: crate::PitchShape::FLAT,
            });
        }
        assert_eq!(s.active_voices(), STRING_VOICES);
        let x = render(&mut s, 0.1);
        assert!(x.iter().all(|v| v.is_finite()));
    }
}
