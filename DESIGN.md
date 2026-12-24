# Componium Node Graph — Design Document

Oct 24, 2026 · @Elliot

## Overview

The app is a node graph where music-theory objects (scales, chords, rhythms, progressions) are typed values that flow between nodes and end as notes played by a built-in synth or sent out as MIDI. Its purpose is to make theory visible and playable, especially how several voices fit together over a shared harmony.

**Goals**

- Explore theory interactively: every scale, chord and progression can be seen, heard and transformed.
- Write multi-voice harmony and counterpoint, with voice-leading rules the user can switch on and inspect.
- Build a full piece: lead, bass, pads and drums, arranged into sections.
- Run standalone with its own audio engine, or drive external synths over MIDI (per track).
- Stay live: edit the graph while it plays, with no stop/recompile cycle.
- Stay fresh by default: each pass is newly random, and locking a node's seed (or the project's) makes it repeat exactly.

**Non-goals (v1)**

- Audio recording, sample editing or a full mixing console.
- Engraving-quality notation (a simple staff view is in scope; publishing scores is not).
- Hosting third-party VST/AU plugins; third-party sounds come through MIDI out.

## Core concepts

The graph is a pure function of musical time: given a time window, a seed and the current parameters, it returns the note and control events in that window. Nothing in the graph holds hidden playback state, which is what makes seeking, looping, live editing and reproducible output possible. The one exception is the live MIDI input nodes (see MIDI in), which read what is being played; they only play in Perform mode and never export.

**Musical time.** Time is counted in ticks at 960 per quarter note, shown to the user as bars.beats. Tempo can change by section; the meter is one for the whole song. Seconds only appear at the very end, in the scheduler.

**Static vs. timed values.** Every value can be a single value ("C Dorian") or a timeline of values ("Dm7 for 2 bars, G7 for 2 bars"). A node that accepts a static value also accepts a timeline and is applied per segment, so a Transpose node works on one chord or on a whole progression without a second version. A progression is simply a timeline of chords, and a key change a timeline of scales.

**Evaluation.** Each distinct set of section overrides compiles once into a flat graph (groups are flattened, nodes put in evaluation order, wires turned into slots). The scheduler asks the graph for a short window just ahead of the playhead, one sixteenth note at a time (a 1/32 beat in Perform mode), pulls from the output nodes backward, and queues the resulting events for the audio engine and MIDI ports. Evaluation is cheap enough to run in full for every window; the one cache is the counterpoint solver's, which is keyed by problem, answers quickly at once and finishes a thorough search in the background. An edit recompiles the graph, which takes over from the next window.

**Previews follow playback.** Node previews, analysis nodes, the wire probe and auditions all show what is playing: the 4-bar block around the playhead, in the section and repeat playing, with its random choices and automation, evaluated slice by slice like playback. Stopped, they show where Play will start, with what was last heard.

**Randomness.** Generative nodes (Random walk, the Arpeggiator's Random pattern, Counterpoint's Variety, Probability, Humanize, Markov) draw from a stream derived from their seed and the phrase or tick. Unlocked, the stream also mixes in a salt that changes on every Play and differs per section and per repeat, so each pass is new. Locked, a node draws from its seed alone and plays the same every time; locking keeps exactly what was just heard, and "reroll" picks a new seed. A project-wide lock fixes the salt, making the whole piece reproducible, and the project reroll picks a new salt (or a new project seed when locked). Exports use the same salt as playback, so they match what was heard.

**Harmonic context.** A *Harmonic context* node carries the song's key and chord progression, usually fed by a Scale node (the key) and a Progression that reads its numerals in that key. Every Scale or Chord input left unwired anywhere in the project, inside groups too, reads it implicitly (the port shows "(context)"), so a bassline, a pad and a lead all follow the same progression without a wire from one shared source to every part. An explicit wire always overrides the context. Select nodes and the nodes that feed the context itself don't read it. Section overrides on the key's Scale node or on the Progression change the context per section, for example a key change in B.

## Data types

Port types split into three layers: abstract theory (what notes are allowed), material (which notes, when) and signal (what you hear). Wires connect only compatible types; the one safe conversion happens automatically and shows as a small badge on the wire.

| Type | Holds | Example | Layer | Port |
| --- | --- | --- | --- | --- |
| Scale | Root plus a set of pitch classes that repeats every octave, with spelling; supports degree arithmetic | D Dorian, C major pentatonic | Theory | teal circle |
| Chord | A finite set of absolute pitches (a voicing), with optional root and symbol | Cmaj7 as C3 E3 G3 B3 | Theory | amber circle |
| Rhythm | A looping pattern of onsets, each with offset, duration, velocity (accent) and a chance of playing (up to three dice rolls and a truth table over them, so combining rhythms keeps which hits play; a hit that never plays is a dropped hit, still counted by the nodes that step along a rhythm) | Euclidean 5 of 8 over 1 bar | Material | pink square |
| Notes | Concrete events: start, duration, pitch, velocity, voice number, and an optional pitch expression (a starting offset, up to two glides and vibrato) | A pad part for 8 bars | Material | blue square |
| Control | A number over time: constant, LFO, ramp or steps | Filter cutoff ramp | Signal | violet triangle |
| Audio | A stereo sample stream inside the built-in sound engine | Synth output | Signal | lime triangle |

