//! Headless inspection of a patch, for checking work without the editor or ears: what is
//! wrong with it ([`check`]), what each part plays ([`describe`]), what is on one wire
//! ([`probe`]) and how its render measures, as a whole and part by part ([`levels`]).

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fmt::Write;

use componium_synth::analysis::{self, Levels, BANDS};
use componium_theory::{Note, Ticks, PPQ};

use crate::control::Control;
use crate::engine::{Engine, LoopMode, Section};
use crate::graph::{
    describe as describe_value, section_key, CompileReport, Enter, GraphDoc, SinkOutput,
};
use crate::nodes::{spec_for, Fault, Sink};
use crate::offline::{self, RenderOptions};
use crate::spec::{NodeSpec, ParamKind, ParamValue, PortType};
use crate::value::Value;

/// Below this a bar counts as silent, in dBFS.
const SILENT_DB: f64 = -70.0;

/// The song's length in ticks: the arrangement, or `bars` bars without one.
pub fn length(engine: &Engine, bars: u32) -> Ticks {
    match engine.song_length() {
        0 => bars.max(1) * engine.meter().ticks_per_bar(),
        n => n,
    }
}

/// Seconds from the start of the song to `tick`, through the tempo map.
pub fn seconds_at(engine: &Engine, tick: Ticks) -> f64 {
    let map = engine.tempo_map();
    let mut seconds = 0.0;
    for (i, &(start, bpm)) in map.iter().enumerate() {
        if start >= tick {
            break;
        }
        let end = map.get(i + 1).map_or(tick, |&(t, _)| t.min(tick));
        seconds += (end - start) as f64 * 60.0 / (bpm * PPQ as f64);
    }
    seconds
}

/// A short label for a part: its group's title, else its node id.
pub fn label(engine: &Engine, node: &str) -> String {
    engine
        .doc()
        .parts
        .get(node)
        .cloned()
        .unwrap_or_else(|| node.to_string())
}

fn kind_of<'a>(doc: &'a GraphDoc, node: &str) -> &'a str {
    doc.nodes
        .iter()
        .find(|n| n.id == node)
        .map_or("", |n| n.kind.as_str())
}

/// The parts that play notes (instruments and MIDI outputs), as playback evaluates them.
fn note_parts(engine: &Engine, bars: u32) -> Vec<SinkOutput> {
    engine
        .song_notes(bars, true)
        .into_iter()
        .filter(|p| !matches!(p.sink, Sink::Control { .. }))
        .collect()
}

/// What is wrong with a value given to setting `name` of a node of kind `spec`, if
/// anything. The engine plays on with the default, or the nearest value in range.
pub(crate) fn setting_problem(spec: &NodeSpec, name: &str, value: &ParamValue) -> Option<String> {
    let Some(p) = spec.params.iter().find(|p| p.name == name) else {
        return Some(format!("{} has no setting '{name}'", spec.kind));
    };
    match (p.kind, value) {
        (
            ParamKind::Number { min, max, .. } | ParamKind::LogNumber { min, max, .. },
            ParamValue::Number(n),
        ) => (*n < min || *n > max).then(|| format!("{name} is {n}, outside {min} to {max}")),
        (ParamKind::Choice { options, .. }, ParamValue::Text(t)) => (!options
            .contains(&t.as_str()))
        .then(|| format!("{name} can't be '{t}', only {}", options.join(", "))),
        (ParamKind::Bool { .. }, ParamValue::Bool(_)) => None,
        (ParamKind::Number { .. } | ParamKind::LogNumber { .. }, _) => {
            Some(format!("{name} should be a number"))
        }
        (ParamKind::Bool { .. }, _) => Some(format!("{name} should be true or false")),
        (_, ParamValue::Text(_)) => None,
        _ => Some(format!("{name} should be text")),
    }
}

/// Mistakes in the document itself that the engine passes over: settings and section
/// overrides that don't exist or can't have their value, and inputs with several wires.
fn document_problems(doc: &GraphDoc) -> Vec<String> {
    let mut problems = Vec::new();
    for n in &doc.nodes {
        // An unknown kind is an issue in the compile report.
        let Some(spec) = spec_for(&n.kind) else {
            continue;
        };
        let mut params: Vec<_> = n.params.iter().collect();
        params.sort_by_key(|(name, _)| *name);
        for (name, value) in params {
            if let Some(what) = setting_problem(spec, name, value) {
                problems.push(format!("{}: {what}", n.id));
            }
        }
    }
    for s in &doc.sections {
        for (node, name, value) in &s.overrides {
            let Some(n) = doc.nodes.iter().find(|n| n.id == *node) else {
                problems.push(format!("section {}: no node '{node}' to change", s.name));
                continue;
            };
            let what = spec_for(&n.kind).and_then(|spec| setting_problem(spec, name, value));
            if let Some(what) = what {
                problems.push(format!("section {}: {node}: {what}", s.name));
            }
        }
    }
    let mut wired = HashSet::new();
    for w in &doc.wires {
        if !wired.insert((&w.to_node, &w.to_port)) {
            problems.push(format!(
                "{}: more than one wire into '{}'",
                w.to_node, w.to_port
            ));
        }
    }
    problems
}

/// Everything that looks wrong: the compile report's issues, mistakes in the document that
/// the engine passes over, parts that never play, outputs that go nowhere, and instruments
/// whose sound never reaches an Audio out.
pub fn check(engine: &Engine, report: &CompileReport, bars: u32) -> Vec<String> {
    let doc = engine.doc();
    let mut problems: Vec<String> = report
        .issues
        .iter()
        .map(|i| format!("{}: {}", i.node, i.message))
        .collect();
    problems.extend(document_problems(doc));
    let parts = note_parts(engine, bars);
    for p in &parts {
        if p.notes.is_empty() {
            problems.push(format!("{}: plays no notes", p.node));
        }
    }
    for n in &doc.nodes {
        let Some(spec) = spec_for(&n.kind) else {
            continue;
        };
        let used = doc.wires.iter().any(|w| w.from_node == n.id);
        if !spec.outputs.is_empty() && !used && n.kind != "context" {
            problems.push(format!(
                "{}: nothing uses its output ({})",
                n.id, spec.title
            ));
        }
    }
    for p in parts.iter().filter(|p| matches!(p.sink, Sink::Instrument)) {
        if !reaches_output(doc, &p.node) {
            problems.push(format!("{}: its sound never reaches an Audio out", p.node));
        }
    }
    problems
}

