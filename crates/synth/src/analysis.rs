//! Measurements of rendered audio, so levels and balance can be checked without
//! listening: peak and true peak, RMS, integrated loudness (ITU-R BS.1770 / EBU R128),
//! clipping, crest factor, stereo width, spectral centroid and levels by octave band.
//!
//! Audio is interleaved stereo, as the rack renders it.

use std::f64::consts::PI;

/// Anything quieter than this is reported as silence.
pub const FLOOR_DB: f64 = -120.0;

/// Measurements of a stretch of stereo audio. Levels are in dBFS, loudness in LUFS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub peak: f64,
    /// The peak between samples too (4x oversampled), as a DAC or a lossy encoder sees it.
    pub true_peak: f64,
    pub rms: f64,
    /// Integrated loudness, gated as in EBU R128 (so silences don't pull it down).
    pub lufs: f64,
    /// Samples at or over full scale.
    pub clipped: usize,
    /// Peak over RMS in dB: high for percussive material, low for dense or limited.
    pub crest: f64,
    /// Side over mid level: 0 is mono, 1 as wide as uncorrelated channels.
    pub width: f64,
    /// Where the spectrum's energy is centred, in Hz.
    pub centroid: f64,
}

/// Decibels of a linear amplitude, floored.
pub fn db(x: f64) -> f64 {
    if x > 0.0 {
        (20.0 * x.log10()).max(FLOOR_DB)
    } else {
        FLOOR_DB
    }
}

/// Measures interleaved stereo audio.
pub fn analyze(stereo: &[f32], sample_rate: u32) -> Levels {
    let frames = stereo.len() / 2;
    let peak = stereo.iter().fold(0.0f32, |m, x| m.max(x.abs())) as f64;
    let rms = rms(stereo);
    let (mut mid, mut side) = (0.0f64, 0.0f64);
    for f in stereo.as_chunks::<2>().0 {
        let (l, r) = (f[0] as f64, f[1] as f64);
        mid += (l + r) * (l + r);
        side += (l - r) * (l - r);
    }
    Levels {
        peak: db(peak),
        true_peak: db(true_peak(stereo).max(peak)),
        rms: db(rms),
        lufs: loudness(stereo, sample_rate),
        clipped: stereo.iter().filter(|x| x.abs() >= 1.0).count(),
        crest: if rms > 0.0 { db(peak) - db(rms) } else { 0.0 },
        width: if frames > 0 && mid > 0.0 {
            (side / mid).sqrt()
        } else {
            0.0
        },
        centroid: centroid(stereo, sample_rate),
    }
}

/// RMS of interleaved audio (both channels together), linear.
pub fn rms(stereo: &[f32]) -> f64 {
    if stereo.is_empty() {
        return 0.0;
    }
    (stereo.iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>() / stereo.len() as f64).sqrt()
}

/// A biquad in f64 (direct form I), for the loudness weighting.
#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 3],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[1] * self.y[0]
            - self.a[2] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// The two K-weighting stages for a sample rate: a high shelf (the head's effect) and a
