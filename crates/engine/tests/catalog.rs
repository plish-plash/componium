//! `NODES.md` and `NODES.json` must match the node specs they are generated from.

use componium::api::specs_json;
use componium::catalog;
use componium::json::Json;

fn assert_current(name: &str, args: &str, expected: &str) {
    let path = format!("{}/../../{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        text == expected,
        "{name} is out of date: run `cargo run -p componium-cli -- {args} > {name}`"
    );
}

#[test]
fn the_catalog_files_are_up_to_date() {
    assert_current("NODES.md", "nodes", &catalog::markdown());
    assert_current("NODES.json", "nodes --json", &catalog::json());
}

#[test]
fn the_json_catalog_is_the_specs() {
    assert_eq!(Json::parse(&catalog::json()).unwrap(), specs_json());
}
