# Nodes

Every node kind, with its ports and settings. This file is generated from the node specs, so
don't edit it: run `cargo run -p componium-cli -- nodes > NODES.md` (and `nodes --json >
NODES.json`, the same as data) after changing one. `componium-cli nodes <kind>` prints one node.

In a patch, a node is `{"id": "mel", "type": "<kind>", "x": 0, "y": 0, "params": {...}}`, where
`type` is the name in code beside each heading and settings left out have their defaults. A
wire is `{"from": {"node": "mel", "port": "notes"}, "to": {"node": "harp", "port": "notes"}}`.

- **Wires** join ports of the same type. A chord output also feeds a scale input. The types are scale, chord, rhythm, notes, audio, control. An input takes one wire.
- **Automatable** settings can follow a control: wire it to the input `param.<setting>`,
  and list the setting in the node's `"pins": {"params": [...]}` to show it in the editor
  (which does so itself for one that is *pinned at first*, when it adds the node).
- **Unwired** scale and chord inputs read the patch's `context` node, if it has one
  (except on `select_*` nodes, and nodes that feed the `context` node).

**Theory**

- `scale`: A key: a root and a scale
- `chord`: A chord from a symbol such as Cmaj7
- `progression`: Chords over time
- `chord_degree`: The chord on a degree of the key
- `mode`: Starts a scale on another degree
- `transpose`: Moves chords by semitones or scale steps
- `transpose_key`: Moves a key by semitones
- `extend`: Stacks 7ths, 9ths and more on chords
- `substitute`: Tritone, relative or parallel swaps
- `borrow`: Chords from a parallel mode
- `secondary_dominant`: Adds the V7 of each target chord
- `scale_set`: The notes two scales share, join or differ in

**Voicing**

- `voice`: Picks chord notes within a range
- `voice_lead`: Smallest moves from chord to chord
- `drop`: Drop 2 and drop 3 voicings
- `invert`: Inversions of each chord
- `spread`: Spreads notes over octaves above the bass
- `close_open`: Close or open position

**Rhythm**

- `pattern`: A step pattern: x for a hit, . for a rest
- `euclid`: Hits spread evenly over the steps
- `polyrhythm`: Two even pulses, such as 3 against 4
- `combine`: Joins two rhythms: or, and, xor, not
- `rotate`: Shifts a rhythm later or earlier
- `subdivide`: Splits hits into quick repeats
- `swing`: Delays every second step
- `accent`: Accents from a pattern over the rhythm
- `probability`: Gives each hit a chance of playing

**Melody**

- `arp`: Plays each chord's tones in turn
- `sequencer`: Steps through a list of scale degrees
- `random_walk`: A melody wandering by small steps
- `markov`: Improvises in the style of a melody
- `contour`: A melody that follows a shape
- `motif`: Phrases backwards, inverted or stretched

**Parts**

- `play_chords`: Plays each chord's notes together
- `chord_root`: A bassline on each chord's root or fifth
- `drum`: One drum sound on every rhythm hit

**Notes**

- `octave`: Moves notes up or down by octaves
- `quantize`: Snaps notes to the scale or a chord
- `velocity`: Scales and shapes loudness
- `humanize`: Small random changes to timing and loudness
- `pitch_shape`: Bends and vibrato within notes
- `legato`: Holds each note until the next
- `note_delay`: Moves notes later, with echoes
- `note_filter`: Keeps notes in a pitch or velocity range
- `rhythm_gate`: Keeps, drops or adds notes on a rhythm
- `split_range`: Splits notes at a pitch, like a keyboard
- `repeat_bars`: Loops the first bars into a riff
- `merge`: Combines note streams into one
- `split_voices`: Separates notes by voice number

**Counterpoint**

- `counterpoint`: Up to four voices, by the rules
- `harmonizer`: Adds a third or sixth above, in the key

**Analysis**

- `piano_roll`: Shows the notes on a wire
- `circle_of_fifths`: The key and chords on the circle of fifths
- `tonnetz`: Chords as triangles on the Tonnetz grid
- `interval_matrix`: Every interval in the sounding chord

**Control**

- `lfo`: A repeating wave between two values
- `ramp`: A straight line from one value to another
- `steps`: A looping sequence of values
- `random`: A random value on each rhythm hit
- `section`: A value for each section of the song
- `game_param`: A value the game sets while the music plays

**Structure**

- `context`: The song's key and chords, for every part
- `select_notes`: Passes on one input, chosen by number
- `select_rhythm`: Passes on one input, chosen by number
- `select_chord`: Passes on one input, chosen by number
- `select_scale`: Passes on one input, chosen by number

**Input**

- `recorded`: Notes recorded from the MIDI input, looped
- `midi_in`: Notes played live on the MIDI input
- `midi_in_cc`: A knob or fader on the MIDI input

**Sound**

- `poly_synth`: Subtractive synth for pads, keys and plucks
- `mono_synth`: One-voice synth for bass and leads
- `string_synth`: Plucked string: koto, harp, guitar
- `mallet_synth`: Struck bar: marimba, vibraphone, kalimba
- `wind_synth`: Breathy flute, shakuhachi or pan pipes
- `tuned_drum`: Pitched drum: taiko, toms, timpani
- `drum_synth`: A synthesized General MIDI drum kit
- `mixer`: Mixes audio with levels, pans and a send

**Effects**

- `fx_filter`: Low-, high- or band-pass filter
- `fx_drive`: Saturation, from warmth to fuzz
- `fx_chorus`: Thickens and widens a sound
- `fx_delay`: Tempo-synced echo
- `fx_reverb`: Room-to-hall reverb
- `fx_eq`: Three-band EQ
- `fx_compressor`: Evens out the level
- `fx_limiter`: Keeps peaks under a ceiling

**Output**

- `audio_out`: Sends audio to the speakers
- `midi_out`: Sends notes to a MIDI port
- `midi_cc`: Sends a control as MIDI CC or pitch bend

## Theory

### Scale `scale`

A root and a named scale, or Custom to pick the notes yourself. The notes repeat in every octave.

- Outputs: `scale` (scale)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `root` | Root | `C`, `C#`, `Db`, `D`, `D#`, `Eb`, `E`, `F`, `F#`, `Gb`, `G`, `G#`, `Ab`, `A`, `A#`, `Bb`, `B` | `C` |  |
| `scale` | Scale | `Major`, `Minor`, `Harmonic minor`, `Melodic minor`, `Dorian`, `Phrygian`, `Lydian`, `Mixolydian`, `Locrian`, `Major pentatonic`, `Minor pentatonic`, `Blues`, `Phrygian dominant`, `Double harmonic`, `Hungarian minor`, `Ukrainian Dorian`, `Hirajoshi`, `In`, `Yo`, `Pelog`, `Whole tone`, `Octatonic (half-whole)`, `Octatonic (whole-half)`, `Chromatic`, `Custom` | `Major` |  |
| `notes` | Notes (only when `scale` is `Custom`) | note names | `C D E G A` |  |

### Chord `chord`

A chord from a symbol such as Cmaj7, F#m7b5 or G7/B.

