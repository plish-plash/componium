//! Sections as states: each plays until another is requested, as a game would ask.

use componium::{Engine, Player, Project};

/// A drum hit on every beat, with these sections. A bar is 2 s at 120 bpm.
fn project(mode: &str, sections: &str) -> String {
    format!(
        r#"{{"version":2,"bpm":120,"nodes":[
        {{"id":"p","type":"pattern","params":{{"pattern":"x","step":"1/4"}}}},
        {{"id":"d","type":"drum","params":{{}}}},
        {{"id":"k","type":"drum_synth","params":{{}}}},{{"id":"a","type":"audio_out","params":{{}}}},
        {{"id":"o","type":"midi_out","params":{{}}}}],
      "wires":[{{"from":{{"node":"p","port":"rhythm"}},"to":{{"node":"d","port":"rhythm"}}}},
        {{"from":{{"node":"d","port":"notes"}},"to":{{"node":"o","port":"notes"}}}},
        {{"from":{{"node":"d","port":"notes"}},"to":{{"node":"k","port":"notes"}}}},
        {{"from":{{"node":"k","port":"audio"}},"to":{{"node":"a","port":"audio"}}}}],
      "arrangement":{{"mode":"{mode}","sections":[{sections}]}}}}"#
    )
}

fn engine(sections: &str) -> Engine {
    let mut e = Engine::new();
    e.load(&Project::parse(&project("states", sections)).unwrap());
    e
}

/// Plays for some bars, requesting each state half a bar into the given bar (from 0).
/// Returns, for each bar, the section and the state heard in the middle of it.
fn play(e: &mut Engine, bars: usize, requests: &[(usize, &str)]) -> Vec<(usize, String)> {
    let mut heard = Vec::new();
    e.play(0.0, 1);
    for ms in 0..bars * 2000 + 60 {
        let t = ms as f64 / 1000.0;
        for (_, name) in requests.iter().filter(|r| ms == r.0 * 2000 + 1000) {
            assert!(e.request_state(name));
        }
        e.poll(t);
        if ms % 2000 == 1100 {
            heard.push((e.position(t).section.unwrap(), e.state().unwrap().into()));
        }
    }
    e.stop();
    heard
}

fn sections(heard: &[(usize, String)]) -> Vec<usize> {
    heard.iter().map(|h| h.0).collect()
}

