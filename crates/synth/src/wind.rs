//! A wind synth: one breath-driven voice for flutes, shakuhachi, pan pipes and ocarina.
//!
//! The tone is a few harmonics of a sine, brighter as the breath gets stronger. The breath
//! is noise that pulses once per period of the tone (as the jet does in a real flute,
//! which makes the ear hear it as part of the note rather than beside it) and then rings
//! through the bore: a short feedback delay tuned to the note, so the noise gathers
//! around every harmonic. At low breath the noise leads and the tone follows, so a slow
//! attack starts as air before the note speaks. A tongued attack overblows for a moment:
//! the upper harmonics speak first, with a puff through the bore.
//!
//! The voice is monophonic, like the instrument: the newest note wins, and with Legato on
//! overlapping notes slide into each other without a new attack.

use crate::dsp::{time_coef, Gain, Noise, Svf, TAU};
use crate::expression::ShapeClock;
use crate::{NoteEvent, PitchShape};

/// Samples between control updates (pitch, filters, vibrato).
const CONTROL_RATE: usize = 16;
/// The voice goes idle once the breath falls below this.
const SILENT: f32 = 1e-4;
/// How long the chiff lasts (time to 1/e), in seconds.
const CHIFF_TIME: f32 = 0.03;
/// The bore's delay line (a power of two): room for one period down to 20 Hz at 96 kHz.
const BORE: usize = 8192;
/// The bore's loop low-pass coefficient, and its delay in samples (taken off the loop).
const BORE_LP: f32 = 0.7;
const BORE_LP_DELAY: f32 = (1.0 - BORE_LP) / BORE_LP;
/// Instrument vibrato starts this long into a tongued note, then fades in.
const VIBRATO_DELAY: f32 = 0.3;
const VIBRATO_FADE: f32 = 0.4;
/// A tongued note on a sounding one stops the air this long, in seconds.
const TONGUE: f32 = 0.025;

/// The bore: open at both ends (flute, shakuhachi) or closed at one (pan pipes), which
/// keeps only the odd harmonics and sounds hollower.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Bore {
    #[default]
    Open,
    Closed,
}

/// Wind synth settings. Fractions are 0..1, times in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindParams {
    /// How much breath noise there is around the tone.
    pub breath: f32,
    /// How widely the breath spreads around each harmonic: focused and pitched (0) to
    /// airy (1).
    pub width: f32,
    /// Harmonic richness: a near-pure ocarina (0) to a bright, edgy flute (1).
    pub tone: f32,
    /// The overblown start of a tongued attack.
    pub chiff: f32,
    pub attack: f32,
    pub release: f32,
    /// Slide time between overlapping notes with Legato on.
    pub slide: f32,
    pub legato: bool,
    pub bore: Bore,
    /// Breath vibrato depth (mostly level, a little pitch), arriving after the attack.
    pub vibrato: f32,
    pub rate: f32,
    /// Slow unsteadiness in pitch and level, as from a player's breath.
    pub wander: f32,
    /// Linear output gain.
    pub level: f32,
}

impl Default for WindParams {
    fn default() -> Self {
        WindParams {
            breath: 0.5,
            width: 0.5,
            tone: 0.4,
            chiff: 0.5,
            attack: 0.08,
            release: 0.15,
            slide: 0.08,
            legato: true,
            bore: Bore::Open,
            vibrato: 0.3,
            rate: 5.0,
            wander: 0.3,
            level: 0.5,
        }
    }
}

/// A one-voice wind instrument.
pub struct WindSynth {
    pub params: WindParams,
    sr: f32,
    gain: Gain,
    /// Held notes, most recent last: (id, freq, velocity, shape).
    held: Vec<(u64, f32, u8, PitchShape)>,
    /// The note sounding (or releasing), if any.
    id: u64,
    active: bool,
    released: bool,

    // Pitch: the written frequency (sliding in log2 Hz) and its expression.
    log_freq: f32,
    target_log_freq: f32,
    slide_coef: f32,
    pitch: ShapeClock,
    freq: f32,

