//! The tools: the patch commands, with their arguments as JSON. Each has a JSON Schema for
//! its arguments, which [`Tool::call`] also checks them against, so what a tool accepts is
//! written once.

use componium::catalog;
use componium::json::Json;

use super::app;
use crate::patch::{edit_file, Patch, Render, DEFAULT_BARS, EDIT_OPERATIONS};

/// The authoring guide, as in the repository.
const GUIDE: &str = include_str!("../../../../AUTHORING.md");

pub struct Tool {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    /// The arguments' schemas by name, as the inside of a JSON object.
    arguments: &'static [&'static str],
    required: &'static [&'static str],
    effect: Effect,
    run: fn(&Json) -> Result<String, String>,
}

/// What a tool changes, which clients may go by when deciding whether to ask the user.
#[derive(PartialEq)]
enum Effect {
    Reads,
    /// Writes a new file, or audio over an old render.
    Writes,
    /// Changes what is heard, or a value that is easily set back.
    Plays,
    /// Changes the user's work.
    Changes,
}

// Arguments that several tools take.
const PATCH: &str = r#""patch": {"type": "string", "description": "Path of a .componium file, best an absolute one. Leave it out for the patch open in the Componium app"}"#;
const BARS: &str = r#""bars": {"type": "integer", "minimum": 1, "maximum": 999, "description": "Length of a patch without sections, in bars (default 8)"}"#;
const SALT: &str = r#""salt": {"type": "integer", "minimum": 0, "description": "What unlocked random nodes play; try a few (default: the patch's seed if its randomness is locked, what the app last played, or 7)"}"#;
const SET: &str = r#""set": {"type": "object", "additionalProperties": {"type": "number", "minimum": 0, "maximum": 1}, "description": "Values for game parameters by name, 0 to 1, instead of the saved ones"}"#;

