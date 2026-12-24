//! Edit operations on a project document, for AI agents and other programs.
//!
//! [`apply`] takes a document and a list of operations and returns the changed document. It
//! is all or nothing, and strict: a wrong name, value or port type is refused with a reason,
//! where the engine would play on without it. Follow-on changes are made as the editor makes
//! them (removing a node removes its wires and section overrides, say), and new nodes are
//! placed beside what they are wired to (see [`mod@layout`]).
//!
//! Each operation is an object with an `op` (optional fields have a `?`):
//!
//! ```text
//! add_node        type, id?, params?, x?, y?
//! remove_node     node
//! wire            from, to              replaces the wire already into that input
//! unwire          to
//! set             node, params, section?   null goes back to the default, or to the song's
//! group           nodes, id?, title?
//! ungroup         node
//! remove_port     port
//! add_section     name, bars?, bpm?, copy?, after?, then?, enter?, via?
//! set_section     section, name?, bars?, bpm?, after?, then?, enter?, via?
//! remove_section  section
//! set_song        bpm?, mode?, seed?, game?
//! ```
//!
//! Nodes are named by their path (`drums/k`) and ports as `drums/k.rhythm`; `param.cutoff` is
//! the input that automates a setting. A wire into or out of a group makes the group ports it
//! needs. Sections are named as [`crate::inspect::describe`] names them (`A`, then `A#2` for
//! the second A), or by id.

mod layout;
mod whole;

use crate::graph::section_key;
use crate::inspect::setting_problem;
use crate::json::Json;
use crate::nodes::{spec_for, specs};
use crate::project::{param_value, parse_project, Project, GROUP_IN, GROUP_OUT};
use crate::spec::{pinned, NodeSpec, PortType, PARAM_PORT};

type Result<T> = std::result::Result<T, String>;

/// The order fields are written in, for objects the operations add fields to.
const DOC_FIELDS: &[&str] = &[
    "version",
    "bpm",
    "clockPort",
    "clockInPort",
    "noteInPort",
    "random",
    "game",
    "nodes",
    "wires",
    "arrangement",
];
const NODE_FIELDS: &[&str] = &["id", "type", "title", "x", "y", "params", "pins", "graph"];
const GRAPH_FIELDS: &[&str] = &[
    "nodes", "wires", "exposed", "labels", "inputs", "outputs", "io",
];
const SECTION_FIELDS: &[&str] = &[
    "id",
    "name",
    "bars",
    "bpm",
    "overrides",
    "then",
    "enter",
    "via",
];
const ARRANGEMENT_FIELDS: &[&str] = &["mode", "sections"];

/// The project document `doc` after `ops`, a list of operations. Fails, naming the
/// operation, if any of them can't be done.
pub fn apply(doc: &Json, ops: &Json) -> Result<Json> {
    let Json::Arr(ops) = ops else {
        return Err("the operations should be a list, such as [{\"op\": \"wire\", ...}]".into());
    };
    // Everything below can rely on the document being well formed.
    Project::from_json(doc)?;
    let mut doc = doc.clone();
    for (i, op) in ops.iter().enumerate() {
        let name = op.get("op").and_then(Json::as_str).unwrap_or("?");
        run(&mut doc, op).map_err(|e| format!("operation {} ({name}): {e}", i + 1))?;
    }
    layout::place_new(&mut doc);
    Project::from_json(&doc)?;
    Ok(doc)
}

/// The project document `doc` with a place for every node that has none, or no place that is
/// two numbers: beside what it is wired to, or laid out as a whole in a graph without any.
pub fn lay_out(doc: &Json) -> Json {
    let mut doc = doc.clone();
    layout::place_new(&mut doc);
    doc
}

type Action = fn(&mut Json, &Op) -> Result<()>;

fn run(doc: &mut Json, op: &Json) -> Result<()> {
    let name = op
        .get("op")
        .and_then(Json::as_str)
        .ok_or("each operation is an object with an 'op'")?;
    let (action, fields): (Action, &[&str]) = match name {
        "add_node" => (add_node, &["type", "id", "params", "x", "y"]),
        "remove_node" => (remove_node, &["node"]),
        "wire" => (wire, &["from", "to"]),
        "unwire" => (unwire, &["to"]),
        "set" => (set, &["node", "params", "section"]),
        "group" => (group, &["nodes", "id", "title"]),
        "ungroup" => (ungroup, &["node"]),
        "remove_port" => (remove_port, &["port"]),
        "add_section" => (
            add_section,
            &[
                "name", "bars", "bpm", "copy", "after", "then", "enter", "via",
            ],
        ),
        "set_section" => (
            set_section,
            &[
                "section", "name", "bars", "bpm", "after", "then", "enter", "via",
            ],
        ),
        "remove_section" => (remove_section, &["section"]),
        "set_song" => (set_song, &["bpm", "mode", "seed", "game"]),
        _ => {
            return Err(
                "no such operation, only add_node, remove_node, wire, unwire, set, group, \
                 ungroup, remove_port, add_section, set_section, remove_section, set_song"
                    .into(),
            )
        }
    };
    if let Some((unknown, _)) = op
        .as_object()
        .iter()
        .find(|(k, _)| k != "op" && !fields.contains(&k.as_str()))
    {
        return Err(format!(
            "it has no field '{unknown}', only {}",
            fields.join(", ")
        ));
    }
    action(doc, &Op(op))
}

/// The fields of an operation.
struct Op<'a>(&'a Json);

impl<'a> Op<'a> {
    fn get(&self, name: &str) -> Option<&'a Json> {
        self.0.get(name)
    }

    fn text(&self, name: &str) -> Result<&'a str> {
        self.optional_text(name)?
            .ok_or_else(|| format!("missing '{name}'"))
    }

    fn optional_text(&self, name: &str) -> Result<Option<&'a str>> {
        match self.get(name) {
            None => Ok(None),
            Some(Json::Str(s)) => Ok(Some(s)),
            Some(_) => Err(format!("'{name}' should be text")),
        }
    }

    fn object(&self, name: &str) -> Result<&'a [(String, Json)]> {
        match self.get(name) {
            None => Ok(&[]),
            Some(Json::Obj(fields)) => Ok(fields),
            Some(_) => Err(format!("'{name}' should be an object")),
        }
    }
}

// ---- The document ----------------------------------------------------------------------

/// Sets a field of an object, putting a new one where `order` has it.
fn put(object: &mut Json, key: &str, value: Json, order: &[&str]) {
    if let Some(old) = object.get_mut(key) {
        *old = value;
        return;
    }
    let Json::Obj(fields) = object else { return };
    let rank = |k: &str| order.iter().position(|o| *o == k);
    let at = fields
        .iter()
        .position(|(k, _)| rank(k) > rank(key))
        .unwrap_or(fields.len());
    fields.insert(at, (key.to_string(), value));
}

fn remove(object: &mut Json, key: &str) {
    if let Json::Obj(fields) = object {
        fields.retain(|(k, _)| k != key);
    }
}

/// The list in field `key`, added if missing.
fn list<'a>(object: &'a mut Json, key: &str, order: &[&str]) -> &'a mut Vec<Json> {
    if !matches!(object.get(key), Some(Json::Arr(_))) {
        put(object, key, Json::Arr(Vec::new()), order);
    }
    match object.get_mut(key) {
        Some(Json::Arr(items)) => items,
        _ => unreachable!("just added"),
    }
}

/// The object in field `key`, added if missing.
fn object<'a>(parent: &'a mut Json, key: &str, order: &[&str]) -> &'a mut Json {
    if !matches!(parent.get(key), Some(Json::Obj(_))) {
        put(parent, key, Json::Obj(Vec::new()), order);
    }
    parent.get_mut(key).expect("just added")
}

fn items<'a>(object: &'a Json, key: &str) -> &'a [Json] {
    object.get(key).map_or(&[], Json::as_array)
}

fn text<'a>(object: &'a Json, key: &str) -> &'a str {
    object.get(key).and_then(Json::as_str).unwrap_or("")
}

fn number(object: &Json, key: &str) -> f64 {
    object.get(key).and_then(Json::as_f64).unwrap_or(0.0)
}

