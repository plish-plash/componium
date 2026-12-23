//! The rack: a graph of instruments and effects that renders stereo audio, driven by
//! timed note events.
//!
//! The rack is rebuilt from a [`RackDesc`] whenever the patch changes; modules whose id
//! and kind are unchanged keep their state (sounding voices, delay and reverb tails).
//!
//! On an audio thread, make the rack with [`channel`](crate::channel::channel): building
//! modules and freeing memory then happen on the sender's thread. [`Rack::handle`] does
//! both on the spot, for offline rendering.

use std::collections::VecDeque;
use std::mem::{discriminant, Discriminant};
use std::time::{Duration, Instant};

use crate::channel::{Link, Ready, Used};
use crate::drums::{DrumKit, DrumParams};
use crate::fx::{
    self, ChannelParams, Chorus, ChorusParams, Delay, DelayParams, DriveParams, FilterFx,
    FilterParams, Reverb, ReverbParams, MIXER_CHANNELS,
};
use crate::mallet::{MalletParams, MalletSynth};
use crate::master::{Compressor, CompressorParams, Eq, EqParams, Limiter, LimiterParams};
use crate::membrane::{MembraneParams, MembraneSynth};
use crate::string::{StringParams, StringSynth};
use crate::synth::{MonoParams, MonoSynth, PolySynth, SynthParams};
use crate::wind::{WindParams, WindSynth};
use crate::NoteEvent;

/// Largest number of frames processed between event checks (1.3 ms at 48 kHz).
pub const BLOCK: usize = 64;

/// A note event for one module, at a time in seconds on the shared clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimedEvent {
    pub at: f64,
    pub module: u64,
    pub event: NoteEvent,
}

/// New settings for one module, at a time in seconds on the shared clock (automation).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimedSet {
    pub at: f64,
    pub module: u64,
    pub kind: ModuleKind,
}

/// What a module is and its settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ModuleKind {
    Poly(SynthParams),
    Mono(SynthParams, MonoParams),
    Drums(DrumParams),
    String(StringParams),
    Mallet(MalletParams),
    Wind(WindParams),
    Membrane(MembraneParams),
    /// Outputs the mix, then the send bus.
    Mixer([ChannelParams; MIXER_CHANNELS]),
    Filter(FilterParams),
    Delay(DelayParams),
    Reverb(ReverbParams),
    Chorus(ChorusParams),
    Drive(DriveParams),
    Eq(EqParams),
    Compressor(CompressorParams),
    Limiter(LimiterParams),
    /// Sends its input to the speakers, with a linear gain.
    Output {
        level: f32,
    },
}

impl ModuleKind {
    pub fn is_instrument(&self) -> bool {
        matches!(
            self,
            ModuleKind::Poly(_)
                | ModuleKind::Mono(..)
                | ModuleKind::Drums(_)
                | ModuleKind::String(_)
                | ModuleKind::Mallet(_)
                | ModuleKind::Wind(_)
                | ModuleKind::Membrane(_)
        )
    }