/// high-pass. The analog prototypes are those that give BS.1770's 48 kHz coefficients.
fn k_weighting(sample_rate: u32) -> [Biquad; 2] {
    let fs = sample_rate as f64;
    let (f0, gain, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (PI * f0 / fs).tan();
    let vh = 10f64.powf(gain / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [
            (vh + vb * k / q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / q + k * k) / a0,
        ],
        a: [1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        ..Default::default()
    };
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (PI * f0 / fs).tan();
    let a0 = 1.0 + k / q + k * k;
    let high_pass = Biquad {
        b: [1.0, -2.0, 1.0],
        a: [1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        ..Default::default()
    };
    [shelf, high_pass]
}

/// Integrated loudness in LUFS: K-weighted mean square over 400 ms blocks (75% overlap),
/// gated at -70 LUFS and then 10 LU under the mean of the blocks that pass.
pub fn loudness(stereo: &[f32], sample_rate: u32) -> f64 {
    let mut filters = [k_weighting(sample_rate), k_weighting(sample_rate)];
    let step = (sample_rate as usize / 10).max(1);
    let frames = stereo.len() / 2;
    // Mean square per 100 ms step, both channels summed (each with weight 1).
    let mut steps = Vec::with_capacity(frames / step + 1);
    let mut acc = 0.0;
    for (i, f) in stereo.as_chunks::<2>().0.iter().enumerate() {
        for (c, filter) in filters.iter_mut().enumerate() {
            let shelved = filter[0].process(f[c] as f64);
            let y = filter[1].process(shelved);
            acc += y * y;
        }
        if (i + 1) % step == 0 {
            steps.push(acc / step as f64);
            acc = 0.0;
        }
    }
    let blocks: Vec<f64> = steps
        .windows(4)
        .map(|w| w.iter().sum::<f64>() / 4.0)
        .collect();
    let lufs = |z: f64| -0.691 + 10.0 * z.log10();
    let gated = |threshold: f64| {
        let pass: Vec<f64> = blocks
            .iter()
            .copied()
            .filter(|&z| z > 0.0 && lufs(z) > threshold)
            .collect();
        (!pass.is_empty()).then(|| pass.iter().sum::<f64>() / pass.len() as f64)
    };
    let Some(mean) = gated(-70.0) else {
        return FLOOR_DB;
    };
    let relative = lufs(mean) - 10.0;
    gated(relative).map_or(FLOOR_DB, lufs)
}

/// The largest absolute value between samples, by 4x windowed-sinc interpolation.
fn true_peak(stereo: &[f32]) -> f64 {
    const TAPS: usize = 12;
    const PHASES: usize = 4;
    // Filter taps for each fractional position 1/4, 2/4 and 3/4 (0 is the sample itself).
    let mut kernel = [[0.0f64; TAPS]; PHASES];
    for (p, row) in kernel.iter_mut().enumerate().skip(1) {
        let frac = p as f64 / PHASES as f64;
        for (i, k) in row.iter_mut().enumerate() {
            let x = i as f64 - (TAPS / 2 - 1) as f64 - frac;
            let sinc = if x == 0.0 {
                1.0
            } else {
                (PI * x).sin() / (PI * x)
            };
            // Hann window over the span.
            let w = 0.5 + 0.5 * (PI * x / (TAPS / 2) as f64).cos();
            *k = sinc * w;
        }
    }
    let mut peak = 0.0f64;
    for c in 0..2 {
        let ch: Vec<f64> = stereo
            .iter()
            .skip(c)
            .step_by(2)
            .map(|&x| x as f64)
            .collect();
        for n in 0..ch.len().saturating_sub(TAPS) {
            let window = &ch[n..n + TAPS];
            for row in &kernel[1..] {
                let v: f64 = row.iter().zip(window).map(|(k, x)| k * x).sum();
                peak = peak.max(v.abs());
            }
        }
    }
    peak
}

/// Samples per spectrum frame; frames overlap by half.
const FRAME: usize = 4096;

/// Calls `f` with each frame's centre (in stereo frames) and power spectrum, both channels
/// together. The squared windows of overlapping frames add up to 1, so no moment counts
/// more than another.
fn power_spectra(stereo: &[f32], mut f: impl FnMut(usize, &[f64])) {
    let (audio, _) = stereo.as_chunks::<2>();
    let window: Vec<f64> = (0..FRAME)
        .map(|i| (PI * (i as f64 + 0.5) / FRAME as f64).sin())
        .collect();
    let mut buf = vec![(0.0, 0.0); FRAME];
    let mut power = vec![0.0; FRAME / 2];
    for centre in (0..audio.len()).step_by(FRAME / 2) {
        for (i, (b, w)) in buf.iter_mut().zip(&window).enumerate() {
            let at = (centre + i).checked_sub(FRAME / 2);
            let [l, r] = at.and_then(|i| audio.get(i)).copied().unwrap_or([0.0; 2]);
            *b = (l as f64 * w, r as f64 * w);
        }
        // One transform for both channels: a bin and its mirror image together hold the
        // power of left and right.
        fft(&mut buf);
        for (k, p) in power.iter_mut().enumerate().skip(1) {
            let ((a, b), (c, d)) = (buf[k], buf[FRAME - k]);
            *p = a * a + b * b + c * c + d * d;
        }
        f(centre, &power);
    }
}

/// Where the spectrum's energy is centred, in Hz.
fn centroid(stereo: &[f32], sample_rate: u32) -> f64 {
    let (mut total, mut weighted) = (0.0, 0.0);
    power_spectra(stereo, |_, power| {
        for (k, p) in power.iter().enumerate() {
            total += p;
            weighted += k as f64 * p;
        }
    });
    if total > 0.0 {
        weighted / total * sample_rate as f64 / FRAME as f64
    } else {
        0.0
    }
}

/// The octave bands of [`band_powers`], by their centres in Hz. The first also takes
/// everything below it and the last everything above.
pub const BANDS: [&str; 8] = ["63", "125", "250", "500", "1k", "2k", "4k", "8k"];

/// The mean square in each octave band (their sum is the square of the [`rms`]), for each
/// stretch between consecutive `bounds`, which are in stereo frames and ascending. A
/// stretch shorter than half a spectrum frame (2048) may read as silent.
pub fn band_powers(stereo: &[f32], sample_rate: u32, bounds: &[usize]) -> Vec<[f64; BANDS.len()]> {
    let band_of: Vec<usize> = (0..FRAME / 2)
        .map(|k| {
            let hz = k as f64 * sample_rate as f64 / FRAME as f64;
            let octave = (hz.max(1.0) / 62.5).log2().round();
            octave.clamp(0.0, BANDS.len() as f64 - 1.0) as usize
        })
        .collect();
    let mut out = vec![([0.0; BANDS.len()], 0usize); bounds.len().saturating_sub(1)];
    power_spectra(stereo, |centre, power| {
        let after = bounds.partition_point(|&b| b <= centre);
        let Some((bands, frames)) = after.checked_sub(1).and_then(|i| out.get_mut(i)) else {
            return;
        };
        *frames += 1;
        for (&band, p) in band_of.iter().zip(power) {
            bands[band] += p;
        }
    });
    // Each frame stands for half its length of two channels, and the transform scales
    // power by the frame's length.
    let scale = (FRAME * FRAME) as f64;
    out.into_iter()
        .map(|(bands, frames)| bands.map(|p| p / (scale * frames.max(1) as f64)))
        .collect()
}

/// In-place radix-2 FFT of (re, im) pairs; the length must be a power of two.
fn fft(x: &mut [(f64, f64)]) {
    let n = x.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            x.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * PI / len as f64;
        let (ws, wc) = ang.sin_cos();
        for chunk in x.chunks_mut(len) {
            let (mut wr, mut wi) = (1.0, 0.0);
            for k in 0..len / 2 {
                let (ar, ai) = chunk[k];
                let (br, bi) = chunk[k + len / 2];
                let (tr, ti) = (br * wr - bi * wi, br * wi + bi * wr);
                chunk[k] = (ar + tr, ai + ti);
                chunk[k + len / 2] = (ar - tr, ai - ti);
                (wr, wi) = (wr * wc - wi * ws, wr * ws + wi * wc);
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, db_fs: f64, seconds: f64, sr: u32, right: bool) -> Vec<f32> {
        let a = 10f64.powf(db_fs / 20.0);
        (0..(seconds * sr as f64) as usize)
            .flat_map(|i| {
                let v = (a * (2.0 * PI * freq * i as f64 / sr as f64).sin()) as f32;
                [v, if right { v } else { 0.0 }]
            })
            .collect()
    }

    #[test]
    fn loudness_matches_the_reference() {
        // EBU Tech 3341: a 1 kHz sine at -23 dBFS in both channels reads -23 LUFS.
        for sr in [44_100, 48_000] {
            let x = sine(1000.0, -23.0, 10.0, sr, true);
            let l = loudness(&x, sr);
            assert!((l - -23.0).abs() < 0.1, "{l} at {sr}");
        }
        // One channel only is 3 dB quieter.
        let l = loudness(&sine(1000.0, -23.0, 10.0, 48_000, false), 48_000);
        assert!((l - -26.0).abs() < 0.1, "{l}");
        // Silence in the middle doesn't pull it down (gating).
        let mut x = sine(1000.0, -23.0, 5.0, 48_000, true);
        x.extend(vec![0.0; 48_000 * 2 * 10]);
        x.extend(sine(1000.0, -23.0, 5.0, 48_000, true));
        assert!((loudness(&x, 48_000) - -23.0).abs() < 0.2);
        assert_eq!(loudness(&[0.0; 96_000], 48_000), FLOOR_DB);
    }

    #[test]
    fn levels_of_a_sine() {
        let x = sine(1000.0, -6.0, 2.0, 48_000, true);
        let l = analyze(&x, 48_000);
        assert!((l.peak - -6.0).abs() < 0.01);
        assert!((l.rms - -9.01).abs() < 0.02, "{}", l.rms);
        assert!((l.crest - 3.01).abs() < 0.03);
        assert!(l.width < 1e-6, "mono");
        assert_eq!(l.clipped, 0);
        assert!((l.centroid - 1000.0).abs() < 30.0, "{}", l.centroid);
        let one_side = analyze(&sine(1000.0, -6.0, 2.0, 48_000, false), 48_000);
        assert!(
            (one_side.width - 1.0).abs() < 1e-6,
            "one channel is as wide as can be"
        );
    }

    #[test]
    fn true_peak_sees_between_samples() {
        // A sine at a quarter of the sample rate, phased so every sample lands 45° off
        // its peaks: the samples read 3 dB low, the true peak doesn't.
        let sr = 48_000;
        let x: Vec<f32> = (0..4800)
            .flat_map(|i| {
                let v = (2.0 * PI * 0.25 * i as f64 + PI / 4.0).sin() as f32;
                [v, v]
            })
            .collect();
        let l = analyze(&x, sr);
        assert!((l.peak - -3.01).abs() < 0.05, "{}", l.peak);
        assert!(l.true_peak > -0.3, "{}", l.true_peak);
    }

    #[test]
    fn bands_hold_the_level_of_what_is_in_them() {
        // A low and a quieter high sine, then only the high one in the left channel.
        let sr = 48_000;
        let mut x = sine(125.0, -12.0, 1.0, sr, true);
        for (a, b) in x.iter_mut().zip(sine(8000.0, -30.0, 1.0, sr, true)) {
            *a += b;
        }
        x.extend(sine(8000.0, -30.0, 1.0, sr, false));
        let bands = band_powers(&x, sr, &[0, 48_000, 96_000]);
        let level = |stretch: usize, band: usize| 10.0 * bands[stretch][band].log10();
        assert_eq!(bands.len(), 2);
        assert!((level(0, 1) - -15.0).abs() < 0.3, "{}", level(0, 1));
        assert!((level(0, 7) - -33.0).abs() < 0.3, "{}", level(0, 7));
        // Leakage between bands stays more than 50 dB under what causes it.
        assert!(level(0, 4) < -70.0, "{}", level(0, 4));
        assert!((level(1, 7) - -36.0).abs() < 0.3, "{}", level(1, 7));

        // Sound that differs between the channels counts in full, and the bands add up.
        for pair in x.as_chunks_mut::<2>().0 {
            pair[1] = -pair[0];
        }
        let sum: f64 = band_powers(&x, sr, &[0, 96_000])[0].iter().sum();
        assert!((db(sum.sqrt()) - db(rms(&x))).abs() < 0.2);
    }
}
