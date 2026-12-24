//! The link between the desktop app and other programs on the same computer: how the MCP
//! server (`componium-cli mcp`) reaches the patch that is open.
//!
//! While access is on, the app has a [`Host`]: a TCP port of the loopback interface, which
//! the system picks. Its number and a secret token are in a file in the app's data folder
//! that only the user can read ([`file`]). A [`Client`] sends the token as its first line,
//! then requests as lines of JSON, each answered by a line: `{"command", "args"}`, then
//! `{"ok"}` or `{"error"}`.
//!
//! It isn't HTTP on purpose: any web page can make a browser send requests to a local port.
//! What a browser sends starts with something other than the token, and is hung up on.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::json::Json;

/// The app's identifier (`identifier` in `app/tauri.conf.json`), which names its data folder.
const APP_ID: &str = "io.github.plish-plash.Componium";

/// The longest request or answer, in bytes. Patches are some tens of kilobytes.
const MAX_LINE: u64 = 64 << 20;

/// How long a connection may say nothing before the host hangs up.
const IDLE: Duration = Duration::from_secs(60);

/// How long a client waits for an answer. Longer than the app takes to give up on one.
const PATIENCE: Duration = Duration::from_secs(30);

/// The file that says how to reach the app, in its data folder `dir`.
pub fn file(dir: &Path) -> PathBuf {
    dir.join("agent.json")
}

/// The app's data folder, as Tauri places it.
pub fn data_dir() -> Option<PathBuf> {
    let var = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share")))
    };
    Some(base?.join(APP_ID))
}

/// One line without its end, or `None` at the end of the input. Fails past `max` bytes.
fn read_line(input: &mut impl BufRead, max: u64) -> std::io::Result<Option<String>> {
    let mut line = String::new();
    input.take(max).read_line(&mut line)?;
    match line.pop() {
        None => Ok(None),
        Some('\n') => Ok(Some(line)),
        Some(_) => Err(std::io::ErrorKind::InvalidData.into()),
    }
}

/// The app's end. Dropping it closes the port, hangs up and removes the file.
pub struct Host {
    file: PathBuf,
    token: String,
    port: u16,
    open: Arc<AtomicBool>,
}

impl Host {
    /// Opens the port and writes the file into `dir`. `token` should be hard to guess, and
    /// different every time. `answer` runs a command with its arguments; it is called on a
    /// thread for each connection.
    pub fn open(
        dir: &Path,
        token: String,
        answer: impl Fn(&str, &Json) -> Result<Json, String> + Send + Sync + 'static,
    ) -> std::io::Result<Host> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        std::fs::create_dir_all(dir)?;
        let host = Host {
            file: file(dir),
            token,
            port,
            open: Arc::new(AtomicBool::new(true)),
        };
        host.write_file()?;
        let (token, open) = (host.token.clone(), host.open.clone());
        let answer = Arc::new(answer);
        std::thread::Builder::new()
            .name("agent link".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if !open.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(stream) = stream else {
                        // Out of file handles, say: don't spin.
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    };
                    let (token, open, answer) = (token.clone(), open.clone(), answer.clone());
                    std::thread::spawn(move || {
                        // A connection that breaks concerns only its client.
                        let _ = converse(stream, &token, &open, &*answer);
                    });
                }
            })?;
        Ok(host)
    }

    /// Writes the file whole, under another name first, so no one reads half of it.
    fn write_file(&self) -> std::io::Result<()> {
        let text = Json::obj(vec![
            ("port", Json::Num(self.port as f64)),
            ("token", Json::str(self.token.as_str())),
        ]);
        let new = self.file.with_extension("new");
        let _ = std::fs::remove_file(&new);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        writeln!(options.open(&new)?, "{text}")?;
        std::fs::rename(&new, &self.file)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.open.store(false, Ordering::SeqCst);
        // Unless another window's app has replaced it since.
        if read_file(&self.file).is_some_and(|(_, token)| token == self.token) {
            let _ = std::fs::remove_file(&self.file);
        }
        // Wakes the listening thread, which then ends.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
    }
}

