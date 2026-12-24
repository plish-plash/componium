//! Commands on patch files (`.componium`): check, describe, probe, render and edit.

use componium::json::Json;
use componium::offline::RenderOptions;
use componium::{edit, inspect, project, smf, CompileReport, Engine, Project};

use crate::CmdResult;

/// A loaded patch: the engine set up to play it, and its compile report.
struct Patch {
    engine: Engine,
    report: CompileReport,
}

/// What unlocked random nodes play from, unless the command or the project says.
const SALT: u64 = 7;

/// Options shared by the patch commands.
struct Options {
    path: String,
    /// The second argument: the output file, the node to probe, or the operations.
    second: Option<String>,
    bars: u32,
    bar: u32,
    /// Unless given, the seed of a project with its randomness locked, or [`SALT`].
    salt: Option<u64>,
    roll: u32,
    /// Game parameters to set: (name, value).
    set: Vec<(String, f64)>,
    /// Describe only this section.
    section: Option<String>,
    solo: Option<String>,
    parts: bool,
    spectrum: bool,
    profile: bool,
}

fn parse_options(args: &[String], second: Option<&str>) -> Result<Options, String> {
    let mut o = Options {
        path: String::new(),
        second: None,
        bars: 8,
        bar: 1,
        salt: None,
        roll: 4,
        set: Vec::new(),
        section: None,
        solo: None,
        parts: true,
        spectrum: false,
        profile: false,
    };
    let mut positional = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        let number = |v: String, name: &str| {
            v.parse::<u64>()
                .map_err(|_| format!("{name} needs a whole number, not '{v}'"))
        };
        match a.as_str() {
            "--bars" => o.bars = number(value("--bars")?, "--bars")?.clamp(1, 4096) as u32,
            "--bar" => o.bar = number(value("--bar")?, "--bar")?.clamp(1, 4096) as u32,
            "--salt" => o.salt = Some(number(value("--salt")?, "--salt")?),
            "--roll" => o.roll = number(value("--roll")?, "--roll")?.min(64) as u32,
            "--set" => {
                let v = value("--set")?;
                let set = v.split_once('=').and_then(|(name, x)| {
                    let x: f64 = x.trim().parse().ok()?;
                    (0.0..=1.0).contains(&x).then(|| (name.to_string(), x))
                });
                o.set
                    .push(set.ok_or_else(|| format!("--set needs name=0..1, not '{v}'"))?);
            }
            "--section" => o.section = Some(value("--section")?),
            "--solo" => o.solo = Some(value("--solo")?),
            "--no-parts" => o.parts = false,
            "--spectrum" => o.spectrum = true,
            "--profile" => o.profile = true,
            flag if flag.starts_with("--") => return Err(format!("unknown option '{flag}'")),
            _ => positional.push(a.clone()),
        }
    }
    let mut positional = positional.into_iter();
    o.path = positional.next().ok_or("missing patch file")?;
    if let Some(what) = second {
        o.second = Some(positional.next().ok_or_else(|| format!("missing {what}"))?);
    }
    if let Some(extra) = positional.next() {
        return Err(format!("unexpected argument '{extra}'"));
    }
    Ok(o)
}

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("can't read {path}: {e}"))
}

fn load(o: &Options) -> Result<Patch, String> {
    let project = Project::parse(&read(&o.path)?).map_err(|e| format!("{}: {e}", o.path))?;
    let mut engine = Engine::new();
    engine.synchronous = true;
    let mut report = engine.load(&project);
    for (name, value) in &o.set {
        if !engine.set_param(name, *value) {
            let names: Vec<&str> = engine.params().map(|p| p.0).collect();
            return Err(match names.as_slice() {
                [] => format!("no game parameter '{name}': the patch has none"),
                _ => format!("no game parameter '{name}', only {}", names.join(", ")),
            });
        }
        report = engine.report();
    }
    engine.set_salt(o.salt.or(project.seed).unwrap_or(SALT));
    Ok(Patch { engine, report })
}

/// The flattened node id for `name`: itself, or the one node whose id ends in `/name`.
fn find_node(engine: &Engine, name: &str) -> Result<String, String> {
    let nodes = &engine.doc().nodes;
    if nodes.iter().any(|n| n.id == name) {
        return Ok(name.to_string());
    }
    let suffix = format!("/{name}");
    let matches: Vec<&str> = nodes
        .iter()
        .filter(|n| n.id.ends_with(&suffix))
        .map(|n| n.id.as_str())
        .collect();
    match matches.as_slice() {
        [one] => Ok(one.to_string()),
        [] => {
            let inside = nodes.iter().find(|n| n.id.starts_with(&format!("{name}/")));
            Err(match inside {
                Some(n) => format!("'{name}' is a group: name a node in it, such as {}", n.id),
                None => format!("no node '{name}'"),
            })
        }
        many => Err(format!("'{name}' could be any of {}", many.join(", "))),
    }
}

