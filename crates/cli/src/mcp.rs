//! An MCP (Model Context Protocol) server on standard input and output, so that AI agents
//! can write patches with the patch commands as tools (see [`tools`]).
//!
//! Messages are JSON-RPC, one per line. Two generations of the protocol are served: since
//! 2026-07-28 every request names its version in `_meta` and there is no handshake; before
//! that a client starts with `initialize`. The tools are the same, and keep no state.

mod app;
mod tools;

use std::io::{BufRead, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{mpsc, Mutex};

use componium::json::Json;

use crate::CmdResult;

/// The versions without a handshake, where each request carries its version.
const VERSIONS: &[&str] = &["2026-07-28"];
/// The versions that start with `initialize`, newest first.
const HANDSHAKE_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";

const PARSE_ERROR: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;
const UNSUPPORTED_VERSION: i32 = -32022;

/// How long clients may keep the list of tools, which changes only with the program.
const TTL_MS: f64 = 3_600_000.0;

const INSTRUCTIONS: &str = "\
Componium is a node-graph music app: a patch (a .componium file) joins nodes for scales, chords \
and rhythms to instruments. These tools write and check patches: the one open in the app, which the user \
sees and hears change, or with 'patch', a file. Read authoring_guide before \
writing one; list_nodes and describe_nodes have every node's exact ports and settings. Work in \
small steps: edit_patch, then check_patch, describe_patch (what each part plays) and render \
(levels). The numbers can't show that music sounds good: play it in the app and ask the \
user.";

pub fn cmd_mcp(args: &[String]) -> CmdResult {
    if let Some(extra) = args.first() {
        return Err(format!("unexpected argument '{extra}'"));
    }
    serve(std::io::stdin().lock(), std::io::stdout())
}

/// Answers messages until `input` ends and the tool calls it asked for are done.
fn serve(mut input: impl BufRead, output: impl Write + Send) -> CmdResult {
    let server = Server {
        output: Mutex::new(output),
        waiting: Mutex::new(Vec::new()),
    };
    // Tools run one at a time beside the reader, which so sees a call being cancelled.
    let (calls, queue) = mpsc::channel::<Request>();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for call in queue {
                server.run_tool(&call);
            }
        });
        let calls = calls;
        let mut greeted = false;
        let mut line = Vec::new();
        loop {
            line.clear();
            match input.read_until(b'\n', &mut line) {
                Ok(0) => return Ok(()),
                Ok(_) => {}
                Err(e) => return Err(format!("can't read standard input: {e}")),
            }
            if let Some(call) = server.receive(&line, &mut greeted) {
                // The queue lasts as long as this thread's end of it.
                let _ = calls.send(call);
            }
        }
    })
}

struct Request {
    id: Json,
    params: Json,
    /// Whether it named its version, as clients do since [`VERSIONS`].
    modern: bool,
}

/// A JSON-RPC error: its code, message and data.
type Failure = (i32, String, Json);

fn invalid(message: impl Into<String>) -> Failure {
    (INVALID_PARAMS, message.into(), Json::Null)
}

struct Server<W> {
    output: Mutex<W>,
    /// The ids of the tool calls that haven't been answered or cancelled.
    waiting: Mutex<Vec<Json>>,
}

impl<W: Write> Server<W> {
    fn send(&self, message: Json) {
        let mut output = self.output.lock().unwrap();
        // A client that has gone away also closes the input, which ends the server.
        let _ = writeln!(output, "{message}").and_then(|()| output.flush());
    }

    fn reply(&self, id: &Json, result: Result<Json, Failure>) {
        let answer = match result {
            Ok(result) => ("result", result),
            Err((code, message, data)) => {
                let mut error = vec![
                    ("code", Json::Num(code as f64)),
                    ("message", Json::Str(message)),
                ];
                if data != Json::Null {
                    error.push(("data", data));
                }
                ("error", Json::obj(error))
            }
        };
        self.send(Json::obj(vec![
            ("jsonrpc", Json::str("2.0")),
            ("id", id.clone()),
            answer,
        ]));
    }

    /// Answers one line of input, or returns the tool call it is.
    fn receive(&self, line: &[u8], greeted: &mut bool) -> Option<Request> {
        let text = String::from_utf8_lossy(line);
        if text.trim().is_empty() {
            return None;
        }
        let message = match Json::parse(&text) {
            Ok(message) => message,
            Err(e) => {
                self.reply(&Json::Null, Err((PARSE_ERROR, e, Json::Null)));
                return None;
            }
        };
        let params = message.get("params").cloned().unwrap_or(Json::Null);
        let method = message.get("method").and_then(Json::as_str);
        let id = match message.get("id") {
            Some(id @ (Json::Str(_) | Json::Num(_))) => id.clone(),
            None if method.is_some() => {
                if method == Some("notifications/cancelled") {
                    if let Some(id) = params.get("requestId") {
                        self.finish(id);
                    }
                }
                return None;
            }
            _ => {
                let error = "not a request: it needs a method and an id".to_string();
                self.reply(&Json::Null, Err((INVALID_REQUEST, error, Json::Null)));
                return None;
            }
        };
        let Some(method) = method else {
            // An answer, though nothing was asked: there are no requests to the client.
            return None;
        };
        match answer(method, &params, greeted) {
            Answer::Now(result) => {
                self.reply(&id, result);
                None
            }
            Answer::Tool { modern } => {
                self.waiting.lock().unwrap().push(id.clone());
                Some(Request { id, params, modern })
            }
        }
    }

    /// Takes a call off the waiting list. False if it wasn't there: it was cancelled.
    fn finish(&self, id: &Json) -> bool {
        let mut waiting = self.waiting.lock().unwrap();
        let at = waiting.iter().position(|w| w == id);
        at.map(|i| waiting.remove(i)).is_some()
    }

