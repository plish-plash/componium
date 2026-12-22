//! Renders a patch file through the built-in instruments to a WAV file, or exports it as
//! a standard MIDI file when the output ends in `.mid`. With an arrangement, the whole
//! song is rendered and `bars` is ignored.
//!
//! Also reports how fast it rendered, as the share of one CPU core the graph and the
//! audio would take playing live; `--profile` adds the time in each sound node. Use a
//! release build for meaningful numbers.
//!
//! `cargo run --release -p pm-engine --example render -- patch.pmpatch out.wav [bars] [--profile]`

use pm_engine::api::parse_graph;
use pm_engine::json::Json;
use pm_engine::{offline, smf, Engine};

const SAMPLE_RATE: u32 = 48_000;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let profile = args.iter().any(|a| a == "--profile");
    args.retain(|a| a != "--profile");
    let [patch, out, rest @ ..] = args.as_slice() else {
        eprintln!("usage: render <patch> <out.wav|out.mid> [bars] [--profile]");
        std::process::exit(2);
    };
    let bars: u32 = rest.first().and_then(|b| b.parse().ok()).unwrap_or(8);
    let text = std::fs::read_to_string(patch).expect("read patch");
    let json = Json::parse(&text).expect("parse patch");
    let doc = parse_graph(&json).expect("read graph");
    let bpm = json.get("bpm").and_then(Json::as_f64).unwrap_or(110.0);

    let mut engine = Engine::new();
    engine.synchronous = true;
    let report = engine.set_graph(&doc);
    for issue in &report.issues {
        eprintln!("issue: {}: {}", issue.node, issue.message);
    }
    engine.set_bpm(0.0, bpm);
    // A fixed salt, so the same patch always renders the same.
    engine.set_salt(7);

    let t = std::time::Instant::now();
    if out.ends_with(".mid") {
        let bytes = smf::export(&engine, bars);
        std::fs::write(out, &bytes).expect("write midi");
        println!(
            "{} bytes of MIDI in {:.2} s",
            bytes.len(),
            t.elapsed().as_secs_f64()
        );
        return;
    }
    let (audio, stats) = offline::render_with_stats(&doc, bpm, bars, 2.0, SAMPLE_RATE, 7, profile);
    std::fs::write(out, pm_synth::wav::encode_stereo(&audio, SAMPLE_RATE)).expect("write wav");
    let wall = t.elapsed().as_secs_f64();
    println!(
        "{:.1} s of audio in {:.2} s ({:.0}x real time)",
        stats.audio_seconds,
        wall,
        stats.audio_seconds / wall
    );
    println!(
        "live load at {} kHz: audio {:.2}% of one core, graph and scheduling {:.2}%",
        SAMPLE_RATE / 1000,
        100.0 * stats.audio_load(),
        100.0 * stats.graph_load()
    );
    if profile {
        println!("time in each sound node (% of one core):");
        for (name, spent) in &stats.modules {
            println!(
                "  {:>6.3}%  {name}",
                100.0 * spent.as_secs_f64() / stats.audio_seconds
            );
        }
    }
}
