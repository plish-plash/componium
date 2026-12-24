//! Game parameters, from setting one to the notes and files that follow it.

use componium::inspect::describe;
use componium::{Engine, Player, Project};

/// A drum hit on every beat at 120 bpm whose note number a parameter called "Danger" sets,
/// with more settings for its node.
fn project(node: &str, extra: &str) -> String {
    format!(
        r#"{{"version":2,"bpm":120,{extra}"nodes":[
        {{"id":"p","type":"pattern","params":{{"pattern":"x","step":"1/4"}}}},
        {{"id":"g","type":"game_param","params":{{"name":"Danger","min":20,"max":120{node}}}}},
        {{"id":"d","type":"drum","params":{{}}}},
        {{"id":"o","type":"midi_out","params":{{}}}}],
      "wires":[{{"from":{{"node":"p","port":"rhythm"}},"to":{{"node":"d","port":"rhythm"}}}},
        {{"from":{{"node":"g","port":"control"}},"to":{{"node":"d","port":"param.note"}}}},
        {{"from":{{"node":"d","port":"notes"}},"to":{{"node":"o","port":"notes"}}}}]}}"#
    )
}

fn engine(node: &str, extra: &str) -> Engine {
    let mut e = Engine::new();
    let report = e.load(&Project::parse(&project(node, extra)).unwrap());
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    e
}

/// Plays for `beats`, setting the parameter just after the given beats, and returns each
/// hit's note number.
fn hits(e: &mut Engine, beats: usize, changes: &[(f64, f64)]) -> Vec<u8> {
    let mut hits = Vec::new();
    let mut changes = changes.iter().peekable();
    e.play(0.0, 1);
    for ms in 0..beats * 500 {
        let now = ms as f64 / 1000.0;
        if let Some((_, value)) = changes.next_if(|c| c.0 * 0.5 + 0.2 <= now) {
            assert!(e.set_param("danger", *value));
        }
        for m in e.poll(now) {
            if m.bytes[0] & 0xf0 == 0x90 && m.bytes[2] > 0 {
                hits.push(m.bytes[1]);
            }
        }
    }
    e.stop();
    hits
}

#[test]
fn notes_follow_a_value_set_while_playing() {
    let mut e = engine("", "");
    assert_eq!(
        hits(&mut e, 6, &[(1.0, 1.0), (3.0, 0.5)]),
        [20, 20, 120, 120, 70, 70]
    );
    // It stays as set, and plays from there.
    assert_eq!(e.params().collect::<Vec<_>>(), [("Danger", 0.5)]);
    assert_eq!(hits(&mut e, 2, &[]), [70, 70]);
}

#[test]
fn a_change_can_wait_for_the_bar_and_glide() {
    let mut e = engine(r#","change":"On the bar""#, "");
    assert_eq!(
        hits(&mut e, 6, &[(1.0, 1.0)]),
        [20, 20, 20, 20, 120, 120],
        "on the bar"
    );
    let mut e = engine(r#","change":"On the bar","glide":1"#, "");
    assert_eq!(
        hits(&mut e, 10, &[(1.0, 1.0)]),
        [20, 20, 20, 20, 20, 45, 70, 95, 120, 120]
    );
}

#[test]
fn steps_split_the_range_evenly() {
    let mut e = engine(r#","steps":3"#, "");
    let changes = [
        (0.0, 0.32),
        (1.0, 0.34),
        (2.0, 0.66),
        (3.0, 0.67),
        (4.0, 1.0),
    ];
    assert_eq!(hits(&mut e, 6, &changes), [20, 20, 70, 70, 120, 120]);
}

#[test]
fn values_are_saved_with_the_project() {
    let mut e = engine("", r#""game":{"danger":0.5},"#);
    assert_eq!(hits(&mut e, 1, &[]), [70]);
    // Editing the graph while playing takes its values, without a restart.
    e.set_param("Danger", 0.0);
    e.play(0.0, 1);
    e.poll(0.0);
    let changed = Project::parse(&project("", r#""game":{"danger":1},"#)).unwrap();
    e.set_graph(&changed.graph);
    assert_eq!(e.params().collect::<Vec<_>>(), [("Danger", 1.0)]);
}

/// The note numbers in an export of one bar.
fn exported(e: &Engine) -> Vec<u8> {
    let sinks = e.song_notes(1, true);
    sinks[0]
        .notes
        .iter()
        .map(|n| n.pitch.step() as u8)
        .collect()
}

#[test]
fn exports_and_previews_use_the_latest_value() {
    let mut e = engine("", "");
    let before = (e.preview_key(), exported(&e), describe(&e, 1, 1, None));
    assert!(before.2.contains("game parameter Danger = 0"));
    assert!(e.set_param("DANGER ", 3.0), "names ignore case");
    assert_ne!(e.preview_key(), before.0);
    assert_ne!(exported(&e), before.1);
    assert!(describe(&e, 1, 1, None).contains("game parameter Danger = 1"));
    let key = e.preview_key();
    e.set_param("danger", 1.0);
    assert_eq!(e.preview_key(), key, "nothing changed");
}

#[test]
fn names_come_from_every_node_and_section() {
    let mut e = engine(
        "",
        r#""arrangement":{"sections":[{"name":"A","bars":1},
           {"name":"B","bars":1,"overrides":{"g":{"name":"Weather"}}}]},"#,
    );
    let names: Vec<_> = e.params().map(|p| p.0.to_string()).collect();
    assert_eq!(names, ["Danger", "Weather"]);
    assert!(e.set_param("weather", 1.0));
    assert!(!e.set_param("nothing", 1.0));
    assert_eq!(hits(&mut e, 8, &[]), [20, 20, 20, 20, 120, 120, 120, 120]);
}

#[test]
fn a_player_sets_parameters() {
    let text = include_str!("../../../app/ui/patches/game-loop.componium").replacen(
        r#""nodes": ["#,
        r#""nodes": [{"id":"gp","type":"game_param","params":{"name":"Danger"}},"#,
        1,
    );
    let (mut player, _renderer) = Player::load(&text, 48000).unwrap();
    assert!(player.set_param("danger", 0.5));
    assert!(player.set_param("danger", f32::NAN), "ignored");
    assert!(!player.set_param("dagner", 0.5));
    assert!(player.params().any(|p| p == ("Danger", 0.5)));
}