Scale and Chord values can be static or timelines (a progression); Rhythm loops; Notes are absolute events; Control is a function of time.

Type flow: theory → material → events → output

Every part follows this path: theory values constrain which pitches are allowed, material decides which and when, and Notes is the type every instrument and MIDI output accepts. Control drives settings: wiring a Control into a node's pinned setting automates it.

**Scale and chord are two views of one idea.** A chord's notes, repeated across octaves, form a scale (a "chord scale" or arpeggio field); choosing voices from a scale within a range gives a chord. A chord wired into a scale input becomes its chord scale automatically, and the *Voice* node goes the other way, which lets a melody be constrained to chord tones as easily as to a mode.

**Pitches and intervals** are types in the theory library (a step number in the tuning plus optional spelling, and a distance in steps), not port types: a single note is a one-note Chord, and an interval is a node setting such as Transpose's amount.

**Spelling.** Pitches carry an optional spelling (C# vs. Db) supplied by the scale or chord symbol they came from (seven-note scales use one letter per degree; smaller scales spell each note by its interval from the root, so D Hirajoshi has Bb, not A#). Arithmetic ignores it; the staff view and theory displays use it.

**Tuning.** The theory library stores pitches as integer steps in an equal division of the octave (EDO), and its scales, chords and intervals work in any EDO. The app runs in 12-EDO; a project tuning setting (19, 22, 24, 31…) is after v1, since counterpoint, the synths and MIDI out (pitch bend) would all need to follow it.

**Implicit conversion** (shown with a badge): Chord → Scale (repeat across octaves). All other conversions are explicit nodes (Voice, Chord from degree, Arpeggiator, Play chords, Drum hit…).

## Nodes

Nodes are small, single-purpose and grouped into categories that follow the type flow; the exact set grows over time, and each node documents itself in the inspector. Nodes are compact on the canvas (title, ports and a red ! when something is wrong); selecting one shows its help, problems, a live preview of its output and all its settings in the inspector. The preview and any setting can be pinned to show on the node; previews are pinned by default for sources, progressions, Counterpoint and analysis nodes.

| Category | What its nodes do | Main types in → out |
| --- | --- | --- |
| Theory | Make keys, chords and progressions, and transform them: modes, transposition (chromatic or in the key), extensions, substitutions, modal borrowing, secondary dominants, scale set operations | → Scale, Chord |
| Voicing | Place chords' notes in octaves: pick voices in a range, lead voices smoothly from chord to chord, drop, invert, spread, open and close | Chord → Chord |
| Rhythm | Make and bend patterns: step grids, Euclidean and polyrhythms, combining, rotating, ratchets, swing, accents, probability | → Rhythm |
| Melody | Turn harmony and rhythm into lines (arpeggios, degree sequences, random walks, Markov chains, contours), or reshape a melody (retrograde, inversion, augmentation) | Chord, Scale, Rhythm, Notes → Notes |
| Parts | The usual jobs of a band's parts: block chords, basslines, drum hits | Chord, Rhythm → Notes |
| Notes | Operate on note streams: octave, quantize, velocity, humanize, legato, delay, filter, split, repeat, merge, pitch shape (bends and vibrato) | Notes → Notes |
| Counterpoint | Write voices that obey the rules (see below), or harmonize a line in the key | Notes, Chord → Notes |
| Control | Numbers over time for automation: LFOs, ramps, steps, game parameters | → Control |
| Input | Notes recorded from the MIDI input, and live notes, held chords and controllers | → Notes, Chord, Control |
| Structure | The Harmonic context and Select nodes; any selection can also become a group | any → any |
| Sound and effects | The built-in instruments, mixer and effects | Notes, Audio → Audio |
| Output | Speakers, and MIDI notes or controls to external gear | Notes, Audio, Control → |
| Analysis | Views that follow playback: piano roll and staff (with the rule overlay), circle of fifths, Tonnetz, interval matrix | any → (view only) |

Some ideas live outside the node list: the probe is hovering a wire; song form is the arrangement timeline; subgraphs are groups (Ctrl+G); a key is a Scale node; an interval is a node setting.

The analysis nodes are central to the theory goal: dropping a Tonnetz or circle-of-fifths node into a project shows the harmony moving while it plays. Unwired, they show the Harmonic context; wired, whatever chord or key they are given.

**Automation.** Pinning a number setting gives the node a Control input for it (seeds excepted). Control nodes produce values in the setting's own units: an LFO from 1 to 7 on Mode rotate's Degree walks the modes, and a Steps node on Chord from degree's Degree writes a progression. Settings are read every sixteenth while playing; synth, effect and mixer settings are automated in the sound engine.

**Game parameters.** A Game parameter node outputs a named value that the program playing the project sets, from 0 to 1, mapped to the node's own range. The game knows only names, and the project decides what each does to the music. The engine doesn't smooth values as they arrive, which would be hidden playback state. It keeps when each value changed (in play ticks, as far back as the longest glide), and a node works out its value at a tick from that history: a change waits for the next beat or bar line, and a glide is the average over the preceding bars, which is a straight line that can also turn part way. Setting a value recompiles nothing. A value takes effect in the first window not yet evaluated, so it is heard one lookahead later. The latest values are part of the project, like the tempo: exports and the song overview use them throughout.

## Voice leading and counterpoint

Counterpoint is handled by one Counterpoint node: up to four named voices (soprano, alto, tenor, bass) sharing one harmonic context, with rules applied as weighted costs and a solver that picks the lowest-cost notes. Rules come in groups (parallels, dissonance, melody, spacing, tendency tones, harmony, cadence) that the user can switch off on the node to hear what changes. (An earlier plan split this into Voice group, Species solver and Rule set nodes; in practice the three were always used together, so they were merged.)

**Voices.** Each voice is Off, Free or Fixed, with a range (e.g. soprano C4–G5); one voice can be fixed to the line wired into the node (a cantus firmus or a user-written melody). With no fixed voice the node writes over a chord progression in chorale style. It outputs one Notes stream tagged by voice, which Split voices routes to separate instruments or MIDI channels. The node plans a whole phrase at a time, caches solutions by problem, and during live playback uses a quick answer at once while a thorough search finishes in the background.

**Rules as costs.** A rule returns a cost for a candidate move, and hard rules return infinity. Starting rule set:

- Parallel and hidden 5ths and octaves
- Voice crossing and overlap
- Spacing (no more than an octave between upper adjacent voices)
- Range limits and leap size (leaps over a 6th are costly; leaps should recover by step)
- Motion balance (prefer contrary and oblique motion)
- Dissonance treatment: passing tones, neighbor tones, suspensions with preparation and resolution
- Tendency tones (leading tone resolves up, chordal 7th resolves down)

**Solver.** A beam search across the harmonic slots of each phrase, keeping the best few partial solutions. It is deterministic for a given seed; a "variety" control adds seeded noise to costs so equally good answers can be explored (locked by default; unlocked, each pass explores a new answer). Species presets (first to fifth species) set the rhythm ratio and the dissonance rules.

**Explaining the result.** The rule-violation overlay marks every broken or costly rule on the piano roll and staff view with the rule's name, so the tool teaches as well as generates. Hovering a note shows why the solver chose it over the next-best option.

**Free voices.** Not every part must be solved. A lead from a random walk can join the group as a fixed line, and the other voices are then solved around it.

## Composition structure

A project is one graph organized into a harmonic context, a set of parts, and an arrangement of sections along the timeline.

**Parts.** A part is a group that ends in an instrument or MIDI output. New songs start from a template with four parts, each a group on the main canvas, fed through the Harmonic context by a key (a Scale node) and a Progression in that key:

| Part | Inputs | Chain inside the group | Output |
| --- | --- | --- | --- |
| Drums | none | Pattern grid per drum (kick, snare, hats) → Drum hit → Merge | Drum synth |
| Bass | Harmonic context | Euclidean 5 of 8 → Chord root (octave 2) | Mono synth |
| Pads | Harmonic context | Voice (4 notes, G3–G5) → Voice lead → Play chords | Poly synth → Chorus |
| Lead | Harmonic context | Euclidean → Arpeggiator → Select, driven by a Section control (plays in A and B) | Poly synth → Delay |

The parts meet in a Mixer whose Send output feeds a shared, fully wet Reverb; a second Mixer brings the main mix and the reverb return together into a Limiter → Audio out. Each group exposes its key settings (◆) on its face, such as the drum patterns and the bass's notes per bar.

**Arrangement.** The timeline is a list of named sections (Intro 8 bars, A 16, B 16, A 16, Outro 8). Each section can set its own tempo and override any node parameter, which covers key and progression through the key's Scale node and the Progression; the meter is one for the whole song in v1. An "Edit section only" toggle sends parameter edits to the selected section, and nodes with settings changed for the selected section are outlined, with a badge counting them (a group's counts those inside). Select nodes (notes, rhythm, chords, scale) pass on one of their inputs by number; a Section control, which gives each named section a value, drives that number to pick different inputs per section, for example a busier drum pattern in B. It can glide from the previous section's value over some bars, so a mixer level driven by it fades a part in or out as the section changes; how the section was reached is part of the evaluation's context, so this too is a pure function of time. Each distinct set of overrides compiles to its own graph, and every section is evaluated in its own time from bar 1. Under the sections, each part has a lane with an overview of its notes, which expands into a piano roll or staff; the timeline zooms and scrolls.

