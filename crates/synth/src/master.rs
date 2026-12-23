//! Tools for the end of the mix: a three-band EQ, a compressor and a lookahead limiter.
//! All are stereo; the compressor and limiter link both channels so the image stays put.

use crate::dsp::{flush, time_coef, Biquad, BiquadShape, Gain};

// ---- EQ ----------------------------------------------------------------------------

/// Three-band EQ settings: a low shelf, a peak and a high shelf. Gains in dB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqParams {
    pub low_freq: f32,
    pub low_gain: f32,
    pub mid_freq: f32,
    pub mid_gain: f32,
    pub mid_q: f32,
    pub high_freq: f32,
    pub high_gain: f32,
}

impl Default for EqParams {
    fn default() -> Self {
        EqParams {
            low_freq: 120.0,
            low_gain: 0.0,
            mid_freq: 1000.0,
            mid_gain: 0.0,
            mid_q: 0.7,
            high_freq: 8000.0,
            high_gain: 0.0,
        }
    }
}

pub struct Eq {
    pub params: EqParams,
    sr: f32,
    /// Low, mid and high bands for each channel.
    left: [Biquad; 3],
    right: [Biquad; 3],
}

impl Eq {
    pub fn new(params: EqParams, sr: f32) -> Self {
        let mut eq = Eq {
            params,
            sr,
            left: [Biquad::default(); 3],
            right: [Biquad::default(); 3],
        };
        eq.set_params(params);
        eq
    }

    pub fn set_params(&mut self, p: EqParams) {
        self.params = p;
        for bands in [&mut self.left, &mut self.right] {
            bands[0].set(BiquadShape::LowShelf, p.low_freq, p.low_gain, 0.7, self.sr);
            bands[1].set(BiquadShape::Peak, p.mid_freq, p.mid_gain, p.mid_q, self.sr);
            bands[2].set(
                BiquadShape::HighShelf,
                p.high_freq,
                p.high_gain,
                0.7,
                self.sr,
            );
        }
    }

    /// Whether every band is flat (the EQ passes audio through untouched).
    fn flat(&self) -> bool {
        let p = &self.params;
        p.low_gain == 0.0 && p.mid_gain == 0.0 && p.high_gain == 0.0
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if self.flat() {
            return;
        }
        for (xl, xr) in l.iter_mut().zip(r.iter_mut()) {
            for (bl, br) in self.left.iter_mut().zip(self.right.iter_mut()) {
                *xl = bl.process(*xl);
                *xr = br.process(*xr);
            }
        }
    }
}

// ---- Compressor --------------------------------------------------------------------

/// Compressor settings. Levels in dB, times in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompressorParams {
    pub threshold: f32,
    /// 1 or more (1 does nothing).
    pub ratio: f32,
    pub attack: f32,
    pub release: f32,
    /// Gain added after compression, in dB.
    pub makeup: f32,
}

impl Default for CompressorParams {
    fn default() -> Self {
        CompressorParams {
            threshold: -18.0,
            ratio: 2.0,
            attack: 0.01,
            release: 0.2,
            makeup: 0.0,
        }
    }
}

/// Width of the soft knee in dB.
const KNEE: f32 = 6.0;

/// A feed-forward peak compressor with a soft knee, linked across both channels.
pub struct Compressor {
    pub params: CompressorParams,
    sr: f32,
    /// Current gain change in dB (0 or less).
    env: f32,
    attack: f32,
    release: f32,
    makeup: Gain,
}

impl Compressor {
    pub fn new(params: CompressorParams, sr: f32) -> Self {
        let mut c = Compressor {
            params,
            sr,
            env: 0.0,
            attack: 0.0,
            release: 0.0,
            makeup: Gain::new(1.0, sr),
        };
        c.set_params(params);
        c
    }

    pub fn set_params(&mut self, p: CompressorParams) {
        self.params = p;
        self.attack = time_coef(p.attack.max(1e-4), self.sr);
        self.release = time_coef(p.release.max(1e-3), self.sr);
        self.makeup.set(10f32.powf(p.makeup / 20.0));
    }

    /// Gain change in dB for an input level in dB (the static curve).
    fn curve(&self, level: f32) -> f32 {
        let p = &self.params;
        let slope = 1.0 / p.ratio.max(1.0) - 1.0;
        let over = level - p.threshold;
        if 2.0 * over < -KNEE {
            0.0
        } else if 2.0 * over.abs() <= KNEE {
            slope * (over + KNEE / 2.0).powi(2) / (2.0 * KNEE)
        } else {
            slope * over
        }
    }

