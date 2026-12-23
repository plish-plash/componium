//! Playing projects through [`Player`] and [`Renderer`], as a game does.

#[path = "../examples/game.rs"]
mod game;

use componium::{Player, Renderer};
use game::{run, Script, BUFFER, RATE};

const GAME_LOOP: &str = include_str!("../../../app/ui/patches/game-loop.componium");

/// A held chord every bar into the output: steady sound, at 120 bpm.
const PAD: &str = r#"{"version":2,"bpm":120,"nodes":[
    {"id":"c","type":"chord","params":{"symbol":"C"}},
    {"id":"w","type":"pattern","params":{"pattern":"x","step":"1/1"}},
    {"id":"h","type":"play_chords","params":{}},
    {"id":"y","type":"poly_synth","params":{"sustain":100}},
    {"id":"o","type":"audio_out","params":{}}],
  "wires":[{"from":{"node":"c","port":"chord"},"to":{"node":"h","port":"chords"}},
    {"from":{"node":"w","port":"rhythm"},"to":{"node":"h","port":"rhythm"}},
    {"from":{"node":"h","port":"notes"},"to":{"node":"y","port":"notes"}},
    {"from":{"node":"y","port":"audio"},"to":{"node":"o","port":"audio"}}]}"#;

const QUIET_GAME: Script = Script {
    seconds: 12.0,
    salt: Some(1),
    stall: None,
    talk: None,
    calm: None,
    leave: None,
};

/// RMS between two times.
fn rms(sound: &[f32], from: f64, to: f64) -> f32 {
    let at = |t: f64| 2 * (t * RATE as f64) as usize;
    let part = &sound[at(from)..at(to)];
    (part.iter().map(|x| x * x).sum::<f32>() / part.len() as f32).sqrt()
}

/// Renders seconds of sound, updating after every buffer.
fn play(player: &mut Player, renderer: &mut Renderer, seconds: f64) -> Vec<f32> {
    let mut sound = vec![0.0; 2 * (seconds * RATE as f64) as usize];
    for buffer in sound.chunks_mut(2 * BUFFER) {
        renderer.render(buffer);
        player.update();
    }
    sound
}

#[test]
fn both_halves_can_be_shared_between_threads() {
    fn shared<T: Send + Sync + 'static>() {}
    shared::<Player>();
    shared::<Renderer>();
}

#[test]
fn a_salt_repeats_the_music() {
    let (a, load) = run(GAME_LOOP, &QUIET_GAME).unwrap();
    assert!(rms(&a, 1.0, 12.0) > 0.01);
    assert!(load > 0.0);
    let (b, _) = run(GAME_LOOP, &QUIET_GAME).unwrap();
    assert!(a == b);
    let other = Script {
        salt: Some(2),
        ..QUIET_GAME
    };
    let (c, _) = run(GAME_LOOP, &other).unwrap();
    assert!(a != c);
    let fresh = |_| Player::load(GAME_LOOP, RATE).unwrap().0.salt();
    assert_ne!(fresh(0), fresh(1), "new every time unless asked");
}

#[test]
fn the_music_follows_the_game() {
    // The game's energy sets the pad's level, taking a bar (2 s) to get there.
    let pad = PAD
        .replacen(
            r#""nodes":["#,
            r#""game":{"Energy":1},"nodes":[{"id":"g","type":"game_param",
            "params":{"name":"Energy","min":-40,"max":-10,"glide":1}},"#,
            1,
        )
        .replacen(
            r#""wires":["#,
            r#""wires":[{"from":{"node":"g","port":"control"},
            "to":{"node":"y","port":"param.level"}},"#,
            1,
        );
    let script = Script {
        calm: Some((4.0, 9.0)),
        ..QUIET_GAME
    };
    let (busy, _) = run(&pad, &QUIET_GAME).unwrap();
    let (calm, _) = run(&pad, &script).unwrap();
    let ratio = |from, to| rms(&calm, from, to) / rms(&busy, from, to);
    assert_eq!(ratio(0.0, 4.0), 1.0);
    let half_way = ratio(5.0, 5.5);
    assert!((0.04..0.5).contains(&half_way), "{half_way}");
    assert!((ratio(7.0, 9.0) - 0.0316).abs() < 0.001, "30 dB down");
    assert!((ratio(11.6, 12.0) - 1.0).abs() < 0.01, "and back");
}