- Outputs: `chord` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `symbol` | Symbol | text | `Cmaj7` |  |
| `octave` | Octave | 0 to 8, step 1 | 4 | yes |

### Progression `progression`

Chords over time, as Roman numerals in the key (ii7 V7 Imaj7), scale degrees (1 4 5, each chord built in thirds on that degree, as in Chord from degree) or chord symbols (Dm7 G7 Cmaj7). Numerals and degrees follow the Key input as it changes; numerals need a seven-note key, degrees work in any. '-' holds the previous chord one more step; '|' is ignored.

- Inputs: `key` (scale, optional)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `chords` | Chords | text | `I vi IV V` |  |
| `notation` | Notation | `Roman numerals`, `Degrees`, `Chord symbols` | `Roman numerals` |  |
| `size` | Size (only when `notation` is `Degrees`) | `Triad`, `7th`, `9th` | `Triad` |  |
| `bars` | Bars each | 0.25 to 8, step 0.25 | 1 | yes |
| `octave` | Octave | 1 to 7, step 1 | 4 | yes |

### Chord from degree `chord_degree`

The chord built in thirds on a degree of the key: degree 5 of C major is G (or G7).

- Inputs: `key` (scale)
- Outputs: `chord` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `degree` | Degree | 1 to 12, step 1 | 1 | yes |
| `size` | Size | `Triad`, `7th`, `9th` | `Triad` |  |
| `octave` | Octave | 1 to 7, step 1 | 4 | yes |

### Mode rotate `mode`

Starts the scale on another of its degrees: degree 2 of C major is D Dorian. 1 leaves it unchanged.

- Inputs: `scale` (scale)
- Outputs: `scale` (scale)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `degree` | Degree | 1 to 12, step 1 | 1 | yes |

### Transpose `transpose`

Moves every chord by a number of semitones, or by steps of the Key input, so C moves to Dm, then Em, in C major.

- Inputs: `chords` (chord), `key` (scale, optional)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `by` | By | `Semitones`, `Scale steps` | `Semitones` |  |
| `semitones` | Semitones (only when `by` is `Semitones`) | -24 to 24, step 1 | 0 | yes |
| `steps` | Steps (only when `by` is `Scale steps`) | -14 to 14, step 1 | 1 | yes |

### Transpose key `transpose_key`

Moves a scale or key by a number of semitones: C major up 5 is F major.

- Inputs: `scale` (scale)
- Outputs: `scale` (scale)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `semitones` | Semitones | -12 to 12, step 1 | 0 | yes |

### Extend `extend`

Adds the key's notes in thirds above each chord's root: C in C major becomes Cmaj7, Cmaj9… Chords whose root isn't in the key pass through.

- Inputs: `chords` (chord), `key` (scale)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `to` | Up to | `7th`, `9th`, `11th`, `13th` | `7th` |  |

### Substitute `substitute`

Swaps chords for related ones. Tritone: a dominant seventh for the one a tritone away (G7 → Db7). Relative: major ↔ relative minor (C → Am). Parallel: major ↔ minor on the same root (C → Cm). 'Only chords' picks which chords of a progression change ("2 4"); empty means all.

- Inputs: `chords` (chord)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `type` | Type | `Tritone`, `Relative`, `Parallel` | `Tritone` |  |
| `only` | Only chords | text | empty |  |

### Borrow `borrow`

Modal mixture: chords on the listed degrees of the key are rebuilt from a parallel mode on the same root, so IV, vi and vii° in C major become iv, ♭VI and ♭VII from C minor.

- Inputs: `chords` (chord), `key` (scale)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `from` | From | `Minor`, `Dorian`, `Phrygian`, `Lydian`, `Mixolydian`, `Locrian`, `Harmonic minor`, `Major` | `Minor` |  |
| `degrees` | Degrees | text | `4 6 7` |  |

### Secondary dominant `secondary_dominant`

Puts the dominant seventh of a chord (V7 of it) just before it, taking part of the previous chord's time: before G in C major, D7. Targets are the degrees of the key to lead into.

- Inputs: `chords` (chord), `key` (scale)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `targets` | Targets | text | `2 3 4 5 6` |  |
| `share` | Takes | `1/2`, `1/4`, `All` | `1/2` |  |

### Scale set `scale_set`

Combines the notes of two scales: the notes in both (∩), in either (∪), or in A but not B (−). The root is A's, or its next note if A's root is gone.

- Inputs: `a` (scale), `b` (scale)
- Outputs: `scale` (scale)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `op` | Notes in | `Both (∩)`, `Either (∪)`, `A not B (−)` | `Both (∩)` |  |

## Voicing

### Voice `voice`

Picks a number of notes from each chord inside a pitch range, root at the bottom where possible. Extra notes double chord tones higher up.

- Inputs: `chords` (chord)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `notes` | Notes | 1 to 8, step 1 | 4 | yes |
| `low` | Lowest | text | `C3` |  |
| `high` | Highest | text | `C5` |  |

### Voice lead `voice_lead`

Revoices each chord so every voice moves as little as possible from the previous chord, keeping the number of voices. Put a Voice node before it to set how many.

- Inputs: `chords` (chord)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `low` | Lowest | text | `C3` |  |
| `high` | Highest | text | `C5` |  |

### Drop voicing `drop`

Drop 2 moves the second-highest note down an octave; Drop 3 the third-highest.

- Inputs: `chords` (chord)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `type` | Type | `Drop 2`, `Drop 3` | `Drop 2` |  |

### Invert `invert`

Moves the lowest note up an octave per step (negative: the highest note down).

- Inputs: `chords` (chord)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `steps` | Steps | -4 to 4, step 1 | 1 | yes |

### Spread `spread`

Keeps the bass and spreads the other notes evenly over a number of octaves above it.

- Inputs: `chords` (chord)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `octaves` | Octaves | 1 to 4, step 0.5 | 2 | yes |

### Close / open `close_open`

Close packs every note into the octave above the bass. Open does the same, then lifts every other note an octave (C E G becomes C G E).

- Inputs: `chords` (chord)
- Outputs: `chords` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `position` | Position | `Close`, `Open` | `Close` |  |

## Rhythm

### Pattern `pattern`