    // The tone: a rotating phasor (sin, cos) and its per-sample rotation.
    s: f32,
    c: f32,
    rot_cos: f32,
    rot_sin: f32,

    // Breath: an envelope towards a target level.
    env: f32,
    target: f32,
    attack_coef: f32,
    release_coef: f32,
    /// Brightness from velocity (0..1), followed smoothly.
    vel: f32,
    vel_target: f32,
    chiff: f32,
    chiff_coef: f32,
    /// Samples left in a tongue stop, the breath it falls to, and how fast.
    tongue: u32,
    tongue_level: f32,
    tongue_coef: f32,

    // Noise, the bore it rings through, and a little direct air.
    noise: Noise,
    bore: Vec<f32>,
    bore_write: usize,
    /// The loop delay in samples, and the loop's filter state.
    bore_delay: f32,
    bore_lp: f32,
    air: Svf,
    /// Low-passed noise that roughens the tone's level.
    jitter: f32,

    // Slow movement.
    since: f32,
    vibrato_phase: f32,
    wander: f32,
    wander_target: f32,
    wander_clock: f32,
}

impl WindSynth {
    pub fn new(params: WindParams, sr: f32) -> Self {
        let mut air = Svf::default();
        air.set(3000.0, 0.1, sr);
        let mut s = WindSynth {
            params,
            sr,
            gain: Gain::new(params.level, sr),
            held: Vec::with_capacity(16),
            id: 0,
            active: false,
            released: false,
            log_freq: 440f32.log2(),
            target_log_freq: 440f32.log2(),
            slide_coef: 0.0,
            pitch: ShapeClock::default(),
            freq: 440.0,
            s: 0.0,
            c: 1.0,
            rot_cos: 1.0,
            rot_sin: 0.0,
            env: 0.0,
            target: 0.0,
            attack_coef: 0.0,
            release_coef: 0.0,
            vel: 0.0,
            vel_target: 0.0,
            chiff: 0.0,
            chiff_coef: time_coef(CHIFF_TIME, sr),
            tongue: 0,
            tongue_level: 0.0,
            tongue_coef: time_coef(0.004, sr),
            noise: Noise::seeded(0x0b1e_55ed),
            bore: vec![0.0; BORE],
            bore_write: 0,
            bore_delay: 100.0,
            bore_lp: 0.0,
            air,
            jitter: 0.0,
            since: 0.0,
            vibrato_phase: 0.0,
            wander: 0.0,
            wander_target: 0.0,
            wander_clock: 0.0,
        };
        s.set_params(params);
        s
    }

