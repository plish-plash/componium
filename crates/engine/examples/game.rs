//! Background music in a game, without the game: runs [`Player`] and [`Renderer`] as a
//! game would and writes what is heard to a WAV file. The integration test
//! `tests/runtime.rs` plays the same script.
//!
//!     cargo run --release -p componium --example game -- [project.componium] [out.wav]

use componium::synth::wav;
use componium::{LoadError, Player};

pub const RATE: u32 = 48_000;
/// Frames the sound card asks for at a time.
pub const BUFFER: usize = 1024;

/// What happens in the game, at times in seconds.
pub struct Script {
    pub seconds: f64,
    /// Which music the random nodes play (`None`: something new).
    pub salt: Option<u32>,
    /// The game stalls from one time to another: it doesn't update, but the sound goes on.
    pub stall: Option<(f64, f64)>,
    /// A conversation, during which the music is quieter.
    pub talk: Option<(f64, f64)>,
    /// Nothing much happens: the *Energy* parameter, if the project has it, is 0.
    pub calm: Option<(f64, f64)>,
    /// Leaving the level: the music fades out over two seconds.
    pub leave: Option<f64>,
}

/// Runs the game at 60 frames a second. Returns the sound, as interleaved stereo, and the
/// share of a CPU core rendering took.
pub fn run(project: &str, script: &Script) -> Result<(Vec<f32>, f32), LoadError> {
    let (mut player, mut renderer) = Player::load(project, RATE)?;
    for issue in player.issues() {
        eprintln!("{}: {}", issue.node, issue.message);
    }
    if let Some(salt) = script.salt {
        player.set_salt(salt);
    }
    player.play();

    let mut sound = vec![0.0; 2 * (script.seconds * RATE as f64) as usize];
    let mut frame = 0;
    let mut left = false;
    // In a game these are two threads: the sound card asks for buffers on its own, and
    // the game's frames come in between.
    for (i, buffer) in sound.chunks_mut(2 * BUFFER).enumerate() {
        renderer.render(buffer);
        let heard = ((i + 1) * BUFFER) as f64 / RATE as f64;
        while frame as f64 / 60.0 <= heard {
            let time = frame as f64 / 60.0;
            frame += 1;
            let during =
                |span: Option<(f64, f64)>| span.is_some_and(|(a, b)| time >= a && time < b);
            if during(script.stall) {
                continue;
            }
            if script.calm.is_some() {
                player.set_param("energy", if during(script.calm) { 0.0 } else { 1.0 });
            }
            player.set_master_volume(if during(script.talk) { 0.3 } else { 1.0 });
            if !left && script.leave.is_some_and(|t| time >= t) {
                player.stop(2.0);
                left = true;
            }
            player.update();
        }
    }
    Ok((sound, player.cpu_load()))
}

#[allow(dead_code)] // unused when the test includes this file
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let project = match args.next() {
        Some(path) => std::fs::read_to_string(path)?,
        None => include_str!("../../../app/ui/patches/game-loop.componium").to_string(),
    };
    let out = args.next().unwrap_or_else(|| "game.wav".into());
    let script = Script {
        seconds: 50.0,
        salt: None,
        stall: Some((12.0, 14.0)),
        talk: Some((20.0, 28.0)),
        calm: Some((30.0, 40.0)),
        leave: Some(46.0),
    };
    let (sound, load) = run(&project, &script)?;
    std::fs::write(&out, wav::encode_stereo(&sound, RATE))?;
    println!(
        "wrote {out}; rendering took {:.1}% of one core",
        100.0 * load
    );
    println!(
        "a stall at 12 s, quieter from 20 to 28 s, calmer from 30 to 40 s, a fade out at 46 s"
    );
    Ok(())
}
