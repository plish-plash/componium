//! Built-in sound: instruments, effects, the mixer and the audio output. These nodes
//! become modules in the audio rack (`componium-synth`); in the event graph, instruments are
//! note sinks and the rest do nothing.

use componium_synth::drums::DrumParams;
use componium_synth::dsp::{db, FilterMode, Wave};
use componium_synth::fx::{
    ChannelParams, ChorusParams, DelayParams, DriveParams, FilterParams, ReverbParams,
};
use componium_synth::mallet::{MalletParams, Material};
use componium_synth::master::{CompressorParams, EqParams, LimiterParams};
use componium_synth::membrane::MembraneParams;
use componium_synth::string::{Body, StringParams};
use componium_synth::synth::{MonoParams, SynthParams};
use componium_synth::wind::{Bore, WindParams};
use componium_synth::ModuleKind;

use super::{Inputs, NodeImpl, Sink};
use crate::graph::EvalContext;
use crate::spec::{optional, port, NodeSpec, ParamKind, ParamSpec, Params, PortType};
use crate::value::Value;

struct SoundNode {
    kind: ModuleKind,
    instrument: bool,
}

impl NodeImpl for SoundNode {
    fn eval(&self, _: &Inputs, _: &EvalContext) -> Result<Vec<Option<Value>>, String> {
        Ok(Vec::new())
    }

    fn sink(&self) -> Option<Sink> {
        self.instrument.then_some(Sink::Instrument)
    }

    fn is_sink(&self) -> bool {
        self.instrument
    }

    fn module(&self) -> Option<ModuleKind> {
        Some(self.kind)
    }
}

const fn num(
    name: &'static str,
    label: &'static str,
    min: f64,
    max: f64,
    step: f64,
    default: f64,
) -> ParamSpec {
    ParamSpec {
        name,
        label,
        kind: ParamKind::Number {
            min,
            max,
            step,
            default,
        },
    }
}

const fn log(
    name: &'static str,
    label: &'static str,
    min: f64,
    max: f64,
    default: f64,
) -> ParamSpec {
    ParamSpec {
        name,
        label,
        kind: ParamKind::LogNumber { min, max, default },
    }
}

const WAVES: &[&str] = &["Saw", "Square", "Triangle", "Sine"];

const NOTES_IN: &[crate::spec::PortSpec] = &[port("notes", PortType::Notes)];
const AUDIO_IN: &[crate::spec::PortSpec] = &[port("audio", PortType::Audio)];
const AUDIO_PORT: &[crate::spec::PortSpec] = &[port("audio", PortType::Audio)];

pub static POLY_SYNTH: NodeSpec = NodeSpec {
    kind: "poly_synth",
    title: "Poly synth",
    category: "Sound",

    summary: "Subtractive synth for pads, keys and plucks",
    help: "A 16-voice subtractive synth: two detuned oscillators into a resonant low-pass filter, \
           with an amp envelope and a filter envelope. Good for pads, keys and plucks.",
    inputs: NOTES_IN,
    outputs: AUDIO_PORT,
    params: &[
        ParamSpec {
            name: "wave",
            label: "Wave",
            kind: ParamKind::Choice {
                options: WAVES,
                default: "Saw",
            },
        },
        num("detune", "Detune ¢", 0.0, 50.0, 1.0, 8.0),
        log("cutoff", "Cutoff Hz", 40.0, 16_000.0, 2000.0),
        num("resonance", "Resonance %", 0.0, 100.0, 1.0, 20.0),
        num("env_amount", "Filter env oct", 0.0, 6.0, 0.1, 2.0),
        log("filter_decay", "Filter decay ms", 5.0, 5000.0, 300.0),
        log("attack", "Attack ms", 1.0, 5000.0, 5.0),
        log("decay", "Decay ms", 5.0, 5000.0, 400.0),
        num("sustain", "Sustain %", 0.0, 100.0, 1.0, 70.0),
        log("release", "Release ms", 5.0, 8000.0, 400.0),
        num("level", "Level dB", -40.0, 6.0, 0.5, -6.0),
    ],
};