fn find<'a>(graph: &'a Json, id: &str) -> Option<&'a Json> {
    items(graph, "nodes").iter().find(|n| text(n, "id") == id)
}

fn is_group(node: &Json) -> bool {
    text(node, "type") == "group"
}

/// A path split into the group it is in ("" for the song itself) and its last part.
fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn join(group: &str, id: &str) -> String {
    if group.is_empty() {
        id.to_string()
    } else {
        format!("{group}/{id}")
    }
}

/// The graph inside the group at `path`, or the song's own for "".
fn graph<'a>(doc: &'a Json, path: &str) -> Result<&'a Json> {
    let mut g = doc;
    for id in path.split('/').filter(|p| !p.is_empty()) {
        g = find(g, id)
            .and_then(|n| n.get("graph"))
            .ok_or_else(|| format!("no group '{path}'"))?;
    }
    Ok(g)
}

fn graph_mut<'a>(doc: &'a mut Json, path: &str) -> Result<&'a mut Json> {
    let mut g = doc;
    for id in path.split('/').filter(|p| !p.is_empty()) {
        let nodes = list(g, "nodes", GRAPH_FIELDS);
        g = nodes
            .iter_mut()
            .find(|n| text(n, "id") == id)
            .and_then(|n| n.get_mut("graph"))
            .ok_or_else(|| format!("no group '{path}'"))?;
    }
    Ok(g)
}

/// The paths of every node, groups included.
fn paths(graph: &Json, prefix: &str, out: &mut Vec<String>) {
    for n in items(graph, "nodes") {
        let path = join(prefix, text(n, "id"));
        if let Some(inner) = n.get("graph").filter(|_| is_group(n)) {
            paths(inner, &path, out);
        }
        out.push(path);
    }
}

/// The node at `path`. An error suggests nodes of that name in groups.
fn node<'a>(doc: &'a Json, path: &str) -> Result<&'a Json> {
    let (group, id) = split(path);
    if let Some(n) = graph(doc, group).ok().and_then(|g| find(g, id)) {
        return Ok(n);
    }
    let mut all = Vec::new();
    paths(doc, "", &mut all);
    all.retain(|p| split(p).1 == id);
    Err(match all.as_slice() {
        [] => format!("no node '{path}'"),
        found => format!("no node '{path}' (there is {})", found.join(", ")),
    })
}

fn node_mut<'a>(doc: &'a mut Json, path: &str) -> Result<&'a mut Json> {
    node(doc, path)?;
    let (group, id) = split(path);
    list(graph_mut(doc, group)?, "nodes", GRAPH_FIELDS)
        .iter_mut()
        .find(|n| text(n, "id") == id)
        .ok_or_else(|| format!("no node '{path}'"))
}

fn node_spec(n: &Json) -> Result<&'static NodeSpec> {
    let kind = text(n, "type");
    spec_for(kind).ok_or_else(|| format!("no node type '{kind}'"))
}

/// Calls `f` with the overrides of each section.
fn each_overrides(doc: &mut Json, mut f: impl FnMut(&mut Vec<(String, Json)>)) {
    let sections = doc
        .get_mut("arrangement")
        .and_then(|a| a.get_mut("sections"));
    if let Some(Json::Arr(sections)) = sections {
        for s in sections {
            if let Some(Json::Obj(overrides)) = s.get_mut("overrides") {
                f(overrides);
            }
        }
    }
}

/// `path` with `from` at its start changed to `to`, if it is that node or one inside it.
fn moved(path: &str, from: &str, to: &str) -> Option<String> {
    let rest = path.strip_prefix(from)?;
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{to}{rest}"))
}

/// Moves a node's section overrides when its path changes.
fn move_overrides(doc: &mut Json, moves: &[(String, String)]) {
    each_overrides(doc, |overrides| {
        for (path, _) in overrides.iter_mut() {
            if let Some(fresh) = moves.iter().find_map(|(a, b)| moved(path, a, b)) {
                *path = fresh;
            }
        }
    });
}

// ---- Nodes and settings ----------------------------------------------------------------

/// The first of `n1`, `n2`... above those in use, as the editor numbers new nodes.
fn next_id(graph: &Json) -> String {
    let used = |n: &Json| text(n, "id").strip_prefix('n')?.parse::<u32>().ok();
    let max = items(graph, "nodes").iter().filter_map(used).max();
    format!("n{}", max.unwrap_or(0) + 1)
}

fn check_id(id: &str) -> Result<()> {
    let ok = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if id.is_empty() || !id.chars().all(ok) {
        return Err(format!(
            "'{id}' can't be an id: use letters, digits, _ and -"
        ));
    }
    Ok(())
}

/// Checks one setting for a node.
fn check_setting(spec: &NodeSpec, name: &str, value: &Json) -> Result<()> {
    if !spec.params.iter().any(|p| p.name == name) {
        let names: Vec<&str> = spec.params.iter().map(|p| p.name).collect();
        return Err(format!(
            "{} has no setting '{name}'{}",
            spec.kind,
            only(&names)
        ));
    }
    if *value == Json::Null {
        return Ok(());
    }
    let value = param_value(value)
        .ok_or_else(|| format!("{name} should be a number, text, true or false"))?;
    setting_problem(spec, name, &value).map_or(Ok(()), Err)
}

/// ", only a, b", or nothing without names.
fn only(names: &[&str]) -> String {
    if names.is_empty() {
        " (it has none)".into()
    } else {
        format!(", only {}", names.join(", "))
    }
}

/// A seed for a new random node, so that two of them don't play alike: made from its path,
/// so that the same edit gives the same document.
fn seed_for(path: &str) -> f64 {
    let hash = path.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    });
    ((hash >> 32) % 9999 + 1) as f64
}

fn add_node(doc: &mut Json, op: &Op) -> Result<()> {
    let kind = op.text("type")?;
    if kind == "group" {
        return Err("make groups from nodes with the 'group' operation".into());
    }
    let spec = spec_for(kind).ok_or_else(|| {
        let close = |s: &&NodeSpec| s.kind.contains(kind) || kind.contains(s.kind);
        let close: Vec<&str> = specs()
            .iter()
            .copied()
            .filter(close)
            .map(|s| s.kind)
            .collect();
        match close.as_slice() {
            [] => format!("no node type '{kind}'"),
            _ => format!("no node type '{kind}' (there is {})", close.join(", ")),
        }
    })?;
    let path = match op.optional_text("id")? {
        Some(path) => path.to_string(),
        None => next_id(doc),
    };
    let (group, id) = split(&path);
    check_id(id)?;
    if find(graph(doc, group)?, id).is_some() {
        return Err(format!("there is already a node '{path}'"));
    }
    let mut params = Vec::new();
    for (name, value) in op.object("params")? {
        check_setting(spec, name, value)?;
        if *value != Json::Null {
            params.push((name.clone(), value.clone()));
        }
    }
    let has_seed = spec.params.iter().any(|p| p.name == "seed");
    if has_seed && !params.iter().any(|(name, _)| name == "seed") {
        params.push(("seed".into(), Json::Num(seed_for(&path))));
    }
    // A node without a position is placed at the end, when its wires are known.
    let at = match (op.get("x"), op.get("y")) {
        (None, None) => (Json::Null, Json::Null),
        (Some(x @ Json::Num(_)), Some(y @ Json::Num(_))) => (x.clone(), y.clone()),
        _ => return Err("x and y should both be numbers, or both left out".into()),
    };
    let mut n = Json::obj(vec![
        ("id", Json::str(id)),
        ("type", Json::str(kind)),
        ("x", at.0),
        ("y", at.1),
        ("params", Json::Obj(params)),
    ]);
    let pins: Vec<Json> = spec
        .params
        .iter()
        .filter(|p| pinned(kind, p.name))
        .map(|p| Json::str(p.name))
        .collect();
    if !pins.is_empty() {
        let pins = Json::obj(vec![("params", Json::Arr(pins))]);
        put(&mut n, "pins", pins, NODE_FIELDS);
    }
    list(graph_mut(doc, group)?, "nodes", GRAPH_FIELDS).push(n);
    Ok(())
}