    /// The current gain reduction in dB (0 or negative), for meters and tests.
    pub fn reduction(&self) -> f32 {
        self.env
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        for (xl, xr) in l.iter_mut().zip(r.iter_mut()) {
            let peak = xl.abs().max(xr.abs()).max(1e-6);
            let target = self.curve(20.0 * peak.log10());
            let coef = if target < self.env {
                self.attack
            } else {
                self.release
            };
            self.env = target + flush((self.env - target) * coef);
            let g = 10f32.powf(self.env / 20.0);
            *xl *= g;
            *xr *= g;
        }
        self.makeup.apply_stereo(l, r);
    }
}

// ---- Limiter -----------------------------------------------------------------------

/// Limiter settings: input gain and ceiling in dB, release in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimiterParams {
    pub gain: f32,
    pub ceiling: f32,
    pub release: f32,
}

impl Default for LimiterParams {
    fn default() -> Self {
        LimiterParams {
            gain: 0.0,
            ceiling: -1.0,
            release: 0.12,
        }
    }
}

/// How far ahead the limiter looks, in seconds (also its latency).
pub const LOOKAHEAD: f32 = 0.005;

/// A brickwall limiter that looks ahead, so no sample passes the ceiling and gain moves
/// smoothly. The audio is delayed by the lookahead minus one sample.
///
/// Per sample: the gain needed to keep the peak under the ceiling goes through a release
/// envelope (which may fall instantly but rises slowly), then a running minimum over the
/// lookahead, then a moving average of the same length. Every value averaged for a
/// sample's output covers that sample, so the average never exceeds the gain it needs.
pub struct Limiter {
    pub params: LimiterParams,
    sr: f32,
    len: usize,
    pos: usize,
    delay_l: Vec<f32>,
    delay_r: Vec<f32>,
    /// Running minimum: a monotonic queue of (sample number, gain), oldest first,
    /// stored in a ring of `len` slots.
    queue: Vec<(u64, f32)>,
    q_head: usize,
    q_len: usize,
    n: u64,
    /// Moving average of the running minimum.
    window: Vec<f32>,
    sum: f64,
    envelope: f32,
    release: f32,
    gain: Gain,
}

impl Limiter {
    pub fn new(params: LimiterParams, sr: f32) -> Self {
        let len = ((LOOKAHEAD * sr).round() as usize).max(2);
        let mut lim = Limiter {
            params,
            sr,
            len,
            pos: 0,
            delay_l: vec![0.0; len],
            delay_r: vec![0.0; len],
            queue: vec![(0, 1.0); len],
            q_head: 0,
            q_len: 0,
            n: 0,
            window: vec![1.0; len],
            sum: len as f64,
            envelope: 1.0,
            release: 0.0,
            gain: Gain::new(1.0, sr),
        };
        lim.set_params(params);
        lim
    }

    pub fn set_params(&mut self, p: LimiterParams) {
        self.params = p;
        self.release = time_coef(p.release.max(0.001), self.sr);
        self.gain.set(10f32.powf(p.gain / 20.0));
    }

    /// Latency in samples.
    pub fn latency(&self) -> usize {
        self.len - 1
    }

