//! Reading project documents: groups (subgraphs) are flattened into one graph, and the
//! arrangement's sections are read alongside.
//!
//! A group node carries its own graph: `{id, type: "group", title, graph: {nodes, wires,
//! inputs: [{name, type}], outputs: [{name, type}]}}`. Inside it, wires to and from the
//! pseudo-nodes `@in` and `@out` connect the group's ports. Flattening gives inner nodes
//! ids of the form `group/inner` (nested groups add more levels), so issues, previews,
//! section overrides and audio modules all address inner nodes by that path.

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::graph::{Enter, GraphDoc, NodeDoc, SectionDoc, WireDoc};
use crate::json::Json;
use crate::spec::ParamValue;

/// The pseudo-node whose outputs are a group's inputs.
pub const GROUP_IN: &str = "@in";
/// The pseudo-node whose inputs are a group's outputs.
pub const GROUP_OUT: &str = "@out";

/// Groups can nest; this guards against runaway documents.
const MAX_DEPTH: usize = 16;

/// The project format this reads: `DOC_VERSION` in `app/ui/editor.js`, which also upgrades
/// older documents when the app opens them.
pub const VERSION: u32 = 2;

/// The song tempo of a project that doesn't set one.
const DEFAULT_BPM: f64 = 110.0;

/// A project file: everything it takes to play it as the app does.
#[derive(Clone, Debug, Default)]
pub struct Project {
    pub graph: GraphDoc,
    /// The song tempo (sections can set their own).
    pub bpm: f64,
    /// The seed every playback uses, when the project's randomness is locked.
    pub seed: Option<u64>,
}

impl Project {
    /// Reads the text of a `.componium` file.
    pub fn parse(text: &str) -> Result<Project, String> {
        Project::from_json(&Json::parse(text)?)
    }

    /// Reads a project document. Unlike [`parse_project`], which also takes the editor's
    /// working documents, it must be a whole project in the current format (a document
    /// without a version is taken as current, as in the editor).
    pub fn from_json(doc: &Json) -> Result<Project, String> {
        if !matches!(doc.get("nodes"), Some(Json::Arr(_))) {
            return Err("not a Componium project (it has no list of nodes)".into());
        }
        if let Some(version) = doc.get("version") {
            let v = version
                .as_f64()
                .ok_or("the project's version isn't a number")?;
            if v > VERSION as f64 {
                return Err(format!(
                    "the project was saved by a newer version of Componium \
                     (format {v}; this reads format {VERSION})"
                ));
            }
            if v < VERSION as f64 {
                return Err(format!(
                    "the project was saved by an older version of Componium (format {v}; \
                     this reads format {VERSION}): open it in the app and save it again"
                ));
            }
        }
        let random = doc.get("random");
        let locked = random.and_then(|r| r.get("lock")) == Some(&Json::Bool(true));
        let seed = random.and_then(|r| r.get("seed")).and_then(Json::as_f64);
        Ok(Project {
            graph: parse_project(doc)?,
            bpm: doc
                .get("bpm")
                .and_then(Json::as_f64)
                .map_or(DEFAULT_BPM, |b| b.clamp(20.0, 400.0)),
            seed: locked.then(|| seed.unwrap_or(0.0).max(0.0) as u64),
        })
    }
}

/// The text of a project file: one line for each node, wire and section, so that files are
/// short and their diffs show what changed. Groups are spread over lines, as the project is.
pub fn to_text(doc: &Json) -> String {
    let mut out = String::new();
    write_lines(&mut out, doc, 0);
    out.push('\n');
    out
}