**States.** An arrangement can instead be a set of states for a game to move between: a section plays, over and over, until another is requested by name. Sections sharing a name are one state, so a state can be a chain of sections. Each section says where it goes after a pass (repeat, or on to another), when it takes over once requested (on the next bar, on the next 2, 4 or 8 bars counted from the start of the section playing, or when that section ends), and optionally a section to play once on the way in. These are settings of the project rather than of the request, so the game only names what it wants and the music decides how to get there. Changes always fall on bar lines, which phrases and the game parameters' timing rely on; game parameters cover anything faster. Notes still sounding at a change are released there, and a new tempo is reached over the first bar. Exports play each section once, in order.

**Variation over repeats.** A Section control's entries can name a particular repeat (A#2 is the second A), unlocked random nodes play new material in every section and repeat, and a section can override a seed or a lock, so a second A section can differ (a new seed, an added voice) without copying the graph.

**Groups.** Any selection can be collapsed into a group (Ctrl+G); wires crossing its edge become its ports, and settings inside can be exposed (◆) to show on the group node. Groups nest, can be saved to a library shared between projects, and are flattened when the engine reads the project, so inner nodes are addressed by path (drums/kick). Nodes can be copied and pasted (with the wires between them) between graphs, groups and windows.

## Output: audio and MIDI