A step pattern: x hit, X accent, o dropped hit (counts as a hit but doesn't play), . rest, \_ hold the previous hit. Spaces and | are ignored.

- Outputs: `rhythm` (rhythm)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `pattern` | Pattern | text | `x.x.x.xx` |  |
| `step` | Step | `1/1`, `1/2`, `1/4`, `1/8`, `1/16`, `1/32`, `1/8T`, `1/16T` | `1/16` |  |

### Euclidean `euclid`

Spreads a number of hits as evenly as possible over a number of steps. E(3,8) is the tresillo.

- Outputs: `rhythm` (rhythm)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `hits` | Hits | 0 to 32, step 1 | 5 | yes |
| `steps` | Steps | 1 to 32, step 1 | 8 | yes |
| `rotate` | Rotate | 0 to 31, step 1 | 0 | yes |
| `step` | Step | `1/1`, `1/2`, `1/4`, `1/8`, `1/16`, `1/32`, `1/8T`, `1/16T` | `1/16` |  |

### Polyrhythm `polyrhythm`

Two even pulses over the same span, such as 3 against 4: A's hits, B's hits, and both together (where they meet, the hit is accented).

- Outputs: `a` (rhythm), `b` (rhythm), `both` (rhythm)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `a` | A hits | 1 to 16, step 1 | 3 | yes |
| `b` | B hits | 1 to 16, step 1 | 4 | yes |
| `bars` | Over bars | 0.25 to 4, step 0.25 | 1 | yes |

### Combine `combine`

Combines two rhythms: Or (either hits), And (both), Xor (exactly one), A not B. Drop keeps A's hits where B hits as dropped hits: they don't play, but still count, so a Degree sequencer steps past them instead of waiting. Rhythms of different lengths repeat until they line up (3 steps against 4 make 12).

- Inputs: `a` (rhythm), `b` (rhythm)
- Outputs: `rhythm` (rhythm)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `op` | Operation | `Or`, `And`, `Xor`, `A not B`, `Drop` | `Or` |  |

### Rotate `rotate`

Shifts the rhythm later by a number of steps (negative: earlier); hits that fall off the end wrap around to the start.

- Inputs: `rhythm` (rhythm)
- Outputs: `rhythm` (rhythm)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `steps` | Steps | -16 to 16, step 1 | 1 | yes |
| `step` | Step | `1/1`, `1/2`, `1/4`, `1/8`, `1/16`, `1/32`, `1/8T`, `1/16T` | `1/16` |  |

### Subdivide `subdivide`

Splits every hit into quick repeats (ratchets) that fill its length.

- Inputs: `rhythm` (rhythm)
- Outputs: `rhythm` (rhythm)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `into` | Into | 1 to 8, step 1 | 2 | yes |

### Swing `swing`

Delays every second step. 50% is straight, 67% a triplet feel, 75% dotted.

- Inputs: `rhythm` (rhythm)
- Outputs: `rhythm` (rhythm)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `amount` | Amount % | 50 to 75, step 1 | 60 | yes |
| `step` | Grid | `1/1`, `1/2`, `1/4`, `1/8`, `1/16`, `1/32`, `1/8T`, `1/16T` | `1/16` |  |

### Accent `accent`

Sets loudness from an accent pattern laid over the rhythm, one character per step: x or X accents hits on that step, . leaves them soft. The pattern repeats within the rhythm.

- Inputs: `rhythm` (rhythm)
- Outputs: `rhythm` (rhythm)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `pattern` | Accents | text | `x...` |  |
| `step` | Step | `1/1`, `1/2`, `1/4`, `1/8`, `1/16`, `1/32`, `1/8T`, `1/16T` | `1/16` |  |
| `accent` | Accent vel | 1 to 127, step 1 | 127 | yes |
| `soft` | Other vel | 1 to 127, step 1 | 80 | yes |

### Probability `probability`

Gives every hit a chance of playing, so a pattern thins out and varies. Accents can be kept. With no rhythm, it thins out sixteenths.

- Inputs: `rhythm` (rhythm, optional)
- Outputs: `rhythm` (rhythm)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `chance` | Chance % | 0 to 100, step 1 | 70 | yes |
| `accents` | Keep accents | `true`, `false` | `true` |  |
| `lock` | Lock | `true`, `false` | `false` |  |
| `seed` | Seed | 0 to 9999, step 1 | 1 |  |

## Melody

### Arpeggiator `arp`

Plays each chord's tones one per rhythm hit, from its root in the chosen octave and up through Octaves. The pattern restarts whenever the chord changes. To run up and down a scale, use the Degree sequencer.

- Inputs: `chords` (chord), `rhythm` (rhythm, optional)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `pattern` | Pattern | `Up`, `Down`, `Up-down`, `Random` | `Up` |  |
| `octave` | Octave | 0 to 8, step 1 | 4 | yes |
| `range` | Octaves | 1 to 4, step 1 | 1 | yes |
| `gate` | Gate % | 5 to 200, step 5 | 90 | yes |
| `velocity` | Velocity % | 0 to 150, step 5 | 100 | yes |
| `lock` | Lock | `true`, `false` | `false` |  |
| `seed` | Seed | 0 to 9999, step 1 | 1 |  |

### Degree sequencer `sequencer`

Steps through a list of scale degrees, one per rhythm hit (1 is the root; 8 the root an octave up; negative numbers go below). '-' is a rest.

- Inputs: `scale` (scale), `rhythm` (rhythm, optional)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `degrees` | Degrees | text | `1 3 5 3 6 5 4 2` |  |
| `octave` | Octave | 0 to 8, step 1 | 4 | yes |
| `gate` | Gate % | 5 to 200, step 5 | 90 | yes |
| `velocity` | Velocity % | 0 to 150, step 5 | 100 | yes |

### Random walk `random_walk`

A melody that wanders through the scale by small random steps, restarting from the root every phrase.

- Inputs: `scale` (scale), `rhythm` (rhythm, optional)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `max_step` | Max step | 1 to 5, step 1 | 2 | yes |
| `octave` | Octave | 0 to 8, step 1 | 4 | yes |
| `range` | Octaves | 1 to 3, step 1 | 2 | yes |
| `phrase` | Phrase bars | 1 to 16, step 1 | 2 | yes |
| `lock` | Lock | `true`, `false` | `false` |  |
| `seed` | Seed | 0 to 9999, step 1 | 1 |  |
| `gate` | Gate % | 5 to 200, step 5 | 90 | yes |
| `velocity` | Velocity % | 0 to 150, step 5 | 100 | yes |

### Markov `markov`

Learns which scale degree tends to follow which from a training melody (typed as degrees, or the notes wired into Train, from the first Learn bars), then improvises new phrases in that style, one note per rhythm hit. Order 2 looks at the last two notes, so it copies longer figures.

- Inputs: `scale` (scale), `rhythm` (rhythm, optional), `train` (notes, optional)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `degrees` | Training | text | `1 2 3 1 3 4 5 5 6 5 4 3 2 1` |  |
| `learn` | Learn bars | 1 to 32, step 1 | 4 | yes |
| `order` | Order | 1 to 2, step 1 | 1 | yes |
| `octave` | Octave | 0 to 8, step 1 | 4 | yes |
| `phrase` | Phrase bars | 1 to 16, step 1 | 2 | yes |
| `lock` | Lock | `true`, `false` | `false` |  |
| `seed` | Seed | 0 to 9999, step 1 | 1 |  |
| `gate` | Gate % | 5 to 200, step 5 | 90 | yes |
| `velocity` | Velocity % | 0 to 150, step 5 | 100 | yes |

### Contour `contour`

A melody that follows a shape over each phrase (rising, falling, an arch…), one note per rhythm hit, spanning Range scale degrees up from the root.

- Inputs: `scale` (scale), `rhythm` (rhythm, optional)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `shape` | Shape | `Arch`, `Rise`, `Fall`, `Valley`, `Wave` | `Arch` |  |
| `range` | Range | 1 to 21, step 1 | 7 | yes |
| `phrase` | Phrase bars | 1 to 16, step 1 | 2 | yes |
| `octave` | Octave | 0 to 8, step 1 | 4 | yes |
| `gate` | Gate % | 5 to 200, step 5 | 90 | yes |
| `velocity` | Velocity % | 0 to 150, step 5 | 100 | yes |

### Motif transform `motif`

Transforms the notes of each phrase: Retrograde plays it backwards, Inversion turns it upside down around its first note (in the key), Augmentation stretches its first half to twice the length, Diminution squeezes it into half and plays it twice.

- Inputs: `notes` (notes), `key` (scale)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `op` | Transform | `Retrograde`, `Inversion`, `Augmentation`, `Diminution` | `Retrograde` |  |
| `phrase` | Phrase bars | 1 to 16, step 1 | 1 | yes |

## Parts

### Play chords `play_chords`

Plays each chord's notes together, on every rhythm hit. With no rhythm, each chord is held for its length (a single chord is struck once per bar). Each note's voice number is its position in the chord, low to high.

- Inputs: `chords` (chord), `rhythm` (rhythm, optional)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `gate` | Gate % | 5 to 200, step 5 | 90 | yes |
| `velocity` | Velocity % | 0 to 150, step 5 | 100 | yes |

### Chord root `chord_root`

A bassline: plays one tone of each chord (its root, fifth or lowest note) in a fixed octave, on every rhythm hit, or held for each chord with no rhythm.

- Inputs: `chords` (chord), `rhythm` (rhythm, optional)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `tone` | Tone | `Root`, `Fifth`, `Lowest note` | `Root` |  |
| `octave` | Octave | 0 to 6, step 1 | 2 | yes |
| `gate` | Gate % | 5 to 200, step 5 | 90 | yes |
| `velocity` | Velocity % | 0 to 150, step 5 | 100 | yes |

### Drum hit `drum`

Plays one General MIDI drum sound on every rhythm hit. Send it to MIDI channel 10 for GM drums.

- Inputs: `rhythm` (rhythm)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `sound` | Sound | `Kick`, `Rim`, `Snare`, `Clap`, `Closed hat`, `Pedal hat`, `Open hat`, `Low tom`, `Mid tom`, `High tom`, `Crash`, `Ride`, `Cowbell`, `Shaker` | `Kick` |  |
| `note` | Note override | 0 to 127, step 1 | 0 | yes |
| `velocity` | Velocity % | 0 to 150, step 5 | 100 | yes |

## Notes

### Octave `octave`

Moves every note up or down by whole octaves.

- Inputs: `notes` (notes)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `shift` | Shift | -4 to 4, step 1 | -1 | yes |

### Quantize to scale `quantize`

Snaps every note to the scale sounding when it starts. Wire a chord in to snap to chord tones.

- Inputs: `notes` (notes), `scale` (scale)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `rounding` | Rounding | `Nearest`, `Up`, `Down` | `Nearest` |  |

### Velocity `velocity`

Scales every note's velocity (loudness), then shapes it with a curve into a range: Soft lifts quiet notes (evening out the dynamics), Hard pushes them down (exaggerating them).

- Inputs: `notes` (notes)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `amount` | Amount % | 0 to 200, step 5 | 80 | yes |
| `curve` | Curve | `Linear`, `Soft`, `Hard` | `Linear` |  |
| `min` | Min | 1 to 127, step 1 | 1 | yes |
| `max` | Max | 1 to 127, step 1 | 127 | yes |

### Humanize `humanize`

Nudges every note's timing and loudness by a small random amount, so parts sound played rather than programmed. Timing is a share of a sixteenth note, either way.

- Inputs: `notes` (notes)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `timing` | Timing % | 0 to 50, step 1 | 8 | yes |
| `velocity` | Velocity ± | 0 to 40, step 1 | 10 | yes |
| `lock` | Lock | `true`, `false` | `false` |  |
| `seed` | Seed | 0 to 9999, step 1 | 1 |  |

### Pitch shape `pitch_shape`

Moves each note's pitch while it sounds. Scoop slides up into the note; Fall drops away from it; Bend up or down moves partway through and holds; Bend and return goes and comes back; Release starts bent up and lets go to the written pitch. The amount is in scale steps (one step is the next note of the scale) or cents, and Time is how long each move takes. Chance picks which notes bend; vibrato goes on every note. Instruments follow the pitch, and MIDI out sends it as pitch bend.

- Inputs: `notes` (notes), `scale` (scale, optional)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `shape` | Shape | `None`, `Scoop`, `Fall`, `Bend up`, `Bend down`, `Bend and return`, `Release` | `Bend up` |  |
| `by` | By | `Scale steps`, `Cents` | `Scale steps` |  |
| `steps` | Steps (only when `by` is `Scale steps`) | 1 to 4, step 1 | 1 | yes |
| `cents` | Cents (only when `by` is `Cents`) | 0 to 1200, step 5 | 100 | yes |
| `at` | At % (only when `shape` is `Fall` or `Bend up` or `Bend down` or `Bend and return` or `Release`) | 0 to 95, step 1 | 30 | yes |
| `time` | Time ms | 10 to 2000 | 120 | yes |
| `chance` | Chance % | 0 to 100, step 1 | 100 | yes |
| `vibrato` | Vibrato ¢ | 0 to 100, step 1 | 0 | yes |
| `rate` | Vibrato Hz | 1 to 12, step 0.1 | 5.5 | yes |
| `delay` | Vibrato delay ms | 0 to 2000, step 10 | 300 | yes |
| `lock` | Lock | `true`, `false` | `false` |  |
| `seed` | Seed | 0 to 9999, step 1 | 1 |  |

### Legato `legato`

Holds each note until the next one in its voice starts, up to a bar (a note with nothing after it within a bar is held for a bar), for smooth lines. Over 100% the notes overlap a little, which makes a mono synth glide.

- Inputs: `notes` (notes)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `length` | Length % | 50 to 150, step 5 | 100 | yes |

### Note delay `note_delay`

Moves notes later by some steps. Echoes repeat each note that far apart again, each quieter by Decay. Keep original also plays the notes where they were.

- Inputs: `notes` (notes)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `steps` | Delay steps | 0 to 16, step 1 | 3 | yes |
| `step` | Step | `1/1`, `1/2`, `1/4`, `1/8`, `1/16`, `1/32`, `1/8T`, `1/16T` | `1/16` |  |
| `echoes` | Echoes | 0 to 8, step 1 | 0 | yes |
| `decay` | Decay % | 0 to 100, step 5 | 60 | yes |
| `original` | Keep original | `true`, `false` | `false` |  |

### Note filter `note_filter`

Keeps the notes inside a pitch range and a velocity range (or, inverted, the ones outside).

- Inputs: `notes` (notes)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `low` | Lowest | text | `C0` |  |
| `high` | Highest | text | `G9` |  |
| `min_vel` | Min velocity | 1 to 127, step 1 | 1 | yes |
| `max_vel` | Max velocity | 1 to 127, step 1 | 127 | yes |
| `invert` | Invert | `true`, `false` | `false` |  |

### Rhythm gate `rhythm_gate`

Combines notes with a rhythm, like Combine does two rhythms: And keeps the notes that start on a hit, Drop the ones that don't. Or adds a note on every hit that has none, repeating the latest notes (from its bar or the one before); Xor does both of the last two. Replace plays the latest notes on every hit instead, giving the notes the rhythm's timing.

- Inputs: `notes` (notes), `rhythm` (rhythm)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `op` | Operation | `And`, `Or`, `Xor`, `Drop`, `Replace` | `And` |  |

### Split by range `split_range`

Sends notes at or above the split note to one output and the rest to the other, like a keyboard split.

- Inputs: `notes` (notes)
- Outputs: `above` (notes), `below` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `split` | Split at | text | `C4` |  |

### Repeat bars `repeat_bars`

Loops the first bars of every block: with 1 of every 4, bar 1 plays four times, then bar 5 four times, and so on. Turns a wandering line into a repeating riff.

- Inputs: `notes` (notes)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `bars` | Repeat bars | 1 to 8, step 1 | 1 | yes |
| `every` | Of every | 1 to 32, step 1 | 4 | yes |

### Merge `merge`

Combines up to four note streams into one.

- Inputs: `a` (notes, optional), `b` (notes, optional), `c` (notes, optional), `d` (notes, optional)
- Outputs: `notes` (notes)

### Split voices `split_voices`

Separates notes by voice number, for sending each voice to its own instrument. Counterpoint numbers voices from the top (soprano = 1); Play chords from the bottom note up.

- Inputs: `notes` (notes)
- Outputs: `v1` (notes), `v2` (notes), `v3` (notes), `v4` (notes)

## Counterpoint

### Counterpoint `counterpoint`

Writes up to four voices (soprano, alto, tenor, bass) that follow the rules of counterpoint. Each voice is Off, Free (written by the solver) or Fixed (the line wired into 'fixed', such as a cantus firmus). With no fixed voice, it writes over the chords of a progression. Species set the rhythm. Broken rules are marked on the piano roll; hover a note to see why it was chosen. Output voice numbers: soprano 1 … bass 4.

- Inputs: `fixed` (notes, optional), `key` (scale, optional), `chords` (chord, optional)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `species` | Species | `1st: note against note`, `2nd: two notes per measure`, `3rd: four notes per measure`, `4th: syncopation`, `5th: florid` | `1st: note against note` |  |
| `soprano` | Soprano | `Off`, `Free`, `Fixed` | `Free` |  |
| `soprano_range` |   range | text | `C4-G5` |  |
| `alto` | Alto | `Off`, `Free`, `Fixed` | `Off` |  |
| `alto_range` |   range | text | `G3-C5` |  |
| `tenor` | Tenor | `Off`, `Free`, `Fixed` | `Off` |  |
| `tenor_range` |   range | text | `C3-G4` |  |
| `bass` | Bass | `Off`, `Free`, `Fixed` | `Fixed` |  |
| `bass_range` |   range | text | `E2-C4` |  |
| `bars` | Phrase bars | 1 to 32, step 1 | 8 |  |
| `parallels` | Parallels | `true`, `false` | `true` |  |
| `dissonance` | Dissonance | `true`, `false` | `true` |  |
| `melody` | Melody | `true`, `false` | `true` |  |
| `spacing` | Spacing | `true`, `false` | `true` |  |
| `tendency` | Tendency | `true`, `false` | `true` |  |
| `harmony` | Harmony | `true`, `false` | `true` |  |
| `cadence` | Cadence | `true`, `false` | `true` |  |
| `variety` | Variety | 0 to 100, step 1 | 0 |  |
| `lock` | Lock | `true`, `false` | `true` |  |
| `seed` | Seed | 0 to 9999, step 1 | 1 |  |
| `beam` | Search width | 8 to 256, step 8 | 64 |  |
| `velocity` | Velocity | 1 to 127, step 1 | 90 |  |
| `marks` | Rule marks | `true`, `false` | `true` |  |

### Harmonizer `harmonizer`

Adds a parallel line a third or sixth away, in the key, so it stays diatonic (a mix of major and minor intervals). The harmony gets the next voice number, so Split voices can send it elsewhere.

- Inputs: `notes` (notes), `key` (scale)
- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `interval` | Interval | `3rd above`, `6th above`, `3rd below`, `6th below`, `10th above` | `3rd above` |  |
| `original` | Keep original | `true`, `false` | `true` |  |

## Analysis

### Piano roll `piano_roll`

Shows the notes on a wire as a piano roll, coloured by voice.

- Inputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `bars` | Bars | 1 to 16, step 1 | 4 |  |

### Circle of fifths `circle_of_fifths`

Shows the key and the chords on the circle of fifths: the key's notes around the rim, the sounding chord's notes joined inside, and the path of the chord roots.

- Inputs: `key` (scale, optional), `chords` (chord, optional)

### Tonnetz `tonnetz`

Shows the chords on the Tonnetz, a grid of notes where fifths run across and major thirds up: every major and minor triad is a triangle, and chords that share notes sit side by side, so smooth voice leading looks like short steps.

- Inputs: `chords` (chord, optional)

### Interval matrix `interval_matrix`

Shows the interval between every two notes of the sounding chord, coloured by how they sound (perfect, consonant, dissonant), and its interval-class vector: how many of each interval it holds.

- Inputs: `chords` (chord, optional)

## Control

### LFO `lfo`

A repeating wave between Min and Max, one cycle every so many bars.

- Outputs: `control` (control)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `shape` | Shape | `Sine`, `Triangle`, `Saw`, `Square` | `Sine` |  |
| `cycle` | Cycle bars | 0.25 to 64, step 0.25 | 4 | yes |
| `min` | Min | -20000 to 20000, step 0.01 | 0 | yes |
| `max` | Max | -20000 to 20000, step 0.01 | 12 | yes |
| `phase` | Phase % | 0 to 100, step 1 | 0 | yes |

### Ramp `ramp`

Moves in a straight line from one value to another over so many bars, then holds (or starts again, with Loop).

- Outputs: `control` (control)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `from` | From | -20000 to 20000, step 0.01 | 0 | yes |
| `to` | To | -20000 to 20000, step 0.01 | 1 | yes |
| `bars` | Bars | 0.25 to 64, step 0.25 | 8 | yes |
| `loop` | Loop | `true`, `false` | `false` |  |

### Steps `steps`

A looping sequence of values, moving to the next one on each hit of the rhythm input: "0 5 7 5". With no rhythm, it changes once a bar.

- Inputs: `rhythm` (rhythm, optional)
- Outputs: `control` (control)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `values` | Values | text | `0 5 7 5` |  |

### Random `random`

A new random value between Min and Max on each hit of the rhythm input, held until the next. With no rhythm, it changes once a bar.

- Inputs: `rhythm` (rhythm, optional)
- Outputs: `control` (control)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `min` | Min | -20000 to 20000, step 0.01 | 0 | yes |
| `max` | Max | -20000 to 20000, step 0.01 | 12 | yes |
| `lock` | Lock | `true`, `false` | `false` |  |
| `seed` | Seed | 0 to 9999, step 1 | 1 |  |

### Section `section`

A value for each section of the arrangement: 'A = 1, B = 2, Outro = 0'. '\*' means any section, and 'A#2' only the second time A comes round; the first entry that matches counts. Default is used for sections not listed, and without an arrangement. With Glide bars, the value moves over that many bars from the one the section before had.

- Outputs: `control` (control)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `values` | Values | text | `A = 1, B = 2` |  |
| `default` | Default | -20000 to 20000, step 0.01 | 0 | yes |
| `glide` | Glide bars | 0 to 16, step 0.25 | 0 | yes |

### Game parameter `game_param`

A value that a game playing this project sets, such as the weather or the danger (here, its slider above the timeline). The game sends 0 to 1, which becomes Min to Max. Nodes with the same name share the value, each with its own range. Steps picks from that many values evenly spaced from Min to Max, to drive a Select. A new value takes effect at once or on the next beat or bar, and Glide bars is how long it takes to get there.

- Outputs: `control` (control)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `name` | Name | text | `intensity` |  |
| `min` | Min | -20000 to 20000, step 0.01 | 0 | yes |
| `max` | Max | -20000 to 20000, step 0.01 | 1 | yes |
| `steps` | Steps | 0 to 64, step 1 | 0 | yes |
| `change` | Change | `At once`, `On the beat`, `On the bar` | `At once` |  |
| `glide` | Glide bars | 0 to 16, step 0.25 | 0 | yes |

## Structure

### Harmonic context `context`

The song's key and chords. Every scale or chord input left unwired anywhere in the patch (inside groups too) reads them from here, so the parts follow one harmony without wires to each; a wire always wins. Without a key, scale inputs get the chords' own notes. Use one per patch.

- Inputs: `key` (scale, optional), `chords` (chord, optional)
- Outputs: `key` (scale), `chords` (chord)

### Select (notes) `select_notes`

Passes on one of its inputs, chosen by number (0 for none). A Section node can choose by section.

- Inputs: `1` (notes, optional), `2` (notes, optional), `3` (notes, optional), `4` (notes, optional)
- Outputs: `out` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `input` | Input | 0 to 4, step 1 | 1 | yes, pinned at first |

### Select (rhythm) `select_rhythm`

Passes on one of its inputs, chosen by number (0 for none). A Section node can choose by section.

- Inputs: `1` (rhythm, optional), `2` (rhythm, optional), `3` (rhythm, optional), `4` (rhythm, optional)
- Outputs: `out` (rhythm)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `input` | Input | 0 to 4, step 1 | 1 | yes, pinned at first |

### Select (chords) `select_chord`

Passes on one of its inputs, chosen by number (0 for none). A Section node can choose by section.

- Inputs: `1` (chord, optional), `2` (chord, optional), `3` (chord, optional), `4` (chord, optional)
- Outputs: `out` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `input` | Input | 0 to 4, step 1 | 1 | yes, pinned at first |

### Select (scale) `select_scale`

Passes on one of its inputs, chosen by number (0 for none). A Section node can choose by section.

- Inputs: `1` (scale, optional), `2` (scale, optional), `3` (scale, optional), `4` (scale, optional)
- Outputs: `out` (scale)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `input` | Input | 0 to 4, step 1 | 1 | yes, pinned at first |

## Input

### Recorded notes `recorded`

Notes played on the MIDI input, looping every Bars. Press record and play: recording starts where the loop does and lasts one pass. Quantize snaps them to a grid as they play.

- Outputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `notes` | Notes | recorded data | empty |  |
| `bars` | Bars | 1 to 16, step 1 | 2 |  |
| `quantize` | Quantize | `Off`, `1/4`, `1/8`, `1/16`, `1/32`, `1/8T`, `1/16T` | `Off` |  |
| `transpose` | Transpose | -24 to 24, step 1 | 0 |  |

### MIDI in `midi_in`

Notes played on the MIDI input, in Perform mode. They sound a little late (Live lookahead in the MIDI menu sets how much), or on the next Quantize step. Chord is the keys held now; with Latch, the last chord played. Nothing exports: record a part to keep it.

- Outputs: `notes` (notes), `chord` (chord)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `channel` | Channel | `Omni`, `1`, `2`, `3`, `4`, `5`, `6`, `7`, `8`, `9`, `10`, `11`, `12`, `13`, `14`, `15`, `16` | `Omni` |  |
| `quantize` | Quantize | `Off`, `1/4`, `1/8`, `1/16`, `1/32`, `1/8T`, `1/16T` | `Off` |  |
| `transpose` | Transpose | -24 to 24, step 1 | 0 | yes |
| `latch` | Latch | `true`, `false` | `false` |  |

### MIDI CC in `midi_in_cc`

A knob, fader or wheel on the MIDI input (a control change number), in Perform mode, as a value between Min and Max.

- Outputs: `control` (control)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `channel` | Channel | `Omni`, `1`, `2`, `3`, `4`, `5`, `6`, `7`, `8`, `9`, `10`, `11`, `12`, `13`, `14`, `15`, `16` | `Omni` |  |
| `cc` | CC number | 0 to 127, step 1 | 1 |  |
| `min` | Min | -20000 to 20000, step 0.01 | 0 |  |
| `max` | Max | -20000 to 20000, step 0.01 | 127 |  |

## Sound

### Poly synth `poly_synth`

A 16-voice subtractive synth: two detuned oscillators into a resonant low-pass filter, with an amp envelope and a filter envelope. Good for pads, keys and plucks.

- Inputs: `notes` (notes)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `wave` | Wave | `Saw`, `Square`, `Triangle`, `Sine` | `Saw` |  |
| `detune` | Detune ¢ | 0 to 50, step 1 | 8 | yes |
| `cutoff` | Cutoff Hz | 40 to 16000 | 2000 | yes |
| `resonance` | Resonance % | 0 to 100, step 1 | 20 | yes |
| `env_amount` | Filter env oct | 0 to 6, step 0.1 | 2 | yes |
| `filter_decay` | Filter decay ms | 5 to 5000 | 300 | yes |
| `attack` | Attack ms | 1 to 5000 | 5 | yes |
| `decay` | Decay ms | 5 to 5000 | 400 | yes |
| `sustain` | Sustain % | 0 to 100, step 1 | 70 | yes |
| `release` | Release ms | 5 to 8000 | 400 | yes |
| `level` | Level dB | -40 to 6, step 0.5 | -6 | yes |

### Mono synth `mono_synth`

A one-voice synth for bass and leads. The newest note wins; with Legato on, overlapping notes glide without restarting the envelopes.

- Inputs: `notes` (notes)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `wave` | Wave | `Saw`, `Square`, `Triangle`, `Sine` | `Saw` |  |
| `detune` | Detune ¢ | 0 to 50, step 1 | 5 | yes |
| `cutoff` | Cutoff Hz | 40 to 16000 | 700 | yes |
| `resonance` | Resonance % | 0 to 100, step 1 | 30 | yes |
| `env_amount` | Filter env oct | 0 to 6, step 0.1 | 2.5 | yes |
| `filter_decay` | Filter decay ms | 5 to 5000 | 220 | yes |
| `attack` | Attack ms | 1 to 5000 | 3 | yes |
| `decay` | Decay ms | 5 to 5000 | 300 | yes |
| `sustain` | Sustain % | 0 to 100, step 1 | 60 | yes |
| `release` | Release ms | 5 to 8000 | 120 | yes |
| `glide` | Glide ms | 0 to 1000, step 5 | 40 | yes |
| `legato` | Legato | `true`, `false` | `true` |  |
| `level` | Level dB | -40 to 6, step 0.5 | -6 | yes |

### String synth `string_synth`

A 16-voice plucked string. Hardness and Pick position shape the attack (soft and round to hard and thin), Decay is how long a note rings, Damping how fast it darkens, and Mute how quickly a note-off stops it. Attack bend starts each note sharp and settles. Body adds a wooden resonance.

- Inputs: `notes` (notes)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `hardness` | Hardness % | 0 to 100, step 1 | 50 | yes |
| `position` | Pick position % | 2 to 50, step 1 | 20 | yes |
| `decay` | Decay s | 0.1 to 30 | 3 | yes |
| `damping` | Damping % | 0 to 100, step 1 | 40 | yes |
| `mute` | Mute % | 0 to 100, step 1 | 30 | yes |
| `bend` | Attack bend ¢ | 0 to 50, step 1 | 0 | yes |
| `body` | Body | `None`, `Small`, `Medium`, `Large` | `Medium` |  |
| `body_mix` | Body % (only when `body` is `Small` or `Medium` or `Large`) | 0 to 100, step 1 | 50 | yes |
| `level` | Level dB | -40 to 6, step 0.5 | -6 | yes |

### Mallet synth `mallet_synth`

A 16-voice struck bar: Wood (marimba-like), Metal (vibraphone-like), Glass (glockenspiel-like) or Tine (kalimba-like). Hardness is the mallet, from soft yarn to hard plastic; Decay is how long a note rings, and Mute how quickly a note-off damps it. Tremolo pulses the level, like a vibraphone's motor.

- Inputs: `notes` (notes)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `material` | Material | `Wood`, `Metal`, `Glass`, `Tine` | `Wood` |  |
| `hardness` | Hardness % | 0 to 100, step 1 | 50 | yes |
| `decay` | Decay s | 0.1 to 20 | 1.5 | yes |
| `mute` | Mute % | 0 to 100, step 1 | 0 | yes |
| `tremolo` | Tremolo % | 0 to 100, step 1 | 0 | yes |
| `rate` | Tremolo Hz | 0.5 to 12 | 5 | yes |
| `level` | Level dB | -40 to 6, step 0.5 | -6 | yes |

### Wind synth `wind_synth`

A breathy one-voice wind instrument: flute, shakuhachi, pan pipes or ocarina. Breath is the air in the sound, and Noise width how widely it spreads around each harmonic (low is focused and pitched, high is airy). Tone is the brightness (low for an ocarina); a Closed bore sounds hollow, like pan pipes. Chiff is the overblown start of a tongued note. The newest note wins; with Legato on, overlapping notes slide into each other over Slide. Vibrato arrives after the attack, and Wander adds a player's unsteadiness.

- Inputs: `notes` (notes)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `bore` | Bore | `Open`, `Closed` | `Open` |  |
| `breath` | Breath % | 0 to 100, step 1 | 50 | yes |
| `width` | Noise width % | 0 to 100, step 1 | 50 | yes |
| `tone` | Tone % | 0 to 100, step 1 | 40 | yes |
| `chiff` | Chiff % | 0 to 100, step 1 | 50 | yes |
| `attack` | Attack ms | 5 to 3000 | 80 | yes |
| `release` | Release ms | 5 to 5000 | 150 | yes |
| `slide` | Slide ms | 0 to 1000, step 5 | 80 | yes |
| `legato` | Legato | `true`, `false` | `true` |  |
| `vibrato` | Vibrato % | 0 to 100, step 1 | 30 | yes |
| `rate` | Vibrato Hz | 1 to 10 | 5 | yes |
| `wander` | Wander % | 0 to 100, step 1 | 30 | yes |
| `level` | Level dB | -40 to 6, step 0.5 | -6 | yes |

### Tuned drum `tuned_drum`

A 16-voice drum tuned to each note: taiko, toms, frame drums or, with Harmonic up, timpani. Strike position runs from the centre (a round boom) to near the rim (thinner, with more ringing overtones); Hardness is the beater, from soft to a hard stick. Hard hits start sharp by up to Pitch drop and settle. Skin is the slap of the stick on the head. A note on a head still ringing strikes it again.

- Inputs: `notes` (notes)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `harmonic` | Harmonic % | 0 to 100, step 1 | 0 | yes |
| `hardness` | Hardness % | 0 to 100, step 1 | 40 | yes |
| `position` | Strike position % | 0 to 100, step 1 | 30 | yes |
| `decay` | Decay s | 0.1 to 10 | 1.2 | yes |
| `drop` | Pitch drop ¢ | 0 to 1200, step 5 | 60 | yes |
| `skin` | Skin % | 0 to 100, step 1 | 30 | yes |
| `mute` | Mute % | 0 to 100, step 1 | 0 | yes |
| `level` | Level dB | -40 to 6, step 0.5 | -6 | yes |

### Drum synth `drum_synth`

A synthesized drum kit on General MIDI keys (the Drum hit node's sounds): kick, snare, clap, hats, toms, cymbals, rim, cowbell and shaker.

- Inputs: `notes` (notes)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `tune` | Tune st | -12 to 12, step 0.5 | 0 | yes |
| `decay` | Decay % | 25 to 400, step 5 | 100 | yes |
| `level` | Level dB | -40 to 6, step 0.5 | -3 | yes |

### Mixer `mixer`

Mixes up to eight audio signals, each with its own level and pan. Send sets how much of each channel (after its level and pan) goes to the Send output, for one shared effect such as a fully wet reverb; bring the effect back in on another Mixer or an Audio out.

- Inputs: `a` (audio, optional), `b` (audio, optional), `c` (audio, optional), `d` (audio, optional), `e` (audio, optional), `f` (audio, optional), `g` (audio, optional), `h` (audio, optional)
- Outputs: `audio` (audio), `send` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `level_a` | A level dB | -60 to 6, step 0.5 | 0 | yes |
| `pan_a` | A pan | -100 to 100, step 1 | 0 | yes |
| `send_a` | A send dB | -60 to 6, step 0.5 | -60 | yes |
| `level_b` | B level dB | -60 to 6, step 0.5 | 0 | yes |
| `pan_b` | B pan | -100 to 100, step 1 | 0 | yes |
| `send_b` | B send dB | -60 to 6, step 0.5 | -60 | yes |
| `level_c` | C level dB | -60 to 6, step 0.5 | 0 | yes |
| `pan_c` | C pan | -100 to 100, step 1 | 0 | yes |
| `send_c` | C send dB | -60 to 6, step 0.5 | -60 | yes |
| `level_d` | D level dB | -60 to 6, step 0.5 | 0 | yes |
| `pan_d` | D pan | -100 to 100, step 1 | 0 | yes |
| `send_d` | D send dB | -60 to 6, step 0.5 | -60 | yes |
| `level_e` | E level dB | -60 to 6, step 0.5 | 0 | yes |
| `pan_e` | E pan | -100 to 100, step 1 | 0 | yes |
| `send_e` | E send dB | -60 to 6, step 0.5 | -60 | yes |
| `level_f` | F level dB | -60 to 6, step 0.5 | 0 | yes |
| `pan_f` | F pan | -100 to 100, step 1 | 0 | yes |
| `send_f` | F send dB | -60 to 6, step 0.5 | -60 | yes |
| `level_g` | G level dB | -60 to 6, step 0.5 | 0 | yes |
| `pan_g` | G pan | -100 to 100, step 1 | 0 | yes |
| `send_g` | G send dB | -60 to 6, step 0.5 | -60 | yes |
| `level_h` | H level dB | -60 to 6, step 0.5 | 0 | yes |
| `pan_h` | H pan | -100 to 100, step 1 | 0 | yes |
| `send_h` | H send dB | -60 to 6, step 0.5 | -60 | yes |

## Effects

### Filter `fx_filter`

A resonant stereo filter: low-pass, high-pass or band-pass.

- Inputs: `audio` (audio)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `mode` | Mode | `Low-pass`, `High-pass`, `Band-pass` | `Low-pass` |  |
| `cutoff` | Cutoff Hz | 20 to 18000 | 1200 | yes |
| `resonance` | Resonance % | 0 to 100, step 1 | 20 | yes |

### Drive `fx_drive`

Soft saturation, from warmth to fuzz.

- Inputs: `audio` (audio)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `amount` | Amount % | 0 to 100, step 1 | 40 | yes |
| `mix` | Mix % | 0 to 100, step 1 | 100 | yes |

### Chorus `fx_chorus`

Thickens and widens a sound with slowly moving delayed copies.

- Inputs: `audio` (audio)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `rate` | Rate Hz | 0.05 to 8 | 0.6 | yes |
| `depth` | Depth % | 0 to 100, step 1 | 50 | yes |
| `mix` | Mix % | 0 to 100, step 1 | 40 | yes |

### Delay `fx_delay`

Tempo-synced echo. Ping-pong bounces the repeats between left and right; Tone darkens them.

- Inputs: `audio` (audio)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `time` | Time | `1/16`, `1/8`, `1/8 dotted`, `1/8 triplet`, `1/4`, `1/4 dotted`, `1/2`, `1 bar` | `1/8 dotted` |  |
| `feedback` | Feedback % | 0 to 95, step 1 | 35 | yes |
| `mix` | Mix % | 0 to 100, step 1 | 25 | yes |
| `ping_pong` | Ping-pong | `true`, `false` | `true` |  |
| `tone` | Tone Hz | 500 to 16000 | 4000 | yes |

### Reverb `fx_reverb`

A room-to-hall reverb (Freeverb). At Mix 100% only the reverb comes out, for use on a Mixer's send.

- Inputs: `audio` (audio)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `size` | Size % | 0 to 100, step 1 | 75 | yes |
| `damping` | Damping % | 0 to 100, step 1 | 40 | yes |
| `mix` | Mix % | 0 to 100, step 1 | 25 | yes |
| `width` | Width % | 0 to 100, step 1 | 100 | yes |

### EQ `fx_eq`

A three-band EQ: a low shelf, a peak and a high shelf, each boosting or cutting by its dB. Q sets the peak's width (higher is narrower).

- Inputs: `audio` (audio)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `low_freq` | Low Hz | 20 to 1000 | 120 | yes |
| `low_gain` | Low dB | -18 to 18, step 0.5 | 0 | yes |
| `mid_freq` | Mid Hz | 100 to 10000 | 1000 | yes |
| `mid_gain` | Mid dB | -18 to 18, step 0.5 | 0 | yes |
| `mid_q` | Mid Q | 0.2 to 10 | 0.7 | yes |
| `high_freq` | High Hz | 1000 to 18000 | 8000 | yes |
| `high_gain` | High dB | -18 to 18, step 0.5 | 0 | yes |

### Compressor `fx_compressor`

Turns down whatever rises above the threshold, by the ratio (4 means 4 dB over comes out as 1). Attack and release set how quickly it reacts and lets go; makeup turns the result back up. Gentle settings glue a mix together.

- Inputs: `audio` (audio)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `threshold` | Threshold dB | -60 to 0, step 0.5 | -18 | yes |
| `ratio` | Ratio | 1 to 20 | 2 | yes |
| `attack` | Attack ms | 0.1 to 200 | 10 | yes |
| `release` | Release ms | 10 to 2000 | 200 | yes |
| `makeup` | Makeup dB | 0 to 24, step 0.5 | 0 | yes |

### Limiter `fx_limiter`

Keeps the audio under the ceiling, looking 5 ms ahead so peaks are caught smoothly. Gain raises the level into it, for a louder mix. Put it last, before Audio out.

- Inputs: `audio` (audio)
- Outputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `gain` | Gain dB | 0 to 24, step 0.5 | 0 | yes |
| `ceiling` | Ceiling dB | -12 to 0, step 0.1 | -1 | yes |
| `release` | Release ms | 10 to 1000 | 120 | yes |

## Output

### Audio out `audio_out`

Sends audio to your speakers or headphones. Several Audio out nodes are added together.

- Inputs: `audio` (audio)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `level` | Level dB | -40 to 6, step 0.5 | 0 | yes |

### MIDI out `midi_out`

Sends notes to a MIDI port and channel. Leave the port on 'Default' to use the first port found (on Windows, usually Microsoft GS Wavetable Synth). Program (1-128) selects a General MIDI instrument when playback starts; 0 leaves the synth's sound alone.

- Inputs: `notes` (notes)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `port` | Port | a MIDI port's name | empty |  |
| `channel` | Channel | 1 to 16, step 1 | 1 |  |
| `program` | Program | 0 to 128, step 1 | 0 |  |
| `bend_range` | Bend range st | 1 to 24, step 1 | 2 |  |
| `mute` | Mute | `true`, `false` | `false` |  |

### MIDI CC out `midi_cc`

Sends a control to a MIDI port as control changes, pitch bend or channel pressure, every sixteenth while it changes. CC and pressure take values 0–127 (so set the control's range to match); pitch bend takes −1 to 1, with 0 the centre.

- Inputs: `value` (control)

| Setting | Label | Values | Default | Automatable |
| --- | --- | --- | --- | --- |
| `port` | Port | a MIDI port's name | empty |  |
| `channel` | Channel | 1 to 16, step 1 | 1 |  |
| `message` | Message | `Control change`, `Pitch bend`, `Channel pressure` | `Control change` |  |
| `cc` | CC number (only when `message` is `Control change`) | 0 to 127, step 1 | 74 |  |
| `mute` | Mute | `true`, `false` | `false` |  |