/// Whether audio from `node` reaches an `audio_out`, following wires forward.
pub(crate) fn reaches_output(doc: &GraphDoc, node: &str) -> bool {
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from([node.to_string()]);
    while let Some(n) = queue.pop_front() {
        if kind_of(doc, &n) == "audio_out" {
            return true;
        }
        for w in doc.wires.iter().filter(|w| w.from_node == n) {
            if seen.insert(w.to_node.clone()) {
                queue.push_back(w.to_node.clone());
            }
        }
    }
    false
}

/// What the patch plays, as text: tempo, meter and sections, the harmony every four
/// bars, then each part's notes (count per bar, pitch, velocity and length ranges, most
/// notes at once) and a piano roll of its first `roll_bars` bars, and the rules that
/// Counterpoint nodes broke. With `only`, an index into the engine's sections, just that
/// section (bars still count from the start of the song).
pub fn describe(engine: &Engine, bars: u32, roll_bars: u32, only: Option<usize>) -> String {
    let mut out = String::new();
    let meter = engine.meter();
    let bar = meter.ticks_per_bar();
    let len = length(engine, bars);
    let total_bars = len.div_ceil(bar);
    let sections = engine.sections();
    // The span described.
    let (from, to) = only.map_or((0, len), |i| (sections[i].start, sections[i].end()));
    let _ = writeln!(
        out,
        "{} bpm, {}/{}, {} bars, {:.1} s",
        engine.bpm(),
        meter.beats,
        meter.unit,
        total_bars,
        seconds_at(engine, len)
    );
    let states = engine.states();
    for (i, s) in sections.iter().enumerate() {
        if only.is_some_and(|o| o != i) {
            continue;
        }
        let _ = writeln!(
            out,
            "  section {} (time {}): bars {}-{}{}",
            s.name,
            s.repeat,
            s.start / bar + 1,
            s.end() / bar,
            s.bpm.map_or(String::new(), |b| format!(", {b} bpm"))
        );
        if !states.is_empty() {
            let name = |i: usize| section_label(&sections[i]);
            let leads = |t: &usize| sections[*t].via == Some(i);
            if let Some(t) = (0..sections.len()).find(leads) {
                let _ = writeln!(out, "    plays once on the way to {}", name(t));
                continue;
            }
            let enters = match s.enter {
                Enter::Bars(1) => "next bar".into(),
                Enter::Bars(n) => format!("next {n} bars"),
                Enter::End => "section end".to_string(),
            };
            let via = s.via.map_or(String::new(), |v| format!(" via {}", name(v)));
            let then = s
                .then
                .map_or("repeats".into(), |t| format!("then {}", name(t)));
            let _ = writeln!(
                out,
                "    {then}; when requested, enters at the {enters}{via}"
            );
        }
    }
    if !states.is_empty() {
        let _ = writeln!(out, "  states: {}", states.join(", "));
    }

    for (name, value) in engine.params() {
        let _ = writeln!(out, "  game parameter {name} = {value}");
    }

    if let Some(ctx) = engine.doc().nodes.iter().find(|n| n.kind == "context") {
        let _ = writeln!(out, "\nHarmony (the Harmonic context, by 4-bar block):");
        // Each block's key and chords; a run of identical blocks prints once. Blocks start
        // with their section, whose own time they are in.
        let mut runs: Vec<(Ticks, Ticks, String)> = Vec::new();
        let mut tick = from;
        while tick < to {
            let section = sections.iter().find(|s| tick >= s.start && tick < s.end());
            let end = (tick + 4 * bar).min(section.map_or(to, |s| s.end()));
            let mut text = String::new();
            for port in ["key", "chords"] {
                if let Ok(t) = engine.probe_at(&ctx.id, Some(port), tick) {
                    if !t.is_empty() {
                        let _ = write!(text, "\n    {port}: {}", one_line(&t));
                    }
                }
            }
            match runs.last_mut() {
                Some(run) if run.2 == text => run.1 = end,
                _ => runs.push((tick, end, text)),
            }
            tick = end;
        }
        for (first, end, text) in runs {
            let _ = writeln!(
                out,
                "  bars {}-{}:{text}",
                first / bar + 1,
                end.div_ceil(bar)
            );
        }
    }

    for p in note_parts(engine, bars) {
        let kind = kind_of(engine.doc(), &p.node);
        let _ = writeln!(
            out,
            "\n{} ({kind}, node {})",
            label(engine, &p.node),
            p.node
        );
        // From the start of the span.
        let notes: Vec<Note> = p
            .notes
            .iter()
            .filter(|n| n.start >= from && n.start < to)
            .map(|n| Note {
                start: n.start - from,
                ..*n
            })
            .collect();
        let notes: Vec<&Note> = notes.iter().collect();
        if notes.is_empty() {
            let _ = writeln!(out, "  no notes");
            continue;
        }
        let first = (from / bar) as usize;
        let mut per_bar = vec![0usize; (to - from).div_ceil(bar) as usize];
        for n in &notes {
            per_bar[(n.start / bar) as usize] += 1;
        }
        let _ = writeln!(
            out,
            "  {} notes; per bar: {}",
            notes.len(),
            bar_counts(&per_bar, first)
        );
        let silent: Vec<usize> = (0..per_bar.len())
            .filter(|&i| per_bar[i] == 0)
            .map(|i| i + first)
            .collect();
        if !silent.is_empty() && silent.len() < per_bar.len() {
            let _ = writeln!(out, "  no notes start in bars {}", bar_ranges(&silent));
        }
        let key = |n: &&&componium_theory::Note| n.pitch.tuning().to_midi(n.pitch.step()).0;
        let low = notes.iter().min_by_key(key).unwrap();
        let high = notes.iter().max_by_key(key).unwrap();
        let vel = |f: fn(u8, u8) -> u8| notes.iter().map(|n| n.velocity).reduce(f).unwrap();
        let sixteenths = |t: Ticks| t as f64 / (PPQ / 4) as f64;
        let durations = notes.iter().map(|n| n.duration);
        let _ = writeln!(
            out,
            "  pitch {}-{}, velocity {}-{}, length {:.1}-{:.1} sixteenths, up to {} at once",
            low.pitch,
            high.pitch,
            vel(u8::min),
            vel(u8::max),
            sixteenths(durations.clone().min().unwrap()),
            sixteenths(durations.max().unwrap()),
            max_overlap(&notes)
        );
        if roll_bars > 0 {
            out.push_str(&roll(&notes, bar, roll_bars.min((to - from).div_ceil(bar))));
        }
    }
    if engine.doc().nodes.iter().any(|n| n.kind == "counterpoint") {
        out.push_str(&counterpoint(engine, len, only));
    }
    out
}

