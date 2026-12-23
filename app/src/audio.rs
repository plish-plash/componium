//! Audio output: renders the built-in instruments in the sound card's callback.
//!
//! The scheduler sends [`AudioMsg`]s (rack changes, tempo, timed notes) through a
//! [`RackSender`], which builds new instruments and frees old ones on its side, so the
//! callback only applies them and renders. Note times use the app's shared clock, so the
//! callback keeps a mapping from its sample counter to that clock and re-anchors it if
//! the two drift apart by more than 30 ms.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use componium_synth::channel::channel;
use componium_synth::{AudioMsg, RackSender};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};

#[derive(Clone, Debug, Default)]
pub struct AudioStatus {
    /// "Speakers · 48 kHz"
    pub device: Option<String>,
    /// The latest error, and when it happened (milliseconds on the shared clock).
    error: Option<(u64, String)>,
}

/// How long an error the sound recovered from (such as a dropout) is shown, in milliseconds.
const ERROR_SHOWN: u64 = 5000;

impl AudioStatus {
    /// The error to show, given when the sound card last asked for audio: one the sound
    /// didn't recover from stays.
    fn error(&self, rendered: u64) -> Option<&str> {
        let (at, message) = self.error.as_ref()?;
        (rendered <= at + ERROR_SHOWN).then_some(message)
    }
}

/// Where messages for the sound card go.
enum Feed {
    /// The device is still opening: they are kept for it.
    Opening(Vec<AudioMsg>),
    Open(RackSender),
    /// It couldn't be opened: they go nowhere.
    Failed,
}

pub struct Audio {
    feed: Arc<Mutex<Feed>>,
    status: Arc<Mutex<AudioStatus>>,
    /// When the sound card last asked for audio (milliseconds on the shared clock).
    rendered: Arc<AtomicU64>,
}

impl Audio {
    /// Passes messages on to the audio thread, and frees what it is done with (so call
    /// this regularly, with or without messages).
    pub fn send(&self, messages: Vec<AudioMsg>) {
        match &mut *self.feed.lock().unwrap() {
            Feed::Opening(waiting) => waiting.extend(messages),
            Feed::Open(rack) => {
                for msg in messages {
                    rack.send(msg);
                }
                rack.poll();
            }
            Feed::Failed => {}
        }
    }

    /// The device's name and the error to show, if any.
    pub fn status(&self) -> (Option<String>, Option<String>) {
        let status = self.status.lock().unwrap();
        let error = status.error(self.rendered.load(Ordering::Relaxed));
        (status.device.clone(), error.map(String::from))
    }
}

/// How many frames are rendered at a time (the sound card may ask for more at once).
const CHUNK: usize = 4096;

fn millis(clock: Instant) -> u64 {
    clock.elapsed().as_millis() as u64
}

/// Opens the default output device on its own thread (the stream must stay on the thread
/// that created it on some platforms).
pub fn start(clock: Instant) -> Audio {
    let feed = Arc::new(Mutex::new(Feed::Opening(Vec::new())));
    let status = Arc::new(Mutex::new(AudioStatus::default()));
    let rendered = Arc::new(AtomicU64::new(0));
    let (f, st, r) = (feed.clone(), status.clone(), rendered.clone());
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || match open(clock, st.clone(), r) {
            Ok((_stream, mut rack)) => {
                {
                    let mut feed = f.lock().unwrap();
                    if let Feed::Opening(waiting) = &mut *feed {
                        for msg in waiting.drain(..) {
                            rack.send(msg);
                        }
                    }
                    *feed = Feed::Open(rack);
                }
                loop {
                    // Keep the stream alive for the life of the app.
                    std::thread::park();
                }
            }
            Err(e) => {
                *f.lock().unwrap() = Feed::Failed;
                st.lock().unwrap().error = Some((millis(clock), e));
            }
        })
        .expect("start audio thread");
    Audio {
        feed,
        status,
        rendered,
    }
}

fn open(
    clock: Instant,
    status: Arc<Mutex<AudioStatus>>,
    rendered: Arc<AtomicU64>,
) -> Result<(cpal::Stream, RackSender), String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or("no audio output device found")?;
    let supported = device
        .default_output_config()
        .map_err(|e| format!("audio device: {e}"))?;
    let sample_rate = supported.sample_rate();
    let name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "audio device".into());
    status.lock().unwrap().device = Some(format!("{name} · {} kHz", sample_rate as f32 / 1000.0));
    let config = supported.config();
    let (stream, rack) = match supported.sample_format() {
        cpal::SampleFormat::F32 => build::<f32>(&device, config, clock, status, rendered),
        cpal::SampleFormat::I16 => build::<i16>(&device, config, clock, status, rendered),
        cpal::SampleFormat::U16 => build::<u16>(&device, config, clock, status, rendered),
        other => return Err(format!("unsupported sample format {other:?}")),
    }?;
    stream
        .play()
        .map_err(|e| format!("couldn't start audio: {e}"))?;
    Ok((stream, rack))
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    clock: Instant,
    status: Arc<Mutex<AudioStatus>>,
    rendered: Arc<AtomicU64>,
) -> Result<(cpal::Stream, RackSender), String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = (config.channels as usize).max(1);
    let sr = config.sample_rate as f64;
    let (sender, mut rack) = channel(sr as f32);
    let mut scratch = vec![0.0f32; 2 * CHUNK];
    let mut frames_done: u64 = 0;
    let mut anchor: Option<f64> = None;
    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                // Map this buffer onto the shared clock.
                let now = clock.elapsed().as_secs_f64();
                rendered.store((now * 1000.0) as u64, Ordering::Relaxed);
                let mut t = anchor.map_or(now, |a| a + frames_done as f64 / sr);
                if anchor.is_none() || (t - now).abs() > 0.03 {
                    anchor = Some(now - frames_done as f64 / sr);
                    t = now;
                }
                for chunk in data.chunks_mut(CHUNK * channels) {
                    let frames = chunk.len() / channels;
                    rack.render(t, &mut scratch[..2 * frames]);
                    frames_done += frames as u64;
                    t += frames as f64 / sr;
                    for (f, frame) in chunk.chunks_mut(channels).enumerate() {
                        let (l, r) = (scratch[2 * f], scratch[2 * f + 1]);
                        if channels == 1 {
                            frame[0] = T::from_sample((l + r) * 0.5);
                            continue;
                        }
                        for (c, s) in frame.iter_mut().enumerate() {
                            *s = T::from_sample(match c {
                                0 => l,
                                1 => r,
                                _ => 0.0,
                            });
                        }
                    }
                }
            },
            move |e| {
                // The sound carries on after these, as well as it can.
                let harmless = matches!(
                    e.kind(),
                    cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::RealtimeDenied
                );
                if !harmless {
                    status.lock().unwrap().error = Some((millis(clock), e.to_string()));
                }
            },
            None,
        )
        .map_err(|e| format!("couldn't open audio output: {e}"))?;
    Ok((stream, sender))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_pass_once_the_sound_recovers() {
        let status = AudioStatus {
            device: None,
            error: Some((2000, "dropout".into())),
        };
        assert_eq!(status.error(1990), Some("dropout"), "no sound since");
        assert_eq!(status.error(6000), Some("dropout"), "still recent");
        assert_eq!(status.error(7500), None, "playing again");
    }
}