Every part ends in an output node, and each part chooses independently between the internal engine and an external destination, so a project can mix built-in drums with an external bass synth.

**Internal audio engine**

- Poly synth: 16 voices, two detuned oscillators (saw, square, triangle, sine) into a resonant low-pass filter with its own envelope, and an amp envelope.
- Mono synth with glide and legato, for bass and lead.
- String synth: 16 plucked-string voices (extended Karplus-Strong), tuned exactly through a fractional-delay allpass. Hardness and pick position shape the pluck, Decay sets a per-note T60, Damping how fast it darkens, Mute how quickly a note-off stops it; an optional attack bend and a resonant body (small, medium or large).
- Mallet synth: 16 struck-bar voices (modal synthesis), each a few resonators at the modes of a wooden or metal bar (1 : 4 : 10, marimba- and vibraphone-like), an untuned bar (glockenspiel-like) or a tine (kalimba-like). The mallet is a short pulse, so a harder mallet excites the upper modes more; Decay, Mute and a shared tremolo as on a vibraphone.
- Wind synth: one breath-driven voice (flute, shakuhachi, pan pipes, ocarina). The tone is a few harmonics built from one rotating phasor (all of them for an open bore, odd only for a closed one), brighter as the breath and velocity rise. The breath is noise gated once per period of the tone (as the jet pulses in a real flute, so the ear fuses it with the note) and run through the bore: a feedback delay of one period (half a period with inverted feedback for a closed bore), so it gathers at each harmonic. Noise width sets the feedback (0.98 for narrow peaks down to 0.5), with a measured correction that keeps the breath's level constant. The tone speaks as the square of the breath envelope and the noise linearly, so soft attacks start as air. A tongued attack overblows for about 30 ms (the upper harmonics first, and a puff through the bore); tonguing a sounding note dips the air for 25 ms. With Legato, overlapping notes slide in log frequency with no new attack. Breath vibrato (mostly level) fades in after the attack, and Wander adds slow random drift in pitch and level.
- Tuned drum: 16 drum heads tuned to the notes (modal synthesis), each eight resonators at the modes of a circular membrane. The strike position sets each mode's level from its Bessel-function shape across the head (the centre sounds only the round modes; overall loudness is normalized), and Harmonic moves the modes from an ideal membrane's spacing (1 : 1.59 : 2.14 : 2.30…, the lowest mode the pitch: taiko, toms) to a kettledrum's, where the (1,1) mode is the pitch with overtones near 1.5, 2 and 2.5 and the round modes die fast. Hard hits start sharp by up to Pitch drop, settling twice as fast as the head decays (pitch follows the stretch, which goes as amplitude squared). A short noise burst is the skin slap. A note at the pitch of a head still ringing strikes it again rather than taking a new voice.
- The pitched instruments (poly, mono, string, mallet and wind synths, and the tuned drum) follow each note's pitch expression, retuning every 16 samples while it moves: the string synth changes its loop delay, the mallet synth its resonators. The drum kit ignores it.
- Drum synth: synthesized kick, snare, clap, hats, toms, cymbals, rim, cowbell and shaker on General MIDI keys; no samples required.
- Effects as nodes: filter (low, high or band-pass), drive, chorus, tempo-synced delay (ping-pong), reverb (fully wet at Mix 100%), a three-band EQ (low shelf, peak, high shelf), a soft-knee compressor and a brickwall limiter that looks 5 ms ahead.
- Levels, pans, sends and effect mixes glide to a new value (a 5 ms time constant) while something sounds, so automation, which is read every sixteenth, doesn't click. In silence they change at once, so the next note keeps its attack.
- Mixer: eight inputs, each with level, pan and a post-fader send. Its Send output is a second audio output carrying the sends, for one shared effect; the rack addresses a module's outputs by index, so any sound node could have several. Several Audio out nodes are added together.
- Every recursive state (filters, delay lines, reverb, envelopes) flushes values below 1e-20 to zero, so tails end in exact silence instead of running on denormal numbers, which made a fading rack about 30 times as expensive as a silent one. A drum kit that has gone silent skips rendering until its next hit. The `render` example reports the CPU load of a patch (`--profile` per sound node) and the synth `bench` example the rack's worst case.
- Mastering stops at the limiter: loudness normalization and ducking under dialogue or effects belong to whatever plays the music (a game's own mixer).
- A preview instrument for auditioning, always present.

**MIDI out**

- Per-part port, channel and program change; one Notes stream can split by voice to several channels (one per counterpoint voice).
- Pitch expression (from Pitch shape) is sent as pitch bend every 10 ms while it moves, over the port's bend range (default ±2 semitones), recentred before a flat note and on Stop. Bend acts on a whole channel, so only one bent note at a time per channel plays as written. MIDI file export writes the same bends.
- MIDI CC out turns a Control stream into control changes, pitch bend or channel pressure on a port and channel, read every sixteenth and sent only when the value changes.
- MIDI clock out (24 PPQN) with start and stop, to one port.
- Clock in: follow the tempo, start, continue and stop of incoming MIDI clock from one input. The tempo map is re-anchored on every beat, so playback stays in phase, not just in tempo; section tempos are ignored while following.
- Ports are known by name. On Linux the port's ALSA address is left out of the name, because it changes from one boot to the next, and the Midi Through loopback is only the default output when there is no other port, and isn't among "All inputs".
- Per-port latency offset in milliseconds, so external synths line up with the internal engine. It belongs to the computer's setup rather than the song, so it is kept with the app, not in project files.

**MIDI in**

One input (or every input) is played into the project, in three ways:

- **Capture into settings.** Settings with a 🎹 button are set by playing them: a Chord's symbol (and octave) from a chord held and released; a Progression's chords, one more per chord played until the button is clicked again; a Scale (Custom, rooted on the first note) or the degrees of a Degree sequencer or Markov node from notes played in turn, taken after a two-second pause. Degrees are counted in the scale reaching the node, as the previews show it. A capture is an ordinary edit: saved, undoable, and in the focused section when editing one, so previews and exports stay reproducible. Capture works stopped or playing.
- **Recorded notes.** The Recorded notes node loops notes stored in the project. Its ⏺ button records one pass of its loop from the MIDI input, starting where the loop next starts (in section time) while playing; notes still held end with the pass. The node quantizes and transposes as it plays, so recording stays non-destructive. Its output feeds anything, including Markov training or a cantus firmus.
- **Live nodes, in Perform mode.** MIDI in outputs the notes being played and a Chord of the keys held (or, with Latch, the last chord played); MIDI CC in outputs a controller's value as a Control, so a knob drives any pinned setting through the usual automation path rather than editing the document (each edit recompiles every section's graph, too heavy for a stream of controller messages). In Compose mode they play nothing and say so, and exports and the song overview never include them.