/// A section's name, with which time it comes round if that isn't the first: "A#2".
fn section_label(s: &Section) -> String {
    match s.repeat {
        0 | 1 => s.name.clone(),
        n => format!("{}#{n}", s.name),
    }
}

/// What the transport is doing: where it is, what it loops, what comes next, and the values
/// of the game parameters.
pub fn playback(engine: &Engine, now: f64) -> String {
    let position = engine.position(now);
    let (bar, beat, _) = engine.meter().position(position.song);
    let label = |i: usize| engine.sections().get(i).map(section_label);
    let states = engine.state().is_some();
    let what = if states { "state" } else { "section" };
    let mut out = format!(
        "{} bar {} beat {}",
        if engine.is_playing() {
            "playing:"
        } else {
            "stopped; the next play starts at"
        },
        bar + 1,
        beat + 1
    );
    if let Some(section) = position.section.and_then(label) {
        let _ = write!(out, ", section {section}");
    }
    let _ = write!(out, ", {} bpm", num(position.bpm));
    if position.bpm != engine.bpm() {
        let _ = write!(out, " (the song's tempo is {})", num(engine.bpm()));
    }
    out.push('\n');
    if let Some(state) = engine.state() {
        let _ = writeln!(out, "state: {state} (of {})", engine.states().join(", "));
    } else {
        let _ = match engine.loop_mode() {
            LoopMode::Off => writeln!(out, "loops: nothing"),
            LoopMode::Song => writeln!(out, "loops: the song"),
            LoopMode::Section(i) => {
                writeln!(out, "loops: section {}", label(i).unwrap_or_default())
            }
        };
    }
    if let Some(next) = engine.cued().and_then(label) {
        let _ = writeln!(out, "next {what}: {next}, at a bar line");
    }
    for (name, value) in engine.params() {
        let _ = writeln!(out, "game parameter {name}: {}", num(value));
    }
    out
}

/// The index of the section called `name`: "A", or "A#2" for the second time it comes.
pub fn find_section(engine: &Engine, name: &str) -> Result<usize, String> {
    let sections = engine.sections();
    let key = section_key(name);
    let labels: Vec<String> = sections.iter().map(section_label).collect();
    labels
        .iter()
        .position(|l| section_key(l) == key)
        .ok_or_else(|| match labels.as_slice() {
            [] => format!("no section '{name}': the patch has no arrangement"),
            _ => format!("no section '{name}', only {}", labels.join(", ")),
        })
}

/// The most minor issues listed for each phrase of counterpoint: the costliest.
const MINOR_FAULTS: usize = 6;

/// What the Counterpoint nodes got wrong, phrase by phrase: every rule broken, and the
/// costliest minor issues.
fn counterpoint(engine: &Engine, length: Ticks, only: Option<usize>) -> String {
    let bar = engine.meter().ticks_per_bar();
    let beat = bar / engine.meter().beats as Ticks;
    let mut by_node: Vec<(String, String)> = Vec::new();
    let spans: Vec<Option<usize>> = match (only, engine.sections().len()) {
        (Some(i), _) => vec![Some(i)],
        (None, 0) => vec![None],
        (None, n) => (0..n).map(Some).collect(),
    };
    for section in spans {
        let (start, end) = section.map_or((0, length), |i| {
            let s = &engine.sections()[i];
            (s.start, s.end())
        });
        for (node, phrases) in engine.phrases(section, length) {
            let mut out = String::new();
            for p in &phrases {
                let first = start + p.start;
                // A section can end before its last phrase does.
                let heard = |f: &&Fault| start + f.at < end;
                let (broken, mut minor): (Vec<&Fault>, Vec<&Fault>) =
                    p.faults.iter().filter(heard).partition(|f| f.broken);
                let _ = writeln!(
                    out,
                    "  bars {}-{}: {} broken, {} minor (cost {:.1})",
                    first / bar + 1,
                    (first + p.length).min(end).div_ceil(bar),
                    broken.len(),
                    minor.len(),
                    p.cost
                );
                let more = minor.len().saturating_sub(MINOR_FAULTS);
                minor.sort_by(|a, b| b.cost.total_cmp(&a.cost));
                minor.truncate(MINOR_FAULTS);
                let mut listed = [broken, minor].concat();
                listed.sort_by_key(|f| f.at);
                for f in listed {
                    let at = start + f.at;
                    let weight = match f.broken {
                        true => "BROKEN".to_string(),
                        false => format!("cost {:.1}", f.cost),
                    };
                    let _ = writeln!(
                        out,
                        "    bar {} beat {}: {} ({}), {weight}",
                        at / bar + 1,
                        num((at % bar) as f64 / beat as f64 + 1.0),
                        f.rule,
                        f.notes
                    );
                }
                if more > 0 {
                    let _ = writeln!(out, "    and {more} more minor");
                }
            }
            match by_node.iter_mut().find(|(n, _)| *n == node) {
                Some((_, text)) => text.push_str(&out),
                None => by_node.push((node, out)),
            }
        }
    }
    let mut out = String::new();
    for (node, text) in by_node {
        let _ = write!(out, "\nCounterpoint rules (node {node}):\n{text}");
    }
    out
}

