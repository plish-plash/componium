//! Transport, arrangement, lookahead scheduling and MIDI dispatch.
//!
//! The engine is driven by the caller's clock: every call takes `now` in seconds
//! (any monotonic origin). [`Engine::poll`] evaluates the graph a little ahead of
//! the playhead, queues timed MIDI messages, and returns the ones that are due.
//! Notes for built-in instruments are handed out early instead (see
//! [`Engine::take_audio`]), so the audio thread can place them sample-accurately.
//!
//! Time comes in two kinds. *Play ticks* count up from the moment Play is pressed and
//! never jump; *song ticks* are positions in the arrangement, which loop and jump when
//! the transport loops or a section is cued. Each section is evaluated in its own time
//! (starting at 0), with its own parameter overrides and tempo.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, VecDeque};

use componium_synth::{AudioMsg, ModuleKind, NoteEvent, RackDesc, TimedEvent, TimedSet};
use componium_theory::{Chord, Meter, Note, Pitch, Spelling, Ticks, PPQ};

use crate::audition;
use crate::game::{GameCtx, GameParams};
use crate::graph::{
    describe, section_key, value_view, CompileReport, Enter, EvalContext, Graph, GraphDoc,
    NodeIssue, PreviousSection, SinkOutput,
};
use crate::json::Json;
use crate::live::{LiveCtx, LiveInput, Message};
use crate::nodes::control::MAX_GLIDE;
use crate::nodes::input::encode_recorded;
use crate::nodes::{degree_in, ControlMessage, Phrase, Sink};
use crate::project::Project;
use crate::rng;
use crate::spec::{Capture, ParamValue, Params};
use crate::value::Value;

/// Port name meaning "the first MIDI port the app finds".
pub const DEFAULT_PORT: &str = "";

/// How many bars the editor's previews (and probes and auditions) evaluate.
const PREVIEW_BARS: u32 = 4;

/// Bytes to send to a named MIDI port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MidiMessage {
    pub port: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
enum Event {
    Raw(MidiMessage),
    Off {
        port: String,
        channel: u8,
        key: u8,
    },
    On {
        port: String,
        channel: u8,
        key: u8,
        velocity: u8,
    },
}

impl Event {
    /// Same-time ordering: clock and transport first, then note-offs, then note-ons.
    fn rank(&self) -> u8 {
        match self {
            Event::Raw(_) => 0,
            Event::Off { .. } => 1,
            Event::On { .. } => 2,
        }
    }
}

struct Pending {
    at: f64,
    seq: u64,
    event: Event,
}

impl PartialEq for Pending {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Pending {}
impl PartialOrd for Pending {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Pending {
    /// Reversed so the `BinaryHeap` pops the earliest event first.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .at
            .total_cmp(&self.at)
            .then_with(|| other.event.rank().cmp(&self.event.rank()))
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

/// The state of an incoming MIDI clock being followed.
#[derive(Default)]
struct ClockIn {
    /// When the last clock pulse arrived.
    last: Option<f64>,
    /// Recent gaps between pulses, in seconds (a beat's worth at most).
    gaps: VecDeque<f64>,
    /// Pulses since playback started.
    count: u64,
    /// The tempo the pulses imply, once a few have arrived.
    bpm: Option<f64>,
}

/// Delay between a transport event and the first notes it schedules, so they are not
/// already late (clock pulses use it too, and Play unless told otherwise).
const START_DELAY: f64 = 0.05;

/// How late a note can be (in seconds) and still play as if on time. Only a caller that
/// stopped polling for longer than the lookahead makes notes late.
const LATE: f64 = 0.05;

/// A note later than [`LATE`] still plays, from the middle, if it has at least this long
/// left (in seconds): a pad comes back, a drum hit is gone.
const LATE_REMAINDER: f64 = 0.25;

/// Evaluation slice in Perform mode: short, so live input is heard soon.
const LIVE_SLICE: Ticks = PPQ / 32;

/// How long the MIDI input stays quiet before a capture of notes played in turn ends.
const CAPTURE_PAUSE: f64 = 2.0;

/// Keys pressed this close together (in seconds) count as one chord when capturing degrees.
const CHORD_SPREAD: f64 = 0.04;

/// A note whose end isn't queued yet: from a key still held, or sounding past a bar line.
#[derive(Clone, Debug)]
enum Sounding {
    Midi { port: String, channel: u8, key: u8 },
    Instrument { module: u64, id: u64 },
}

/// Playing on the MIDI input to set one of a node's settings (see [`Capture`]).
struct CaptureState {
    node: String,
    param: String,
    kind: Capture,
    /// The keys of the chord being played, or the notes played in turn.
    keys: Vec<u8>,
    /// When the last key went down.
    last: f64,
    /// Chord symbols captured so far (for a progression).
    text: String,
    /// Recording: the node's loop length, and the play tick where the pass starts.
    length: Ticks,
    start: Option<Ticks>,
    /// Recording: (key, velocity, start in the pass, duration once released).
    notes: Vec<(u8, u8, Ticks, Option<Ticks>)>,
    /// Why the last attempt set nothing.
    message: Option<String>,
}

/// Settings captured from the MIDI input, for the editor to apply.
#[derive(Clone, Debug, PartialEq)]
pub struct Captured {
    pub node: String,
    pub params: Vec<(String, ParamValue)>,
}

/// What the editor's previews evaluate (see [`Engine::preview_target`]).
struct PreviewTarget<'a> {
    /// Which of the song's graphs (its section's overrides).
    graph: usize,
    /// The preview window, section and salt.
    ctx: EvalContext<'a>,
    /// The section-local tick of interest (the playhead): automation is shown as it is here.
    focus: Ticks,
    bpm: f64,
}

/// One section of the compiled arrangement.
#[derive(Clone, Debug)]
pub struct Section {
    pub name: String,
    /// [`section_key`] of the name.
    pub key: u64,
    /// Which time this name comes round (1 for the first).
    pub repeat: u32,
    /// Song tick where it starts.
    pub start: Ticks,
    pub length: Ticks,
    pub bpm: Option<f64>,
    /// As states: see [`SectionDoc`](crate::graph::SectionDoc).
    pub then: Option<usize>,
    pub enter: Enter,
    pub via: Option<usize>,
    /// Index into [`Song::graphs`].
    graph: usize,
}

impl Section {
    pub fn end(&self) -> Ticks {
        self.start + self.length
    }
}

/// The arrangement, compiled: one graph per distinct set of section overrides.
#[derive(Default)]
struct Song {
    /// `graphs[0]` is the graph without overrides.
    graphs: Vec<Graph>,
    racks: Vec<RackDesc>,
    sections: Vec<Section>,
    length: Ticks,
    /// The sections are states: each plays until another is requested.
    states: bool,
    /// The names of its game parameters.
    game: Vec<String>,
}

impl Song {
    fn compile(doc: &GraphDoc, meter: Meter) -> Song {
        let mut graphs = vec![Graph::compile(&doc.with_overrides(&[]))];
        let mut keys = vec![Vec::new()];
        let mut seen: HashMap<u64, u32> = HashMap::new();
        let mut sections = Vec::new();
        let mut start = 0;
        for s in &doc.sections {
            let graph = match keys.iter().position(|k| k == &s.overrides) {
                Some(i) => i,
                None => {
                    graphs.push(Graph::compile(&doc.with_overrides(&s.overrides)));
                    keys.push(s.overrides.clone());
                    graphs.len() - 1
                }
            };
            let key = section_key(&s.name);
            let repeat = seen.entry(key).or_insert(0);
            *repeat += 1;
            let length = s.bars.max(1) * meter.ticks_per_bar();
            sections.push(Section {
                name: s.name.clone(),
                key,
                repeat: *repeat,
                start,
                length,
                bpm: s.bpm,
                then: s.then,
                enter: s.enter,
                via: s.via,
                graph,
            });
            start += length;
        }
        let racks = graphs
            .iter()
            .map(|g| audition::with_preview(g.rack_desc()))
            .collect();
        Song {
            graphs,
            racks,
            sections,
            length: start,
            states: doc.states && !doc.sections.is_empty(),
            game: doc.game_params(),
        }
    }

    fn locate(&self, tick: Ticks) -> Option<usize> {
        self.sections
            .iter()
            .position(|s| tick >= s.start && tick < s.end())
    }

    /// The section a state starts with. Sections that are only passed through on the way to
    /// another aren't states.
    fn state(&self, name: &str) -> Option<usize> {
        let key = section_key(name);
        (0..self.sections.len()).find(|&i| self.sections[i].key == key && self.is_state(i))
    }

    fn is_state(&self, i: usize) -> bool {
        self.states && self.sections.iter().all(|s| s.via != Some(i))
    }

    fn base(&self) -> &Graph {
        &self.graphs[0]
    }
}

/// What the transport loops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopMode {
    /// Play once and stop at the end of the arrangement.
    Off,
    /// Loop the whole arrangement.
    Song,
    /// Loop one section.
    Section(usize),
}

/// Maps play ticks to song ticks.
#[derive(Clone, Copy, Debug, Default)]
struct Transport {
    /// Play tick where this mapping starts.
    p0: Ticks,
    /// Song tick at `p0`.
    from: Ticks,
    /// Loop range in song ticks.
    range: Option<(Ticks, Ticks)>,
    /// Without a loop: song tick where playback ends.
    end: Option<Ticks>,
    /// The lap at `p0`. Laps only go up while playing, so a section returned to is on a new
    /// one, and its random nodes play something new.
    lap: u64,
    /// While passing through a section on the way to another: the other one.
    target: Option<usize>,
    /// The tempo it was entered at, to move to the section's own over the first bar.
    ramp_from: Option<f64>,
    /// The section played before the one at `p0`, with `until` as a play tick.
    previous: Option<PreviousSection>,
}

impl Transport {
    /// (song tick, lap), or `None` past the end.
    fn map(&self, p: Ticks) -> Option<(Ticks, u64)> {
        let d = p.saturating_sub(self.p0);
        match self.range {
            Some((a, b)) if b > a => {
                let off = (self.from - a) as u64 + d as u64;
                let len = (b - a) as u64;
                Some((a + (off % len) as Ticks, self.lap + off / len))
            }
            _ => {
                let s = self.from + d;
                if self.end.is_some_and(|e| s >= e) {
                    None
                } else {
                    Some((s, self.lap))
                }
            }
        }
    }
}

/// A tempo change at a play tick.
#[derive(Clone, Copy, Debug)]
struct TempoPoint {
    tick: f64,
    time: f64,
    bpm: f64,
}

impl TempoPoint {
    fn ticks_per_second(&self) -> f64 {
        self.bpm / 60.0 * PPQ as f64
    }
}

/// Where playback is, for the UI.
#[derive(Clone, Debug, Default)]
pub struct Position {
    /// Song tick.
    pub song: Ticks,
    /// The section it is in, if there is an arrangement.
    pub section: Option<usize>,
    /// Tick within that section (the song tick without an arrangement).
    pub local: Ticks,
    /// Tempo in effect.
    pub bpm: f64,
}

pub struct Engine {
    song: Song,
    /// A new song waiting for the next bar line (when edits are quantized).
    pending_song: Option<Song>,
    meter: Meter,
    /// Song tempo; sections can set their own.
    bpm: f64,
    playing: bool,
    /// Tempo changes while playing, oldest first (never empty while playing).
    tempo: Vec<TempoPoint>,
    transport: Transport,
    /// The mappings before it that the playhead may still be in, oldest first.
    past_transports: Vec<Transport>,
    loop_mode: LoopMode,
    /// A section to go to at the next bar line (among states, as its `enter` says).
    cue: Option<usize>,
    /// Song tick where Play starts.
    cursor: Ticks,
    /// Play tick where the arrangement ended (playback stops when the playhead gets there).
    end_at: Option<Ticks>,
    /// Which graph's rack the audio thread has.
    rack_now: usize,
    /// When it switches to that rack, in seconds (scheduled ahead at section boundaries).
    rack_at: f64,
    /// Everything before this play tick has been evaluated and queued.
    scheduled_until: Ticks,
    queue: BinaryHeap<Pending>,
    seq: u64,
    /// Sounding notes per (port, channel, key), counted so overlapping notes on one key
    /// don't cut each other off.
    active: HashMap<(String, u8, u8), u32>,
    clock_ports: Vec<String>,
    /// Seconds to shift messages for each port by (to line external synths up).
    latency: HashMap<String, f64>,
    /// The last control message sent for each (port, channel, kind), so unchanged values
    /// aren't sent again.
    controls_sent: HashMap<(String, u8, ControlMessage), Vec<u8>>,
    /// The last pitch bend scheduled on each MIDI port and channel (for notes with pitch
    /// expression), so a flat note after a bent one recentres it.
    bends_sent: HashMap<(String, u8), u16>,
    /// Following incoming MIDI clock: its tempo and transport drive playback.
    clock_in: Option<ClockIn>,
    /// What unlocked random nodes mix in: new for each Play (unless the project is
    /// locked), kept after Stop so previews still show what was heard.
    salt: u64,
    /// Whether `salt` has been played; the next Play then takes a fresh one.
    salt_played: bool,
    /// Project-wide lock: every playback uses the same salt (the project's seed).
    random_locked: bool,
    /// The caller's clock at the last poll or command (for previews of what's playing).
    now: f64,
    /// The document the current graph was built from (for offline rendering).
    doc: GraphDoc,
    /// The section whose overrides the editor is showing (settings played in read them).
    focus: Option<usize>,
    /// Messages for the audio thread, collected until [`Engine::take_audio`].
    audio: Vec<AudioMsg>,
    audio_events: Vec<TimedEvent>,
    /// Automated module settings for the audio thread, collected like `audio_events`.
    audio_sets: Vec<TimedSet>,
    /// The automated settings last sent for each rack module.
    module_state: HashMap<u64, ModuleKind>,
    next_note_id: u64,
    /// When true, slow work (counterpoint solving) finishes before evaluation returns,
    /// instead of improving in the background. For offline rendering and tests.
    pub synchronous: bool,
    /// When true, graph edits made while playing wait for the next bar line.
    pub quantize_edits: bool,
    /// How far ahead of the playhead to schedule, in seconds.
    pub lookahead: f64,
    /// How long after Play the music starts, in seconds, so its first notes aren't late.
    pub start_delay: f64,
    /// Size of each evaluation window in ticks. Graph edits take effect at the next window.
    pub slice: Ticks,
    /// Perform mode: live input nodes play, scheduled with `live_lookahead` and
    /// [`LIVE_SLICE`] instead of `lookahead` and `slice`.
    perform: bool,
    /// The lookahead in Perform mode, in seconds: shorter hears the MIDI input sooner,
    /// longer leaves more room for heavy patches.
    live_lookahead: f64,
    live: LiveInput,
    game: GameParams,
    /// Notes from keys still held, by tag (see `Note::held`).
    sounding: HashMap<u16, Vec<Sounding>>,
    /// Notes that sound past the bar line after they start, with the play tick each ends
    /// at. Their ends are queued a bar ahead, so a switch to another section can end them.
    crossing: Vec<(Ticks, Sounding)>,
    capture: Option<CaptureState>,
    /// Finished captures, until the editor takes them.
    captured: Vec<Captured>,
}

impl Default for Engine {
    fn default() -> Self {
        Engine::new()
    }
}

impl Engine {
    pub fn new() -> Engine {
        Engine {
            song: Song::compile(&GraphDoc::default(), Meter::COMMON),
            pending_song: None,
            meter: Meter::COMMON,
            bpm: 110.0,
            playing: false,
            tempo: Vec::new(),
            transport: Transport::default(),
            past_transports: Vec::new(),
            loop_mode: LoopMode::Song,
            cue: None,
            cursor: 0,
            end_at: None,
            rack_now: 0,
            rack_at: 0.0,
            scheduled_until: 0,
            queue: BinaryHeap::new(),
            seq: 0,
            active: HashMap::new(),
            clock_ports: Vec::new(),
            latency: HashMap::new(),
            controls_sent: HashMap::new(),
            bends_sent: HashMap::new(),
            clock_in: None,
            salt: 0,
            salt_played: false,
            random_locked: false,
            now: 0.0,
            doc: GraphDoc::default(),
            focus: None,
            audio: vec![AudioMsg::Tempo {
                at: 0.0,
                bpm: 110.0,
            }],
            audio_events: Vec::new(),
            audio_sets: Vec::new(),
            module_state: HashMap::new(),
            next_note_id: 1,
            synchronous: false,
            quantize_edits: false,
            lookahead: 0.12,
            start_delay: START_DELAY,
            slice: PPQ / 4,
            perform: false,
            live_lookahead: 0.02,
            live: LiveInput::default(),
            game: GameParams::default(),
            sounding: HashMap::new(),
            crossing: Vec::new(),
            capture: None,
            captured: Vec::new(),
        }
    }

