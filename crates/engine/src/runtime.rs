//! Playing a project inside another program, such as a game.
//!
//! [`Player::load`] gives two halves. The [`Player`] decides what plays: keep it in the
//! game's state and call [`Player::update`] every frame. The [`Renderer`] makes the sound:
//! give it to the audio callback of whatever the game uses for sound.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let project = std::fs::read_to_string("music.componium")?;
//! let (mut player, mut renderer) = componium::Player::load(&project, 48_000)?;
//! player.play();
//!
//! // In the audio callback, with interleaved stereo samples:
//! let mut samples = [0.0; 2 * 512];
//! renderer.render(&mut samples);
//!
//! // Every frame:
//! player.update();
//! # Ok(())
//! # }
//! ```
//!
//! **Time is the audio rendered.** There is no other clock, so the music can't drift from
//! the sound card, and it pauses while nothing calls [`Renderer::render`].
//!
//! **Updates may be late, up to a point.** Notes are decided a little ahead (see
//! [`Player::set_lookahead`]). When the game stalls for longer, the music has a gap and
//! carries on where it would have been. An update usually takes well under a millisecond,
//! but one that starts a Counterpoint node's next phrase can take ten: with those, update
//! from a thread of your own, every 10 ms or so.
//!
//! **The audio thread is left alone.** Rendering doesn't allocate, lock or wait.

use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use componium_synth::channel::channel;
use componium_synth::{Rack, RackSender};

use crate::graph::NodeIssue;
use crate::project::Project;
use crate::spec::PortType;
use crate::{inspect, spec_for, Engine};

/// How far ahead notes are decided by default, in seconds: room for a large audio buffer
/// and a few slow frames.
const LOOKAHEAD: f64 = 0.25;

/// How long after [`Player::play`] the music starts, in seconds.
const START_DELAY: f64 = 0.1;

/// How long the sound takes to come back up when playing again after a fade, in seconds.
const FADE_BACK: f32 = 0.02;

/// How quickly the master volume follows a change (a time constant, in seconds).
const VOLUME_TIME: f32 = 0.03;

/// Why a project can't be played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError(String);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

/// What the two halves tell each other, besides the music itself.
struct Shared {
    /// Frames rendered, or being rendered: the next thing to be heard is after these.
    frames: AtomicU64,
    /// Share of the audio's time spent rendering it, as `f32` bits.
    load: AtomicU32,
    /// Master volume, as `f32` bits.
    volume: AtomicU32,
    /// The fade in progress (see [`pack_fade`]).
    fade: AtomicU64,
}

/// A fade as one number, so its parts arrive together: the level to go to, and how many
/// seconds a whole fade takes.
fn pack_fade(to: f32, seconds: f32) -> u64 {
    ((to.to_bits() as u64) << 32) | seconds.to_bits() as u64
}

fn unpack_fade(fade: u64) -> (f32, f32) {
    (
        f32::from_bits((fade >> 32) as u32),
        f32::from_bits(fade as u32),
    )
}

/// Decides what plays: the half that stays with the game. See the [module](self).
pub struct Player {
    engine: Engine,
    /// In a mutex only so that the player is `Sync`; it is never locked.
    rack: Mutex<RackSender>,
    shared: Arc<Shared>,
    sample_rate: f64,
    issues: Vec<NodeIssue>,
    /// When the fade-out in progress ends, and playback with it.
    stop_at: Option<f64>,
    /// How long that fade takes.
    fade: f32,
}

/// Makes the sound: the half for the audio thread. See the [module](self).
pub struct Renderer {
    /// In a mutex only so that the renderer is `Sync`; it is never locked.
    rack: Mutex<Rack>,
    shared: Arc<Shared>,
    sample_rate: f64,
    frames: u64,
    /// The master volume as heard, on its way to the one set (`None` before any sound).
    volume: Option<f32>,
    /// The fade's level, 0 to 1.
    level: f32,
    load: f32,
}

