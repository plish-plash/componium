//! Built-in instruments and effects: subtractive poly and mono synths, a plucked-string
//! synth, a mallet synth, a wind synth, a tuned drum, a synthesized drum kit, delay, reverb, chorus, filter, drive, EQ, compressor,
//! limiter and a mixer with a send bus, wired together by a [`Rack`] that renders stereo
//! audio from timed note events.
//!
//! No dependencies. A [`channel`] feeds a rack on an audio thread without that thread
//! allocating or waiting.

// DSP objects use `next()` for "the next sample"; they are not iterators.
#![allow(clippy::should_implement_trait)]

pub mod analysis;
pub mod channel;
pub mod drums;
pub mod dsp;
pub mod expression;
pub mod fx;
pub mod mallet;
pub mod master;
pub mod membrane;
pub mod rack;
pub mod string;
pub mod synth;
pub mod wav;
pub mod wind;

pub use channel::RackSender;
pub use expression::PitchShape;
pub use rack::{AudioMsg, ModuleDesc, ModuleKind, Rack, RackDesc, TimedEvent, TimedSet};

/// What a voice starts a note from: the parts of a note-on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Start {
    pub id: u64,
    pub freq: f32,
    pub velocity: u8,
    pub shape: PitchShape,
}

/// A note for an instrument. `id` pairs each note-off with its note-on; `freq` is exact
/// (any tuning); `key` is the nearest MIDI key, used by the drum kit; `shape` moves the
/// pitch while the note sounds (pitched instruments follow it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoteEvent {
    On {
        id: u64,
        freq: f32,
        key: u8,
        velocity: u8,
        shape: PitchShape,
    },
    Off {
        id: u64,
    },
}
