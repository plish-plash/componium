//! The node catalog as documents, written from the specs: `NODES.md` ([`markdown`]) for
//! reading and `NODES.json` ([`json`]) for programs. `componium-cli nodes` prints them, and
//! `tests/catalog.rs` checks that the copies in the repository are up to date.

use std::fmt::Write;

use crate::api::specs_json;
use crate::json::Json;
use crate::nodes::specs;
use crate::spec::{
    condition, pinned, NodeSpec, ParamKind, ParamSpec, PortSpec, PortType, PARAM_PORT,
};

const INTRO: &str = "\
# Nodes

Every node kind, with its ports and settings. This file is generated from the node specs, so
don't edit it: run `cargo run -p componium-cli -- nodes > NODES.md` (and `nodes --json >
NODES.json`, the same as data) after changing one. `componium-cli nodes <kind>` prints one node.

";

const FORMAT: &str = "\
In a patch, a node is `{\"id\": \"mel\", \"type\": \"<kind>\", \"x\": 0, \"y\": 0, \"params\": {...}}`, where
`type` is the name in code beside each heading and settings left out have their defaults. A
wire is `{\"from\": {\"node\": \"mel\", \"port\": \"notes\"}, \"to\": {\"node\": \"harp\", \"port\": \"notes\"}}`.

- **Wires** join ports of the same type.";

/// A number as the patch files write it.
fn num(n: f64) -> String {
    Json::Num(n).to_string()
}

/// Help text, with the characters Markdown would read as formatting escaped.
fn prose(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if matches!(c, '*' | '_' | '<' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Text as code inside a table cell.
fn code(text: &str) -> String {
    if text.is_empty() {
        return "empty".into();
    }
    format!("`{}`", text.replace('|', "\\|"))
}

fn ports(ports: &[PortSpec]) -> String {
    let list: Vec<String> = ports
        .iter()
        .map(|p| {
            let optional = if p.optional { ", optional" } else { "" };
            format!("`{}` ({}{optional})", p.name, p.ty.name())
        })
        .collect();
    list.join(", ")
}

/// A setting's values and default, as table cells.
fn values(kind: ParamKind) -> (String, String) {
    match kind {
        ParamKind::Number {
            min,
            max,
            step,
            default,
        } => (
            format!("{} to {}, step {}", num(min), num(max), num(step)),
            num(default),
        ),
        ParamKind::LogNumber { min, max, default } => {
            (format!("{} to {}", num(min), num(max)), num(default))
        }
        ParamKind::Text { default } => ("text".into(), code(default)),
        ParamKind::Choice { options, default } => {
            let options: Vec<String> = options.iter().map(|o| code(o)).collect();
            (options.join(", "), code(default))
        }
        ParamKind::Bool { default } => ("`true`, `false`".into(), format!("`{default}`")),
        ParamKind::MidiPort => ("a MIDI port's name".into(), "empty".into()),
        ParamKind::PitchSet { default } => ("note names".into(), code(default)),
        ParamKind::Data => ("recorded data".into(), "empty".into()),
    }
}

fn setting(spec: &NodeSpec, p: &ParamSpec) -> String {
    let (values, default) = values(p.kind);
    let mut label = prose(p.label);
    if let Some((on, when)) = condition(spec.kind, p.name) {
        let when: Vec<String> = when.iter().map(|v| code(v)).collect();
        let _ = write!(label, " (only when `{on}` is {})", when.join(" or "));
    }
    let auto = match p.automatable(spec) {
        true if pinned(spec.kind, p.name) => "yes, pinned at first",
        true => "yes",
        false => "",
    };
    format!(
        "| `{}` | {label} | {values} | {default} | {auto} |\n",
        p.name
    )
}

/// One node's entry in the catalog.
pub fn node_markdown(spec: &NodeSpec) -> String {
    let mut out = format!(
        "### {} `{}`\n\n{}\n\n",
        spec.title,
        spec.kind,
        prose(spec.help)
    );
    if !spec.inputs.is_empty() {
        let _ = writeln!(out, "- Inputs: {}", ports(spec.inputs));
    }
    if !spec.outputs.is_empty() {
        let _ = writeln!(out, "- Outputs: {}", ports(spec.outputs));
    }
    if !spec.params.is_empty() {
        out.push_str("\n| Setting | Label | Values | Default | Automatable |\n");
        out.push_str("| --- | --- | --- | --- | --- |\n");
        for p in spec.params {
            out.push_str(&setting(spec, p));
        }
    }
    out
}

/// The categories, in the add menu's order.
fn categories() -> Vec<&'static str> {
    let mut categories: Vec<&str> = Vec::new();
    for s in specs() {
        if !categories.contains(&s.category) {
            categories.push(s.category);
        }
    }
    categories
}

fn within(category: &str) -> impl Iterator<Item = &'static NodeSpec> + '_ {
    specs()
        .iter()
        .copied()
        .filter(move |s| s.category == category)
}

/// How nodes and wires are written in a patch, and every node kind in a line each.
pub fn overview() -> String {
    let mut out = FORMAT.to_string();
    for (from, to) in PortType::compatibility() {
        if from != to {
            let _ = write!(
                out,
                " A {} output also feeds a {} input.",
                from.name(),
                to.name()
            );
        }
    }
    let types: Vec<&str> = PortType::all().iter().map(|t| t.name()).collect();
    let _ = write!(
        out,
        " The types are {}. An input takes one wire.\n\
         - **Automatable** settings can follow a control: wire it to the input `{PARAM_PORT}<setting>`,\n  \
         and list the setting in the node's `\"pins\": {{\"params\": [...]}}` to show it in the editor\n  \
         (which does so itself for one that is *pinned at first*, when it adds the node).\n\
         - **Unwired** scale and chord inputs read the patch's `context` node, if it has one\n  \
         (except on `select_*` nodes, and nodes that feed the `context` node).\n",
        types.join(", ")
    );
    out.push('\n');
    for c in categories() {
        let _ = writeln!(out, "**{c}**\n");
        for s in within(c) {
            let _ = writeln!(out, "- `{}`: {}", s.kind, prose(s.summary));
        }
        out.push('\n');
    }
    out
}

/// The whole catalog, by category in the add menu's order.
pub fn markdown() -> String {
    let mut out = format!("{INTRO}{}", overview());
    for c in categories() {
        let _ = write!(out, "## {c}");
        for s in within(c) {
            let _ = write!(out, "\n\n{}", node_markdown(s).trim_end());
        }
        out.push_str("\n\n");
    }
    out.truncate(out.trim_end().len());
    out.push('\n');
    out
}

/// The catalog as JSON: the same as the API's `specs`, with a line for each node.
pub fn json() -> String {
    let specs = specs_json();
    let fields: Vec<String> = specs
        .as_object()
        .iter()
        .map(|(key, value)| {
            if key != "nodes" {
                return format!("\"{key}\":{value}");
            }
            let nodes: Vec<String> = value.as_array().iter().map(Json::to_string).collect();
            format!("\"{key}\":[\n{}\n]", nodes.join(",\n"))
        })
        .collect();
    format!("{{\n{}\n}}\n", fields.join(",\n"))
}