fn remove_node(doc: &mut Json, op: &Op) -> Result<()> {
    let path = op.text("node")?;
    node(doc, path)?;
    let (group, id) = split(path);
    let g = graph_mut(doc, group)?;
    list(g, "nodes", GRAPH_FIELDS).retain(|n| text(n, "id") != id);
    list(g, "wires", GRAPH_FIELDS).retain(|w| end(w, "from").0 != id && end(w, "to").0 != id);
    // Settings of the node, or of nodes inside it, that groups around it show.
    let parts: Vec<&str> = path.split('/').collect();
    for depth in 1..parts.len() {
        let key = format!("{}.", parts[depth..].join("."));
        let g = graph_mut(doc, &parts[..depth].join("/"))?;
        take_exposed(g, |k| k.starts_with(&key));
    }
    each_overrides(doc, |o| o.retain(|(k, _)| moved(k, path, "").is_none()));
    Ok(())
}

/// Removes the settings a group shows for which `which` is true, returning them and their
/// labels.
fn take_exposed(
    graph: &mut Json,
    which: impl Fn(&str) -> bool,
) -> (Vec<Json>, Vec<(String, Json)>) {
    let mut exposed = Vec::new();
    if let Some(Json::Arr(keys)) = graph.get_mut("exposed") {
        let taken = |k: &Json| k.as_str().is_some_and(&which);
        exposed.extend(keys.iter().filter(|k| taken(k)).cloned());
        keys.retain(|k| !taken(k));
    }
    let mut labels = Vec::new();
    if let Some(Json::Obj(named)) = graph.get_mut("labels") {
        labels.extend(named.iter().filter(|(k, _)| which(k)).cloned());
        named.retain(|(k, _)| !which(k));
    }
    (exposed, labels)
}

fn set(doc: &mut Json, op: &Op) -> Result<()> {
    let path = op.text("node")?;
    let params = op.object("params")?;
    if params.is_empty() {
        return Err("missing 'params', the settings to change".into());
    }
    let n = node(doc, path)?;
    if is_group(n) {
        let g = n.get("graph").unwrap_or(&Json::Null);
        let inside: Vec<String> = items(g, "nodes")
            .iter()
            .map(|n| join(path, text(n, "id")))
            .collect();
        return Err(format!(
            "'{path}' is a group: change a node in it ({})",
            inside.join(", ")
        ));
    }
    let spec = node_spec(n)?;
    for (name, value) in params {
        check_setting(spec, name, value)?;
    }
    let Some(section) = op.optional_text("section")? else {
        change(object(node_mut(doc, path)?, "params", NODE_FIELDS), params);
        return Ok(());
    };
    let section = find_section(doc, section)?;
    let overrides = object(&mut sections_mut(doc)[section], "overrides", SECTION_FIELDS);
    change(object(overrides, path, &[]), params);
    if let Json::Obj(nodes) = overrides {
        nodes.retain(|(_, params)| !params.as_object().is_empty());
    }
    Ok(())
}

/// Sets fields of an object, or with null removes them.
fn change(object: &mut Json, fields: &[(String, Json)]) {
    for (name, value) in fields {
        if *value == Json::Null {
            remove(object, name);
        } else {
            put(object, name, value.clone(), &[]);
        }
    }
}

// ---- Wires -----------------------------------------------------------------------------

/// The node and port at one end of a wire.
fn end<'a>(wire: &'a Json, side: &str) -> (&'a str, &'a str) {
    wire.get(side)
        .map_or(("", ""), |e| (text(e, "node"), text(e, "port")))
}

fn new_wire(from: (&str, &str), to: (&str, &str)) -> Json {
    let end = |(node, port)| Json::obj(vec![("node", Json::str(node)), ("port", Json::str(port))]);
    Json::obj(vec![("from", end(from)), ("to", end(to))])
}

/// One end of a wire operation: `drums/k.rhythm` is port `rhythm` of node `k` in `drums`.
#[derive(Clone, Copy)]
struct End<'a> {
    group: &'a str,
    node: &'a str,
    port: &'a str,
}

impl End<'_> {
    fn parse(text: &str) -> Result<End<'_>> {
        let (group, rest) = split(text);
        let (node, port) = rest
            .split_once('.')
            .ok_or_else(|| format!("'{text}' should name a node and a port, as node.port"))?;
        Ok(End { group, node, port })
    }

    fn path(&self) -> String {
        join(self.group, self.node)
    }
}

/// The type of a port, `output` or input.
fn port_type(node: &Json, port: &str, output: bool) -> Result<PortType> {
    let id = text(node, "id");
    let what = if output { "output" } else { "input" };
    let missing = |names: &[&str]| format!("'{id}' has no {what} '{port}'{}", only(names));
    if is_group(node) {
        let g = node.get("graph").unwrap_or(&Json::Null);
        return group_port(g, port, output).ok_or_else(|| missing(&group_ports(g, output)));
    }
    let spec = node_spec(node)?;
    if let Some(name) = port.strip_prefix(PARAM_PORT).filter(|_| !output) {
        let param = spec.params.iter().find(|p| p.name == name);
        return match param {
            Some(p) if p.automatable(spec) => Ok(PortType::Control),
            Some(_) => Err(format!("{name} of {} can't be automated", spec.kind)),
            None => {
                let can = spec.params.iter().filter(|p| p.automatable(spec));
                let names: Vec<&str> = can.map(|p| p.name).collect();
                Err(format!(
                    "{} has no setting '{name}' to automate{}",
                    spec.kind,
                    only(&names)
                ))
            }
        };
    }
    let ports = if output { spec.outputs } else { spec.inputs };
    let names: Vec<&str> = ports.iter().map(|p| p.name).collect();
    ports
        .iter()
        .find(|p| p.name == port)
        .map(|p| p.ty)
        .ok_or_else(|| missing(&names))
}

fn port_list(output: bool) -> &'static str {
    if output {
        "outputs"
    } else {
        "inputs"
    }
}

/// The type of a port of the group whose graph is `graph`.
fn group_port(graph: &Json, port: &str, output: bool) -> Option<PortType> {
    let ports = items(graph, port_list(output));
    let p = ports.iter().find(|p| text(p, "name") == port)?;
    PortType::from_name(text(p, "type"))
}

fn group_ports(graph: &Json, output: bool) -> Vec<&str> {
    let ports = items(graph, port_list(output)).iter();
    ports.map(|p| text(p, "name")).collect()
}

/// The type at one end of a wire. Inside a group, `@in` and `@out` are its own ports.
fn end_type(doc: &Json, e: End, output: bool) -> Result<PortType> {
    let g = graph(doc, e.group)?;
    let inside = !e.group.is_empty();
    if inside && e.node == if output { GROUP_IN } else { GROUP_OUT } {
        return group_port(g, e.port, !output).ok_or_else(|| {
            let what = if output { "input" } else { "output" };
            let names = group_ports(g, !output);
            format!("'{}' has no {what} '{}'{}", e.group, e.port, only(&names))
        });
    }
    port_type(node(doc, &e.path())?, e.port, output)
}

/// A name for a new port that none of `taken` has.
fn port_name(taken: &[&str], port: &str) -> String {
    let base = port.strip_prefix(PARAM_PORT).unwrap_or(port);
    (1..)
        .map(|i| match i {
            1 => base.to_string(),
            _ => format!("{base}{i}"),
        })
        .find(|name| !taken.contains(&name.as_str()))
        .expect("some number is free")
}

fn add_port(graph: &mut Json, name: &str, ty: PortType, output: bool) {
    let port = Json::obj(vec![
        ("name", Json::str(name)),
        ("type", Json::str(ty.name())),
    ]);
    list(graph, port_list(output), GRAPH_FIELDS).push(port);
}