    #[inline]
    fn running_min(&mut self, g: f32) -> f32 {
        let len = self.len;
        // Drop queued values that can no longer be the minimum.
        while self.q_len > 0 {
            let back = (self.q_head + self.q_len - 1) % len;
            if self.queue[back].1 >= g {
                self.q_len -= 1;
            } else {
                break;
            }
        }
        // Drop the oldest if it has left the window (the queue holds at most `len`).
        if self.q_len > 0 && self.queue[self.q_head].0 + len as u64 <= self.n {
            self.q_head = (self.q_head + 1) % len;
            self.q_len -= 1;
        }
        let slot = (self.q_head + self.q_len) % len;
        self.queue[slot] = (self.n, g);
        self.q_len += 1;
        self.queue[self.q_head].1
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        self.gain.apply_stereo(l, r);
        let ceiling = 10f32.powf(self.params.ceiling.min(0.0) / 20.0);
        let len = self.len;
        for (xl, xr) in l.iter_mut().zip(r.iter_mut()) {
            let (il, ir) = (*xl, *xr);
            let peak = il.abs().max(ir.abs());
            let needed = if peak > ceiling { ceiling / peak } else { 1.0 };
            self.envelope = (1.0 - (1.0 - self.envelope) * self.release).min(needed);
            let m = self.running_min(self.envelope);
            self.sum += (m - self.window[self.pos]) as f64;
            self.window[self.pos] = m;
            let g = (self.sum / len as f64) as f32;
            // Write the new sample, then read the one written `len - 1` samples ago.
            self.delay_l[self.pos] = il;
            self.delay_r[self.pos] = ir;
            self.pos = (self.pos + 1) % len;
            *xl = self.delay_l[self.pos] * g;
            *xr = self.delay_r[self.pos] * g;
            self.n += 1;
            if self.pos == 0 {
                // Recompute the sum now and then so rounding can't drift.
                self.sum = self.window.iter().map(|&w| w as f64).sum();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn sine(freq: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (crate::dsp::TAU * freq * i as f32 / SR).sin())
            .collect()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0f32, |m, v| m.max(v.abs()))
    }

    #[test]
    fn eq_bands_hit_their_gains() {
        let eq = Eq::new(
            EqParams {
                low_gain: 6.0,
                mid_gain: -4.0,
                high_gain: 3.0,
                ..Default::default()
            },
            SR,
        );
        let at = |f: f32| -> f32 { eq.left.iter().map(|b| b.response_db(f, SR)).sum::<f32>() };
        assert!((at(20.0) - 6.0).abs() < 0.5, "{}", at(20.0));
        assert!((at(1000.0) + 4.0).abs() < 0.5, "{}", at(1000.0));
        assert!((at(18_000.0) - 3.0).abs() < 0.5, "{}", at(18_000.0));
        // Between the bands, close to flat.
        assert!(at(300.0).abs() < 2.5, "{}", at(300.0));
    }

    #[test]
    fn flat_eq_is_transparent() {
        let mut eq = Eq::new(EqParams::default(), SR);
        let x = sine(440.0, 0.5, 1000);
        let (mut l, mut r) = (x.clone(), x.clone());
        eq.process(&mut l, &mut r);
        assert_eq!(l, x);
    }

    #[test]
    fn compressor_follows_its_ratio() {
        let p = CompressorParams {
            threshold: -20.0,
            ratio: 4.0,
            attack: 0.001,
            release: 0.05,
            makeup: 0.0,
        };
        let mut c = Compressor::new(p, SR);
        // A -4 dBFS sine: 16 dB over the threshold, so -12 dB of gain at 4:1.
        let x = sine(200.0, 10f32.powf(-4.0 / 20.0), 48_000);
        let (mut l, mut r) = (x.clone(), x);
        c.process(&mut l, &mut r);
        assert!((c.reduction() + 12.0).abs() < 1.0, "{}", c.reduction());
        // Below the threshold and the knee, nothing happens.
        let mut c = Compressor::new(p, SR);
        let x = sine(200.0, 10f32.powf(-30.0 / 20.0), 48_000);
        let (mut l, mut r) = (x.clone(), x);
        c.process(&mut l, &mut r);
        assert!(c.reduction() > -0.01);
    }

    #[test]
    fn limiter_never_passes_the_ceiling() {
        let p = LimiterParams {
            gain: 12.0,
            ceiling: -1.0,
            release: 0.05,
        };
        let mut lim = Limiter::new(p, SR);
        // A loud sine with sudden full-scale spikes, in odd-sized blocks.
        let mut l = sine(110.0, 0.8, 48_000);
        for i in (500..48_000).step_by(3_331) {
            l[i] = if i % 2 == 0 { 1.0 } else { -1.0 };
        }
        let mut r = l.iter().map(|x| -x * 0.5).collect::<Vec<_>>();
        for (cl, cr) in l.chunks_mut(37).zip(r.chunks_mut(37)) {
            lim.process(cl, cr);
        }
        let ceiling = 10f32.powf(-1.0 / 20.0);
        assert!(peak(&l) <= ceiling * 1.0001, "{}", peak(&l));
        assert!(peak(&r) <= ceiling * 1.0001);
        // And it is still loud: the gain went into level, not just into reduction.
        assert!(peak(&l[24_000..]) > ceiling * 0.9);
    }

    #[test]
    fn quiet_signal_passes_delayed_and_unchanged() {
        let mut lim = Limiter::new(LimiterParams::default(), SR);
        let x = sine(440.0, 0.25, 4_800);
        let (mut l, mut r) = (x.clone(), x.clone());
        lim.process(&mut l, &mut r);
        let d = lim.latency();
        for i in 0..x.len() - d {
            assert!((l[i + d] - x[i]).abs() < 1e-5, "sample {i}");
        }
    }
}