pub static MONO_SYNTH: NodeSpec = NodeSpec {
    kind: "mono_synth",
    title: "Mono synth",
    category: "Sound",

    summary: "One-voice synth for bass and leads",
    help:
        "A one-voice synth for bass and leads. The newest note wins; with Legato on, overlapping \
           notes glide without restarting the envelopes.",
    inputs: NOTES_IN,
    outputs: AUDIO_PORT,
    params: &[
        ParamSpec {
            name: "wave",
            label: "Wave",
            kind: ParamKind::Choice {
                options: WAVES,
                default: "Saw",
            },
        },
        num("detune", "Detune ¢", 0.0, 50.0, 1.0, 5.0),
        log("cutoff", "Cutoff Hz", 40.0, 16_000.0, 700.0),
        num("resonance", "Resonance %", 0.0, 100.0, 1.0, 30.0),
        num("env_amount", "Filter env oct", 0.0, 6.0, 0.1, 2.5),
        log("filter_decay", "Filter decay ms", 5.0, 5000.0, 220.0),
        log("attack", "Attack ms", 1.0, 5000.0, 3.0),
        log("decay", "Decay ms", 5.0, 5000.0, 300.0),
        num("sustain", "Sustain %", 0.0, 100.0, 1.0, 60.0),
        log("release", "Release ms", 5.0, 8000.0, 120.0),
        num("glide", "Glide ms", 0.0, 1000.0, 5.0, 40.0),
        ParamSpec {
            name: "legato",
            label: "Legato",
            kind: ParamKind::Bool { default: true },
        },
        num("level", "Level dB", -40.0, 6.0, 0.5, -6.0),
    ],
};

pub static STRING_SYNTH: NodeSpec = NodeSpec {
    kind: "string_synth",
    title: "String synth",
    category: "Sound",

    summary: "Plucked string: koto, harp, guitar",
    help: "A 16-voice plucked string. Hardness and Pick position shape the attack (soft and \
           round to hard and thin), Decay is how long a note rings, Damping how fast it \
           darkens, and Mute how quickly a note-off stops it. Attack bend starts each note \
           sharp and settles. Body adds a wooden resonance.",
    inputs: NOTES_IN,
    outputs: AUDIO_PORT,
    params: &[
        num("hardness", "Hardness %", 0.0, 100.0, 1.0, 50.0),
        num("position", "Pick position %", 2.0, 50.0, 1.0, 20.0),
        log("decay", "Decay s", 0.1, 30.0, 3.0),
        num("damping", "Damping %", 0.0, 100.0, 1.0, 40.0),
        num("mute", "Mute %", 0.0, 100.0, 1.0, 30.0),
        num("bend", "Attack bend ¢", 0.0, 50.0, 1.0, 0.0),
        ParamSpec {
            name: "body",
            label: "Body",
            kind: ParamKind::Choice {
                options: &["None", "Small", "Medium", "Large"],
                default: "Medium",
            },
        },
        num("body_mix", "Body %", 0.0, 100.0, 1.0, 50.0),
        num("level", "Level dB", -40.0, 6.0, 0.5, -6.0),
    ],
};

pub static MALLET_SYNTH: NodeSpec = NodeSpec {
    kind: "mallet_synth",
    title: "Mallet synth",
    category: "Sound",

    summary: "Struck bar: marimba, vibraphone, kalimba",
    help: "A 16-voice struck bar: Wood (marimba-like), Metal (vibraphone-like), Glass \
           (glockenspiel-like) or Tine (kalimba-like). Hardness is the mallet, from soft yarn \
           to hard plastic; Decay is how long a note rings, and Mute how quickly a note-off \
           damps it. Tremolo pulses the level, like a vibraphone's motor.",
    inputs: NOTES_IN,
    outputs: AUDIO_PORT,
    params: &[
        ParamSpec {
            name: "material",
            label: "Material",
            kind: ParamKind::Choice {
                options: &["Wood", "Metal", "Glass", "Tine"],
                default: "Wood",
            },
        },
        num("hardness", "Hardness %", 0.0, 100.0, 1.0, 50.0),
        log("decay", "Decay s", 0.1, 20.0, 1.5),
        num("mute", "Mute %", 0.0, 100.0, 1.0, 0.0),
        num("tremolo", "Tremolo %", 0.0, 100.0, 1.0, 0.0),
        log("rate", "Tremolo Hz", 0.5, 12.0, 5.0),
        num("level", "Level dB", -40.0, 6.0, 0.5, -6.0),
    ],
};

