//! Feeding a [`Rack`] on the audio thread from another thread, without the audio thread
//! allocating, freeing or waiting.
//!
//! The [`RackSender`] does the slow work before a message leaves: it builds the
//! instruments, effects and buffers of a new rack, which the audio thread only swaps in.
//! Everything the audio thread is done with (replaced modules, emptied event lists) comes
//! back over a second channel, and is freed by the sender's thread. Both channels have a
//! fixed size; what doesn't fit yet waits with the sender.

use std::collections::VecDeque;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};

use crate::rack::{
    module_keys, AudioMsg, ModuleKey, Modules, Rack, RackDesc, TimedEvent, TimedSet,
};

/// How many messages each channel holds.
const CAPACITY: usize = 256;

/// An [`AudioMsg`] made ready for the audio thread.
pub(crate) enum Ready {
    Rack { at: f64, modules: Box<Modules> },
    Tempo { at: f64, bpm: f64 },
    Events(Vec<TimedEvent>),
    Stop,
    Silence(Vec<u64>),
    Set(Vec<TimedSet>),
}

impl Ready {
    /// Whether it owns memory, which comes back as one [`Used`].
    fn returns(&self) -> bool {
        !matches!(self, Ready::Tempo { .. } | Ready::Stop)
    }
}

/// Memory the audio thread is done with, on its way back to be freed.
pub(crate) enum Used {
    Rack(Box<Modules>),
    // Never read: they come back only to be dropped.
    Events(#[allow(dead_code)] Vec<TimedEvent>),
    Silence(#[allow(dead_code)] Vec<u64>),
    Set(#[allow(dead_code)] Vec<TimedSet>),
}

/// The audio thread's ends of the two channels.
pub(crate) struct Link {
    pub(crate) messages: Receiver<Ready>,
    pub(crate) used: SyncSender<Used>,
}

/// A rack the audio thread may have: playing, or queued for its time.
struct Sent {
    serial: u64,
    at: f64,
    modules: Vec<ModuleKey>,
}

/// Sends messages to the [`Rack`] it was made with (see [`channel`]).
pub struct RackSender {
    sample_rate: f32,
    messages: SyncSender<Ready>,
    used: Receiver<Used>,
    /// Messages that didn't fit in the channel yet, in order.
    waiting: VecDeque<Ready>,
    /// Sent messages whose memory hasn't come back. Kept to [`CAPACITY`], so there is
    /// always room for the audio thread to return it.
    out: usize,
    /// The racks sent and not come back yet, oldest first.
    racks: Vec<Sent>,
    next_serial: u64,
}

/// A rack for the audio thread, and the sender that feeds it from another. The rack takes
/// in what was sent at each [`Rack::render`].
pub fn channel(sample_rate: f32) -> (RackSender, Rack) {
    let (messages, messages_out) = sync_channel(CAPACITY);
    let (used_in, used) = sync_channel(CAPACITY);
    let link = Link {
        messages: messages_out,
        used: used_in,
    };
    let sender = RackSender {
        sample_rate,
        messages,
        used,
        waiting: VecDeque::new(),
        out: 0,
        // The empty rack it starts with.
        racks: vec![Sent {
            serial: 0,
            at: f64::NEG_INFINITY,
            modules: Vec::new(),
        }],
        next_serial: 1,
    };
    (sender, Rack::linked(sample_rate, link))
}

impl RackSender {
    /// Sends a message, building the modules of a new rack here. Never blocks. Once the
    /// rack is dropped, messages go nowhere.
    pub fn send(&mut self, msg: AudioMsg) {
        self.collect();
        let ready = match msg {
            AudioMsg::Rack { at, desc } => Ready::Rack {
                at,
                modules: self.build(at, &desc),
            },
            AudioMsg::Tempo { at, bpm } => Ready::Tempo { at, bpm },
            AudioMsg::Events(events) => Ready::Events(events),
            AudioMsg::Stop => {
                // It makes every queued change, so whatever follows comes after them all.
                for r in &mut self.racks {
                    r.at = f64::NEG_INFINITY;
                }
                Ready::Stop
            }
            AudioMsg::Silence(ids) => Ready::Silence(ids),
            AudioMsg::Set(sets) => Ready::Set(sets),
        };
        self.waiting.push_back(ready);
        self.flush();
    }

    /// Frees what the audio thread is done with and sends on what was waiting for room.
    /// [`RackSender::send`] does this too; call it now and then when there is nothing to send.
    pub fn poll(&mut self) {
        self.collect();
        self.flush();
    }

    fn collect(&mut self) {
        while let Ok(used) = self.used.try_recv() {
            // The starting rack comes back in exchange for the first one sent, and so on,
            // so each message with memory still returns exactly once.
            self.out -= 1;
            if let Used::Rack(modules) = used {
                self.racks.retain(|r| r.serial != modules.serial);
            }
        }
    }

    fn flush(&mut self) {
        while let Some(msg) = self.waiting.pop_front() {
            let returns = msg.returns();
            if returns && self.out == CAPACITY {
                self.waiting.push_front(msg);
                return;
            }
            match self.messages.try_send(msg) {
                Ok(()) => self.out += returns as usize,
                Err(TrySendError::Full(msg)) => {
                    self.waiting.push_front(msg);
                    return;
                }
                Err(TrySendError::Disconnected(_)) => {
                    self.waiting.clear();
                    return;
                }
            }
        }
    }

    /// Builds a rack to change to at `at`, leaving out the modules sure to be there
    /// already: they carry on, keeping their state.
    fn build(&mut self, at: f64, desc: &RackDesc) -> Box<Modules> {
        // The rack it will replace is the last one sent, unless that is set for the same
        // time or later: then this one may take its place in the queue, and replace the
        // one before it.
        let from = self.racks.iter().rposition(|r| r.at < at).unwrap_or(0);
        let before = &self.racks[from..];
        let mut modules = Modules::build(desc, self.sample_rate, |key| {
            before.iter().all(|r| r.modules.contains(&key))
        });
        modules.serial = self.next_serial;
        self.next_serial += 1;
        self.racks.push(Sent {
            serial: modules.serial,
            at,
            modules: module_keys(desc),
        });
        Box::new(modules)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::ReverbParams;
    use crate::synth::SynthParams;
    use crate::{ModuleDesc, ModuleKind, NoteEvent, PitchShape};

    const SR: f32 = 48_000.0;

    /// A synth (id 1) into an optional reverb (id 2) into the output (id 3).
    fn desc(reverb: bool, level: f32) -> RackDesc {
        let module = |id, kind, from: Option<u64>| ModuleDesc {
            id,
            kind,
            inputs: from.map(|f| Some((f, 0))).into_iter().collect(),
        };
        let mut modules = vec![module(1, ModuleKind::Poly(SynthParams::default()), None)];
        if reverb {
            let params = ReverbParams::default();
            modules.push(module(2, ModuleKind::Reverb(params), Some(1)));
        }
        let from = if reverb { 2 } else { 1 };
        modules.push(module(3, ModuleKind::Output { level }, Some(from)));
        RackDesc { modules }
    }

    fn rack(at: f64, reverb: bool, level: f32) -> AudioMsg {
        AudioMsg::Rack {
            at,
            desc: desc(reverb, level),
        }
    }

    fn note(at: f64, id: u64) -> AudioMsg {
        AudioMsg::Events(vec![TimedEvent {
            at,
            module: 1,
            event: NoteEvent::On {
                id,
                freq: 220.0,
                key: 57,
                velocity: 110,
                shape: PitchShape::FLAT,
            },
        }])
    }

    /// Plays messages, each sent before the given 10 ms block, through a channel and
    /// straight into a rack; both must sound the same.
    fn compare(script: Vec<(usize, AudioMsg)>) -> Vec<f32> {
        let (mut sender, mut linked) = channel(SR);
        let mut direct = Rack::new(SR);
        let mut heard = Vec::new();
        for block in 0..60 {
            for (_, msg) in script.iter().filter(|(b, _)| *b == block) {
                sender.send(msg.clone());
                direct.handle(msg.clone());
            }
            let t = block as f64 * 0.01;
            let (mut a, mut b) = (vec![0.0; 2 * 480], vec![0.0; 2 * 480]);
            linked.render(t, &mut a);
            direct.render(t, &mut b);
            assert_eq!(a, b, "block {block}");
            assert_eq!(linked.missing_modules(), 0, "block {block}");
            heard.extend(a);
        }
        assert!(heard.iter().any(|x| x.abs() > 1e-3));
        heard
    }

    #[test]
    fn sounds_the_same_as_a_rack_fed_directly() {
        compare(vec![
            (0, rack(0.0, true, 1.0)),
            (0, note(0.02, 1)),
            // Changes ahead of time: without the reverb, then with a new one.
            (10, rack(0.15, false, 0.5)),
            (20, rack(0.25, true, 0.8)),
            (22, note(0.3, 2)),
            (40, AudioMsg::Stop),
            (45, rack(0.0, false, 1.0)),
        ]);
    }

    #[test]
    fn a_replaced_rack_leaves_no_module_missing() {
        compare(vec![
            (0, rack(0.0, false, 1.0)),
            (0, note(0.0, 1)),
            // The one bringing the reverb is replaced before its time...
            (10, rack(0.3, true, 1.0)),
            (11, rack(0.3, true, 0.7)),
            (12, rack(0.2, true, 0.5)),
            // ...and here after it: the reverb there carries on, not the spare one.
            (30, rack(0.1, true, 0.9)),
            (31, rack(0.5, false, 0.9)),
            (32, AudioMsg::Stop),
            (32, rack(0.2, true, 0.9)),
            (33, note(0.35, 2)),
        ]);
    }

    #[test]
    fn unchanged_modules_are_not_built_again() {
        let (mut sender, mut rack_) = channel(SR);
        let mut out = vec![0.0; 2 * 480];
        sender.send(rack(0.0, true, 1.0));
        rack_.render(0.0, &mut out);
        sender.poll();
        assert_eq!(sender.racks.len(), 1, "the empty rack came back");
        let next = sender.build(1.0, &desc(true, 0.5));
        assert_eq!(next.missing(), 3, "all three carry on");
        // Set for the same time, it may or may not follow the last: both have them all.
        let again = sender.build(1.0, &desc(true, 0.5));
        assert_eq!(again.missing(), 3);
    }

    #[test]
    fn messages_wait_for_room_in_order() {
        let (mut sender, mut rack_) = channel(SR);
        sender.send(rack(0.0, false, 1.0));
        let count = 3 * CAPACITY;
        for i in 0..count {
            sender.send(note(100.0, i as u64));
            sender.send(AudioMsg::Tempo {
                at: 0.0,
                bpm: 60.0 + i as f64 / 10.0,
            });
        }
        assert!(!sender.waiting.is_empty());
        let mut out = vec![0.0; 2 * 64];
        for _ in 0..20 {
            rack_.render(0.0, &mut out);
            sender.poll();
        }
        assert!(sender.waiting.is_empty());
        assert_eq!(sender.out, 0);
        assert_eq!(rack_.queued_events(), count);
    }

    #[test]
    fn sending_to_a_dropped_rack_does_nothing() {
        let (mut sender, rack_) = channel(SR);
        drop(rack_);
        for _ in 0..2 * CAPACITY {
            sender.send(rack(0.0, true, 1.0));
        }
        assert!(sender.waiting.is_empty());
    }
}
