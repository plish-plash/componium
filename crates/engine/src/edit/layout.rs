//! Places for nodes without a position: right of what feeds them, or left of what they feed,
//! in the nearest free space. Nothing already placed moves. Where nothing is placed at all,
//! the graph is laid out as a whole (see [`mod@whole`]).
//!
//! The editor lays nodes out in the browser, so their sizes here are estimates that follow its
//! style sheet.

use super::*;

/// The space between a node and what it is wired to, and the least around any node.
pub(super) const GAP: f64 = 50.0;
const MARGIN: f64 = 20.0;
/// From a node's top to its first port, and from each port to the next.
const FIRST_PORT: f64 = 46.0;
const PORT_ROW: f64 = 22.0;
/// How far a place is moved down or up at a time to find free space.
const STEP: f64 = 10.0;

/// Nodes whose preview is wider (`WIDE` in the editor), and the widest (`XWIDE`).
const WIDE: &[&str] = &[
    "progression",
    "voice",
    "voice_lead",
    "drop",
    "invert",
    "play_chords",
    "transpose",
    "chord",
    "section",
    "tonnetz",
    "interval_matrix",
    "chord_degree",
    "extend",
    "substitute",
    "borrow",
    "secondary_dominant",
    "spread",
    "close_open",
];
const EXTRA_WIDE: &[&str] = &["counterpoint", "piano_roll"];

#[derive(Clone, Copy, Debug)]
pub(super) struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    /// Whether there is less space than `margin` between the two.
    pub fn near(&self, o: &Rect, margin: f64) -> bool {
        self.x < o.x + o.w + margin
            && o.x < self.x + self.w + margin
            && self.y < o.y + o.h + margin
            && o.y < self.y + self.h + margin
    }
}

/// Roughly how large the editor draws a node.
pub(super) fn size(n: &Json) -> (f64, f64) {
    let ports = |inputs: usize, outputs: usize| 37.0 + PORT_ROW * inputs.max(outputs) as f64;
    let kind = text(n, "type");
    if let Some(g) = n.get("graph").filter(|_| is_group(n)) {
        let height = ports(items(g, "inputs").len(), items(g, "outputs").len());
        let shown = items(g, "exposed").len() as f64;
        return (236.0, height + 34.0 * shown + 24.0);
    }
    let Some(spec) = spec_for(kind) else {
        return (180.0, 80.0);
    };
    let pins = n.get("pins");
    let pinned = pins.map_or(0, |p| items(p, "params").len());
    let preview = match pins.and_then(|p| p.get("preview")) {
        Some(Json::Bool(on)) => *on,
        _ => {
            matches!(kind, "counterpoint" | "progression")
                || spec.category == "Analysis"
                || (spec.inputs.is_empty() && !spec.outputs.is_empty())
        }
    };
    let width = match (preview, pinned) {
        (true, _) if EXTRA_WIDE.contains(&kind) => 384.0,
        (true, _) if WIDE.contains(&kind) => 280.0,
        (false, 0) => 180.0,
        _ => 236.0,
    };
    let view = match preview {
        false => 0.0,
        true if spec.category == "Analysis" || EXTRA_WIDE.contains(&kind) => 260.0,
        true if spec.category == "Rhythm" => 40.0,
        true if spec.category == "Control" => 70.0,
        true => 95.0,
    };
    let height = ports(spec.inputs.len(), spec.outputs.len()) + view + 34.0 * pinned as f64;
    (width, height)
}

/// Where a node is, if it has been placed.
pub(super) fn rect(n: &Json) -> Option<Rect> {
    let at = |key| n.get(key).and_then(Json::as_f64);
    let (x, y) = (at("x")?, at("y")?);
    let (w, h) = size(n);
    Some(Rect { x, y, w, h })
}

/// The left, top and right edges of the placed nodes.
pub(super) fn bounds(nodes: &[Json]) -> Option<(f64, f64, f64)> {
    let rects: Vec<Rect> = nodes.iter().filter_map(rect).collect();
    let first = rects.first()?;
    Some(rects.iter().fold((first.x, first.y, first.x), |b, r| {
        (b.0.min(r.x), b.1.min(r.y), b.2.max(r.x + r.w))
    }))
}

/// How far below its node's top a port is.
pub(super) fn port_offset(n: &Json, port: &str, output: bool) -> f64 {
    // The inputs of pinned settings are below the other ports.
    if let Some(name) = port.strip_prefix(PARAM_PORT).filter(|_| !output) {
        if let Some(spec) = spec_for(text(n, "type")) {
            let rows = spec.inputs.len().max(spec.outputs.len());
            let pins = n.get("pins").map_or(&[][..], |p| items(p, "params"));
            let pin = pins.iter().position(|p| p.as_str() == Some(name));
            return FIRST_PORT + PORT_ROW * (rows + pin.unwrap_or(0)) as f64;
        }
    }
    let index = if is_group(n) {
        let g = n.get("graph").unwrap_or(&Json::Null);
        group_ports(g, output).iter().position(|p| *p == port)
    } else {
        spec_for(text(n, "type")).and_then(|spec| {
            let ports = if output { spec.outputs } else { spec.inputs };
            ports.iter().position(|p| p.name == port)
        })
    };
    FIRST_PORT + PORT_ROW * index.unwrap_or(0) as f64
}