pub static WIND_SYNTH: NodeSpec = NodeSpec {
    kind: "wind_synth",
    title: "Wind synth",
    category: "Sound",

    summary: "Breathy flute, shakuhachi or pan pipes",
    help: "A breathy one-voice wind instrument: flute, shakuhachi, pan pipes or ocarina. Breath \
           is the air in the sound, and Noise width how widely it spreads around each harmonic \
           (low is focused and pitched, high is airy). Tone is the brightness (low for an \
           ocarina); a Closed bore sounds hollow, like pan pipes. Chiff is the overblown start of \
           a tongued note. The newest note wins; with Legato on, overlapping notes slide into \
           each other over Slide. Vibrato arrives after the attack, and Wander adds a player's \
           unsteadiness.",
    inputs: NOTES_IN,
    outputs: AUDIO_PORT,
    params: &[
        ParamSpec {
            name: "bore",
            label: "Bore",
            kind: ParamKind::Choice {
                options: &["Open", "Closed"],
                default: "Open",
            },
        },
        num("breath", "Breath %", 0.0, 100.0, 1.0, 50.0),
        num("width", "Noise width %", 0.0, 100.0, 1.0, 50.0),
        num("tone", "Tone %", 0.0, 100.0, 1.0, 40.0),
        num("chiff", "Chiff %", 0.0, 100.0, 1.0, 50.0),
        log("attack", "Attack ms", 5.0, 3000.0, 80.0),
        log("release", "Release ms", 5.0, 5000.0, 150.0),
        num("slide", "Slide ms", 0.0, 1000.0, 5.0, 80.0),
        ParamSpec {
            name: "legato",
            label: "Legato",
            kind: ParamKind::Bool { default: true },
        },
        num("vibrato", "Vibrato %", 0.0, 100.0, 1.0, 30.0),
        log("rate", "Vibrato Hz", 1.0, 10.0, 5.0),
        num("wander", "Wander %", 0.0, 100.0, 1.0, 30.0),
        num("level", "Level dB", -40.0, 6.0, 0.5, -6.0),
    ],
};

pub static TUNED_DRUM: NodeSpec = NodeSpec {
    kind: "tuned_drum",
    title: "Tuned drum",
    category: "Sound",

    summary: "Pitched drum: taiko, toms, timpani",
    help: "A 16-voice drum tuned to each note: taiko, toms, frame drums or, with Harmonic up, \
           timpani. Strike position runs from the centre (a round boom) to near the rim (thinner, \
           with more ringing overtones); Hardness is the beater, from soft to a hard stick. Hard \
           hits start sharp by up to Pitch drop and settle. Skin is the slap of the stick on the \
           head. A note on a head still ringing strikes it again.",
    inputs: NOTES_IN,
    outputs: AUDIO_PORT,
    params: &[
        num("harmonic", "Harmonic %", 0.0, 100.0, 1.0, 0.0),
        num("hardness", "Hardness %", 0.0, 100.0, 1.0, 40.0),
        num("position", "Strike position %", 0.0, 100.0, 1.0, 30.0),
        log("decay", "Decay s", 0.1, 10.0, 1.2),
        num("drop", "Pitch drop ¢", 0.0, 1200.0, 5.0, 60.0),
        num("skin", "Skin %", 0.0, 100.0, 1.0, 30.0),
        num("mute", "Mute %", 0.0, 100.0, 1.0, 0.0),
        num("level", "Level dB", -40.0, 6.0, 0.5, -6.0),
    ],
};

pub static DRUM_SYNTH: NodeSpec = NodeSpec {
    kind: "drum_synth",
    title: "Drum synth",
    category: "Sound",

    summary: "A synthesized General MIDI drum kit",
    help: "A synthesized drum kit on General MIDI keys (the Drum hit node's sounds): kick, snare, clap, \
           hats, toms, cymbals, rim, cowbell and shaker.",
    inputs: NOTES_IN,
    outputs: AUDIO_PORT,
    params: &[
        num("tune", "Tune st", -12.0, 12.0, 0.5, 0.0),
        num("decay", "Decay %", 25.0, 400.0, 5.0, 100.0),
        num("level", "Level dB", -40.0, 6.0, 0.5, -3.0),
    ],
};