    fn run_tool(&self, call: &Request) {
        if !self.waiting.lock().unwrap().contains(&call.id) {
            return;
        }
        let result = call_tool(&call.params).map(|r| complete(r, call.modern));
        if self.finish(&call.id) {
            self.reply(&call.id, result);
        }
    }
}

enum Answer {
    Now(Result<Json, Failure>),
    Tool { modern: bool },
}

/// What to do about a request. `greeted` is whether the client has sent `initialize`.
fn answer(method: &str, params: &Json, greeted: &mut bool) -> Answer {
    if method == "initialize" {
        *greeted = true;
        return Answer::Now(Ok(initialize(params)));
    }
    // Clients may check on the server before the handshake.
    if method == "ping" {
        return Answer::Now(Ok(Json::obj(vec![])));
    }
    let modern = match version(params, *greeted) {
        Ok(modern) => modern,
        Err(failure) => return Answer::Now(Err(failure)),
    };
    let cached = |mut fields: Vec<(&str, Json)>| {
        if modern {
            fields.push(("ttlMs", Json::Num(TTL_MS)));
            fields.push(("cacheScope", Json::str("public")));
        }
        Answer::Now(Ok(complete(Json::obj(fields), modern)))
    };
    match method {
        "server/discover" => {
            let versions = VERSIONS.iter().chain(HANDSHAKE_VERSIONS);
            cached(vec![
                (
                    "supportedVersions",
                    Json::Arr(versions.map(|v| Json::str(*v)).collect()),
                ),
                ("capabilities", capabilities()),
                ("instructions", Json::str(INSTRUCTIONS)),
            ])
        }
        "tools/list" => cached(vec![("tools", tools::list())]),
        "tools/call" => Answer::Tool { modern },
        _ => Answer::Now(Err((
            METHOD_NOT_FOUND,
            format!("no method '{method}'"),
            Json::Null,
        ))),
    }
}

/// Whether a request names its version (true) or relies on the handshake (false).
fn version(params: &Json, greeted: bool) -> Result<bool, Failure> {
    let meta = params.get("_meta");
    let Some(version) = meta.and_then(|m| m.get(META_VERSION)) else {
        return if greeted {
            Ok(false)
        } else {
            Err(invalid(format!(
                "missing _meta \"{META_VERSION}\" (or, before {}, an initialize request)",
                VERSIONS[0]
            )))
        };
    };
    let Some(version) = version.as_str() else {
        return Err(invalid(format!("\"{META_VERSION}\" should be a string")));
    };
    if !VERSIONS.contains(&version) {
        let supported = VERSIONS.iter().chain(HANDSHAKE_VERSIONS);
        let data = Json::obj(vec![
            (
                "supported",
                Json::Arr(supported.map(|v| Json::str(*v)).collect()),
            ),
            ("requested", Json::str(version)),
        ]);
        let message = "Unsupported protocol version".to_string();
        return Err((UNSUPPORTED_VERSION, message, data));
    }
    if !matches!(
        meta.and_then(|m| m.get(META_CAPABILITIES)),
        Some(Json::Obj(_))
    ) {
        return Err(invalid(format!("missing _meta \"{META_CAPABILITIES}\"")));
    }
    Ok(true)
}

fn initialize(params: &Json) -> Json {
    let asked = params.get("protocolVersion").and_then(Json::as_str);
    let version = HANDSHAKE_VERSIONS
        .iter()
        .find(|v| Some(**v) == asked)
        .unwrap_or(&HANDSHAKE_VERSIONS[0]);
    Json::obj(vec![
        ("protocolVersion", Json::str(*version)),
        ("capabilities", capabilities()),
        ("serverInfo", server_info()),
        ("instructions", Json::str(INSTRUCTIONS)),
    ])
}

fn capabilities() -> Json {
    Json::obj(vec![("tools", Json::obj(vec![]))])
}

fn server_info() -> Json {
    Json::obj(vec![
        ("name", Json::str("componium")),
        ("title", Json::str("Componium")),
        ("version", Json::str(env!("CARGO_PKG_VERSION"))),
    ])
}

/// A result with the fields every result has since [`VERSIONS`].
fn complete(result: Json, modern: bool) -> Json {
    let Json::Obj(mut fields) = result else {
        return result;
    };
    if modern {
        fields.insert(0, ("resultType".into(), Json::str("complete")));
        let meta = Json::obj(vec![(META_SERVER, server_info())]);
        fields.push(("_meta".into(), meta));
    }
    Json::Obj(fields)
}

/// Runs a tool. What goes wrong in it is a result too, for the agent to read; only a call
/// to something that isn't a tool is an error of the protocol.
fn call_tool(params: &Json) -> Result<Json, Failure> {
    let name = params.get("name").and_then(Json::as_str);
    let name = name.ok_or_else(|| invalid("missing the tool's name"))?;
    let tool = tools::find(name).ok_or_else(|| invalid(format!("Unknown tool: {name}")))?;
    let none = Json::obj(vec![]);
    let args = params.get("arguments").unwrap_or(&none);
    // A tool keeps nothing between calls, so a panic can't leave anything half done here.
    let outcome = catch_unwind(AssertUnwindSafe(|| tool.call(args)))
        .unwrap_or_else(|_| Err(format!("{name} failed: this is a bug in Componium")));
    let (text, failed) = match outcome {
        Ok(text) => (text, false),
        Err(text) => (text, true),
    };
    let content = Json::obj(vec![("type", Json::str("text")), ("text", Json::Str(text))]);
    Ok(Json::obj(vec![
        ("content", Json::Arr(vec![content])),
        ("isError", Json::Bool(failed)),
    ]))
}

#[cfg(test)]
mod tests;
