//! Offline rendering: plays a patch through the built-in instruments faster than real
//! time and returns the audio. MIDI outputs are ignored.

use std::time::{Duration, Instant};

use componium_synth::{AudioMsg, Rack};

use crate::audition;
use crate::engine::{Engine, LoopMode};
use crate::graph::{module_id, GraphDoc};

/// Where an offline render spent its time.
#[derive(Clone, Debug, Default)]
pub struct RenderStats {
    /// Length of the audio rendered, in seconds.
    pub audio_seconds: f64,
    /// Evaluating the graph and scheduling notes (the scheduler thread's work live).
    pub graph: Duration,
    /// Rendering audio in the rack (the audio thread's work live).
    pub audio: Duration,
    /// Time in each sound node, by node id (with `profile`), most expensive first.
    pub modules: Vec<(String, Duration)>,
}

impl RenderStats {
    /// Share of one CPU core the rack would use playing live (audio time / audio length).
    pub fn audio_load(&self) -> f64 {
        self.audio.as_secs_f64() / self.audio_seconds.max(1e-9)
    }

    /// Share of one core for the graph and scheduling.
    pub fn graph_load(&self) -> f64 {
        self.graph.as_secs_f64() / self.audio_seconds.max(1e-9)
    }
}

/// How to render.
#[derive(Clone, Debug)]
pub struct RenderOptions {
    /// Length without an arrangement (with one, the whole song plays and this is ignored).
    pub bars: u32,
    /// Seconds after the end for releases and echoes.
    pub tail: f64,
    pub sample_rate: u32,
    /// Picks what unlocked random nodes play: pass the live engine's salt to render what
    /// was heard.
    pub salt: u64,
    /// Time each sound node too (which adds a little overhead of its own).
    pub profile: bool,
    /// Play only this instrument (a node id, as flattened from groups), through the rest
    /// of the patch as usual.
    pub solo: Option<String>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions {
            bars: 8,
            tail: 2.0,
            sample_rate: 48_000,
            salt: 7,
            profile: false,
            solo: None,
        }
    }
}

/// Renders the arrangement (or `bars` bars of a patch without one), plus `tail` seconds for releases and echoes, as
/// interleaved stereo samples. `salt` picks what unlocked random nodes play: pass the live
/// engine's salt to render what was heard.
pub fn render(
    doc: &GraphDoc,
    bpm: f64,
    bars: u32,
    tail: f64,
    sample_rate: u32,
    salt: u64,
) -> Vec<f32> {
    let options = RenderOptions {
        bars,
        tail,
        sample_rate,
        salt,
        ..Default::default()
    };
    render_with(doc, bpm, &options).0
}