    /// Opens a project: its tempo, its random lock and its graph (see [`Engine::set_graph`]).
    pub fn load(&mut self, project: &Project) -> CompileReport {
        self.set_random(project.seed.is_some(), project.seed);
        self.set_bpm(self.now, project.bpm);
        self.set_graph(&project.graph)
    }

    /// Replaces the graph and arrangement. While playing, already-queued notes still sound; the new
    /// graph takes over from the next evaluation window (or the next bar line, when
    /// edits are quantized).
    pub fn set_graph(&mut self, doc: &GraphDoc) -> CompileReport {
        let song = Song::compile(doc, self.meter);
        self.doc = doc.clone();
        if self.focus.is_some_and(|f| f >= song.sections.len()) {
            self.focus = None;
        }
        if self.cursor >= song.length.max(1) && !song.sections.is_empty() {
            self.cursor = 0;
        }
        for name in &song.game {
            self.put_param(name, doc.game_value(name));
        }
        let report = self.report_for(&song);
        if self.playing && self.quantize_edits {
            self.pending_song = Some(song);
        } else {
            self.install(song, self.now);
        }
        report
    }

    /// Switches to a new song, with its sound changing at time `at` (seconds).
    fn install(&mut self, song: Song, at: f64) {
        let old_programs = self.song.base().programs();
        // A section cued or looped may be gone.
        let gone = |i: usize| i >= song.sections.len();
        if self.cue.is_some_and(gone) {
            self.cue = None;
        }
        if self.transport.target.is_some_and(gone) {
            self.transport.target = None;
        }
        if matches!(self.loop_mode, LoopMode::Section(i) if gone(i)) {
            self.loop_mode = LoopMode::Song;
        }
        // Keep the rack of the section that is playing (or about to: if the switch to it is
        // still to come, it stays on time).
        let rack = self.rack_now.min(song.graphs.len() - 1);
        self.rack_at = self.rack_at.max(at);
        self.audio.push(AudioMsg::Rack {
            at: self.rack_at,
            desc: song.racks[rack].clone(),
        });
        self.rack_now = rack;
        self.module_state.clear();
        if self.playing {
            // Instrument changes.
            for (port, channel, program) in song.base().programs() {
                if !old_programs.contains(&(port.clone(), channel, program)) {
                    self.push(
                        at,
                        Event::Raw(MidiMessage {
                            port,
                            bytes: vec![0xc0 | channel, program],
                        }),
                    );
                }
            }
        }
        let range_changed = self.song.length != song.length
            || self.song.states != song.states
            || self
                .song
                .sections
                .iter()
                .map(|s| (s.start, s.length))
                .ne(song.sections.iter().map(|s| (s.start, s.length)));
        self.song = song;
        if self.playing && range_changed {
            // Sections moved: keep playing from the same song position under the new layout.
            let p = self.scheduled_until;
            let (from, lap) = self.transport.map(p).unwrap_or((0, self.transport.lap));
            self.move_to(from.min(self.song.length.saturating_sub(1)), p, lap);
            self.end_at = None;
        }
    }

    /// Switches to the rack of one of the song's graphs at time `at` (seconds). Its modules
    /// start from their own settings, so automated ones are sent again.
    fn push_rack(&mut self, graph: usize, at: f64) {
        self.audio.push(AudioMsg::Rack {
            at,
            desc: self.song.racks[graph].clone(),
        });
        self.rack_now = graph;
        self.rack_at = at;
        self.module_state.clear();
    }

    /// Moves queued instrument notes and settings into the message list, so messages
    /// pushed after this keep their order relative to them.
    fn flush_events(&mut self) {
        if !self.audio_events.is_empty() {
            self.audio
                .push(AudioMsg::Events(std::mem::take(&mut self.audio_events)));
        }
        if !self.audio_sets.is_empty() {
            self.audio
                .push(AudioMsg::Set(std::mem::take(&mut self.audio_sets)));
        }
    }

    /// The salt unlocked random nodes use in a section (`None`: no arrangement) on a lap
    /// of the transport, so each section and each time round plays something new.
    fn section_salt(&self, section: Option<usize>, lap: u64) -> u64 {
        match section {
            Some(i) => rng::hash(&[self.salt, i as u64, lap]),
            None => self.salt,
        }
    }

    /// What the previews show: what's playing (the 4-bar block under the playhead, in
    /// its section and lap), or when stopped, where Play will start, with the salt last
    /// played (or rerolled since).
    fn preview_target(&self, song: &Song) -> PreviewTarget<'_> {
        let p = if self.playing {
            self.playhead(self.now) as Ticks
        } else {
            0
        };
        let (tick, lap) = if self.playing {
            self.transport_at(p)
                .map(p)
                .unwrap_or((self.song.length.saturating_sub(1), 0))
        } else {
            (self.cursor, 0)
        };
        self.target_at(song, tick, lap, Some(p as i64))
    }

