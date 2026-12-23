//! A mallet synth (modal synthesis): each voice is a few resonators, one per vibrating
//! mode of a bar or tine, struck by a short pulse.
//!
//! A harder mallet makes a shorter pulse, which excites the higher modes more, so
//! brightness comes from the strike itself rather than a filter. Each mode rings with its
//! own decay; the material sets the modes' frequency ratios, levels and relative decays.

use crate::dsp::{Gain, TAU};
use crate::expression::ShapeClock;
use crate::{NoteEvent, Start};

const MODES: usize = 4;
/// Samples between pitch updates while a note bends.
const CONTROL_RATE: u32 = 16;
/// A voice goes idle once its output stays below this level for a block, after the strike.
const SILENT: f32 = 1e-4;

/// What is being struck.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Material {
    /// A tuned wooden bar (marimba-like): modes at 1, 4 and 10, the upper ones short.
    #[default]
    Wood,
    /// A tuned metal bar (vibraphone-like): the same modes, ringing much longer.
    Metal,
    /// An untuned bar (glockenspiel or glass): bright, inharmonic modes.
    Glass,
    /// A tine clamped at one end (kalimba-like): a strong fundamental, high sparse modes.
    Tine,
}

/// A material's modes: frequency ratio, level and decay relative to the fundamental.
struct Modes {
    ratio: [f32; MODES],
    level: [f32; MODES],
    decay: [f32; MODES],
}

impl Material {
    fn modes(self) -> Modes {
        match self {
            Material::Wood => Modes {
                ratio: [1.0, 3.99, 9.9, 0.0],
                level: [1.0, 0.6, 0.3, 0.0],
                decay: [1.0, 0.3, 0.12, 1.0],
            },
            Material::Metal => Modes {
                ratio: [1.0, 3.99, 9.9, 0.0],
                level: [1.0, 0.4, 0.2, 0.0],
                decay: [1.0, 0.55, 0.3, 1.0],
            },
            Material::Glass => Modes {
                ratio: [1.0, 2.756, 5.404, 8.933],
                level: [1.0, 0.5, 0.3, 0.2],
                decay: [1.0, 0.8, 0.6, 0.45],
            },
            Material::Tine => Modes {
                ratio: [1.0, 6.267, 17.55, 0.0],
                level: [1.0, 0.35, 0.15, 0.0],
                decay: [1.0, 0.25, 0.1, 1.0],
            },
        }
    }
}

/// Mallet synth settings. Fractions are 0..1, times in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MalletParams {
    pub material: Material,
    /// Soft yarn mallet (0) to hard plastic (1).
    pub hardness: f32,
    /// Time for the fundamental of middle C to fall 60 dB; other notes scale gently.
    pub decay: f32,
    /// How quickly note-off stops a bar: 0 lets it ring, 1 damps it in ~40 ms.
    pub mute: f32,
    /// Tremolo depth, 0..1 (a vibraphone's motor).
    pub tremolo: f32,
    /// Tremolo rate in Hz.
    pub rate: f32,
    /// Linear output gain.
    pub level: f32,
}

impl Default for MalletParams {
    fn default() -> Self {
        MalletParams {
            material: Material::Wood,
            hardness: 0.5,
            decay: 1.5,
            mute: 0.0,
            tremolo: 0.0,
            rate: 5.0,
            level: 0.5,
        }
    }
}

