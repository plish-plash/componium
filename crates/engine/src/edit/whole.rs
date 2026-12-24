//! Laying out a graph where nothing has a place yet, as the examples are: each part a row
//! that flows from left to right, joined ports level with each other.
//!
//! Every node goes as far right as what it feeds allows, so parts line up at the mixer they
//! share. Each node then belongs to one of the nodes it feeds, which makes the graph a tree
//! drawn from its end: a node's first input continues its row, and what feeds the others
//! goes below, each branch as one piece.

use std::collections::BTreeSet;

use super::layout::{port_offset, size, Rect, GAP};
use super::*;

/// The space between rows.
const ROW: f64 = 30.0;
/// The top left corner of the first node.
const CORNER: f64 = 40.0;

/// A wire between two nodes, by index, with how far down each its port is.
struct Edge {
    from: usize,
    to: usize,
    out: f64,
    into: f64,
}

struct Layout {
    sizes: Vec<(f64, f64)>,
    edges: Vec<Edge>,
    x: Vec<Option<f64>>,
}

/// Nodes and the wires that pass between them, placed against each other.
#[derive(Default)]
struct Branch {
    nodes: Vec<(usize, f64)>,
    rects: Vec<Rect>,
}

impl Branch {
    /// Adds another branch at `y`, or as little below it as keeps the two apart.
    fn add(&mut self, other: Branch, mut y: f64) {
        loop {
            let clash = |r: &Rect| {
                let r = Rect { y: r.y + y, ..*r };
                let over = self.rects.iter().filter(|t| r.near(t, ROW));
                over.map(|t| t.y + t.h + ROW - r.y).reduce(f64::max)
            };
            match other.rects.iter().filter_map(clash).reduce(f64::max) {
                Some(down) => y += down.max(1.0),
                None => break,
            }
        }
        self.nodes
            .extend(other.nodes.iter().map(|(n, at)| (*n, at + y)));
        self.rects
            .extend(other.rects.iter().map(|r| Rect { y: r.y + y, ..*r }));
    }
}

/// Where each node of `graph` goes, in order.
pub(super) fn places(graph: &Json) -> Vec<(f64, f64)> {
    let nodes = items(graph, "nodes");
    let index = |id: &str| nodes.iter().position(|n| text(n, "id") == id);
    let mut edges: Vec<Edge> = items(graph, "wires")
        .iter()
        .filter_map(|w| {
            let ((from, out), (to, into)) = (end(w, "from"), end(w, "to"));
            let (from, to) = (index(from)?, index(to)?);
            let out = port_offset(&nodes[from], out, true);
            let into = port_offset(&nodes[to], into, false);
            Some(Edge {
                from,
                to,
                out,
                into,
            })
        })
        .collect();
    let order = flow_order(nodes.len(), &edges);
    // Wires back to an earlier node don't count (a loop is a mistake, but it can be drawn).
    let mut rank = vec![0; nodes.len()];
    for (i, &n) in order.iter().enumerate() {
        rank[n] = i;
    }
    edges.retain(|e| rank[e.from] < rank[e.to]);
    let mut layout = Layout {
        sizes: nodes.iter().map(size).collect(),
        edges,
        x: vec![None; nodes.len()],
    };

    // The harmony comes first, at the top.
    let is_context = |n: usize| text(&nodes[n], "type") == "context";
    let mut islands = layout.islands();
    islands.sort_by_key(|island| !island.iter().any(|&n| is_context(n)));
    let mut places = vec![(0.0, 0.0); nodes.len()];
    let mut top = CORNER;
    for island in &islands {
        layout.set_columns(island, &order);
        let mut ends: Vec<usize> = island.iter().copied().filter(|&n| layout.ends(n)).collect();
        ends.sort_by_key(|&n| !is_context(n));
        let mut drawn = Branch::default();
        for end in ends {
            // Level with what feeds it, if that is drawn as part of something else.
            let fed = layout.edges.iter().filter(|e| e.to == end).find_map(|e| {
                let from = drawn.nodes.iter().find(|(n, _)| *n == e.from)?;
                Some(from.1 + e.out - e.into)
            });
            let branch = layout.branch(end);
            drawn.add(branch, fed.unwrap_or(0.0));
        }
        let edge = |of: fn(&Rect) -> f64| drawn.rects.iter().map(of).fold(f64::INFINITY, f64::min);
        let (left, first) = (edge(|r| r.x), edge(|r| r.y));
        for &(n, y) in &drawn.nodes {
            let x = layout.x[n].unwrap_or(0.0);
            places[n] = (x - left + CORNER, y - first + top);
        }
        let bottoms = drawn.rects.iter().map(|r| r.y + r.h);
        top += bottoms.fold(f64::NEG_INFINITY, f64::max) - first + GAP;
    }
    places
}

/// The nodes, each after everything that feeds it. In a loop, the first node leads.
fn flow_order(count: usize, edges: &[Edge]) -> Vec<usize> {
    let mut waiting = vec![0; count];
    for e in edges {
        waiting[e.to] += 1;
    }
    let mut left: BTreeSet<usize> = (0..count).collect();
    let mut order = Vec::with_capacity(count);
    while let Some(&first) = left.first() {
        let ready = left.iter().copied().find(|&n| waiting[n] == 0);
        let n = ready.unwrap_or(first);
        left.remove(&n);
        order.push(n);
        for e in edges.iter().filter(|e| e.from == n) {
            waiting[e.to] -= 1;
        }
    }
    order
}