pub static MIXER: NodeSpec = NodeSpec {
    kind: "mixer",
    title: "Mixer",
    category: "Sound",

    summary: "Mixes audio with levels, pans and a send",
    help: "Mixes up to eight audio signals, each with its own level and pan. Send sets how much \
           of each channel (after its level and pan) goes to the Send output, for one shared \
           effect such as a fully wet reverb; bring the effect back in on another Mixer or an \
           Audio out.",
    inputs: &[
        optional("a", PortType::Audio),
        optional("b", PortType::Audio),
        optional("c", PortType::Audio),
        optional("d", PortType::Audio),
        optional("e", PortType::Audio),
        optional("f", PortType::Audio),
        optional("g", PortType::Audio),
        optional("h", PortType::Audio),
    ],
    outputs: &[
        port("audio", PortType::Audio),
        port("send", PortType::Audio),
    ],
    params: &[
        num("level_a", "A level dB", -60.0, 6.0, 0.5, 0.0),
        num("pan_a", "A pan", -100.0, 100.0, 1.0, 0.0),
        num("send_a", "A send dB", -60.0, 6.0, 0.5, -60.0),
        num("level_b", "B level dB", -60.0, 6.0, 0.5, 0.0),
        num("pan_b", "B pan", -100.0, 100.0, 1.0, 0.0),
        num("send_b", "B send dB", -60.0, 6.0, 0.5, -60.0),
        num("level_c", "C level dB", -60.0, 6.0, 0.5, 0.0),
        num("pan_c", "C pan", -100.0, 100.0, 1.0, 0.0),
        num("send_c", "C send dB", -60.0, 6.0, 0.5, -60.0),
        num("level_d", "D level dB", -60.0, 6.0, 0.5, 0.0),
        num("pan_d", "D pan", -100.0, 100.0, 1.0, 0.0),
        num("send_d", "D send dB", -60.0, 6.0, 0.5, -60.0),
        num("level_e", "E level dB", -60.0, 6.0, 0.5, 0.0),
        num("pan_e", "E pan", -100.0, 100.0, 1.0, 0.0),
        num("send_e", "E send dB", -60.0, 6.0, 0.5, -60.0),
        num("level_f", "F level dB", -60.0, 6.0, 0.5, 0.0),
        num("pan_f", "F pan", -100.0, 100.0, 1.0, 0.0),
        num("send_f", "F send dB", -60.0, 6.0, 0.5, -60.0),
        num("level_g", "G level dB", -60.0, 6.0, 0.5, 0.0),
        num("pan_g", "G pan", -100.0, 100.0, 1.0, 0.0),
        num("send_g", "G send dB", -60.0, 6.0, 0.5, -60.0),
        num("level_h", "H level dB", -60.0, 6.0, 0.5, 0.0),
        num("pan_h", "H pan", -100.0, 100.0, 1.0, 0.0),
        num("send_h", "H send dB", -60.0, 6.0, 0.5, -60.0),
    ],
};

pub static FX_FILTER: NodeSpec = NodeSpec {
    kind: "fx_filter",
    title: "Filter",
    category: "Effects",

    summary: "Low-, high- or band-pass filter",
    help: "A resonant stereo filter: low-pass, high-pass or band-pass.",
    inputs: AUDIO_IN,
    outputs: AUDIO_PORT,
    params: &[
        ParamSpec {
            name: "mode",
            label: "Mode",
            kind: ParamKind::Choice {
                options: &["Low-pass", "High-pass", "Band-pass"],
                default: "Low-pass",
            },
        },
        log("cutoff", "Cutoff Hz", 20.0, 18_000.0, 1200.0),
        num("resonance", "Resonance %", 0.0, 100.0, 1.0, 20.0),
    ],
};

pub static FX_DRIVE: NodeSpec = NodeSpec {
    kind: "fx_drive",
    title: "Drive",
    category: "Effects",

    summary: "Saturation, from warmth to fuzz",
    help: "Soft saturation, from warmth to fuzz.",
    inputs: AUDIO_IN,
    outputs: AUDIO_PORT,
    params: &[
        num("amount", "Amount %", 0.0, 100.0, 1.0, 40.0),
        num("mix", "Mix %", 0.0, 100.0, 1.0, 100.0),
    ],
};