fn wire(doc: &mut Json, op: &Op) -> Result<()> {
    let from = End::parse(op.text("from")?)?;
    let to = End::parse(op.text("to")?)?;
    let from_type = end_type(doc, from, true)?;
    let to_type = end_type(doc, to, false)?;
    if !from_type.connects_to(to_type) {
        return Err(format!(
            "'{}' is {} but '{}' takes {}",
            op.text("from")?,
            from_type.name(),
            op.text("to")?,
            to_type.name()
        ));
    }
    if from.path() == to.path() {
        return Err("a node can't be wired to itself".into());
    }
    list(graph_mut(doc, to.group)?, "wires", GRAPH_FIELDS)
        .retain(|w| end(w, "to") != (to.node, to.port));

    // From the source out to the group around both ends, through an output of each group.
    let around = |group: &str| moved(to.group, group, "").is_some() || group.is_empty();
    let mut group = from.group.to_string();
    let mut source = (from.node.to_string(), from.port.to_string());
    while !around(&group) {
        let g = graph_mut(doc, &group)?;
        let out = items(g, "wires").iter().find_map(|w| {
            let (node, port) = end(w, "to");
            (node == GROUP_OUT && end(w, "from") == (&source.0, &source.1))
                .then(|| port.to_string())
        });
        let name = out.unwrap_or_else(|| {
            let name = port_name(&group_ports(g, true), &source.1);
            add_port(g, &name, from_type, true);
            let w = new_wire((&source.0, &source.1), (GROUP_OUT, &name));
            list(g, "wires", GRAPH_FIELDS).push(w);
            name
        });
        let (outer, id) = split(&group);
        source = (id.to_string(), name);
        group = outer.to_string();
    }
    // And in to the destination, through an input of each group.
    while group != to.group {
        let inside = to.group[group.len()..].trim_start_matches('/');
        let id = inside.split('/').next().unwrap_or(inside);
        let inner = join(&group, id);
        let fed: Vec<String> = items(graph(doc, &group)?, "wires")
            .iter()
            .filter(|w| end(w, "from") == (&source.0, &source.1) && end(w, "to").0 == id)
            .map(|w| end(w, "to").1.to_string())
            .collect();
        let g = graph_mut(doc, &inner)?;
        let fits = |p: &String| group_port(g, p, false).is_some_and(|t| t.connects_to(to_type));
        let name = match fed.into_iter().find(fits) {
            Some(name) => name,
            None => {
                let name = port_name(&group_ports(g, false), to.port);
                add_port(g, &name, to_type, false);
                let w = new_wire((&source.0, &source.1), (id, &name));
                list(graph_mut(doc, &group)?, "wires", GRAPH_FIELDS).push(w);
                name
            }
        };
        source = (GROUP_IN.to_string(), name);
        group = inner;
    }
    let w = new_wire((&source.0, &source.1), (to.node, to.port));
    list(graph_mut(doc, to.group)?, "wires", GRAPH_FIELDS).push(w);

    // An automated setting is pinned, which gives it the input.
    if let Some(name) = to.port.strip_prefix(PARAM_PORT) {
        let n = node_mut(doc, &to.path())?;
        if !is_group(n) {
            let pins = list(object(n, "pins", NODE_FIELDS), "params", &["params"]);
            if !pins.iter().any(|p| p.as_str() == Some(name)) {
                pins.push(Json::str(name));
            }
        }
    }
    Ok(())
}

fn unwire(doc: &mut Json, op: &Op) -> Result<()> {
    let to = End::parse(op.text("to")?)?;
    end_type(doc, to, false)?;
    let wires = list(graph_mut(doc, to.group)?, "wires", GRAPH_FIELDS);
    let before = wires.len();
    wires.retain(|w| end(w, "to") != (to.node, to.port));
    if wires.len() == before {
        return Err(format!("no wire goes to '{}'", op.text("to")?));
    }
    Ok(())
}

/// Removes a group's port, with its wires inside and outside the group.
fn remove_port(doc: &mut Json, op: &Op) -> Result<()> {
    let port = End::parse(op.text("port")?)?;
    let n = node(doc, &port.path())?;
    if !is_group(n) {
        return Err(format!("'{}' isn't a group", port.path()));
    }
    let g = n.get("graph").unwrap_or(&Json::Null);
    let output = group_port(g, port.port, true).is_some();
    // Inputs and outputs are named apart, so one name can be both.
    if output && group_port(g, port.port, false).is_some() {
        return Err(format!(
            "'{}' is both an input and an output: remove its nodes or group them again",
            op.text("port")?
        ));
    }
    if !output {
        port_type(n, port.port, false)?;
    }
    let (inner_side, outer_side, io) = if output {
        ("to", "from", GROUP_OUT)
    } else {
        ("from", "to", GROUP_IN)
    };
    let g = graph_mut(doc, &port.path())?;
    list(g, port_list(output), GRAPH_FIELDS).retain(|p| text(p, "name") != port.port);
    list(g, "wires", GRAPH_FIELDS).retain(|w| end(w, inner_side) != (io, port.port));
    list(graph_mut(doc, port.group)?, "wires", GRAPH_FIELDS)
        .retain(|w| end(w, outer_side) != (port.node, port.port));
    Ok(())
}

// ---- Groups ----------------------------------------------------------------------------

/// Collapses nodes into a group, with ports for the wires that cross its edge.
fn group(doc: &mut Json, op: &Op) -> Result<()> {
    let Some(Json::Arr(names)) = op.get("nodes") else {
        return Err("missing 'nodes', a list of the nodes to group".into());
    };
    let mut ids: Vec<&str> = Vec::new();
    let mut around = None;
    for name in names {
        let path = name.as_str().ok_or("'nodes' should be a list of names")?;
        node(doc, path)?;
        let (group, id) = split(path);
        if *around.get_or_insert(group) != group {
            return Err("the nodes should all be in the same group".into());
        }
        ids.push(id);
    }
    let around = around.ok_or("'nodes' is empty")?;
    let g = graph(doc, around)?;
    let gid = match op.optional_text("id")? {
        // A path is fine, if it leads to where the nodes are.
        Some(path) => match split(path) {
            ("", id) => id.to_string(),
            (group, id) if group == around => id.to_string(),
            _ => return Err(format!("'{path}' isn't where the nodes are")),
        },
        None => next_id(g),
    };
    check_id(&gid)?;
    if find(g, &gid).is_some_and(|_| !ids.contains(&gid.as_str())) {
        return Err(format!("there is already a node '{gid}'"));
    }

    let inside = |id: &str| ids.contains(&id);
    let (inner, outer): (Vec<Json>, Vec<Json>) = items(g, "nodes")
        .iter()
        .cloned()
        .partition(|n| inside(text(n, "id")));
    let mut wires = Vec::new();
    let mut outer_wires = Vec::new();
    // Ports as (the output that feeds it, its name, its type).
    let mut inputs: Vec<(&str, &str, String, PortType)> = Vec::new();
    let mut outputs: Vec<(&str, &str, String, PortType)> = Vec::new();
    let ty = |id: &str, port: &str, output: bool| {
        let found = find(g, id).and_then(|n| port_type(n, port, output).ok());
        found.unwrap_or(PortType::Notes)
    };
    for w in items(g, "wires") {
        let (from, to) = (end(w, "from"), end(w, "to"));
        let (ports, output) = match (inside(from.0), inside(to.0)) {
            (true, true) => {
                wires.push(w.clone());
                continue;
            }
            (false, false) => {
                outer_wires.push(w.clone());
                continue;
            }
            (false, true) => (&mut inputs, false),
            (true, false) => (&mut outputs, true),
        };
        // An input takes the type it feeds: a chord can feed scales as well.
        let ty = match output {
            true => ty(from.0, from.1, true),
            false => ty(to.0, to.1, false),
        };
        let known = ports
            .iter()
            .find(|p| (p.0, p.1) == from && p.3 == ty)
            .map(|p| p.2.clone());
        let new = known.is_none();
        let name = known.unwrap_or_else(|| {
            let taken: Vec<&str> = ports.iter().map(|p| p.2.as_str()).collect();
            let name = port_name(&taken, if output { from.1 } else { to.1 });
            ports.push((from.0, from.1, name.clone(), ty));
            name
        });
        if output {
            if new {
                wires.push(new_wire(from, (GROUP_OUT, &name)));
            }
            outer_wires.push(new_wire((&gid, &name), to));
        } else {
            if new {
                outer_wires.push(new_wire(from, (&gid, &name)));
            }
            wires.push(new_wire((GROUP_IN, &name), to));
        }
    }
    let ports = |ports: &[(&str, &str, String, PortType)]| {
        let port = |p: &(&str, &str, String, PortType)| {
            Json::obj(vec![
                ("name", Json::str(p.2.as_str())),
                ("type", Json::str(p.3.name())),
            ])
        };
        Json::Arr(ports.iter().map(port).collect())
    };
    let (inputs, outputs) = (ports(&inputs), ports(&outputs));

    let moves: Vec<(String, String)> = ids
        .iter()
        .map(|id| (join(around, id), join(&join(around, &gid), id)))
        .collect();
    let bounds = layout::bounds(&inner);
    let g = graph_mut(doc, around)?;
    let (exposed, labels) = take_exposed(g, |k| ids.contains(&k.split('.').next().unwrap_or(k)));
    let mut group = Json::obj(vec![
        ("id", Json::str(gid.as_str())),
        ("type", Json::str("group")),
        (
            "title",
            Json::str(op.optional_text("title")?.unwrap_or("Group")),
        ),
        ("x", Json::Null),
        ("y", Json::Null),
        ("params", Json::Obj(Vec::new())),
        (
            "graph",
            Json::obj(vec![
                ("nodes", Json::Arr(inner)),
                ("wires", Json::Arr(wires)),
                ("exposed", Json::Arr(exposed)),
                ("labels", Json::Obj(labels)),
                ("inputs", inputs),
                ("outputs", outputs),
            ]),
        ),
    ]);
    // Nodes that are all new have no place yet, and neither has their group.
    if let Some((x, y, right)) = bounds {
        put(&mut group, "x", Json::Num(x), NODE_FIELDS);
        put(&mut group, "y", Json::Num(y), NODE_FIELDS);
        let at = |x: f64| Json::obj(vec![("x", Json::Num(x)), ("y", Json::Num(y))]);
        let io = Json::obj(vec![("in", at(x - 260.0)), ("out", at(right + 60.0))]);
        put(
            object(&mut group, "graph", NODE_FIELDS),
            "io",
            io,
            GRAPH_FIELDS,
        );
    }
    let nodes = list(g, "nodes", GRAPH_FIELDS);
    *nodes = outer;
    nodes.push(group);
    *list(g, "wires", GRAPH_FIELDS) = outer_wires;
    move_overrides(doc, &moves);
    Ok(())
}