/// Gives every node that has no position one, in the song and in every group.
pub(super) fn place_new(graph: &mut Json) {
    if let Some(Json::Arr(nodes)) = graph.get_mut("nodes") {
        for n in nodes {
            if let Some(inner) = n.get_mut("graph") {
                place_new(inner);
                place_ports(inner);
            }
        }
    }
    if items(graph, "nodes").iter().all(|n| rect(n).is_none()) {
        let places = whole::places(graph);
        for (n, at) in list(graph, "nodes", GRAPH_FIELDS).iter_mut().zip(places) {
            put_at(n, at);
        }
        return;
    }
    while let Some((id, x, y)) = next_place(graph) {
        let nodes = list(graph, "nodes", GRAPH_FIELDS);
        if let Some(n) = nodes.iter_mut().find(|n| text(n, "id") == id) {
            put_at(n, (x, y));
        }
    }
}

fn put_at(n: &mut Json, (x, y): (f64, f64)) {
    put(n, "x", Json::Num(x.round()), NODE_FIELDS);
    put(n, "y", Json::Num(y.round()), NODE_FIELDS);
}

/// Places a group's ports around its nodes, if they have no place.
fn place_ports(graph: &mut Json) {
    if graph.get("io").is_some() {
        return;
    }
    let (left, top, right) = bounds(items(graph, "nodes")).unwrap_or((260.0, 0.0, 640.0));
    let at = |x: f64| Json::obj(vec![("x", Json::Num(x)), ("y", Json::Num(top))]);
    let io = Json::obj(vec![("in", at(left - 260.0)), ("out", at(right + 60.0))]);
    put(graph, "io", io, GRAPH_FIELDS);
}

/// The next new node to place, and where: one whose neighbours are placed if there is one.
fn next_place(graph: &Json) -> Option<(String, f64, f64)> {
    let nodes = items(graph, "nodes");
    let new: Vec<&Json> = nodes.iter().filter(|n| rect(n).is_none()).collect();
    if new.is_empty() {
        return None;
    }
    let mut taken: Vec<Rect> = nodes.iter().filter_map(rect).collect();
    // A group's own ports, which stand for nodes at its edges.
    let port = |side: &str, w: f64| {
        let p = graph.get("io").and_then(|io| io.get(side))?;
        let (x, y, h) = (number(p, "x"), number(p, "y"), 80.0);
        Some(Rect { x, y, w, h })
    };
    taken.extend(port("in", 170.0));
    taken.extend(port("out", 170.0));

    // The placed nodes wired to `n`, with how far below its own top `n`'s port is.
    let neighbours = |n: &Json, feeding: bool| -> Vec<(Rect, f64)> {
        let (own, other) = if feeding {
            ("to", "from")
        } else {
            ("from", "to")
        };
        let id = text(n, "id");
        let mut found: Vec<(Rect, f64, f64)> = Vec::new();
        for w in items(graph, "wires").iter().filter(|w| end(w, own).0 == id) {
            let (node, name) = end(w, other);
            let offset = port_offset(n, end(w, own).1, !feeding);
            let (r, at) = match find(graph, node) {
                Some(m) => (rect(m), port_offset(m, name, feeding)),
                None if node == GROUP_IN => (port("in", 170.0), FIRST_PORT),
                None => (port("out", 170.0), FIRST_PORT),
            };
            if let Some(r) = r {
                found.push((r, offset, r.y + at - offset));
            }
        }
        // The first port's neighbour decides the height.
        found.sort_by(|a, b| a.1.total_cmp(&b.1));
        found.into_iter().map(|(r, _, y)| (r, y)).collect()
    };
    let waiting = |n: &Json| {
        let feeds = |w: &&Json| end(w, "to").0 == text(n, "id");
        let mut wires = items(graph, "wires").iter().filter(feeds);
        wires.any(|w| new.iter().any(|m| text(m, "id") == end(w, "from").0))
    };
    let right_of = |n: &Json| {
        let feeds = neighbours(n, true);
        let x = feeds.iter().map(|(r, _)| r.x + r.w + GAP);
        Some((x.reduce(f64::max)?, feeds[0].1))
    };
    let left_of = |n: &Json| {
        let fed = neighbours(n, false);
        let x = fed.iter().map(|(r, _)| r.x - GAP - size(n).0);
        Some((x.reduce(f64::min)?, fed[0].1))
    };

    // Below everything, for the start of something wired to nothing placed.
    let below = || match bounds(nodes) {
        Some((x, ..)) => {
            let bottom = taken.iter().map(|r| r.y + r.h).fold(f64::MIN, f64::max);
            (x, bottom + GAP)
        }
        None => (40.0, 40.0),
    };
    let fed_only = || new.iter().filter(|n| !waiting(n));
    let (n, (x, y)) = fed_only()
        .find_map(|n| Some((n, right_of(n)?)))
        .or_else(|| new.iter().find_map(|n| Some((n, right_of(n)?))))
        .or_else(|| new.iter().find_map(|n| Some((n, left_of(n)?))))
        .unwrap_or_else(|| (fed_only().next().unwrap_or(&new[0]), below()));

    let (w, h) = size(n);
    let free = |y: f64| {
        let r = Rect { x, y, w, h };
        !taken.iter().any(|t| r.near(t, MARGIN))
    };
    let y = (0..)
        .flat_map(|i| [y + i as f64 * STEP, y - i as f64 * STEP])
        .find(|y| free(*y))
        .expect("there is room below everything");
    Some((text(n, "id").to_string(), x, y))
}