/// A number to two decimals at most.
fn num(v: f64) -> String {
    ((v * 100.0).round() / 100.0).to_string()
}

/// What is on one of a node's outputs (by default, the one its preview shows) in the 4-bar
/// block holding bar `bar` of the song, counted from 1: the editor's text for it, and a
/// piano roll for notes.
pub fn probe(engine: &Engine, node: &str, port: Option<&str>, bar: u32) -> Result<String, String> {
    let spec = spec_for(kind_of(engine.doc(), node)).ok_or_else(|| format!("no node '{node}'"))?;
    let names: Vec<&str> = spec.outputs.iter().map(|p| p.name).collect();
    let output = match port {
        Some(name) => spec.outputs.iter().find(|p| p.name == name),
        None => spec.outputs.get(spec.preview_output()),
    };
    let output = output.ok_or_else(|| match (port, names.as_slice()) {
        (_, []) => format!("'{node}' ({}) has no outputs", spec.kind),
        (Some(name), _) => format!(
            "'{node}' ({}) has no output '{name}', only {}",
            spec.kind,
            names.join(", ")
        ),
        (None, _) => format!("'{node}' has no output to show"),
    })?;
    if output.ty == PortType::Audio {
        return Err(format!(
            "'{node}.{}' is sound: `render --solo {node}` measures it",
            output.name
        ));
    }

    let meter = engine.meter();
    let ticks = meter.ticks_per_bar();
    let tick = (bar.max(1) - 1).saturating_mul(ticks);
    let length = engine.song_length();
    if length > 0 && tick >= length {
        return Err(format!("the song has only {} bars", length / ticks));
    }
    let (value, start) = engine
        .value_at(node, Some(output.name), tick)
        .map_err(|e| format!("'{node}.{}': {e}", output.name))?;

    // Values are in the section's own time, so its bars are what the text counts.
    let section = engine
        .sections()
        .iter()
        .find(|s| tick >= s.start && tick < s.end());
    let first = start / ticks + 1;
    let last = section.map_or(first + 3, |s| (first + 3).min((s.end() - s.start) / ticks));
    let place = section.map_or(String::new(), |s| {
        format!(" of section {} (time {})", s.name, s.repeat)
    });
    // A control that is one number is the one at this bar: it may be gliding.
    let bars = match &value {
        Value::Control(Control::Constant(_)) => {
            let from = section.map_or(0, |s| s.start);
            format!("bar {}", (tick - from) / ticks + 1)
        }
        _ => format!("bars {first}-{last}"),
    };
    let mut out = format!(
        "{node}.{} ({}), {bars}{place}\n",
        output.name,
        output.ty.name()
    );
    let window = (last + 1 - first) * ticks;
    if let Value::Notes(notes) = &value {
        // From the start of the block, as the roll draws them.
        let notes: Vec<Note> = notes
            .iter()
            .filter(|n| n.start >= start && n.start - start < window)
            .map(|n| Note {
                start: n.start - start,
                ..*n
            })
            .collect();
        let _ = writeln!(out, "{} notes", notes.len());
        out.push_str(&roll(
            &notes.iter().collect::<Vec<_>>(),
            ticks,
            window / ticks,
        ));
    } else {
        let _ = writeln!(out, "{}", describe_value(&value, meter));
    }
    Ok(out)
}

/// A value's description on one line. Timeline lines ("bar  name  notes...") become
/// "bar: name (notes)", separated by dots.
fn one_line(text: &str) -> String {
    let lines: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let words: Vec<&str> = l.split_whitespace().collect();
            match words.as_slice() {
                [bar, name, notes @ ..] if bar.parse::<u32>().is_ok() && !notes.is_empty() => {
                    format!("{bar}: {name} ({})", notes.join(" "))
                }
                _ => words.join(" "),
            }
        })
        .collect();
    lines.join(" · ")
}

/// Notes per bar, as a list for a few bars, or as runs ("bars 1-8: 4 · 9-24: 16"). The
/// first is bar `first`, counted from 0.
fn bar_counts(per_bar: &[usize], first: usize) -> String {
    let mut runs: Vec<(usize, usize, usize)> = Vec::new();
    for (i, &n) in per_bar.iter().enumerate() {
        match runs.last_mut() {
            Some(r) if r.2 == n => r.1 = i,
            _ => runs.push((i, i, n)),
        }
    }
    if per_bar.len() <= 16 && runs.len() > 2 {
        return per_bar
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(" ");
    }
    let runs: Vec<String> = runs
        .iter()
        .map(|&(a, b, n)| (a + first, b + first, n))
        .map(|(a, b, n)| {
            if a == b {
                format!("{}: {n}", a + 1)
            } else {
                format!("{}-{}: {n}", a + 1, b + 1)
            }
        })
        .collect();
    format!("bars {}", runs.join(" · "))
}