/// Replaces a group with its contents.
fn ungroup(doc: &mut Json, op: &Op) -> Result<()> {
    let path = op.text("node")?;
    let group = node(doc, path)?.clone();
    if !is_group(&group) {
        return Err(format!("'{path}' isn't a group"));
    }
    let (around, gid) = split(path);
    let g = graph_mut(doc, around)?;
    let inner = group.get("graph").unwrap_or(&Json::Null);
    list(g, "nodes", GRAPH_FIELDS).retain(|n| text(n, "id") != gid);

    // The contents keep their arrangement, with its corner where the group was.
    let shift = layout::bounds(items(inner, "nodes")).and_then(|(x, y, _)| {
        let at = |key| group.get(key).and_then(Json::as_f64);
        Some((at("x")? - x, at("y")? - y))
    });
    let mut renamed: Vec<(String, String)> = Vec::new();
    for n in items(inner, "nodes") {
        let old = text(n, "id");
        let taken = |id: &str| find(g, id).is_some() || (id != old && find(inner, id).is_some());
        let id = if taken(old) {
            (2..)
                .map(|i| format!("{old}{i}"))
                .find(|id| !taken(id))
                .expect("some number is free")
        } else {
            old.to_string()
        };
        renamed.push((old.to_string(), id.clone()));
        let mut n = n.clone();
        put(&mut n, "id", Json::Str(id), NODE_FIELDS);
        if let (Some((dx, dy)), Some(_)) = (shift, n.get("x").and_then(Json::as_f64)) {
            let (x, y) = (number(&n, "x") + dx, number(&n, "y") + dy);
            put(&mut n, "x", Json::Num(x), NODE_FIELDS);
            put(&mut n, "y", Json::Num(y), NODE_FIELDS);
        }
        list(g, "nodes", GRAPH_FIELDS).push(n);
    }
    let fresh = |id: &str| {
        let found = renamed.iter().find(|(old, _)| old == id);
        found.map_or(id.to_string(), |(_, new)| new.clone())
    };

    let outer = std::mem::take(list(g, "wires", GRAPH_FIELDS));
    let mut wires: Vec<Json> = Vec::new();
    for w in &outer {
        if end(w, "from").0 != gid && end(w, "to").0 != gid {
            wires.push(w.clone());
        }
    }
    let own = |e: (&str, &str)| (fresh(e.0), e.1.to_string());
    let given = |e: (&str, &str)| (e.0.to_string(), e.1.to_string());
    for w in items(inner, "wires") {
        let (from, to) = (end(w, "from"), end(w, "to"));
        let sources = if from.0 == GROUP_IN {
            let feeds = outer.iter().filter(|o| end(o, "to") == (gid, from.1));
            feeds.map(|o| given(end(o, "from"))).collect()
        } else {
            vec![own(from)]
        };
        let targets = if to.0 == GROUP_OUT {
            let fed = outer.iter().filter(|o| end(o, "from") == (gid, to.1));
            fed.map(|o| given(end(o, "to"))).collect()
        } else {
            vec![own(to)]
        };
        for s in &sources {
            for t in &targets {
                wires.push(new_wire((&s.0, &s.1), (&t.0, &t.1)));
            }
        }
    }
    *list(g, "wires", GRAPH_FIELDS) = wires;

    // What the group showed of its contents, the group around it can still show.
    let prefix = format!("{gid}.");
    let lifted = |key: &str| {
        let rest = key.strip_prefix(&prefix)?;
        let (id, setting) = rest.split_once('.')?;
        Some(format!("{}.{setting}", fresh(id)))
    };
    if let Some(Json::Arr(keys)) = g.get_mut("exposed") {
        for key in keys {
            if let Some(new) = key.as_str().and_then(lifted) {
                *key = Json::Str(new);
            }
        }
    }
    if let Some(Json::Obj(labels)) = g.get_mut("labels") {
        for (key, _) in labels {
            if let Some(new) = lifted(key) {
                *key = new;
            }
        }
    }
    let moves: Vec<(String, String)> = renamed
        .iter()
        .map(|(old, new)| (join(path, old), join(around, new)))
        .collect();
    move_overrides(doc, &moves);
    Ok(())
}

// ---- The arrangement and the song ------------------------------------------------------

fn sections(doc: &Json) -> &[Json] {
    doc.get("arrangement").map_or(&[], |a| items(a, "sections"))
}

fn sections_mut(doc: &mut Json) -> &mut Vec<Json> {
    let arrangement = object(doc, "arrangement", DOC_FIELDS);
    list(arrangement, "sections", ARRANGEMENT_FIELDS)
}

/// The index of a section, by its label ("A", or "A#2" for the second A) or its id.
fn find_section(doc: &Json, name: &str) -> Result<usize> {
    let sections = sections(doc);
    let key = |i: usize| section_key(text(&sections[i], "name"));
    let labels: Vec<String> = (0..sections.len())
        .map(|i| {
            let name = text(&sections[i], "name").trim();
            match (0..i).filter(|&o| key(o) == key(i)).count() {
                0 => name.to_string(),
                before => format!("{name}#{}", before + 1),
            }
        })
        .collect();
    let by_label = labels
        .iter()
        .position(|l| section_key(l) == section_key(name));
    by_label
        .or_else(|| sections.iter().position(|s| text(s, "id") == name))
        .ok_or_else(|| match labels.as_slice() {
            [] => format!("no section '{name}': the patch has no arrangement"),
            _ => format!("no section '{name}', only {}", labels.join(", ")),
        })
}

fn number_in(name: &str, value: &Json, min: f64, max: f64) -> Result<Json> {
    match value {
        Json::Num(n) if (min..=max).contains(n) => Ok(value.clone()),
        _ => Err(format!("{name} should be a number from {min} to {max}")),
    }
}