    /// How many stereo outputs the module has.
    pub fn outputs(&self) -> usize {
        match self {
            ModuleKind::Mixer(_) => 2,
            _ => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModuleDesc {
    /// Stable id (a hash of the node id), so events and state follow the node across edits.
    pub id: u64,
    pub kind: ModuleKind,
    /// What feeds each audio input: a module id and which of its outputs.
    pub inputs: Vec<Option<(u64, usize)>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RackDesc {
    pub modules: Vec<ModuleDesc>,
}

/// Messages from the scheduler to the audio thread.
#[derive(Clone, Debug, PartialEq)]
pub enum AudioMsg {
    /// Switch to this rack at a time in seconds on the shared clock (or right away, if it
    /// has passed), ahead of settings and notes due then. Replaces any rack queued for
    /// that time or later.
    Rack {
        at: f64,
        desc: RackDesc,
    },
    /// Change the tempo synced effects follow, timed as [`AudioMsg::Rack`] is.
    Tempo {
        at: f64,
        bpm: f64,
    },
    Events(Vec<TimedEvent>),
    /// Drop queued events, release every voice, and make queued rack and tempo changes now.
    Stop,
    /// Drop queued events for these modules and release their voices.
    Silence(Vec<u64>),
    /// Settings changes to apply at their times, in time order (automation). A module
    /// whose kind no longer matches ignores them.
    Set(Vec<TimedSet>),
}

enum Proc {
    Poly(Box<PolySynth>),
    Mono(Box<MonoSynth>),
    Drums(Box<DrumKit>),
    String(Box<StringSynth>),
    Mallet(Box<MalletSynth>),
    Wind(Box<WindSynth>),
    Membrane(Box<MembraneSynth>),
    Mixer([ChannelParams; MIXER_CHANNELS]),
    Filter(Box<FilterFx>),
    Delay(Box<Delay>),
    Reverb(Box<Reverb>),
    Chorus(Box<Chorus>),
    Drive(DriveParams),
    Eq(Box<Eq>),
    Compressor(Box<Compressor>),
    Limiter(Box<Limiter>),
    Output(f32),
    /// To be taken from the rack this one replaces.
    Missing,
}

impl Proc {
    fn new(kind: &ModuleKind, sr: f32) -> Proc {
        match kind {
            ModuleKind::Poly(p) => Proc::Poly(Box::new(PolySynth::new(*p, sr))),
            ModuleKind::Mono(p, m) => Proc::Mono(Box::new(MonoSynth::new(*p, *m, sr))),
            ModuleKind::Drums(p) => Proc::Drums(Box::new(DrumKit::new(*p, sr))),
            ModuleKind::String(p) => Proc::String(Box::new(StringSynth::new(*p, sr))),
            ModuleKind::Mallet(p) => Proc::Mallet(Box::new(MalletSynth::new(*p, sr))),
            ModuleKind::Wind(p) => Proc::Wind(Box::new(WindSynth::new(*p, sr))),
            ModuleKind::Membrane(p) => Proc::Membrane(Box::new(MembraneSynth::new(*p, sr))),
            ModuleKind::Mixer(c) => Proc::Mixer(*c),
            ModuleKind::Filter(p) => Proc::Filter(Box::new(FilterFx::new(*p, sr))),
            ModuleKind::Delay(p) => Proc::Delay(Box::new(Delay::new(*p, sr))),
            ModuleKind::Reverb(p) => Proc::Reverb(Box::new(Reverb::new(*p, sr))),
            ModuleKind::Chorus(p) => Proc::Chorus(Box::new(Chorus::new(*p, sr))),
            ModuleKind::Drive(p) => Proc::Drive(*p),
            ModuleKind::Eq(p) => Proc::Eq(Box::new(Eq::new(*p, sr))),
            ModuleKind::Compressor(p) => Proc::Compressor(Box::new(Compressor::new(*p, sr))),
            ModuleKind::Limiter(p) => Proc::Limiter(Box::new(Limiter::new(*p, sr))),
            ModuleKind::Output { level } => Proc::Output(*level),
        }
    }

    fn update(&mut self, kind: &ModuleKind) {
        match (self, kind) {
            (Proc::Poly(s), ModuleKind::Poly(p)) => s.set_params(*p),
            (Proc::Mono(s), ModuleKind::Mono(p, m)) => s.set_params(*p, *m),
            (Proc::Drums(s), ModuleKind::Drums(p)) => s.set_params(*p),
            (Proc::String(s), ModuleKind::String(p)) => s.set_params(*p),
            (Proc::Mallet(s), ModuleKind::Mallet(p)) => s.set_params(*p),
            (Proc::Wind(s), ModuleKind::Wind(p)) => s.set_params(*p),
            (Proc::Membrane(s), ModuleKind::Membrane(p)) => s.set_params(*p),
            (Proc::Mixer(c), ModuleKind::Mixer(n)) => *c = *n,
            (Proc::Filter(f), ModuleKind::Filter(p)) => f.set_params(*p),
            (Proc::Delay(d), ModuleKind::Delay(p)) => d.set_params(*p),
            (Proc::Reverb(r), ModuleKind::Reverb(p)) => r.set_params(*p),
            (Proc::Chorus(c), ModuleKind::Chorus(p)) => c.set_params(*p),
            (Proc::Drive(d), ModuleKind::Drive(p)) => *d = *p,
            (Proc::Eq(e), ModuleKind::Eq(p)) => e.set_params(*p),
            (Proc::Compressor(c), ModuleKind::Compressor(p)) => c.set_params(*p),
            (Proc::Limiter(l), ModuleKind::Limiter(p)) => l.set_params(*p),
            (Proc::Output(l), ModuleKind::Output { level }) => *l = *level,
            _ => {}
        }
    }

    fn note(&mut self, e: &NoteEvent) {
        match self {
            Proc::Poly(s) => s.note(e),
            Proc::Mono(s) => s.note(e),
            Proc::Drums(s) => s.note(e),
            Proc::String(s) => s.note(e),
            Proc::Mallet(s) => s.note(e),
            Proc::Wind(s) => s.note(e),
            Proc::Membrane(s) => s.note(e),
            _ => {}
        }
    }

    fn release_all(&mut self) {
        match self {
            Proc::Poly(s) => s.release_all(),
            Proc::Mono(s) => s.release_all(),
            Proc::Drums(s) => s.release_all(),
            Proc::String(s) => s.release_all(),
            Proc::Mallet(s) => s.release_all(),
            Proc::Wind(s) => s.release_all(),
            Proc::Membrane(s) => s.release_all(),
            _ => {}
        }
    }
}

/// What makes a module the same one in two racks: its id and what it is.
pub(crate) type ModuleKey = (u64, Discriminant<ModuleKind>);

/// The keys of a rack's modules.
pub(crate) fn module_keys(desc: &RackDesc) -> Vec<ModuleKey> {
    desc.modules
        .iter()
        .map(|m| (m.id, discriminant(&m.kind)))
        .collect()
}

struct Slot {
    id: u64,
    /// The settings the rack was made with (automation may have changed them since).
    kind: ModuleKind,
    proc: Proc,
    /// What feeds each input: a slot index and which of its outputs.
    inputs: Vec<Option<(usize, usize)>>,
}

impl Slot {
    fn key(&self) -> ModuleKey {
        (self.id, discriminant(&self.kind))
    }
}

#[derive(Clone)]
struct Stereo {
    l: Vec<f32>,
    r: Vec<f32>,
}

impl Stereo {
    fn new() -> Self {
        Stereo {
            l: vec![0.0; BLOCK],
            r: vec![0.0; BLOCK],
        }
    }
}

/// The modules of a rack, wired up with their buffers.
#[derive(Default)]
pub(crate) struct Modules {
    /// Which rack this is, for the sender that built it.
    pub(crate) serial: u64,
    slots: Vec<Slot>,
    order: Vec<usize>,
    /// Each slot's output buffers.
    bufs: Vec<Vec<Stereo>>,
}

/// How many notes and settings can be queued before the queues have to grow.
const QUEUE: usize = 1024;

pub struct Rack {
    sr: f32,
    bpm: f64,
    live: Modules,
    queue: VecDeque<TimedEvent>,
    sets: VecDeque<TimedSet>,
    /// Rack and tempo changes to come, by time.
    racks: VecDeque<(f64, Box<Modules>)>,
    tempos: VecDeque<(f64, f64)>,
    scratch: Vec<f32>,
    /// Time spent in each module by id, while profiling.
    profile: Option<Vec<(u64, Duration)>>,
    /// Where messages come from and used memory goes back to, on an audio thread.
    link: Option<Link>,
}

impl Modules {
    /// Builds a rack. Modules that `carries_on` says are in the one it replaces are left
    /// missing, to be taken from there.
    pub(crate) fn build(
        desc: &RackDesc,
        sr: f32,
        carries_on: impl Fn(ModuleKey) -> bool,
    ) -> Modules {
        let slots: Vec<Slot> = desc
            .modules
            .iter()
            .map(|m| Slot {
                id: m.id,
                kind: m.kind,
                proc: if carries_on((m.id, discriminant(&m.kind))) {
                    Proc::Missing
                } else {
                    Proc::new(&m.kind, sr)
                },
                inputs: m
                    .inputs
                    .iter()
                    .map(|i| {
                        let (id, out) = (*i)?;
                        let src = desc.modules.iter().position(|o| o.id == id)?;
                        (out < desc.modules[src].kind.outputs()).then_some((src, out))
                    })
                    .collect(),
            })
            .collect();
        // Topological order; modules in a feedback loop are left out.
        let n = slots.len();
        let mut indegree: Vec<usize> = slots
            .iter()
            .map(|s| s.inputs.iter().flatten().count())
            .collect();
        let mut order = Vec::with_capacity(n);
        let mut ready: Vec<usize> = (0..n).filter(|&i| indegree[i] == 0).collect();
        while let Some(i) = ready.pop() {
            order.push(i);
            for (j, s) in slots.iter().enumerate() {
                for &(src, _) in s.inputs.iter().flatten() {
                    if src == i {
                        indegree[j] -= 1;
                        if indegree[j] == 0 {
                            ready.push(j);
                        }
                    }
                }
            }
        }
        let bufs = desc
            .modules
            .iter()
            .map(|m| vec![Stereo::new(); m.kind.outputs()])
            .collect();
        Modules {
            serial: 0,
            slots,
            order,
            bufs,
        }
    }

    /// Takes the modules it shares with `old`, which keep their state and get the new
    /// settings. `old` is left with any built to stand in for them.
    fn take_over(&mut self, old: &mut Modules) {
        for slot in &mut self.slots {
            let key = slot.key();
            if let Some(s) = old
                .slots
                .iter_mut()
                .find(|s| s.key() == key && !matches!(s.proc, Proc::Missing))
            {
                std::mem::swap(&mut slot.proc, &mut s.proc);
                slot.proc.update(&slot.kind);
            }
        }
    }

    /// How many modules are still to be taken from the rack it replaces.
    #[cfg(test)]
    pub(crate) fn missing(&self) -> usize {
        let missing = |s: &&Slot| matches!(s.proc, Proc::Missing);
        self.slots.iter().filter(missing).count()
    }
}

impl Rack {
    /// A rack fed with [`Rack::handle`].
    pub fn new(sample_rate: f32) -> Rack {
        Rack {
            sr: sample_rate,
            bpm: 120.0,
            live: Modules::default(),
            queue: VecDeque::with_capacity(QUEUE),
            sets: VecDeque::with_capacity(QUEUE),
            racks: VecDeque::with_capacity(64),
            tempos: VecDeque::with_capacity(64),
            scratch: vec![0.0; BLOCK],
            profile: None,
            link: None,
        }
    }

    /// A rack fed through a channel.
    pub(crate) fn linked(sample_rate: f32, link: Link) -> Rack {
        Rack {
            link: Some(link),
            ..Rack::new(sample_rate)
        }
    }

    pub fn sample_rate(&self) -> f32 {
        self.sr
    }

    pub fn module_count(&self) -> usize {
        self.live.slots.len()
    }

    pub fn queued_events(&self) -> usize {
        self.queue.len()
    }

    /// Starts (or stops) timing each module's processing, for finding what costs CPU.
    pub fn set_profiling(&mut self, on: bool) {
        self.profile = on.then(Vec::new);
    }

    /// Time spent in each module since profiling started, by module id.
    pub fn profile(&self) -> &[(u64, Duration)] {
        self.profile.as_deref().unwrap_or(&[])
    }

    fn record(&mut self, slot: usize, started: Option<Instant>) {
        let (Some(started), Some(profile)) = (started, self.profile.as_mut()) else {
            return;
        };
        let id = self.live.slots[slot].id;
        let spent = started.elapsed();
        match profile.iter_mut().find(|(m, _)| *m == id) {
            Some((_, total)) => *total += spent,
            None => profile.push((id, spent)),
        }
    }

    /// Applies a message, building any new modules here and now. For a rack made with
    /// [`Rack::new`]; one made with a channel gets its messages from the sender.
    pub fn handle(&mut self, msg: AudioMsg) {
        debug_assert!(self.link.is_none(), "this rack is fed by its sender");
        self.receive(match msg {
            AudioMsg::Rack { at, desc } => Ready::Rack {
                at,
                modules: Box::new(Modules::build(&desc, self.sr, |_| false)),
            },
            AudioMsg::Tempo { at, bpm } => Ready::Tempo { at, bpm },
            AudioMsg::Events(events) => Ready::Events(events),
            AudioMsg::Stop => Ready::Stop,
            AudioMsg::Silence(ids) => Ready::Silence(ids),
            AudioMsg::Set(sets) => Ready::Set(sets),
        });
    }

    /// Applies a message. From here on nothing allocates (unless a queue outgrows its
    /// room) and used memory goes to [`Rack::discard`].
    fn receive(&mut self, msg: Ready) {
        match msg {
            Ready::Rack { at, modules } => {
                while self.racks.back().is_some_and(|r| r.0 >= at) {
                    let (_, replaced) = self.racks.pop_back().expect("peeked");
                    self.discard(Used::Rack(replaced));
                }
                self.racks.push_back((at, modules));
            }
            Ready::Tempo { at, bpm } => {
                while self.tempos.back().is_some_and(|t| t.0 >= at) {
                    self.tempos.pop_back();
                }
                self.tempos.push_back((at, bpm.clamp(20.0, 400.0)));
            }
            Ready::Events(events) => {
                for e in &events {
                    insert_by_time(&mut self.queue, *e, |e| e.at);
                }
                self.discard(Used::Events(events));
            }
            Ready::Set(sets) => {
                for s in &sets {
                    insert_by_time(&mut self.sets, *s, |s| s.at);
                }
                self.discard(Used::Set(sets));
            }
            Ready::Stop => {
                self.queue.clear();
                self.sets.clear();
                self.apply_changes(f64::INFINITY);
                for s in self.live.slots.iter_mut() {
                    s.proc.release_all();
                }
            }
            Ready::Silence(ids) => {
                self.queue.retain(|e| !ids.contains(&e.module));
                for s in self.live.slots.iter_mut().filter(|s| ids.contains(&s.id)) {
                    s.proc.release_all();
                }
                self.discard(Used::Silence(ids));
            }
        }
    }

    /// Sends memory back to be freed by the sender, or without one, frees it here.
    fn discard(&mut self, used: Used) {
        if let Some(link) = &self.link {
            // The sender leaves room for everything it sends to come back, so this fails
            // only once the sender is gone.
            let _ = link.used.try_send(used);
        }
    }

    /// Makes the rack and tempo changes due before `end`.
    fn apply_changes(&mut self, end: f64) {
        while self.tempos.front().is_some_and(|t| t.0 < end) {
            (_, self.bpm) = self.tempos.pop_front().expect("peeked");
        }
        while self.racks.front().is_some_and(|r| r.0 < end) {
            let (_, mut next) = self.racks.pop_front().expect("peeked");
            next.take_over(&mut self.live);
            std::mem::swap(&mut self.live, &mut *next);
            self.discard(Used::Rack(next));
        }
    }

    /// Modules that should have carried on from an earlier rack but weren't there.
    #[cfg(test)]
    pub(crate) fn missing_modules(&self) -> usize {
        self.live.missing()
    }

    /// Renders interleaved stereo starting at `start` seconds on the shared clock.
    /// Changes and events due before the end of each 64-frame block are applied at its start.
    pub fn render(&mut self, start: f64, out: &mut [f32]) {
        while let Some(msg) = self.link.as_ref().and_then(|l| l.messages.try_recv().ok()) {
            self.receive(msg);
        }
        let frames = out.len() / 2;
        let mut pos = 0;
        while pos < frames {
            let n = BLOCK.min(frames - pos);
            let block_end = start + (pos + n) as f64 / self.sr as f64;
            self.apply_changes(block_end);
            while self.sets.front().is_some_and(|s| s.at < block_end) {
                let s = self.sets.pop_front().expect("peeked");
                let d = discriminant(&s.kind);
                if let Some(slot) = self
                    .live
                    .slots
                    .iter_mut()
                    .find(|x| x.key() == (s.module, d))
                {
                    slot.proc.update(&s.kind);
                }
            }
            while self.queue.front().is_some_and(|e| e.at < block_end) {
                let e = self.queue.pop_front().expect("peeked");
                if let Some(slot) = self.live.slots.iter_mut().find(|s| s.id == e.module) {
                    slot.proc.note(&e.event);
                }
            }
            self.process_block(n);
            let mut l = [0.0f32; BLOCK];
            let mut r = [0.0f32; BLOCK];
            for (i, slot) in self.live.slots.iter().enumerate() {
                if matches!(slot.proc, Proc::Output(_)) && self.live.order.contains(&i) {
                    for k in 0..n {
                        l[k] += self.live.bufs[i][0].l[k];
                        r[k] += self.live.bufs[i][0].r[k];
                    }
                }
            }
            for k in 0..n {
                // Gentle saturation keeps overs from clipping hard.
                out[2 * (pos + k)] = soft_clip(l[k]);
                out[2 * (pos + k) + 1] = soft_clip(r[k]);
            }
            pos += n;
        }
    }

    fn process_block(&mut self, n: usize) {
        for oi in 0..self.live.order.len() {
            let i = self.live.order[oi];
            let started = self.profile.is_some().then(Instant::now);
            let mut bufs = std::mem::take(&mut self.live.bufs[i]);
            let slot = &mut self.live.slots[i];
            let input = |(src, out): (usize, usize)| &self.live.bufs[src][out];
            if let Proc::Mixer(channels) = &slot.proc {
                let (main, rest) = bufs.split_at_mut(1);
                let (main, send) = (&mut main[0], &mut rest[0]);
                for b in [&mut *main, &mut *send] {
                    b.l[..n].fill(0.0);
                    b.r[..n].fill(0.0);
                }
                for (k, src) in slot.inputs.iter().enumerate().take(MIXER_CHANNELS) {
                    let Some(src) = *src else { continue };
                    let b = input(src);
                    let ch = channels[k];
                    let (ml, mr) = (&mut main.l[..n], &mut main.r[..n]);
                    fx::mix_into(ml, mr, &b.l[..n], &b.r[..n], ch);
                    if ch.send > 0.0 {
                        let to_send = ChannelParams {
                            level: ch.level * ch.send,
                            ..ch
                        };
                        let (sl, sr) = (&mut send.l[..n], &mut send.r[..n]);
                        fx::mix_into(sl, sr, &b.l[..n], &b.r[..n], to_send);
                    }
                }
                self.live.bufs[i] = bufs;
                self.record(i, started);
                continue;
            }
            let buf = &mut bufs[0];
            let (l, r) = (&mut buf.l[..n], &mut buf.r[..n]);
            match &mut slot.proc {
                Proc::Poly(s) => {
                    s.render(&mut self.scratch[..n]);
                    l.copy_from_slice(&self.scratch[..n]);
                    r.copy_from_slice(&self.scratch[..n]);
                }
                Proc::Mono(s) => {
                    s.render(&mut self.scratch[..n]);
                    l.copy_from_slice(&self.scratch[..n]);
                    r.copy_from_slice(&self.scratch[..n]);
                }
                Proc::Drums(s) => s.render(l, r),
                Proc::String(s) => {
                    s.render(&mut self.scratch[..n]);
                    l.copy_from_slice(&self.scratch[..n]);
                    r.copy_from_slice(&self.scratch[..n]);
                }
                Proc::Mallet(s) => {
                    s.render(&mut self.scratch[..n]);
                    l.copy_from_slice(&self.scratch[..n]);
                    r.copy_from_slice(&self.scratch[..n]);
                }
                Proc::Wind(s) => {
                    s.render(&mut self.scratch[..n]);
                    l.copy_from_slice(&self.scratch[..n]);
                    r.copy_from_slice(&self.scratch[..n]);
                }
                Proc::Membrane(s) => {
                    s.render(&mut self.scratch[..n]);
                    l.copy_from_slice(&self.scratch[..n]);
                    r.copy_from_slice(&self.scratch[..n]);
                }
                other => {
                    l.fill(0.0);
                    r.fill(0.0);
                    for &src in slot.inputs.iter().flatten() {
                        let b = input(src);
                        for k in 0..n {
                            l[k] += b.l[k];
                            r[k] += b.r[k];
                        }
                    }
                    match other {
                        Proc::Filter(f) => f.process(l, r),
                        Proc::Delay(d) => d.process(l, r, self.bpm),
                        Proc::Reverb(rv) => rv.process(l, r),
                        Proc::Chorus(c) => c.process(l, r),
                        Proc::Drive(p) => fx::drive(l, r, *p),
                        Proc::Eq(e) => e.process(l, r),
                        Proc::Compressor(c) => c.process(l, r),
                        Proc::Limiter(lim) => lim.process(l, r),
                        Proc::Output(level) => {
                            for x in l.iter_mut().chain(r.iter_mut()) {
                                *x *= *level;
                            }
                        }
                        _ => {}
                    }
                }
            }
            self.live.bufs[i] = bufs;
            self.record(i, started);
        }
    }
}

/// Queues an item after those due at the same time or before.
fn insert_by_time<T>(queue: &mut VecDeque<T>, item: T, at: impl Fn(&T) -> f64) {
    let time = at(&item);
    let i = queue.partition_point(|x| at(x) <= time);
    queue.insert(i, item);
}

#[inline]
fn soft_clip(x: f32) -> f32 {
    // Linear up to 0.8, then smoothly into ±1.
    let a = x.abs();
    if a <= 0.8 {
        x
    } else {
        x.signum() * (0.8 + 0.2 * ((a - 0.8) / 0.2).tanh())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn desc() -> RackDesc {
        RackDesc {
            modules: vec![
                ModuleDesc {
                    id: 1,
                    kind: ModuleKind::Poly(SynthParams::default()),
                    inputs: vec![],
                },
                ModuleDesc {
                    id: 2,
                    kind: ModuleKind::Reverb(ReverbParams::default()),
                    inputs: vec![Some((1, 0))],
                },
                ModuleDesc {
                    id: 3,
                    kind: ModuleKind::Output { level: 1.0 },
                    inputs: vec![Some((2, 0))],
                },
            ],
        }
    }

    fn now(desc: RackDesc) -> AudioMsg {
        AudioMsg::Rack { at: 0.0, desc }
    }

    fn on(at: f64, id: u64) -> TimedEvent {
        TimedEvent {
            at,
            module: 1,
            event: NoteEvent::On {
                id,
                freq: 220.0,
                key: 57,
                velocity: 110,
                shape: crate::PitchShape::FLAT,
            },
        }
    }

    fn first_sound(buf: &[f32]) -> Option<usize> {
        buf.chunks(2).position(|f| f[0].abs() > 1e-4)
    }

    #[test]
    fn events_land_within_a_block() {
        let mut rack = Rack::new(SR);
        rack.handle(now(desc()));
        rack.handle(AudioMsg::Events(vec![on(0.1, 1)]));
        let mut out = vec![0.0; 2 * 9600];
        rack.render(0.0, &mut out);
        let at = first_sound(&out).expect("sound");
        assert!((at as i64 - 4800).abs() <= BLOCK as i64, "{at}");
        assert!(out.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
    }

    #[test]
    fn state_survives_param_edits_but_not_kind_changes() {
        let mut rack = Rack::new(SR);
        rack.handle(now(desc()));
        rack.handle(AudioMsg::Events(vec![on(0.0, 1)]));
        let mut out = vec![0.0; 2 * 4800];
        rack.render(0.0, &mut out);
        // Change the synth's cutoff: the note keeps sounding.
        let mut d = desc();
        d.modules[0].kind = ModuleKind::Poly(SynthParams {
            cutoff: 600.0,
            ..SynthParams::default()
        });
        rack.handle(now(d.clone()));
        rack.render(0.1, &mut out);
        assert!(out.iter().any(|x| x.abs() > 1e-3));
        // Replace it with a mono synth: a fresh instrument, so (after the reverb tail) silence.
        d.modules[0].kind = ModuleKind::Mono(SynthParams::default(), MonoParams::default());
        d.modules[1].kind = ModuleKind::Filter(FilterParams::default());
        rack.handle(now(d));
        rack.render(0.2, &mut out);
        assert!(out[2 * 2000..].iter().all(|x| x.abs() < 1e-3));
    }

    #[test]
    fn stop_clears_queue_and_releases() {
        let mut rack = Rack::new(SR);
        rack.handle(now(desc()));
        rack.handle(AudioMsg::Events(vec![on(0.0, 1), on(5.0, 2)]));
        let mut out = vec![0.0; 2 * 4800];
        rack.render(0.0, &mut out);
        rack.handle(AudioMsg::Stop);
        assert_eq!(rack.queued_events(), 0);
    }

    #[test]
    fn timed_sets_change_settings_on_time() {
        let mut rack = Rack::new(SR);
        rack.handle(now(desc()));
        let quiet = |at| TimedSet {
            at,
            module: 3,
            kind: ModuleKind::Output { level: 0.0 },
        };
        rack.handle(AudioMsg::Events(vec![on(0.0, 1)]));
        rack.handle(AudioMsg::Set(vec![quiet(0.1)]));
        let mut out = vec![0.0; 2 * 9600];
        rack.render(0.0, &mut out);
        // Sound before 0.1 s, silence after.
        assert!(out[..2 * 4000].iter().any(|x| x.abs() > 1e-3));
        assert!(out[2 * 4900..].iter().all(|x| *x == 0.0));
        // A set for a module of another kind is ignored; Stop drops pending sets.
        rack.handle(AudioMsg::Set(vec![
            TimedSet {
                at: 1.0,
                module: 1,
                kind: ModuleKind::Output { level: 1.0 },
            },
            quiet(5.0),
        ]));
        rack.handle(AudioMsg::Stop);
        assert!(rack.sets.is_empty());
    }

    #[test]
    fn racks_and_tempos_change_on_time() {
        let level = |at, level| {
            let mut desc = desc();
            desc.modules[2].kind = ModuleKind::Output { level };
            AudioMsg::Rack { at, desc }
        };
        let mut rack = Rack::new(SR);
        rack.handle(level(0.0, 1.0));
        rack.handle(AudioMsg::Events(vec![on(0.0, 1)]));
        // The second rack replaces the first, which was to come later.
        rack.handle(level(0.15, 0.5));
        rack.handle(level(0.1, 0.0));
        rack.handle(AudioMsg::Tempo { at: 0.1, bpm: 90.0 });
        let mut out = vec![0.0; 2 * 9600];
        rack.render(0.0, &mut out[..2 * 4096]);
        assert_eq!(rack.bpm, 120.0);
        rack.render(4096.0 / SR as f64, &mut out[2 * 4096..]);
        assert_eq!(rack.bpm, 90.0);
        assert!(out[2 * 4600..2 * 4730].iter().any(|x| x.abs() > 1e-3));
        assert!(out[2 * 4900..].iter().all(|x| *x == 0.0));
        // Stop makes the changes still to come.
        rack.handle(level(9.0, 1.0));
        rack.handle(AudioMsg::Tempo { at: 9.0, bpm: 60.0 });
        rack.handle(AudioMsg::Stop);
        assert!(rack.racks.is_empty() && rack.bpm == 60.0);
    }

    #[test]
    fn silence_drops_only_its_modules() {
        let mut rack = Rack::new(SR);
        rack.handle(now(desc()));
        let mut other = on(5.0, 3);
        other.module = 9;
        rack.handle(AudioMsg::Events(vec![on(4.0, 1), other, on(6.0, 2)]));
        rack.handle(AudioMsg::Silence(vec![1]));
        assert_eq!(rack.queued_events(), 1);
    }

    #[test]
    fn mixer_levels_and_unsorted_events() {
        let d = RackDesc {
            modules: vec![
                ModuleDesc {
                    id: 1,
                    kind: ModuleKind::Drums(DrumParams::default()),
                    inputs: vec![],
                },
                ModuleDesc {
                    id: 2,
                    kind: ModuleKind::Mixer(
                        [ChannelParams {
                            level: 0.0,
                            pan: 0.0,
                            send: 1.0,
                        }; MIXER_CHANNELS],
                    ),
                    inputs: vec![Some((1, 0)), None, None, None],
                },
                ModuleDesc {
                    id: 3,
                    kind: ModuleKind::Output { level: 1.0 },
                    inputs: vec![Some((2, 0))],
                },
            ],
        };
        let mut rack = Rack::new(SR);
        rack.handle(now(d));
        let kick = |at| TimedEvent {
            at,
            module: 1,
            event: NoteEvent::On {
                id: 0,
                freq: 0.0,
                key: 36,
                velocity: 127,
                shape: crate::PitchShape::FLAT,
            },
        };
        rack.handle(AudioMsg::Events(vec![kick(0.05)]));
        rack.handle(AudioMsg::Events(vec![kick(0.01)]));
        let mut out = vec![0.0; 2 * 4800];
        rack.render(0.0, &mut out);
        assert!(
            out.iter().all(|x| *x == 0.0),
            "a muted mixer channel passes nothing"
        );
    }

    /// Drums into a mixer whose channel A has `level` and `send`; the mix goes to one
    /// output and the send to another, through a fully wet reverb when `verb` is set.
    fn send_rack(level: f32, send: f32, verb: bool) -> Rack {
        let ch = ChannelParams {
            level,
            pan: 0.0,
            send,
        };
        let mut modules = vec![
            ModuleDesc {
                id: 1,
                kind: ModuleKind::Drums(DrumParams::default()),
                inputs: vec![],
            },
            ModuleDesc {
                id: 2,
                kind: ModuleKind::Mixer([ch; MIXER_CHANNELS]),
                inputs: vec![Some((1, 0))],
            },
            ModuleDesc {
                id: 3,
                kind: ModuleKind::Output { level: 1.0 },
                inputs: vec![Some((2, 0))],
            },
            ModuleDesc {
                id: 5,
                kind: ModuleKind::Output { level: 1.0 },
                inputs: vec![Some((if verb { 4 } else { 2 }, if verb { 0 } else { 1 }))],
            },
        ];
        if verb {
            modules.push(ModuleDesc {
                id: 4,
                kind: ModuleKind::Reverb(ReverbParams {
                    mix: 1.0,
                    ..Default::default()
                }),
                inputs: vec![Some((2, 1))],
            });
        }
        let mut rack = Rack::new(SR);
        rack.handle(now(RackDesc { modules }));
        rack.handle(AudioMsg::Events(vec![TimedEvent {
            at: 0.0,
            module: 1,
            event: NoteEvent::On {
                id: 0,
                freq: 0.0,
                key: 38,
                velocity: 100,
                shape: crate::PitchShape::FLAT,
            },
        }]));
        rack
    }

    fn energy(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum()
    }

    #[test]
    fn mixer_send_is_post_fader() {
        // Level 1, send 0: the send output is silent, so only the mix sounds.
        let mut out = vec![0.0; 2 * 4800];
        send_rack(0.5, 0.0, false).render(0.0, &mut out);
        let dry = energy(&out);
        assert!(dry > 0.0);
        // Send 1: the send output carries the same signal again, doubling the amplitude.
        let mut out = vec![0.0; 2 * 4800];
        send_rack(0.5, 1.0, false).render(0.0, &mut out);
        let both = energy(&out);
        assert!((both / dry - 4.0).abs() < 0.2, "{}", both / dry);
        // Post-fader: with the channel muted, nothing reaches the send either.
        let mut out = vec![0.0; 2 * 4800];
        send_rack(0.0, 1.0, false).render(0.0, &mut out);
        assert!(out.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn send_feeds_a_shared_reverb() {
        let mut out = vec![0.0; 2 * 48_000];
        send_rack(0.5, 0.8, true).render(0.0, &mut out);
        // The snare is over in well under half a second; the reverb return keeps sounding.
        assert!(energy(&out[2 * 30_000..]) > 1e-4);
        let mut out = vec![0.0; 2 * 48_000];
        send_rack(0.5, 0.0, true).render(0.0, &mut out);
        assert!(energy(&out[2 * 30_000..]) < 1e-6);
    }

    /// Every effect's tail fades to exact silence, never through subnormal output. Without
    /// flushing, feedback states decay forever through denormal numbers, which make the
    /// CPU many times slower (the bench example measures it); here the tail would still
    /// not be exactly zero after two minutes.
    #[test]
    fn tails_fade_without_denormals() {
        use crate::master::{CompressorParams, EqParams};
        let sr = 8_000.0;
        let fx = |id, kind, src: u64| ModuleDesc {
            id,
            kind,
            inputs: vec![Some((src, 0))],
        };
        let mut rack = Rack::new(sr);
        rack.handle(now(RackDesc {
            modules: vec![
                ModuleDesc {
                    id: 1,
                    kind: ModuleKind::String(crate::string::StringParams::default()),
                    inputs: vec![],
                },
                fx(2, ModuleKind::Chorus(ChorusParams::default()), 1),
                fx(
                    3,
                    ModuleKind::Delay(DelayParams {
                        feedback: 0.6,
                        ..Default::default()
                    }),
                    2,
                ),
                fx(
                    4,
                    ModuleKind::Reverb(ReverbParams {
                        mix: 1.0,
                        size: 1.0,
                        ..Default::default()
                    }),
                    3,
                ),
                fx(
                    5,
                    ModuleKind::Eq(EqParams {
                        low_gain: 6.0,
                        ..Default::default()
                    }),
                    4,
                ),
                fx(6, ModuleKind::Compressor(CompressorParams::default()), 5),
                fx(7, ModuleKind::Filter(FilterParams::default()), 6),
                fx(8, ModuleKind::Output { level: 1.0 }, 7),
            ],
        }));
        rack.handle(AudioMsg::Events(vec![TimedEvent {
            at: 0.0,
            module: 1,
            event: NoteEvent::On {
                id: 0,
                freq: 220.0,
                key: 57,
                velocity: 127,
                shape: crate::PitchShape::FLAT,
            },
        }]));
        let mut out = vec![0.0; 2 * 8_000];
        let mut sounded = false;
        for second in 0..120 {
            rack.render(second as f64, &mut out);
            sounded |= out.iter().any(|x| x.abs() > 0.01);
            if let Some(x) = out.iter().find(|x| x.is_subnormal()) {
                panic!("subnormal sample {x:e} at {second} s");
            }
        }
        assert!(sounded);
        assert!(out.iter().all(|x| *x == 0.0), "silent by the end");
    }

    #[test]
    fn soft_clip_is_continuous_and_bounded() {
        assert_eq!(soft_clip(0.5), 0.5);
        assert!((soft_clip(0.8) - 0.8).abs() < 1e-6);
        assert!(soft_clip(10.0) <= 1.0 && soft_clip(-10.0) >= -1.0);
    }
}
