//! Rough CPU checks for the rack, at 48 kHz in 512-frame buffers (use a release build):
//!
//! 1. Worst case: every instrument playing all its voices at once, through every effect.
//! 2. Decaying tails: after one burst of notes, the cost while every sound and effect
//!    tail fades to silence, against the same rack never played. A large ratio means
//!    denormal numbers (tiny values left in feedback loops) are slowing the CPU down.
//!
//! `cargo run --release -p componium-synth --example bench`

use componium_synth::fx::{ChannelParams, ChorusParams, DelayParams, ReverbParams, MIXER_CHANNELS};
use componium_synth::mallet::MalletParams;
use componium_synth::master::{CompressorParams, EqParams, LimiterParams};
use componium_synth::membrane::MembraneParams;
use componium_synth::string::StringParams;
use componium_synth::synth::{MonoParams, SynthParams};
use componium_synth::wind::WindParams;
use componium_synth::*;
use std::time::Instant;

const SR: f32 = 48_000.0;
const BUF: usize = 512;

/// Instruments 1-5, 16 and 17 into a mixer (send to a wet reverb), then a master chain.
fn rack() -> Rack {
    let instrument = |id, kind| ModuleDesc {
        id,
        kind,
        inputs: vec![],
    };
    let fx = |id, kind, src: u64, out: usize| ModuleDesc {
        id,
        kind,
        inputs: vec![Some((src, out))],
    };
    let ch = ChannelParams {
        level: 0.5,
        pan: 0.0,
        send: 0.3,
    };
    let mut rack = Rack::new(SR);
    let desc = RackDesc {
        modules: vec![
            instrument(1, ModuleKind::Poly(SynthParams::default())),
            instrument(2, ModuleKind::Drums(Default::default())),
            instrument(3, ModuleKind::String(StringParams::default())),
            instrument(4, ModuleKind::Mallet(MalletParams::default())),
            instrument(
                5,
                ModuleKind::Mono(SynthParams::default(), MonoParams::default()),
            ),
            instrument(16, ModuleKind::Wind(WindParams::default())),
            instrument(17, ModuleKind::Membrane(MembraneParams::default())),
            fx(6, ModuleKind::Chorus(ChorusParams::default()), 1, 0),
            fx(7, ModuleKind::Delay(DelayParams::default()), 3, 0),
            ModuleDesc {
                id: 8,
                kind: ModuleKind::Mixer([ch; MIXER_CHANNELS]),
                inputs: vec![
                    Some((6, 0)),
                    Some((2, 0)),
                    Some((7, 0)),
                    Some((4, 0)),
                    Some((5, 0)),
                    Some((16, 0)),
                    Some((17, 0)),
                ],
            },
            fx(
                9,
                ModuleKind::Reverb(ReverbParams {
                    mix: 1.0,
                    ..Default::default()
                }),
                8,
                1,
            ),
            ModuleDesc {
                id: 10,
                kind: ModuleKind::Mixer([ChannelParams::default(); MIXER_CHANNELS]),
                inputs: vec![Some((8, 0)), Some((9, 0))],
            },
            fx(
                11,
                ModuleKind::Eq(EqParams {
                    low_gain: 2.0,
                    high_gain: -2.0,
                    ..Default::default()
                }),
                10,
                0,
            ),
            fx(
                12,
                ModuleKind::Compressor(CompressorParams::default()),
                11,
                0,
            ),
            fx(13, ModuleKind::Limiter(LimiterParams::default()), 12, 0),
            fx(14, ModuleKind::Output { level: 0.8 }, 13, 0),
        ],
    };
    rack.handle(AudioMsg::Rack { at: 0.0, desc });
    rack
}

fn on(at: f64, module: u64, id: u64, freq: f32, key: u8) -> TimedEvent {
    TimedEvent {
        at,
        module,
        event: NoteEvent::On {
            id,
            freq,
            key,
            velocity: 100,
            shape: componium_synth::PitchShape::FLAT,
        },
    }
}

/// Renders `from..to` seconds and returns the wall time it took.
fn render(rack: &mut Rack, from: f64, to: f64) -> f64 {
    let mut buf = vec![0.0f32; 2 * BUF];
    let blocks = ((to - from) * SR as f64 / BUF as f64) as usize;
    let t = Instant::now();
    for b in 0..blocks {
        rack.render(from + (b * BUF) as f64 / SR as f64, &mut buf);
    }
    t.elapsed().as_secs_f64()
}

fn main() {
    // 1. Worst case: 16 voices on every polyphonic instrument, drums on every eighth.
    let mut busy = rack();
    let mut events = Vec::new();
    for i in 0..16u64 {
        let freq = 110.0 * (1.0 + i as f32 * 0.25);
        for module in [1, 3, 4, 17] {
            events.push(on(0.0, module, i, freq, 60));
        }
        // Restrike strings, bars and drums every second so they keep sounding.
        for s in 1..10 {
            for module in [3, 4, 17] {
                events.push(on(s as f64, module, 100 * s + i, freq, 60));
            }
        }
    }
    events.push(on(0.0, 5, 0, 55.0, 33));
    events.push(on(0.0, 16, 0, 660.0, 76));
    for b in 0..80 {
        for key in [36u8, 42] {
            events.push(on(b as f64 * 0.125, 2, 0, 0.0, key));
        }
    }
    events.sort_by(|a, b| a.at.total_cmp(&b.at));
    busy.handle(AudioMsg::Events(events));
    let secs = render(&mut busy, 0.0, 10.0);
    println!(
        "worst case: 10 s of audio in {secs:.3} s, {:.0}x real time, {:.2}% of one core",
        10.0 / secs,
        10.0 * secs
    );

    // 2. Tails: one burst, released at once, then 60 s of fading; time the last 30 s
    // against a rack that never played.
    let mut tails = rack();
    let mut events = Vec::new();
    for i in 0..16u64 {
        let freq = 220.0 * (1.0 + i as f32 * 0.25);
        for module in [1, 3, 4, 5, 16, 17] {
            events.push(on(0.0, module, i, freq, 60));
            events.push(TimedEvent {
                at: 0.5,
                module,
                event: NoteEvent::Off { id: i },
            });
        }
    }
    events.push(on(0.0, 2, 0, 0.0, 49));
    events.sort_by(|a, b| a.at.total_cmp(&b.at));
    tails.handle(AudioMsg::Events(events));
    render(&mut tails, 0.0, 30.0);
    tails.set_profiling(true);
    let fading = render(&mut tails, 30.0, 60.0);

    let mut fresh = rack();
    render(&mut fresh, 0.0, 30.0);
    let silent = render(&mut fresh, 30.0, 60.0);
    println!(
        "decaying tails: {:.3} s for 30 s, against {:.3} s never played ({:.2}x)",
        fading,
        silent,
        fading / silent
    );
    if fading > 1.5 * silent {
        println!("tails cost more than they should; time per module id:");
        let mut by_module = tails.profile().to_vec();
        by_module.sort_by_key(|&(_, spent)| std::cmp::Reverse(spent));
        for (id, spent) in by_module {
            println!("  {id:>3}: {:.3} s", spent.as_secs_f64());
        }
    }
}
