//! Componium: node graphs that turn music theory into notes and sound.
//!
//! The graph is a pure function of musical time: [`Graph::evaluate`] takes a
//! window of ticks and returns the note events that start in it. The
//! [`Engine`] drives that function from a clock, keeps a short lookahead queue
//! of timed MIDI messages, and hands them out as they come due.
//!
//! To play a project in a game or another program, use [`Player`] and [`Renderer`] (see
//! [`runtime`]). With the [`Engine`] itself, the program around it supplies the clock, the
//! sound card and the MIDI ports, as the desktop app does. The [`theory`] values that flow through the graph and the [`synth`]
//! that plays its sound are crates of their own, re-exported here.

pub mod api;
mod audition;
pub mod bend;
pub mod catalog;
pub mod control;
pub mod edit;
mod engine;
pub mod game;
mod graph;
pub mod inspect;
pub mod json;
pub mod link;
pub mod live;
mod nodes;
pub mod offline;
pub mod project;
mod rng;
pub mod runtime;
pub mod smf;
mod spec;
mod timeline;
mod value;

// The crates whose types appear in this one's API.
pub use componium_synth as synth;
pub use componium_theory as theory;

pub use engine::{Engine, LoopMode, MidiMessage, Position, Section, DEFAULT_PORT};
pub use graph::{
    module_id, section_key, CompileReport, Enter, EvalContext, Graph, GraphDoc, NodeDoc, NodeIssue,
    SectionDoc, SinkOutput, WireDoc,
};
pub use nodes::{solve_generation, spec_for, specs, Sink};
pub use project::Project;
pub use runtime::{LoadError, Player, Renderer};
pub use spec::{NodeSpec, ParamKind, ParamSpec, ParamValue, PortSpec, PortType};
pub use timeline::{Segment, Timeline};
pub use value::Value;