    /// The 4-bar block holding song tick `tick`, on a lap of the transport, as the
    /// previews would show it. `live_offset` is the play tick of tick 0 for live input.
    fn target_at<'a>(
        &'a self,
        song: &Song,
        tick: Ticks,
        lap: u64,
        live_offset: Option<i64>,
    ) -> PreviewTarget<'a> {
        let section = song.locate(tick);
        let (graph, local, key, repeat) = match section {
            Some(i) => {
                let s = &song.sections[i];
                (s.graph, tick - s.start, s.key, s.repeat)
            }
            None => (0, tick, 0, 0),
        };
        // Away from playback, sections follow each other in order.
        let previous = match live_offset {
            Some(p) if self.playing => self
                .previous_section(self.transport_at(p as Ticks), p as Ticks)
                .map(|b| b.since(p - local as i64)),
            Some(_) => None,
            None => section
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| self.as_previous(i, 0)),
        };
        let window = self.meter.ticks_per_bar() * PREVIEW_BARS;
        let start = local - local % window;
        PreviewTarget {
            graph,
            focus: local,
            bpm: self.section_bpm(section),
            ctx: EvalContext {
                preview: true,
                sync: self.synchronous,
                section: key,
                repeat,
                previous,
                live: live_offset.and_then(|p| self.live_ctx(p - local as i64)),
                game: Some(self.game_ctx(live_offset.map(|p| p - local as i64))),
                ..EvalContext::new(
                    start,
                    start + window,
                    self.meter,
                    self.section_salt(section, lap),
                )
            },
        }
    }

    /// The live input for an evaluation whose tick 0 is play tick `offset`, while performing.
    fn live_ctx(&self, offset: i64) -> Option<LiveCtx<'_>> {
        self.perform.then_some(LiveCtx {
            input: &self.live,
            offset,
        })
    }

    /// The game parameters for an evaluation whose tick 0 is play tick `offset` (`None`:
    /// away from playback).
    fn game_ctx(&self, offset: Option<i64>) -> GameCtx<'_> {
        GameCtx {
            params: &self.game,
            offset,
        }
    }

    /// Identifies what the previews show: it changes when the playhead enters another
    /// block, section or lap, the salt changes, (with automation, which moves within a
    /// block) on every beat, or (with live input, while performing) as it is played.
    pub fn preview_key(&self) -> u64 {
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        let t = self.preview_target(song);
        let graph = &song.graphs[t.graph];
        let beat = if graph.is_automated() && self.playing {
            t.focus / PPQ
        } else {
            0
        };
        let live = if graph.is_live() && self.perform {
            self.live.generation
        } else {
            0
        };
        rng::hash(&[
            t.graph as u64,
            t.ctx.section,
            t.ctx.repeat as u64,
            t.ctx.start as u64,
            t.ctx.salt,
            beat as u64,
            live,
            if graph.reads_game() {
                self.game.generation
            } else {
                0
            },
        ]) & 0xffff_ffff
    }

    fn report_for(&self, song: &Song) -> CompileReport {
        let t = self.preview_target(song);
        song.graphs[t.graph].report_window(&t.ctx, t.focus)
    }

    /// The value on one of a node's outputs as the previews show it, and the tempo there.
    fn focused_value(&self, node: &str, port: Option<&str>) -> Result<(Value, f64), String> {
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        let t = self.preview_target(song);
        Ok((
            song.graphs[t.graph].output_value(node, port, &t.ctx, t.focus)?,
            t.bpm,
        ))
    }

    /// What is on one of a node's outputs: a text description and, where one can be
    /// drawn, a view (as in the report). For hovering over a wire.
    pub fn probe(&self, node: &str, port: Option<&str>) -> Result<(String, Option<Json>), String> {
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        let t = self.preview_target(song);
        let value = song.graphs[t.graph].output_value(node, port, &t.ctx, t.focus)?;
        Ok((
            describe(&value, self.meter),
            value_view(&value, self.meter, t.ctx.start, t.ctx.end - t.ctx.start),
        ))
    }

    /// What is on one of a node's outputs in the 4-bar block holding song tick `tick`
    /// (the first time round), as text.
    pub fn probe_at(&self, node: &str, port: Option<&str>, tick: Ticks) -> Result<String, String> {
        let (value, _) = self.value_at(node, port, tick)?;
        Ok(describe(&value, self.meter))
    }

    /// The value [`Engine::probe_at`] describes, and the tick its block starts on, in the
    /// time of its section.
    pub(crate) fn value_at(
        &self,
        node: &str,
        port: Option<&str>,
        tick: Ticks,
    ) -> Result<(Value, Ticks), String> {
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        let t = self.target_at(song, tick, 0, None);
        let value = song.graphs[t.graph].output_value(node, port, &t.ctx, t.focus)?;
        Ok((value, t.ctx.start))
    }

    /// The phrases each Counterpoint node writes in a section (or in the first `length`
    /// ticks, without an arrangement), with the rules they break, in the section's time.
    pub(crate) fn phrases(
        &self,
        section: Option<usize>,
        length: Ticks,
    ) -> Vec<(String, Vec<Phrase>)> {
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        let (start, length) = section.map_or((0, length), |i| {
            (song.sections[i].start, song.sections[i].length)
        });
        let t = self.target_at(song, start, 0, None);
        song.graphs[t.graph].phrases(&EvalContext {
            end: length,
            sync: true,
            ..t.ctx
        })
    }

    /// The seed that, with Lock on, makes a random node keep playing what the previews
    /// show (what's playing, or what just played).
    pub fn capture_seed(&self, node: &str) -> Result<u64, String> {
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        let t = self.preview_target(song);
        let seed = song.graphs[t.graph]
            .param_number(node, "seed")
            .ok_or_else(|| format!("'{node}' has no seed"))?;
        Ok(rng::fresh_seed(seed.max(0.0) as u64, t.ctx.salt))
    }

    /// Previews and views of the current graph.
    pub fn report(&self) -> CompileReport {
        self.report_for(self.pending_song.as_ref().unwrap_or(&self.song))
    }

    /// Problems found compiling any of the arrangement's graphs (each distinct set of
    /// section overrides has its own), so some come more than once.
    pub fn compile_issues(&self) -> impl Iterator<Item = &NodeIssue> {
        self.song.graphs.iter().flat_map(|g| g.issues())
    }

    /// Notes the caller's clock, so previews know where the playhead is.
    pub fn set_now(&mut self, now: f64) {
        self.now = now;
    }

    // ---- Game parameters -------------------------------------------------------------

    /// Sets a game parameter, from 0 to 1 (clamped). While playing it takes effect with the
    /// next notes to be decided. Returns whether the project has a parameter by that name.
    pub fn set_param(&mut self, name: &str, value: f64) -> bool {
        let key = section_key(name);
        let names = &self.pending_song.as_ref().unwrap_or(&self.song).game;
        let Some(name) = names.iter().find(|n| section_key(n) == key).cloned() else {
            return false;
        };
        if value.is_finite() {
            let value = value.clamp(0.0, 1.0);
            self.put_param(&name, value);
            // Part of the document, so exports use it.
            match self.doc.game.iter_mut().find(|g| section_key(&g.0) == key) {
                Some(g) => g.1 = value,
                None => self.doc.game.push((name, value)),
            }
        }
        true
    }

    fn put_param(&mut self, name: &str, value: f64) {
        let at = self.playing.then_some(self.scheduled_until);
        let keep = (MAX_GLIDE + 1) * self.meter.ticks_per_bar();
        self.game.set(name, value, at, keep);
    }

    /// The project's game parameters and their values.
    pub fn params(&self) -> impl Iterator<Item = (&str, f64)> {
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        song.game.iter().map(|n| (n.as_str(), self.game.latest(n)))
    }

    // ---- Randomness ------------------------------------------------------------------

    /// The salt of the current (or last, or next) playback.
    pub fn salt(&self) -> u64 {
        self.salt
    }

    pub fn random_locked(&self) -> bool {
        self.random_locked
    }

    /// Sets the salt the next Play uses (and previews show).
    pub fn set_salt(&mut self, salt: u64) {
        self.salt = salt & 0xffff_ffff;
        self.salt_played = false;
    }

    /// Locks or unlocks randomness for the whole project. Locked, every playback uses the
    /// project's seed as its salt: `seed`, or without one, the current salt (keeping what
    /// was just heard). Returns the seed in use.
    pub fn set_random(&mut self, locked: bool, seed: Option<u64>) -> u64 {
        self.random_locked = locked;
        if let Some(seed) = seed {
            self.set_salt(seed);
        }
        self.salt
    }

    /// Something new: a new project seed when locked, a new salt (for the next Play and
    /// the previews) when not. Returns the salt now in use.
    pub fn reroll(&mut self, fresh: u64) -> u64 {
        self.set_salt(fresh);
        self.salt
    }

    /// The section whose overrides the editor is showing (`None`: without overrides).
    pub fn set_focus(&mut self, focus: Option<usize>) {
        self.focus = focus.filter(|&f| f < self.doc.sections.len());
    }

    /// The section in focus (see [`Engine::set_focus`]).
    pub fn focus(&self) -> Option<usize> {
        self.focus
    }

    /// The document of the current graph.
    pub fn doc(&self) -> &GraphDoc {
        &self.doc
    }

    /// The compiled arrangement.
    pub fn sections(&self) -> &[Section] {
        &self.song.sections
    }

    /// Length of the arrangement in ticks (0 without one).
    pub fn song_length(&self) -> Ticks {
        self.song.length
    }

    /// Messages for the audio thread since the last call: rack changes, tempo, instrument
    /// notes (ahead of time) and stops, in order.
    pub fn take_audio(&mut self) -> Vec<AudioMsg> {
        self.flush_events();
        std::mem::take(&mut self.audio)
    }

    pub fn meter(&self) -> Meter {
        self.meter
    }

    /// The song tempo (sections may override it; see [`Engine::position`]).
    pub fn bpm(&self) -> f64 {
        self.bpm
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn loop_mode(&self) -> LoopMode {
        self.loop_mode
    }

    /// Ports that receive MIDI clock (24 per quarter note) and start/stop messages.
    pub fn set_clock_ports(&mut self, ports: Vec<String>) {
        self.clock_ports = ports;
    }

    pub fn clock_ports(&self) -> &[String] {
        &self.clock_ports
    }

    /// Latency offsets in milliseconds per port name: that port's messages go out this much
    /// later (or earlier, if negative, within the lookahead). The default port is "".
    pub fn set_midi_latency(&mut self, ms: Vec<(String, f64)>) {
        self.latency = ms
            .into_iter()
            .filter(|(_, ms)| ms.is_finite() && *ms != 0.0)
            .map(|(port, ms)| (port, ms.clamp(-500.0, 500.0) / 1000.0))
            .collect();
    }

    /// Starts or stops following incoming MIDI clock (the caller passes its messages to
    /// [`Engine::clock_message`]).
    pub fn set_clock_follow(&mut self, on: bool) {
        self.clock_in = on.then(ClockIn::default);
    }

    pub fn following_clock(&self) -> bool {
        self.clock_in.is_some()
    }

    /// The tempo of the clock being followed, once known.
    pub fn clock_bpm(&self) -> Option<f64> {
        self.clock_in.as_ref().and_then(|c| c.bpm)
    }

    /// One real-time message from the followed clock: Start (from the top), Continue
    /// (from the cursor), Stop, or a clock pulse (24 per quarter note). Returns messages
    /// to send now (note-offs when stopping). `fresh` is as for [`Engine::play`].
    pub fn clock_message(&mut self, now: f64, byte: u8, fresh: u64) -> Vec<MidiMessage> {
        if self.clock_in.is_none() {
            return Vec::new();
        }
        match byte {
            0xfa | 0xfb => {
                let out = self.stop();
                if byte == 0xfa {
                    self.cursor = 0;
                }
                if let Some(c) = self.clock_in.as_mut() {
                    c.last = None;
                }
                self.play(now, fresh);
                out
            }
            0xfc => self.stop(),
            0xf8 => {
                self.clock_pulse(now);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Measures the tempo, and on every beat re-anchors the tempo map so that beat lands
    /// with the incoming clock (keeping playback in phase, not just in tempo).
    fn clock_pulse(&mut self, now: f64) {
        let Some(c) = self.clock_in.as_mut() else {
            return;
        };
        if let Some(last) = c.last {
            let gap = now - last;
            // Ignore gaps from a paused or restarted clock.
            if gap > 0.0 && gap < 0.25 {
                c.gaps.push_back(gap);
                if c.gaps.len() > 24 {
                    c.gaps.pop_front();
                }
            }
        }
        c.last = Some(now);
        if c.gaps.len() >= 6 {
            let mean = c.gaps.iter().sum::<f64>() / c.gaps.len() as f64;
            c.bpm = Some((60.0 / (24.0 * mean)).clamp(20.0, 400.0));
        }
        let pulse = c.count;
        c.count += 1;
        let bpm = c.bpm;
        if !self.playing || pulse % 24 != 0 {
            return;
        }
        let current = self.tempo.last().map_or(self.bpm, |t| t.bpm);
        let bpm = bpm.unwrap_or(current);
        let tick = (pulse / 24) as f64 * PPQ as f64;
        self.tempo.retain(|t| t.tick < tick);
        self.tempo.push(TempoPoint {
            tick,
            time: now + START_DELAY,
            bpm,
        });
        if (bpm - current).abs() > 0.5 {
            self.audio.push(AudioMsg::Tempo {
                at: now + START_DELAY,
                bpm,
            });
        }
    }

    // ---- Live input --------------------------------------------------------------

    /// Perform mode: live input nodes play, with the live lookahead. Takes effect from
    /// the next evaluation window.
    pub fn set_perform(&mut self, on: bool) {
        self.perform = on;
    }

    pub fn performing(&self) -> bool {
        self.perform
    }

    /// The lookahead in Perform mode, in milliseconds (clamped to 5–150).
    pub fn set_live_lookahead(&mut self, ms: f64) {
        if ms.is_finite() {
            self.live_lookahead = ms.clamp(5.0, 150.0) / 1000.0;
        }
    }

    /// How late the MIDI input is heard through the graph while performing, in seconds
    /// (at the current tempo).
    pub fn live_delay(&self) -> f64 {
        let bpm = self.tempo.last().map_or(self.bpm, |t| t.bpm);
        self.live_lookahead + LIVE_SLICE as f64 * 60.0 / (bpm * PPQ as f64)
    }

    fn current_lookahead(&self) -> f64 {
        if self.perform {
            self.live_lookahead
        } else {
            self.lookahead
        }
    }

    fn current_slice(&self) -> Ticks {
        if self.perform {
            LIVE_SLICE
        } else {
            self.slice
        }
    }

    /// The play tick a key pressed or released now sounds at: a constant delay (the
    /// lookahead and one slice) puts it in a window that hasn't been evaluated yet.
    fn live_tick(&self, now: f64) -> Ticks {
        let t = self.playhead(now + self.current_lookahead()) as Ticks + self.current_slice();
        t.max(self.scheduled_until)
    }

    /// One message from the MIDI input (notes and controllers; others are ignored).
    pub fn midi_in(&mut self, now: f64, bytes: &[u8]) {
        self.now = now;
        let Some(message) = Message::parse(bytes) else {
            return;
        };
        match message {
            Message::NoteOn {
                channel,
                key,
                velocity,
            } => {
                self.live.press(channel, key, velocity);
                if self.playing && self.perform {
                    let tick = self.live_tick(now);
                    self.live.place(channel, key, velocity, tick);
                }
                self.capture_press(now, key, velocity);
            }
            Message::NoteOff { channel, key } => {
                self.live.release(channel, key);
                if self.playing {
                    let tick = self.live_tick(now);
                    if let Some((tag, off)) = self.live.place_off(channel, key, tick) {
                        self.end_held(tag, off);
                    }
                }
                self.capture_release(now, key);
            }
            Message::Cc { channel, cc, value } => self.live.set_cc(channel, cc, value),
        }
    }

    /// Lets go of every key (when the MIDI input changes).
    pub fn release_live(&mut self, now: f64) {
        let tick = self.live_tick(now);
        let tags: Vec<u16> = self.sounding.keys().copied().collect();
        for tag in tags {
            self.end_held(tag, tick);
        }
        self.live.release_all();
    }

    // ---- Capture -------------------------------------------------------------------

    /// A node's settings as the editor shows them (with the focused section's overrides).
    fn node_params(
        &self,
        node: &str,
    ) -> Option<(&'static crate::NodeSpec, HashMap<String, ParamValue>)> {
        let n = self.doc.nodes.iter().find(|n| n.id == node)?;
        let spec = crate::nodes::spec_for(&n.kind)?;
        let mut params = n.params.clone();
        if let Some(s) = self.focus.and_then(|f| self.doc.sections.get(f)) {
            for (id, param, value) in &s.overrides {
                if id == node {
                    params.insert(param.clone(), value.clone());
                }
            }
        }
        Some((spec, params))
    }

    /// Starts setting `param` of `node` from what is played on the MIDI input (see
    /// [`Capture`]). Replaces any capture in progress.
    pub fn arm_capture(&mut self, node: &str, param: &str) -> Result<(), String> {
        let (spec, values) = self
            .node_params(node)
            .ok_or_else(|| format!("no node '{node}'"))?;
        let kind = crate::spec::capture(spec.kind, param)
            .ok_or_else(|| format!("{} can't be played in", param))?;
        let p = Params::new(spec, &values);
        let text = if kind == Capture::Chords && p.text("notation") == "Chord symbols" {
            p.text("chords").trim().to_string()
        } else {
            String::new()
        };
        let length = if kind == Capture::Record {
            p.int("bars").max(1) as Ticks * self.meter.ticks_per_bar()
        } else {
            0
        };
        self.capture = Some(CaptureState {
            node: node.to_string(),
            param: param.to_string(),
            kind,
            keys: Vec::new(),
            last: self.now,
            text,
            length,
            start: None,
            notes: Vec::new(),
            message: None,
        });
        Ok(())
    }

    /// Ends the capture, keeping what was played so far (notes in turn, or a
    /// recording's partial pass).
    pub fn finish_capture(&mut self) {
        let Some(c) = self.capture.take() else {
            return;
        };
        match c.kind {
            Capture::Scale | Capture::Degrees if !c.keys.is_empty() => self.finish_notes(c),
            Capture::Record if c.start.is_some() => self.finish_recording(c),
            _ => {}
        }
    }

    /// Captures that have finished since the last call, for the editor to apply.
    pub fn take_captured(&mut self) -> Vec<Captured> {
        std::mem::take(&mut self.captured)
    }

    pub fn captured_ready(&self) -> usize {
        self.captured.len()
    }

    /// The capture in progress: (node, setting, state, message), where the state is
    /// "armed", or for a recording "waiting" (for its loop to start, while playing) or
    /// "recording".
    pub fn capture_status(&self) -> Option<(&str, &str, &'static str, Option<&str>)> {
        let c = self.capture.as_ref()?;
        let state = match (c.kind, c.start) {
            (Capture::Record, Some(s)) if self.playing && self.playhead(self.now) >= s as f64 => {
                "recording"
            }
            (Capture::Record, _) => "waiting",
            _ => "armed",
        };
        Some((&c.node, &c.param, state, c.message.as_deref()))
    }

    fn capture_press(&mut self, now: f64, key: u8, velocity: u8) {
        let playhead = self.playhead(now) as i64;
        let Some(c) = self.capture.as_mut() else {
            return;
        };
        match c.kind {
            Capture::Chord | Capture::Chords | Capture::Scale => {
                if !c.keys.contains(&key) {
                    c.keys.push(key);
                }
            }
            Capture::Degrees => match c.keys.last_mut() {
                // Keys struck together: keep the top one.
                Some(last) if now - c.last < CHORD_SPREAD => *last = (*last).max(key),
                _ => c.keys.push(key),
            },
            Capture::Record => {
                if let Some(start) = c.start {
                    // A little early still counts as the downbeat.
                    let at = playhead - start as i64;
                    if at >= -((PPQ / 8) as i64) && at < c.length as i64 {
                        c.notes.push((key, velocity, at.max(0) as Ticks, None));
                    }
                }
            }
        }
        c.last = now;
    }

    fn capture_release(&mut self, now: f64, key: u8) {
        let playhead = self.playhead(now) as i64;
        let idle = self.live.idle();
        let Some(c) = self.capture.as_mut() else {
            return;
        };
        match c.kind {
            Capture::Chord | Capture::Chords if idle && !c.keys.is_empty() => self.finish_chord(),
            Capture::Record => {
                let start = c.start.map_or(0, |s| s as i64);
                if let Some(n) = c
                    .notes
                    .iter_mut()
                    .rev()
                    .find(|n| n.0 == key && n.3.is_none())
                {
                    n.3 = Some(((playhead - start) as Ticks).saturating_sub(n.2).max(1));
                }
            }
            _ => {}
        }
    }

    /// Ends captures of notes played in turn after a pause, and starts and ends
    /// recordings with the node's loop.
    fn tick_capture(&mut self, now: f64) {
        if self.capture.is_none() {
            return;
        }
        let (playhead, local) = if self.playing {
            let pos = self.position(now);
            (Some(self.playhead(now) as Ticks), pos.local)
        } else {
            (None, 0)
        };
        let Some(c) = self.capture.as_mut() else {
            return;
        };
        match c.kind {
            Capture::Scale | Capture::Degrees
                if !c.keys.is_empty() && now - c.last > CAPTURE_PAUSE =>
            {
                let c = self.capture.take().expect("checked");
                self.finish_notes(c);
            }
            Capture::Record => {
                let Some(p) = playhead else { return };
                match c.start {
                    None => {
                        // The next time the node's loop comes round, in section time.
                        let len = c.length.max(1);
                        c.start = Some(p + (local.div_ceil(len) * len - local));
                    }
                    Some(s) if p >= s + c.length => {
                        let c = self.capture.take().expect("checked");
                        self.finish_recording(c);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// The chord just played: a symbol for a Chord node (then done), or one more for a
    /// progression (which keeps listening).
    fn finish_chord(&mut self) {
        let Some(c) = self.capture.as_mut() else {
            return;
        };
        let mut keys = std::mem::take(&mut c.keys);
        keys.sort_unstable();
        let pitches: Vec<Pitch> = keys.iter().map(|&k| Pitch::midi(k as i32)).collect();
        let Some(name) = Chord::from_pitches(&pitches).ok().and_then(|ch| ch.name()) else {
            let names: Vec<String> = pitches.iter().map(|p| p.to_string()).collect();
            c.message = Some(format!("{} isn't a chord I know", names.join(" ")));
            return;
        };
        c.message = None;
        let symbol = name.to_string();
        let params = if c.kind == Capture::Chord {
            let root = keys
                .iter()
                .find(|&&k| k % 12 == name.root.pc())
                .copied()
                .unwrap_or(keys[0]);
            let node = c.node.clone();
            self.capture = None;
            Captured {
                node,
                params: vec![
                    ("symbol".into(), ParamValue::Text(symbol)),
                    (
                        "octave".into(),
                        ParamValue::Number((root / 12) as f64 - 1.0),
                    ),
                ],
            }
        } else {
            if !c.text.is_empty() {
                c.text.push(' ');
            }
            c.text.push_str(&symbol);
            Captured {
                node: c.node.clone(),
                params: vec![
                    ("chords".into(), ParamValue::Text(c.text.clone())),
                    ("notation".into(), ParamValue::Text("Chord symbols".into())),
                ],
            }
        };
        self.captured.push(params);
    }

    /// Notes played in turn: a custom scale on the first, or scale degrees.
    fn finish_notes(&mut self, c: CaptureState) {
        let params = match c.kind {
            Capture::Scale => {
                let root = c.keys[0] % 12;
                let mut pcs: Vec<u8> = c.keys.iter().map(|k| (k % 12 + 12 - root) % 12).collect();
                pcs.sort_unstable();
                pcs.dedup();
                let names: Vec<String> = pcs
                    .iter()
                    .map(|pc| Spelling::key_default((pc + root) % 12).to_string())
                    .collect();
                vec![
                    (
                        "root".into(),
                        ParamValue::Text(Spelling::key_default(root).to_string()),
                    ),
                    ("scale".into(), ParamValue::Text("Custom".into())),
                    ("notes".into(), ParamValue::Text(names.join(" "))),
                ]
            }
            _ => match self.degrees_of(&c.node, &c.keys) {
                Ok(text) => vec![(c.param.clone(), ParamValue::Text(text))],
                Err(message) => {
                    self.capture = Some(CaptureState {
                        message: Some(message),
                        keys: Vec::new(),
                        ..c
                    });
                    return;
                }
            },
        };
        self.captured.push(Captured {
            node: c.node,
            params,
        });
    }

    /// Keys as scale degrees ("1 3 -2") in the scale reaching the node's Scale input,
    /// counted from the root in its Octave.
    fn degrees_of(&self, node: &str, keys: &[u8]) -> Result<String, String> {
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        let t = self.preview_target(song);
        let scale = match song.graphs[t.graph].input_value(node, "scale", &t.ctx, t.focus)? {
            Value::Scale(s) => *s.at(t.focus).value,
            _ => return Err("no scale".into()),
        };
        let octave = song.graphs[t.graph]
            .param_number(node, "octave")
            .unwrap_or(4.0) as i32;
        let degrees: Vec<String> = keys
            .iter()
            .filter_map(|&k| degree_in(&scale, Pitch::midi(k as i32), octave))
            .map(|d| (if d >= 0 { d + 1 } else { d }).to_string())
            .collect();
        Ok(degrees.join(" "))
    }

    /// A recorded pass: notes still held end with it.
    fn finish_recording(&mut self, c: CaptureState) {
        let mut notes: Vec<(Ticks, Ticks, u8, u8)> = c
            .notes
            .iter()
            .map(|&(key, velocity, start, duration)| {
                let duration = duration.unwrap_or(c.length.saturating_sub(start)).max(1);
                (start, duration, key, velocity)
            })
            .collect();
        notes.sort_unstable();
        self.captured.push(Captured {
            node: c.node,
            params: vec![("notes".into(), ParamValue::Text(encode_recorded(&notes)))],
        });
    }

    fn tempo_at_time(&self, now: f64) -> Option<&TempoPoint> {
        let i = self.tempo.partition_point(|t| t.time <= now);
        self.tempo.get(i.saturating_sub(1))
    }

    fn tempo_at_tick(&self, tick: f64) -> Option<&TempoPoint> {
        let i = self.tempo.partition_point(|t| t.tick <= tick);
        self.tempo.get(i.saturating_sub(1))
    }

    /// The playhead in (fractional) play ticks.
    pub fn playhead(&self, now: f64) -> f64 {
        match self.tempo_at_time(now) {
            Some(t) if self.playing => (t.tick + (now - t.time) * t.ticks_per_second()).max(0.0),
            _ => 0.0,
        }
    }

    fn time_of(&self, tick: Ticks) -> f64 {
        let t = self
            .tempo_at_tick(tick as f64)
            .copied()
            .unwrap_or(TempoPoint {
                tick: 0.0,
                time: 0.0,
                bpm: self.bpm,
            });
        t.time + (tick as f64 - t.tick) / t.ticks_per_second()
    }

    /// Where playback is (or where it will start, when stopped).
    pub fn position(&self, now: f64) -> Position {
        let song = if self.playing {
            let p = self.playhead(now) as Ticks;
            match self.transport_at(p).map(p) {
                Some((s, _)) => s,
                None => self.song.length.saturating_sub(1),
            }
        } else {
            self.cursor
        };
        let section = self.song.locate(song);
        let local = section.map_or(song, |i| song - self.song.sections[i].start);
        let bpm = if self.playing {
            self.tempo_at_time(now).map_or(self.bpm, |t| t.bpm)
        } else {
            self.section_bpm(section)
        };
        Position {
            song,
            section,
            local,
            bpm,
        }
    }

    fn section_bpm(&self, section: Option<usize>) -> f64 {
        section
            .and_then(|i| self.song.sections.get(i)?.bpm)
            .unwrap_or(self.bpm)
    }

    /// Changes the song tempo without moving the playhead.
    pub fn set_bpm(&mut self, now: f64, bpm: f64) {
        let bpm = bpm.clamp(20.0, 400.0);
        self.bpm = bpm;
        if self.playing {
            let section = self.position(now).section;
            if section.and_then(|i| self.song.sections[i].bpm).is_none() {
                self.change_tempo_now(now, bpm);
            }
        } else {
            self.audio.push(AudioMsg::Tempo { at: now, bpm });
        }
    }

    fn change_tempo_now(&mut self, now: f64, bpm: f64) {
        let tick = self.playhead(now);
        self.tempo.retain(|t| t.tick <= tick);
        self.tempo.push(TempoPoint {
            tick,
            time: now,
            bpm,
        });
        self.audio.push(AudioMsg::Tempo { at: now, bpm });
    }

    /// Sets what the transport loops. Takes effect from the next evaluation window.
    pub fn set_loop(&mut self, mode: LoopMode) {
        let mode = match mode {
            LoopMode::Section(i) if i >= self.song.sections.len() => LoopMode::Song,
            m => m,
        };
        self.loop_mode = mode;
        if self.playing {
            let p = self.scheduled_until;
            let at = self.transport.map(p);
            let (from, lap) = at.unwrap_or((self.cursor, self.transport.lap));
            self.move_to(from, p, lap);
            self.end_at = None;
        }
    }

    /// Where Play starts (a song tick; snapped to the bar).
    pub fn set_cursor(&mut self, tick: Ticks) {
        let bar = self.meter.ticks_per_bar();
        let max = self.song.length.saturating_sub(1);
        self.cursor = (tick.min(max) / bar) * bar;
    }

    /// Jumps to a section at the next bar line and loops it (performance cueing). Among
    /// states, it is requested as [`Engine::request_state`] does. When stopped, playback
    /// will start there.
    pub fn cue(&mut self, section: usize) {
        // With a new song waiting for the bar line, its sections are the ones shown.
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        if section >= song.sections.len() {
            return;
        }
        if self.playing {
            self.cue = Some(section);
        } else {
            if !self.song.states {
                self.loop_mode = LoopMode::Section(section);
            }
            self.cursor = self.song.sections[section].start;
        }
    }

    /// The section waiting to be cued, if any.
    pub fn cued(&self) -> Option<usize> {
        self.cue
    }

    /// Whether sections play as states: when the project says so, except to play the
    /// arrangement once through (for exports).
    fn as_states(&self) -> bool {
        self.song.states && self.loop_mode != LoopMode::Off
    }

    /// Asks for a state by name (as section names compare). It takes over when its section
    /// says, by way of the section it is entered through, if any. Asking for the state that
    /// is playing changes nothing, except that it drops an earlier request. When stopped,
    /// playback will start there. Returns whether there is such a state.
    pub fn request_state(&mut self, name: &str) -> bool {
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        let Some(i) = song.state(name) else {
            return false;
        };
        let key = section_key(name);
        let is = |i: Option<usize>| {
            i.and_then(|i| song.sections.get(i))
                .is_some_and(|s| s.key == key)
        };
        if !self.playing {
            if !is(song.locate(self.cursor)) {
                self.cursor = song.sections[i].start;
            }
        } else if is(self.state_at(&self.transport, self.scheduled_until)) {
            self.cue = None;
        } else if !is(self.cue) {
            self.cue = Some(i);
        }
        true
    }

    /// The section whose state is playing at play tick `p`: while passing through another,
    /// the one it leads to.
    fn state_at(&self, transport: &Transport, p: Ticks) -> Option<usize> {
        transport
            .target
            .or_else(|| self.song.locate(transport.map(p)?.0))
    }

    /// The state heard now (or where playback will start), if the sections are states.
    pub fn state(&self) -> Option<&str> {
        let i = if self.playing {
            let p = self.playhead(self.now) as Ticks;
            self.state_at(self.transport_at(p), p)
        } else {
            self.song.locate(self.cursor)
        };
        let name = &self.song.sections.get(i?)?.name;
        self.song.states.then_some(name)
    }

    /// The names of the project's states, in order.
    pub fn states(&self) -> Vec<&str> {
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        let first = |&i: &usize| song.state(&song.sections[i].name) == Some(i);
        let names = (0..song.sections.len()).filter(first);
        names.map(|i| song.sections[i].name.as_str()).collect()
    }

    /// Where playback goes at the bar line at play tick `p`, if not straight on: the
    /// section, and the one it is on the way to. `ended` is whether the section playing
    /// has just finished a pass.
    fn next_section(&mut self, p: Ticks, ended: bool) -> Option<(usize, Option<usize>)> {
        let states = self.as_states();
        let (tick, _) = self.transport.map(p)?;
        let playing = self.song.locate(tick)?;
        let sections = &self.song.sections;
        if let Some(i) = self.cue {
            let local = tick - sections[playing].start;
            let bar = self.meter.ticks_per_bar();
            let now = match sections[i].enter {
                Enter::Bars(n) if states => {
                    ended || local.is_multiple_of(n.saturating_mul(bar).max(1))
                }
                Enter::End if states => ended,
                _ => true,
            };
            if now {
                self.cue = None;
                let via = sections[i].via.filter(|&v| states && v != playing);
                return Some((via.unwrap_or(i), via.and(Some(i))));
            }
        }
        if !states || !ended {
            return None;
        }
        let next = self.transport.target.or(sections[playing].then)?;
        Some((next, None))
    }

    /// Goes to a section at the bar line at play tick `p`.
    fn enter(&mut self, section: usize, target: Option<usize>, p: Ticks) {
        let tempo = self.tempo_at_tick(p as f64).map(|t| t.bpm);
        let previous = p.checked_sub(1).and_then(|last| {
            let (tick, _) = self.transport_at(last).map(last)?;
            self.as_previous(self.song.locate(tick)?, p)
        });
        // A new lap, even if the section is the one playing.
        let lap = self
            .transport
            .map(p)
            .map_or(self.transport.lap, |(_, lap)| lap);
        if !self.as_states() {
            self.loop_mode = LoopMode::Section(section);
        }
        self.move_to(self.song.sections[section].start, p, lap + 1);
        self.transport.target = target;
        self.transport.previous = previous;
        self.transport.ramp_from = tempo.filter(|_| self.as_states());
        self.release_crossing(p);
    }

    /// A section as the previous one, having given way at play tick `until`.
    fn as_previous(&self, section: usize, until: Ticks) -> Option<PreviousSection> {
        let s = self.song.sections.get(section)?;
        Some(PreviousSection {
            section: s.key,
            repeat: s.repeat,
            until: until as i64,
        })
    }

    /// The section played before the one at play tick `p`, with `until` as a play tick.
    fn previous_section(&self, transport: &Transport, p: Ticks) -> Option<PreviousSection> {
        let (tick, _) = transport.map(p)?;
        let i = self.song.locate(tick)?;
        let section = &self.song.sections[i];
        let local = tick - section.start;
        // Going through the song, the section before in it.
        let alone = transport.range == Some((section.start, section.end()));
        if !alone && p - transport.p0 > local {
            let before = i.checked_sub(1).unwrap_or(self.song.sections.len() - 1);
            return self.as_previous(before, p - local);
        }
        transport.previous
    }

    /// The mapping in effect at play tick `p`.
    fn transport_at(&self, p: Ticks) -> &Transport {
        let earlier = || self.past_transports.iter().rev().find(|t| t.p0 <= p);
        if p >= self.transport.p0 {
            &self.transport
        } else {
            earlier().unwrap_or(&self.transport)
        }
    }

    /// Carries on from song tick `from` at play tick `p`, on the given lap (or a new one
    /// if what loops is elsewhere, so playback jumps there).
    fn move_to(&mut self, from: Ticks, p: Ticks, lap: u64) {
        let next = self.make_transport(from, p);
        let goes_on = next.from == from;
        let lap = if goes_on { lap } else { lap + 1 };
        let target = self.transport.target.filter(|_| goes_on);
        let previous = self
            .previous_section(&self.transport, p)
            .filter(|_| goes_on);
        let heard = self.playhead(self.now) as Ticks;
        self.past_transports.push(self.transport);
        // Keep those since the playhead, and the one it is in.
        let since = self.past_transports.partition_point(|t| t.p0 <= heard);
        self.past_transports.drain(..since.saturating_sub(1));
        self.transport = Transport {
            lap,
            target,
            previous,
            ..next
        };
    }

    fn make_transport(&self, from: Ticks, p0: Ticks) -> Transport {
        let song = &self.song;
        if song.sections.is_empty() {
            return Transport {
                p0,
                from,
                range: None,
                ..Transport::default()
            };
        }
        let range = match self.loop_mode {
            _ if self.as_states() => song
                .locate(from)
                .map(|i| (song.sections[i].start, song.sections[i].end())),
            LoopMode::Off => None,
            LoopMode::Song => Some((0, song.length)),
            LoopMode::Section(i) => song.sections.get(i).map(|s| (s.start, s.end())),
        };
        let from = match range {
            Some((a, b)) if from < a || from >= b => a,
            _ => from.min(song.length.saturating_sub(1)),
        };
        Transport {
            p0,
            from,
            range,
            end: if range.is_none() {
                Some(song.length)
            } else {
                None
            },
            ..Transport::default()
        }
    }

    /// Starts from the cursor. `fresh` should differ every time: unlocked random nodes
    /// play something new on each Play, unless the project is locked, or the current salt
    /// hasn't been played yet (it was rerolled, and the previews already show it).
    pub fn play(&mut self, now: f64, fresh: u64) {
        if self.playing {
            return;
        }
        if let Some(song) = self.pending_song.take() {
            self.install(song, now);
        }
        // A clock that was already running counts from here.
        if let Some(c) = self.clock_in.as_mut() {
            c.count = 0;
        }
        self.playing = true;
        self.now = now;
        if self.salt_played && !self.random_locked {
            self.salt = fresh & 0xffff_ffff;
        }
        self.salt_played = true;
        self.scheduled_until = 0;
        self.end_at = None;
        self.cue = None;
        self.controls_sent.clear();
        // Play ticks start again from 0.
        self.live.clear_notes();
        self.game.settle();
        self.sounding.clear();
        self.crossing.clear();
        self.past_transports.clear();
        self.transport = self.make_transport(self.cursor, 0);
        let first = self.song.locate(self.transport.from);
        let bpm = self.clock_bpm().unwrap_or_else(|| self.section_bpm(first));
        // A small delay so the first notes are not already late.
        let start_time = now + self.start_delay;
        self.tempo = vec![TempoPoint {
            tick: 0.0,
            time: start_time,
            bpm,
        }];
        self.audio.push(AudioMsg::Tempo {
            at: start_time,
            bpm,
        });
        for (port, channel, program) in self.song.base().programs() {
            self.push(
                now,
                Event::Raw(MidiMessage {
                    port,
                    bytes: vec![0xc0 | channel, program],
                }),
            );
        }
        for port in self.clock_ports.clone() {
            self.push(
                now,
                Event::Raw(MidiMessage {
                    port: port.clone(),
                    bytes: vec![0xf2, 0, 0],
                }),
            );
            self.push(
                start_time,
                Event::Raw(MidiMessage {
                    port,
                    bytes: vec![0xfa],
                }),
            );
        }
    }

    /// Stops, drops everything queued, and returns note-offs for every sounding note
    /// (plus clock stop), to be sent immediately.
    pub fn stop(&mut self) -> Vec<MidiMessage> {
        let mut out = Vec::new();
        self.cue = None;
        if let Some(song) = self.pending_song.take() {
            self.install(song, self.now);
        }
        // A recording in progress keeps what was played.
        if self
            .capture
            .as_ref()
            .is_some_and(|c| c.kind == Capture::Record && c.start.is_some())
        {
            self.finish_capture();
        }
        self.live.clear_notes();
        self.game.settle();
        self.sounding.clear();
        self.crossing.clear();
        if !self.playing && self.active.is_empty() {
            return out;
        }
        self.flush_events();
        self.audio.push(AudioMsg::Stop);
        // Stopping makes a rack change still to come.
        self.rack_at = 0.0;
        // Automated modules keep their last settings; send them again next time.
        self.module_state.clear();
        self.audio.push(AudioMsg::Tempo {
            at: self.now,
            bpm: self.bpm,
        });
        self.playing = false;
        self.tempo.clear();
        self.queue.clear();
        let mut active: Vec<_> = self.active.drain().map(|(k, _)| k).collect();
        active.sort();
        for (port, channel, key) in active {
            out.push(MidiMessage {
                port,
                bytes: vec![0x80 | channel, key, 0],
            });
        }
        // Queued bends were dropped: recentre every channel that has bent.
        let mut bent: Vec<_> = self.bends_sent.drain().map(|(k, _)| k).collect();
        bent.sort();
        for (port, channel) in bent {
            out.push(MidiMessage {
                port,
                bytes: crate::bend::bend_message(channel, crate::bend::CENTRE),
            });
        }
        for port in &self.clock_ports {
            out.push(MidiMessage {
                port: port.clone(),
                bytes: vec![0xfc],
            });
        }
        out
    }

    fn push(&mut self, at: f64, event: Event) {
        let port = match &event {
            Event::Raw(m) => &m.port,
            Event::Off { port, .. } | Event::On { port, .. } => port,
        };
        let at = at + self.latency.get(port).copied().unwrap_or(0.0);
        self.seq += 1;
        self.queue.push(Pending {
            at,
            seq: self.seq,
            event,
        });
    }

    /// Schedules ahead of the playhead and returns the messages due at `now`. After a gap
    /// longer than the lookahead, playback carries on where it would have been: notes that
    /// are over by now are dropped, and long ones still sounding start late.
    pub fn poll(&mut self, now: f64) -> Vec<MidiMessage> {
        self.now = now;
        if self.playing {
            let playhead = self.playhead(now);
            if self.end_at.is_some_and(|e| playhead >= e as f64) {
                // The arrangement has finished.
                let mut out = Vec::new();
                while self.queue.peek().is_some_and(|p| p.at <= now) {
                    let p = self.queue.pop().expect("peeked");
                    self.dispatch(p.event, &mut out);
                }
                out.extend(self.stop());
                return out;
            }
            // If we fell far behind (the machine slept), skip ahead instead of
            // evaluating everything missed.
            let bar = self.meter.ticks_per_bar();
            if ((self.scheduled_until + 2 * bar) as f64) < playhead {
                self.scheduled_until = (playhead as Ticks / bar) * bar;
            }
            let horizon = self.playhead(now + self.current_lookahead()) as Ticks;
            let slice = self.current_slice();
            while self.scheduled_until < horizon && self.end_at.is_none() {
                let start = self.scheduled_until;
                // Windows end on the slice grid, so they stay in step when the slice changes.
                let end = (start / slice + 1) * slice;
                self.schedule_window(start, end - start);
                self.scheduled_until = end;
            }
            self.prune_tempo(now);
        }
        self.tick_capture(now);
        let mut out = Vec::new();
        while self.queue.peek().is_some_and(|p| p.at <= now) {
            let p = self.queue.pop().expect("peeked");
            self.dispatch(p.event, &mut out);
        }
        out
    }

    fn prune_tempo(&mut self, now: f64) {
        let keep_from = self.tempo.partition_point(|t| t.time <= now - 5.0);
        if keep_from > 1 {
            self.tempo.drain(..keep_from - 1);
        }
    }

    /// Seconds until the next queued message, if any (for the caller's sleep).
    pub fn next_due(&self, now: f64) -> Option<f64> {
        self.queue.peek().map(|p| (p.at - now).max(0.0))
    }

    /// Evaluates `len` ticks starting at play tick `p` and queues what they produce.
    fn schedule_window(&mut self, p: Ticks, len: Ticks) {
        let bar = self.meter.ticks_per_bar();
        if p.is_multiple_of(bar) {
            let start = |i: usize| self.song.sections[i].start;
            let ended = p > self.transport.p0
                && self.transport.map(p).is_some_and(|(tick, _)| {
                    self.song.locate(tick).is_some_and(|i| tick == start(i))
                });
            if let Some(song) = self.pending_song.take() {
                self.install(song, self.time_of(p));
            }
            if let Some((section, target)) = self.next_section(p, ended) {
                self.enter(section, target, p);
            }
            self.queue_ends(p + bar);
        }
        let Some((s, lap)) = self.transport.map(p) else {
            self.end_at = Some(p);
            return;
        };
        let section = self.song.locate(s);
        let salt = self.section_salt(section, lap);
        let (graph, local, key, repeat, bpm) = match section {
            Some(i) => {
                let sec = &self.song.sections[i];
                (
                    sec.graph,
                    s - sec.start,
                    sec.key,
                    sec.repeat,
                    sec.bpm.unwrap_or(self.bpm),
                )
            }
            None => (0, s, 0, 0, self.bpm),
        };
        // Among states, a new tempo is reached over the first bar.
        let entered = p - self.transport.p0;
        let bpm = match self.transport.ramp_from {
            Some(from) if entered < bar => {
                let way = (entered + len) as f64 / bar as f64;
                from + (bpm - from) * way.min(1.0)
            }
            _ => bpm,
        };
        // Tempo and sound changes at section boundaries (unless an incoming clock sets the tempo).
        let current = self.tempo_at_tick(p as f64).map_or(self.bpm, |t| t.bpm);
        if (current - bpm).abs() > 1e-9 && self.clock_in.is_none() {
            let time = self.time_of(p);
            self.tempo.retain(|t| t.tick < p as f64);
            self.tempo.push(TempoPoint {
                tick: p as f64,
                time,
                bpm,
            });
            self.audio.push(AudioMsg::Tempo { at: time, bpm });
        }
        if graph != self.rack_now {
            self.push_rack(graph, self.time_of(p));
        }
        let offset = p as i64 - local as i64;
        let ctx = EvalContext {
            sync: self.synchronous,
            section: key,
            repeat,
            previous: self
                .previous_section(&self.transport, p)
                .map(|b| b.since(offset)),
            live: self.live_ctx(offset),
            game: Some(self.game_ctx(Some(offset))),
            ..EvalContext::new(local, local + len, self.meter, salt)
        };
        let (sinks, modules) = self.song.graphs[graph].evaluate_window(&ctx);
        // Automated sound settings go to the rack when they change.
        let at = self.time_of(p);
        for (module, kind) in modules {
            if self.module_state.get(&module) != Some(&kind) {
                self.module_state.insert(module, kind);
                self.audio_sets.push(TimedSet { at, module, kind });
            }
        }
        for mut sink in sinks {
            for n in &mut sink.notes {
                n.start = p + (n.start - local);
            }
            // Catching up after a stall: what was missed doesn't play all at once.
            sink.notes.retain(|n| !self.missed(n));
            self.queue_sink(sink, at);
        }
        let pulse = PPQ / 24;
        let mut t = p.div_ceil(pulse) * pulse;
        while t < p + len {
            for port in self.clock_ports.clone() {
                self.push(
                    self.time_of(t),
                    Event::Raw(MidiMessage {
                        port,
                        bytes: vec![0xf8],
                    }),
                );
            }
            t += pulse;
        }
    }

    /// Queues the ends of notes that sound past a bar line, up to play tick `until`.
    fn queue_ends(&mut self, until: Ticks) {
        let (ends, on): (Vec<_>, Vec<_>) = std::mem::take(&mut self.crossing)
            .into_iter()
            .partition(|(end, _)| *end <= until);
        self.crossing = on;
        for (end, note) in ends {
            self.end_note(note, self.time_of(end));
        }
    }

    /// Ends the notes still sounding at play tick `p`, where another section takes over, so
    /// they don't clash with its harmony.
    fn release_crossing(&mut self, p: Ticks) {
        let at = self.time_of(p);
        for (_, note) in std::mem::take(&mut self.crossing) {
            self.end_note(note, at);
        }
        // Nor do their bends carry on. The next note there sets the channel's bend itself.
        let mut bent = Vec::new();
        let latency = |port: &str| self.latency.get(port).copied().unwrap_or(0.0);
        self.queue.retain(|e| match &e.event {
            Event::Raw(m) if e.at > at + latency(&m.port) && m.bytes[0] & 0xf0 == 0xe0 => {
                bent.push((m.port.clone(), m.bytes[0] & 0x0f));
                false
            }
            _ => true,
        });
        for channel in bent {
            self.bends_sent.insert(channel, u16::MAX);
        }
    }

    fn end_note(&mut self, note: Sounding, at: f64) {
        match note {
            Sounding::Midi { port, channel, key } => {
                self.push(at, Event::Off { port, channel, key })
            }
            Sounding::Instrument { module, id } => self.audio_events.push(TimedEvent {
                at,
                module,
                event: NoteEvent::Off { id },
            }),
        }
    }

    /// Queues a note's end, or keeps it for later if it sounds past the next bar line.
    fn end_later(&mut self, note: &Note, sounding: Sounding) {
        if note.held != 0 {
            // Ends when its key is released (see `end_held`).
            self.sounding.entry(note.held).or_default().push(sounding);
        } else if note.end() > self.next_bar(note.start) {
            self.crossing.push((note.end(), sounding));
        } else {
            self.end_note(sounding, self.time_of(note.end()));
        }
    }

    /// The bar line after play tick `p`.
    fn next_bar(&self, p: Ticks) -> Ticks {
        let bar = self.meter.ticks_per_bar();
        (p / bar + 1) * bar
    }

    /// Whether a note is too late to play: it should have started a while ago, and is over
    /// or nearly so. Notes from held keys have no end yet, so they always play.
    fn missed(&self, note: &Note) -> bool {
        note.held == 0
            && self.time_of(note.start) < self.now - LATE
            && self.time_of(note.end()) < self.now + LATE_REMAINDER
    }

    /// A built-in instrument's note-on and note-off for `note`, at times in seconds.
    fn instrument_events(
        &mut self,
        module: u64,
        note: &Note,
        on: f64,
        off: f64,
    ) -> [TimedEvent; 2] {
        let id = self.next_note_id;
        self.next_note_id += 1;
        let (key, _) = note.pitch.tuning().to_midi(note.pitch.step());
        // Glide positions are in ticks: time them as this note actually plays.
        let seconds_per_tick = (off - on) / note.duration.max(1) as f64;
        [
            TimedEvent {
                at: on,
                module,
                event: NoteEvent::On {
                    id,
                    freq: note.pitch.frequency() as f32,
                    key: key.clamp(0, 127) as u8,
                    velocity: note.velocity.clamp(1, 127),
                    shape: crate::bend::pitch_shape(&note.expression, seconds_per_tick),
                },
            },
            TimedEvent {
                at: off,
                module,
                event: NoteEvent::Off { id },
            },
        ]
    }

    /// Plays one of a node's outputs once through the preview instruments, as heard in
    /// the section in focus, cutting off any audition still sounding. Works whether or
    /// not the transport is playing. Returns the audition's length in seconds.
    pub fn audition(&mut self, now: f64, node: &str, port: Option<&str>) -> Result<f64, String> {
        let (value, bpm) = self.focused_value(node, port)?;
        let notes = audition::notes(&value, self.meter)?;
        let seconds = |t: Ticks| t as f64 * 60.0 / (bpm * PPQ as f64);
        // A little ahead, so the first note isn't already late when the audio thread sees it.
        let start = now + 0.03;
        let mut events = Vec::with_capacity(2 * notes.len());
        let mut end = start;
        for (module, note) in &notes {
            let off = start + seconds(note.end());
            end = end.max(off);
            events.extend(self.instrument_events(*module, note, start + seconds(note.start), off));
        }
        events.sort_by(|a, b| a.at.total_cmp(&b.at));
        self.audio
            .push(AudioMsg::Silence(vec![audition::SYNTH, audition::DRUMS]));
        self.audio.push(AudioMsg::Events(events));
        Ok(end - start)
    }

    /// Queues a sink's output from a window starting at time `at` (seconds).
    fn queue_sink(&mut self, sink: SinkOutput, at: f64) {
        let (port, channel, bend_range) = match sink.sink {
            Sink::Midi {
                port,
                channel,
                bend_range,
            } => (port, channel & 0x0f, bend_range),
            Sink::Control {
                port,
                channel,
                message,
            } => {
                // Sent when the value changes.
                if let Some(value) = sink.control {
                    let bytes = message.bytes(channel, value);
                    let key = (port.clone(), channel, message);
                    if self.controls_sent.get(&key) != Some(&bytes) {
                        self.controls_sent.insert(key, bytes.clone());
                        self.push(at, Event::Raw(MidiMessage { port, bytes }));
                    }
                }
                return;
            }
            Sink::Instrument => {
                for note in sink.notes {
                    let (on, off) = (self.time_of(note.start), self.time_of(note.end()));
                    let id = self.next_note_id;
                    let [on, _] = self.instrument_events(sink.module, &note, on, off);
                    self.audio_events.push(on);
                    let module = sink.module;
                    self.end_later(&note, Sounding::Instrument { module, id });
                }
                return;
            }
        };
        for note in sink.notes {
            let (key, _cents) = note.pitch.tuning().to_midi(note.pitch.step());
            if !(0..=127).contains(&key) {
                continue;
            }
            let key = key as u8;
            let velocity = note.velocity.clamp(1, 127);
            let port = port.clone();
            self.queue_bends(&port, channel, bend_range, &note);
            self.push(
                self.time_of(note.start),
                Event::On {
                    port: port.clone(),
                    channel,
                    key,
                    velocity,
                },
            );
            self.end_later(&note, Sounding::Midi { port, channel, key });
        }
    }

    /// Pitch bends for a note on a MIDI channel: its expression as it plays, or a return to
    /// the centre if an earlier note left the channel bent. Bends act on the whole
    /// channel, so overlapping notes there bend together.
    fn queue_bends(&mut self, port: &str, channel: u8, range: u8, note: &Note) {
        let (on, off) = (self.time_of(note.start), self.time_of(note.end()));
        let shape =
            crate::bend::pitch_shape(&note.expression, (off - on) / note.duration.max(1) as f64);
        let curve = crate::bend::bend_curve(&shape, off - on, range as f32);
        let key = (port.to_string(), channel);
        let last = self.bends_sent.get(&key).copied();
        if curve.len() == 1 && last.unwrap_or(crate::bend::CENTRE) == curve[0].1 {
            return;
        }
        for (i, &(t, value)) in curve.iter().enumerate() {
            // The starting bend goes just before the note-on.
            let at = if i == 0 { on - 0.001 } else { on + t };
            self.push(
                at,
                Event::Raw(MidiMessage {
                    port: port.to_string(),
                    bytes: crate::bend::bend_message(channel, value),
                }),
            );
        }
        self.bends_sent
            .insert(key, curve.last().map_or(crate::bend::CENTRE, |c| c.1));
    }

    /// Ends the notes of a released key at play tick `off`.
    fn end_held(&mut self, tag: u16, off: Ticks) {
        let Some(sounding) = self.sounding.remove(&tag) else {
            return;
        };
        let at = self.time_of(off);
        for note in sounding {
            self.end_note(note, at);
        }
    }

    /// Every note of the arrangement (or of `bars` bars without one), in song ticks,
    /// grouped by output node, as the current salt plays it (the first time through).
    /// With `sync` (for exports), slow nodes finish their best answer first and automation
    /// moves as finely as in playback; without it (the overview), once a beat.
    pub fn song_notes(&self, bars: u32, sync: bool) -> Vec<SinkOutput> {
        let song = self.pending_song.as_ref().unwrap_or(&self.song);
        let mut spans = Vec::new();
        if song.sections.is_empty() {
            let length = bars.max(1) * self.meter.ticks_per_bar();
            spans.push((0, 0, length, 0, 0, self.section_salt(None, 0), None));
        } else {
            let mut before = None;
            for (i, s) in song.sections.iter().enumerate() {
                spans.push((
                    s.graph,
                    s.start,
                    s.length,
                    s.key,
                    s.repeat,
                    self.section_salt(Some(i), 0),
                    before,
                ));
                before = Some(PreviousSection {
                    section: s.key,
                    repeat: s.repeat,
                    until: 0,
                });
            }
        }
        let slice = if sync { self.slice } else { PPQ };
        let mut out: Vec<SinkOutput> = Vec::new();
        for (graph, start, length, key, repeat, salt, before) in spans {
            let ctx = EvalContext {
                sync,
                section: key,
                repeat,
                game: Some(self.game_ctx(None)),
                previous: before,
                ..EvalContext::new(0, length, self.meter, salt)
            };
            for mut sink in song.graphs[graph].evaluate_sliced(&ctx, slice) {
                for n in &mut sink.notes {
                    n.start += start;
                }
                match out.iter_mut().find(|o| o.node == sink.node) {
                    Some(o) => o.notes.extend(sink.notes),
                    None => out.push(sink),
                }
            }
        }
        out
    }

    /// The tempo map of the arrangement: (song tick, bpm) at every change.
    pub fn tempo_map(&self) -> Vec<(Ticks, f64)> {
        let mut map: Vec<(Ticks, f64)> = vec![(0, self.section_bpm(self.song.locate(0)))];
        for s in &self.song.sections {
            let bpm = s.bpm.unwrap_or(self.bpm);
            if map.last().is_some_and(|&(_, b)| (b - bpm).abs() > 1e-9) {
                map.push((s.start, bpm));
            }
        }
        map
    }

    /// Length in seconds of the arrangement (or of `bars` bars without one).
    pub fn duration(&self, bars: u32) -> f64 {
        let seconds = |ticks: Ticks, bpm: f64| ticks as f64 / PPQ as f64 * 60.0 / bpm;
        if self.song.sections.is_empty() {
            return seconds(bars * self.meter.ticks_per_bar(), self.bpm);
        }
        self.song
            .sections
            .iter()
            .map(|s| seconds(s.length, s.bpm.unwrap_or(self.bpm)))
            .sum()
    }

    fn dispatch(&mut self, event: Event, out: &mut Vec<MidiMessage>) {
        match event {
            Event::Raw(m) => out.push(m),
            Event::On {
                port,
                channel,
                key,
                velocity,
            } => {
                let count = self.active.entry((port.clone(), channel, key)).or_insert(0);
                if *count > 0 {
                    // Retrigger: end the sounding note so the new one is heard.
                    out.push(MidiMessage {
                        port: port.clone(),
                        bytes: vec![0x80 | channel, key, 0],
                    });
                }
                *count += 1;
                out.push(MidiMessage {
                    port,
                    bytes: vec![0x90 | channel, key, velocity],
                });
            }
            Event::Off { port, channel, key } => {
                let k = (port, channel, key);
                if let Some(count) = self.active.get_mut(&k) {
                    *count -= 1;
                    if *count == 0 {
                        self.active.remove(&k);
                        out.push(MidiMessage {
                            port: k.0,
                            bytes: vec![0x80 | channel, key, 0],
                        });
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{GraphDoc, NodeDoc, WireDoc};
    use crate::spec::ParamValue;

    fn doc(kind: &str, params: &[(&str, ParamValue)]) -> GraphDoc {
        let n = |id: &str, kind: &str, params: &[(&str, ParamValue)]| NodeDoc {
            id: id.into(),
            kind: kind.into(),
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        };
        GraphDoc {
            nodes: vec![
                n(
                    "p",
                    "pattern",
                    &[("pattern", ParamValue::Text("x...".into()))],
                ),
                n("d", kind, params),
                n("o", "midi_out", &[("channel", ParamValue::Number(10.0))]),
            ],
            wires: vec![
                WireDoc {
                    from_node: "p".into(),
                    from_port: "rhythm".into(),
                    to_node: "d".into(),
                    to_port: "rhythm".into(),
                },
                WireDoc {
                    from_node: "d".into(),
                    from_port: "notes".into(),
                    to_node: "o".into(),
                    to_port: "notes".into(),
                },
            ],
            ..Default::default()
        }
    }

    /// Runs the engine with a fake clock and returns (time, bytes) of everything sent.
    fn run(engine: &mut Engine, until: f64) -> Vec<(f64, Vec<u8>)> {
        let mut sent = Vec::new();
        let mut now = 0.0;
        while now < until {
            for m in engine.poll(now) {
                sent.push((now, m.bytes));
            }
            now += 0.001;
        }
        sent
    }

    /// A drum hit on every beat and a whole-bar note, on built-in instruments.
    const HITS_AND_PAD: &str = r#"{"nodes":[
        {"id":"p","type":"pattern","params":{"pattern":"x","step":"1/4"}},
        {"id":"d","type":"drum","params":{}},{"id":"k","type":"drum_synth","params":{}},
        {"id":"c","type":"chord","params":{"symbol":"C"}},
        {"id":"w","type":"pattern","params":{"pattern":"x","step":"1/1"}},
        {"id":"h","type":"play_chords","params":{}},{"id":"y","type":"poly_synth","params":{}}],
      "wires":[{"from":{"node":"p","port":"rhythm"},"to":{"node":"d","port":"rhythm"}},
        {"from":{"node":"d","port":"notes"},"to":{"node":"k","port":"notes"}},
        {"from":{"node":"c","port":"chord"},"to":{"node":"h","port":"chords"}},
        {"from":{"node":"w","port":"rhythm"},"to":{"node":"h","port":"rhythm"}},
        {"from":{"node":"h","port":"notes"},"to":{"node":"y","port":"notes"}}]}"#;

    /// Note-ons sent since the last call: (time due, whether for the drums).
    fn note_ons(e: &mut Engine) -> Vec<(f64, bool)> {
        let drums = crate::graph::module_id("k");
        e.take_audio()
            .into_iter()
            .filter_map(|m| match m {
                AudioMsg::Events(events) => Some(events),
                _ => None,
            })
            .flatten()
            .filter(|t| matches!(t.event, NoteEvent::On { .. }))
            .map(|t| (t.at, t.module == drums))
            .collect()
    }

    #[test]
    fn a_stall_drops_missed_notes_and_brings_long_ones_back() {
        let doc = crate::api::parse_graph(&Json::parse(HITS_AND_PAD).unwrap()).unwrap();
        // At 120 bpm bars start at 0.05, 2.05, 4.05... and beats every half second.
        let stalled = |until: f64| {
            let mut e = Engine::new();
            let report = e.set_graph(&doc);
            assert!(report.issues.is_empty(), "{:?}", report.issues);
            e.set_bpm(0.0, 120.0);
            e.play(0.0, 1);
            run(&mut e, 1.8);
            note_ons(&mut e);
            e.poll(until);
            let ons = note_ons(&mut e);
            (e, ons)
        };
        // Back at 3.2 s: the hits at 2.05, 2.55 and 3.05 are gone; the chord that began
        // at 2.05 sounds until about 4 s, so it joins in.
        let (mut e, ons) = stalled(3.2);
        assert!(ons.iter().all(|&(_, drums)| !drums), "{ons:?}");
        assert_eq!(ons.len(), 3, "{ons:?}");
        assert!(ons.iter().all(|&(at, _)| (at - 2.05).abs() < 0.01));
        // Everything after is on time.
        e.poll(3.5);
        let next = note_ons(&mut e);
        assert_eq!(next.len(), 1, "{next:?}");
        assert!((next[0].0 - 3.55).abs() < 1e-6 && next[0].1);
        // Back just before the bar line: too little is left of the chord.
        let (_, ons) = stalled(3.85);
        assert!(ons.is_empty(), "{ons:?}");
        // A little late still plays everything.
        let (_, ons) = stalled(2.09);
        assert_eq!(ons.len(), 4, "{ons:?}");
    }

    #[test]
    fn audition_plays_through_the_preview_synth() {
        let mut e = Engine::new();
        e.set_graph(&doc("drum", &[]));
        e.take_audio();
        // A one-beat rhythm at 120 bpm loops to fill a bar: hits 0.5 s apart.
        e.set_bpm(0.0, 120.0);
        e.take_audio();
        let seconds = e.audition(10.0, "p", None).unwrap();
        assert!(seconds > 1.5 && seconds < 2.0, "{seconds}");
        let msgs = e.take_audio();
        assert_eq!(
            msgs[0],
            AudioMsg::Silence(vec![audition::SYNTH, audition::DRUMS])
        );
        let AudioMsg::Events(events) = &msgs[1] else {
            panic!("{msgs:?}")
        };
        let ons: Vec<f64> = events
            .iter()
            .filter(|ev| matches!(ev.event, NoteEvent::On { .. }))
            .map(|ev| ev.at)
            .collect();
        assert_eq!(ons.len(), 4);
        assert!(events.iter().all(|ev| ev.module == audition::DRUMS));
        assert!((ons[1] - ons[0] - 0.5).abs() < 1e-9);
        assert!(ons[0] > 10.0);
        // The output of a node that isn't there, or that makes notes, is refused.
        assert!(e.audition(10.0, "nope", None).is_err());
        assert!(e.audition(10.0, "d", None).is_err());
        // Every rack carries the preview instruments.
        e.set_graph(&doc("drum", &[]));
        let rack = e.take_audio().into_iter().find_map(|m| match m {
            AudioMsg::Rack { desc, .. } => Some(desc),
            _ => None,
        });
        assert!(rack
            .unwrap()
            .modules
            .iter()
            .any(|m| m.id == audition::SYNTH));
    }

    #[test]
    fn automated_sound_settings_reach_the_rack() {
        let n = |id: &str, kind: &str, params: &[(&str, f64)]| NodeDoc {
            id: id.into(),
            kind: kind.into(),
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), ParamValue::Number(*v)))
                .collect(),
        };
        let doc = GraphDoc {
            nodes: vec![
                n("s", "poly_synth", &[]),
                n(
                    "l",
                    "lfo",
                    &[("min", 200.0), ("max", 4000.0), ("cycle", 1.0)],
                ),
            ],
            wires: vec![WireDoc {
                from_node: "l".into(),
                from_port: "control".into(),
                to_node: "s".into(),
                to_port: "param.cutoff".into(),
            }],
            ..Default::default()
        };
        let mut e = Engine::new();
        e.set_graph(&doc);
        e.play(0.0, 1);
        run(&mut e, 2.0);
        let sets: Vec<(f64, f32)> = e
            .take_audio()
            .into_iter()
            .flat_map(|m| match m {
                AudioMsg::Set(s) => s,
                _ => Vec::new(),
            })
            .map(|s| match s.kind {
                ModuleKind::Poly(p) => (s.at, p.cutoff),
                k => panic!("{k:?}"),
            })
            .collect();
        assert!(sets.len() > 8, "{sets:?}");
        assert!(sets.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 != w[1].1));
        let (lo, hi) = sets
            .iter()
            .fold((f32::MAX, 0f32), |(lo, hi), s| (lo.min(s.1), hi.max(s.1)));
        assert!(lo < 400.0 && hi > 3500.0, "{lo} {hi}");
        // After a stop, playing again sends the settings again.
        e.stop();
        e.take_audio();
        e.play(10.0, 2);
        run(&mut e, 10.2);
        assert!(e.take_audio().iter().any(|m| matches!(m, AudioMsg::Set(_))));
    }

    #[test]
    fn probe_shows_any_output() {
        let mut e = Engine::new();
        e.set_graph(&doc("drum", &[]));
        let (text, view) = e.probe("p", Some("rhythm")).unwrap();
        assert_eq!(text, "x...");
        assert_eq!(view.unwrap().get("kind").unwrap().as_str(), Some("steps"));
        let (text, view) = e.probe("d", None).unwrap();
        assert!(text.starts_with("16 notes in bars 1–4"), "{text}");
        assert_eq!(view.unwrap().get("kind").unwrap().as_str(), Some("roll"));
        assert_eq!(e.probe("p", Some("nope")).unwrap_err(), "no output 'nope'");
        assert_eq!(e.probe("o", None).unwrap_err(), "this node has no output");
    }

    #[test]
    fn plays_quarter_notes_on_time() {
        let mut e = Engine::new();
        let report = e.set_graph(&doc("drum", &[]));
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        e.set_bpm(0.0, 120.0);
        e.play(0.0, 1);
        let sent = run(&mut e, 2.06);
        let ons: Vec<f64> = sent
            .iter()
            .filter(|(_, b)| b[0] == 0x99)
            .map(|(t, _)| *t)
            .collect();
        // 120 bpm: a beat every 0.5 s, starting after the 50 ms start delay.
        assert_eq!(ons.len(), 5, "{ons:?}");
        for (i, t) in ons.iter().enumerate() {
            let expected = 0.05 + 0.5 * i as f64;
            assert!(
                (t - expected).abs() < 0.0025,
                "note {i} at {t}, expected {expected}"
            );
        }
        assert!(sent.iter().any(|(_, b)| b == &vec![0x99, 36, 96]));
    }

    #[test]
    fn stop_releases_sounding_notes() {
        let mut e = Engine::new();
        e.set_graph(&doc("drum", &[]));
        e.play(0.0, 1);
        let _ = run(&mut e, 0.06); // first note-on sent, its note-off still queued
        let offs = e.stop();
        assert_eq!(
            offs,
            vec![MidiMessage {
                port: String::new(),
                bytes: vec![0x89, 36, 0]
            }]
        );
        assert!(e.poll(10.0).is_empty());
        assert!(e.stop().is_empty());
    }

    #[test]
    fn pitch_shapes_become_midi_pitch_bends() {
        let mut e = Engine::new();
        let mut d = doc("sequencer", &[("degrees", ParamValue::Text("1".into()))]);
        let node = |id: &str, kind: &str, params: &[(&str, ParamValue)]| NodeDoc {
            id: id.into(),
            kind: kind.into(),
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        };
        let wire = |a: &str, ap: &str, b: &str, bp: &str| WireDoc {
            from_node: a.into(),
            from_port: ap.into(),
            to_node: b.into(),
            to_port: bp.into(),
        };
        d.nodes.push(node("s", "scale", &[]));
        // Up a whole tone (the bend range) halfway through every note.
        d.nodes.push(node(
            "b",
            "pitch_shape",
            &[
                ("by", ParamValue::Text("Cents".into())),
                ("cents", ParamValue::Number(200.0)),
                ("at", ParamValue::Number(50.0)),
                ("time", ParamValue::Number(50.0)),
            ],
        ));
        d.wires.retain(|w| w.to_node != "o");
        d.wires.push(wire("s", "scale", "d", "scale"));
        d.wires.push(wire("d", "notes", "b", "notes"));
        d.wires.push(wire("b", "notes", "o", "notes"));
        assert!(e.set_graph(&d).issues.is_empty());
        e.set_bpm(0.0, 120.0);
        e.play(0.0, 1);
        let sent = run(&mut e, 1.2);
        let value = |b: &[u8]| b[1] as u16 | (b[2] as u16) << 7;
        let bends: Vec<(f64, u16)> = sent
            .iter()
            .filter(|(_, b)| b[0] == 0xe9)
            .map(|(t, b)| (*t, value(b)))
            .collect();
        let ons: Vec<f64> = sent
            .iter()
            .filter(|(_, b)| b[0] == 0x99)
            .map(|(t, _)| *t)
            .collect();
        assert!(ons.len() >= 2, "{sent:?}");
        // Each note starts centred (sent just before its note-on), then rises to the top.
        for &on in &ons[..2] {
            let before = bends.iter().rfind(|(t, _)| *t <= on).unwrap();
            assert_eq!(before.1, crate::bend::CENTRE, "centred at the note-on");
            let during: Vec<u16> = bends
                .iter()
                .filter(|(t, _)| *t > on && *t < on + 0.45)
                .map(|b| b.1)
                .collect();
            assert_eq!(during.last(), Some(&16383), "reaches the top");
            assert!(during.windows(2).all(|w| w[1] >= w[0]));
        }
        // Stopping recentres the channel.
        let stop = e.stop();
        assert!(stop
            .iter()
            .any(|m| m.bytes == crate::bend::bend_message(9, crate::bend::CENTRE)));
    }

    #[test]
    fn overlapping_notes_retrigger_without_cutting() {
        let mut e = Engine::new();
        // A long gate makes each hit overlap the next.
        let mut d = doc(
            "sequencer",
            &[
                ("degrees", ParamValue::Text("1".into())),
                ("gate", ParamValue::Number(200.0)),
            ],
        );
        d.nodes.push(NodeDoc {
            id: "s".into(),
            kind: "scale".into(),
            params: Default::default(),
        });
        d.wires.push(WireDoc {
            from_node: "s".into(),
            from_port: "scale".into(),
            to_node: "d".into(),
            to_port: "scale".into(),
        });
        assert!(e.set_graph(&d).issues.is_empty());
        e.set_bpm(0.0, 120.0);
        e.play(0.0, 1);
        let sent = run(&mut e, 1.3);
        let kinds: Vec<u8> = sent.iter().map(|(_, b)| b[0] & 0xf0).collect();
        // on, (off+on at the next hit), (off+on), ... never two ons without an off between.
        assert_eq!(&kinds[..5], &[0x90, 0x80, 0x90, 0x80, 0x90]);
        let releases = e.stop();
        assert_eq!(releases.len(), 1);
    }

    #[test]
    fn program_changes_at_start_and_on_edit() {
        let mut e = Engine::new();
        let mut d = doc("drum", &[]);
        d.nodes[2]
            .params
            .insert("program".into(), ParamValue::Number(49.0));
        e.set_graph(&d);
        e.play(0.0, 1);
        assert_eq!(e.poll(0.0)[0].bytes, vec![0xc9, 48]);
        d.nodes[2]
            .params
            .insert("program".into(), ParamValue::Number(1.0));
        e.set_graph(&d);
        assert!(e.poll(0.001).iter().any(|m| m.bytes == vec![0xc9, 0]));
    }

    #[test]
    fn tempo_change_keeps_playhead() {
        let mut e = Engine::new();
        e.set_bpm(0.0, 120.0);
        e.play(0.0, 1);
        let before = e.playhead(1.05);
        e.set_bpm(1.05, 60.0);
        assert!((e.playhead(1.05) - before).abs() < 1e-6);
        assert!((e.playhead(2.05) - before - PPQ as f64).abs() < 1e-6);
    }

    #[test]
    fn clock_sends_24_pulses_per_beat() {
        let mut e = Engine::new();
        e.set_clock_ports(vec!["synth".into()]);
        e.set_bpm(0.0, 120.0);
        e.play(0.0, 1);
        let sent = run(&mut e, 0.549);
        let start = sent
            .iter()
            .position(|(_, b)| b == &vec![0xfa])
            .expect("start sent");
        let pulses = sent.iter().filter(|(_, b)| b == &vec![0xf8]).count();
        assert_eq!(pulses, 24, "one beat at 120 bpm lasts 0.5 s");
        assert!(sent[..start].iter().any(|(_, b)| b == &vec![0xf2, 0, 0]));
        assert!(e.stop().iter().any(|m| m.bytes == vec![0xfc]));
    }

    #[test]
    fn latency_shifts_a_port() {
        let first_note = |latency: f64| {
            let mut e = Engine::new();
            e.set_graph(&doc("drum", &[]));
            e.set_midi_latency(vec![(DEFAULT_PORT.into(), latency)]);
            e.set_bpm(0.0, 120.0);
            e.play(0.0, 1);
            run(&mut e, 0.3)
                .into_iter()
                .find(|(_, b)| b[0] & 0xf0 == 0x90)
                .expect("a note")
                .0
        };
        let plain = first_note(0.0);
        assert!((first_note(100.0) - plain - 0.1).abs() < 0.002);
        assert!((plain - first_note(-30.0) - 0.03).abs() < 0.002);
    }

    #[test]
    fn control_changes_are_sent_when_they_change() {
        let n = |id: &str, kind: &str, params: &[(&str, ParamValue)]| NodeDoc {
            id: id.into(),
            kind: kind.into(),
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        };
        let doc = GraphDoc {
            nodes: vec![
                // 0 to 127 and back over a bar, as steps of 0, 64 and 127 a beat each.
                n(
                    "s",
                    "steps",
                    &[("values", ParamValue::Text("0 64 127 127".into()))],
                ),
                n(
                    "beats",
                    "pattern",
                    &[
                        ("pattern", ParamValue::Text("x".into())),
                        ("step", ParamValue::Text("1/4".into())),
                    ],
                ),
                n(
                    "cc",
                    "midi_cc",
                    &[
                        ("cc", ParamValue::Number(1.0)),
                        ("channel", ParamValue::Number(2.0)),
                    ],
                ),
            ],
            wires: vec![
                WireDoc {
                    from_node: "beats".into(),
                    from_port: "rhythm".into(),
                    to_node: "s".into(),
                    to_port: "rhythm".into(),
                },
                WireDoc {
                    from_node: "s".into(),
                    from_port: "control".into(),
                    to_node: "cc".into(),
                    to_port: "value".into(),
                },
            ],
            ..Default::default()
        };
        let mut e = Engine::new();
        let report = e.set_graph(&doc);
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        e.set_bpm(0.0, 120.0);
        e.play(0.0, 1);
        let sent: Vec<Vec<u8>> = run(&mut e, 2.2)
            .into_iter()
            .map(|(_, b)| b)
            .filter(|b| b[0] == 0xb1)
            .collect();
        assert_eq!(
            sent,
            [
                vec![0xb1, 1, 0],
                vec![0xb1, 1, 64],
                vec![0xb1, 1, 127],
                vec![0xb1, 1, 0]
            ]
        );
    }

    #[test]
    fn follows_incoming_clock() {
        let mut e = Engine::new();
        e.set_bpm(0.0, 90.0);
        e.set_clock_follow(true);
        // Start, then pulses at 150 bpm (1/60 s apart).
        e.clock_message(1.0, 0xfa, 7);
        assert!(e.is_playing());
        let gap = 60.0 / (150.0 * 24.0);
        for i in 0..48 {
            e.clock_message(1.0 + i as f64 * gap, 0xf8, 0);
        }
        assert!((e.clock_bpm().unwrap() - 150.0).abs() < 0.01);
        // Beat 2 (pulse 24) was re-anchored: the playhead is a beat in a beat after it.
        let beat2 = 1.0 + 24.0 * gap + START_DELAY;
        assert!((e.playhead(beat2) - PPQ as f64).abs() < 1.0);
        assert!((e.playhead(beat2 + 0.4) - 2.0 * PPQ as f64).abs() < 1.0);
        e.clock_message(2.0, 0xfc, 0);
        assert!(!e.is_playing());
        // Play while the clock is already running: beats count from there.
        for i in 0..240 {
            e.clock_message(2.0 + i as f64 * gap, 0xf8, 0);
        }
        let from = 2.0 + 240.0 * gap;
        e.play(from, 0);
        for i in 0..30 {
            e.clock_message(from + i as f64 * gap, 0xf8, 0);
        }
        let beat2 = from + 24.0 * gap + START_DELAY;
        assert!((e.playhead(beat2) - PPQ as f64).abs() < 1.0);
        e.stop();
        // Not following: clock messages do nothing.
        e.set_clock_follow(false);
        e.clock_message(3.0, 0xfa, 0);
        assert!(!e.is_playing());
    }

    use crate::graph::SectionDoc;

    fn section(
        name: &str,
        bars: u32,
        bpm: Option<f64>,
        overrides: &[(&str, &str, ParamValue)],
    ) -> SectionDoc {
        SectionDoc {
            name: name.into(),
            bars,
            bpm,
            overrides: overrides
                .iter()
                .map(|(n, p, v)| (n.to_string(), p.to_string(), v.clone()))
                .collect(),
            ..Default::default()
        }
    }

    /// Kicks on every beat; in section B the pattern is twice as busy and faster.
    fn arranged() -> GraphDoc {
        let mut d = doc("drum", &[]);
        d.sections = vec![
            section("A", 1, None, &[]),
            section(
                "B",
                1,
                Some(240.0),
                &[("p", "pattern", ParamValue::Text("x.".into()))],
            ),
        ];
        d
    }

    #[test]
    fn sections_play_in_order_with_their_overrides_and_tempo() {
        let mut e = Engine::new();
        assert!(e.set_graph(&arranged()).issues.is_empty());
        e.set_bpm(0.0, 120.0);
        e.set_loop(LoopMode::Off);
        e.play(0.0, 1);
        let sent = run(&mut e, 4.0);
        let ons: Vec<f64> = sent
            .iter()
            .filter(|(_, b)| b[0] == 0x99)
            .map(|(t, _)| *t)
            .collect();
        // A: 4 beats at 120 bpm (2 s). B: 8 eighths at 240 bpm (1 s), then the song ends.
        assert_eq!(ons.len(), 12, "{ons:?}");
        assert!((ons[4] - 2.05).abs() < 0.003, "B starts at 2 s: {}", ons[4]);
        assert!(
            (ons[5] - 2.175).abs() < 0.003,
            "eighths at 240 bpm: {}",
            ons[5]
        );
        assert!(!e.is_playing(), "stops at the end of the arrangement");
        assert_eq!(e.duration(0), 3.0);
        assert_eq!(e.tempo_map(), vec![(0, 120.0), (3840, 240.0)]);
    }

    #[test]
    fn loops_cues_and_cursor() {
        let mut e = Engine::new();
        e.set_graph(&arranged());
        e.set_bpm(0.0, 120.0);
        // Loop B only, starting from the cursor in A: playback jumps to B.
        e.set_loop(LoopMode::Section(1));
        e.play(0.0, 1);
        let sent = run(&mut e, 2.04);
        let ons = sent.iter().filter(|(_, b)| b[0] == 0x99).count();
        assert_eq!(ons, 16, "two passes of B");
        assert_eq!(e.position(2.04).section, Some(1));
        e.stop();
        // Cue A while B loops: it takes over at the next bar line.
        e.play(0.0, 1);
        let _ = run(&mut e, 0.3);
        e.cue(0);
        assert_eq!(e.cued(), Some(0));
        let mut now = 0.3;
        while now < 1.2 {
            e.poll(now);
            now += 0.001;
        }
        assert_eq!(e.position(1.2).section, Some(0));
        assert_eq!(e.loop_mode(), LoopMode::Section(0));
        e.stop();
        e.set_cursor(3840 + 100);
        assert_eq!(e.position(0.0).song, 3840);
    }

    /// Two sections: a random melody on channel 1, and two-bar chords on channel 2 that are
    /// C in A and F# in B.
    const VISITS: &str = r##"{"bpm":120,"nodes":[
        {"id":"p","type":"pattern","params":{"pattern":"x","step":"1/8"}},
        {"id":"s","type":"scale","params":{}},{"id":"w","type":"random_walk","params":{}},
        {"id":"o","type":"midi_out","params":{"channel":1}},
        {"id":"c","type":"progression","params":{"chords":"C","notation":"Chord symbols","bars":2}},
        {"id":"h","type":"play_chords","params":{"gate":100}},
        {"id":"q","type":"midi_out","params":{"channel":2}}],
      "wires":[{"from":{"node":"s","port":"scale"},"to":{"node":"w","port":"scale"}},
        {"from":{"node":"p","port":"rhythm"},"to":{"node":"w","port":"rhythm"}},
        {"from":{"node":"w","port":"notes"},"to":{"node":"o","port":"notes"}},
        {"from":{"node":"c","port":"chords"},"to":{"node":"h","port":"chords"}},
        {"from":{"node":"h","port":"notes"},"to":{"node":"q","port":"notes"}}],
      "arrangement":{"sections":[{"name":"A","bars":2},
        {"name":"B","bars":2,"overrides":{"c":{"chords":"F#"}}}]}}"##;

    #[test]
    fn a_section_returned_to_plays_something_new() {
        let mut e = Engine::new();
        e.load(&Project::parse(VISITS).unwrap());
        e.cue(0);
        e.play(0.0, 1);
        let mut bars = vec![Vec::new(); 7];
        for ms in 0..14_000 {
            match ms {
                2_500 => e.cue(1), // from bar 3 (4 s)
                4_500 => e.cue(0), // from bar 4
                6_500 => e.cue(0), // again, from bar 5
                _ => {}
            }
            for m in e.poll(ms as f64 / 1000.0) {
                if m.bytes[0] == 0x90 {
                    bars[ms / 2000].push(m.bytes[1]);
                }
            }
            // What is heard, not what is being decided.
            let playing = e.position(ms as f64 / 1000.0).section;
            assert_eq!(playing, Some((4_050..6_050).contains(&ms) as usize), "{ms}");
        }
        let firsts = [&bars[0], &bars[3], &bars[4], &bars[6]];
        for (i, a) in firsts.iter().enumerate() {
            assert_eq!(a.len(), 8);
            assert!(firsts[..i].iter().all(|b| a != b), "{bars:?}");
        }
    }

    #[test]
    fn a_switch_ends_the_notes_still_sounding() {
        let mut e = Engine::new();
        e.load(&Project::parse(VISITS).unwrap());
        e.play(0.0, 1);
        let mut chords = Vec::new();
        for ms in 0..5_000 {
            if ms == 500 {
                e.cue(1);
            }
            for m in e.poll(ms as f64 / 1000.0) {
                if m.bytes[0] & 0x0f == 1 {
                    chords.push((ms, m.bytes[0] >> 4, m.bytes[1]));
                }
            }
        }
        let at = |t: i32, kind: u8| -> Vec<u8> {
            let near = |c: &&(i32, u8, u8)| (c.0 - t).abs() < 5 && c.1 == kind;
            chords.iter().filter(near).map(|c| c.2).collect()
        };
        assert_eq!(at(50, 9), [60, 64, 67], "{chords:?}");
        assert_eq!(at(2_050, 8), [60, 64, 67], "released a bar early");
        assert_eq!(at(2_050, 9), [66, 70, 73]);
        assert_eq!(chords.len(), 9, "F# is held for its two bars: {chords:?}");
    }

    #[test]
    fn quantized_edits_wait_for_the_bar_line() {
        let mut e = Engine::new();
        e.set_graph(&doc("drum", &[]));
        e.set_bpm(0.0, 120.0);
        e.quantize_edits = true;
        e.play(0.0, 1);
        let _ = run(&mut e, 0.6); // into beat 2
        let mut busier = doc("drum", &[]);
        busier.nodes[0]
            .params
            .insert("pattern".into(), ParamValue::Text("x.".into()));
        e.set_graph(&busier);
        let mut sent = Vec::new();
        let mut now = 0.6;
        while now < 2.32 {
            for m in e.poll(now) {
                sent.push((now, m.bytes));
            }
            now += 0.001;
        }
        let ons: Vec<f64> = sent
            .iter()
            .filter(|(_, b)| b[0] == 0x99)
            .map(|(t, _)| *t)
            .collect();
        // Beats 3 and 4 of bar 1 unchanged, then eighths from bar 2 (2.05 s).
        assert!(
            (ons[0] - 1.05).abs() < 0.003 && (ons[1] - 1.55).abs() < 0.003,
            "{ons:?}"
        );
        assert!(
            (ons[2] - 2.05).abs() < 0.003 && (ons[3] - 2.30).abs() < 0.003,
            "{ons:?}"
        );
    }

    #[test]
    fn a_cued_or_looped_section_can_be_removed() {
        for quantize in [false, true] {
            let mut e = Engine::new();
            e.set_graph(&arranged());
            e.quantize_edits = quantize;
            e.set_loop(LoopMode::Section(1));
            e.play(0.0, 1);
            let _ = run(&mut e, 0.3);
            e.cue(1);
            let mut shorter = arranged();
            shorter.sections.pop();
            e.set_graph(&shorter);
            let _ = run(&mut e, 5.0);
            assert_eq!((e.cued(), e.loop_mode()), (None, LoopMode::Song));
            assert_eq!(e.position(5.0).section, Some(0));
        }
    }

    #[test]
    fn section_sounds_and_tempos_change_on_time() {
        let mut d = arranged();
        d.nodes.push(NodeDoc {
            id: "a".into(),
            kind: "audio_out".into(),
            params: HashMap::new(),
        });
        let overrides = [("a", "level", ParamValue::Number(-20.0))];
        d.sections[1] = section("B", 1, Some(240.0), &overrides);
        let mut e = Engine::new();
        e.set_graph(&d);
        e.set_bpm(0.0, 120.0);
        e.take_audio();
        e.play(0.0, 1);
        let _ = run(&mut e, 1.95);
        // An edit while the change to B is on its way: B's new sound comes on time too.
        e.set_graph(&d);
        let changes: Vec<(f64, bool)> = e
            .take_audio()
            .iter()
            .filter_map(|m| match m {
                AudioMsg::Rack { at, .. } => Some((*at, true)),
                AudioMsg::Tempo { at, .. } => Some((*at, false)),
                _ => None,
            })
            .collect();
        let b = 2.0 + START_DELAY;
        let expected = [(START_DELAY, false), (b, false), (b, true), (b, true)];
        assert_eq!(changes.len(), expected.len(), "{changes:?}");
        for (got, want) in changes.iter().zip(expected) {
            assert!(
                (got.0 - want.0).abs() < 1e-6 && got.1 == want.1,
                "{changes:?}"
            );
        }
        // An edit waiting for the bar line changes the sound there, not when it is scheduled.
        let mut e = Engine::new();
        e.quantize_edits = true;
        e.set_bpm(0.0, 120.0);
        e.set_graph(&doc("drum", &[]));
        e.play(0.0, 1);
        let _ = run(&mut e, 1.0);
        e.set_graph(&doc("drum", &[]));
        e.take_audio();
        let _ = run(&mut e, 2.0);
        let at = e.take_audio().iter().find_map(|m| match m {
            AudioMsg::Rack { at, .. } => Some(*at),
            _ => None,
        });
        assert!((at.unwrap() - b).abs() < 1e-6, "{at:?}");
    }

    #[test]
    fn song_notes_cover_the_arrangement() {
        let mut e = Engine::new();
        e.set_graph(&arranged());
        let notes = e.song_notes(4, true);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].notes.len(), 4 + 8);
        assert_eq!(notes[0].notes[4].start, 3840);
        assert_eq!(notes[0].notes[5].start, 3840 + 480);
    }

    #[test]
    fn salts_are_fresh_per_play_unless_locked_or_unplayed() {
        let mut e = Engine::new();
        e.set_graph(&doc("drum", &[]));
        e.set_salt(5);
        // A salt that hasn't been played yet (what the previews show) is what Play uses.
        e.play(0.0, 100);
        assert_eq!(e.salt(), 5);
        e.stop();
        assert_eq!(e.salt(), 5, "stopping keeps what was heard");
        e.play(1.0, 200);
        assert_eq!(e.salt(), 200, "then each Play is fresh");
        e.stop();
        // Locking the project keeps the current salt for every playback.
        assert_eq!(e.set_random(true, None), 200);
        e.play(2.0, 300);
        assert_eq!(e.salt(), 200);
        e.stop();
        // Rerolling picks a new one, locked or not.
        assert_eq!(e.reroll(400), 400);
        e.play(3.0, 500);
        assert_eq!(e.salt(), 400);
        e.stop();
        e.set_random(false, None);
        e.play(4.0, 600);
        assert_eq!(e.salt(), 600);
    }

    fn walk_doc(walk: &[(&str, ParamValue)]) -> GraphDoc {
        let n = |id: &str, kind: &str, params: &[(&str, ParamValue)]| NodeDoc {
            id: id.into(),
            kind: kind.into(),
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        };
        GraphDoc {
            nodes: vec![n("s", "scale", &[]), n("w", "random_walk", walk)],
            wires: vec![WireDoc {
                from_node: "s".into(),
                from_port: "scale".into(),
                to_node: "w".into(),
                to_port: "scale".into(),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn previews_follow_the_salt_and_locking_keeps_them() {
        let preview = |e: &Engine| {
            let r = e.report();
            r.previews.iter().find(|p| p.0 == "w").unwrap().1.clone()
        };
        let mut e = Engine::new();
        e.set_graph(&walk_doc(&[]));
        e.set_salt(9);
        let heard = preview(&e);
        e.set_salt(10);
        assert_ne!(preview(&e), heard, "a new salt, new previews");
        e.set_salt(9);
        assert_eq!(preview(&e), heard);
        // Lock it with the captured seed: the same melody whatever the salt.
        let seed = e.capture_seed("w").unwrap();
        e.set_graph(&walk_doc(&[
            ("lock", ParamValue::Bool(true)),
            ("seed", ParamValue::Number(seed as f64)),
        ]));
        assert_eq!(preview(&e), heard);
        e.set_salt(11);
        assert_eq!(preview(&e), heard);
    }

    #[test]
    fn previews_follow_the_playhead() {
        let mut e = Engine::new();
        e.set_bpm(0.0, 120.0);
        e.set_graph(&walk_doc(&[]));
        let first = e.preview_key();
        e.play(0.0, 1);
        run(&mut e, 0.5);
        let playing = e.preview_key();
        assert_eq!(
            playing, first,
            "the previews already showed what Play plays"
        );
        // 4 bars at 120 bpm is 8 s: the previews move on to the next block.
        run(&mut e, 8.2);
        assert_ne!(e.preview_key(), playing);
        let text = e
            .report()
            .previews
            .into_iter()
            .find(|p| p.0 == "w")
            .unwrap()
            .1;
        assert!(text.contains("bars 5–8"), "{text}");
    }

    // ---- Live input --------------------------------------------------------------

    fn node(id: &str, kind: &str, params: &[(&str, ParamValue)]) -> NodeDoc {
        NodeDoc {
            id: id.into(),
            kind: kind.into(),
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        }
    }

    fn wire(from: &str, out: &str, to: &str, input: &str) -> WireDoc {
        WireDoc {
            from_node: from.into(),
            from_port: out.into(),
            to_node: to.into(),
            to_port: input.into(),
        }
    }

    fn text(s: &str) -> ParamValue {
        ParamValue::Text(s.into())
    }

    /// Like `run`, from `from` (the engine's clock keeps going between calls).
    fn run_from(engine: &mut Engine, from: f64, until: f64) -> Vec<(f64, Vec<u8>)> {
        let mut sent = Vec::new();
        let mut now = from;
        while now < until {
            for m in engine.poll(now) {
                sent.push((now, m.bytes));
            }
            now += 0.001;
        }
        sent
    }

    fn live_doc() -> GraphDoc {
        GraphDoc {
            nodes: vec![node("m", "midi_in", &[]), node("o", "midi_out", &[])],
            wires: vec![wire("m", "notes", "o", "notes")],
            ..Default::default()
        }
    }

    #[test]
    fn live_notes_play_after_the_live_delay_and_end_on_release() {
        let mut e = Engine::new();
        e.set_graph(&live_doc());
        e.set_bpm(0.0, 120.0);
        e.set_perform(true);
        e.set_live_lookahead(20.0);
        let delay = e.live_delay();
        // 20 ms plus a 1/32 beat at 120 bpm.
        assert!((delay - (0.02 + 0.5 / 32.0)).abs() < 1e-9, "{delay}");
        e.play(0.0, 1);
        run_from(&mut e, 0.0, 1.0);
        e.midi_in(1.0, &[0x90, 60, 100]);
        let sent = run_from(&mut e, 1.0, 1.5);
        let on: Vec<f64> = sent
            .iter()
            .filter(|(_, b)| b == &[0x90, 60, 100])
            .map(|(t, _)| *t)
            .collect();
        assert_eq!(on.len(), 1, "{sent:?}");
        assert!((on[0] - (1.0 + delay)).abs() < 0.003, "{on:?}");
        assert!(
            !sent.iter().any(|(_, b)| b[0] == 0x80),
            "held: no note-off yet"
        );
        e.midi_in(1.5, &[0x80, 60, 0]);
        let sent = run_from(&mut e, 1.5, 2.0);
        let off: Vec<f64> = sent
            .iter()
            .filter(|(_, b)| b[0] == 0x80)
            .map(|(t, _)| *t)
            .collect();
        assert_eq!(off.len(), 1, "{sent:?}");
        assert!((off[0] - (1.5 + delay)).abs() < 0.003, "{off:?}");
        // A longer lookahead hears the input later.
        e.set_live_lookahead(50.0);
        assert!((e.live_delay() - delay - 0.03).abs() < 1e-9);
    }

    #[test]
    fn stop_ends_held_live_notes() {
        let mut e = Engine::new();
        e.set_graph(&live_doc());
        e.set_perform(true);
        e.play(0.0, 1);
        e.midi_in(0.5, &[0x90, 64, 100]);
        run_from(&mut e, 0.0, 1.0);
        let offs = e.stop();
        assert_eq!(
            offs.iter().filter(|m| m.bytes == [0x80, 64, 0]).count(),
            1,
            "{offs:?}"
        );
    }

    #[test]
    fn live_nodes_are_silent_in_compose_mode() {
        let mut e = Engine::new();
        let report = e.set_graph(&live_doc());
        assert!(report
            .issues
            .iter()
            .any(|i| i.node == "m" && i.message.contains("Perform")));
        e.play(0.0, 1);
        e.midi_in(0.5, &[0x90, 60, 100]);
        let sent = run_from(&mut e, 0.0, 1.0);
        assert!(!sent.iter().any(|(_, b)| b[0] == 0x90), "{sent:?}");
        // Perform mode also brings the short slice; Compose keeps the usual one.
        assert_eq!(e.current_slice(), PPQ / 4);
        e.set_perform(true);
        assert_eq!(e.current_slice(), LIVE_SLICE);
        assert!(e.current_lookahead() < e.lookahead);
    }

    #[test]
    fn live_cc_drives_a_parameter_while_performing() {
        let doc = GraphDoc {
            nodes: vec![
                node(
                    "k",
                    "midi_in_cc",
                    &[
                        ("cc", ParamValue::Number(74.0)),
                        ("max", ParamValue::Number(12.0)),
                    ],
                ),
                node("t", "transpose", &[]),
                node("c", "chord", &[("symbol", text("C"))]),
            ],
            wires: vec![
                wire("c", "chord", "t", "chords"),
                wire("k", "control", "t", "param.semitones"),
            ],
            ..Default::default()
        };
        let mut e = Engine::new();
        e.set_graph(&doc);
        e.set_perform(true);
        e.midi_in(0.0, &[0xb0, 74, 127]);
        let preview = e
            .report()
            .previews
            .into_iter()
            .find(|p| p.0 == "t")
            .unwrap()
            .1;
        assert!(
            preview.starts_with('C'),
            "a 12-semitone shift is C again: {preview}"
        );
        e.midi_in(0.0, &[0xb0, 74, 21]);
        let preview = e
            .report()
            .previews
            .into_iter()
            .find(|p| p.0 == "t")
            .unwrap()
            .1;
        assert!(preview.starts_with('D'), "{preview}");
    }

    fn take_params(e: &mut Engine) -> Vec<(String, ParamValue)> {
        let mut captured = e.take_captured();
        assert_eq!(captured.len(), 1, "{captured:?}");
        captured.remove(0).params
    }

    fn press(e: &mut Engine, at: f64, keys: &[u8]) {
        for &k in keys {
            e.midi_in(at, &[0x90, k, 100]);
        }
    }

    fn release(e: &mut Engine, at: f64, keys: &[u8]) {
        for &k in keys {
            e.midi_in(at, &[0x80, k, 0]);
        }
    }

    #[test]
    fn chords_are_captured_into_symbols() {
        let doc = GraphDoc {
            nodes: vec![node("c", "chord", &[]), node("p", "progression", &[])],
            ..Default::default()
        };
        let mut e = Engine::new();
        e.set_graph(&doc);
        assert!(e.arm_capture("c", "octave").is_err());
        e.arm_capture("c", "symbol").unwrap();
        press(&mut e, 0.0, &[57, 60, 64, 67]);
        release(&mut e, 0.1, &[60, 64]);
        assert!(e.take_captured().is_empty(), "not until every key is up");
        release(&mut e, 0.1, &[57, 67]);
        assert_eq!(
            take_params(&mut e),
            [
                ("symbol".to_string(), text("Am7")),
                ("octave".to_string(), ParamValue::Number(3.0))
            ]
        );
        assert!(e.capture_status().is_none(), "a chord is captured once");

        // A progression keeps listening, adding a chord each time.
        e.arm_capture("p", "chords").unwrap();
        press(&mut e, 1.0, &[62, 65, 69]);
        release(&mut e, 1.1, &[62, 65, 69]);
        press(&mut e, 1.2, &[55, 59, 62, 65]);
        release(&mut e, 1.3, &[55, 59, 62, 65]);
        let captured = e.take_captured();
        assert_eq!(captured[1].params[0], ("chords".to_string(), text("Dm G7")));
        assert_eq!(
            captured[1].params[1],
            ("notation".to_string(), text("Chord symbols"))
        );
        assert_eq!(e.capture_status().unwrap().2, "armed");
        // Something that isn't a chord says so and keeps waiting.
        press(&mut e, 1.4, &[60, 61, 62]);
        release(&mut e, 1.5, &[60, 61, 62]);
        assert!(e.take_captured().is_empty());
        assert!(e
            .capture_status()
            .unwrap()
            .3
            .unwrap()
            .contains("isn't a chord"));
        e.finish_capture();
        assert!(e.capture_status().is_none());
    }

    #[test]
    fn notes_played_in_turn_become_degrees_or_a_scale() {
        let doc = GraphDoc {
            nodes: vec![
                node(
                    "s",
                    "scale",
                    &[("root", text("D")), ("scale", text("Dorian"))],
                ),
                node("q", "sequencer", &[]),
                node("k", "scale", &[]),
            ],
            wires: vec![wire("s", "scale", "q", "scale")],
            ..Default::default()
        };
        let mut e = Engine::new();
        e.set_graph(&doc);
        e.arm_capture("q", "degrees").unwrap();
        // D4 F4 A4, then C4 below the root; E4 and G4 struck together count once (the top).
        for (i, k) in [62u8, 65, 69, 60].into_iter().enumerate() {
            let t = i as f64 * 0.2;
            press(&mut e, t, &[k]);
            release(&mut e, t + 0.1, &[k]);
        }
        press(&mut e, 1.0, &[64, 67]);
        e.poll(2.0);
        assert!(e.take_captured().is_empty(), "still listening");
        e.poll(3.1);
        assert_eq!(
            take_params(&mut e),
            [("degrees".to_string(), text("1 3 5 -1 4"))]
        );

        e.arm_capture("k", "scale").unwrap();
        press(&mut e, 4.0, &[69, 71, 72, 74, 76, 77, 79, 81]);
        e.finish_capture();
        assert_eq!(
            take_params(&mut e),
            [
                ("root".to_string(), text("A")),
                ("scale".to_string(), text("Custom")),
                ("notes".to_string(), text("A B C D E F G")),
            ]
        );
    }

    #[test]
    fn recording_takes_one_pass_of_the_loop() {
        let doc = GraphDoc {
            nodes: vec![node("r", "recorded", &[("bars", ParamValue::Number(1.0))])],
            ..Default::default()
        };
        let mut e = Engine::new();
        e.set_graph(&doc);
        e.set_bpm(0.0, 120.0);
        e.play(0.0, 1);
        run_from(&mut e, 0.0, 0.5);
        // Armed mid-bar, the pass starts at the next bar: tick 3840, 2 s after the start delay.
        e.arm_capture("r", "notes").unwrap();
        run_from(&mut e, 0.5, 1.0);
        assert_eq!(e.capture_status().unwrap().2, "waiting");
        run_from(&mut e, 1.0, 2.3);
        assert_eq!(e.capture_status().unwrap().2, "recording");
        e.midi_in(2.3, &[0x90, 60, 100]); // a quarter in
        run_from(&mut e, 2.3, 2.8);
        e.midi_in(2.8, &[0x80, 60, 0]); // a quarter later
        e.midi_in(3.55, &[0x90, 67, 90]); // held past the end
        run_from(&mut e, 2.8, 4.2);
        assert!(e.capture_status().is_none());
        let params = take_params(&mut e);
        let ParamValue::Text(notes) = &params[0].1 else {
            panic!()
        };
        let notes = crate::nodes::input::decode_recorded(notes).unwrap();
        assert_eq!(notes.len(), 2, "{notes:?}");
        let near = |a: Ticks, b: Ticks| a.abs_diff(b) <= 4;
        assert!(
            near(notes[0].0, 480) && near(notes[0].1, 960) && notes[0].2 == 60,
            "{notes:?}"
        );
        assert!(
            near(notes[1].0, 2880) && near(notes[1].1, 960) && notes[1].2 == 67,
            "{notes:?}"
        );
    }
}