/// [`render`] with options, also timing the graph and the audio separately (and each
/// sound node with `profile`).
pub fn render_with(doc: &GraphDoc, bpm: f64, options: &RenderOptions) -> (Vec<f32>, RenderStats) {
    const BLOCK: usize = 256;
    let RenderOptions {
        bars,
        tail,
        sample_rate,
        salt,
        profile,
        ..
    } = *options;
    let solo = options.solo.as_deref().map(module_id);
    let sr = sample_rate as f64;
    let mut stats = RenderStats::default();
    let started = Instant::now();
    let mut engine = Engine::new();
    engine.synchronous = true;
    engine.set_graph(doc);
    engine.set_bpm(0.0, bpm);
    // With an arrangement, the whole song once through (and `bars` is ignored).
    engine.set_loop(LoopMode::Off);
    let length = engine.duration(bars);
    engine.set_salt(salt);
    engine.play(0.0, salt);
    stats.graph += started.elapsed();
    // `play` starts the music 50 ms in; drop that lead-in from the output.
    let lead_in = 0.05;
    let total_frames = ((length + tail) * sr).ceil() as usize;
    let skip = (lead_in * sr).round() as usize;

    let mut rack = Rack::new(sample_rate as f32);
    rack.set_profiling(profile);
    let mut out = vec![0.0f32; 2 * (total_frames + skip)];
    let mut frame = 0;
    let mut stopped = false;
    while frame < total_frames + skip {
        let t = frame as f64 / sr;
        let started = Instant::now();
        if !stopped && t >= lead_in + length {
            engine.stop();
            stopped = true;
        }
        engine.poll(t);
        let messages = engine.take_audio();
        let scheduled = Instant::now();
        stats.graph += scheduled - started;
        for mut msg in messages {
            if let (Some(solo), AudioMsg::Events(events)) = (solo, &mut msg) {
                events.retain(|e| e.module == solo);
            }
            rack.handle(msg);
        }
        let n = BLOCK.min(total_frames + skip - frame);
        rack.render(t, &mut out[2 * frame..2 * (frame + n)]);
        stats.audio += scheduled.elapsed();
        frame += n;
    }
    out.drain(..2 * skip);
    stats.audio_seconds = out.len() as f64 / 2.0 / sr;
    stats.modules = rack
        .profile()
        .iter()
        .map(|&(id, spent)| {
            let name = doc
                .nodes
                .iter()
                .find(|n| module_id(&n.id) == id)
                .map(|n| format!("{} ({})", n.id, n.kind))
                .or_else(|| audition::preview_name(id).map(String::from))
                .unwrap_or_else(|| format!("module {id:x}"));
            (name, spent)
        })
        .collect();
    stats
        .modules
        .sort_by_key(|(_, spent)| std::cmp::Reverse(*spent));
    (out, stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{NodeDoc, WireDoc};
    use crate::spec::ParamValue;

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

    fn wire(a: &str, ap: &str, b: &str, bp: &str) -> WireDoc {
        WireDoc {
            from_node: a.into(),
            from_port: ap.into(),
            to_node: b.into(),
            to_port: bp.into(),
        }
    }

    #[test]
    fn kick_on_every_beat() {
        let doc = GraphDoc {
            nodes: vec![
                node(
                    "p",
                    "pattern",
                    &[("pattern", ParamValue::Text("x...".into()))],
                ),
                node("d", "drum", &[]),
                node("k", "drum_synth", &[]),
                node("o", "audio_out", &[]),
            ],
            wires: vec![
                wire("p", "rhythm", "d", "rhythm"),
                wire("d", "notes", "k", "notes"),
                wire("k", "audio", "o", "audio"),
            ],
            ..Default::default()
        };
        let sr = 48_000;
        let audio = render(&doc, 120.0, 1, 0.5, sr, 1);
        assert_eq!(audio.len(), 2 * (2.5 * sr as f64) as usize);
        // Onsets: the first sample of each beat whose level jumps.
        let left: Vec<f32> = audio.chunks(2).map(|f| f[0]).collect();
        let beat = sr as usize / 2;
        for b in 0..4 {
            let window = &left[b * beat..b * beat + 2000];
            let peak = window.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak > 0.1, "beat {b} peak {peak}");
            let first = window.iter().position(|x| x.abs() > 0.01).unwrap();
            assert!(first < 200, "beat {b} starts {first} samples late");
            // Silence just before each beat (the previous kick has decayed).
            if b > 0 {
                let before = &left[b * beat - 300..b * beat - 50];
                assert!(before.iter().all(|x| x.abs() < 0.05));
            }
        }
        assert!(audio.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
    }
}

#[cfg(test)]
mod song_tests {
    use super::*;
    use crate::api::parse_graph;
    use crate::json::Json;

    #[test]
    fn renders_the_whole_arrangement_with_its_tempos() {
        let doc = parse_graph(
            &Json::parse(
                r#"{"nodes":[{"id":"p","type":"pattern","params":{"pattern":"x","step":"1/4"}},
                  {"id":"d","type":"drum","params":{}},{"id":"k","type":"drum_synth","params":{}},
                  {"id":"o","type":"audio_out","params":{}}],
                 "wires":[{"from":{"node":"p","port":"rhythm"},"to":{"node":"d","port":"rhythm"}},
                          {"from":{"node":"d","port":"notes"},"to":{"node":"k","port":"notes"}},
                          {"from":{"node":"k","port":"audio"},"to":{"node":"o","port":"audio"}}],
                 "arrangement":{"sections":[{"name":"A","bars":1},{"name":"B","bars":1,"bpm":240}]}}"#,
            )
            .unwrap(),
        )
        .unwrap();
        let sr = 8000;
        let audio = render(&doc, 120.0, 99, 0.0, sr, 1);
        // 2 s of A at 120 bpm + 1 s of B at 240 bpm.
        assert_eq!(audio.len(), 2 * 3 * sr as usize);
        let left: Vec<f32> = audio.chunks(2).map(|f| f[0]).collect();
        let onset = |t: f64| {
            let i = (t * sr as f64) as usize;
            left[i..i + 80].iter().fold(0.0f32, |m, x| m.max(x.abs())) > 0.1
        };
        assert!(onset(0.0) && onset(1.5) && onset(2.0) && onset(2.25) && onset(2.75));
    }

    #[test]
    fn a_section_sounds_as_set_until_it_ends() {
        // One long note a bar; section B is silent.
        let doc = parse_graph(
            &Json::parse(
                r#"{"nodes":[{"id":"s","type":"scale","params":{}},
                  {"id":"p","type":"pattern","params":{"pattern":"x","step":"1/1"}},
                  {"id":"q","type":"sequencer","params":{"degrees":"1","gate":200}},
                  {"id":"y","type":"poly_synth","params":{"sustain":100}},
                  {"id":"o","type":"audio_out","params":{}}],
                 "wires":[{"from":{"node":"s","port":"scale"},"to":{"node":"q","port":"scale"}},
                          {"from":{"node":"p","port":"rhythm"},"to":{"node":"q","port":"rhythm"}},
                          {"from":{"node":"q","port":"notes"},"to":{"node":"y","port":"notes"}},
                          {"from":{"node":"y","port":"audio"},"to":{"node":"o","port":"audio"}}],
                 "arrangement":{"sections":[{"name":"A","bars":1},
                          {"name":"B","bars":1,"overrides":{"o":{"level":-60}}}]}}"#,
            )
            .unwrap(),
        )
        .unwrap();
        let sr = 8000;
        let audio = render(&doc, 120.0, 1, 0.0, sr, 1);
        let peak = |from: f64, to: f64| {
            let at = |t: f64| 2 * (t * sr as f64) as usize;
            audio[at(from)..at(to)]
                .iter()
                .fold(0.0f32, |m, x| m.max(x.abs()))
        };
        // A ends at 2 s.
        assert!(peak(1.95, 1.98) > 0.05, "{}", peak(1.95, 1.98));
        assert!(peak(2.02, 2.1) < 0.005, "{}", peak(2.02, 2.1));
    }
}