pub static FX_CHORUS: NodeSpec = NodeSpec {
    kind: "fx_chorus",
    title: "Chorus",
    category: "Effects",

    summary: "Thickens and widens a sound",
    help: "Thickens and widens a sound with slowly moving delayed copies.",
    inputs: AUDIO_IN,
    outputs: AUDIO_PORT,
    params: &[
        log("rate", "Rate Hz", 0.05, 8.0, 0.6),
        num("depth", "Depth %", 0.0, 100.0, 1.0, 50.0),
        num("mix", "Mix %", 0.0, 100.0, 1.0, 40.0),
    ],
};

const DELAY_TIMES: &[&str] = &[
    "1/16",
    "1/8",
    "1/8 dotted",
    "1/8 triplet",
    "1/4",
    "1/4 dotted",
    "1/2",
    "1 bar",
];

pub static FX_DELAY: NodeSpec = NodeSpec {
    kind: "fx_delay",
    title: "Delay",
    category: "Effects",

    summary: "Tempo-synced echo",
    help: "Tempo-synced echo. Ping-pong bounces the repeats between left and right; Tone darkens them.",
    inputs: AUDIO_IN,
    outputs: AUDIO_PORT,
    params: &[
        ParamSpec { name: "time", label: "Time", kind: ParamKind::Choice { options: DELAY_TIMES, default: "1/8 dotted" } },
        num("feedback", "Feedback %", 0.0, 95.0, 1.0, 35.0),
        num("mix", "Mix %", 0.0, 100.0, 1.0, 25.0),
        ParamSpec { name: "ping_pong", label: "Ping-pong", kind: ParamKind::Bool { default: true } },
        log("tone", "Tone Hz", 500.0, 16_000.0, 4000.0),
    ],
};

pub static FX_REVERB: NodeSpec = NodeSpec {
    kind: "fx_reverb",
    title: "Reverb",
    category: "Effects",

    summary: "Room-to-hall reverb",
    help: "A room-to-hall reverb (Freeverb). At Mix 100% only the reverb comes out, for use on a Mixer's send.",
    inputs: AUDIO_IN,
    outputs: AUDIO_PORT,
    params: &[
        num("size", "Size %", 0.0, 100.0, 1.0, 75.0),
        num("damping", "Damping %", 0.0, 100.0, 1.0, 40.0),
        num("mix", "Mix %", 0.0, 100.0, 1.0, 25.0),
        num("width", "Width %", 0.0, 100.0, 1.0, 100.0),
    ],
};

pub static FX_EQ: NodeSpec = NodeSpec {
    kind: "fx_eq",
    title: "EQ",
    category: "Effects",

    summary: "Three-band EQ",
    help: "A three-band EQ: a low shelf, a peak and a high shelf, each boosting or cutting by \
           its dB. Q sets the peak's width (higher is narrower).",
    inputs: AUDIO_IN,
    outputs: AUDIO_PORT,
    params: &[
        log("low_freq", "Low Hz", 20.0, 1000.0, 120.0),
        num("low_gain", "Low dB", -18.0, 18.0, 0.5, 0.0),
        log("mid_freq", "Mid Hz", 100.0, 10_000.0, 1000.0),
        num("mid_gain", "Mid dB", -18.0, 18.0, 0.5, 0.0),
        log("mid_q", "Mid Q", 0.2, 10.0, 0.7),
        log("high_freq", "High Hz", 1000.0, 18_000.0, 8000.0),
        num("high_gain", "High dB", -18.0, 18.0, 0.5, 0.0),
    ],
};

pub static FX_COMPRESSOR: NodeSpec = NodeSpec {
    kind: "fx_compressor",
    title: "Compressor",
    category: "Effects",

    summary: "Evens out the level",
    help: "Turns down whatever rises above the threshold, by the ratio (4 means 4 dB over \
           comes out as 1). Attack and release set how quickly it reacts and lets go; makeup \
           turns the result back up. Gentle settings glue a mix together.",
    inputs: AUDIO_IN,
    outputs: AUDIO_PORT,
    params: &[
        num("threshold", "Threshold dB", -60.0, 0.0, 0.5, -18.0),
        log("ratio", "Ratio", 1.0, 20.0, 2.0),
        log("attack", "Attack ms", 0.1, 200.0, 10.0),
        log("release", "Release ms", 10.0, 2000.0, 200.0),
        num("makeup", "Makeup dB", 0.0, 24.0, 0.5, 0.0),
    ],
};