impl MalletParams {
    fn t60(&self, freq: f32) -> f32 {
        (self.decay * (261.6 / freq).powf(0.4)).clamp(0.02, 60.0)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Mode {
    a1: f32,
    a2: f32,
    /// Input gain: the mode's level, scaled so an impulse rings at that amplitude.
    b: f32,
    y1: f32,
    y2: f32,
    /// Frequency (radians per sample) at the written pitch.
    w: f32,
    /// Pole radius (sets the decay).
    r: f32,
    level: f32,
    decay: f32,
}

impl Mode {
    /// Sets the pole radius for a T60 of `t60` seconds, at the pitch `ratio` gives.
    fn set_decay(&mut self, t60: f32, sr: f32, ratio: f32) {
        self.r = 10f32.powf(-3.0 / (t60.max(0.005) * sr));
        self.retune(ratio);
    }

    /// Moves the mode by a frequency ratio (for bends), keeping its decay.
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
    modes: [Mode; MODES],
    /// Strike pulse: samples left, its length and height.
    pulse_pos: u32,
    pulse_len: u32,
    pulse_height: f32,
    t60: f32,
    quiet: u32,
    /// The note's pitch movement (bends, vibrato).
    pitch: ShapeClock,
    counter: u32,
}

impl Voice {
    fn start(&mut self, n: Start, p: &MalletParams, sr: f32) {
        let Start {
            id,
            freq,
            velocity,
            shape,
        } = n;
        let vel = velocity as f32 / 127.0;
        let m = p.material.modes();
        self.id = id;
        self.active = true;
        self.released = false;
        self.quiet = 0;
        self.counter = 0;
        self.pitch = ShapeClock::start(shape);
        self.t60 = p.t60(freq);
        for k in 0..MODES {
            let f = freq * m.ratio[k];
            let mode = &mut self.modes[k];
            *mode = Mode::default();
            // Modes that don't exist or would alias stay silent.
            if m.ratio[k] <= 0.0 || f >= sr * 0.45 {
                continue;
            }
            mode.w = TAU * f / sr;
            mode.level = m.level[k];
            mode.decay = m.decay[k];
            mode.b = m.level[k] * mode.w.sin();
            mode.set_decay(self.t60 * m.decay[k], sr, self.pitch.ratio);
        }
        // Contact time: about 3 ms for a soft mallet down to 0.2 ms for a hard one, a
        // little shorter when struck harder. A raised cosine of unit area.
        let hard = (p.hardness.clamp(0.0, 1.0) * 0.8 + vel * 0.2).clamp(0.0, 1.0);
        let contact = 0.003 * (0.2f32 / 3.0).powf(hard);
        self.pulse_len = ((contact * sr).round() as u32).max(1);
        self.pulse_pos = 0;
        self.pulse_height = 2.0 / self.pulse_len as f32 * (0.25 + 0.75 * vel);
    }

    fn release(&mut self, p: &MalletParams, sr: f32) {
        if !self.active || self.released {
            return;
        }
        self.released = true;
        let mute = p.mute.clamp(0.0, 1.0);
        if mute > 0.0 {
            let t60 = (self.t60.ln() * (1.0 - mute) + 0.04f32.ln() * mute).exp();
            let ratio = self.pitch.ratio;
            for mode in self.modes.iter_mut().filter(|m| m.level > 0.0) {
                mode.set_decay(t60 * mode.decay, sr, ratio);
            }
        }
    }

    fn render_add(&mut self, out: &mut [f32], sr: f32) {
        if !self.active {
            return;
        }
        let mut peak = 0.0f32;
        // Pitch moves once per chunk, so the per-sample loop stays tight.
        for chunk in out.chunks_mut(CONTROL_RATE as usize) {
            if self.counter > 0 && self.pitch.advance(chunk.len() as f32 / sr) {
                let ratio = self.pitch.ratio;
                for m in self.modes.iter_mut().filter(|m| m.level > 0.0) {
                    m.retune(ratio);
                }
            }
            self.counter = self.counter.wrapping_add(chunk.len() as u32);
            let mut modes = self.modes;
            for sample in chunk.iter_mut() {
                let x = if self.pulse_pos < self.pulse_len {
                    let phase = (self.pulse_pos as f32 + 0.5) / self.pulse_len as f32;
                    self.pulse_pos += 1;
                    0.5 * self.pulse_height * (1.0 - (TAU * phase).cos())
                } else {
                    0.0
                };
                let mut y = 0.0;
                for m in modes.iter_mut() {
                    let v = m.a1 * m.y1 - m.a2 * m.y2 + m.b * x;
                    m.y2 = m.y1;
                    m.y1 = v;
                    y += v;
                }
                *sample += y;
                peak = peak.max(y.abs());
            }
            self.modes = modes;
        }
        if peak < SILENT && self.pulse_pos >= self.pulse_len {
            self.quiet += 1;
            if self.quiet > 1 {
                self.active = false;
                // Clear the state so nothing denormal lingers.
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

pub const MALLET_VOICES: usize = 16;

/// A 16-voice mallet synth with a shared tremolo.
pub struct MalletSynth {
    pub params: MalletParams,
    sr: f32,
    gain: Gain,
    voices: [Voice; MALLET_VOICES],
    age: u64,
    tremolo_phase: f32,
}

impl MalletSynth {
    pub fn new(params: MalletParams, sr: f32) -> Self {
        MalletSynth {
            params,
            sr,
            gain: Gain::new(params.level, sr),
            voices: [Voice::default(); MALLET_VOICES],
            age: 0,
            tremolo_phase: 0.0,
        }
    }

    /// New settings apply to the next notes; sounding bars keep their material and decay.
    pub fn set_params(&mut self, params: MalletParams) {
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
                v.start(n, &p, sr);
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
        let p = self.params;
        let depth = p.tremolo.clamp(0.0, 1.0);
        let inc = p.rate.max(0.0) / self.sr;
        for s in out.iter_mut() {
            if depth > 0.0 {
                *s *= 1.0 - depth * 0.5 * (1.0 - (TAU * self.tremolo_phase).cos());
            }
            self.tremolo_phase = (self.tremolo_phase + inc).fract();
        }
        self.gain.apply(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn strike(p: MalletParams, key: u8, velocity: u8) -> (MalletSynth, f32) {
        let mut s = MalletSynth::new(p, SR);
        let freq = 440.0 * ((key as f32 - 69.0) / 12.0).exp2();
        s.note(&NoteEvent::On {
            id: 1,
            freq,
            key,
            velocity,
            shape: crate::PitchShape::FLAT,
        });
        (s, freq)
    }

    fn render(s: &mut MalletSynth, seconds: f32) -> Vec<f32> {
        let mut out = vec![0.0; (seconds * SR) as usize];
        for chunk in out.chunks_mut(64) {
            s.render(chunk);
        }
        out
    }

    /// Magnitude of the signal's component at `freq` (a single DFT bin).
    fn level_at(x: &[f32], freq: f32) -> f32 {
        let w = TAU as f64 * freq as f64 / SR as f64;
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (n, &v) in x.iter().enumerate() {
            let a = w * n as f64;
            re += v as f64 * a.cos();
            im -= v as f64 * a.sin();
        }
        (re.hypot(im) / x.len() as f64) as f32
    }

    /// The frequency of the strongest component within ±3% of `near`, to a tenth of a cent.
    fn peak_near(x: &[f32], near: f32) -> f32 {
        let mut best = (0.0, near);
        let mut cents = -50.0;
        while cents <= 50.0 {
            let f = near * (cents / 1200.0f32).exp2();
            let l = level_at(x, f);
            if l > best.0 {
                best = (l, f);
            }
            cents += 0.1;
        }
        best.1
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn modes_sit_at_their_ratios() {
        let p = MalletParams {
            material: Material::Glass,
            hardness: 1.0,
            decay: 4.0,
            ..Default::default()
        };
        let (mut s, f) = strike(p, 69, 110);
        let x = render(&mut s, 0.5);
        assert!(x.iter().all(|v| v.is_finite()));
        let cents = |a: f32, b: f32| 1200.0 * (a / b).log2();
        assert!(cents(peak_near(&x, f), f).abs() < 1.0);
        assert!(cents(peak_near(&x, f * 2.756), f * 2.756).abs() < 1.0);
        // Wood: in tune at the fundamental across the range.
        for key in [36u8, 60, 84] {
            let (mut s, f) = strike(MalletParams::default(), key, 100);
            let x = render(&mut s, 0.4);
            let c = cents(peak_near(&x, f), f);
            assert!(c.abs() < 1.0, "key {key}: {c:.2} cents");
        }
    }

    #[test]
    fn follows_a_pitch_bend() {
        let mut s = MalletSynth::new(
            MalletParams {
                material: Material::Metal,
                decay: 4.0,
                ..Default::default()
            },
            SR,
        );
        let freq = 440.0;
        s.note(&NoteEvent::On {
            id: 1,
            freq,
            key: 69,
            velocity: 100,
            shape: crate::PitchShape {
                start: 0.0,
                glides: [
                    crate::expression::ShapeGlide {
                        on: true,
                        at: 0.05,
                        to: 200.0,
                        time: 0.05,
                    },
                    Default::default(),
                ],
                ..crate::PitchShape::FLAT
            },
        });
        render(&mut s, 0.2);
        let x = render(&mut s, 0.4);
        let bent = freq * (200.0f32 / 1200.0).exp2();
        let cents = 1200.0 * (peak_near(&x, bent) / bent).log2();
        assert!(cents.abs() < 2.0, "{cents:.2} cents off the bent pitch");
    }

    #[test]
    fn harder_mallets_are_brighter() {
        let level_of_second_mode = |hardness: f32| {
            let p = MalletParams {
                hardness,
                ..Default::default()
            };
            let (mut s, f) = strike(p, 60, 100);
            let x = render(&mut s, 0.2);
            level_at(&x, f * 3.99) / level_at(&x, f)
        };
        let soft = level_of_second_mode(0.0);
        let hard = level_of_second_mode(1.0);
        assert!(hard > soft * 2.0, "soft {soft}, hard {hard}");
    }

    #[test]
    fn decays_at_the_set_rate() {
        let p = MalletParams {
            material: Material::Metal,
            decay: 2.0,
            hardness: 0.0,
            ..Default::default()
        };
        let (mut s, f) = strike(p, 60, 100);
        let t60 = p.t60(f);
        render(&mut s, 0.1);
        let a = rms(&render(&mut s, 0.1));
        render(&mut s, t60 / 3.0 - 0.1);
        let b = rms(&render(&mut s, 0.1));
        // A third of the T60 is 20 dB on the fundamental (upper modes go faster).
        let drop = 20.0 * (a / b).log10();
        assert!((18.0..26.0).contains(&drop), "dropped {drop:.1} dB");
    }

    #[test]
    fn mute_damps_and_the_voice_goes_idle() {
        let p = MalletParams {
            material: Material::Metal,
            decay: 5.0,
            mute: 1.0,
            ..Default::default()
        };
        let (mut s, _) = strike(p, 60, 100);
        render(&mut s, 0.1);
        s.note(&NoteEvent::Off { id: 1 });
        render(&mut s, 0.4);
        assert_eq!(s.active_voices(), 0);
        // No mute: still ringing.
        let (mut s, _) = strike(MalletParams { mute: 0.0, ..p }, 60, 100);
        render(&mut s, 0.1);
        s.note(&NoteEvent::Off { id: 1 });
        render(&mut s, 0.4);
        assert!(rms(&render(&mut s, 0.05)) > 1e-3);
    }

    #[test]
    fn tremolo_moves_the_level_at_its_rate() {
        let p = MalletParams {
            material: Material::Metal,
            decay: 20.0,
            tremolo: 1.0,
            rate: 4.0,
            ..Default::default()
        };
        let (mut s, _) = strike(p, 60, 100);
        let x = render(&mut s, 1.0);
        // RMS over 1/16 s windows: lowest near the tremolo's troughs (every 1/4 s).
        let w = (SR / 16.0) as usize;
        let levels: Vec<f32> = x.chunks(w).map(rms).collect();
        let (lo, hi) = levels[2..]
            .iter()
            .fold((f32::MAX, 0.0f32), |(lo, hi), &l| (lo.min(l), hi.max(l)));
        assert!(hi > lo * 4.0, "lo {lo}, hi {hi}");
    }

    #[test]
    fn steals_when_full_and_stays_bounded() {
        let mut s = MalletSynth::new(MalletParams::default(), SR);
        for id in 0..MALLET_VOICES as u64 + 5 {
            s.note(&NoteEvent::On {
                id,
                freq: 300.0 + id as f32 * 20.0,
                key: 60,
                velocity: 127,
                shape: crate::PitchShape::FLAT,
            });
        }
        assert_eq!(s.active_voices(), MALLET_VOICES);
        let x = render(&mut s, 0.2);
        assert!(x.iter().all(|v| v.is_finite() && v.abs() < 8.0));
    }
}