const TOOLS: &[Tool] = &[
    Tool {
        name: "authoring_guide",
        title: "Authoring guide",
        description: "How to write a patch: a complete example, recipes for parts, harmony, \
            sections and levels, the edit operations and common mistakes. Read this first. The \
            componium-cli commands it shows are the tools here.",
        arguments: &[],
        required: &[],
        effect: Effect::Reads,
        run: |_| Ok(GUIDE.to_string()),
    },
    Tool {
        name: "list_nodes",
        title: "List nodes",
        description: "Every kind of node with a one-line summary, by category, and how nodes \
            and wires are written in a patch.",
        arguments: &[],
        required: &[],
        effect: Effect::Reads,
        run: |_| Ok(catalog::overview()),
    },
    Tool {
        name: "describe_nodes",
        title: "Describe nodes",
        description: "What these kinds of node do, with their exact ports, settings, values and \
            defaults. Names must match exactly in a patch, so look a kind up before using it.",
        arguments: &[
            r#""kinds": {"type": "array", "items": {"type": "string"}, "description": "Kinds as list_nodes names them, such as [\"euclid\", \"string_synth\"]"}"#,
        ],
        required: &["kinds"],
        effect: Effect::Reads,
        run: |args| {
            let kinds = args.get("kinds").map_or(&[][..], Json::as_array);
            let kinds: Vec<&str> = kinds.iter().filter_map(Json::as_str).collect();
            if kinds.is_empty() {
                return Err("name at least one kind (list_nodes has them)".into());
            }
            crate::describe_nodes(&kinds)
        },
    },
    Tool {
        name: "get_patch",
        title: "Get patch",
        description: "The patch as JSON: its nodes, wires and sections, one per line.",
        arguments: &[PATCH],
        required: &[],
        effect: Effect::Reads,
        run: |args| match file(args) {
            Some(path) => crate::patch::text(path),
            None => app::text(),
        },
    },
    Tool {
        name: "edit_patch",
        title: "Edit patch",
        description: "Changes the patch with a list of operations, all or none, then lists the \
            problems it has. Wrong names, values and port types are refused with the reason. In the \
            app the change is heard at once, and is one step for the user to undo; only the user \
            can save it.",
        arguments: &[
            PATCH,
            // The operations' fields are in the description, which `list` completes.
            r#""operations": {"type": "array", "items": {"type": "object", "properties": {"op": {"type": "string"}}, "required": ["op"]}, "description": "@OPERATIONS@"}"#,
            r#""create": {"type": "boolean", "description": "Start a new file, which must not exist yet, from an empty patch (default false)"}"#,
        ],
        required: &["operations"],
        effect: Effect::Changes,
        run: |args| {
            let operations = args.get("operations").unwrap_or(&Json::Null);
            let create = flag(args, "create", false);
            let Some(path) = file(args) else {
                if create {
                    return Err("to create a file, name it in 'patch'".into());
                }
                return app::edit(operations);
            };
            if create && !path.ends_with(".componium") {
                return Err("a new patch's file name should end in .componium".into());
            }
            edit_file(path, operations, create, DEFAULT_BARS)
        },
    },
    Tool {
        name: "check_patch",
        title: "Check patch",
        description: "What is wrong with the patch: issues, settings that don't exist or are out \
            of range, parts that never play, outputs nothing uses, and sound that never reaches \
            an Audio out.",
        arguments: &[PATCH, BARS, SET, SALT],
        required: &[],
        effect: Effect::Reads,
        run: |args| {
            let problems = load(args)?.check(bars(args));
            Ok(if problems.is_empty() {
                "no problems".to_string()
            } else {
                problems.join("\n")
            })
        },
    },
    Tool {
        name: "describe_patch",
        title: "Describe patch",
        description: "What the patch plays: tempo, sections, the harmony every 4 bars, each \
            part's notes per bar with a text piano roll, and broken counterpoint rules.",
        arguments: &[
            PATCH,
            r#""section": {"type": "string", "description": "Only this section, by name (A#2 for the second A)"}"#,
            r#""roll": {"type": "integer", "minimum": 0, "maximum": 64, "description": "Bars of piano roll for each part (default 4, 0 for none)"}"#,
            BARS,
            SET,
            SALT,
        ],
        required: &[],
        effect: Effect::Reads,
        run: |args| {
            let section = args.get("section").and_then(Json::as_str);
            load(args)?.describe(bars(args), whole(args, "roll").unwrap_or(4) as u32, section)
        },
    },
    Tool {
        name: "probe",
        title: "Probe output",
        description: "The value on one node's output over 4 bars: a scale, chords, a rhythm, \
            notes or a control. For finding where a part goes wrong.",
        arguments: &[
            PATCH,
            r#""output": {"type": "string", "description": "A node (drums/k is k in the group drums), or one of its outputs, such as mel.notes"}"#,
            r#""bar": {"type": "integer", "minimum": 1, "maximum": 4096, "description": "A bar of the song, counted from 1: shows the 4 bars around it (default 1)"}"#,
            SET,
            SALT,
        ],
        required: &["output"],
        effect: Effect::Reads,
        run: |args| {
            let output = args.get("output").and_then(Json::as_str);
            let bar = whole(args, "bar").unwrap_or(1) as u32;
            load(args)?.probe(output.unwrap_or_default(), bar)
        },
    },
    Tool {
        name: "render",
        title: "Render and measure",
        description: "Renders the sound and measures the mix and each part alone: peak, loudness \
            (LUFS), stereo width, level by octave band (which parts share a frequency range) and \
            level of every bar. A long song takes some seconds.",
        arguments: &[
            PATCH,
            r#""solo": {"type": "string", "description": "Measure only this instrument, by its node"}"#,
            r#""parts": {"type": "boolean", "description": "Measure each part alone too (default true; false is quicker)"}"#,
            r#""spectrum": {"type": "boolean", "description": "Also every bar's octave bands, of the mix or the solo, for sweeps and buildups (default false)"}"#,
            r#""wav": {"type": "string", "description": "Also write the audio to this .wav file, replacing it if it exists"}"#,
            BARS,
            SET,
            SALT,
        ],
        required: &[],
        effect: Effect::Writes,
        run: |args| {
            let wav = args.get("wav").and_then(Json::as_str);
            if wav.is_some_and(|w| !w.ends_with(".wav")) {
                return Err("wav should be a file name ending in .wav".into());
            }
            let render = Render {
                bars: bars(args),
                solo: args.get("solo").and_then(Json::as_str).map(String::from),
                parts: flag(args, "parts", true),
                spectrum: flag(args, "spectrum", false),
                profile: false,
            };
            let mut text = load(args)?.render(&render, wav)?;
            if let Some(wav) = wav {
                text = format!("wrote {wav}\n{text}");
            }
            Ok(text)
        },
    },
    Tool {
        name: "playback_status",
        title: "Playback status",
        description: "What the Componium app is playing now: the bar, section or state, tempo, \
            loop, and the game parameters' values.",
        arguments: &[],
        required: &[],
        effect: Effect::Reads,
        run: |_| app::playback("status", Json::Null),
    },
    Tool {
        name: "play",
        title: "Play",
        description: "Plays the patch open in the Componium app, out loud, for the user to hear. \
            With a section, from its start, also when already playing (at once; at a bar line \
            among states or in Perform mode).",
        arguments: &[
            r#""section": {"type": "string", "description": "A section or state, by name (A#2 for the second A). Left out, it plays from the user's play cursor, or plays on"}"#,
        ],
        required: &[],
        effect: Effect::Plays,
        run: |args| app::playback("play", args.clone()),
    },
    Tool {
        name: "stop",
        title: "Stop",
        description: "Stops playback in the Componium app.",
        arguments: &[],
        required: &[],
        effect: Effect::Plays,
        run: |_| app::playback("stop", Json::Null),
    },
    Tool {
        name: "set_game_param",
        title: "Set game parameter",
        description: "Moves a game parameter of the patch open in the Componium app, as a game \
            would while it plays, to hear what it changes. The patch keeps the value.",
        arguments: &[
            r#""name": {"type": "string", "description": "The parameter, as playback_status names it"}"#,
            r#""value": {"type": "number", "minimum": 0, "maximum": 1}"#,
        ],
        required: &["name", "value"],
        effect: Effect::Plays,
        run: |args| app::playback("set_param", args.clone()),
    },
];