pub static FX_LIMITER: NodeSpec = NodeSpec {
    kind: "fx_limiter",
    title: "Limiter",
    category: "Effects",

    summary: "Keeps peaks under a ceiling",
    help: "Keeps the audio under the ceiling, looking 5 ms ahead so peaks are caught smoothly. \
           Gain raises the level into it, for a louder mix. Put it last, before Audio out.",
    inputs: AUDIO_IN,
    outputs: AUDIO_PORT,
    params: &[
        num("gain", "Gain dB", 0.0, 24.0, 0.5, 0.0),
        num("ceiling", "Ceiling dB", -12.0, 0.0, 0.1, -1.0),
        log("release", "Release ms", 10.0, 1000.0, 120.0),
    ],
};

pub static AUDIO_OUT: NodeSpec = NodeSpec {
    kind: "audio_out",
    title: "Audio out",
    category: "Output",

    summary: "Sends audio to the speakers",
    help: "Sends audio to your speakers or headphones. Several Audio out nodes are added together.",
    inputs: AUDIO_IN,
    outputs: &[],
    params: &[num("level", "Level dB", -40.0, 6.0, 0.5, 0.0)],
};

fn wave(name: &str) -> Wave {
    match name {
        "Square" => Wave::Square,
        "Triangle" => Wave::Triangle,
        "Sine" => Wave::Sine,
        _ => Wave::Saw,
    }
}

fn synth_params(p: &Params) -> SynthParams {
    let ms = |name: &str| (p.number(name) / 1000.0) as f32;
    SynthParams {
        wave: wave(&p.text("wave")),
        detune: p.number("detune") as f32,
        cutoff: p.number("cutoff") as f32,
        resonance: (p.number("resonance") / 100.0) as f32,
        env_amount: p.number("env_amount") as f32,
        filter_decay: ms("filter_decay"),
        attack: ms("attack"),
        decay: ms("decay"),
        sustain: (p.number("sustain") / 100.0) as f32,
        release: ms("release"),
        level: db(p.number("level") as f32),
    }
}

fn pct(p: &Params, name: &str) -> f32 {
    (p.number(name) / 100.0) as f32
}

fn delay_beats(name: &str) -> f32 {
    match name {
        "1/16" => 0.25,
        "1/8" => 0.5,
        "1/8 triplet" => 1.0 / 3.0,
        "1/4" => 1.0,
        "1/4 dotted" => 1.5,
        "1/2" => 2.0,
        "1 bar" => 4.0,
        _ => 0.75,
    }
}

