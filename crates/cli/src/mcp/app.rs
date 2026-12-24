//! The patch open in the desktop app, reached over [`componium::link`]. It is worked on as a
//! file is, here in this process: the app only hands its document over and takes a new one.

use std::path::Path;

use componium::json::Json;
use componium::link::{self, Client};
use componium::{edit, Project};

use crate::patch::{problems_text, Patch, DEFAULT_BARS};

/// How often to start an edit over because the user changed the patch meanwhile.
const TRIES: usize = 5;

/// The open patch, as it was when asked.
struct Open {
    client: Client,
    revision: Json,
    /// Its file's name, or Untitled.
    name: String,
    doc: Json,
    /// What unlocked random nodes last played, and the game parameters' values.
    salt: Option<u64>,
    params: Vec<(String, f64)>,
}

fn connect(dir: &Path) -> Result<Client, String> {
    Client::connect(dir).ok_or_else(|| {
        "can't reach the patch open in the Componium app: the app isn't running, or 'Let AI \
         agents edit this patch' is off in its File menu. Ask the user to turn it on"
            .into()
    })
}

impl Open {
    fn get(dir: &Path) -> Result<Open, String> {
        let client =
            connect(dir).map_err(|e| format!("{e}, or give 'patch', the path of a file"))?;
        let mut open = Open {
            client,
            revision: Json::Null,
            name: String::new(),
            doc: Json::Null,
            salt: None,
            params: Vec::new(),
        };
        open.refresh()?;
        Ok(open)
    }

    fn refresh(&mut self) -> Result<(), String> {
        let reply = self.client.call("document", Json::Null)?;
        let field = |name| reply.get(name).cloned().unwrap_or(Json::Null);
        self.revision = field("revision");
        self.name = field("name").as_str().unwrap_or("Untitled").to_string();
        self.doc = field("doc");
        self.salt = field("salt").as_str().and_then(|s| s.parse().ok());
        self.params = field("params")
            .as_object()
            .iter()
            .filter_map(|(name, v)| Some((name.clone(), v.as_f64()?)))
            .collect();
        Ok(())
    }

    /// The patch, set up to play what the app plays unless `set` and `salt` say otherwise.
    fn patch(self, set: &[(String, f64)], salt: Option<u64>) -> Result<Patch, String> {
        let project = Project::from_json(&self.doc)?;
        let mut patch = Patch::new(&project, &[], salt.or(self.salt))?;
        for param in &self.params {
            // The engine may still have one that the document just lost.
            let _ = patch.set_params(std::slice::from_ref(param));
        }
        patch.set_params(set)?;
        Ok(patch)
    }
}

fn dir() -> Result<std::path::PathBuf, String> {
    link::data_dir().ok_or_else(|| "can't tell where the app keeps its data".into())
}

pub fn patch(set: &[(String, f64)], salt: Option<u64>) -> Result<Patch, String> {
    Open::get(&dir()?)?.patch(set, salt)
}

/// Has the app do something about playback, and returns what is then playing.
pub fn playback(command: &str, args: Json) -> Result<String, String> {
    let mut client = connect(&dir()?)?;
    let reply = client.call(command, args)?;
    Ok(reply.as_str().unwrap_or_default().to_string())
}

pub fn text() -> Result<String, String> {
    let open = Open::get(&dir()?)?;
    Project::from_json(&open.doc)?;
    Ok(componium::project::to_text(&open.doc))
}

pub fn edit(ops: &Json) -> Result<String, String> {
    edit_in(&dir()?, ops)
}

/// Changes the open patch, all or none, and lists what is then wrong with it.
pub fn edit_in(dir: &Path, ops: &Json) -> Result<String, String> {
    let mut open = Open::get(dir)?;
    let count = ops.as_array().len();
    let label = format!("{count} change{}", if count == 1 { "" } else { "s" });
    for _ in 0..TRIES {
        // Operations name what they change, so they apply as well to a newer document.
        let edited = edit::apply(&open.doc, ops).map_err(|e| format!("nothing changed: {e}"))?;
        let args = Json::obj(vec![
            ("revision", open.revision.clone()),
            ("doc", edited.clone()),
            ("label", Json::str(label.as_str())),
        ]);
        let reply = open.client.call("replace_document", args)?;
        if reply.get("replaced") == Some(&Json::Bool(true)) {
            let done = format!("edited the patch open in the app ({})\n", open.name);
            open.doc = edited;
            // The edit is done, whatever is still wrong.
            let problems = open.patch(&[], None)?.check(DEFAULT_BARS);
            return Ok(done + &problems_text(&problems));
        }
        open.refresh()?;
    }
    Err("nothing changed: the user keeps changing the patch, so try again in a moment".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use componium::link::Host;
    use std::sync::{Arc, Mutex};

    /// An app whose user changes the tempo just before each of the first `meddling` answers
    /// about replacing the document.
    fn app(name: &str, meddling: usize) -> (Host, Arc<Mutex<Json>>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("componium-app-{}-{name}", std::process::id()));
        let doc = r#"{"version": 2, "bpm": 100, "nodes": [], "wires": []}"#;
        let doc = Arc::new(Mutex::new(Json::parse(doc).unwrap()));
        let state = Mutex::new((1.0, meddling));
        let shared = doc.clone();
        let host = Host::open(&dir, "secret".into(), move |command, args| {
            let mut doc = shared.lock().unwrap();
            let (revision, meddling) = &mut *state.lock().unwrap();
            if command == "document" {
                return Ok(Json::obj(vec![
                    ("revision", Json::Num(*revision)),
                    ("name", Json::str("song.componium")),
                    ("doc", doc.clone()),
                    ("salt", Json::str("1766577600123456789")),
                    ("params", Json::obj(vec![])),
                ]));
            }
            if *meddling > 0 {
                *meddling -= 1;
                *revision += 1.0;
                *doc.get_mut("bpm").unwrap() = Json::Num(100.0 + *revision);
            }
            let current = args.get("revision") == Some(&Json::Num(*revision));
            if current {
                *doc = args.get("doc").unwrap().clone();
            }
            Ok(Json::obj(vec![("replaced", Json::Bool(current))]))
        });
        (host.unwrap(), doc, dir)
    }

    fn ops() -> Json {
        Json::parse(r#"[{"op": "add_node", "type": "scale", "id": "key"}]"#).unwrap()
    }

    #[test]
    fn an_edit_keeps_what_the_user_did_meanwhile() {
        let (host, doc, dir) = app("retry", 2);
        let text = edit_in(&dir, &ops()).unwrap();
        assert!(text.contains("(song.componium)"), "{text}");
        let after = doc.lock().unwrap().clone();
        assert_eq!(after.get("bpm"), Some(&Json::Num(103.0)));
        assert_eq!(after.get("nodes").unwrap().as_array().len(), 1);
        // The salt keeps all its digits.
        let salt = Open::get(&dir).unwrap().salt;
        assert_eq!(salt, Some(1766577600123456789));
        drop(host);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_edit_gives_up_in_the_end() {
        let (host, doc, dir) = app("busy", 99);
        let error = edit_in(&dir, &ops()).unwrap_err();
        assert!(error.contains("nothing changed"), "{error}");
        assert!(doc
            .lock()
            .unwrap()
            .get("nodes")
            .unwrap()
            .as_array()
            .is_empty());
        drop(host);
        let error = edit_in(&dir, &ops()).unwrap_err();
        assert!(error.contains("File menu"), "{error}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
