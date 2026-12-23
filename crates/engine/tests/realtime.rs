//! The audio thread's side of a rack fed through a channel must not allocate or free
//! memory: this plays the bundled patches, with their section changes and an edit now and
//! then, and counts what rendering does.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::PathBuf;

use componium::api::parse_graph;
use componium::json::Json;
use componium::synth::channel::channel;
use componium::{Engine, Player};

/// Counts the calls to the allocator made by each thread.
struct Counting;

thread_local! {
    static CALLS: Cell<u64> = const { Cell::new(0) };
}

fn count() {
    let _ = CALLS.try_with(|c| c.set(c.get() + 1));
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count();
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn rendering_never_touches_the_allocator() {
    const RATE: f64 = 48_000.0;
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/ui/patches");
    let mut played = 0;
    for entry in std::fs::read_dir(dir).expect("app/ui/patches") {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "componium") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let mut json = Json::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        // Short sections, so there are many changes between them.
        shorten_sections(&mut json);
        let doc = parse_graph(&json).unwrap();
        let mut without_last = doc.clone();
        without_last.nodes.pop();

        let mut engine = Engine::new();
        engine.set_graph(&doc);
        engine.play(0.0, 1);
        let (mut sender, mut rack) = channel(RATE as f32);
        let mut out = vec![0.0f32; 2 * 512];
        let (mut peak, mut calls) = (0.0f32, 0);
        for block in 0..(20.0 * RATE / 512.0) as usize {
            let t = block as f64 * 512.0 / RATE;
            match block % 400 {
                // An edit that takes a node away and one that brings it back.
                200 => drop(engine.set_graph(&without_last)),
                210 => drop(engine.set_graph(&doc)),
                // Stop, and play again.
                390 => drop(engine.stop()),
                395 => engine.play(t, 1),
                _ => {}
            }
            engine.poll(t);
            for msg in engine.take_audio() {
                sender.send(msg);
            }
            sender.poll();
            let before = CALLS.get();
            rack.render(t, &mut out);
            calls += CALLS.get() - before;
            peak = out.iter().fold(peak, |m, x| m.max(x.abs()));
        }
        assert_eq!(calls, 0, "{name}: allocator calls while rendering");
        assert!(peak > 0.01 || name.contains("midi"), "{name} is silent");
        played += 1;
    }
    assert!(played > 1);
}

#[test]
fn the_renderer_never_touches_the_allocator() {
    let project = include_str!("../../../app/ui/patches/full-song.componium");
    let (mut player, mut renderer) = Player::load(project, 48_000).unwrap();
    let mut out = vec![0.0f32; 2 * 512];
    let mut calls = 0;
    for block in 0..4000 {
        match block % 1000 {
            10 => player.play(),
            500 => player.set_master_volume(0.5),
            800 => player.stop(0.5),
            _ => {}
        }
        player.update();
        let before = CALLS.get();
        renderer.render(&mut out);
        calls += CALLS.get() - before;
    }
    assert_eq!(calls, 0);
}

/// Makes every section of the arrangement one bar long.
fn shorten_sections(json: &mut Json) {
    fn field<'a>(json: &'a mut Json, name: &str) -> Option<&'a mut Json> {
        match json {
            Json::Obj(fields) => fields.iter_mut().find(|f| f.0 == name).map(|f| &mut f.1),
            _ => None,
        }
    }
    let sections = field(json, "arrangement").and_then(|a| field(a, "sections"));
    if let Some(Json::Arr(sections)) = sections {
        for s in sections {
            if let Some(bars) = field(s, "bars") {
                *bars = Json::Num(1.0);
            }
        }
    }
}