#[test]
fn a_locked_project_plays_from_its_seed() {
    let locked = PAD.replacen('{', r#"{"random":{"lock":true,"seed":77},"#, 1);
    let (mut player, _renderer) = Player::load(&locked, RATE).unwrap();
    for _ in 0..2 {
        player.play();
        assert_eq!(player.salt(), 77);
        player.stop(0.0);
    }
}

#[test]
fn music_carries_on_in_time_after_a_stall() {
    let (steady, _) = run(PAD, &QUIET_GAME).unwrap();
    let stalled = Script {
        stall: Some((3.0, 6.5)),
        ..QUIET_GAME
    };
    let (stalled, _) = run(PAD, &stalled).unwrap();
    // What was already decided plays out: the chord from 2.1 to about 4.1 s.
    assert!(rms(&stalled, 3.0, 3.8) > 0.01);
    // The chord at 4.1 s is missed; the one from 6.1 s joins in when the game is back.
    assert!(rms(&stalled, 5.5, 6.4) < 0.001);
    assert!(rms(&stalled, 6.8, 7.8) > 0.01);
    // From the next bar on it is as loud as ever: no pile of notes.
    let (a, b) = (rms(&steady, 9.0, 12.0), rms(&stalled, 9.0, 12.0));
    assert!((a / b - 1.0).abs() < 0.05, "{a} {b}");
}

#[test]
fn volume_and_fades() {
    let script = Script {
        talk: Some((3.0, 6.0)),
        leave: Some(8.0),
        ..QUIET_GAME
    };
    let (steady, _) = run(PAD, &QUIET_GAME).unwrap();
    let (sound, _) = run(PAD, &script).unwrap();
    let ratio = |from, to| rms(&sound, from, to) / rms(&steady, from, to);
    assert!((ratio(1.0, 2.9) - 1.0).abs() < 1e-3);
    assert!((ratio(4.0, 5.9) - 0.3).abs() < 0.01, "{}", ratio(4.0, 5.9));
    assert!((ratio(7.0, 7.9) - 1.0).abs() < 0.01);
    // Half way through the fade: level 0.5, squared.
    assert!(
        (ratio(8.98, 9.08) - 0.25).abs() < 0.06,
        "{}",
        ratio(8.98, 9.08)
    );
    assert!(sound[2 * (10.1 * RATE as f64) as usize..]
        .iter()
        .all(|x| *x == 0.0));
}

#[test]
fn play_during_a_fade_brings_the_music_back() {
    let (mut player, mut renderer) = Player::load(PAD, RATE).unwrap();
    assert!(!player.is_playing());
    assert!(play(&mut player, &mut renderer, 0.5)
        .iter()
        .all(|x| *x == 0.0));
    player.play();
    let before = play(&mut player, &mut renderer, 2.0);
    player.stop(1.0);
    play(&mut player, &mut renderer, 0.5);
    assert!(player.is_playing(), "until the fade ends");
    player.play();
    play(&mut player, &mut renderer, 1.0);
    let after = play(&mut player, &mut renderer, 1.0);
    assert!(player.is_playing());
    assert!(rms(&after, 0.0, 0.5) > 0.5 * rms(&before, 0.5, 1.5));

    // Stopped, and started again from the top.
    player.stop(0.2);
    play(&mut player, &mut renderer, 1.0);
    assert!(!player.is_playing());
    player.play();
    assert!(player.is_playing());
    let again = play(&mut player, &mut renderer, 2.0);
    let ratio = rms(&again, 0.5, 1.5) / rms(&before, 0.5, 1.5);
    assert!((ratio - 1.0).abs() < 0.05, "{ratio}");
    // With no fade, notes are let go and ring out.
    player.stop(0.0);
    assert!(!player.is_playing());
    let tail = play(&mut player, &mut renderer, 3.0);
    assert!(rms(&tail, 0.0, 0.05) > 0.01);
    assert!(rms(&tail, 2.0, 3.0) < 1e-4);
}

#[test]
fn music_waits_while_nothing_is_rendered() {
    let (mut player, mut renderer) = Player::load(PAD, RATE).unwrap();
    let (mut other, mut other_renderer) = Player::load(PAD, RATE).unwrap();
    player.play();
    other.play();
    let mut a = play(&mut player, &mut renderer, 1.024);
    // The game goes on updating, without sound.
    for _ in 0..1000 {
        player.update();
    }
    a.extend(play(&mut player, &mut renderer, 1.024));
    let b = play(&mut other, &mut other_renderer, 2.048);
    assert!(a == b);
}

#[test]
fn unplayable_projects_are_refused() {
    let error = |text: &str| {
        Player::load(text, RATE)
            .err()
            .expect("an error")
            .to_string()
    };
    assert!(error("not json").len() > 3);
    assert!(error(&PAD.replace("\"version\":2", "\"version\":9")).contains("newer version"));
    let unknown = error(&PAD.replace("poly_synth", "theremin"));
    assert_eq!(unknown, "unknown node type 'theremin' (node y)");
    assert!(error(&PAD.replace("audio_out", "midi_out")).contains("no Audio out"));
    assert!(Player::load(PAD, 0).is_err());
}

#[test]
fn smaller_problems_are_listed() {
    let issues = |text: &str| -> Vec<String> {
        let (player, _) = Player::load(text, RATE).unwrap();
        let list = player.issues().iter();
        list.map(|i| format!("{}: {}", i.node, i.message)).collect()
    };
    assert_eq!(issues(PAD), [""; 0]);
    assert_eq!(issues(GAME_LOOP), [""; 0]);
    let extra = r#""nodes":[{"id":"m","type":"midi_in","params":{}},
        {"id":"d","type":"drum_synth","params":{}},"#;
    let found = issues(&PAD.replacen(r#""nodes":["#, extra, 1));
    let has = |text: &str| found.iter().any(|i| i.contains(text));
    assert!(has("m: reads live MIDI"), "{found:?}");
    assert!(has("d: its sound never reaches an Audio out"), "{found:?}");
    // A bad setting in one section only.
    let section = r#""arrangement":{"sections":[{"name":"A","bars":1},
        {"name":"B","bars":1,"overrides":{"c":{"symbol":"H9?"}}}]},"nodes":["#;
    let found = issues(&PAD.replacen(r#""nodes":["#, section, 1));
    assert!(found.iter().any(|i| i.starts_with("c: ")), "{found:?}");
}

#[test]
fn plays_across_real_threads() {
    let (mut player, mut renderer) = Player::load(GAME_LOOP, RATE).unwrap();
    player.play();
    let audio = std::thread::spawn(move || {
        let mut peak = 0.0f32;
        let mut buffer = vec![0.0; 2 * BUFFER];
        for _ in 0..400 {
            renderer.render(&mut buffer);
            peak = buffer.iter().fold(peak, |m, x| m.max(x.abs()));
            // Faster than real time, but giving updates a chance.
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        peak
    });
    while !audio.is_finished() {
        player.update();
        std::thread::yield_now();
    }
    assert!(audio.join().unwrap() > 0.01);
}