/// Bar indexes (from 0) as numbered ranges: "1-8, 57-64".
fn bar_ranges(bars: &[usize]) -> String {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for &b in bars {
        match ranges.last_mut() {
            Some(r) if r.1 + 1 == b => r.1 = b,
            _ => ranges.push((b, b)),
        }
    }
    ranges
        .iter()
        .map(|&(a, b)| {
            if a == b {
                (a + 1).to_string()
            } else {
                format!("{}-{}", a + 1, b + 1)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The most notes sounding at once.
fn max_overlap(notes: &[&componium_theory::Note]) -> usize {
    let mut edges: Vec<(Ticks, i32)> = notes
        .iter()
        .flat_map(|n| [(n.start, 1), (n.end(), -1)])
        .collect();
    // Ends before starts at the same tick: back-to-back notes don't overlap.
    edges.sort();
    let mut now = 0;
    let mut most = 0;
    for (_, d) in edges {
        now += d;
        most = most.max(now);
    }
    most as usize
}

/// A text piano roll over the first `bars` bars: one row per pitch played (highest
/// first), one column per sixteenth. `X` starts a loud note (velocity 100 or more), `x` a
/// softer one, `-` holds it, `|` marks bar lines.
fn roll(notes: &[&componium_theory::Note], bar: Ticks, bars: u32) -> String {
    let step = PPQ / 4;
    let columns = (bar / step) as usize;
    let end = bars * bar;
    let mut rows: BTreeMap<i32, (String, Vec<u8>)> = BTreeMap::new();
    for n in notes.iter().filter(|n| n.start < end) {
        let key = n.pitch.tuning().to_midi(n.pitch.step()).0;
        let row = rows
            .entry(key)
            .or_insert_with(|| (n.pitch.to_string(), vec![b'.'; columns * bars as usize]));
        let first = (n.start / step) as usize;
        let last = (n.end().min(end).saturating_sub(1) / step) as usize;
        for c in first..=last.max(first) {
            if c < row.1.len() && row.1[c] == b'.' {
                row.1[c] = b'-';
            }
        }
        if first < row.1.len() {
            row.1[first] = if n.velocity >= 100 { b'X' } else { b'x' };
        }
    }
    let mut out = String::new();
    for (name, cells) in rows.values().rev() {
        let line: Vec<String> = cells
            .chunks(columns)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect();
        let _ = writeln!(out, "  {name:>5} |{}|", line.join("|"));
    }
    out
}

/// One line of measurements.
fn levels_line(l: &Levels) -> String {
    format!(
        "peak {:.1} dBFS (true {:.1}), RMS {:.1}, loudness {:.1} LUFS, crest {:.1} dB, \
         width {:.2}, centroid {:.0} Hz, clipped {}",
        l.peak, l.true_peak, l.rms, l.lufs, l.crest, l.width, l.centroid, l.clipped
    )
}

/// Where each bar of the song starts in its audio, in stereo frames, and where the last ends.
fn bar_bounds(engine: &Engine, frames: usize, sample_rate: u32, bars: u32) -> Vec<usize> {
    let bar = engine.meter().ticks_per_bar();
    let total = length(engine, bars).div_ceil(bar);
    (0..=total)
        .map(|b| ((seconds_at(engine, b * bar) * sample_rate as f64) as usize).min(frames))
        .collect()
}

/// A level in a table: whole decibels, or `-` for silence.
fn cell(db: f64) -> String {
    if db < SILENT_DB {
        "-".to_string()
    } else {
        format!("{db:.0}")
    }
}

/// One render, measured bar by bar.
struct Measured {
    name: String,
    /// RMS of each bar, in dBFS.
    rms: Vec<f64>,
    /// Mean square of each bar in each octave band.
    bands: Vec<[f64; BANDS.len()]>,
}

impl Measured {
    fn new(name: String, audio: &[f32], sample_rate: u32, bounds: &[usize]) -> Measured {
        Measured {
            name,
            rms: bounds
                .windows(2)
                .map(|w| analysis::db(analysis::rms(&audio[2 * w[0]..2 * w[1]])))
                .collect(),
            bands: analysis::band_powers(audio, sample_rate, bounds),
        }
    }

    /// The bands averaged over the bars that aren't silent, so a part that plays in one
    /// section compares with one that plays throughout.
    fn average_bands(&self) -> [f64; BANDS.len()] {
        let mut sum = [0.0; BANDS.len()];
        let mut bars = 0;
        for (bands, _) in self.sounding() {
            bars += 1;
            for (s, p) in sum.iter_mut().zip(bands) {
                *s += p;
            }
        }
        sum.map(|s| s / bars.max(1) as f64)
    }

    /// The bands and index of each bar that isn't silent.
    fn sounding(&self) -> impl Iterator<Item = (&[f64; BANDS.len()], usize)> {
        let bars = self.bands.iter().zip(&self.rms).enumerate();
        bars.filter(|(_, (_, &rms))| rms >= SILENT_DB)
            .map(|(i, (bands, _))| (bands, i))
    }
}

/// A row of band levels (mean squares), under [`band_header`].
fn band_cells(bands: &[f64; BANDS.len()]) -> String {
    bands
        .iter()
        .map(|p| format!("  {:>4}", cell(analysis::db(p.sqrt()))))
        .collect()
}

fn band_header() -> String {
    BANDS.iter().map(|b| format!("  {b:>4}")).collect()
}

/// Renders the patch and measures it: the mix, then (with `parts`) each instrument
/// played alone through the rest of the patch, with the level of each by octave band and
/// by bar. `spectrum` adds the mix's (or the solo's) octave bands for every bar. Returns
/// the mix and the report.
pub fn levels(
    engine: &Engine,
    bpm: f64,
    options: &RenderOptions,
    parts: bool,
    spectrum: bool,
) -> (Vec<f32>, offline::RenderStats, String) {
    let doc = engine.doc();
    let sr = options.sample_rate;
    let (mix, stats) = offline::render_with(doc, bpm, options);
    let mut out = String::new();
    let what = options
        .solo
        .as_deref()
        .map_or("Mix".to_string(), |s| format!("Solo {s}"));
    let _ = writeln!(out, "{what}: {}", levels_line(&analysis::analyze(&mix, sr)));

    let measure = |name: String, audio: &[f32]| {
        let bounds = bar_bounds(engine, audio.len() / 2, sr, options.bars);
        Measured::new(name, audio, sr, &bounds)
    };
    let mut columns = vec![measure(what.clone(), &mix)];
    if parts && options.solo.is_none() {
        let instruments: Vec<String> = note_parts(engine, options.bars)
            .into_iter()
            .filter(|p| matches!(p.sink, Sink::Instrument))
            .map(|p| p.node)
            .collect();
        if !instruments.is_empty() {
            let _ = writeln!(out, "\nEach part alone, through the rest of the patch:");
        }
        for node in instruments {
            let solo = RenderOptions {
                solo: Some(node.clone()),
                profile: false,
                ..options.clone()
            };
            let (audio, _) = offline::render_with(doc, bpm, &solo);
            let name = label(engine, &node);
            let _ = writeln!(
                out,
                "  {name}: {}",
                levels_line(&analysis::analyze(&audio, sr))
            );
            columns.push(measure(name, &audio));
        }
    }
    let width = |name: &str| name.chars().count().clamp(5, 12);
    let short = |name: &str| name.chars().take(12).collect::<String>();

    let _ = writeln!(
        out,
        "\nRMS by octave band (Hz), over the bars each plays in (dBFS; - is silent):"
    );
    let names = columns.iter().map(|c| width(&c.name)).max().unwrap_or(5);
    let _ = writeln!(out, "  {:names$}{}", "", band_header());
    for c in &columns {
        let cells = band_cells(&c.average_bands());
        let _ = writeln!(out, "  {:names$}{cells}", short(&c.name));
    }

    let _ = writeln!(out, "\nRMS per bar (dBFS; - is silent):");
    let mut header = String::from("  bar");
    for c in &columns {
        let _ = write!(header, "  {:>w$}", short(&c.name), w = width(&c.name));
    }
    let _ = writeln!(out, "{header}");
    let rows = columns.first().map_or(0, |c| c.rms.len());
    for b in 0..rows {
        let mut line = format!("  {:>3}", b + 1);
        for c in &columns {
            let _ = write!(line, "  {:>w$}", cell(c.rms[b]), w = width(&c.name));
        }
        let _ = writeln!(out, "{line}");
    }

    if spectrum {
        let _ = writeln!(
            out,
            "\n{what}, RMS per bar by octave band (Hz; dBFS; silent bars left out):"
        );
        let _ = writeln!(out, "  bar{}", band_header());
        for (bands, b) in columns[0].sounding() {
            let _ = writeln!(out, "  {:>3}{}", b + 1, band_cells(bands));
        }
    }
    (mix, stats, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::parse_graph;
    use crate::json::Json;

    fn engine(patch: &str) -> (Engine, CompileReport) {
        let doc = parse_graph(&Json::parse(patch).unwrap()).unwrap();
        let mut e = Engine::new();
        e.synchronous = true;
        let report = e.set_graph(&doc);
        e.set_bpm(0.0, 120.0);
        (e, report)
    }

    const TWO_PARTS: &str = r#"{"nodes":[
      {"id":"s","type":"scale","params":{}},
      {"id":"q","type":"sequencer","params":{"degrees":"1 3 5 8"}},
      {"id":"a","type":"poly_synth","params":{}},
      {"id":"r","type":"pattern","params":{"pattern":"x...............","step":"1/16"}},
      {"id":"d","type":"drum","params":{}},
      {"id":"k","type":"drum_synth","params":{}},
      {"id":"m","type":"mixer","params":{}},
      {"id":"o","type":"audio_out","params":{}},
      {"id":"spare","type":"scale","params":{}}],
     "wires":[{"from":{"node":"s","port":"scale"},"to":{"node":"q","port":"scale"}},
              {"from":{"node":"q","port":"notes"},"to":{"node":"a","port":"notes"}},
              {"from":{"node":"r","port":"rhythm"},"to":{"node":"d","port":"rhythm"}},
              {"from":{"node":"d","port":"notes"},"to":{"node":"k","port":"notes"}},
              {"from":{"node":"a","port":"audio"},"to":{"node":"m","port":"a"}},
              {"from":{"node":"m","port":"audio"},"to":{"node":"o","port":"audio"}}]}"#;

    #[test]
    fn check_finds_loose_ends() {
        let (e, report) = engine(TWO_PARTS);
        let problems = check(&e, &report, 2);
        assert!(problems
            .iter()
            .any(|p| p.starts_with("spare: nothing uses")));
        assert!(problems.iter().any(|p| p.starts_with("k: nothing uses")));
        assert!(problems
            .iter()
            .any(|p| p == "k: its sound never reaches an Audio out"));
        assert!(
            !problems.iter().any(|p| p.starts_with("a:")),
            "{problems:?}"
        );
    }

    #[test]
    fn check_finds_settings_the_engine_ignores() {
        let patch = r#"{"nodes":[
            {"id":"s","type":"scale","params":{"scale":"dorian","rot":"D"}},
            {"id":"a","type":"poly_synth","params":{"level":99,"cutoff":"high"}},
            {"id":"o","type":"audio_out","params":{}}],
          "wires":[{"from":{"node":"a","port":"audio"},"to":{"node":"o","port":"audio"}},
            {"from":{"node":"a","port":"audio"},"to":{"node":"o","port":"audio"}}],
          "arrangement":{"sections":[{"name":"A","bars":1,
            "overrides":{"gone":{"x":1},"s":{"root":"H"}}}]}}"#;
        let (e, report) = engine(patch);
        let problems = check(&e, &report, 1).join("\n");
        for expected in [
            "s: scale has no setting 'rot'",
            "s: scale can't be 'dorian', only Major, ",
            "a: level is 99, outside -40 to 6",
            "a: cutoff should be a number",
            "section A: no node 'gone' to change",
            "section A: s: root can't be 'H', only C, ",
            "o: more than one wire into 'audio'",
        ] {
            assert!(problems.contains(expected), "{expected}: {problems}");
        }
    }

    #[test]
    fn probe_shows_one_output() {
        let (e, _) = engine(TWO_PARTS);
        let show = |node, port, bar| probe(&e, node, port, bar);
        assert_eq!(
            show("s", None, 1).unwrap(),
            "s.scale (scale), bars 1-4\nC Major · C D E F G A B\n"
        );
        let text = show("d", None, 6).unwrap();
        assert!(
            text.starts_with("d.notes (notes), bars 5-8\n4 notes\n"),
            "{text}"
        );
        assert!(
            text.contains("   C2 |x...............|x...............|"),
            "{text}"
        );
        assert!(show("s", Some("notes"), 1).unwrap_err().contains("scale"));
        assert!(show("a", None, 1).unwrap_err().contains("--solo a"));
        assert!(show("o", None, 1).unwrap_err().contains("no outputs"));
        assert!(show("nope", None, 1).unwrap_err().contains("no node"));
    }

    const SECTIONS: &str = r#"{"nodes":[
        {"id":"s","type":"scale","params":{}},
        {"id":"c","type":"context","params":{}},
        {"id":"p","type":"pattern","params":{"pattern":"x...","step":"1/4"}},
        {"id":"q","type":"sequencer","params":{"degrees":"1"}},
        {"id":"a","type":"poly_synth","params":{}}],
      "wires":[{"from":{"node":"s","port":"scale"},"to":{"node":"c","port":"key"}},
        {"from":{"node":"p","port":"rhythm"},"to":{"node":"q","port":"rhythm"}},
        {"from":{"node":"q","port":"notes"},"to":{"node":"a","port":"notes"}}],
      "arrangement":{"sections":[{"name":"A","bars":2,"overrides":{}},
        {"name":"B","bars":4,"overrides":{"s":{"root":"D"}}},
        {"name":"A","bars":2,"overrides":{"p":{"pattern":"x.x."}}}]}}"#;

    #[test]
    fn describe_one_section() {
        let (e, _) = engine(SECTIONS);
        assert_eq!(find_section(&e, "a"), Ok(0));
        assert_eq!(find_section(&e, "A#2"), Ok(2));
        assert_eq!(
            find_section(&e, "C").unwrap_err(),
            "no section 'C', only A, B, A#2"
        );
        let text = describe(&e, 8, 4, Some(1));
        assert!(text.contains("section B (time 1): bars 3-6"), "{text}");
        assert!(!text.contains("section A"), "{text}");
        assert!(text.contains("  bars 3-6:\n    key: D Major"), "{text}");
        assert!(text.contains("4 notes; per bar: bars 3-6: 1"), "{text}");
        assert!(!text.contains("C Major"), "{text}");
        let text = describe(&e, 8, 4, Some(2));
        assert!(text.contains("4 notes; per bar: bars 7-8: 2"), "{text}");
        assert!(
            text.contains("   C4 |x---....x---....|x---....x---....|"),
            "{text}"
        );
    }

    #[test]
    fn playing_from_a_section() {
        let play = |e: &mut Engine, now: f64, section: &str| {
            let args = Json::obj(vec![("section", Json::str(section))]);
            crate::api::handle(e, now, 1, "play", &args).map(|_| playback(e, now))
        };
        let (mut e, _) = engine(SECTIONS);
        let text = playback(&e, 0.0);
        assert!(
            text.starts_with("stopped; the next play starts at bar 1"),
            "{text}"
        );
        assert!(play(&mut e, 0.0, "C").unwrap_err().contains("only A, B"));
        assert!(!e.is_playing());
        let text = play(&mut e, 0.0, "B").unwrap();
        assert!(
            text.starts_with("playing: bar 3 beat 1, section B, 120 bpm\nloops: the song"),
            "{text}"
        );
        // While playing, it moves there at once.
        let text = play(&mut e, 1.0, "A#2").unwrap();
        assert!(
            text.starts_with("playing: bar 7 beat 1, section A#2"),
            "{text}"
        );

        // In Perform mode it is cued, and states are requested.
        e.set_perform(true);
        let text = play(&mut e, 1.5, "B").unwrap();
        assert!(text.contains("next section: B, at a bar line"), "{text}");
        let states = SECTIONS.replace(r#""sections":"#, r#""mode":"states","sections":"#);
        let (mut e, _) = engine(&states);
        let text = play(&mut e, 0.0, "A").unwrap();
        assert!(text.contains("state: A (of A, B)"), "{text}");
        let text = play(&mut e, 0.5, "B").unwrap();
        assert!(text.contains("next state: B, at a bar line"), "{text}");
    }

    #[test]
    fn harmony_blocks_start_with_their_section() {
        let (e, _) = engine(SECTIONS);
        let text = describe(&e, 8, 0, None);
        for bars in ["1-2", "3-6", "7-8"] {
            assert!(text.contains(&format!("  bars {bars}:\n")), "{text}");
        }
    }

    #[test]
    fn describe_lists_broken_counterpoint_rules() {
        // The soprano may only sing C and G, which both clash with the bass's C#.
        let patch = r#"{"nodes":[
            {"id":"r","type":"pattern","params":{"pattern":"x","step":"1/1"}},
            {"id":"s","type":"scale","params":{"root":"C#"}},
            {"id":"k","type":"scale","params":{"scale":"Custom","notes":"C G"}},
            {"id":"q","type":"sequencer","params":{"degrees":"1","octave":3}},
            {"id":"cp","type":"counterpoint","params":{"bars":4,"soprano":"Free",
              "alto":"Off","tenor":"Off","bass":"Fixed"}}],
          "wires":[{"from":{"node":"r","port":"rhythm"},"to":{"node":"q","port":"rhythm"}},
            {"from":{"node":"s","port":"scale"},"to":{"node":"q","port":"scale"}},
            {"from":{"node":"q","port":"notes"},"to":{"node":"cp","port":"fixed"}},
            {"from":{"node":"k","port":"scale"},"to":{"node":"cp","port":"key"}}]}"#;
        let (e, _) = engine(patch);
        let text = describe(&e, 8, 0, None);
        assert!(text.contains("\nCounterpoint rules (node cp):\n"), "{text}");
        // Both phrases, though the node's own view has only the first.
        assert!(text.contains("  bars 1-4: "), "{text}");
        assert!(text.contains("  bars 5-8: "), "{text}");
        for bar in [2, 6] {
            let clash = format!("    bar {bar} beat 1: Dissonance on a strong beat");
            assert!(text.contains(&clash), "{text}");
        }
        assert!(text.contains("), BROKEN\n"), "{text}");
    }

    #[test]
    fn probe_counts_bars_in_the_section() {
        let patch = r#"{"nodes":[{"id":"s","type":"scale","params":{}}],"wires":[],
          "arrangement":{"sections":[{"name":"A","bars":4,"overrides":{}},
            {"name":"B","bars":2,"overrides":{"s":{"root":"D"}}}]}}"#;
        let (e, _) = engine(patch);
        let text = probe(&e, "s", None, 6).unwrap();
        assert_eq!(
            text,
            "s.scale (scale), bars 1-2 of section B (time 1)\nD Major · D E F# G A B C#\n"
        );
        assert_eq!(
            probe(&e, "s", None, 7).unwrap_err(),
            "the song has only 6 bars"
        );
    }

    #[test]
    fn describe_lists_parts_with_a_roll() {
        let (e, _) = engine(TWO_PARTS);
        let text = describe(&e, 2, 1, None);
        assert!(text.starts_with("120 bpm, 4/4, 2 bars"), "{text}");
        assert!(
            text.contains("\nk (drum_synth, node k)\n  2 notes; per bar: bars 1-2: 1"),
            "{text}"
        );
        assert!(text.contains("   C2 |x...............|"), "{text}");
        assert!(text.contains("   C5 |...x...x...x...x|"), "{text}");
        assert!(text.contains("a (poly_synth, node a)"));
    }

    #[test]
    fn levels_measure_the_mix_parts_and_bars() {
        let (e, _) = engine(TWO_PARTS);
        let options = RenderOptions {
            bars: 2,
            tail: 0.5,
            ..Default::default()
        };
        let (mix, _, text) = levels(&e, 120.0, &options, true, false);
        assert!(!mix.is_empty());
        assert!(text.starts_with("Mix: peak"), "{text}");
        assert!(text.contains("\n  a: peak"), "{text}");
        // The drums never reach the output, so alone they are silent.
        assert!(text.contains("\n  k: peak -120.0"), "{text}");
        let table = text.split("RMS per bar").nth(1).unwrap();
        let rows: Vec<Vec<&str>> = table
            .lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>())
            .filter(|cells| cells.first().is_some_and(|c| c.parse::<u32>().is_ok()))
            .collect();
        assert_eq!(rows.len(), 2, "{table}");
        for row in rows {
            // bar, mix, k (silent), a
            assert_eq!(row[2], "-", "{table}");
            assert!(row[1].parse::<f64>().unwrap() > -40.0);
        }
    }

    #[test]
    fn levels_show_octave_bands() {
        let (e, _) = engine(TWO_PARTS);
        let options = RenderOptions {
            bars: 2,
            tail: 0.5,
            ..Default::default()
        };
        let row = |text: &str, name: &str| -> Vec<String> {
            let line = text
                .lines()
                .find(|l| l.split_whitespace().next() == Some(name));
            let cells = line.unwrap_or_else(|| panic!("no {name}: {text}"));
            cells.split_whitespace().skip(1).map(String::from).collect()
        };
        let (_, _, text) = levels(&e, 120.0, &options, true, false);
        let table = text.split("RMS by octave band").nth(1).unwrap();
        // The synth plays C4 to C5 and is all there is in the mix; the drums are silent.
        let synth = row(table, "a");
        assert_eq!(synth.len(), BANDS.len());
        assert_eq!(synth, row(table, "Mix"));
        let level = |band: usize| synth[band].parse::<f64>().unwrap_or(SILENT_DB);
        assert!(level(2) > level(0) + 20.0, "{table}");
        assert_eq!(row(table, "k"), ["-"; BANDS.len()]);
        assert!(!text.contains("per bar by octave band"));

        let (_, _, text) = levels(&e, 120.0, &options, false, true);
        let table = text
            .split("Mix, RMS per bar by octave band")
            .nth(1)
            .unwrap();
        assert_eq!(row(table, "2").len(), BANDS.len(), "{table}");
    }

    #[test]
    fn timelines_read_on_one_line() {
        assert_eq!(
            one_line("   1  Dm  D3 F3 A3\n   3  Bb  Bb3 D4 F4\n"),
            "1: Dm (D3 F3 A3) · 3: Bb (Bb3 D4 F4)"
        );
        assert_eq!(one_line("D Minor · D E F"), "D Minor · D E F");
    }

    #[test]
    fn counts_and_ranges_compress() {
        assert_eq!(bar_counts(&[1, 0, 2, 1], 0), "1 0 2 1");
        assert_eq!(bar_counts(&[4, 4, 4, 0, 0], 0), "bars 1-3: 4 · 4-5: 0");
        assert_eq!(bar_counts(&[4, 4, 4, 0, 0], 8), "bars 9-11: 4 · 12-13: 0");
        assert_eq!(bar_ranges(&[0, 1, 2, 5, 7, 8]), "1-3, 6, 8-9");
    }

    #[test]
    fn seconds_follow_the_tempo_map() {
        let (mut e, _) = engine(TWO_PARTS);
        e.set_bpm(0.0, 60.0);
        assert!((seconds_at(&e, 4 * PPQ) - 4.0).abs() < 1e-9);
    }
}