/// The patch's file, or `None` for the one open in the app.
fn file(args: &Json) -> Option<&str> {
    args.get("patch").and_then(Json::as_str)
}

fn load(args: &Json) -> Result<Patch, String> {
    let set = args.get("set").map_or(&[][..], Json::as_object);
    let set: Vec<(String, f64)> = set
        .iter()
        .filter_map(|(name, value)| Some((name.clone(), value.as_f64()?)))
        .collect();
    let salt = whole(args, "salt");
    match file(args) {
        Some(path) => Patch::load(path, &set, salt),
        None => app::patch(&set, salt),
    }
}

fn whole(args: &Json, name: &str) -> Option<u64> {
    args.get(name).and_then(Json::as_f64).map(|n| n as u64)
}

fn bars(args: &Json) -> u32 {
    whole(args, "bars").map_or(DEFAULT_BARS, |b| b as u32)
}

fn flag(args: &Json, name: &str, default: bool) -> bool {
    match args.get(name) {
        Some(Json::Bool(on)) => *on,
        _ => default,
    }
}

pub fn find(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

/// The tools as `tools/list` gives them.
pub fn list() -> Json {
    Json::Arr(TOOLS.iter().map(Tool::definition).collect())
}

impl Tool {
    fn definition(&self) -> Json {
        Json::obj(vec![
            ("name", Json::str(self.name)),
            ("title", Json::str(self.title)),
            ("description", Json::str(self.description)),
            ("inputSchema", self.schema()),
            (
                "annotations",
                Json::obj(vec![
                    ("readOnlyHint", Json::Bool(self.effect == Effect::Reads)),
                    (
                        "destructiveHint",
                        Json::Bool(self.effect == Effect::Changes),
                    ),
                    ("openWorldHint", Json::Bool(false)),
                ]),
            ),
        ])
    }

    fn schema(&self) -> Json {
        let text = format!("{{{}}}", self.arguments.join(", "));
        let mut properties = Json::parse(&text).expect("the schemas are valid JSON");
        if let Some(operations) = properties.get_mut("operations") {
            if let Some(description) = operations.get_mut("description") {
                *description = Json::Str(format!(
                    "Such as [{{\"op\": \"wire\", \"from\": \"mel.notes\", \"to\": \
                     \"synth.notes\"}}]. Each has an op and its fields; those with ? can be left \
                     out. A null clears a value.\n{EDIT_OPERATIONS}"
                ));
            }
        }
        let required = self.required.iter().map(|r| Json::str(*r)).collect();
        Json::obj(vec![
            ("type", Json::str("object")),
            ("properties", properties),
            ("required", Json::Arr(required)),
            ("additionalProperties", Json::Bool(false)),
        ])
    }

    pub fn call(&self, args: &Json) -> Result<String, String> {
        check(&self.schema(), args, "the arguments")?;
        (self.run)(args)
    }
}

/// Checks a value against the parts of JSON Schema the tools use.
fn check(schema: &Json, value: &Json, what: &str) -> Result<(), String> {
    let kind = schema.get("type").and_then(Json::as_str).unwrap_or("");
    let fits = match kind {
        "object" => matches!(value, Json::Obj(_)),
        "array" => matches!(value, Json::Arr(_)),
        "string" => matches!(value, Json::Str(_)),
        "boolean" => matches!(value, Json::Bool(_)),
        "number" => matches!(value, Json::Num(_)),
        "integer" => value.as_f64().is_some_and(|n| n.fract() == 0.0),
        _ => true,
    };
    if !fits {
        let article = if kind.starts_with(['a', 'i', 'o']) {
            "an"
        } else {
            "a"
        };
        return Err(format!("{what} should be {article} {kind}, not {value}"));
    }
    if let Some(n) = value.as_f64() {
        let limit = |name| schema.get(name).and_then(Json::as_f64);
        if let Some(min) = limit("minimum").filter(|min| n < *min) {
            return Err(format!("{what} should be at least {min}, not {n}"));
        }
        if let Some(max) = limit("maximum").filter(|max| n > *max) {
            return Err(format!("{what} should be at most {max}, not {n}"));
        }
    }
    if let Some(items) = schema.get("items") {
        for (i, item) in value.as_array().iter().enumerate() {
            check(items, item, &format!("{what}, item {},", i + 1))?;
        }
    }
    for name in schema.get("required").map_or(&[][..], Json::as_array) {
        let name = name.as_str().unwrap_or_default();
        if value.get(name).is_none() {
            return Err(format!("{what}: missing '{name}'"));
        }
    }
    let properties = schema.get("properties");
    let others = schema.get("additionalProperties");
    for (name, field) in value.as_object() {
        match (properties.and_then(|p| p.get(name)), others) {
            (Some(schema), _) => check(schema, field, &format!("'{name}'"))?,
            (None, Some(Json::Bool(false))) => {
                let known = properties.map_or(&[][..], Json::as_object);
                let known: Vec<&str> = known.iter().map(|(k, _)| k.as_str()).collect();
                return Err(match known.as_slice() {
                    [] => format!("no argument '{name}': there are none"),
                    _ => format!("no argument '{name}', only {}", known.join(", ")),
                });
            }
            (None, Some(schema)) => check(schema, field, &format!("'{name}'"))?,
            (None, None) => {}
        }
    }
    Ok(())
}
