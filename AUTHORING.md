# Writing patches

Recipes for writing a `.componium` patch as a file, by hand or with an AI agent. What each node
does, with its ports and settings, is in [NODES.md](NODES.md); the editor is covered in the
[README](README.md). The examples in `app/ui/patches/` are patches to read and borrow from.

## Work in a loop

You can't see the canvas or hear the sound from a file, so check each step by reading:

```
componium-cli check patch.componium                   # what is wrong; fix this first
componium-cli describe patch.componium --section B    # what each part plays, and the harmony
componium-cli probe patch.componium mel.notes --bar 9 # the value on one wire
componium-cli render patch.componium out.wav          # levels: the mix, each part, each band and bar
```

(`cargo run --release -p componium-cli --` in place of `componium-cli` runs it from here.)
An agent connected to `componium-cli mcp` has the same commands as tools (`check_patch`,
`describe_patch`, `probe`, `render`, `edit_patch`), with the options as arguments: `--section B` is
`"section": "B"`. Without `patch`, they work on the patch open in the app, where the user hears
each edit, and `play`, `stop` and `set_game_param` control playback.

Unlocked random nodes play differently for each `--salt`, so try a few before judging a patch.
Numbers can show that a part is silent, clashes or is too loud, but not that it sounds good:
ask someone to listen.

## A whole patch

A key, a melody over it and a bass, ready to play:

```json
{
  "version": 2,
  "bpm": 80,
  "nodes": [
    {"id": "key", "type": "scale", "params": {"root": "D", "scale": "Dorian"}},
    {"id": "prog", "type": "progression", "params": {"chords": "i7 IV7", "bars": 2}},
    {"id": "ctx", "type": "context", "params": {}},

    {"id": "mel_r", "type": "pattern", "params": {"pattern": "X..x..x. ..x...x.", "step": "1/8"}},
    {"id": "mel_n", "type": "random_walk", "params": {"octave": 5, "range": 1, "phrase": 4}},
    {"id": "mel", "type": "string_synth", "params": {"level": -8}},

    {"id": "bass_r", "type": "euclid", "params": {"hits": 3, "steps": 8, "step": "1/8"}},
    {"id": "bass_n", "type": "chord_root", "params": {"octave": 2}},
    {"id": "bass", "type": "mono_synth", "params": {"level": -10}},

    {"id": "mix", "type": "mixer", "params": {"pan_a": 15, "send_a": -10, "send_b": -24}},
    {"id": "verb", "type": "fx_reverb", "params": {"mix": 100}},
    {"id": "master", "type": "mixer", "params": {}},
    {"id": "lim", "type": "fx_limiter", "params": {}},
    {"id": "out", "type": "audio_out", "params": {}}
  ],
  "wires": [
    {"from": {"node": "key", "port": "scale"}, "to": {"node": "prog", "port": "key"}},
    {"from": {"node": "key", "port": "scale"}, "to": {"node": "ctx", "port": "key"}},
    {"from": {"node": "prog", "port": "chords"}, "to": {"node": "ctx", "port": "chords"}},
    {"from": {"node": "mel_r", "port": "rhythm"}, "to": {"node": "mel_n", "port": "rhythm"}},
    {"from": {"node": "mel_n", "port": "notes"}, "to": {"node": "mel", "port": "notes"}},
    {"from": {"node": "bass_r", "port": "rhythm"}, "to": {"node": "bass_n", "port": "rhythm"}},
    {"from": {"node": "bass_n", "port": "notes"}, "to": {"node": "bass", "port": "notes"}},
    {"from": {"node": "mel", "port": "audio"}, "to": {"node": "mix", "port": "a"}},
    {"from": {"node": "bass", "port": "audio"}, "to": {"node": "mix", "port": "b"}},
    {"from": {"node": "mix", "port": "audio"}, "to": {"node": "master", "port": "a"}},
    {"from": {"node": "mix", "port": "send"}, "to": {"node": "verb", "port": "audio"}},
    {"from": {"node": "verb", "port": "audio"}, "to": {"node": "master", "port": "b"}},
    {"from": {"node": "master", "port": "audio"}, "to": {"node": "lim", "port": "audio"}},
    {"from": {"node": "lim", "port": "audio"}, "to": {"node": "out", "port": "audio"}}
  ]
}
```

Nodes need no positions: the app lays them out when it opens the patch, from left to right with a
row for each part. A node can have an `x` and a `y` (the top left corner, in pixels) to choose its
place, and one that has them never moves; the ones without go beside what they are wired to.

## Changing a patch

`componium-cli edit patch.componium ops.json` changes a file with a list of operations (`-` reads
them from standard input), then prints the problems left in it. All of them are done or none, and
a wrong name, value or port type is refused with the reason. This takes the pan off the melody
above, humanizes it, and adds a quieter ending:

```json
[
  {"op": "add_node", "id": "mel_h", "type": "humanize", "params": {"timing": 12}},
  {"op": "wire", "from": "mel_n.notes", "to": "mel_h.notes"},
  {"op": "wire", "from": "mel_h.notes", "to": "mel.notes"},
  {"op": "set", "node": "mix", "params": {"pan_a": null}},
  {"op": "add_section", "name": "A", "bars": 16},
  {"op": "add_section", "name": "End", "bars": 4},
  {"op": "set", "node": "mel", "section": "End", "params": {"level": -14}}
]
```

