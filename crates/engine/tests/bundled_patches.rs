//! The examples and song template bundled with the UI (`app/ui/patches`) must load and
//! compile without issues, and the example index must list exactly the example files. The
//! patch in `AUTHORING.md` has to work too.

use std::path::PathBuf;

use componium::json::Json;
use componium::{edit, inspect, project, Engine, Project};

fn patches_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/ui/patches")
}

fn read_json(name: &str) -> Json {
    let path = patches_dir().join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
    Json::parse(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn the_editor_writes_the_format_the_engine_reads() {
    let editor = std::fs::read_to_string(patches_dir().join("../editor.js")).unwrap();
    let line = format!("export const DOC_VERSION = {};", project::VERSION);
    assert!(editor.contains(&line), "editor.js should have: {line}");
}

#[test]
fn every_bundled_patch_compiles_cleanly() {
    let mut files: Vec<String> = std::fs::read_dir(patches_dir())
        .expect("app/ui/patches")
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|f| f.ends_with(".componium"))
        .collect();
    files.sort();
    assert!(files.len() > 1, "found {files:?}");
    for file in &files {
        let json = read_json(file);
        let text = std::fs::read_to_string(patches_dir().join(file)).unwrap();
        assert!(
            text.replace("\r\n", "\n") == project::to_text(&json),
            "{file} isn't laid out as the app saves it (open and save it there)"
        );
        let project = Project::from_json(&json).unwrap_or_else(|e| panic!("{file}: {e}"));
        let mut engine = Engine::new();
        let report = engine.load(&project);
        assert!(report.issues.is_empty(), "{file}: {:?}", report.issues);
    }

    // The index lists every example once, and nothing else but the template is left over.
    let index = read_json("index.json");
    let mut listed: Vec<String> = index
        .as_array()
        .iter()
        .map(|e| {
            assert!(e
                .get("name")
                .and_then(Json::as_str)
                .is_some_and(|n| !n.is_empty()));
            assert!(e.get("description").and_then(Json::as_str).is_some());
            e.get("file")
                .and_then(Json::as_str)
                .expect("file")
                .to_string()
        })
        .collect();
    listed.push("song-template.componium".into());
    listed.sort();
    assert_eq!(listed, files);
}

#[test]
fn the_authoring_guides_examples_have_no_problems() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../AUTHORING.md");
    let guide = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let blocks: Vec<Json> = guide
        .split("```json\n")
        .skip(1)
        .map(|rest| rest.split_once("```").expect("the end of the block").0)
        .map(|block| Json::parse(block).unwrap())
        .collect();
    let [patch, operations] = blocks.as_slice() else {
        panic!("a patch and a list of edits, not {} blocks", blocks.len());
    };
    let edited = edit::apply(patch, operations).unwrap();
    for doc in [patch, &edited] {
        let mut e = Engine::new();
        e.synchronous = true;
        let report = e.load(&Project::from_json(doc).unwrap());
        assert_eq!(inspect::check(&e, &report, 8), Vec::<String>::new());
    }
}