impl Player {
    /// Opens a project (the text of a `.componium` file) to play at a sample rate in Hz.
    /// It is stopped until [`Player::play`].
    ///
    /// Fails if the text isn't a project in the current format, uses a node this version
    /// doesn't have, or has no Audio out. See [`Player::issues`] for smaller problems.
    pub fn load(project: &str, sample_rate: u32) -> Result<(Player, Renderer), LoadError> {
        let project = Project::parse(project).map_err(LoadError)?;
        if sample_rate == 0 {
            return Err(LoadError("the sample rate is 0".into()));
        }
        let nodes = &project.graph.nodes;
        if let Some(n) = nodes.iter().find(|n| spec_for(&n.kind).is_none()) {
            return Err(LoadError(format!(
                "unknown node type '{}' (node {})",
                n.kind, n.id
            )));
        }
        if !nodes.iter().any(|n| n.kind == "audio_out") {
            return Err(LoadError(
                "the project has no Audio out, so it makes no sound".into(),
            ));
        }

        let mut engine = Engine::new();
        engine.lookahead = LOOKAHEAD;
        engine.start_delay = START_DELAY;
        let mut issues = engine.load(&project).issues;
        let unheard = unheard(&project);
        for issue in engine.compile_issues().chain(&unheard) {
            if !issues.contains(issue) {
                issues.push(issue.clone());
            }
        }
        if project.seed.is_none() {
            engine.set_salt(fresh_salt());
        }

        let (sender, rack) = channel(sample_rate as f32);
        let shared = Arc::new(Shared {
            frames: AtomicU64::new(0),
            load: AtomicU32::new(0),
            volume: AtomicU32::new(1.0f32.to_bits()),
            fade: AtomicU64::new(pack_fade(1.0, FADE_BACK)),
        });
        let mut player = Player {
            engine,
            rack: Mutex::new(sender),
            shared: shared.clone(),
            sample_rate: sample_rate as f64,
            issues,
            stop_at: None,
            fade: FADE_BACK,
        };
        player.send();
        let renderer = Renderer {
            rack: Mutex::new(rack),
            shared,
            sample_rate: sample_rate as f64,
            frames: 0,
            volume: None,
            level: 1.0,
            load: 0.0,
        };
        Ok((player, renderer))
    }

    /// Problems in the project that don't keep it from playing: settings that can't be
    /// read, parts whose sound goes nowhere, MIDI nodes (which do nothing here). Worth
    /// logging during development.
    pub fn issues(&self) -> &[NodeIssue] {
        &self.issues
    }

    /// Starts from the top, and the arrangement loops until [`Player::stop`]; with states,
    /// starts in the one last requested or playing (at first, the first one). During a
    /// fade-out, fades back in instead and carries on.
    pub fn play(&mut self) {
        if self.stop_at.take().is_some() {
            self.set_fade(1.0, self.fade);
            return;
        }
        if self.engine.is_playing() {
            return;
        }
        self.set_fade(1.0, FADE_BACK);
        self.engine.play(self.now(), fresh_salt());
        self.update();
    }

    /// Stops, fading out over a time in seconds. With 0, notes are let go at once and ring
    /// out as their instruments and effects do.
    pub fn stop(&mut self, fade: f32) {
        if !self.engine.is_playing() {
            return;
        }
        if fade.is_finite() && fade > 0.0 {
            self.fade = fade;
            self.stop_at = Some(self.now() + fade as f64);
            self.set_fade(0.0, fade);
        } else {
            self.finish();
        }
    }

    /// Whether it is playing (a fade-out counts until it ends).
    pub fn is_playing(&self) -> bool {
        self.engine.is_playing()
    }

    /// Decides the notes coming up and sends them to the renderer. Call it every frame,
    /// playing or not.
    pub fn update(&mut self) {
        let now = self.now();
        if self.stop_at.is_some_and(|t| now >= t) {
            self.finish();
        }
        // MIDI has nowhere to go here.
        self.engine.poll(now);
        self.send();
    }

    /// The volume of everything, from 0 to 1 (a linear gain). Changes are smoothed.
    pub fn set_master_volume(&mut self, volume: f32) {
        if volume.is_finite() {
            let bits = volume.clamp(0.0, 1.0).to_bits();
            self.shared.volume.store(bits, Ordering::Relaxed);
        }
    }

    /// Asks for one of the project's states: the sections of an arrangement in *States*
    /// mode, by name (case doesn't matter). The project says when it takes over (on a bar
    /// line at the soonest) and how. It can be called every frame: asking for the state
    /// that is playing only drops an earlier request. Before [`Player::play`], it is where
    /// the music starts. Returns whether the project has a state by that name.
    pub fn request_state(&mut self, name: &str) -> bool {
        self.engine.request_state(name)
    }

    /// The state being heard (or, stopped, the one to start in). On the way into one
    /// through a transition, the one it leads to. `None` if the project has no states.
    pub fn state(&self) -> Option<&str> {
        self.engine.state()
    }

    /// The names of the project's states.
    pub fn states(&self) -> Vec<&str> {
        self.engine.states()
    }

    /// Sets a game parameter the project's *Game parameter* nodes follow, from 0 to 1
    /// (clamped). It can be called every frame. Its notes are heard after the lookahead,
    /// and then glide or wait for a bar line as each node says. Returns whether the project
    /// has a parameter by that name (case doesn't matter).
    pub fn set_param(&mut self, name: &str, value: f32) -> bool {
        self.engine.set_param(name, value as f64)
    }

    /// The project's game parameters and their values: until set, those saved with it.
    pub fn params(&self) -> impl Iterator<Item = (&str, f32)> {
        self.engine.params().map(|(name, v)| (name, v as f32))
    }

    /// Picks what the project's random nodes play: the same number gives the same music.
    /// Set it before [`Player::play`]; it holds for that playback. Otherwise each playback
    /// is new, unless the project's randomness is locked.
    pub fn set_salt(&mut self, salt: u32) {
        self.engine.set_salt(salt as u64);
    }