pub fn cmd_check(args: &[String]) -> CmdResult {
    let o = parse_options(args, None)?;
    let p = load(&o)?;
    let problems = inspect::check(&p.engine, &p.report, o.bars);
    if problems.is_empty() {
        println!("no problems");
        return Ok(());
    }
    for problem in &problems {
        println!("{problem}");
    }
    Err(format!("{} problem(s)", problems.len()))
}

pub fn cmd_describe(args: &[String]) -> CmdResult {
    let o = parse_options(args, None)?;
    let p = load(&o)?;
    let section = o
        .section
        .as_deref()
        .map(|s| inspect::find_section(&p.engine, s))
        .transpose()?;
    for issue in &p.report.issues {
        println!("issue: {}: {}", issue.node, issue.message);
    }
    print!("{}", inspect::describe(&p.engine, o.bars, o.roll, section));
    Ok(())
}

pub fn cmd_probe(args: &[String]) -> CmdResult {
    let o = parse_options(args, Some("node to probe"))?;
    let p = load(&o)?;
    let name = o.second.as_deref().unwrap_or_default();
    // A node, or a node and one of its outputs after the last dot.
    let (node, port) = match (find_node(&p.engine, name), name.rsplit_once('.')) {
        (Err(_), Some((node, port))) => (find_node(&p.engine, node)?, Some(port)),
        (found, _) => (found?, None),
    };
    for issue in p.report.issues.iter().filter(|i| i.node == node) {
        println!("issue: {}: {}", issue.node, issue.message);
    }
    print!("{}", inspect::probe(&p.engine, &node, port, o.bar)?);
    Ok(())
}

pub fn cmd_render(args: &[String]) -> CmdResult {
    let o = parse_options(args, Some("output file"))?;
    let p = load(&o)?;
    for issue in &p.report.issues {
        println!("issue: {}: {}", issue.node, issue.message);
    }
    let out = o.second.as_deref().unwrap_or_default();
    let started = std::time::Instant::now();
    if out.ends_with(".mid") {
        let bytes = smf::export(&p.engine, o.bars);
        std::fs::write(out, &bytes).map_err(|e| format!("can't write {out}: {e}"))?;
        println!("{} bytes of MIDI", bytes.len());
        return Ok(());
    }
    let options = RenderOptions {
        bars: o.bars,
        salt: p.engine.salt(),
        profile: o.profile,
        solo: o
            .solo
            .as_deref()
            .map(|s| find_node(&p.engine, s))
            .transpose()?,
        ..Default::default()
    };
    let (audio, stats, report) =
        inspect::levels(&p.engine, p.engine.bpm(), &options, o.parts, o.spectrum);
    let wav = componium_synth::wav::encode_stereo(&audio, options.sample_rate);
    std::fs::write(out, wav).map_err(|e| format!("can't write {out}: {e}"))?;
    println!(
        "{:.1} s of audio (measured in {:.1} s); live at {} kHz: audio {:.2}% of one core, \
         graph {:.2}%",
        stats.audio_seconds,
        started.elapsed().as_secs_f64(),
        options.sample_rate / 1000,
        100.0 * stats.audio_load(),
        100.0 * stats.graph_load()
    );
    if o.profile {
        println!("time in each sound node (% of one core):");
        for (name, spent) in &stats.modules {
            println!(
                "  {:>6.3}%  {name}",
                100.0 * spent.as_secs_f64() / stats.audio_seconds
            );
        }
    }
    print!("\n{report}");
    Ok(())
}

pub fn cmd_edit(args: &[String]) -> CmdResult {
    let o = parse_options(args, Some("file of operations ('-' for standard input)"))?;
    let doc = Json::parse(&read(&o.path)?).map_err(|e| format!("{}: {e}", o.path))?;
    let from = o.second.as_deref().unwrap_or_default();
    let ops = match from {
        "-" => std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?,
        path => read(path)?,
    };
    let ops = Json::parse(&ops).map_err(|e| format!("the operations: {e}"))?;
    let edited = edit::apply(&doc, &ops).map_err(|e| format!("nothing changed: {e}"))?;
    std::fs::write(&o.path, project::to_text(&edited))
        .map_err(|e| format!("can't write {}: {e}", o.path))?;
    println!("edited {}", o.path);

    // The edit is done, whatever is still wrong with the patch.
    let p = load(&o)?;
    let problems = inspect::check(&p.engine, &p.report, o.bars);
    if problems.is_empty() {
        println!("no problems");
    }
    for problem in &problems {
        println!("problem: {problem}");
    }
    Ok(())
}