/// Writes an object with each field on a line of its own.
fn write_lines(out: &mut String, object: &Json, depth: usize) {
    let fields = object.as_object();
    if fields.is_empty() {
        let _ = write!(out, "{object:#}");
        return;
    }
    let pad = "  ".repeat(depth + 1);
    out.push('{');
    for (i, (key, value)) in fields.iter().enumerate() {
        let comma = if i > 0 { "," } else { "" };
        let _ = write!(out, "{comma}\n{pad}{:#}: ", Json::str(key.as_str()));
        match key.as_str() {
            "graph" | "arrangement" => write_lines(out, value, depth + 1),
            "nodes" | "wires" | "sections" if !value.as_array().is_empty() => {
                out.push('[');
                for (i, item) in value.as_array().iter().enumerate() {
                    let comma = if i > 0 { "," } else { "" };
                    let _ = write!(out, "{comma}\n{pad}  ");
                    if item.get("graph").is_some() {
                        write_lines(out, item, depth + 2);
                    } else {
                        let _ = write!(out, "{item:#}");
                    }
                }
                let _ = write!(out, "\n{pad}]");
            }
            _ => {
                let _ = write!(out, "{value:#}");
            }
        }
    }
    let _ = write!(out, "\n{}}}", "  ".repeat(depth));
}

/// Reads a project's graph, arrangement and game parameters: `{nodes, wires, arrangement?:
/// {mode?: "states", sections: [...]}, game?: {name: value}}`. Positions, titles
/// and other editor fields are ignored.
pub fn parse_project(doc: &Json) -> Result<GraphDoc, String> {
    let mut parts = HashMap::new();
    let level = flatten(doc, "", None, &mut parts, 0)?;
    // Wires left touching @in/@out at the top level lead nowhere.
    let wires = level
        .wires
        .into_iter()
        .filter(|w| !is_io(&w.from_node) && !is_io(&w.to_node))
        .collect();
    let arrangement = doc.get("arrangement");
    let list = arrangement
        .and_then(|a| a.get("sections"))
        .map_or(&[][..], Json::as_array);
    // Sections name each other by id. One that is gone counts as none.
    let index = |s: &Json, field: &str| {
        let id = s.get(field).and_then(Json::as_str)?;
        list.iter()
            .position(|o| o.get("id").and_then(Json::as_str) == Some(id))
    };
    let mut sections = Vec::new();
    for (i, s) in list.iter().enumerate() {
        sections.push(SectionDoc {
            then: index(s, "then").filter(|&t| t != i),
            via: index(s, "via").filter(|&v| v != i),
            ..parse_section(s)?
        });
    }
    let mode = arrangement.and_then(|a| a.get("mode"));
    let states = mode.and_then(Json::as_str) == Some("states");
    let game = doc
        .get("game")
        .map(Json::as_object)
        .unwrap_or(&[])
        .iter()
        .filter_map(|(name, v)| Some((name.clone(), v.as_f64()?.clamp(0.0, 1.0))))
        .collect();
    Ok(GraphDoc {
        nodes: level.nodes,
        wires,
        sections,
        states,
        parts,
        game,
    })
}

fn is_io(id: &str) -> bool {
    id == GROUP_IN || id == GROUP_OUT
}

pub(crate) fn param_value(v: &Json) -> Option<ParamValue> {
    match v {
        Json::Num(x) => Some(ParamValue::Number(*x)),
        Json::Str(s) => Some(ParamValue::Text(s.clone())),
        Json::Bool(b) => Some(ParamValue::Bool(*b)),
        _ => None,
    }
}