Live notes reach the graph late, because the scheduler works ahead of the playhead: a note can only enter a window that hasn't been evaluated. Perform mode therefore schedules with a short lookahead, set in the MIDI menu (5–150 ms, default 20, kept on this computer like latency), and a 1/32-beat slice instead of a sixteenth. Each note is placed a constant delay after it was played (the lookahead plus one slice: about 36 ms at 120 bpm), so timing doesn't jitter; MIDI in can instead quantize to the next grid step. The cost is about eight times as many evaluations, and nodes that read a wider window (counterpoint, Markov, note delay) re-evaluate it every slice, so a heavy patch may need a longer lookahead. Compose mode keeps the long lookahead.

A note's length isn't known when its key goes down, so notes from held keys carry a tag (`Note::held`) that transforms copy. Outputs queue no note-off for tagged notes; the engine ends them when the key is released, with the same delay. Notes released before their window is evaluated get their real length instead. Settings that rewrite lengths (gate, legato) don't shorten held notes. Stop releases everything.

Clock in and MIDI in can share a port: each input is opened once and its messages routed by kind.

**Export.** Standard MIDI file (one track per part, named after its group, with the tempo changes), and WAV render of the internal engine (offline, faster than real time). Exports use the current random salt, so they match what was heard. MIDI CC out streams and live MIDI input are not written to the file. Notation export (MusicXML) is out of scope; MIDI files cover handoff to notation software.