- `wire` replaces the wire already into that input. Wiring into `param.<setting>` automates it.
- Leave out `x` and `y`: a new node goes beside what it is wired to, in free space.
- A node in a group is `drums/k`. A wire into or out of a group makes the ports it needs.
- When a section's name comes twice, `A` is the first and `A#2` the second, as in `describe`.
- `null` puts a setting back to its default, or with `section`, to what the song has.

`componium-cli help` lists every operation and its fields.

## A part: rhythm → notes → instrument

- **Rhythm.** `pattern` for something exact, `euclid` for an even spread. Thin either out with
  `probability`, which keeps accents (`X`) unless told not to.
- **Notes.** What to use depends on what the part should follow:
  - the chords: `chord_root` (bass), `arp`, or `voice` → `voice_lead` → `play_chords` (pads);
  - the scale: `random_walk`, `sequencer`, `contour` or `markov`;
  - neither: `drum`, one node for each sound, joined with `merge` into a `drum_synth`.
- **Touches**, between notes and instrument: `humanize`, `legato`, `pitch_shape`, `velocity`.
- **Instrument**, then effects, then the mixer.

For drums tuned to the key, play a `tuned_drum` from `chord_root` (*Tuned drums*) or, in a patch
without chords, from a `sequencer` with the degrees `1`.

Notes last as long as their rhythm's step times *Gate*, so a sixteenth pattern makes short ones.
For a plucked string to ring, set `mute` to 0; for a long line, add `legato`; for a bend to be
heard, make the note longer than *At* plus *Time*.

## Harmony

Give a patch one `context` node, fed by a `scale` and usually a `progression`. Every scale and
chord input left unwired then follows it, inside groups too, so parts need no harmony wires.
Changing the key in one place moves everything.

- Roman numerals need a seven-note key. In a pentatonic (*Yo*, *In*, *Hirajoshi*…), set
  `notation` to `Degrees`, or leave chords out and use only nodes that follow the scale.
- Without chords, `chord_root`, `arp` and `voice` have nothing to play.
- `describe` prints the key and the chords of every 4 bars: check them against what the parts play.

## Sections

`arrangement.sections` plays the same graph with different settings:

```
"arrangement": {"sections": [
  {"id": "a", "name": "A", "bars": 8, "bpm": null, "overrides": {}},
  {"id": "b", "name": "B", "bars": 8, "bpm": null, "overrides": {
    "key": {"root": "G"}, "mel_r": {"pattern": "x...x..."}, "drums/k": {"pattern": "X..."}}}
]}
```

- Overrides name a node (`drums/k` is `k` in the group `drums`), then its settings.
- To silence a part in a section, override its pattern with rests, or its mixer level (−60 is
  silent). To choose by section among several inputs, drive a `select_*` node's `input` with a
  `section` node: the lead of *Full song* does.
- To fade a part, wire a `section` node with *Glide bars* to its mixer level: see *Seasons*.
- Every section starts from its own bar 1, so phrases and progressions restart there. Make
  sections a multiple of the progression's length, or it is cut short.
- For a game, `"mode": "states"` keeps a section playing until another is asked for: *Seasons*
  again. A `game_param` changes something within one: *Game loop*.

## Keeping it varied

- Leave random nodes unlocked. They play something new in every section and each time round.
- Use patterns of 2 to 4 bars, with rests. Bars where a part is silent do more than extra notes.
- Give one part a pattern whose length doesn't divide the bar (7 beats, say), so it lines up
  differently each time.
- Let a `probability` decide what plays, and accents mark the hits that always should.
- Give a `random_walk` a long *Phrase*: it starts from the root at every one.
- Repeat a section with a few overrides rather than unchanged.

## Levels

- `mixer` → `master` (a second `mixer`) → `fx_limiter` → `audio_out`, with one `fx_reverb` at
  *Mix* 100 between the first mixer's `send` and the master, as above. Give each part its own
  send level: less for bass and drums (−24 to −12 dB) than for melody and pads (−14 to −6).
- Set each instrument's level with its own `level`, leaving the mixer at 0 for sections and fades.
- Compare the parts by loudness (LUFS) in `render`. The leading part should be the loudest or
  close to it. In the examples, parts sit between about −20 and −33 LUFS, and mixes at −18 to −21
  with peaks under −1 dBFS.
- The octave band table in `render` shows which parts share a frequency range. Compare down a
  column, not along a row: levels normally fall towards the high bands. Where a part is well
  above the lead in the lead's strongest bands, it may cover it: lower it, move it an octave,
  filter it, or thin it out. Parts that play at different moments don't cover each other.
- `render --spectrum --solo node` shows every bar's bands, to check that a filter sweep or a
  buildup really opens up.
- Low parts measure louder than they seem on small speakers, and higher up the strings cut
  through; the balance is the first thing to have checked by ear.
- Keep bass and deep drums near the centre, and spread the rest: `pan` 15 to 30 either way.

## Common mistakes

- **Nothing plays**: a part follows chords that the patch doesn't have, or its sound never reaches
  `audio_out`. `check` reports both.
- **A setting has no effect**: its name or a choice's spelling is wrong (they are exact: `Dorian`,
  not `dorian`), so the default is used. Only `check` says so. Copy them from NODES.md.
- **A control does nothing**: it must go into the port `param.<setting>`, not the setting's name.
- **A part is missing from the mix**: two wires go into one input, which takes only one. Give
  each its own mixer input, and join notes with `merge` and rhythms with `combine`.
- **Chords jump about**: put a `voice_lead` after `voice`.
- **Everything starts together on bar 1**: start some patterns with a rest.
