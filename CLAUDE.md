# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Componium is a node-graph music app: typed theory values (scales, chords, rhythms) flow between nodes and become notes for built-in synths or MIDI. Rust engine, Tauri 2 desktop app, plain-JS editor UI. `README.md` is the user guide; `DESIGN.md` is the design doc and should stay accurate to how the app actually works (update it when behaviour it describes changes).

## Commands

```
cargo test --workspace                                                  # all crate tests (theory, synth, engine, cli)
cargo test -p componium <name filter>                                   # one test, or a module (e.g. `nodes::melody`)
cargo build -p componium-theory --no-default-features                   # the theory core must stay no_std
cargo check --manifest-path app/Cargo.toml                              # the desktop app is a separate Cargo workspace
cargo run --manifest-path app/Cargo.toml                                # run the desktop app
cargo run -p componium --example dev_server                             # editor in a browser at http://127.0.0.1:8765 (real engine, no MIDI/audio)
cargo run --release -p componium --example game -- patch.componium out.wav  # play it as a game would (runtime.rs), with a stall and a fade
cargo run --release -p componium-cli -- check patch.componium           # issues, bad settings, parts that never play, loose outputs, sound not reaching Audio out
cargo run --release -p componium-cli -- describe patch.componium        # sections, harmony, each part's notes per bar and a text piano roll,
                                                                        # broken counterpoint rules; --section B
cargo run --release -p componium-cli -- probe patch.componium node.port --bar 17  # the value on one output, as text
cargo run --release -p componium-cli -- render patch.componium out.wav  # (or out.mid) render and measure: the mix, each part
                                                                        # alone, octave bands, RMS per bar, live CPU load;
                                                                        # --spectrum (bands per bar), --solo node,
                                                                        # --set param=0..1, --profile, --bars, --salt
cargo run --release -p componium-cli -- edit patch.componium ops.json   # change a patch with a list of operations (crates/engine/src/edit.rs)
cargo run --release -p componium-cli -- mcp                             # MCP server for AI agents: the patch commands as tools (crates/cli/src/mcp/tools.rs)
cargo run -q -p componium-cli -- nodes euclid string_synth              # these nodes' ports and settings (all of them: NODES.md)
cargo run --release -p componium-synth --example bench                  # rack worst case, and a check that decaying tails don't hit denormals
cargo fmt --all; cd app; cargo fmt --all                                # default rustfmt settings, both workspaces; run before committing
cargo clippy --workspace --all-targets                                  # keep at zero warnings (and `cargo clippy --all-targets` in app/)
```