pub fn build(kind: &str, p: &Params) -> Result<Box<dyn NodeImpl>, String> {
    let (kind, instrument) = match kind {
        "poly_synth" => (ModuleKind::Poly(synth_params(p)), true),
        "mono_synth" => (
            ModuleKind::Mono(
                synth_params(p),
                MonoParams {
                    glide: (p.number("glide") / 1000.0) as f32,
                    legato: p.flag("legato"),
                },
            ),
            true,
        ),
        "string_synth" => (
            ModuleKind::String(StringParams {
                hardness: pct(p, "hardness"),
                position: pct(p, "position"),
                decay: p.number("decay") as f32,
                damping: pct(p, "damping"),
                mute: pct(p, "mute"),
                bend: p.number("bend") as f32,
                body: match p.text("body").as_str() {
                    "None" => Body::None,
                    "Small" => Body::Small,
                    "Large" => Body::Large,
                    _ => Body::Medium,
                },
                body_mix: pct(p, "body_mix"),
                level: db(p.number("level") as f32),
            }),
            true,
        ),
        "mallet_synth" => (
            ModuleKind::Mallet(MalletParams {
                material: match p.text("material").as_str() {
                    "Metal" => Material::Metal,
                    "Glass" => Material::Glass,
                    "Tine" => Material::Tine,
                    _ => Material::Wood,
                },
                hardness: pct(p, "hardness"),
                decay: p.number("decay") as f32,
                mute: pct(p, "mute"),
                tremolo: pct(p, "tremolo"),
                rate: p.number("rate") as f32,
                level: db(p.number("level") as f32),
            }),
            true,
        ),
        "wind_synth" => (
            ModuleKind::Wind(WindParams {
                breath: pct(p, "breath"),
                width: pct(p, "width"),
                tone: pct(p, "tone"),
                chiff: pct(p, "chiff"),
                attack: (p.number("attack") / 1000.0) as f32,
                release: (p.number("release") / 1000.0) as f32,
                slide: (p.number("slide") / 1000.0) as f32,
                legato: p.flag("legato"),
                bore: match p.text("bore").as_str() {
                    "Closed" => Bore::Closed,
                    _ => Bore::Open,
                },
                vibrato: pct(p, "vibrato"),
                rate: p.number("rate") as f32,
                wander: pct(p, "wander"),
                level: db(p.number("level") as f32),
            }),
            true,
        ),
        "tuned_drum" => (
            ModuleKind::Membrane(MembraneParams {
                harmonic: pct(p, "harmonic"),
                hardness: pct(p, "hardness"),
                position: pct(p, "position"),
                decay: p.number("decay") as f32,
                drop: p.number("drop") as f32,
                skin: pct(p, "skin"),
                mute: pct(p, "mute"),
                level: db(p.number("level") as f32),
            }),
            true,
        ),
        "drum_synth" => (
            ModuleKind::Drums(DrumParams {
                tune: p.number("tune") as f32,
                decay: pct(p, "decay"),
                level: db(p.number("level") as f32),
            }),
            true,
        ),
        "mixer" => {
            let ch = |c: char| ChannelParams {
                level: db(p.number(&format!("level_{c}")) as f32),
                pan: pct(p, &format!("pan_{c}")),
                send: db(p.number(&format!("send_{c}")) as f32),
            };
            let channels = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'].map(ch);
            (ModuleKind::Mixer(channels), false)
        }
        "fx_filter" => {
            let mode = match p.text("mode").as_str() {
                "High-pass" => FilterMode::High,
                "Band-pass" => FilterMode::Band,
                _ => FilterMode::Low,
            };
            (
                ModuleKind::Filter(FilterParams {
                    mode,
                    cutoff: p.number("cutoff") as f32,
                    resonance: pct(p, "resonance"),
                }),
                false,
            )
        }
        "fx_drive" => (
            ModuleKind::Drive(DriveParams {
                amount: pct(p, "amount"),
                mix: pct(p, "mix"),
            }),
            false,
        ),
        "fx_chorus" => (
            ModuleKind::Chorus(ChorusParams {
                rate: p.number("rate") as f32,
                depth: pct(p, "depth"),
                mix: pct(p, "mix"),
            }),
            false,
        ),
        "fx_delay" => (
            ModuleKind::Delay(DelayParams {
                beats: delay_beats(&p.text("time")),
                feedback: pct(p, "feedback"),
                mix: pct(p, "mix"),
                ping_pong: p.flag("ping_pong"),
                tone: p.number("tone") as f32,
            }),
            false,
        ),
        "fx_reverb" => (
            ModuleKind::Reverb(ReverbParams {
                size: pct(p, "size"),
                damping: pct(p, "damping"),
                mix: pct(p, "mix"),
                width: pct(p, "width"),
            }),
            false,
        ),
        "fx_eq" => (
            ModuleKind::Eq(EqParams {
                low_freq: p.number("low_freq") as f32,
                low_gain: p.number("low_gain") as f32,
                mid_freq: p.number("mid_freq") as f32,
                mid_gain: p.number("mid_gain") as f32,
                mid_q: p.number("mid_q") as f32,
                high_freq: p.number("high_freq") as f32,
                high_gain: p.number("high_gain") as f32,
            }),
            false,
        ),
        "fx_compressor" => (
            ModuleKind::Compressor(CompressorParams {
                threshold: p.number("threshold") as f32,
                ratio: p.number("ratio") as f32,
                attack: (p.number("attack") / 1000.0) as f32,
                release: (p.number("release") / 1000.0) as f32,
                makeup: p.number("makeup") as f32,
            }),
            false,
        ),
        "fx_limiter" => (
            ModuleKind::Limiter(LimiterParams {
                gain: p.number("gain") as f32,
                ceiling: p.number("ceiling") as f32,
                release: (p.number("release") / 1000.0) as f32,
            }),
            false,
        ),
        "audio_out" => (
            ModuleKind::Output {
                level: db(p.number("level") as f32),
            },
            false,
        ),
        other => return Err(format!("unknown sound node '{other}'")),
    };
    Ok(Box::new(SoundNode { kind, instrument }))
}
