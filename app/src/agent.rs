//! Lets AI agents (through `componium-cli mcp`) work on the open patch, while the user has
//! access turned on. The UI owns the document, with its undo history, so requests about it
//! are passed to the webview as an event and answered with the `agent_reply` command.

use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use componium::inspect;
use componium::json::Json;
use componium::link::Host;
use tauri::{Emitter, Manager};

use crate::Shared;

/// How long the UI has to act on a request. It may be waiting for the user to let go of
/// something, or be behind a dialog.
const DEADLINE: Duration = Duration::from_secs(10);
/// How much later than that its answer may come.
const GRACE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Agents {
    host: Mutex<Option<Host>>,
    waiting: Mutex<Waiting>,
}

/// The requests the UI hasn't answered, by number.
#[derive(Default)]
struct Waiting {
    last: u32,
    replies: HashMap<u32, mpsc::Sender<Result<Json, String>>>,
}

impl Agents {
    /// Ends access, if it was on.
    pub fn close(&self) {
        *self.host.lock().unwrap() = None;
    }

    fn ask_ui(&self, app: &tauri::AppHandle, command: &str, args: &Json) -> Result<Json, String> {
        let (sender, reply) = mpsc::channel();
        let id = {
            let mut waiting = self.waiting.lock().unwrap();
            waiting.last = waiting.last.wrapping_add(1);
            let id = waiting.last;
            waiting.replies.insert(id, sender);
            id
        };
        let deadline = SystemTime::now() + DEADLINE;
        let deadline = deadline.duration_since(UNIX_EPOCH).unwrap_or_default();
        let request = Json::obj(vec![
            ("id", Json::Num(id as f64)),
            ("command", Json::str(command)),
            ("args", args.clone()),
            ("deadline", Json::Num(deadline.as_millis() as f64)),
        ]);
        let sent = app.emit("agent", request.to_string());
        let answer = match sent {
            Ok(()) => reply
                .recv_timeout(DEADLINE + GRACE)
                .unwrap_or_else(|_| Err("the app is busy: it may be showing a dialog".into())),
            Err(e) => Err(e.to_string()),
        };
        self.waiting.lock().unwrap().replies.remove(&id);
        answer
    }
}

/// Runs an agent's request.
fn answer(app: &tauri::AppHandle, command: &str, args: &Json) -> Result<Json, String> {
    let agents = app.state::<Agents>();
    let shared = app.state::<Arc<Shared>>();
    // What is playing now, as text. The UI follows by itself.
    let playback = || {
        let engine = shared.engine.lock().unwrap();
        let mut text = inspect::playback(&engine, shared.now());
        if let Some(error) = shared.audio.status().1 {
            text.push_str(&format!("no sound: {error}\n"));
        }
        Json::Str(text)
    };
    match command {
        // {revision, name, doc}, and what the engine plays it with.
        "document" => {
            let mut reply = agents.ask_ui(app, command, args)?;
            let engine = shared.engine.lock().unwrap();
            let params = engine.params();
            let params = params.map(|(name, v)| (name.to_string(), Json::Num(v)));
            if let Json::Obj(fields) = &mut reply {
                // As text: a number in JSON would lose the last digits.
                fields.push(("salt".into(), Json::Str(engine.salt().to_string())));
                fields.push(("params".into(), Json::Obj(params.collect())));
            }
            Ok(reply)
        }
        // {revision, doc, label}: refused if the document has changed since that revision.
        "replace_document" => agents.ask_ui(app, command, args),
        "status" => Ok(playback()),
        // {section?}
        "play" | "stop" => {
            shared.run(command, args)?;
            Ok(playback())
        }
        // {name, value}: as its slider does, since the document keeps the value.
        "set_param" => {
            agents.ask_ui(app, command, args)?;
            Ok(playback())
        }
        other => Err(format!("the app has no '{other}' for agents")),
    }
}

/// Turns access on or off.
#[tauri::command]
pub fn set_agent_access(
    app: tauri::AppHandle,
    agents: tauri::State<'_, Agents>,
    on: bool,
) -> Result<(), String> {
    agents.close();
    if !on {
        return Ok(());
    }
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret).map_err(|e| e.to_string())?;
    let token = secret.iter().map(|b| format!("{b:02x}")).collect();
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let handle = app.clone();
    let host = Host::open(&dir, token, move |command, args| {
        answer(&handle, command, args)
    });
    *agents.host.lock().unwrap() = Some(host.map_err(|e| e.to_string())?);
    Ok(())
}

/// The UI's answer to an `agent` event: JSON text, or what went wrong.
#[tauri::command]
pub fn agent_reply(
    agents: tauri::State<'_, Agents>,
    id: u32,
    reply: Option<String>,
    error: Option<String>,
) {
    let sender = agents.waiting.lock().unwrap().replies.remove(&id);
    if let Some(sender) = sender {
        let result = match error {
            Some(e) => Err(e),
            None => Json::parse(reply.as_deref().unwrap_or("null")),
        };
        // The agent may have given up.
        let _ = sender.send(result);
    }
}