**Headless inspection.** The `componium-cli` command line checks a patch file without the editor, so work can be verified by reading rather than listening (by an agent, or in a script): `check` lists issues, settings the engine ignores (unknown names, values it can't use), parts that never play, outputs nothing uses and instruments whose sound never reaches an Audio out; `describe` prints the sections, the harmony by 4-bar block and each part's notes as playback evaluates them (counts per bar, ranges, a text piano roll), with the rules broken in every Counterpoint phrase, for the whole song or one section; `probe` prints the value on one output for a 4-bar block, as the editor's wire probe does; `render` writes the WAV and measures the mix and each instrument soloed through the rest of the patch (peak, 4x-oversampled true peak, RMS, gated integrated loudness per ITU-R BS.1770, crest, stereo width, spectral centroid) with their levels by octave band, averaged over the bars each plays in, and every bar's level; `--spectrum` adds every bar's octave bands. The measurements live in `componium_synth::analysis`, the reports in `componium::inspect`.

**MCP server.** `componium-cli mcp` (crates/cli/src/mcp.rs) serves the patch commands as tools to AI agents, as JSON-RPC lines on standard input and output. It keeps no state: every tool names its patch file, or leaves it out for the patch open in the app, so nothing is loaded or saved, and an edit is made at once or refused whole. It serves both generations of the protocol, with the `initialize` handshake (2025-11-25 and before) and without (2026-07-28). Tool calls run one at a time beside the thread that reads messages, so a call can be cancelled: it still runs to its end, but isn't answered. Each tool's JSON Schema is also what its arguments are checked against.

**Agents and the open patch.** The app gives access only while *Let AI agents edit this patch* is on. It then listens on a loopback TCP port and writes the port and a random token to `agent.json` in its data folder, readable by the user only (crates/engine/src/link.rs). The protocol is lines of JSON after the token, and not HTTP, because any web page can send requests to a local port. The server takes the document from the app, with the salt and game parameters being played, and checks, renders and edits it in its own process, so the live engine never waits for an agent. The UI owns the document, so an edited one goes back through it (app/src/agent.rs passes requests to the webview as events), naming the revision it was made from. If the user has changed something since, the UI refuses it and the server applies the operations again to the new document. The UI waits for a drag or typing to end before replacing the document, and makes each edit one undo step. Playback commands go straight to the engine, and the UI follows by polling as usual; a game parameter is set through the UI, since the document keeps its value.

**Edit operations.** `componium::edit::apply` changes a project document with a list of operations, for agents and scripts (`componium-cli edit`): add and remove nodes, wire and unwire, set or clear settings for the song or one section, group and ungroup, and edit sections and the song's own settings. A list is applied whole or not at all, and strictly: an unknown name, a value out of range or a wire between the wrong types is refused with its reason, where the engine would play on without it. Follow-on changes match the editor's (removing a node removes its wires and overrides, automating a setting pins it), except that a wire may cross group edges, making the ports it needs. New nodes are placed right of what feeds them, or left of what they feed, in the nearest free space; nothing already placed moves. The same operations give the same file, seeds included.

**Node catalog.** `NODES.md` and `NODES.json` describe every node kind (ports, settings, ranges, defaults) for whoever writes patches without the editor. `componium-cli nodes` generates them from the node specs, and a test fails while they are out of date.

**After v1**

- Sampler: WAV files and SoundFont (SF2) instruments for realistic timbres.
- MPE for per-note expression.
- Playing live input through instruments while the transport is stopped, overdubbing recordings, and pitch bend in.
- CV/Gate out: for modular rigs, pitch, gate and control streams sent as DC voltages through a DC-coupled audio interface, with per-output 1V/oct calibration.

## UI and interaction

The window has a top bar, the node canvas in the center, the inspector on the right, and the arrangement timeline along the bottom, under a row of sliders when the project has game parameters. Buttons for the project's states sit beside the sliders. The top bar holds the File menu (new, examples, open, save, export), undo and redo, the transport (Play, BPM, the project's randomness lock and reroll, the position and section), the Compose / Perform switch, and the MIDI menu (clock in and out, MIDI in, live lookahead, latency, refresh ports).

**Compose and Perform modes.** Composing a fixed piece and live performance are both core uses, so a mode switch changes what the UI emphasizes. Compose puts the arrangement timeline forward and plays the song. Perform hides the timeline for a row of section cues, loops the playing section, cues the next one at the bar line (ending the notes that would ring on over it, and with new random material on every visit), enlarges the game parameters' sliders, exposed settings and seed locks as performance controls, holds graph edits until the next bar line, and plays the live MIDI input nodes with the short live lookahead. Both modes edit the same graph.