The UI has no build step and no test runner. On Linux the app draws it in WebKitGTK, which differs from the Chromium browsers, so check UI changes in the real app rather than only through the dev server: run it in a headless sway session (`~/Documents/frit/tools/headless/start.sh NAME`, then source `$XDG_RUNTIME_DIR/frit-headless-NAME/env`; `stop.sh NAME` ends it), screenshot with `grim`, type with `wtype`, and click by writing `extent WIDTH HEIGHT` (the output's size, once), then `move X Y`, `press` and `release` to `$POINTER`. Give the app its own `XDG_DATA_HOME` so it doesn't touch the user's autosave. The UI files are embedded at compile time, so rebuild after changing them.

Two WebKitGTK rules: write text that is refreshed on a timer with `setText` (`dom.js`), because replacing a text node while the mouse is pressed on it loses the click; and leave the window's `theme` in `tauri.conf.json` dark, because GTK draws the open dropdown lists.

Before writing or changing a patch, read `AUTHORING.md` (recipes, levels, common mistakes); `NODES.md` has every node's settings. Keep `AUTHORING.md` accurate; the `bundled_patches` test checks its example.

After changing sound or a bundled patch, check it with `componium-cli`'s `check`, `describe` and `render` rather than reasoning about it: compare levels per part and per bar, look at what each part plays, and check the harmony the parts follow.

## Architecture

Crates (dependency order): `componium-theory` (pitches, scales, chords, rhythms, voicing, harmony; no deps, `no_std`, fixed-size `Copy` values; plus, behind its `std` feature, `counterpoint`: a beam-search solver with rule costs and explanations) and `componium-synth` (instruments, effects, the audio rack; no deps) → `componium` in `crates/engine` (nodes, graph, scheduler, JSON API) → `app` (Tauri host: scheduler thread, `cpal` audio thread, `midir` MIDI).

**The graph is a pure function of time.** `Graph::compile` (crates/engine/src/graph.rs) flattens groups into path ids (`drums/k`), orders nodes and resolves wires into slots. Each window is evaluated with an `EvalContext` (start/end ticks, meter, salt, section, repeat). Theory values are whole looping `Timeline`s; note generators return only notes starting in the window, and sinks keep only those. Nodes needing a wider span of input (counterpoint phrases, note delays, Markov training) override `NodeImpl::input_window` and trim their own output.

**Engine and transport** (engine.rs): the scheduler evaluates one sixteenth slice at a time (~120 ms ahead), queues timed MIDI and instrument events, and sends rack/tempo/automation messages to the audio thread. Each distinct set of section overrides compiles to its own graph (`Song`), evaluated in section-local time. Previews (`report_for`/`preview_target`) evaluate the 4-bar block under the playhead with the same salt and automation as playback; `previewKey` in status tells the UI when to refetch.

**Embedding** (runtime.rs): `Player` (engine, scheduling, fresh salts) and `Renderer` (rack, volume, fades) for games; time is frames rendered. Nothing reached from `Rack::render` or `Renderer::render` may allocate, free or lock: `synth::channel` builds modules on the sender's side and returns used memory to it. `crates/engine/tests/realtime.rs` checks with a counting allocator.

**Implicit harmonic context:** at compile time, unwired Scale/Chord inputs of nodes that don't feed the `context` node are wired to it (`select_*` nodes excepted). Recorded in `report.context`; the UI marks those ports "(context)".

**Randomness:** random nodes use `rng::stream(lock, seed, ctx.salt)` hashed with the phrase or tick. Unlocked streams change with the per-play, per-section salt; locked ones use the seed. Any node with `lock` + `seed` params automatically gets the Randomness UI (inspector row, 🔒/🎲 on the node).

**Automation:** pinning a number param creates an input port `param.<name>` of type Control; `ParamSpec::automatable` decides which can (not seeds). Automated nodes are rebuilt per value (cached variants).

**Game parameters** (game.rs): the engine records when each named value changed, and `game_param` nodes compute glides and bar-line waits from that history (`EvalContext::game`), so evaluation stays pure. Values are saved as the project's `game` object; without a play position (exports, the song overview) nodes see the latest.

**States:** with `arrangement.mode` `"states"`, `Engine::next_section` decides at each bar line whether to leave the section (`then`, `enter`, `via` in `SectionDoc`). Each move is a new `Transport` on a new lap, so randomness is fresh; notes crossing a bar line have their ends queued a bar ahead (`crossing`) so a move can end them. `LoopMode::Off` (exports) plays sections once in order.

**Agents** (`componium-cli mcp`): tools in crates/cli/src/mcp/tools.rs work on a file, or on the patch open in the app through `link.rs` (engine: port and token), `app/src/agent.rs` (passes requests to the webview) and `answerAgent` in `main.js` (revisions, undo). Inspection and edits run in the server's process, never on the app's engine.

**UI** (`app/ui`, ES modules): `api.js` calls the engine through Tauri `invoke`, or HTTP `POST /api/<command>` on the dev server; commands are handled in `crates/engine/src/api.rs`. `editor.js` is the canvas and document model, `inspector.js` the side panel, `views.js` the preview renderers, `timeline.js` the arrangement, `main.js` the wiring and toolbar, `patches.js` loads the built-in patches. The examples and the song template are ordinary project files in `app/ui/patches/` (`index.json` gives the examples' menu order, names and descriptions); the `bundled_patches` test compiles each one. The UI is spec-driven: `specs_json()` sends every node's ports and params (with kinds such as `pitchset`, and `when` show-if conditions from the `CONDITIONS` table in spec.rs, and `pinned` settings from `PINNED`), so most node work needs no UI changes.

## Adding or changing a node

1. Define a `NodeSpec` and a `build_*` fn in the matching `crates/engine/src/nodes/<category>.rs` (closure nodes via `theory::node`, or a struct implementing `NodeImpl` for sinks, views or wider input windows). Put pure music logic in `componium-theory` with unit tests.
2. Register it in `SPECS` (menu order) and the `build` match in `crates/engine/src/nodes/mod.rs`. `every_spec_builds_with_defaults` checks defaults.
3. Give it a `summary` (one short phrase for the add menu, 48 characters at most, no full stop; `every_spec_has_a_short_summary` checks) and a `help`. Keep `help` concise and about that node only: don't explain pinning/automation, Lock/Seed, the Harmonic context, previews, or sections restarting time (documented once, globally).
4. Regenerate the node catalog, which lists every spec for agents and other programs: `cargo run -q -p componium-cli -- nodes > NODES.md` and `nodes --json > NODES.json` (the `catalog` test fails while they're out of date).
5. If ports or params change, update the bundled patches in `app/ui/patches/` (examples and `song-template.componium`) so they still load without issues; `cargo test -p componium --test bundled_patches` checks them. The Full song example and the template share their four parts, so change both.

Saved projects don't need backward compatibility yet: rename or remove params and kinds freely, without migration code. Keep the version-keyed framework in `app/ui/editor.js` (`DOC_VERSION`, `MIGRATIONS`, `migrateDoc`) for later; `VERSION` in crates/engine/src/project.rs must match `DOC_VERSION`.

Patch layout convention: left-to-right flow, 50px between nodes. Most nodes' first port sits 46px below their top and the second 68px, so nodes joined by first ports share a top edge, and a rhythm feeding a second input sits 22px lower.
