//! MIDI ports (WinMM on Windows, CoreMIDI on macOS, ALSA on Linux): outputs for notes and
//! clock, and inputs for following an external clock and for playing notes and controls.

use std::collections::{HashMap, HashSet};

use midir::{
    Ignore, MidiInput, MidiInputConnection, MidiInputPort, MidiOutput, MidiOutputConnection,
    MidiOutputPort,
};

const CLIENT: &str = "Procedural Music";

/// ALSA's loopback port on Linux: what is sent to it comes back in from it.
const LOOPBACK: &str = "Midi Through:";

/// Names each port so that saved patches find it again, leaving out the app's own ports
/// (ALSA lists the ends of our open connections). ALSA ends names with the port's address,
/// which changes from one boot (or plugging in) to the next, so it is dropped. Ports with
/// the same name are numbered. The loopback goes last, so it is only the default output
/// when there is nothing else.
fn name_ports<P>(ports: impl IntoIterator<Item = (P, String)>) -> Vec<(P, String)> {
    let own = format!("{CLIENT}:");
    let mut seen: HashMap<String, u32> = HashMap::new();
    let mut named: Vec<(P, String)> = ports
        .into_iter()
        .filter(|(_, name)| !(cfg!(target_os = "linux") && name.starts_with(&own)))
        .map(|(port, name)| {
            let name = if cfg!(target_os = "linux") {
                without_address(&name).to_string()
            } else {
                name
            };
            let count = seen.entry(name.clone()).or_insert(0);
            *count += 1;
            let name = match *count {
                1 => name,
                n => format!("{name} ({n})"),
            };
            (port, name)
        })
        .collect();
    named.sort_by_key(|(_, name)| name.starts_with(LOOPBACK));
    named
}

/// "Synth:Synth MIDI 1 24:0" without the " 24:0".
fn without_address(name: &str) -> &str {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match name.rsplit_once(' ') {
        Some((rest, address))
            if address
                .split_once(':')
                .is_some_and(|(client, port)| number(client) && number(port)) =>
        {
            rest
        }
        _ => name,
    }
}

fn inputs(input: &MidiInput) -> Vec<(MidiInputPort, String)> {
    let ports = input.ports().into_iter();
    name_ports(ports.filter_map(|p| input.port_name(&p).ok().map(|n| (p, n))))
}

fn outputs(out: &MidiOutput) -> Vec<(MidiOutputPort, String)> {
    let ports = out.ports().into_iter();
    name_ports(ports.filter_map(|p| out.port_name(&p).ok().map(|n| (p, n))))
}

/// Names of the MIDI input ports currently available.
pub fn input_names() -> Vec<String> {
    MidiInput::new(CLIENT).map_or(Vec::new(), |input| {
        inputs(&input).into_iter().map(|(_, name)| name).collect()
    })
}

/// The input ports that "every input" plays from: not the loopback, which would play the
/// app's own output back in.
pub fn instrument_names() -> Vec<String> {
    let mut names = input_names();
    names.retain(|n| !n.starts_with(LOOPBACK));
    names
}

/// Opens an input port and calls `on_message` with each message it receives (clock and
/// transport bytes included; sysex and active sensing are dropped). The port stays open
/// while the connection is kept. A port can only be opened once, so one connection
/// serves both clock and notes.
pub fn listen(
    name: &str,
    mut on_message: impl FnMut(&[u8]) + Send + 'static,
) -> Result<MidiInputConnection<()>, String> {
    let mut input = MidiInput::new(CLIENT).map_err(|e| e.to_string())?;
    // Clock is a timing message, which midir can drop; keep it.
    input.ignore(Ignore::SysexAndActiveSense);
    let (port, _) = inputs(&input)
        .into_iter()
        .find(|(_, n)| n == name)
        .ok_or_else(|| format!("MIDI input '{name}' not found"))?;
    input
        .connect(&port, "in", move |_, bytes, _| on_message(bytes), ())
        .map_err(|e| format!("couldn't open '{name}': {e} (is another program using it?)"))
}

/// Names of the MIDI output ports currently available.
pub fn port_names() -> Vec<String> {
    MidiOutput::new(CLIENT).map_or(Vec::new(), |out| {
        outputs(&out).into_iter().map(|(_, name)| name).collect()
    })
}

fn connect(name: &str) -> Result<MidiOutputConnection, String> {
    let out = MidiOutput::new(CLIENT).map_err(|e| e.to_string())?;
    let (port, _) = outputs(&out)
        .into_iter()
        .find(|(_, n)| n == name)
        .ok_or_else(|| format!("MIDI port '{name}' not found"))?;
    out.connect(&port, "out")
        .map_err(|e| format!("couldn't open '{name}': {e} (is another program using it?)"))
}

/// Open connections, opened on first use and kept until [`Midi::reset`].
#[derive(Default)]
pub struct Midi {
    connections: HashMap<String, MidiOutputConnection>,
    failed: HashSet<String>,
    default_port: Option<String>,
    pub last_error: Option<String>,
}

impl Midi {
    /// Closes every connection so ports are looked up again (after plugging in a device).
    pub fn reset(&mut self) {
        self.connections.clear();
        self.failed.clear();
        self.default_port = None;
        self.last_error = None;
    }

    /// Sends bytes to a port by name; an empty name means the first port found.
    pub fn send(&mut self, port: &str, bytes: &[u8]) {
        let name = if port.is_empty() {
            if self.default_port.is_none() {
                self.default_port = port_names().into_iter().next();
            }
            match &self.default_port {
                Some(n) => n.clone(),
                None => {
                    self.last_error = Some("No MIDI output ports found".into());
                    return;
                }
            }
        } else {
            port.to_string()
        };
        if self.failed.contains(&name) {
            return;
        }
        if !self.connections.contains_key(&name) {
            match connect(&name) {
                Ok(c) => {
                    self.connections.insert(name.clone(), c);
                }
                Err(e) => {
                    self.failed.insert(name);
                    self.last_error = Some(e);
                    return;
                }
            }
        }
        if let Some(conn) = self.connections.get_mut(&name) {
            if let Err(e) = conn.send(bytes) {
                self.last_error = Some(format!("{name}: {e}"));
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn port_names_last_between_boots() {
        let names = |raw: &[&str]| -> Vec<String> {
            let ports = raw.iter().map(|n| ((), n.to_string()));
            name_ports(ports).into_iter().map(|(_, n)| n).collect()
        };
        assert_eq!(
            names(&[
                "Midi Through:Midi Through Port-0 14:0",
                "Procedural Music:out 128:0",
                "Keys:Keys MIDI 1 24:0",
                "Keys:Keys MIDI 1 28:0",
                "Take 5:in 5 129:1",
            ]),
            [
                "Keys:Keys MIDI 1",
                "Keys:Keys MIDI 1 (2)",
                "Take 5:in 5",
                "Midi Through:Midi Through Port-0",
            ]
        );
        assert_eq!(without_address("Odd 1:x"), "Odd 1:x");
        assert_eq!(without_address(""), "");
    }
}