    /// The number behind what the random nodes are playing (see [`Player::set_salt`]).
    pub fn salt(&self) -> u32 {
        self.engine.salt() as u32
    }

    /// How far ahead notes are decided, in seconds (0.25 unless set, and at least 0.05).
    /// It has to cover the audio buffer and the longest gap between updates.
    pub fn set_lookahead(&mut self, seconds: f64) {
        if seconds.is_finite() {
            self.engine.lookahead = seconds.clamp(0.05, 5.0);
        }
    }

    /// The share of one CPU core rendering takes, averaged over about a second (0.01 is
    /// 1%).
    pub fn cpu_load(&self) -> f32 {
        f32::from_bits(self.shared.load.load(Ordering::Relaxed))
    }

    /// The time in seconds of the next audio to be rendered.
    fn now(&self) -> f64 {
        self.shared.frames.load(Ordering::Relaxed) as f64 / self.sample_rate
    }

    fn set_fade(&self, to: f32, seconds: f32) {
        let fade = pack_fade(to, seconds);
        self.shared.fade.store(fade, Ordering::Relaxed);
    }

    /// Ends playback now.
    fn finish(&mut self) {
        self.stop_at = None;
        self.engine.set_now(self.now());
        let state = self.engine.state().map(str::to_string);
        self.engine.stop();
        if let Some(state) = state {
            self.engine.request_state(&state);
        }
        self.send();
    }

    fn send(&mut self) {
        let rack = self.rack.get_mut().unwrap_or_else(|e| e.into_inner());
        for msg in self.engine.take_audio() {
            rack.send(msg);
        }
        rack.poll();
    }
}

impl Renderer {
    /// Fills a buffer with the next samples, as interleaved stereo (left, right, left…),
    /// replacing what is in it. The samples are within ±1.
    pub fn render(&mut self, out: &mut [f32]) {
        let frames = out.len() / 2;
        if frames == 0 {
            out.fill(0.0);
            return;
        }
        let started = Instant::now();
        let start = self.frames as f64 / self.sample_rate;
        self.frames += frames as u64;
        self.shared.frames.store(self.frames, Ordering::Relaxed);
        let (samples, odd) = out.split_at_mut(2 * frames);
        odd.fill(0.0);
        self.rack
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .render(start, samples);
        self.apply_volume(samples);
        self.measure(started.elapsed().as_secs_f32(), frames);
    }

    fn apply_volume(&mut self, samples: &mut [f32]) {
        let target = f32::from_bits(self.shared.volume.load(Ordering::Relaxed));
        let mut volume = self.volume.unwrap_or(target);
        let follow = 1.0 - (-1.0 / (VOLUME_TIME * self.sample_rate as f32)).exp();
        let (to, seconds) = unpack_fade(self.shared.fade.load(Ordering::Relaxed));
        let step = 1.0 / (seconds * self.sample_rate as f32);
        for frame in samples.as_chunks_mut::<2>().0 {
            volume += (target - volume) * follow;
            self.level += (to - self.level).clamp(-step, step);
            // Squared, so a fade sounds even rather than dropping away at the end.
            let gain = volume * self.level * self.level;
            frame[0] *= gain;
            frame[1] *= gain;
        }
        // Close enough: end exactly there.
        if (target - volume).abs() < 1e-5 {
            volume = target;
        }
        self.volume = Some(volume);
    }

    fn measure(&mut self, spent: f32, frames: usize) {
        let length = frames as f32 / self.sample_rate as f32;
        self.load += (spent / length - self.load) * length.min(1.0);
        self.shared
            .load
            .store(self.load.to_bits(), Ordering::Relaxed);
    }
}

/// A salt that differs every time, from the standard library's only source of randomness.
fn fresh_salt() -> u64 {
    RandomState::new().build_hasher().finish()
}

/// Whether a node plays notes as sound.
fn is_instrument(kind: &str) -> bool {
    spec_for(kind).is_some_and(|s| {
        s.inputs.iter().any(|p| p.ty == PortType::Notes)
            && s.outputs.iter().any(|p| p.ty == PortType::Audio)
    })
}

/// Nodes whose output is lost here: MIDI, and instruments that reach no Audio out.
fn unheard(project: &Project) -> Vec<NodeIssue> {
    let doc = &project.graph;
    let message = |kind: &str, id: &str| match kind {
        "midi_out" | "midi_cc" => Some("sends MIDI, which goes nowhere here"),
        "midi_in" | "midi_in_cc" => Some("reads live MIDI, which there is none of here"),
        _ if is_instrument(kind) && !inspect::reaches_output(doc, id) => {
            Some("its sound never reaches an Audio out")
        }
        _ => None,
    };
    doc.nodes
        .iter()
        .filter_map(|n| {
            Some(NodeIssue {
                node: n.id.clone(),
                message: message(&n.kind, &n.id)?.into(),
            })
        })
        .collect()
}