#[test]
fn a_state_repeats_until_another_is_requested() {
    let mut e = engine(r#"{"name":"Spring","bars":2},{"name":"Winter","bars":2}"#);
    assert_eq!(e.states(), ["Spring", "Winter"]);
    let heard = play(&mut e, 9, &[(4, "winter ")]);
    assert_eq!(sections(&heard), [0, 0, 0, 0, 0, 1, 1, 1, 1]);
    assert_eq!((&*heard[4].1, &*heard[5].1), ("Spring", "Winter"));
    assert!(!e.request_state("summer"));
}

#[test]
fn a_section_says_when_it_takes_over() {
    let s = r#"{"name":"A","bars":6},{"name":"B","bars":2,"enter":4},{"name":"C","bars":3,"enter":"end"}"#;
    // B waits for bar 4 of A, C for the end of B.
    let heard = play(&mut engine(s), 10, &[(1, "B"), (4, "C")]);
    assert_eq!(sections(&heard), [0, 0, 0, 0, 1, 1, 2, 2, 2, 2]);
    // The end of a section counts too: B needn't wait for bar 8 of A.
    let heard = play(&mut engine(s), 8, &[(4, "B")]);
    assert_eq!(sections(&heard), [0, 0, 0, 0, 0, 0, 1, 1]);
    // C at the end of A.
    let heard = play(&mut engine(s), 8, &[(0, "C")]);
    assert_eq!(sections(&heard), [0, 0, 0, 0, 0, 0, 2, 2]);
}

#[test]
fn asking_again_changes_nothing() {
    let s = r#"{"name":"A","bars":2},{"name":"B","bars":2,"enter":"end"}"#;
    // Every bar, as a game would every frame.
    let always: Vec<_> = (0..6).map(|bar| (bar, "B")).collect();
    assert_eq!(
        sections(&play(&mut engine(s), 6, &always)),
        [0, 0, 1, 1, 1, 1]
    );
    // Changing its mind before the switch.
    let mut e = engine(r#"{"name":"A","bars":4},{"name":"B","bars":2,"enter":"end"}"#);
    let heard = play(&mut e, 6, &[(0, "B"), (1, "A")]);
    assert_eq!(sections(&heard), [0; 6]);
}

#[test]
fn a_state_can_be_a_chain_of_sections() {
    let s = r#"{"id":"1","name":"Spring","bars":1,"then":"2"},
        {"id":"2","name":"Spring","bars":2,"then":"1"},{"id":"3","name":"Winter","bars":1}"#;
    let mut e = engine(s);
    assert_eq!(e.states(), ["Spring", "Winter"]);
    // Asking for Spring in its second section stays there.
    let heard = play(&mut e, 8, &[(1, "Spring"), (5, "Winter")]);
    assert_eq!(sections(&heard), [0, 1, 1, 0, 1, 1, 2, 2]);
}

#[test]
fn a_transition_plays_once_on_the_way_in() {
    let s = r#"{"id":"1","name":"Day","bars":2},{"id":"2","name":"Dusk","bars":2},
        {"id":"3","name":"Night","bars":1,"via":"2"},{"name":"Storm","bars":1}"#;
    let mut e = engine(s);
    assert_eq!(
        e.states(),
        ["Day", "Night", "Storm"],
        "Dusk is only a way there"
    );
    let heard = play(&mut e, 7, &[(1, "Night"), (2, "night"), (5, "Day")]);
    assert_eq!(sections(&heard), [0, 0, 1, 1, 2, 2, 0]);
    assert_eq!(heard[2].1, "Night");
    // Another request on the way there.
    let heard = play(&mut engine(s), 5, &[(0, "Night"), (1, "Storm")]);
    assert_eq!(sections(&heard), [0, 1, 3, 3, 3]);
    // Editing on the way still arrives.
    let mut e = engine(s);
    e.request_state("Day");
    e.play(0.0, 1);
    e.request_state("Night");
    let longer = project("states", &s.replacen("\"bars\":2}", "\"bars\":4}", 1));
    for ms in 0..7000 {
        if ms == 3000 {
            e.set_graph(&Project::parse(&longer).unwrap().graph);
        }
        e.poll(ms as f64 / 1000.0);
    }
    assert_eq!(e.position(7.0).section, Some(2));
    // Starting there skips it.
    let mut e = engine(s);
    assert!(e.request_state("Night"));
    assert_eq!(e.state(), Some("Night"));
    assert_eq!(sections(&play(&mut e, 2, &[])), [2, 2]);
}

#[test]
fn the_tempo_moves_over_a_bar() {
    let mut e = engine(r#"{"name":"A","bars":1},{"name":"B","bars":2,"bpm":60}"#);
    e.play(0.0, 1);
    e.poll(0.0);
    e.request_state("B");
    let mut hits = Vec::new();
    for ms in 0..14_000 {
        let t = ms as f64 / 1000.0;
        let on = |m: &componium::MidiMessage| m.bytes[0] & 0xf0 == 0x90;
        hits.extend(e.poll(t).iter().filter(|m| on(m)).map(|_| t));
    }
    let gaps: Vec<f64> = hits.windows(2).map(|w| w[1] - w[0]).collect();
    assert!((gaps[3] - 0.5).abs() < 0.01, "{gaps:?}");
    assert!(
        gaps[4..8].windows(2).all(|w| w[1] > w[0] + 0.05),
        "{gaps:?}"
    );
    assert!(gaps[4] < 0.62 && gaps[7] > 0.85, "{gaps:?}");
    assert!((gaps[8] - 1.0).abs() < 0.01, "{gaps:?}");
}

#[test]
fn a_song_has_no_states() {
    let s = r#"{"name":"A","bars":1},{"name":"B","bars":1,"enter":"end","via":"A"}"#;
    let mut e = Engine::new();
    e.load(&Project::parse(&project("song", s)).unwrap());
    assert!(e.states().is_empty() && e.state().is_none());
    assert!(!e.request_state("B"));
}

#[test]
fn a_player_changes_state() {
    let s = r#"{"name":"Spring","bars":1},{"name":"Winter","bars":1}"#;
    let (mut player, mut renderer) = Player::load(&project("states", s), 48000).unwrap();
    assert_eq!(player.states(), ["Spring", "Winter"]);
    let mut buffer = [0.0; 2048];
    let mut run = |player: &mut Player, seconds: f64| {
        for _ in 0..(seconds * 48000.0 / 1024.0) as usize {
            renderer.render(&mut buffer);
            player.update();
        }
    };
    player.play();
    run(&mut player, 1.0);
    assert_eq!(player.state(), Some("Spring"));
    assert!(player.request_state("winter"));
    run(&mut player, 2.0);
    assert_eq!(player.state(), Some("Winter"));
    // Playing again picks up in the same state.
    player.stop(0.0);
    player.play();
    run(&mut player, 1.0);
    assert_eq!(player.state(), Some("Winter"));
}

/// A note on every beat whose number a Section control sets, gliding over 2 bars.
fn gliding(mode: &str) -> Engine {
    let text = project(
        mode,
        r#"{"name":"A","bars":3},{"name":"B","bars":1},{"name":"C","bars":2}"#,
    )
    .replacen(
        r#""nodes":["#,
        r#""nodes":[{"id":"s","type":"section",
        "params":{"values":"A = 40, B = 80, C = 60","glide":2}},"#,
        1,
    )
    .replacen(
        r#""wires":["#,
        r#""wires":[{"from":{"node":"s","port":"control"},
        "to":{"node":"d","port":"param.note"}},"#,
        1,
    );
    let mut e = Engine::new();
    let report = e.load(&Project::parse(&text).unwrap());
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    e
}

fn note_numbers(e: &mut Engine, bars: usize, requests: &[(usize, &str)]) -> Vec<u8> {
    let mut notes = Vec::new();
    e.play(0.0, 1);
    for ms in 0..bars * 2000 + 30 {
        for (_, name) in requests.iter().filter(|r| ms == r.0 * 2000 + 1000) {
            assert!(e.request_state(name));
        }
        for m in e.poll(ms as f64 / 1000.0) {
            if m.bytes[0] & 0xf0 == 0x90 {
                notes.push(m.bytes[1]);
            }
        }
    }
    e.stop();
    notes
}

#[test]
fn a_section_value_glides_from_the_one_before() {
    // B is one bar long, so its glide goes on through its second pass.
    let notes = note_numbers(&mut gliding("states"), 6, &[(0, "B")]);
    assert_eq!(notes[..4], [40; 4]);
    assert_eq!(
        notes[4..16],
        [40, 45, 50, 55, 60, 65, 70, 75, 80, 80, 80, 80]
    );
    // The same in a song, as played and as exported.
    let mut e = gliding("song");
    let notes = note_numbers(&mut e, 6, &[]);
    let expected = [
        [40; 4],
        [40; 4],
        [40; 4],
        [40, 45, 50, 55],
        [80, 78, 75, 73],
        [70, 68, 65, 63],
    ];
    assert_eq!(notes, expected.concat());
    let exported = e.song_notes(1, true);
    let exported: Vec<u8> = exported[0]
        .notes
        .iter()
        .map(|n| n.pitch.step() as u8)
        .collect();
    assert_eq!(exported, notes);
}

#[test]
fn the_seasons_example_goes_to_winter_through_the_snow() {
    let seasons = include_str!("../../../app/ui/patches/seasons.componium");
    let mut e = Engine::new();
    e.load(&Project::parse(seasons).unwrap());
    assert_eq!(e.states(), ["Spring", "Summer", "Autumn", "Winter"]);
    e.play(0.0, 1);
    let mut names: Vec<String> = Vec::new();
    for ms in 0..60_000 {
        let t = ms as f64 / 1000.0;
        if ms == 26_000 {
            e.request_state("Winter"); // in the second Spring section
        }
        e.poll(t);
        let section = &e.sections()[e.position(t).section.unwrap()];
        let name = format!("{} {}", section.name, section.repeat);
        if names.last() != Some(&name) {
            names.push(name);
        }
    }
    assert_eq!(names, ["Spring 1", "Spring 2", "First snow 1", "Winter 1"]);
}
