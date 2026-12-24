use super::*;

/// The replies to these lines of input, in the order they came.
fn replies(lines: &[&str]) -> Vec<Json> {
    let mut output = Vec::new();
    serve(lines.join("\n").as_bytes(), &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    text.lines().map(|l| Json::parse(l).unwrap()).collect()
}

/// The reply to the request with this id.
fn to(replies: &[Json], id: f64) -> &Json {
    let found = replies.iter().find(|r| r.get("id") == Some(&Json::Num(id)));
    found.unwrap_or_else(|| panic!("no reply to {id}: {replies:?}"))
}

fn at<'a>(json: &'a Json, path: &[&str]) -> &'a Json {
    path.iter().fold(json, |j, key| {
        j.get(key).unwrap_or_else(|| panic!("no {key} in {j}"))
    })
}

const META: &str = r#""_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {}}"#;

fn request(id: u32, method: &str, params: &str) -> String {
    let comma = if params.is_empty() { "" } else { ", " };
    format!(
        r#"{{"jsonrpc": "2.0", "id": {id}, "method": "{method}", "params": {{{META}{comma}{params}}}}}"#
    )
}

/// Calls a tool, and returns its text or its error.
fn call(name: &str, arguments: &str) -> Result<String, String> {
    let params = format!(r#""name": "{name}", "arguments": {arguments}"#);
    let replies = replies(&[&request(1, "tools/call", &params)]);
    let result = at(&replies[0], &["result"]);
    let text = at(&at(result, &["content"]).as_array()[0], &["text"]);
    let text = text.as_str().unwrap().to_string();
    match at(result, &["isError"]) {
        Json::Bool(false) => Ok(text),
        _ => Err(text),
    }
}

/// A file for one test, gone when it ends.
struct TempFile(String);

impl TempFile {
    fn new(name: &str) -> TempFile {
        let name = format!("componium-mcp-{}-{name}", std::process::id());
        let path = std::env::temp_dir().join(name).display().to_string();
        let _ = std::fs::remove_file(&path);
        TempFile(path)
    }

    /// The path as JSON.
    fn json(&self) -> Json {
        Json::str(self.0.as_str())
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn clients_without_a_handshake() {
    let r = replies(&[
        &request(1, "server/discover", ""),
        &request(2, "tools/list", ""),
        &request(
            3,
            "tools/call",
            r#""name": "describe_nodes", "arguments": {"kinds": ["euclid"]}"#,
        ),
    ]);
    let discover = at(to(&r, 1.0), &["result"]);
    let versions = at(discover, &["supportedVersions"]).as_array();
    assert_eq!(versions[0], Json::str("2026-07-28"));
    assert!(matches!(
        at(discover, &["capabilities", "tools"]),
        Json::Obj(_)
    ));
    assert_eq!(
        at(discover, &["_meta", META_SERVER, "name"]),
        &Json::str("componium")
    );
    let list = at(to(&r, 2.0), &["result"]);
    for result in [discover, list] {
        assert_eq!(at(result, &["cacheScope"]), &Json::str("public"));
        assert!(at(result, &["ttlMs"]).as_f64().is_some());
    }
    for id in [1.0, 2.0, 3.0] {
        let kind = at(to(&r, id), &["result", "resultType"]);
        assert_eq!(kind, &Json::str("complete"));
    }
}

#[test]
fn clients_with_a_handshake() {
    let r = replies(&[
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_nodes"}}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#,
    ]);
    assert_eq!(r.len(), 4, "a notification has no reply");
    let hello = at(to(&r, 0.0), &["result"]);
    assert_eq!(at(hello, &["protocolVersion"]), &Json::str("2025-06-18"));
    assert_eq!(at(hello, &["serverInfo", "name"]), &Json::str("componium"));
    let tools = at(to(&r, 1.0), &["result", "tools"]).as_array();
    assert!(tools
        .iter()
        .any(|t| at(t, &["name"]).as_str() == Some("render")));
    assert_eq!(at(to(&r, 2.0), &["result", "isError"]), &Json::Bool(false));
    assert!(to(&r, 1.0)
        .get("result")
        .unwrap()
        .get("resultType")
        .is_none());

    // One it doesn't know gets the newest with a handshake.
    let r = replies(&[
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
    ]);
    let version = at(&r[0], &["result", "protocolVersion"]);
    assert_eq!(version, &Json::str("2025-11-25"));
}

#[test]
fn bad_messages_get_errors() {
    let old = request(5, "tools/list", "").replace("2026-07-28", "1900-01-01");
    let r = replies(&[
        "{nonsense",
        "[]",
        "",
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        &request(2, "resources/list", ""),
        &request(3, "tools/call", r#""name": "sing""#),
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#,
        &old,
    ]);
    let code = |r: &Json| at(r, &["error", "code"]).as_f64().unwrap() as i32;
    assert_eq!(code(&r[0]), PARSE_ERROR);
    assert_eq!(code(&r[1]), INVALID_REQUEST);
    assert_eq!(at(&r[0], &["id"]), &Json::Null);
    assert_eq!(
        code(to(&r, 1.0)),
        INVALID_PARAMS,
        "no version, no handshake"
    );
    assert_eq!(code(to(&r, 2.0)), METHOD_NOT_FOUND);
    assert_eq!(code(to(&r, 3.0)), INVALID_PARAMS);
    assert_eq!(code(to(&r, 4.0)), INVALID_PARAMS);
    let unsupported = to(&r, 5.0);
    assert_eq!(code(unsupported), UNSUPPORTED_VERSION);
    let supported = at(unsupported, &["error", "data", "supported"]);
    assert_eq!(supported.as_array()[0], Json::str("2026-07-28"));
}

#[test]
fn cancelled_calls_have_no_reply() {
    let mut output = Vec::new();
    let server = Server {
        output: Mutex::new(&mut output),
        waiting: Mutex::new(Vec::new()),
    };
    let line = request(1, "tools/call", r#""name": "list_nodes""#);
    let call = server.receive(line.as_bytes(), &mut false).unwrap();
    let cancel =
        br#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#;
    assert!(server.receive(cancel, &mut false).is_none());
    server.run_tool(&call);
    assert!(server.waiting.lock().unwrap().is_empty());
    assert!(output.is_empty());
}

#[test]
fn arguments_are_checked() {
    let wrong = |name, arguments, expected: &str| {
        let error = call(name, arguments).unwrap_err();
        assert!(error.contains(expected), "{error}");
    };
    wrong("edit_patch", "{}", "missing 'operations'");
    wrong(
        "edit_patch",
        r#"{"operations": [], "create": true}"#,
        "name it in 'patch'",
    );
    wrong(
        "get_patch",
        r#"{"patch": 3}"#,
        "'patch' should be a string, not 3",
    );
    wrong("list_nodes", r#"{"x": 1}"#, "no argument 'x'");
    wrong(
        "describe_nodes",
        r#"{"kinds": ["nope"]}"#,
        "no node kind 'nope'",
    );
    wrong(
        "describe_nodes",
        r#"{"kinds": [1]}"#,
        "item 1, should be a string",
    );
    wrong(
        "probe",
        r#"{"patch": "p", "output": "o", "bar": 0}"#,
        "'bar' should be at least 1",
    );
    wrong(
        "probe",
        r#"{"patch": "p", "output": "o", "bar": 1.5}"#,
        "an integer",
    );
    wrong(
        "render",
        r#"{"patch": "p", "set": {"tension": 2}}"#,
        "'tension' should be at most 1",
    );
    wrong("render", r#"{"patch": "p", "wav": "p.componium"}"#, ".wav");
    wrong(
        "check_patch",
        r#"{"patch": "/no/such.componium"}"#,
        "can't read",
    );
}

#[test]
fn a_patch_from_nothing() {
    let file = TempFile::new("new.componium");
    let wav = TempFile::new("new.wav");
    let path = file.json();
    let edit = format!(
        r#"{{"patch": {path}, "create": true, "operations": [
            {{"op": "add_node", "type": "scale", "id": "key"}},
            {{"op": "add_node", "type": "sequencer", "id": "mel", "params": {{"degrees": "1 3 5 8"}}}},
            {{"op": "add_node", "type": "poly_synth", "id": "syn"}},
            {{"op": "add_node", "type": "audio_out", "id": "out"}},
            {{"op": "wire", "from": "key.scale", "to": "mel.scale"}},
            {{"op": "wire", "from": "mel.notes", "to": "syn.notes"}},
            {{"op": "wire", "from": "syn.audio", "to": "out.audio"}}]}}"#
    )
    .replace('\n', " ");
    let text = call("edit_patch", &edit).unwrap();
    assert!(
        text.starts_with("created ") && text.ends_with("no problems\n"),
        "{text}"
    );
    assert!(call("edit_patch", &edit)
        .unwrap_err()
        .contains("already exists"));

    let one = format!(r#"{{"patch": {path}}}"#);
    assert!(call("get_patch", &one).unwrap().contains(r#""id": "mel""#));
    assert_eq!(call("check_patch", &one).unwrap(), "no problems");
    assert!(call("describe_patch", &one)
        .unwrap()
        .contains("syn (poly_synth"));
    let probe = format!(r#"{{"patch": {path}, "output": "mel.notes"}}"#);
    assert!(call("probe", &probe)
        .unwrap()
        .starts_with("mel.notes (notes)"));
    let render = format!(
        r#"{{"patch": {path}, "bars": 1, "parts": false, "wav": {}}}"#,
        wav.json()
    );
    let text = call("render", &render).unwrap();
    assert!(
        text.starts_with("wrote ") && text.contains("Mix: peak"),
        "{text}"
    );
    assert!(std::fs::read(&wav.0).unwrap().starts_with(b"RIFF"));

    // A refused edit leaves the file alone.
    let before = std::fs::read(&file.0).unwrap();
    let bad = format!(
        r#"{{"patch": {path}, "operations": [{{"op": "remove_node", "node": "mel"}}, {{"op": "unwire", "to": "nope.x"}}]}}"#
    );
    let error = call("edit_patch", &bad).unwrap_err();
    assert!(error.contains("nothing changed: operation 2"), "{error}");
    assert_eq!(std::fs::read(&file.0).unwrap(), before);
}