fn parse_section(s: &Json) -> Result<SectionDoc, String> {
    let name = s
        .get("name")
        .and_then(Json::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let bars = s.get("bars").and_then(Json::as_f64).unwrap_or(4.0).round();
    if !(1.0..=999.0).contains(&bars) {
        return Err(format!("section '{name}' needs 1 to 999 bars"));
    }
    let bpm = s
        .get("bpm")
        .and_then(Json::as_f64)
        .filter(|b| *b > 0.0)
        .map(|b| b.clamp(20.0, 400.0));
    let enter = match s.get("enter") {
        Some(Json::Str(e)) if e == "end" => Enter::End,
        Some(Json::Num(bars)) if *bars >= 1.0 => Enter::Bars(*bars as u32),
        _ => Enter::default(),
    };
    let mut overrides = Vec::new();
    for (node, params) in s.get("overrides").map(Json::as_object).unwrap_or(&[]) {
        for (param, value) in params.as_object() {
            if let Some(v) = param_value(value) {
                overrides.push((node.clone(), param.clone(), v));
            }
        }
    }
    overrides.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    Ok(SectionDoc {
        name,
        bars: bars as u32,
        bpm,
        overrides,
        enter,
        ..Default::default()
    })
}

/// One level of the document after its groups are spliced in. Wires may still touch
/// `@in`/`@out`, which the level above resolves.
struct Level {
    nodes: Vec<NodeDoc>,
    wires: Vec<WireDoc>,
}

/// Where a group output gets its value.
#[derive(Clone)]
enum Source {
    Node(String, String),
    /// Straight from one of the group's own inputs.
    Input(String),
}

#[derive(Default)]
struct GroupPorts {
    /// Group input → the inner inputs it feeds.
    targets: HashMap<String, Vec<(String, String)>>,
    /// Group output → where its value comes from.
    sources: HashMap<String, Source>,
}

fn flatten(
    g: &Json,
    prefix: &str,
    part: Option<&str>,
    parts: &mut HashMap<String, String>,
    depth: usize,
) -> Result<Level, String> {
    if depth > MAX_DEPTH {
        return Err("groups are nested too deeply".into());
    }
    let mut nodes = Vec::new();
    let mut inner_wires = Vec::new();
    let mut groups: HashMap<String, GroupPorts> = HashMap::new();

    for n in g.get("nodes").map(Json::as_array).unwrap_or(&[]) {
        let local = n
            .get("id")
            .and_then(Json::as_str)
            .ok_or("node without an id")?;
        if local.contains('/') || is_io(local) {
            return Err(format!("node id '{local}' is reserved"));
        }
        let id = format!("{prefix}{local}");
        let kind = n
            .get("type")
            .and_then(Json::as_str)
            .ok_or("node without a type")?;
        if kind == "group" {
            let title = n.get("title").and_then(Json::as_str).unwrap_or("Group");
            let inner = n
                .get("graph")
                .filter(|g| matches!(g, Json::Obj(_)))
                .ok_or_else(|| format!("the group '{title}' ({id}) has no contents"))?;
            let level = flatten(
                inner,
                &format!("{id}/"),
                part.or(Some(title)),
                parts,
                depth + 1,
            )?;
            let mut ports = GroupPorts::default();
            for w in level.wires {
                match (w.from_node.as_str(), w.to_node.as_str()) {
                    (GROUP_IN, GROUP_OUT) => {
                        ports.sources.insert(w.to_port, Source::Input(w.from_port));
                    }
                    (GROUP_IN, _) => ports
                        .targets
                        .entry(w.from_port)
                        .or_default()
                        .push((w.to_node, w.to_port)),
                    (_, GROUP_OUT) => {
                        ports
                            .sources
                            .insert(w.to_port, Source::Node(w.from_node, w.from_port));
                    }
                    _ => inner_wires.push(w),
                }
            }
            nodes.extend(level.nodes);
            groups.insert(id, ports);
            continue;
        }
        let mut params = HashMap::new();
        for (k, v) in n.get("params").map(Json::as_object).unwrap_or(&[]) {
            if let Some(value) = param_value(v) {
                params.insert(k.clone(), value);
            }
        }
        if let Some(part) = part {
            parts.insert(id.clone(), part.to_string());
        }
        nodes.push(NodeDoc {
            id,
            kind: kind.to_string(),
            params,
        });
    }

    // This level's wires, with node ids prefixed (but not @in/@out).
    let name = |id: &str| {
        if is_io(id) {
            id.to_string()
        } else {
            format!("{prefix}{id}")
        }
    };
    let mut wires = Vec::new();
    for w in g.get("wires").map(Json::as_array).unwrap_or(&[]) {
        let end = |key: &str| -> Option<(String, String)> {
            let e = w.get(key)?;
            Some((
                name(e.get("node")?.as_str()?),
                e.get("port")?.as_str()?.to_string(),
            ))
        };
        let (Some((from_node, from_port)), Some((to_node, to_port))) = (end("from"), end("to"))
        else {
            return Err("malformed wire".into());
        };
        wires.push(WireDoc {
            from_node,
            from_port,
            to_node,
            to_port,
        });
    }

    // Resolve wires that touch groups into wires between real nodes.
    let mut out = inner_wires;
    for w in &wires {
        let sources = resolve(&w.from_node, &w.from_port, &groups, &wires, 0);
        let targets = match groups.get(&w.to_node) {
            Some(ports) => ports.targets.get(&w.to_port).cloned().unwrap_or_default(),
            None => vec![(w.to_node.clone(), w.to_port.clone())],
        };
        for (from_node, from_port) in &sources {
            for (to_node, to_port) in &targets {
                out.push(WireDoc {
                    from_node: from_node.clone(),
                    from_port: from_port.clone(),
                    to_node: to_node.clone(),
                    to_port: to_port.clone(),
                });
            }
        }
    }
    Ok(Level { nodes, wires: out })
}

/// The real output behind `(node, port)`, following group outputs through pass-throughs.
fn resolve(
    node: &str,
    port: &str,
    groups: &HashMap<String, GroupPorts>,
    wires: &[WireDoc],
    depth: usize,
) -> Vec<(String, String)> {
    let Some(ports) = groups.get(node) else {
        return vec![(node.to_string(), port.to_string())];
    };
    if depth > MAX_DEPTH {
        return Vec::new();
    }
    match ports.sources.get(port) {
        Some(Source::Node(n, p)) => vec![(n.clone(), p.clone())],
        Some(Source::Input(input)) => wires
            .iter()
            .filter(|w| w.to_node == node && &w.to_port == input)
            .flat_map(|w| resolve(&w.from_node, &w.from_port, groups, wires, depth + 1))
            .collect(),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{EvalContext, Graph};
    use componium_theory::Meter;

    fn parse(text: &str) -> GraphDoc {
        parse_project(&Json::parse(text).unwrap()).unwrap()
    }

    #[test]
    fn groups_flatten_into_one_graph() {
        // Scale → [group: (in) → Degree sequencer → (out)] → MIDI out, with a pattern inside the group.
        let doc = parse(
            r#"{"nodes":[
              {"id":"s","type":"scale","params":{"root":"D"}},
              {"id":"g","type":"group","title":"Lead","graph":{
                 "inputs":[{"name":"key","type":"scale"}],"outputs":[{"name":"notes","type":"notes"}],
                 "nodes":[{"id":"p","type":"pattern","params":{"pattern":"x","step":"1/4"}},{"id":"a","type":"sequencer","params":{"degrees":"1 2 3 4"}}],
                 "wires":[{"from":{"node":"@in","port":"key"},"to":{"node":"a","port":"scale"}},
                          {"from":{"node":"p","port":"rhythm"},"to":{"node":"a","port":"rhythm"}},
                          {"from":{"node":"a","port":"notes"},"to":{"node":"@out","port":"notes"}}]}},
              {"id":"o","type":"midi_out","params":{}}],
             "wires":[{"from":{"node":"s","port":"scale"},"to":{"node":"g","port":"key"}},
                      {"from":{"node":"g","port":"notes"},"to":{"node":"o","port":"notes"}}]}"#,
        );
        let ids: Vec<&str> = doc.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["s", "g/p", "g/a", "o"]);
        assert_eq!(doc.wires.len(), 3);
        assert_eq!(doc.parts.get("g/a").map(String::as_str), Some("Lead"));
        let g = Graph::compile(&doc);
        assert!(g.issues().is_empty(), "{:?}", g.issues());
        let out = g.evaluate(&EvalContext::new(
            0,
            Meter::COMMON.ticks_per_bar(),
            Meter::COMMON,
            0,
        ));
        assert_eq!(out[0].notes.len(), 4);
        assert_eq!(out[0].notes[0].pitch.to_string(), "D4");
    }

    #[test]
    fn nested_groups_and_pass_through() {
        // outer group: (in) → inner group (in → out, a pass-through) → (out).
        let doc = parse(
            r#"{"nodes":[
              {"id":"c","type":"chord","params":{"symbol":"Am"}},
              {"id":"g","type":"group","graph":{"nodes":[
                 {"id":"h","type":"group","graph":{"nodes":[],"wires":[
                    {"from":{"node":"@in","port":"x"},"to":{"node":"@out","port":"y"}}]}}],
                 "wires":[{"from":{"node":"@in","port":"a"},"to":{"node":"h","port":"x"}},
                          {"from":{"node":"h","port":"y"},"to":{"node":"@out","port":"b"}}]}},
              {"id":"pc","type":"play_chords","params":{}}],
             "wires":[{"from":{"node":"c","port":"chord"},"to":{"node":"g","port":"a"}},
                      {"from":{"node":"g","port":"b"},"to":{"node":"pc","port":"chords"}}]}"#,
        );
        assert_eq!(doc.nodes.len(), 2);
        assert_eq!(doc.wires.len(), 1);
        assert_eq!(doc.wires[0].from_node, "c");
        assert_eq!(doc.wires[0].to_node, "pc");
    }

    #[test]
    fn projects_carry_their_tempo_and_seed() {
        let p = Project::parse(
            r#"{"version":2,"bpm":96,"random":{"lock":true,"seed":1234},"nodes":[],"wires":[]}"#,
        )
        .unwrap();
        assert_eq!((p.bpm, p.seed), (96.0, Some(1234)));
        // Without them: the editor's default tempo, and fresh randomness.
        let p = Project::parse(r#"{"nodes":[]}"#).unwrap();
        assert_eq!((p.bpm, p.seed), (110.0, None));
        let p = Project::parse(r#"{"random":{"lock":false,"seed":5},"nodes":[]}"#).unwrap();
        assert_eq!(p.seed, None);

        let mut e = crate::Engine::new();
        let locked = r#"{"bpm":96,"random":{"lock":true,"seed":1234},"nodes":[]}"#;
        e.load(&Project::parse(locked).unwrap());
        assert_eq!((e.bpm(), e.salt(), e.random_locked()), (96.0, 1234, true));
        e.play(0.0, 99);
        e.stop();
        e.play(1.0, 100);
        assert_eq!(e.salt(), 1234, "the same every time");
    }

    #[test]
    fn unreadable_projects_say_why() {
        let error = |text| Project::parse(text).unwrap_err();
        assert!(error(r#"{"version":3,"nodes":[]}"#).contains("newer version"));
        assert!(error(r#"{"version":1,"nodes":[]}"#).contains("older version"));
        assert!(error(r#"{"version":"x","nodes":[]}"#).contains("isn't a number"));
        assert!(error(r#"{"group":{}}"#).contains("not a Componium project"));
        assert!(error("[]").contains("not a Componium project"));
        let hollow = r#"{"nodes":[{"id":"g","type":"group","title":"Lead"}]}"#;
        assert_eq!(error(hollow), "the group 'Lead' (g) has no contents");
    }

    #[test]
    fn states_name_each_other_by_id() {
        let doc = parse(
            r#"{"nodes":[],"arrangement":{"mode":"states","sections":[
              {"id":"a","name":"Spring","bars":4,"then":"b"},
              {"id":"b","name":"Spring","bars":4,"then":"gone","enter":8},
              {"id":"c","name":"Winter","bars":4,"then":"c","enter":"end","via":"a"}]}}"#,
        );
        assert!(doc.states);
        let s = &doc.sections;
        assert_eq!(
            (s[0].then, s[0].enter, s[0].via),
            (Some(1), Enter::Bars(1), None)
        );
        assert_eq!((s[1].then, s[1].enter), (None, Enter::Bars(8)));
        assert_eq!(
            (s[2].then, s[2].enter, s[2].via),
            (None, Enter::End, Some(0))
        );
        assert!(!parse(r#"{"nodes":[],"arrangement":{"sections":[]}}"#).states);
    }

    #[test]
    fn sections_and_overrides() {
        let doc = parse(
            r#"{"nodes":[],"wires":[],"arrangement":{"sections":[
              {"name":"Intro","bars":4},
              {"name":"B","bars":8,"bpm":140,"overrides":{"g/p":{"pattern":"xx"},"s":{"root":"G"}}}]}}"#,
        );
        assert_eq!(doc.sections.len(), 2);
        assert_eq!(doc.sections[1].bpm, Some(140.0));
        assert_eq!(doc.sections[1].overrides[0].0, "g/p");
        assert_eq!(doc.sections[1].overrides[1].2, ParamValue::Text("G".into()));
        assert!(parse_project(
            &Json::parse(r#"{"arrangement":{"sections":[{"name":"x","bars":0}]}}"#).unwrap()
        )
        .is_err());
    }
}