impl Layout {
    /// Whether nothing in the graph uses the node's outputs.
    fn ends(&self, n: usize) -> bool {
        !self.edges.iter().any(|e| e.from == n)
    }

    /// The nodes in sets that no wire joins, in the order of their first nodes.
    fn islands(&self) -> Vec<Vec<usize>> {
        let mut seen = vec![false; self.sizes.len()];
        let mut islands = Vec::new();
        for start in 0..seen.len() {
            if std::mem::replace(&mut seen[start], true) {
                continue;
            }
            let mut island = vec![start];
            let mut next = 0;
            while let Some(&n) = island.get(next) {
                next += 1;
                for e in &self.edges {
                    for (a, b) in [(e.from, e.to), (e.to, e.from)] {
                        if a == n && !std::mem::replace(&mut seen[b], true) {
                            island.push(b);
                        }
                    }
                }
            }
            island.sort_unstable();
            islands.push(island);
        }
        islands
    }

    fn right(&self, n: usize) -> Option<f64> {
        Some(self.x[n]? + self.sizes[n].0)
    }

    /// Sets the x of an island's nodes: from the end of its longest chain leftwards, each as
    /// close to what it feeds as it can be, then the same for each other end.
    fn set_columns(&mut self, island: &[usize], order: &[usize]) {
        let order: Vec<usize> = order
            .iter()
            .copied()
            .filter(|n| island.contains(n))
            .collect();
        // How far right each node has to be, counting from `start` where it has none.
        let reach = |layout: &Layout, start: Option<f64>| {
            let mut reach: Vec<Option<f64>> = layout.x.clone();
            for &n in &order {
                if reach[n].is_none() {
                    let feeds = layout.edges.iter().filter(|e| e.to == n);
                    let feeds = feeds.filter_map(|e| Some(reach[e.from]? + layout.sizes[e.from].0));
                    reach[n] = feeds.reduce(f64::max).map(|x| x + GAP).or(start);
                }
            }
            reach
        };
        let mut ends: Vec<usize> = island.iter().copied().filter(|&n| self.ends(n)).collect();
        let depth = reach(self, Some(0.0));
        ends.sort_by(|a, b| {
            depth[*b]
                .unwrap_or(0.0)
                .total_cmp(&depth[*a].unwrap_or(0.0))
        });
        let mut first = true;
        while !ends.is_empty() {
            // One that shares something with what has been set already.
            let known = reach(self, None);
            let i = ends.iter().position(|&n| known[n].is_some()).unwrap_or(0);
            let end = ends.remove(i);
            self.x[end] = if first { Some(0.0) } else { known[end] }.or(Some(0.0));
            first = false;
            for &n in order.iter().rev().filter(|&&n| n != end) {
                if self.x[n].is_none() {
                    let fed = self.edges.iter().filter(|e| e.from == n);
                    let left = fed.filter_map(|e| self.x[e.to]).reduce(f64::min);
                    self.x[n] = left.map(|x| x - GAP - self.sizes[n].0);
                }
            }
        }
    }

    /// Whether a wire crosses more than the space between neighbours.
    fn is_long(&self, e: &Edge) -> bool {
        match (self.right(e.from), self.x[e.to]) {
            (Some(right), Some(x)) => x - right > GAP + 1.0,
            _ => false,
        }
    }

    /// The wire that decides which row a node is in: from its first output, to a neighbour
    /// if it can be.
    fn row_wire(&self, n: usize) -> Option<usize> {
        let wires = (0..self.edges.len()).filter(|&i| self.edges[i].from == n);
        wires.min_by(|&a, &b| {
            let key = |i: usize| {
                let e = &self.edges[i];
                (e.out, self.is_long(e), e.to, e.into)
            };
            key(a).partial_cmp(&key(b)).expect("sizes are numbers")
        })
    }

    /// A node with everything that belongs to it, its top at 0.
    fn branch(&self, n: usize) -> Branch {
        let (w, h) = self.sizes[n];
        let x = self.x[n].unwrap_or(0.0);
        let mut branch = Branch {
            nodes: vec![(n, 0.0)],
            rects: vec![Rect { x, y: 0.0, w, h }],
        };
        let mut wires: Vec<usize> = (0..self.edges.len())
            .filter(|&i| self.edges[i].to == n && self.row_wire(self.edges[i].from) == Some(i))
            .collect();
        wires.sort_by(|&a, &b| self.edges[a].into.total_cmp(&self.edges[b].into));
        for i in wires {
            let e = &self.edges[i];
            let mut feed = self.branch(e.from);
            // Nothing should cover a wire that passes other nodes.
            if self.is_long(e) {
                let right = self.right(e.from).unwrap_or(0.0);
                feed.rects.push(Rect {
                    x: right,
                    y: e.out,
                    w: x - GAP - right,
                    h: 0.0,
                });
            }
            branch.add(feed, e.into - e.out);
        }
        branch
    }
}