- **Typed, colored ports.** Each type has a color and shape (theory types round, material square, signal triangular). Dragging a wire highlights only compatible ports; dropping it on empty canvas offers the nodes that accept it.
- **Inspector and previews.** A Scale node's preview is a keyboard (the tonic darker), a Progression's a keyboard with a strip of its chords, a rhythm's a step grid, notes a small piano roll or staff, a control a curve. Previews light up in time with playback and can be pinned to the node.
- **Audition anything.** Clicking a preview's ▶ or a theory output's name plays it once (a scale as a run, a chord as a block, a rhythm as clicks) through the preview instrument, without wiring it to an output.
- **Live editing.** Changes take effect at the next evaluation window, with no stop or recompile; in Perform mode they wait for the bar line.
- **Probe.** Hovering any wire shows its current value, drawn like a preview, with its text.
- **Theory views** are Analysis nodes (Circle of fifths, Tonnetz, Interval matrix) that follow the current harmony.
- **Add menu.** Double-click the canvas or press Tab. Categories on the left (Recent first: the last eight kinds added, kept between sessions), the chosen category's nodes on the right with a one-line summary each, and the highlighted node's full help and ports below. Typing searches every node, ranking title matches over summary, category and help matches. Opened from a dropped wire, it lists only nodes with a matching port.
- **Undo history** across graph and parameter edits; copy, cut and paste; per-node seed with lock and reroll.

Not yet: per-node presets, opening the node search by typing on the canvas, and an option to quantize edits to the bar in Compose mode.

## Architecture and tech stack

Decision: a Tauri desktop app, with a Rust engine and a web-technology UI, because it gives low-latency audio, reliable MIDI on every OS and a fast way to build the node editor. A Rust engine also keeps a path open to microcontroller targets (see Future: hardware sequencer).

**Threads.** The UI (a web view) edits the graph model and sends changes to the engine as JSON commands. A scheduler thread polls the engine every millisecond: it compiles graphs when they change, fills the lookahead window, and sends timestamped MIDI. The audio thread renders the internal instruments from a message queue and never waits, allocates or frees memory: the sending side builds a changed rack's instruments and effects, the audio thread swaps them in (keeping the ones that carry on), and what they replace goes back over a second queue to be freed. Everything in the queue carries the time it takes effect (notes, setting changes, and the rack and tempo of a new section or a quantized edit), since the scheduler works ahead. If the scheduler stalls for longer than its lookahead, playback carries on where it would have been: notes already over are dropped rather than played in a burst, and long ones still sounding start late. Long counterpoint searches run on background threads.

**Embedding.** `componium::runtime` plays a project inside another program, such as a game, in two halves. The `Player` stays with the game: it wraps the engine, schedules 250 ms ahead when updated each frame, and builds and frees instruments. The `Renderer` goes to the audio callback of whatever audio library the game uses, and applies the master volume and fades. Time is the number of frames rendered, shared through an atomic, so there is no second clock to drift from the sound card, and the music pauses when rendering does. Loading fails when a project can't play properly (not a project, another format version, an unknown node type, no Audio out); smaller problems are listed. There is no thread of its own: the game updates from its frame loop, or from a thread if the project has Counterpoint nodes. `Player::set_param` sets the project's game parameters, and `Player::request_state` asks for one of its states. The desktop app doesn't use it, because MIDI needs the system clock.

**Theory core as a library.** Pitch, Interval, Scale, Chord, Rhythm and the voice-leading solver live in a pure library with no audio or UI dependencies (`componium-theory`), so they can be unit-tested against known examples (e.g. textbook species exercises). The synth (`componium-synth`) and the graph engine are separate crates. The engine has the plain name, `componium`: it is the one other programs embed, and it re-exports the theory and synth crates whose types its API uses.

**Project files.** JSON with a schema version: nodes (ID, type, parameters, position, groups with their inner graphs and exposed settings), wires, sections with their tempos and overrides, tempo, the project's randomness lock and seed, and the clock out, clock in and MIDI in ports. A project stands alone: groups added from the library are copied into it. The editor upgrades files from older versions; the engine by itself (the command line, or another program) reads only the current version and says so otherwise. Positions are optional, for patches written outside the editor: on opening, nodes without one go beside what they are wired to, and a graph (or a group's inside) without any is laid out as a whole, in rows that flow from left to right and meet at the mixer (`componium::edit::lay_out`). *Tidy up* lays out the open patch or group the same way, as one undo step. A file has one line for each node, wire and section, so it is easy to read and its diffs show what changed. Saving a file stores the graph, not the rendered notes, so a project stays small and editable; the current project is also autosaved between sessions.

## Example patches

These patches double as acceptance tests: v1 is done when each can be built in under five minutes. All are built in under File › Examples.

