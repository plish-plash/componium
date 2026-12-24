//! Commands on patch files (`.componium`): check, describe, probe, render and edit.

use std::fmt::Write;

use componium::json::Json;
use componium::offline::RenderOptions;
use componium::{edit, inspect, project, smf, CompileReport, Engine, Project};

use crate::CmdResult;

/// The operations [`edit_file`] takes, for the help and for agents.
pub const EDIT_OPERATIONS: &str =
    "  add_node        type, id?, params?, x?, y?    placed beside its wires without x and y
  remove_node     node
  wire            from, to                      replaces the wire already into that input
  unwire          to
  set             node, params, section?        for one section, or the whole song
  group           nodes, id?, title?
  ungroup         node
  remove_port     port                          a group's input or output
  add_section     name, bars?, bpm?, copy?, after?, then?, enter?, via?
  set_section     section, name?, bars?, bpm?, after?, then?, enter?, via?
  remove_section  section
  set_song        bpm?, mode?, seed?, game?     mode \"song\" or \"states\"; game {name: 0..1}
";

/// What unlocked random nodes play from, unless the command or the project says.
const SALT: u64 = 7;

/// The length of a patch without sections, in bars, unless the command says.
pub const DEFAULT_BARS: u32 = 8;

/// A loaded patch: the engine set up to play it, and its compile report.
pub struct Patch {
    engine: Engine,
    report: CompileReport,
}

/// What to render, beside the patch.
pub struct Render {
    pub bars: u32,
    /// Only this instrument.
    pub solo: Option<String>,
    /// Measure each part alone too.
    pub parts: bool,
    /// Every bar's octave bands too.
    pub spectrum: bool,
    pub profile: bool,
}

impl Patch {
    /// Loads a file: see [`Patch::new`].
    pub fn load(path: &str, set: &[(String, f64)], salt: Option<u64>) -> Result<Patch, String> {
        let project = Project::parse(&read(path)?).map_err(|e| format!("{path}: {e}"))?;
        Patch::new(&project, set, salt)
    }

    /// Sets a project up, with game parameters set to the values in `set`. Unlocked random
    /// nodes play from `salt`, or else the seed of a project with its randomness locked, or
    /// [`SALT`].
    pub fn new(
        project: &Project,
        set: &[(String, f64)],
        salt: Option<u64>,
    ) -> Result<Patch, String> {
        let mut engine = Engine::new();
        engine.synchronous = true;
        let report = engine.load(project);
        engine.set_salt(salt.or(project.seed).unwrap_or(SALT));
        let mut patch = Patch { engine, report };
        patch.set_params(set)?;
        Ok(patch)
    }

    pub fn set_params(&mut self, set: &[(String, f64)]) -> Result<(), String> {
        for (name, value) in set {
            if !self.engine.set_param(name, *value) {
                let names: Vec<&str> = self.engine.params().map(|p| p.0).collect();
                return Err(match names.as_slice() {
                    [] => format!("no game parameter '{name}': the patch has none"),
                    _ => format!("no game parameter '{name}', only {}", names.join(", ")),
                });
            }
            self.report = self.engine.report();
        }
        Ok(())
    }

    /// The compile issues, one per line: all of them, or one node's.
    fn issues(&self, node: Option<&str>) -> String {
        let mut out = String::new();
        for issue in &self.report.issues {
            if node.is_none_or(|n| n == issue.node) {
                let _ = writeln!(out, "issue: {}: {}", issue.node, issue.message);
            }
        }
        out
    }

    pub fn check(&self, bars: u32) -> Vec<String> {
        inspect::check(&self.engine, &self.report, bars)
    }

    pub fn describe(&self, bars: u32, roll: u32, section: Option<&str>) -> Result<String, String> {
        let section = section
            .map(|s| inspect::find_section(&self.engine, s))
            .transpose()?;
        let text = inspect::describe(&self.engine, bars, roll, section);
        Ok(self.issues(None) + &text)
    }

    /// The value on `output`: a node, or a node and one of its outputs after the last dot.
    pub fn probe(&self, output: &str, bar: u32) -> Result<String, String> {
        let (node, port) = match (find_node(&self.engine, output), output.rsplit_once('.')) {
            (Err(_), Some((node, port))) => (find_node(&self.engine, node)?, Some(port)),
            (found, _) => (found?, None),
        };
        Ok(self.issues(Some(&node)) + &inspect::probe(&self.engine, &node, port, bar)?)
    }