fn converse(
    mut stream: TcpStream,
    token: &str,
    open: &AtomicBool,
    answer: &dyn Fn(&str, &Json) -> Result<Json, String>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(IDLE))?;
    let mut input = BufReader::new(stream.try_clone()?);
    let first = read_line(&mut input, token.len() as u64 + 1)?;
    if !first.is_some_and(|line| same(&line, token)) {
        return Ok(());
    }
    while let Some(line) = read_line(&mut input, MAX_LINE)? {
        if !open.load(Ordering::SeqCst) {
            break;
        }
        let result = Json::parse(&line).and_then(|request| {
            let command = request.get("command").and_then(Json::as_str);
            let args = request.get("args").unwrap_or(&Json::Null);
            answer(command.ok_or("missing command")?, args)
        });
        let reply = match result {
            Ok(value) => Json::obj(vec![("ok", value)]),
            Err(e) => Json::obj(vec![("error", Json::Str(e))]),
        };
        stream.write_all(format!("{reply}\n").as_bytes())?;
    }
    Ok(())
}

/// Compares without stopping at the first difference, whose place the time would tell.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// The port and token in the file.
fn read_file(path: &Path) -> Option<(u16, String)> {
    let json = Json::parse(&std::fs::read_to_string(path).ok()?).ok()?;
    let port = json.get("port")?.as_f64()? as u16;
    Some((port, json.get("token")?.as_str()?.to_string()))
}

/// A connection to the app.
pub struct Client {
    input: BufReader<TcpStream>,
    output: TcpStream,
}

impl Client {
    /// Connects to the app whose data folder is `dir`: `None` if it isn't running or
    /// doesn't give access.
    pub fn connect(dir: &Path) -> Option<Client> {
        let (port, token) = read_file(&file(dir))?;
        // The file outlives an app that crashed.
        let mut output = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).ok()?;
        output.set_read_timeout(Some(PATIENCE)).ok()?;
        output.write_all(format!("{token}\n").as_bytes()).ok()?;
        let input = BufReader::new(output.try_clone().ok()?);
        Some(Client { input, output })
    }

    pub fn call(&mut self, command: &str, args: Json) -> Result<Json, String> {
        let request = Json::obj(vec![("command", Json::str(command)), ("args", args)]);
        let lost = |e: std::io::Error| format!("lost the connection to the app: {e}");
        self.output
            .write_all(format!("{request}\n").as_bytes())
            .map_err(lost)?;
        let line = read_line(&mut self.input, MAX_LINE).map_err(lost)?;
        let reply = Json::parse(&line.ok_or("the app closed the connection")?)?;
        match (reply.get("ok"), reply.get("error").and_then(Json::as_str)) {
            (Some(value), _) => Ok(value.clone()),
            (None, Some(e)) => Err(e.to_string()),
            (None, None) => Err("the app's answer makes no sense".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let name = format!("componium-link-{}-{name}", std::process::id());
        std::env::temp_dir().join(name)
    }

    fn echo(command: &str, args: &Json) -> Result<Json, String> {
        match command {
            "echo" => Ok(args.clone()),
            other => Err(format!("no {other}")),
        }
    }

    #[test]
    fn a_client_talks_to_the_host_while_it_is_open() {
        let dir = temp("talk");
        assert!(Client::connect(&dir).is_none(), "no file");
        let host = Host::open(&dir, "secret".into(), echo).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(file(&dir)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let mut client = Client::connect(&dir).unwrap();
        let text = Json::str("two\nlines");
        assert_eq!(client.call("echo", text.clone()), Ok(text));
        assert_eq!(client.call("sing", Json::Null), Err("no sing".into()));

        // Closing the host also ends the connections it had.
        drop(host);
        assert!(client.call("echo", Json::Null).is_err());
        assert!(!file(&dir).exists());
        assert!(Client::connect(&dir).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn strangers_are_hung_up_on() {
        let dir = temp("strangers");
        let host = Host::open(&dir, "secret".into(), echo).unwrap();
        let request = r#"{"command":"echo","args":1}"#;
        let post = format!("POST / HTTP/1.1\r\n\r\nsecret\n{request}\n");
        for text in [
            post,
            format!("secreT\n{request}\n"),
            format!("\n{request}\n"),
        ] {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, host.port)).unwrap();
            stream.write_all(text.as_bytes()).unwrap();
            let mut answer = Vec::new();
            // Hanging up on unread input can also reset the connection.
            let _ = stream.read_to_end(&mut answer);
            assert!(answer.is_empty(), "{text}");
        }
        drop(host);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_host_leaves_the_file_of_a_later_one() {
        let dir = temp("two");
        let first = Host::open(&dir, "one".into(), echo).unwrap();
        let second = Host::open(&dir, "two".into(), echo).unwrap();
        drop(first);
        let mut client = Client::connect(&dir).unwrap();
        assert_eq!(client.call("echo", Json::Null), Ok(Json::Null));
        drop(second);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