/// What an operation changes of a section, with the sections it names found.
struct SectionChange {
    fields: Vec<(&'static str, Json)>,
    /// The id of the section it goes after, or `Some(None)` for the start.
    after: Option<Option<String>>,
}

fn section_change(doc: &Json, op: &Op) -> Result<SectionChange> {
    let mut fields = Vec::new();
    if let Some(name) = op.optional_text("name")? {
        if name.trim().is_empty() {
            return Err("a section needs a name".into());
        }
        fields.push(("name", Json::str(name.trim())));
    }
    if let Some(bars) = op.get("bars") {
        let bars = number_in("bars", bars, 1.0, 999.0)?;
        if bars.as_f64().is_some_and(|b| b.fract() != 0.0) {
            return Err("bars should be a whole number".into());
        }
        fields.push(("bars", bars));
    }
    match op.get("bpm") {
        None => {}
        Some(Json::Null) => fields.push(("bpm", Json::Null)),
        Some(bpm) => fields.push(("bpm", number_in("bpm", bpm, 20.0, 400.0)?)),
    }
    // Null for none.
    let named = |key: &str| -> Result<Option<Option<String>>> {
        Ok(match op.get(key) {
            None => None,
            Some(Json::Null) => Some(None),
            Some(_) => {
                let i = find_section(doc, op.text(key)?)?;
                Some(Some(text(&sections(doc)[i], "id").to_string()))
            }
        })
    };
    for key in ["then", "via"] {
        if let Some(id) = named(key)? {
            fields.push((key, id.map_or(Json::Null, Json::Str)));
        }
    }
    if let Some(enter) = op.get("enter") {
        let known = [1.0, 2.0, 4.0, 8.0].map(Json::Num);
        if *enter != Json::str("end") && !known.contains(enter) {
            return Err("enter should be 1, 2, 4 or 8 (bars), or \"end\"".into());
        }
        // The next bar line is the default.
        let default = *enter == known[0];
        fields.push(("enter", if default { Json::Null } else { enter.clone() }));
    }
    let after = named("after")?;
    Ok(SectionChange { fields, after })
}

fn change_section(doc: &mut Json, id: &str, change: SectionChange) -> Result<()> {
    let sections = sections_mut(doc);
    let find = |sections: &[Json], id: &str| sections.iter().position(|s| text(s, "id") == id);
    let mut at = find(sections, id).ok_or("no such section")?;
    if let Some(after) = change.after {
        if after.as_deref() == Some(id) {
            return Err("'after' should name another section".into());
        }
        let section = sections.remove(at);
        at = after.map_or(0, |a| find(sections, &a).map_or(at, |i| i + 1));
        sections.insert(at, section);
    }
    let section = &mut sections[at];
    for (key, value) in change.fields {
        if matches!(key, "then" | "via") && value == Json::str(id) {
            return Err(format!("'{key}' should name another section"));
        }
        if value == Json::Null && key != "bpm" {
            remove(section, key);
        } else {
            put(section, key, value, SECTION_FIELDS);
        }
    }
    Ok(())
}

/// Gives every section an id, which the engine doesn't need but naming one does.
fn number_sections(doc: &mut Json) {
    for i in 0..sections(doc).len() {
        if text(&sections(doc)[i], "id").is_empty() {
            let id = next_section_id(doc);
            put(
                &mut sections_mut(doc)[i],
                "id",
                Json::Str(id),
                SECTION_FIELDS,
            );
        }
    }
}

fn next_section_id(doc: &Json) -> String {
    (1..)
        .map(|i| format!("s{i}"))
        .find(|id| !sections(doc).iter().any(|s| text(s, "id") == id))
        .expect("some number is free")
}

fn add_section(doc: &mut Json, op: &Op) -> Result<()> {
    op.text("name")?;
    number_sections(doc);
    let change = section_change(doc, op)?;
    let id = next_section_id(doc);
    let mut section = match op.optional_text("copy")? {
        Some(name) => sections(doc)[find_section(doc, name)?].clone(),
        None => Json::obj(vec![
            ("bars", Json::Num(8.0)),
            ("bpm", Json::Null),
            ("overrides", Json::Obj(Vec::new())),
        ]),
    };
    put(&mut section, "id", Json::str(id.as_str()), SECTION_FIELDS);
    sections_mut(doc).push(section);
    change_section(doc, &id, change)
}

fn set_section(doc: &mut Json, op: &Op) -> Result<()> {
    number_sections(doc);
    let at = find_section(doc, op.text("section")?)?;
    let id = text(&sections(doc)[at], "id").to_string();
    let change = section_change(doc, op)?;
    change_section(doc, &id, change)
}

fn remove_section(doc: &mut Json, op: &Op) -> Result<()> {
    let at = find_section(doc, op.text("section")?)?;
    let sections = sections_mut(doc);
    let gone = sections.remove(at);
    let id = gone.get("id");
    for s in sections {
        for key in ["then", "via"] {
            if id.is_some() && s.get(key) == id {
                remove(s, key);
            }
        }
    }
    Ok(())
}

fn set_song(doc: &mut Json, op: &Op) -> Result<()> {
    if let Some(bpm) = op.get("bpm") {
        let bpm = number_in("bpm", bpm, 20.0, 400.0)?;
        put(doc, "bpm", bpm, DOC_FIELDS);
    }
    match op.optional_text("mode")? {
        None => {}
        Some(mode @ ("song" | "states")) => {
            sections_mut(doc);
            let arrangement = object(doc, "arrangement", DOC_FIELDS);
            if mode == "states" {
                put(arrangement, "mode", Json::str(mode), ARRANGEMENT_FIELDS);
            } else {
                remove(arrangement, "mode");
            }
        }
        Some(_) => return Err("mode should be \"song\" or \"states\"".into()),
    }
    match op.get("seed") {
        None => {}
        Some(Json::Null) => remove(doc, "random"),
        Some(seed @ Json::Num(n)) if *n >= 0.0 && n.fract() == 0.0 => {
            let random = Json::obj(vec![("lock", Json::Bool(true)), ("seed", seed.clone())]);
            put(doc, "random", random, DOC_FIELDS);
        }
        Some(_) => return Err("seed should be a whole number, or null to unlock it".into()),
    }
    let names = parse_project(doc)?.game_params();
    let mut game = Vec::new();
    for (name, value) in op.object("game")? {
        let known = names.iter().find(|n| section_key(n) == section_key(name));
        // A value left over from a node that is gone can still be removed.
        let name = match known {
            Some(known) => known,
            None if *value == Json::Null => name,
            None => {
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                return Err(format!("no game parameter '{name}'{}", only(&names)));
            }
        };
        if *value != Json::Null {
            number_in(name, value, 0.0, 1.0)?;
        }
        game.push((name.clone(), value.clone()));
    }
    if !game.is_empty() {
        change(object(doc, "game", DOC_FIELDS), &game);
        if doc.get("game").is_some_and(|g| g.as_object().is_empty()) {
            remove(doc, "game");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = r#"{"version": 2, "bpm": 90, "nodes": [
        {"id": "key", "type": "scale", "x": 0, "y": 0, "params": {}},
        {"id": "r", "type": "euclid", "x": 0, "y": 222, "params": {}},
        {"id": "mel_n", "type": "random_walk", "x": 286, "y": 200, "params": {}},
        {"id": "mel", "type": "mono_synth", "x": 516, "y": 200, "params": {"level": -8}},
        {"id": "out", "type": "audio_out", "x": 746, "y": 200, "params": {}}],
      "wires": [
        {"from": {"node": "key", "port": "scale"}, "to": {"node": "mel_n", "port": "scale"}},
        {"from": {"node": "r", "port": "rhythm"}, "to": {"node": "mel_n", "port": "rhythm"}},
        {"from": {"node": "mel_n", "port": "notes"}, "to": {"node": "mel", "port": "notes"}},
        {"from": {"node": "mel", "port": "audio"}, "to": {"node": "out", "port": "audio"}}],
      "arrangement": {"sections": [
        {"id": "s1", "name": "A", "bars": 8, "bpm": null, "overrides": {"mel": {"level": -20}}},
        {"id": "s2", "name": "B", "bars": 8, "bpm": null, "overrides": {}, "then": "s1"},
        {"id": "s3", "name": "A", "bars": 4, "bpm": null, "overrides": {}}]}}"#;

    fn patch() -> Json {
        Json::parse(PATCH).unwrap()
    }

    fn edit(doc: &Json, ops: &str) -> Json {
        apply(doc, &Json::parse(ops).unwrap()).unwrap_or_else(|e| panic!("{e}"))
    }

    fn refused(ops: &str) -> String {
        apply(&patch(), &Json::parse(ops).unwrap()).unwrap_err()
    }

    /// The graph the engine plays: its wires between real nodes, sorted.
    fn wires(doc: &Json) -> Vec<String> {
        let graph = parse_project(doc).unwrap();
        let wire = |w: &crate::graph::WireDoc| {
            format!(
                "{}.{} > {}.{}",
                w.from_node, w.from_port, w.to_node, w.to_port
            )
        };
        let mut wires: Vec<String> = graph.wires.iter().map(wire).collect();
        wires.sort();
        wires
    }

    fn at(doc: &Json, path: &str) -> (f64, f64) {
        let n = node(doc, path).unwrap();
        assert!(n.get("x").and_then(Json::as_f64).is_some(), "{path}: {n}");
        (number(n, "x"), number(n, "y"))
    }

    fn names(doc: &Json) -> String {
        let names = sections(doc)
            .iter()
            .map(|s| format!("{}={}", text(s, "id"), text(s, "name")));
        names.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_node_is_put_into_a_wire() {
        let doc = edit(
            &patch(),
            r#"[{"op": "add_node", "id": "mel_h", "type": "humanize", "params": {"timing": 12}},
                {"op": "wire", "from": "mel_n.notes", "to": "mel_h.notes"},
                {"op": "wire", "from": "mel_h.notes", "to": "mel.notes"},
                {"op": "set", "node": "mel", "section": "B", "params": {"level": -14}}]"#,
        );
        assert_eq!(
            wires(&doc),
            [
                "key.scale > mel_n.scale",
                "mel.audio > out.audio",
                "mel_h.notes > mel.notes",
                "mel_n.notes > mel_h.notes",
                "r.rhythm > mel_n.rhythm"
            ]
        );
        // Right of what feeds it, clear of the synth already there, which stays.
        assert_eq!(at(&doc, "mel_h"), (516.0, 280.0));
        assert_eq!(at(&doc, "mel"), (516.0, 200.0));
        let n = node(&doc, "mel_h").unwrap();
        assert!(n.get("params").unwrap().get("seed").is_some());
        let b = sections(&doc)[1].get("overrides").unwrap();
        assert_eq!(b.to_string(), r#"{"mel":{"level":-14}}"#);
    }

    #[test]
    fn mistakes_are_refused_with_a_reason() {
        for (ops, reason) in [
            (r#"{}"#, "should be a list"),
            (r#"[{"op": "delete"}]"#, "operation 1 (delete): no such"),
            (
                r#"[{"op": "unwire", "to": "mel.notes"}, {"op": "unwire", "to": "mel.notes"}]"#,
                "operation 2 (unwire): no wire goes to 'mel.notes'",
            ),
            (
                r#"[{"op": "set", "node": "mel", "value": 1}]"#,
                "no field 'value'",
            ),
            (
                r#"[{"op": "add_node", "type": "scales"}]"#,
                "there is scale",
            ),
            (
                r#"[{"op": "add_node", "type": "lfo", "id": "mel"}]"#,
                "already a node",
            ),
            (
                r#"[{"op": "add_node", "type": "lfo", "id": "a.b"}]"#,
                "can't be an id",
            ),
            (
                r#"[{"op": "set", "node": "mel", "params": {"volume": 1}}]"#,
                "no setting 'volume', only wave",
            ),
            (
                r#"[{"op": "set", "node": "mel", "params": {"level": 90}}]"#,
                "level is 90, outside",
            ),
            (
                r#"[{"op": "set", "node": "mel", "section": "C", "params": {"level": 0}}]"#,
                "no section 'C', only A, B, A#2",
            ),
            (
                r#"[{"op": "wire", "from": "r.rhythm", "to": "mel.notes"}]"#,
                "is rhythm but 'mel.notes' takes notes",
            ),
            (
                r#"[{"op": "wire", "from": "r.notes", "to": "mel.notes"}]"#,
                "no output 'notes', only rhythm",
            ),
            (
                r#"[{"op": "set_section", "section": "A", "bars": 0}]"#,
                "bars should be",
            ),
            (
                r#"[{"op": "set_section", "section": "A", "then": "s1"}]"#,
                "another section",
            ),
            (
                r#"[{"op": "set_song", "game": {"Heat": 1}}]"#,
                "no game parameter 'Heat'",
            ),
        ] {
            let e = refused(ops);
            assert!(e.contains(reason), "{ops}\n  {e}");
        }
    }

    #[test]
    fn removing_a_node_removes_what_refers_to_it() {
        let doc = edit(&patch(), r#"[{"op": "remove_node", "node": "mel"}]"#);
        assert_eq!(wires(&doc).len(), 2);
        assert_eq!(sections(&doc)[0].get("overrides"), Some(&Json::Obj(vec![])));
    }

    #[test]
    fn grouping_and_ungrouping_keep_the_music() {
        let grouped = edit(
            &patch(),
            r#"[{"op": "group", "nodes": ["mel_n", "mel"], "id": "lead", "title": "Lead"}]"#,
        );
        assert_eq!(
            wires(&grouped),
            [
                "key.scale > lead/mel_n.scale",
                "lead/mel.audio > out.audio",
                "lead/mel_n.notes > lead/mel.notes",
                "r.rhythm > lead/mel_n.rhythm"
            ]
        );
        let overrides = sections(&grouped)[0].get("overrides").unwrap();
        assert_eq!(overrides.to_string(), r#"{"lead/mel":{"level":-20}}"#);
        assert_eq!(at(&grouped, "lead"), (286.0, 200.0));

        let e = apply(
            &grouped,
            &Json::parse(r#"[{"op": "remove_node", "node": "mel"}]"#).unwrap(),
        );
        assert!(e.unwrap_err().contains("there is lead/mel"));

        let back = edit(&grouped, r#"[{"op": "ungroup", "node": "lead"}]"#);
        assert_eq!(wires(&back), wires(&patch()));
        assert_eq!(at(&back, "mel"), (516.0, 200.0));
        assert_eq!(sections(&back), sections(&patch()));
    }

    #[test]
    fn ungrouping_renames_nodes_whose_id_is_taken() {
        let doc = edit(
            &patch(),
            r#"[{"op": "group", "nodes": ["mel_n", "mel"], "id": "lead"},
                {"op": "add_node", "id": "mel", "type": "fx_reverb"},
                {"op": "wire", "from": "lead.audio", "to": "mel.audio"},
                {"op": "wire", "from": "mel.audio", "to": "out.audio"},
                {"op": "ungroup", "node": "lead"}]"#,
        );
        assert!(wires(&doc).contains(&"mel2.audio > mel.audio".to_string()));
        assert!(wires(&doc).contains(&"mel_n.notes > mel2.notes".to_string()));
        let overrides = sections(&doc)[0].get("overrides").unwrap();
        assert_eq!(overrides.to_string(), r#"{"mel2":{"level":-20}}"#);
    }

    #[test]
    fn wires_across_groups_make_the_ports_they_need() {
        let doc = edit(
            &patch(),
            r#"[{"op": "group", "nodes": ["mel_n", "mel"], "id": "lead"},
                {"op": "group", "nodes": ["lead/mel"], "id": "sound"},
                {"op": "add_node", "id": "lfo", "type": "lfo"},
                {"op": "add_node", "id": "lead/echo", "type": "fx_delay"},
                {"op": "wire", "from": "lead/sound/mel.audio", "to": "lead/echo.audio"},
                {"op": "wire", "from": "lead/echo.audio", "to": "out.audio"},
                {"op": "wire", "from": "lfo.control", "to": "lead/sound/mel.param.cutoff"},
                {"op": "wire", "from": "lfo.control", "to": "lead/echo.param.mix"}]"#,
        );
        for wire in [
            "lead/sound/mel.audio > lead/echo.audio",
            "lead/echo.audio > out.audio",
            "lfo.control > lead/sound/mel.param.cutoff",
            "lfo.control > lead/echo.param.mix",
        ] {
            assert!(wires(&doc).contains(&wire.to_string()), "{:?}", wires(&doc));
        }
        let lead = node(&doc, "lead").unwrap().get("graph").unwrap();
        // One input brings the LFO into the group for both.
        assert_eq!(group_ports(lead, false), ["scale", "rhythm", "cutoff"]);
        // What feeds a group keeps its ports until they are removed.
        assert_eq!(group_ports(lead, true), ["audio", "audio2"]);
        let pins = node(&doc, "lead/sound/mel").unwrap().get("pins").unwrap();
        assert_eq!(pins.to_string(), r#"{"params":["cutoff"]}"#);
        let doc = edit(&doc, r#"[{"op": "remove_port", "port": "lead.cutoff"}]"#);
        assert!(!wires(&doc).iter().any(|w| w.starts_with("lfo")));
    }

    #[test]
    fn a_new_part_is_placed_clear_of_everything() {
        let doc = edit(
            &patch(),
            r#"[{"op": "add_node", "id": "b_r", "type": "euclid"},
                {"op": "add_node", "id": "b_n", "type": "chord_root"},
                {"op": "add_node", "id": "bass", "type": "mono_synth"},
                {"op": "add_node", "id": "mix", "type": "mixer"},
                {"op": "wire", "from": "b_r.rhythm", "to": "b_n.rhythm"},
                {"op": "wire", "from": "b_n.notes", "to": "bass.notes"},
                {"op": "wire", "from": "bass.audio", "to": "mix.b"},
                {"op": "wire", "from": "mel.audio", "to": "mix.a"},
                {"op": "wire", "from": "mix.audio", "to": "out.audio"}]"#,
        );
        let xs = ["b_r", "b_n", "bass", "mix"].map(|n| at(&doc, n).0);
        assert!(xs.windows(2).all(|w| w[1] >= w[0] + 230.0), "{xs:?}");
        let mut places: Vec<(f64, f64)> = Vec::new();
        for n in items(&doc, "nodes") {
            let (x, y) = at(&doc, text(n, "id"));
            assert!(
                places
                    .iter()
                    .all(|p| (p.0 - x).abs() >= 180.0 || (p.1 - y).abs() >= 60.0),
                "{} at {x}, {y}: {places:?}",
                text(n, "id")
            );
            places.push((x, y));
        }
    }

    #[test]
    fn sections_are_added_moved_and_removed() {
        let doc = edit(
            &patch(),
            r#"[{"op": "add_section", "name": "Outro", "copy": "A", "bars": 2, "bpm": 70},
                {"op": "add_section", "name": "Intro", "after": null, "then": "A"},
                {"op": "set_section", "section": "A#2", "after": "Intro", "enter": 4, "via": "B"},
                {"op": "set_song", "mode": "states", "bpm": 100, "seed": 5}]"#,
        );
        assert_eq!(names(&doc), "s5=Intro s3=A s1=A s2=B s4=Outro");
        let s = sections(&doc);
        assert_eq!(text(&s[0], "then"), "s1");
        assert_eq!(text(&s[1], "via"), "s2");
        assert_eq!(s[4].get("overrides"), s[2].get("overrides"));
        assert_eq!((number(&s[4], "bars"), number(&s[4], "bpm")), (2.0, 70.0));
        let project = Project::from_json(&doc).unwrap();
        assert!(project.graph.states);
        assert_eq!((project.bpm, project.seed), (100.0, Some(5)));

        let doc = edit(&doc, r#"[{"op": "remove_section", "section": "s1"}]"#);
        assert_eq!(names(&doc), "s5=Intro s3=A s2=B s4=Outro");
        assert_eq!(sections(&doc)[0].get("then"), None);
        assert_eq!(sections(&doc)[2].get("then"), None);
    }

    #[test]
    fn null_clears_settings_and_overrides() {
        let doc = edit(
            &patch(),
            r#"[{"op": "set", "node": "mel", "params": {"level": null}},
                {"op": "set", "node": "mel", "section": "A", "params": {"level": null}},
                {"op": "add_node", "id": "heat", "type": "game_param", "params": {"name": "Heat"}},
                {"op": "set_song", "game": {"heat": 0.5}}]"#,
        );
        let params = node(&doc, "mel").unwrap().get("params").unwrap();
        assert_eq!(params.to_string(), "{}");
        assert_eq!(sections(&doc)[0].get("overrides"), Some(&Json::Obj(vec![])));
        assert_eq!(doc.get("game").unwrap().to_string(), r#"{"Heat":0.5}"#);
    }

    /// Forgets where every node is.
    fn unplace(graph: &mut Json) {
        remove(graph, "io");
        for n in list(graph, "nodes", GRAPH_FIELDS) {
            remove(n, "x");
            remove(n, "y");
            if let Some(inner) = n.get_mut("graph") {
                unplace(inner);
            }
        }
    }

    /// Checks that no nodes overlap and that wires lead to the right, in groups too.
    fn check_layout(graph: &Json, name: &str) {
        let nodes = items(graph, "nodes");
        let rects: Vec<layout::Rect> = nodes
            .iter()
            .map(|n| layout::rect(n).unwrap_or_else(|| panic!("{name}: {n}")))
            .collect();
        for (i, a) in rects.iter().enumerate() {
            for (j, b) in rects.iter().enumerate().skip(i + 1) {
                let ids = (text(&nodes[i], "id"), text(&nodes[j], "id"));
                assert!(!a.near(b, 19.0), "{name}: {ids:?}: {a:?} {b:?}");
            }
        }
        let place = |id: &str| nodes.iter().position(|n| text(n, "id") == id);
        for w in items(graph, "wires") {
            if let (Some(a), Some(b)) = (place(end(w, "from").0), place(end(w, "to").0)) {
                assert!(rects[a].x + rects[a].w < rects[b].x, "{name}: {w}");
            }
        }
        for n in nodes {
            if let Some(inner) = n.get("graph") {
                assert!(inner.get("io").is_some());
                check_layout(inner, name);
            }
        }
    }

    #[test]
    fn patches_without_positions_are_laid_out() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/ui/patches");
        for file in std::fs::read_dir(dir).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_some_and(|e| e == "componium") {
                let name = path.file_name().unwrap().to_string_lossy();
                let doc = Json::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
                assert_eq!(lay_out(&doc), doc, "{name}: nodes with a place stay there");
                let mut bare = doc.clone();
                unplace(&mut bare);
                let placed = lay_out(&bare);
                check_layout(&placed, &name);
                assert_eq!(wires(&placed), wires(&doc));
            }
        }
    }

    #[test]
    fn joined_ports_are_level() {
        let mut doc = patch();
        unplace(&mut doc);
        let doc = lay_out(&doc);
        let row = ["mel_n", "mel", "out"].map(|n| at(&doc, n));
        assert!(row.windows(2).all(|w| w[1].1 == w[0].1), "{row:?}");
        assert!(row.windows(2).all(|w| w[1].0 == w[0].0 + 230.0), "{row:?}");
        // The key takes the row, being the first input, and the rhythm goes below it.
        assert_eq!(at(&doc, "key").1, row[0].1);
        assert!(at(&doc, "r").1 > row[0].1);
    }

    #[test]
    fn a_node_without_a_place_goes_beside_its_wires() {
        let mut doc = patch();
        remove(node_mut(&mut doc, "mel").unwrap(), "x");
        let placed = lay_out(&doc);
        assert_eq!(at(&placed, "mel"), (516.0, 200.0));
        assert_eq!(at(&placed, "out"), (746.0, 200.0));
    }

    #[test]
    fn loops_and_stray_wires_can_be_laid_out() {
        let doc = Json::parse(
            r#"{"nodes": [{"id": "a", "type": "humanize"}, {"id": "b", "type": "legato"},
                          {"id": "c", "type": "nonsense"}],
                "wires": [{"from": {"node": "a", "port": "notes"}, "to": {"node": "b", "port": "notes"}},
                          {"from": {"node": "b", "port": "notes"}, "to": {"node": "a", "port": "notes"}},
                          {"from": {"node": "gone", "port": "x"}, "to": {"node": "c", "port": "y"}}]}"#,
        )
        .unwrap();
        let doc = lay_out(&doc);
        assert!(at(&doc, "a").0 < at(&doc, "b").0);
        at(&doc, "c");
        lay_out(&Json::Obj(vec![]));
    }
}