    /// Renders and measures, writing the audio to `wav` if given.
    pub fn render(&self, r: &Render, wav: Option<&str>) -> Result<String, String> {
        let started = std::time::Instant::now();
        let options = RenderOptions {
            bars: r.bars,
            salt: self.engine.salt(),
            profile: r.profile,
            solo: r
                .solo
                .as_deref()
                .map(|s| find_node(&self.engine, s))
                .transpose()?,
            ..Default::default()
        };
        let (audio, stats, report) = inspect::levels(
            &self.engine,
            self.engine.bpm(),
            &options,
            r.parts,
            r.spectrum,
        );
        if let Some(path) = wav {
            let wav = componium_synth::wav::encode_stereo(&audio, options.sample_rate);
            std::fs::write(path, wav).map_err(|e| format!("can't write {path}: {e}"))?;
        }
        let mut out = self.issues(None);
        let _ = writeln!(
            out,
            "{:.1} s of audio (measured in {:.1} s); live at {} kHz: audio {:.2}% of one core, \
             graph {:.2}%",
            stats.audio_seconds,
            started.elapsed().as_secs_f64(),
            options.sample_rate / 1000,
            100.0 * stats.audio_load(),
            100.0 * stats.graph_load()
        );
        if r.profile {
            out.push_str("time in each sound node (% of one core):\n");
            for (name, spent) in &stats.modules {
                let _ = writeln!(
                    out,
                    "  {:>6.3}%  {name}",
                    100.0 * spent.as_secs_f64() / stats.audio_seconds
                );
            }
        }
        let _ = write!(out, "\n{report}");
        Ok(out)
    }
}

/// The patch at `path` as text, as the app saves it.
pub fn text(path: &str) -> Result<String, String> {
    let doc = Json::parse(&read(path)?).map_err(|e| format!("{path}: {e}"))?;
    Project::from_json(&doc).map_err(|e| format!("{path}: {e}"))?;
    Ok(project::to_text(&doc))
}

/// Changes the patch at `path` with a list of operations, all or none, and lists what is
/// then wrong with it. With `create`, the file must not exist yet: it starts out empty.
pub fn edit_file(path: &str, ops: &Json, create: bool, bars: u32) -> Result<String, String> {
    let doc = if create {
        if std::path::Path::new(path).exists() {
            return Err(format!("{path} already exists"));
        }
        Json::obj(vec![
            ("version", Json::Num(project::VERSION as f64)),
            ("nodes", Json::Arr(Vec::new())),
            ("wires", Json::Arr(Vec::new())),
        ])
    } else {
        Json::parse(&read(path)?).map_err(|e| format!("{path}: {e}"))?
    };
    let edited = edit::apply(&doc, ops).map_err(|e| format!("nothing changed: {e}"))?;
    std::fs::write(path, project::to_text(&edited))
        .map_err(|e| format!("can't write {path}: {e}"))?;
    let done = if create { "created" } else { "edited" };
    // The edit is done, whatever is still wrong with the patch.
    let problems = Patch::load(path, &[], None)?.check(bars);
    Ok(format!("{done} {path}\n{}", problems_text(&problems)))
}

/// The problems left after an edit, one per line.
pub fn problems_text(problems: &[String]) -> String {
    if problems.is_empty() {
        return "no problems\n".into();
    }
    problems.iter().map(|p| format!("problem: {p}\n")).collect()
}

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
        bars: DEFAULT_BARS,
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
    Patch::load(&o.path, &o.set, o.salt)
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
    let problems = load(&o)?.check(o.bars);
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
    let text = load(&o)?.describe(o.bars, o.roll, o.section.as_deref())?;
    print!("{text}");
    Ok(())
}

pub fn cmd_probe(args: &[String]) -> CmdResult {
    let o = parse_options(args, Some("node to probe"))?;
    let output = o.second.as_deref().unwrap_or_default();
    print!("{}", load(&o)?.probe(output, o.bar)?);
    Ok(())
}

pub fn cmd_render(args: &[String]) -> CmdResult {
    let o = parse_options(args, Some("output file"))?;
    let p = load(&o)?;
    let out = o.second.as_deref().unwrap_or_default();
    if out.ends_with(".mid") {
        print!("{}", p.issues(None));
        let bytes = smf::export(&p.engine, o.bars);
        std::fs::write(out, &bytes).map_err(|e| format!("can't write {out}: {e}"))?;
        println!("{} bytes of MIDI", bytes.len());
        return Ok(());
    }
    let render = Render {
        bars: o.bars,
        solo: o.solo,
        parts: o.parts,
        spectrum: o.spectrum,
        profile: o.profile,
    };
    print!("{}", p.render(&render, Some(out))?);
    Ok(())
}

pub fn cmd_edit(args: &[String]) -> CmdResult {
    let o = parse_options(args, Some("file of operations ('-' for standard input)"))?;
    let ops = match o.second.as_deref().unwrap_or_default() {
        "-" => std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?,
        path => read(path)?,
    };
    let ops = Json::parse(&ops).map_err(|e| format!("the operations: {e}"))?;
    print!("{}", edit_file(&o.path, &ops, false, o.bars)?);
    Ok(())
}
