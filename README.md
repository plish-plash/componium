# Componium

A desktop app for making music by wiring up music theory.

In Componium, scales, chords, progressions and rhythms are values that flow along typed
wires between nodes. Nodes transform them (change mode, voice-lead, substitute,
syncopate), turn them into notes (arpeggios, basslines, random walks, Markov melodies,
four-part counterpoint), and play the result through built-in synths and drums or send
it to your MIDI gear. Every node shows a live preview of what it's producing, so the
theory is something you can see and hear at each step, not just the end result.

It's generative but repeatable: random parts play something new on every pass until you
like what you hear, and then you lock them. And it's live: the graph is evaluated just
ahead of the playhead, so you can rewire and retune while the music plays.

The name comes from the [Componium](https://en.wikipedia.org/wiki/Componium), a mechanical
organ built by Dietrich Nikolaus Winkel in 1821 that played endless random variations on a
theme.

![The Full song example: key and progression feed a harmonic context that the drums, bass, pads and lead groups follow; the inspector shows the progression's chords, and the timeline below shows the arrangement and every part's notes](docs/full-song.png)

**Highlights**

- **Theory you can see and hear.** Keys, modes, scales from several traditions (Phrygian
  dominant, Double harmonic, Hirajoshi, Pelog…) and custom scales; progressions in Roman
  numerals, scale degrees or chord symbols; voicings and voice leading; extensions,
  substitutions, modal borrowing and secondary dominants. Click any preview to hear it.
- **One harmony, many parts.** A Harmonic context node carries the song's key and chords
  to every part that doesn't have its own, so a bassline, pads and a lead follow the same
  progression without a tangle of wires.
- **Counterpoint with explanations.** A solver writes up to four voices by the rules of
  species counterpoint, and shows which rules each note bends and why it won over the
  next-best choice.
- **Whole songs.** Parts become groups, sections arrange them on a timeline with their
  own tempos and settings, and Perform mode cues sections live.
- **Theory views.** Circle of fifths, Tonnetz and interval matrix nodes follow the
  harmony as it plays.
- **Sound and MIDI.** Built-in synths (poly, mono, plucked string, mallet, wind), tuned drums and a drum kit, with effects, or MIDI out per
  part, with CC, clock in and out, and latency compensation. Play chords, scales and
  melodies in from a keyboard, record parts, or play live in Perform mode. Export to WAV
  or a standard MIDI file.

The design and its reasoning are in [DESIGN.md](DESIGN.md).

## Getting started

You need a Rust toolchain and the system libraries Tauri uses
([Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)). The app is developed
on Linux, and was developed on Windows before that.

```
cargo run --manifest-path app/Cargo.toml
```

The first build downloads and compiles Tauri, which takes a few minutes.

Then:

- **File ▾ › Examples…** lists the demo patches with what each shows: *Full song*, *Modal explorer*,
  *Progression to pads*, *Full band*, *Plucked strings*, *Mallets*, *Bends*, *Tuned drums*, *Game loop*,
  *Seasons*, *First species*, *Chorale* (all on the built-in synths) and *Full band (MIDI)*. Press **Space** to play.
- **File ▾ › New song** starts from a template: drums, bass, pads and lead as groups,
  following one key and progression, with a short arrangement. **New empty patch** gives
  a blank canvas.

The examples play through the built-in instruments on your default audio output.

## Using the editor

### Building a patch

- Double-click the canvas (or press Tab) to add a node. The menu lists categories on the
  left (Recent first, the nodes you added last) and their nodes on the right, with the
  highlighted node's description and ports below; ←/→ change category, ↑/↓ the node.
  Type to search every node.
- Drag from an output dot to an input dot to connect. Drop a wire on empty canvas to get
  a menu of nodes that accept it. Drag a connected input's dot to move or remove its wire.
- Port colors: scale (teal), chord (amber), rhythm (pink), notes (blue), audio (lime
  triangles), control (violet triangles). A chord wired into a scale input is converted
  automatically (shown with a badge on the wire). Sound chains run instrument → effects →
  Mixer → Audio out. A Mixer's **Send** output carries each channel at its send level, so
  one fully wet reverb (Mix 100%) can serve every part; bring it back on a second Mixer
  with the main mix, and end the chain with a **Limiter** so nothing clips.
- Nodes are compact: a title, ports, and a red ! when something is wrong. Select one to see
  everything about it in the **inspector** on the right (I shows or hides it): its help,
  problems, a live preview of its output and all its settings. To give a slider an exact
  value, click the number beside it and type (`1.2k` works for 1200).
- Previews draw scales and chords on a keyboard (a progression also gets a strip of its
  chords; hover one to see it), rhythms as a step grid, notes as a small piano roll and
  controls as a curve. They show what is playing: the 4 bars around the playhead, in the
  section playing, with its random choices and automation. Stopped, they show where Play
  will start, with what was last heard.
- **Pin** (●) the preview or a setting in the inspector to show it on the node too. Source
  nodes (Scale, Pattern, LFO…), Progression, Counterpoint and analysis nodes show their
  preview by default.
- To hear a scale, chord, progression or rhythm without wiring it up, click ▶ on its
  preview or click the name of its output. A scale plays as a run, chords as blocks and
  a rhythm as clicks, through a preview instrument, even while the song plays.
- Hover a wire to see what it carries: the value on that output, drawn like a preview,
  with its text. Wires into and out of groups show the value from the node that makes it.
- **File ▾ › Tidy up** (Ctrl+L) lays out the open patch or group in rows, from left to right;
  undo puts everything back.
- Edits apply while playing. Ctrl+S saves a `.componium` file, and the current patch is
  also autosaved between sessions.

### Harmony

- A **Harmonic context** node sets the song's key and chords: any scale or chord input
  left unwired anywhere (inside groups too) reads them, shown as "(context)" on the port.
  A wire always wins. The Song template feeds it from a key (a Scale node) and a
  Progression, so Bass, Pads and Lead follow along without wires.
- A **Progression** reads Roman numerals or scale degrees ("1 4 5", as triads, 7ths or 9ths)
  in the key wired into its Key input (a Scale node, or the Harmonic context); change the
  key and the chords follow. Numerals need a seven-note key; degrees work in any (a
  pentatonic, say). Chord symbols need no key.
- A Scale node set to **Custom** gets a one-octave picker for its notes.

### The nodes

| Family | Nodes |
| --- | --- |
| **Harmony** (in the key: the key input, or the Harmonic context) | *Chord from degree* builds the chord on a degree (pin the degree and drive it with Steps to write a progression). *Extend* stacks 7ths to 13ths. *Substitute* swaps in tritone, relative or parallel chords. *Borrow* takes chords on chosen degrees from a parallel mode (iv, ♭VI, ♭VII). *Secondary dominant* slips V7 of each target chord in before it. *Transpose* moves chords by semitones or by scale steps, *Transpose key* moves a scale, and *Scale set* intersects, joins or subtracts two scales. |
| **Voicing** | *Voice*, *Voice lead*, *Drop voicing*, *Invert*, *Spread* (bass kept, the rest spread over some octaves) and *Close / open*. |
| **Melody** (one note per rhythm hit) | The *Arpeggiator* runs through each chord's tones. *Degree sequencer*, *Random walk*, *Markov* (learns which degree follows which from a melody, typed as degrees or wired into Train, and improvises in its style) and *Contour* (a line that rises, falls, arches or waves over each phrase) play from a scale. *Motif transform* plays each phrase of a melody backwards, upside down (in the key), stretched or squeezed. |
| **Rhythm** | *Pattern*, *Euclidean*, *Polyrhythm* (3 against 4 and the like), *Combine* (or, and, xor, A not B, and Drop, which turns A's hits where B hits into dropped hits), *Rotate*, *Subdivide* (ratchets), *Swing*, *Accent* (an accent pattern over the hits) and *Probability* (each hit plays with some chance, rolled again every pass; unwired, it thins out sixteenths). A **dropped hit** (`o` in a Pattern) doesn't play but still counts as a hit, so a Degree sequencer steps past it rather than waiting; a hit that loses its roll works the same way. Combining keeps the rolls: And plays exactly where both rhythms play. Hits with a chance show faded in the step grid, dropped hits as outlines. |
| **Notes** | *Octave*, *Quantize to scale*, *Velocity* (with a curve), *Humanize* (small random timing and loudness), *Legato* (hold each note to the next), *Note delay* (with echoes), *Note filter*, *Rhythm gate* (and/or/xor/drop notes with a rhythm's hits, like Combine, or replace their rhythm), *Split by range*, *Repeat bars* (loop the first bars of every block into a riff), *Merge* and *Split voices*. *Harmonizer* adds a parallel third or sixth in the key. *Pitch shape* bends notes while they sound (scoops, falls, bends partway, releases from above) by scale steps or cents, and adds vibrato; the built-in instruments follow it. |
| **Analysis** (follow the harmony as it plays; unwired, they show the Harmonic context) | *Circle of fifths* (the key on the rim, the chord as a shape, the path of the roots), *Tonnetz* (the chord's triads on the grid of fifths and thirds) and *Interval matrix* (every interval in the chord, and its interval-class vector). |

Parts (*Play chords*, *Chord root*, *Drum hit*), control, structure, MIDI input, sound
and output nodes are covered in the sections below; every node explains itself in the inspector.

### Randomness

Random nodes (Random walk, Markov, Probability, Humanize, Random, the Arpeggiator's Random
pattern, Counterpoint's Variety) play something new on every Play.

- 🔒 on the node (or in the inspector) locks one, keeping what it's playing now; it then
  plays the same every time. 🎲 rerolls a locked node.
- In the toolbar, **🔓 Fresh / 🔒 Locked** does the same for the whole song, and 🎲 there
  rerolls everything unlocked (or the song's seed, when locked).
- Exports match what you heard.

### Automation

A pinned number setting gets a violet input on the node: wire a **Control** node into it
to automate the setting.

- *LFO* repeats a wave between two values, and *Ramp* moves from one value to another over
  some bars.
- *Steps* holds a list of values in turn, and *Random* picks a new value in a range; both
  move on at each hit of a rhythm wired in, or once a bar without one.
- Values are in the setting's own units (an LFO from 1 to 7 on Mode rotate's Degree walks
  the modes), and are read every sixteenth while playing.
- Synth and effect settings (cutoff, levels, mix) can be automated too, as can Mixer
  levels for fades.
- *Game parameter* is a value that a game playing the project sets as it runs, such as the
  weather. Its sliders are above the timeline (see
  [Playing a project in a game](#playing-a-project-in-a-game)).
- Drop a control wire on empty canvas to pick a node to automate.

### Groups

Select some nodes and press **Ctrl+G** to collapse them into a group; wires that cross its
edge become its ports. **Open** (or double-click the header, or Enter) goes inside; Esc or
the path at the top left goes back up. Inside a group:

- *Group inputs* and *Group outputs* carry its ports. Drag a wire from a node's input to
  "+ add" on *Group inputs* (or from an output to *Group outputs*) to add a port;
  double-click a port name to rename it, and click × to remove it.
- In the inspector, the ◆ next to a setting shows it on the group node, so the group can be played
  from outside. Double-click a shown control's label on the group node to rename it.

**⋯** on a group renames it, ungroups it (Ctrl+Shift+G), or saves it to the **library**;
saved groups appear under *Library* in the add-node menu of every project.

Ctrl+C / Ctrl+X / Ctrl+V copy, cut and paste nodes (with the wires between them), into any
graph or group, and between windows; pasted nodes land under the mouse.

### Arranging a song

The timeline at the bottom lists the song's sections, with an overview of every part's
notes below. Each section has a name, a length in bars and, optionally, its own tempo.
Drag its top edge to make it taller or shorter (double-click the edge to fit it to the
content again).

- Click a section to select it: node previews then show that section, and Play starts
  there. Drag sections to reorder them; **+ Section**, **Duplicate** and **Delete** do
  what they say. Click the ruler to start from another bar.
- **Edit *B* only**: while on (the canvas gets an orange edge), parameter changes apply to
  the selected section only. Nodes the section changes have an orange outline and a count
  of their changed settings (a group counts those inside it); hover over the count to list
  them. In the inspector, changed parameters show an orange dot; click it to go back to
  the song's value.
- **Select** nodes (notes, rhythm, chords or scale) pass on one of their inputs, chosen by
  number (0 for none): set *Input* on the node, or wire a control into it. A **Section**
  control outputs a value for each section (`A = 1, Outro = 2`, `*` for any, `A#2` for the
  second A; a Default for the rest), so wiring it into a Select's Input plays different
  inputs in different sections, and wiring it into any other setting changes that setting
  by section. The template's
  lead plays only in A and B this way. Its *Glide bars* moves from the previous section's
  value instead of jumping: wired to a mixer level, it fades a part in or out.
- Each section starts its own time from bar 1, so a progression or phrase restarts with
  every section. Random nodes that aren't locked play something new in each section.
- **Play once / Loop song / Loop section** sets what Play does.
- Click a part's name to open its lane into a piano roll (voices in colour) or, with
  **Staff**, onto a staff (treble, bass or both, as the notes need), across the whole song.
  Selecting a node marks the lane of the part it belongs to.
- **− Fit +** (or Ctrl+wheel) zooms the timeline; the wheel and the scrollbar move along
  the song (Shift+wheel when open lanes are scrolling up and down).

### States

Set **Song** to **States**, beside *Arrangement*, for music that stays in a section until
something asks for another, as a game would ([Playing a project in a
game](#playing-a-project-in-a-game)). A button for each state appears above the timeline:
click one to go there. Sections with the same name are one state, and each section has:

- **Then**: repeat, or go on to another section. Two sections called Spring that lead to
  each other make a longer, more varied Spring.
- **Enter**: when it takes over once it's asked for. That's the next bar, the next 2, 4 or 8
  bars counted from the start of the section playing, or that section's end.
- **Via**: a section to play once on the way in. It gets no button of its own.

Notes still sounding are let go when the section changes, and a new tempo is reached over
the first bar. The timeline marks sections that repeat (↻), lead on (→) or lead into a state
(⇢). Exports play every section once, in order.

### Performing

**Perform** (top right) hides the timeline and shows a button per section. Click one (or
press 1–9) to jump to it at the next bar line; it then loops until you cue another. With
states, the buttons ask for a state, as they do in Compose mode.
Parameter edits wait for the bar line, and controls shown on groups get bigger. Perform
mode also plays the live MIDI input nodes (see below).

### Counterpoint

![The Chorale example: a Counterpoint node writes soprano, alto, tenor and bass over a progression in G major, shown as a piano roll with each voice in its own colour](docs/counterpoint.png)

The **Counterpoint** node writes up to four voices (soprano, alto, tenor, bass). Set each
voice to *Off*, *Free* (the solver writes it) or *Fixed* (the line wired into `fixed`, such
as a cantus firmus). With no fixed voice, wire a progression into `chords` and it writes
in chorale style. *Species* sets the rhythm (1st: note against note … 5th: florid);
*Phrase bars* is how much it plans at once, and should match the length of the fixed
line or progression.

- The piano roll on the node shows the result. Orange outlines mark minor issues, red
  outlines broken rules, and dashed lines join the two notes of a parallel or crossing.
  Hover a note to see which rules it bends and what the next-best note would have cost.
- The rule groups (Parallels, Dissonance, Melody, …) can be switched off to hear what
  each one does.
- *Variety* adds random preference so the solver picks among good answers; locked (the
  default), the same seed gives the same lines, and unlocked you get new lines on each Play.
- While playing, a quick answer is used at once and a more thorough search finishes in
  the background (the roll shows *refining…* meanwhile). Exports always use the thorough
  answer.
- **Split voices** sends each voice to its own instrument (soprano = v1 … bass = v4), and
  **Piano roll** shows the notes on any wire.

### MIDI and export

To drive external synths, end a chain in **MIDI out** and pick the port. Notes with a
Pitch shape are sent as pitch bend, over the synth's **Bend range** (±2 semitones unless
set otherwise); bend moves the whole channel, so give a bent line a channel of its own.
**MIDI CC out** sends a Control (an LFO, Ramp or Steps) as control changes, pitch bend or channel pressure.
The **MIDI ▾** menu holds the rest of the MIDI setup:

- **Clock out** sends MIDI clock and start/stop to a port.
- **Clock in** follows another device's clock: its tempo and Start/Continue/Stop drive
  playback (the BPM box shows the incoming tempo while following).
- **MIDI in** picks the keyboard or controller to play in from (or every input). It can
  be the same port as Clock in.
- **Live lookahead** is how far ahead the engine works in Perform mode: shorter hears
  what you play sooner, longer gives heavy patches more room if they stutter. The menu
  shows the resulting delay. It's saved on this computer.
- **Latency** shifts everything sent to a port by some milliseconds, so external synths
  line up with the built-in sound. It's saved on this computer, not in the project.
- **Refresh ports** looks for newly connected devices.

### Playing in from a MIDI keyboard

With a **MIDI in** port chosen, there are three ways to bring in what you play:

- **🎹 buttons** next to some settings set them by playing: hold a chord to set a
  **Chord**, play chords one after another into a **Progression** (click 🎹 again when
  done), or play a scale (from its root) or a melody into a **Scale**, **Degree
  sequencer** or **Markov** node; notes played in turn are taken after a two-second
  pause. Degrees are counted in the scale reaching the node. It's an ordinary edit, so
  it's saved and can be undone.
- **Recorded notes** loops a part you played. Press its ⏺ and play: recording starts
  where its loop does (at once if you arm it before pressing Play) and lasts one pass.
  Quantize and Transpose apply as it plays, so the recording itself is kept as played.
- **MIDI in** and **MIDI CC in** play live, in Perform mode only. MIDI in outputs your
  notes, and a Chord of the keys you hold (feed it to an Arpeggiator); MIDI CC in turns a
  knob into a Control for any pinned setting. Notes sound a little after you play them
  (the live lookahead plus a 1/32 beat), or on the next Quantize step. Live input isn't
  exported; record a part to keep it.

**File ▾ › Export** renders the song through the built-in instruments to a WAV file
(faster than real time), or writes a standard MIDI file with one track per part (named
after its group) and the tempo changes.

### Keyboard and mouse

| Action | Keys |
| --- | --- |
| Add a node | Double-click the canvas, or Tab |
| Play / stop | Space |
| Remove, duplicate | Del, Ctrl+D |
| Copy, cut, paste | Ctrl+C, Ctrl+X, Ctrl+V |
| Undo, redo | Ctrl+Z, Ctrl+Y |
| Group, ungroup | Ctrl+G, Ctrl+Shift+G |
| Open a group, go back up | Enter (or double-click its header), Esc |
| Frame everything | F |
| Tidy up the open patch or group | Ctrl+L |
| Show or hide the inspector | I |
| Save, save as, open | Ctrl+S, Ctrl+Shift+S, Ctrl+O |
| Zoom, pan, select a box | Mouse wheel, drag the background, Shift-drag |
| Cue a section or state (Perform mode) | 1–9 |

## Playing a project in a game

The engine crate, `componium`, plays saved projects inside another Rust program: a
project's random parts make background music that is new each time. It has no dependencies
outside this repository, and leaves the sound card to the game's own audio library.

```rust
let project = std::fs::read_to_string("music.componium")?;
let (mut player, mut renderer) = componium::Player::load(&project, 48_000)?;
player.play();

// In the audio callback: interleaved stereo at the sample rate given above.
renderer.render(&mut samples);

// Every frame:
player.update();

// When the game wants to:
player.set_master_volume(0.3); // smoothed
player.set_param("weather", 0.8); // 0 to 1; false if the project has no such parameter
player.request_state("winter");   // false if the project has no such state
player.stop(2.0);              // fades out over two seconds
```

**Game parameters** let the music follow the game. In the editor, wire a *Game parameter*
node into any pinned setting and give it a name. The game sends 0 to 1, and the node turns
that into its own range:

- *Min* and *Max* are what 0 and 1 become (a Min above Max turns it around). Several nodes
  can share a name, each with its own range, so one value can thin out a rhythm and darken a
  synth.
- *Steps* gives that many separate values instead: with Min 1, Max 3 and 3 steps it drives a
  *Select* between three inputs.
- *Change* waits for the next beat or bar, and *Glide bars* moves there gradually.
- The sliders above the timeline (or the cue buttons, in Perform mode) stand in for the game.
  Their values are saved with the project: the game starts from them, and exports use them.
  `componium-cli`'s `--set weather=0.8` tries others.

The *Game loop* example has two. *Energy* sets how busy the harp is and brings in the marimba
and drums; *Weather* darkens the pad and adds reverb.

**States** are for bigger changes, such as a season or a place. Arrange the project's sections
as [states](#states), and ask for one by name. The project decides when and how the music
gets there, so the game can ask every frame: asking for the state that is playing does
nothing, or drops an earlier request. Before `play()`, it picks where to start.
`player.state()` is the one being heard, and `player.states()` lists them. The *Seasons*
example has four, with a snowfall on the way into winter.

- Without sections the project plays on forever; with them, the arrangement loops, or stays in
  a state until you ask for another.
- Notes are decided 250 ms ahead (`set_lookahead`), so a slow frame isn't heard. After a
  longer stall the music has a gap, then carries on in time.
- The music's clock is the audio rendered, so it pauses when the audio does.
- An update is usually far below a millisecond, but a Counterpoint node can take about 10
  ms to start a phrase. With those, call `update` from a thread of its own.
- `player.issues()` lists what won't be heard, such as MIDI nodes. `player.set_salt(n)`
  makes the random parts repeatable, and `player.cpu_load()` measures the rendering.
- Synthesis is slow without optimization. In a game's debug builds, optimize the
  dependencies: `[profile.dev.package."*"]` with `opt-level = 3`, in its `Cargo.toml`.

`crates/engine/examples/game.rs` plays a project through a stall, a quieter stretch and a
fade, with a calm stretch that lowers *Energy*, and writes what is heard to a WAV file.

## Developing

```
cargo test --workspace                                 # theory, synth and engine tests
cargo run -p componium --example dev_server            # the editor in a browser at http://127.0.0.1:8765
cargo run -p componium --example game --release         # a project played as a game would, to game.wav
cargo run -p componium-cli --release -- check patch.componium           # what looks wrong
cargo run -p componium-cli --release -- describe patch.componium        # what each part plays
cargo run -p componium-cli --release -- probe patch.componium node.port   # what is on one wire
cargo run -p componium-cli --release -- render patch.componium out.wav  # or out.mid; with levels
cargo run -p componium-cli --release -- edit patch.componium ops.json   # change it with a list of operations
cargo run -p componium-cli -- nodes euclid             # a node's ports and settings; NODES.md has them all
cargo run -p componium-cli -- prog --key "C major" --out demo.mid "ii7 V7 Imaj7 -"
```

`edit` is for scripts and AI agents: [AUTHORING.md](AUTHORING.md#changing-a-patch) shows how.
`check` lists problems: issues, settings that don't exist or are out of range, parts that never play, outputs nothing uses, and
instruments whose sound never reaches an Audio out. `describe` prints the sections,
the harmony every four bars and each part's notes (count per bar, ranges, a text piano
roll), and the rules Counterpoint nodes broke; `--section B` keeps to one section. `probe` prints the value on one node's output, as hovering over its wire does in the
editor, for the 4 bars around `--bar`. `render` writes the audio and measures it: peak, true peak, RMS, loudness
(LUFS), crest and stereo width for the mix and for each part alone, their levels by octave band
(which parts share a frequency range) and every bar's level, so balance can be checked without
listening. `--spectrum` adds the octave bands of every bar, for sweeps and buildups; with
`--solo node`, of one part.

`componium-cli mcp` gives AI agents the same commands as tools, over MCP (Model Context Protocol):
the authoring guide, the node catalog, and creating, editing, checking and rendering patches, in
files or open in the app. To add it to Claude Code:

```
cargo build --release -p componium-cli
claude mcp add componium -- "$PWD/target/release/componium-cli" mcp
```

For an agent to work on the patch you have open, turn on *File → Let AI agents edit this patch*
(off at first, then remembered). You see and hear each change at once, and undo it as one step. The agent can also play a section
or state, stop, and move the game parameters.
Saving stays with you. Only programs running as you, on this computer, can connect.

The dev server runs the real engine behind the UI but sends no MIDI, which makes it
handy for working on the editor.

[NODES.md](NODES.md) lists every node with its ports and settings, for writing patches by hand
or with an AI agent; `NODES.json` is the same as data. Both are generated by
`componium-cli nodes`. [AUTHORING.md](AUTHORING.md) has recipes: parts, harmony, sections,
variation and levels.

## Layout

| Path | What it is |
| --- | --- |
| `crates/theory` (`componium-theory`) | Theory core: tunings, pitches, scales, chords, Roman numerals, rhythms, progressions, voicing and voice leading; and the counterpoint solver (species rhythms, the rule set, beam search with local improvement, and explanations: which rules each note bends, and the next-best note). No dependencies; all but the solver builds without `std`. |
| `crates/synth` (`componium-synth`) | Built-in sound: poly and mono subtractive synths, a plucked-string synth, a mallet synth, a wind synth, a tuned drum, a synthesized GM drum kit, filter, drive, chorus, delay, reverb, EQ, compressor, limiter, a mixer with a send bus, and the rack that wires them together. No dependencies. |
| `crates/engine` (`componium`) | Node catalog, graph evaluation, the arrangement and transport, lookahead scheduler, MIDI dispatch, offline rendering and MIDI file export, playing projects inside other programs (`Player` and `Renderer`), plus the JSON command API the UI talks to. Depends on the two crates above, and re-exports them. |
| `crates/cli` (`componium-cli`) | Command line: theory lookups that write MIDI files, and headless checks of patch files (check, describe, probe, render with measurements), edits, and an MCP server for AI agents. |
| `app` (`componium-app`) | Tauri 2 desktop app: hosts the editor UI (`app/ui`, plain HTML/JS, no build step), runs the engine on a scheduler thread, plays audio with `cpal` and sends MIDI with `midir`. Its own Cargo workspace. |

## Design decisions in the code

- **Pitches are integer steps of an EDO.** 12-EDO is the default, and its step numbers
  equal MIDI note numbers (C4 = 60). Other EDOs up to 64 work in the theory core;
  MIDI output currently sends the nearest 12-EDO note (pitch bend comes later).
- **Spelling is display data.** C#4 equals Db4; scales supply spellings, so F major
  spells Bb.
- **The graph is a pure function of time.** Theory values travel as whole looping
  timelines; note generators return only the notes that start in the requested window.
  The scheduler evaluates a sixteenth at a time about 120 ms ahead of the playhead, so
  edits are heard within a beat.
- **Audio is sample-accurate.** Instrument notes are sent to the audio thread ahead of
  time with timestamps, and the rack applies them within 64 samples (1.3 ms). Sound
  state (held notes, delay and reverb tails) survives edits to a node's settings.
- **Built-in synths play any tuning exactly**, because they receive frequencies rather
  than MIDI note numbers.
- **Randomness is fresh unless locked, and capturable.** Each Play draws a new *salt*
  (mixed per section and lap). An unlocked node plays from `fresh_seed(seed, salt)`, a
  locked one from its seed, both hashed with the phrase, so locking with the fresh seed
  keeps exactly what was playing. A project lock fixes the salt. Previews, the timeline
  overview and exports all use the engine's current salt, so they match playback.
- **Previews evaluate what's playing.** The engine picks the 4-bar block under the
  playhead (or the cursor when stopped); with automation it evaluates that block a
  sixteenth at a time, as playback does. A `previewKey` in the status tells the editor
  when to fetch new previews.
- **The harmonic context is implicit wiring.** When the graph is compiled, unwired scale
  and chord inputs of nodes that don't feed the context are connected to it.
- **Counterpoint is a search, scored by rules.** Every rule adds a cost (strict rules a
  large one), and a beam search followed by local improvement looks for the cheapest set
  of lines. The cost breakdown is what the piano roll explains. Solutions are cached by
  problem, so the scheduler only solves when something changes.
- **Groups are flattened when the engine reads a project.** Inner nodes get path ids such
  as `drums/k`; issues, previews, section changes and sound modules all use those paths,
  so the evaluator never sees a group.
- **Sections compile to their own graphs.** Each distinct set of section changes is
  compiled once; the scheduler picks the graph, tempo and sound settings of the section
  it is evaluating, and evaluates it in section time.
- **Fixed-size theory values and integer time** (960 ticks per quarter note) keep the
  door open to running patches on a microcontroller later.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or
  <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for
inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed
as above, without any additional terms or conditions.