1. **Modal explorer.** Scale (D Dorian) → Mode rotate (degree 1–7) → Degree sequencer (up and down two octaves) → Poly synth, with a Circle of fifths node. Turning the degree walks through all seven modes of the same pitch set.
2. **Progression to pads.** Scale (C major) → Progression (I–vi–IV–V) → Voice (4 notes, C3–C5) → Voice lead → Poly synth. Toggling Voice lead off shows the jumpier, unled voicings.
3. **Bass and lead from one harmony (Full band).** One progression feeds pads, a bassline from Chord root on a Euclidean rhythm, an arpeggiated lead and drums, all on the built-in synths. *Full band (MIDI)* sends the same parts to MIDI ports. *Plucked strings* plays two String synths in D Hirajoshi: a picked random-walk melody over a soft harp-like figure. *Mallets* plays vibraphone chords over a marimba arpeggio. *Tuned drums* plays three Tuned drums on the chord roots (deep, mid and a tight high drum) under a Wind synth. *Bends* shows Pitch shape: a koto-like String synth pressing and releasing notes over a shakuhachi-like Wind synth that scoops into notes and slides between them. *Game loop* is six gentle parts on the Harmonic context (pad, bass, two String synths, marimba, light percussion) through a shared reverb and a limiter, with two game parameters (Energy and Weather): background music for a game, and the CPU benchmark (about 1% of one core at 48 kHz). *Seasons* arranges the same parts as states: a two-section Spring, Summer, Autumn, and Winter by way of a short snowfall, with the marimba and drums faded out by a Section control.
4. **First-species counterpoint.** A cantus firmus typed into a Degree sequencer + Counterpoint node (bass fixed, soprano free, 1st species) → Split voices → two synths, with the violation overlay in the Piano roll. *Chorale* writes four voices over a progression.
5. **Full song.** Template parts (drums, bass, pads, lead) with an arrangement of Intro 8 / A 16 / B 16 / A 16 / Outro 8; B transposes up a 4th and switches to a denser drum pattern. Export to MIDI file and WAV.

## Future: hardware sequencer

After v1, a patch should be able to "compile" to a microcontroller, turning the app into a programming tool for a hardware MIDI sequencer. Nothing for this ships in v1, but four v1 engine choices keep the path open at little cost.

- **Portable core.** The theory core and event evaluation are written as no\_std-compatible Rust: no threads, files or OS calls inside them. Audio, MIDI drivers and UI stay outside.
- **Graph IR.** The editor's graph is lowered to a flat, typed intermediate representation (nodes in evaluation order, wires as fixed slots). The desktop engine runs this IR, so the hardware path reuses it instead of re-implementing the graph.
- **Bounded memory.** Each evaluation node declares its maximum sizes (voices, notes per window, pattern steps), so it can run without heap allocation.
- **Integer time and pitch.** Ticks and tuning steps are integers; floating point appears only in audio rendering and display.

**What compiles.** Theory, rhythm, melody, note-operation and structure nodes, MIDI out and (later) CV/Gate out. Internal instruments, effects and analysis views do not. The counterpoint solver is likely too heavy for small chips; its output can be frozen into a fixed sequence first.

| Approach | How it works | Trade-off |
| --- | --- | --- |
| Interpreter firmware | One generic firmware runs the IR; patches upload as data over USB or MIDI SysEx | No toolchain for the user and no reflashing per patch; slower, and limited to nodes the firmware includes |
| Code generation | The IR becomes Rust source, compiled into a dedicated binary | Fastest and smallest; needs a compiler toolchain and a flash per patch |

The interpreter is the likely first step. Candidate chips include the RP2040/RP2350 and STM32 families, with USB MIDI and DIN MIDI out.

- [ ] Should the app also lay out hardware controls, mapping exposed patch parameters to the device's knobs, buttons and display?

## Roadmap

Build in six phases, each ending with something playable.

1. **Theory core.** Pitch, Interval, Scale, Chord, Rhythm and Progression types with unit tests; a command-line demo that prints and plays a progression over MIDI. Done.
2. **Graph and playback.** Node editor, typed wires, scheduler with lookahead, MIDI out and clock; patches 1–2 work against an external synth. Done.
3. **Internal sound.** Poly, mono and drum synths, mixer and effects; patch 3 works standalone. Done.
4. **Counterpoint.** Counterpoint node (all five species, rule groups, beam-search solver with local improvement), Split voices, Piano roll and the violation overlay; patch 4. Done.
5. **Composition.** Parts template, arrangement timeline, section overrides and tempos, Section switch nodes, groups with a library, Compose/Perform modes with section cueing, undo, staff view, MIDI/WAV export; patch 5. Done.
6. **Interaction and vocabulary.** Inspector with pinning, previews that follow playback, auditioning, the wire probe, Control automation, seed lock and reroll, the Harmonic context, analysis nodes, timeline lanes and zoom, copy and paste; the remaining theory, voicing, rhythm, note and melody nodes in the catalog; MIDI CC out, clock in and latency offsets. Done.

**After v1:** sampler, MPE, project tuning (EDO), per-node presets, CV/Gate output, then the hardware sequencer target (interpreter firmware first).