    pub fn set_params(&mut self, params: WindParams) {
        self.gain.set(params.level);
        self.params = params;
        self.attack_coef = time_coef(params.attack.max(0.002) / 3.0, self.sr);
        self.release_coef = time_coef(params.release.max(0.005) / 4.0, self.sr);
        self.slide_coef = time_coef(params.slide.max(0.0) / 3.0, self.sr / CONTROL_RATE as f32);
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
                let sounding = self.active && !self.released && !self.held.is_empty();
                if self.held.len() == self.held.capacity() {
                    self.held.remove(0);
                }
                self.held.push((id, freq, velocity, shape));
                if sounding && self.params.legato {
                    self.slide_to(id, freq, velocity, ShapeClock::start(shape));
                } else {
                    self.attack(id, freq, velocity, shape);
                }
            }
            NoteEvent::Off { id } => {
                let was_top = self.held.last().map(|h| h.0) == Some(id);
                self.held.retain(|h| h.0 != id);
                if !was_top {
                    return;
                }
                match self.held.last() {
                    Some(&(prev, freq, velocity, shape)) => {
                        // Back to a held note: its bends are over, its vibrato goes on.
                        let mut pitch = ShapeClock::start(shape);
                        pitch.advance(10.0);
                        self.slide_to(prev, freq, velocity, pitch);
                    }
                    None => self.release(),
                }
            }
        }
    }

    /// A tongued note: a chiff, and the breath rising from where it is.
    fn attack(&mut self, id: u64, freq: f32, velocity: u8, shape: PitchShape) {
        let vel = velocity as f32 / 127.0;
        let was_sounding = self.active && self.env > 0.05;
        self.id = id;
        self.active = true;
        self.released = false;
        self.log_freq = self.clamp_freq(freq).log2();
        self.target_log_freq = self.log_freq;
        self.pitch = ShapeClock::start(shape);
        self.target = 0.3 + 0.7 * vel;
        self.vel_target = vel;
        if !was_sounding {
            self.vel = vel;
            self.since = 0.0;
        } else {
            // The tongue stops the air for a moment.
            self.tongue = (TONGUE * self.sr) as u32;
            self.tongue_level = self.env * 0.35;
        }
        self.chiff = self.params.chiff.clamp(0.0, 1.0) * (0.4 + 0.6 * vel);
        self.update(0.0);
    }

    /// A slurred note: the pitch slides there with no new attack.
    fn slide_to(&mut self, id: u64, freq: f32, velocity: u8, pitch: ShapeClock) {
        let vel = velocity as f32 / 127.0;
        self.id = id;
        self.target_log_freq = self.clamp_freq(freq).log2();
        self.pitch = pitch;
        self.target = 0.3 + 0.7 * vel;
        self.vel_target = vel;
        // A finger landing makes a faint click.
        self.chiff = self.chiff.max(0.1 * self.params.chiff.clamp(0.0, 1.0));
    }

    fn release(&mut self) {
        self.released = true;
        self.target = 0.0;
    }

    pub fn release_all(&mut self) {
        self.held.clear();
        if self.active {
            self.release();
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// The highest note keeps its fifth harmonic below 21 kHz at 44.1 kHz.
    fn clamp_freq(&self, freq: f32) -> f32 {
        freq.clamp(20.0, self.sr / 11.0)
    }

    /// Control-rate update after `dt` seconds: pitch, vibrato, wander and filters.
    fn update(&mut self, dt: f32) {
        let p = self.params;
        self.since += dt;
        self.log_freq =
            self.target_log_freq + (self.log_freq - self.target_log_freq) * self.slide_coef;
        self.pitch.advance(dt);
        self.vel += (self.vel_target - self.vel) * (1.0 - time_coef(0.05, 1.0 / dt.max(1e-6)));

        // Wander: a new random target every quarter second, smoothly approached.
        self.wander_clock += dt;
        if self.wander_clock >= 0.25 {
            self.wander_clock -= 0.25;
            self.wander_target = self.noise.next();
        }
        self.wander += (self.wander_target - self.wander) * (dt / 0.3).min(1.0);

        // Vibrato fades in after the delay.
        self.vibrato_phase = (self.vibrato_phase + p.rate.max(0.0) * dt).fract();
        let vib = (TAU * self.vibrato_phase).sin() * self.vibrato_depth();

        let cents = 15.0 * vib + 6.0 * p.wander.clamp(0.0, 1.0) * self.wander;
        let freq = (self.log_freq.exp2() * self.pitch.ratio * (cents / 1200.0).exp2())
            .clamp(20.0, self.sr / 11.0);
        if freq != self.freq || dt == 0.0 {
            self.freq = freq;
            let w = TAU * freq / self.sr;
            self.rot_cos = w.cos();
            self.rot_sin = w.sin();
            // One period for an open bore; half, with the feedback inverted, for a
            // closed one, which then resonates on the odd harmonics only.
            let period = match p.bore {
                Bore::Open => self.sr / freq,
                Bore::Closed => self.sr / (2.0 * freq),
            };
            self.bore_delay = (period - BORE_LP_DELAY).clamp(2.0, (BORE - 2) as f32);
        }
        // Keep the phasor on the unit circle.
        let g = 1.5 - 0.5 * (self.s * self.s + self.c * self.c);
        self.s *= g;
        self.c *= g;
    }

    /// Vibrato depth now, 0..1: after the delay it fades in over a moment.
    fn vibrato_depth(&self) -> f32 {
        let since = self.since - VIBRATO_DELAY;
        if since <= 0.0 {
            return 0.0;
        }
        self.params.vibrato.clamp(0.0, 1.0) * (since / VIBRATO_FADE).min(1.0)
    }

    /// Renders mono into `out` (overwriting it).
    pub fn render(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        if !self.active {
            self.gain.set_quiet(true);
            return;
        }
        let p = self.params;
        let breath = p.breath.clamp(0.0, 1.0);
        let tone = p.tone.clamp(0.0, 1.0);
        let wander = p.wander.clamp(0.0, 1.0);
        let dt = CONTROL_RATE as f32 / self.sr;
        let jitter_k = 1.0 - (-TAU * 300.0 / self.sr).exp();
        // The bore's feedback: from 0.98 (narrow peaks at each harmonic) down to 0.5, with
        // its output scaled so the breath's level doesn't depend on the width.
        let width = p.width.clamp(0.0, 1.0);
        let feedback = 1.0 - 0.02 * 25f32.powf(width);
        let feedback = match p.bore {
            Bore::Open => feedback,
            Bore::Closed => -feedback,
        };
        // (The loop's low-pass takes more from narrow peaks, hence the correction, which
        // keeps the breath within about a decibel across the range; measured.)
        let bore_gain = (1.0 - feedback * feedback).sqrt() * 10f32.powf((3.9 - 7.7 * width) / 20.0);
        // At 100% the breath is about 8 dB under the tone.
        let amount = 0.64 * breath;
        let (delay_whole, delay_frac) = (
            self.bore_delay.floor() as usize,
            self.bore_delay - self.bore_delay.floor(),
        );
        for chunk in out.chunks_mut(CONTROL_RATE) {
            self.update(dt);
            let vib = (TAU * self.vibrato_phase).sin() * self.vibrato_depth();
            let swell = 1.0 + 0.3 * vib + 0.12 * wander * self.wander;
            // Louder breath brightens the tone.
            let bright = tone * (0.4 + 0.6 * self.vel) * (0.5 + 0.5 * self.env);
            let (a2, a3, a5) = match p.bore {
                Bore::Open => (0.5 * bright, 0.3 * bright * bright, 0.0),
                Bore::Closed => (0.0, 0.45 * bright, 0.2 * bright * bright),
            };
            let norm = 1.0 / (1.0 + 0.5 * (a2 + a3 + a5));
            let coef = if self.target > self.env {
                self.attack_coef
            } else {
                self.release_coef
            };
            for sample in chunk.iter_mut() {
                if self.tongue > 0 {
                    self.tongue -= 1;
                    self.env =
                        self.tongue_level + (self.env - self.tongue_level) * self.tongue_coef;
                } else {
                    self.env = self.target + (self.env - self.target) * coef;
                }
                // Advance the phasor and build the harmonics from it.
                let (s, c) = (self.s, self.c);
                self.s = s * self.rot_cos + c * self.rot_sin;
                self.c = c * self.rot_cos - s * self.rot_sin;
                let s2 = s * s;
                let h2 = 2.0 * s * c;
                let h3 = s * (3.0 - 4.0 * s2);
                let h5 = s * (5.0 - 20.0 * s2 + 16.0 * s2 * s2);
                let harmonics = (s + a2 * h2 + a3 * h3 + a5 * h5) * norm;

                let n = self.noise.next();
                self.jitter += jitter_k * (n - self.jitter);
                let air = self.air.tick(n).1;
                // The chiff: the upper harmonics speak first, and a puff goes through the
                // bore. It stops outright once inaudible, so it never decays into denormals.
                let chiff = self.chiff;
                if chiff > 0.0 {
                    self.chiff *= self.chiff_coef;
                    if self.chiff < 1e-6 {
                        self.chiff = 0.0;
                    }
                }
                let overblow = match p.bore {
                    Bore::Open => 0.6 * h2 + 0.3 * h3,
                    Bore::Closed => 0.6 * h3 + 0.3 * h5,
                };

                // The tone speaks as the square of the breath, so noise leads it in.
                let e = self.env * swell;
                // The jet's noise pulses once a period, peaking with the tone.
                let pulse = 0.5 + 0.5 * c;
                let jet = n * (0.3 + 1.4 * pulse * pulse) * (amount * e + chiff);
                // Through the bore (linear interpolation reads the fractional delay).
                let read = |k: usize| self.bore[(self.bore_write + BORE - k) & (BORE - 1)];
                let a = read(delay_whole);
                let delayed = a + delay_frac * (read(delay_whole + 1) - a);
                self.bore_lp += BORE_LP * (delayed - self.bore_lp);
                let ring = crate::dsp::flush(jet + feedback * self.bore_lp);
                self.bore[self.bore_write] = ring;
                self.bore_write = (self.bore_write + 1) & (BORE - 1);

                let voiced = harmonics * (1.0 + breath * self.jitter);
                let breathy = ring * bore_gain + 0.15 * amount * e * air;
                *sample = 0.5 * (e * e * voiced + breathy) + 0.5 * chiff * overblow;
            }
        }
        if self.released && self.env < SILENT && self.chiff < SILENT {
            self.active = false;
            self.env = 0.0;
            self.bore.fill(0.0);
            self.bore_lp = 0.0;
        }
        self.gain.apply(out);
    }

    pub fn current_freq(&self) -> f32 {
        self.freq
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn on(id: u64, freq: f32) -> NoteEvent {
        NoteEvent::On {
            id,
            freq,
            key: 69,
            velocity: 100,
            shape: PitchShape::FLAT,
        }
    }

    fn render(s: &mut WindSynth, seconds: f32) -> Vec<f32> {
        let mut out = vec![0.0; (seconds * SR) as usize];
        for chunk in out.chunks_mut(64) {
            s.render(chunk);
        }
        out
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// Steady settings, so pitch can be measured exactly.
    fn steady() -> WindParams {
        WindParams {
            breath: 0.0,
            vibrato: 0.0,
            wander: 0.0,
            chiff: 0.0,
            ..Default::default()
        }
    }

    /// The fundamental's frequency, by counting upward zero crossings of the low-passed
    /// signal (the tone is mostly fundamental).
    fn pitch_of(x: &[f32]) -> f32 {
        let mut lp = 0.0;
        let mut prev = 0.0;
        let mut first = None;
        let mut last = 0;
        let mut count = 0;
        for (i, &v) in x.iter().enumerate() {
            lp += 0.2 * (v - lp);
            if prev <= 0.0 && lp > 0.0 {
                if first.is_none() {
                    first = Some(i);
                } else {
                    count += 1;
                    last = i;
                }
            }
            prev = lp;
        }
        count as f32 * SR / (last - first.unwrap()) as f32
    }

    #[test]
    fn plays_in_tune_and_releases() {
        let mut s = WindSynth::new(steady(), SR);
        s.note(&on(1, 440.0));
        let x = render(&mut s, 0.6);
        assert!(x.iter().all(|v| v.is_finite()));
        let f = pitch_of(&x[SR as usize / 5..]);
        assert!((f - 440.0).abs() < 0.5, "{f}");
        assert!(rms(&x[SR as usize / 2..]) > 0.05);
        s.note(&NoteEvent::Off { id: 1 });
        render(&mut s, 1.0);
        assert!(!s.is_active());
        assert!(rms(&render(&mut s, 0.05)) == 0.0);
    }

    #[test]
    fn legato_slides_without_a_new_attack() {
        let p = WindParams {
            slide: 0.1,
            ..steady()
        };
        let mut s = WindSynth::new(p, SR);
        s.note(&on(1, 440.0));
        render(&mut s, 0.4);
        s.note(&on(2, 660.0));
        // Partway: between the two pitches.
        render(&mut s, 0.03);
        let mid = s.current_freq();
        assert!(mid > 445.0 && mid < 655.0, "{mid}");
        let x = render(&mut s, 0.5);
        assert!((pitch_of(&x[SR as usize / 5..]) - 660.0).abs() < 1.0);
        // Letting go of the top note goes back to the held one.
        s.note(&NoteEvent::Off { id: 2 });
        render(&mut s, 0.5);
        assert!((s.current_freq() - 440.0).abs() < 1.0);

        // Without legato, a new note jumps (and is tongued).
        let mut s = WindSynth::new(WindParams { legato: false, ..p }, SR);
        s.note(&on(1, 440.0));
        render(&mut s, 0.3);
        s.note(&on(2, 660.0));
        render(&mut s, 0.001);
        assert!((s.current_freq() - 660.0).abs() < 1.0);
    }

    #[test]
    fn tonguing_a_sounding_note_does_not_click() {
        let p = WindParams {
            legato: false,
            ..steady()
        };
        let mut s = WindSynth::new(p, SR);
        s.note(&on(1, 440.0));
        let before = render(&mut s, 0.4);
        let step = |x: &[f32]| {
            x.windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max)
        };
        let steady_step = step(&before[SR as usize / 5..]);
        s.note(&on(2, 440.0));
        let after = render(&mut s, 0.1);
        let mut joined = before[before.len() - 1..].to_vec();
        joined.extend(&after);
        assert!(
            step(&joined) < 1.2 * steady_step,
            "{} vs {steady_step}",
            step(&joined)
        );
        // The air does stop for a moment.
        let rms_at = |x: &[f32], ms: f32| rms(&x[(ms * 48.0) as usize..][..240]);
        assert!(rms_at(&after, 20.0) < 0.6 * rms_at(&before, 300.0));
    }

    #[test]
    fn the_chiff_ends_rather_than_fading_into_denormals() {
        let mut s = WindSynth::new(WindParams::default(), SR);
        s.note(&on(1, 440.0));
        render(&mut s, 1.0);
        assert_eq!(s.chiff, 0.0);
    }

    #[test]
    fn follows_a_pitch_bend() {
        let shape = PitchShape {
            start: -100.0,
            glides: [
                crate::expression::ShapeGlide {
                    on: true,
                    at: 0.0,
                    to: 0.0,
                    time: 0.1,
                },
                Default::default(),
            ],
            ..PitchShape::FLAT
        };
        let mut s = WindSynth::new(steady(), SR);
        s.note(&NoteEvent::On {
            id: 1,
            freq: 440.0,
            key: 69,
            velocity: 100,
            shape,
        });
        let start = s.current_freq();
        assert!(
            (start / 440.0 - (-100f32 / 1200.0).exp2()).abs() < 0.003,
            "{start}"
        );
        let x = render(&mut s, 0.5);
        assert!((pitch_of(&x[SR as usize / 5..]) - 440.0).abs() < 0.5);
    }

    #[test]
    fn breath_and_chiff_add_noise() {
        // With breath, energy appears far above the harmonics.
        let high = |p: WindParams| {
            let mut s = WindSynth::new(p, SR);
            s.note(&on(1, 220.0));
            let x = render(&mut s, 0.5);
            let mut hp = Svf::default();
            hp.set(6000.0, 0.0, SR);
            let y: Vec<f32> = x[SR as usize / 4..].iter().map(|&v| hp.tick(v).2).collect();
            rms(&y)
        };
        let clean = high(steady());
        let breathy = high(WindParams {
            breath: 0.8,
            ..steady()
        });
        assert!(breathy > 10.0 * clean, "{breathy} vs {clean}");

        // The chiff is loud at the attack and gone soon after.
        let mut s = WindSynth::new(
            WindParams {
                chiff: 1.0,
                attack: 0.2,
                ..steady()
            },
            SR,
        );
        s.note(&on(1, 440.0));
        let x = render(&mut s, 0.4);
        let early = rms(&x[..480]);
        let quiet = WindSynth::new(
            WindParams {
                attack: 0.2,
                ..steady()
            },
            SR,
        );
        let mut quiet = quiet;
        quiet.note(&on(1, 440.0));
        let y = render(&mut quiet, 0.4);
        assert!(early > 3.0 * rms(&y[..480]), "chiff at the attack");
        assert!((rms(&x[SR as usize / 4..]) - rms(&y[SR as usize / 4..])).abs() < 0.01);
    }

    #[test]
    fn breath_rings_on_the_harmonics() {
        // The breath alone: the same synth with and without it (same noise), subtracted.
        let breath_of = |bore: Bore| {
            let p = WindParams {
                bore,
                width: 0.0,
                ..steady()
            };
            let run = |breath: f32| {
                let mut s = WindSynth::new(WindParams { breath, ..p }, SR);
                s.note(&on(1, 200.0));
                render(&mut s, 1.0)[SR as usize / 2..].to_vec()
            };
            let (with, without) = (run(1.0), run(0.0));
            let d: Vec<f32> = with.iter().zip(&without).map(|(a, b)| a - b).collect();
            d
        };
        let level = |x: &[f32], f: f32| {
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for (i, &v) in x.iter().enumerate() {
                let ph = TAU * f * i as f32 / SR;
                re += v * ph.cos();
                im += v * ph.sin();
            }
            (re * re + im * im).sqrt()
        };
        let open = breath_of(Bore::Open);
        assert!(
            level(&open, 400.0) > 4.0 * level(&open, 500.0),
            "open: on the 2nd harmonic"
        );
        let closed = breath_of(Bore::Closed);
        assert!(
            level(&closed, 600.0) > 4.0 * level(&closed, 400.0),
            "closed: odd only"
        );
    }

    #[test]
    fn closed_bore_drops_even_harmonics() {
        // Magnitude of harmonic k by correlation over whole periods.
        let harmonic = |x: &[f32], f: f32, k: f32| {
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for (i, &v) in x.iter().enumerate() {
                let ph = TAU * f * k * i as f32 / SR;
                re += v * ph.cos();
                im += v * ph.sin();
            }
            (re * re + im * im).sqrt() / x.len() as f32
        };
        for (bore, even) in [(Bore::Open, true), (Bore::Closed, false)] {
            let mut s = WindSynth::new(
                WindParams {
                    bore,
                    tone: 1.0,
                    ..steady()
                },
                SR,
            );
            s.note(&on(1, 300.0));
            render(&mut s, 0.3);
            let x = render(&mut s, 0.5);
            let (h1, h2, h3) = (
                harmonic(&x, 300.0, 1.0),
                harmonic(&x, 300.0, 2.0),
                harmonic(&x, 300.0, 3.0),
            );
            assert!(h3 > 0.05 * h1, "{bore:?} has a third harmonic");
            assert_eq!(h2 > 0.05 * h1, even, "{bore:?}: h2 {h2} h1 {h1}");
        }
    }

    #[test]
    fn stays_finite_across_the_range() {
        let p = WindParams {
            breath: 1.0,
            tone: 1.0,
            chiff: 1.0,
            vibrato: 1.0,
            wander: 1.0,
            ..Default::default()
        };
        for key in (24..=108).step_by(12) {
            let mut s = WindSynth::new(p, 44_100.0);
            s.note(&on(1, 440.0 * ((key as f32 - 69.0) / 12.0).exp2()));
            let mut out = vec![0.0; 44_100];
            for c in out.chunks_mut(64) {
                s.render(c);
            }
            assert!(
                out.iter().all(|v| v.is_finite() && v.abs() < 2.0),
                "key {key}"
            );
        }
    }
}
