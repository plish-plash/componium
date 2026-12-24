import * as api from './api.js';
import { setText, sliderValue } from './dom.js';
import { Editor, isTyping, el } from './editor.js';
import { Inspector } from './inspector.js';
import { loadExamples, songTemplate } from './patches.js';
import { enterText, Timeline } from './timeline.js';

const $ = (id) => document.getElementById(id);
const AUTOSAVE_KEY = 'componium.autosave';
const MODE_KEY = 'componium.mode';
const AGENTS_KEY = 'componium.agents';

let editor;
let inspector;
let timeline;
let filePath = null;
let dirty = false;
let playing = false;
let pushTimer = null;
let songTimer = null;
let mode = 'compose';
let status = null;

function setStatus(text, ok = false) {
  const s = $('status-msg');
  s.textContent = text ?? '';
  s.classList.toggle('ok', ok);
}

function baseName(path) {
  return path ? path.split(/[\\/]/).pop() : 'Untitled';
}

function updateTitle() {
  const name = baseName(filePath) + (dirty ? ' •' : '');
  $('file-name').textContent = name;
  document.title = `${name} — Componium`;
}

function autosave() {
  try {
    localStorage.setItem(AUTOSAVE_KEY, JSON.stringify({ path: filePath, dirty, doc: editor.doc }));
  } catch {
    /* storage unavailable: nothing to do */
  }
}

// ---- Undo history ---------------------------------------------------------------
// Snapshots of the whole project. A burst of edits (dragging a slider) is one step.

const history = { undo: [], redo: [], current: null, last: 0 };

function resetHistory() {
  history.undo = [];
  history.redo = [];
  history.current = JSON.stringify(editor.doc);
  updateUndoButtons();
}

function recordHistory() {
  const now = performance.now();
  const snapshot = JSON.stringify(editor.doc);
  if (snapshot === history.current) return;
  if (now - history.last > 600 || !history.undo.length) {
    history.undo.push(history.current);
    if (history.undo.length > 200) history.undo.shift();
  }
  history.last = now;
  history.current = snapshot;
  history.redo = [];
  updateUndoButtons();
}

function undoRedo(redo) {
  const from = redo ? history.redo : history.undo;
  const to = redo ? history.undo : history.redo;
  if (!from.length) return;
  to.push(history.current);
  history.current = from.pop();
  history.last = 0;
  showDoc(JSON.parse(history.current));
  schedulePush();
  updateUndoButtons();
  setStatus(redo ? 'Redone' : 'Undone', true);
}

/** Shows another state of the same project, in the editor and with its settings in the engine. */
function showDoc(doc) {
  editor.restore(doc);
  timeline.select(editor.focus);
  dirty = true;
  updateTitle();
  autosave();
  syncSettings().catch((e) => setStatus(`Engine error: ${e.message ?? e}`));
}

function updateUndoButtons() {
  $('btn-undo').disabled = !history.undo.length;
  $('btn-redo').disabled = !history.redo.length;
}

// ---- Engine sync ---------------------------------------------------------------

/** The tempo and MIDI ports last sent to the engine. */
const sent = {};

async function sendBpm(bpm) {
  sent.bpm = bpm;
  $('bpm').value = bpm;
  await api.call('set_bpm', { bpm });
}

async function sendClockPort(port) {
  sent.clockPort = port;
  $('clock-port').value = port;
  await api.call('set_clock_ports', { ports: port ? [port] : [] });
}

/**
 * Sends the project's settings outside the graph to the engine and the toolbar (after loading, undo or redo).
 * Only those that changed: opening a MIDI port again would let go of the keys held on it.
 */
async function syncSettings() {
  const { bpm = 110, clockPort = '', clockInPort = '', noteInPort = '' } = editor.doc;
  if (bpm !== sent.bpm) await sendBpm(bpm);
  if (clockPort !== sent.clockPort) await sendClockPort(clockPort);
  if (clockInPort !== sent.clockInPort) await followClock(clockInPort);
  if (noteInPort !== sent.noteInPort) await playFrom(noteInPort);
  showClock();
  await syncRandom();
}

function onChange({ graph }) {
  dirty = true;
  updateTitle();
  autosave();
  recordHistory();
  if (graph) schedulePush();
  else timeline.render();
}

function schedulePush() {
  clearTimeout(pushTimer);
  pushTimer = setTimeout(pushGraph, 40);
}

async function pushGraph() {
  pushTimer = null;
  try {
    const report = await api.call('set_graph', { doc: editor.doc, focus: editor.focus, quantize: mode === 'perform' });
    editor.setReport(report);
    timeline.render();
    scheduleSong();
  } catch (e) {
    setStatus(`Engine error: ${e.message ?? e}`);
  }
}

/** Refreshes the timeline's overview of every part (a little after edits settle). */
function scheduleSong() {
  clearTimeout(songTimer);
  songTimer = setTimeout(async () => {
    try {
      timeline.setSong(await api.call('song', { bars: 8 }));
    } catch {
      /* the overview is optional */
    }
  }, 300);
}

async function setFocus(index) {
  editor.setFocus(index);
  // Selecting a section also puts the play cursor at its start.
  if (index != null && !playing) {
    const start = editor.doc.arrangement.sections.slice(0, index).reduce((t, s) => t + s.bars, 0) * timeline.bar;
    api.call('set_cursor', { tick: start }).catch(() => {});
  }
  try {
    editor.setReport(await api.call('set_focus', { focus: index }));
  } catch {
    /* ignore */
  }
}

/** Whether some node of a graph has no position (patches written outside the editor). */
function unplaced(g) {
  return (g?.nodes ?? []).some((n) => typeof n.x !== 'number' || typeof n.y !== 'number' || unplaced(n.graph));
}

/** Lays out the graph being edited (the song, or the open group) afresh, as one undo step. */
async function tidyUp() {
  const g = editor.g;
  if (!g.nodes.length) return;
  // As a group's inside, so that the group's own ports get places too.
  const nodes = g.nodes.map(({ x, y, ...n }) => n);
  const group = { id: 'g', type: 'group', x: 0, y: 0, graph: { nodes, wires: g.wires } };
  try {
    const { graph } = (await api.call('lay_out', { nodes: [group], wires: [] })).nodes[0];
    if (editor.g !== g) return; // Another graph was opened meanwhile.
    history.last = 0;
    editor.moveNodes(graph.nodes, graph.io);
    history.last = 0;
    setStatus('Tidied up', true);
  } catch (e) {
    setStatus(`Couldn't tidy up: ${e.message ?? e}`);
  }
}

async function load(doc, path = null, isDirty = false) {
  if (unplaced(doc)) doc = await api.call('lay_out', doc);
  editor.load(doc);
  filePath = path;
  dirty = isDirty;
  updateTitle();
  for (const k of Object.keys(sent)) delete sent[k];
  await syncSettings();
  timeline.focus = null;
  timeline.setSectionEdit(false);
  timeline.setLoop(mode === 'perform' ? 'section' : 'song');
  await api.call('set_cursor', { tick: 0 });
  await pushGraph();
  resetHistory();
  autosave();
}

function confirmDiscard() {
  return !dirty || window.confirm('Discard unsaved changes to this patch?');
}

async function refreshPorts() {
  try {
    const ports = await api.midiPorts();
    midiPorts = ports;
    editor.setMidiPorts(ports);
    const clock = $('clock-port');
    const current = editor.doc.clockPort ?? '';
    clock.replaceChildren(new Option('Off', ''), ...ports.map((p) => new Option(p, p)));
    clock.value = ports.includes(current) ? current : '';
    const inputs = await api.midiInPorts();
    const clockIn = $('clock-in-port');
    const following = editor.doc.clockInPort ?? '';
    clockIn.replaceChildren(new Option('Off', ''), ...inputs.map((p) => new Option(p, p)));
    clockIn.value = inputs.includes(following) ? following : '';
    clockIn.disabled = !inputs.length;
    clockIn.title = inputs.length ? '' : (api.inApp ? 'No MIDI input ports found' : 'MIDI input needs the desktop app');
    const noteIn = $('note-in-port');
    const playingIn = editor.doc.noteInPort ?? '';
    noteIn.replaceChildren(new Option('Off', ''), new Option('All inputs', '*'), ...inputs.map((p) => new Option(p, p)));
    noteIn.value = playingIn === '*' || inputs.includes(playingIn) ? playingIn : '';
    noteIn.disabled = !inputs.length;
    noteIn.title = clockIn.title;
    showLatency();
    await sendLatency();
    showClock();
    setStatus(ports.length ? `MIDI ports: ${ports.join(', ')}` : 'No MIDI output ports found', ports.length > 0);
  } catch (e) {
    setStatus(`Couldn't list MIDI ports: ${e.message ?? e}`);
  }
}

/** Marks the MIDI menu button while clock out, clock in or MIDI in is on. */
function showClock() {
  const out = $('clock-port').value;
  const input = $('clock-in-port').value;
  const notes = $('note-in-port').value;
  $('btn-midi').classList.toggle('on', !!(out || input || notes));
  const parts = [
    out && `clock out: ${out}`,
    input && `following clock from ${input}`,
    notes && `playing in from ${notes === '*' ? 'every input' : notes}`,
  ].filter(Boolean);
  $('btn-midi').title = parts.length ? `MIDI ${parts.join('; ')}` : 'MIDI clock, input, latency and ports';
}

/** Plays notes and controllers in from an input port ('' for none, '*' for every input). */
async function playFrom(port) {
  sent.noteInPort = port;
  try {
    await api.setMidiIn(port || null);
    $('note-in-port').value = port;
  } catch (e) {
    $('note-in-port').value = '';
    if (port) setStatus(`Couldn't play in from ${port === '*' ? 'the MIDI inputs' : port}: ${e.message ?? e}`);
  }
}

// The live lookahead suits this computer, like latency, so it is kept in local storage.
const LIVE_KEY = 'componium.liveLookahead';

function savedLiveLookahead() {
  try {
    return Number(localStorage.getItem(LIVE_KEY)) || 20;
  } catch {
    return 20;
  }
}

async function sendLiveLookahead() {
  const ms = savedLiveLookahead();
  $('live-lookahead').value = ms;
  await api.call('set_live_lookahead', { ms });
}

// ---- Playing settings in from the MIDI input -------------------------------------

const CAPTURE_HINTS = {
  chord: 'Play a chord on the MIDI input',
  chords: 'Play chords on the MIDI input, one after another; click 🎹 again when done',
  scale: 'Play the scale on the MIDI input, starting on its root; it is taken after a pause',
  degrees: 'Play the melody on the MIDI input; it is taken after a two-second pause',
  record: 'Recording starts where the loop does, while playing',
};
let captureMessage = null;

/** Starts setting a parameter from the MIDI input, or (on its own button again) finishes. */
async function toggleCapture(node, param) {
  try {
    if (pushTimer) {
      clearTimeout(pushTimer);
      await pushGraph();
    }
    const c = status?.capture;
    const again = c && c.node === node && c.param === param;
    const s = again ? await api.call('finish_capture') : await api.call('arm_capture', { node, param });
    status = s;
    editor.setCapture(s.capture);
    await takeCaptures();
    if (!again) {
      const kind = Object.values(editor.specs).flatMap((sp) => sp.params).find((p) => p.name === param && p.capture)?.capture;
      const noInput = !$('note-in-port').value;
      setStatus(noInput ? 'Choose a MIDI in port in the MIDI menu first' : CAPTURE_HINTS[kind] ?? 'Play on the MIDI input', !noInput);
    }
  } catch (e) {
    setStatus(`Can't play that in: ${e.message ?? e}`);
  }
}

/** Applies settings the engine captured from the MIDI input. */
async function takeCaptures() {
  const captured = await api.call('take_capture');
  for (const c of captured) editor.applyCapture(c.node, c.params);
  if (captured.length) setStatus('Set from the MIDI input', true);
}

/** Follows MIDI clock from an input port ('' for none). */
async function followClock(port) {
  sent.clockInPort = port;
  try {
    await api.setClockIn(port || null);
    $('clock-in-port').value = port;
  } catch (e) {
    $('clock-in-port').value = '';
    if (port) setStatus(`Couldn't follow clock from ${port}: ${e.message ?? e}`);
  }
}

// Latency offsets belong to this computer's MIDI setup, not to a song, so they are kept in
// local storage rather than the project.
const LATENCY_KEY = 'componium.midiLatency';
let midiPorts = [];

function savedLatency() {
  try {
    return JSON.parse(localStorage.getItem(LATENCY_KEY) ?? '{}') ?? {};
  } catch {
    return {};
  }
}

/** Sends the offsets to the engine; the default port ('') uses the first port's. */
async function sendLatency() {
  const latency = { ...savedLatency() };
  if (midiPorts.length && latency[midiPorts[0]] != null) latency[''] = latency[midiPorts[0]];
  await api.call('set_midi_latency', { latency });
}

/** One number box per output port in the MIDI menu. */
function showLatency() {
  const saved = savedLatency();
  const rows = midiPorts.map((port) => {
    const box = el('input', { type: 'number', min: -100, max: 250, step: 1, value: saved[port] ?? 0 });
    box.addEventListener('change', async () => {
      const ms = Math.max(-100, Math.min(250, Math.round(Number(box.value) || 0)));
      box.value = ms;
      const all = savedLatency();
      if (ms) all[port] = ms;
      else delete all[port];
      try {
        localStorage.setItem(LATENCY_KEY, JSON.stringify(all));
      } catch {
        /* storage unavailable: applies until the app closes */
      }
      await sendLatency();
    });
    return el('label', { class: 'menu-field latency', title: port }, el('span', {}, port), box);
  });
  $('midi-latency').replaceChildren(...(rows.length ? rows : [el('div', { class: 'menu-empty' }, 'No MIDI output ports')]));
}

async function refreshLibrary() {
  try {
    const entries = await api.libraryList();
    editor.library = entries.flatMap(([name, text]) => {
      try {
        return [{ name, group: JSON.parse(text) }];
      } catch {
        return [];
      }
    });
  } catch (e) {
    setStatus(`Couldn't read the group library: ${e.message ?? e}`);
  }
}

async function saveToLibrary(n) {
  const name = window.prompt('Save this group to the library as:', n.title);
  if (!name?.trim()) return;
  try {
    const entry = { ...structuredClone(n), title: n.title };
    delete entry.x;
    delete entry.y;
    await api.librarySave(name.trim(), JSON.stringify(entry, null, 2));
    await refreshLibrary();
    setStatus(`Saved "${name.trim()}" to the library: add it from the node menu (Library)`, true);
  } catch (e) {
    setStatus(`Couldn't save to the library: ${e.message ?? e}`);
  }
}

// ---- Transport ---------------------------------------------------------------

async function togglePlay() {
  try {
    if (playing) {
      await api.call('stop');
    } else {
      // A MIDI port that still can't be reached is worth saying again.
      midiError = null;
      clearTimeout(pushTimer);
      await pushGraph();
      await api.call('play');
    }
  } catch (e) {
    setStatus(`Couldn't ${playing ? 'stop' : 'play'}: ${e.message ?? e}`);
  }
  await pollStatus();
}

/** Plays a node's output once through the preview instrument; resolves to its length in seconds. */
async function audition(node, port) {
  try {
    // Make sure the engine has the latest edits first.
    if (pushTimer) {
      clearTimeout(pushTimer);
      await pushGraph();
    }
    const { seconds } = await api.call('audition', { node, port });
    return seconds;
  } catch (e) {
    setStatus(`Can't play that: ${e.message ?? e}`);
    return null;
  }
}

/** What is on one of a node's outputs: { text, view } or { error }. */
async function probe(node, port) {
  try {
    return await api.call('probe', { node, port });
  } catch (e) {
    return { error: String(e.message ?? e) };
  }
}

async function seek(tick) {
  const wasPlaying = playing;
  if (wasPlaying) await api.call('stop');
  await api.call('set_cursor', { tick });
  if (wasPlaying) await api.call('play');
  await pollStatus();
}

async function setLoop(m) {
  await api.call('set_loop', { mode: m, section: editor.focus ?? 0 });
}

function showPlaying(isPlaying) {
  playing = isPlaying;
  const b = $('btn-play');
  b.classList.toggle('playing', playing);
  setText(b.querySelector('.icon'), playing ? '■' : '▶');
  setText(b.querySelector('.label'), playing ? 'Stop' : 'Play');
}

let polling = false;
let solveGeneration = null;
let previewKey = null;
let lastSalt = null;
/** The MIDI error last shown, so that each is shown once and not over every later message. */
let midiError = null;
/** Polls failed in a row. */
let missedPolls = 0;

// ---- Randomness ---------------------------------------------------------------
// The project can lock randomness (every playback the same, from the project's seed) or
// leave it fresh (something new on every Play). 🎲 rerolls either way.

/** Tells the engine the project's random lock (after loading, undo or redo). */
async function syncRandom() {
  const r = editor.doc.random;
  await api.call('set_random', r?.lock ? { lock: true, seed: r.seed } : { lock: false });
}

async function toggleProjectLock() {
  const lock = !editor.doc.random?.lock;
  // Locking keeps the current salt (what was just heard) as the project's seed.
  const { seed } = await api.call('set_random', { lock });
  if (lock) editor.doc.random = { lock: true, seed };
  else delete editor.doc.random;
  onChange({ graph: false });
  setStatus(lock ? 'Randomness locked: every playback is now the same' : 'Randomness fresh: every Play is new', true);
  await pollStatus();
}

async function rerollProject() {
  const { seed } = await api.call('reroll');
  if (editor.doc.random?.lock) {
    editor.doc.random.seed = seed;
    onChange({ graph: false });
  }
  setStatus(playing ? 'Rerolled: something new from the next pass' : 'Rerolled: the previews show what Play will play', true);
  await pollStatus();
}

function showRandom(s) {
  const b = $('btn-random-lock');
  b.classList.toggle('on', !!s.randomLocked);
  setText(b, s.randomLocked ? '🔒 Locked' : '🔓 Fresh');
  b.title = s.randomLocked
    ? 'Randomness is locked: every playback is the same. Click to make each Play fresh.'
    : 'Random nodes play something new on every Play. Click to lock the whole song as it is now.';
}
/** While following MIDI clock, the BPM box shows the clock's tempo and can't be edited. */
function showClockTempo(s) {
  const box = $('bpm');
  if (s.clockIn) {
    box.disabled = true;
    box.title = 'Following MIDI clock';
    if (s.clockBpm != null) box.value = Math.round(s.clockBpm * 10) / 10;
  } else if (box.disabled) {
    box.disabled = false;
    box.title = '';
    box.value = editor.doc.bpm ?? 110;
  }
}

async function pollStatus() {
  if (polling) return;
  polling = true;
  try {
    const s = await api.call('status');
    status = s;
    showPlaying(s.playing);
    const sections = editor.doc.arrangement.sections;
    const sec = s.section != null ? sections[s.section] : null;
    setText($('position'), `${s.bar}.${s.beat}`);
    setText($('section-name'), sec ? sec.name : '');
    $('section-name').hidden = !sec;
    $('position').title = s.tempo !== s.bpm ? `Tempo now ${s.tempo} bpm` : '';
    showClockTempo(s);
    // Previews show what's playing, so their playheads move whenever something plays.
    editor.setPlayhead(s.playing ? s.tick : null);
    timeline.setStatus(s);
    showCueBar(s);
    showGameBar(s.gameParams);
    showRandom(s);
    editor.setCapture(s.capture);
    if (s.captureReady) await takeCaptures();
    const message = s.capture?.message ?? null;
    if (message && message !== captureMessage) setStatus(message);
    captureMessage = message;
    setText($('live-delay'), `In Perform mode, notes played in sound ${s.liveDelay} ms later (plus the audio buffer).`);
    // New previews when they'd show something else: a background counterpoint solve
    // finished, the playhead moved into another block, section or lap, or the salt changed.
    const solved = s.solveGeneration !== solveGeneration;
    const moved = s.previewKey !== previewKey;
    const salted = s.salt !== lastSalt;
    const first = previewKey === null;
    solveGeneration = s.solveGeneration;
    previewKey = s.previewKey;
    lastSalt = s.salt;
    if (!first && (solved || moved)) editor.setReport(await api.call('report'));
    if (!first && (solved || salted)) scheduleSong();
    if (s.midiError && s.midiError !== midiError) setStatus(s.midiError);
    midiError = s.midiError ?? null;
    const audio = $('audio-status');
    if (s.audioError) {
      setText(audio, `Audio: ${s.audioError}`);
      audio.classList.add('error');
    } else if (s.audio) {
      setText(audio, `Audio: ${s.audio}`);
      audio.classList.remove('error');
    }
    missedPolls = 0;
  } catch (e) {
    // One missed poll doesn't matter; a second of them does.
    missedPolls += 1;
    if (missedPolls === 16) setStatus(`The engine isn't answering: ${e.message ?? e}`);
  } finally {
    polling = false;
  }
}

// ---- Compose and Perform -------------------------------------------------------

async function setMode(m) {
  mode = m;
  document.body.classList.toggle('perform', m === 'perform');
  for (const b of document.querySelectorAll('#mode button')) b.classList.toggle('on', b.dataset.mode === m);
  try {
    localStorage.setItem(MODE_KEY, m);
  } catch {
    /* ignore */
  }
  // Perform gives the canvas the room; Compose brings back the inspector as it was.
  inspector.setCollapsed(m === 'perform' || inspector.savedCollapsed(), false);
  if (m === 'perform') {
    // Perform loops one section at a time; cue the next one with the buttons or 1-9.
    const start = editor.focus ?? (status?.section ?? 0);
    // States already do.
    if (editor.doc.arrangement.sections.length && editor.doc.arrangement.mode !== 'states') await api.call('cue', { section: start });
  } else {
    await setLoop(timeline.loop);
  }
  // Perform mode plays the MIDI in nodes, with the short live lookahead.
  await api.call('set_mode', { perform: m === 'perform' });
  await pushGraph();
  requestAnimationFrame(() => editor.updateWires());
}

/** The cue buttons shown, to rebuild them only when they change. */
let cueKey = null;

/** What the cue buttons go to: the project's states, or in Perform mode a song's sections. */
function cueTargets(s) {
  const { mode: arrangement, sections } = editor.doc.arrangement;
  if (arrangement === 'states') {
    return s.states.map((name) => {
      const section = sections.find((x) => sameName(x.name, name));
      return { name, title: section ? `${enterText(section, sections)}.` : '' };
    });
  }
  if (mode !== 'perform') return [];
  return sections.map((x) => ({ name: x.name, title: `${x.bars} bars. Plays from the next bar line and loops.` }));
}

function showCueBar(s) {
  const bar = $('cue-bar');
  const targets = cueTargets(s);
  const key = JSON.stringify([mode, targets]);
  if (key !== cueKey) {
    cueKey = key;
    bar.hidden = !targets.length && mode !== 'perform';
    if (targets.length) {
      const states = editor.doc.arrangement.mode === 'states';
      bar.replaceChildren(el('span', { class: 'cue-label' }, states ? 'State' : 'Cue'), ...targets.map((t, i) => el('button', {
        class: 'cue',
        dataset: { i },
        title: `${t.name}${mode === 'perform' && i < 9 ? ` (key ${i + 1})` : ''}: ${t.title}`,
        onclick: () => cue(i),
      }, mode === 'perform' ? el('small', {}, i < 9 ? String(i + 1) : '') : null, t.name)));
    } else {
      bar.replaceChildren(el('span', { class: 'cue-empty' }, 'Add sections in Compose mode to cue them here. Edits wait for the next bar line while performing.'));
    }
  }
  const { mode: arrangement, sections } = editor.doc.arrangement;
  const states = arrangement === 'states';
  const cued = s.cued != null ? sections[s.cued] : null;
  for (const b of bar.querySelectorAll('.cue')) {
    const i = Number(b.dataset.i);
    const { name } = targets[i] ?? {};
    if (name === undefined) continue;
    b.classList.toggle('current', states ? !!s.state && sameName(s.state, name) : s.section === i && (s.playing || s.loop === i));
    b.classList.toggle('cued', states ? !!cued && sameName(cued.name, name) : s.cued === i);
  }
}

/** Goes to a state, or cues a section, by its button's number. */
async function cue(i) {
  const target = status && cueTargets(status)[i];
  if (!target) return;
  if (editor.doc.arrangement.mode === 'states') await api.call('request_state', { name: target.name });
  else await api.call('cue', { section: i });
  await pollStatus();
}

// ---- Game parameters -------------------------------------------------------------
// A slider for each value a game would set, while the project has any. The values are part
// of the project, but moving one doesn't recompile it.

let gameNames = [];
/** Values still to send to the engine, by name: only the latest of each matters. */
const gameWaiting = new Map();
let gameSending = false;

/** As the engine compares names. */
const sameName = (a, b) => a.trim().toLowerCase() === b.trim().toLowerCase();

function gameValue(name) {
  const key = Object.keys(editor.doc.game ?? {}).find((k) => sameName(k, name));
  return key === undefined ? 0 : Number(editor.doc.game[key]) || 0;
}

function showGameBar(params) {
  const bar = $('game-bar');
  const names = params.map((p) => p.name);
  // The sliders stay in place while one is dragged, unless there are others.
  if (JSON.stringify(names) !== JSON.stringify(gameNames)) {
    gameNames = names;
    bar.hidden = !names.length;
    bar.replaceChildren(
      el('span', { class: 'cue-label', title: 'What a game playing this project would set' }, 'Game'),
      ...names.map((name) => el('label', { class: 'game-param' },
        el('span', {}, name),
        el('input', { type: 'range', min: 0, max: 1, step: 0.01, oninput: (e) => setGameValue(name, Number(e.target.value)) }),
        sliderValue({
          min: 0, max: 1, step: 0.01, value: gameValue(name), format: (v) => v.toFixed(2), set: (v) => setGameValue(name, v),
        }))),
    );
  }
  bar.querySelectorAll('.game-param').forEach((label, i) => {
    const value = gameValue(names[i]);
    const input = label.querySelector('input[type=range]');
    if (Number(input.value) !== value) input.value = value;
    label.querySelector('.slider-value').show(value);
  });
}

async function setGameValue(name, value) {
  // Values of parameters that are gone go too.
  editor.doc.game = Object.fromEntries(gameNames.map((n) => [n, n === name ? value : gameValue(n)]));
  onChange({ graph: false });
  gameWaiting.set(name, value);
  if (gameSending) return;
  gameSending = true;
  try {
    while (gameWaiting.size) {
      const [next, v] = gameWaiting.entries().next().value;
      gameWaiting.delete(next);
      await api.call('set_param', { name: next, value: v });
    }
    scheduleSong();
  } catch (e) {
    setStatus(`Engine error: ${e.message ?? e}`);
  } finally {
    gameSending = false;
  }
}

// ---- AI agents ------------------------------------------------------------------
// Agents (through componium-cli mcp) read the open patch and send it back changed, naming the
// revision they started from, so that they can't undo what the user did meanwhile.

const agents = { on: false, text: null, revision: 0 };
/** What the user is in the middle of: a button held down, and when they last typed in a field. */
const busy = { held: false, typed: -Infinity };

function watchUser() {
  const held = (e) => { busy.held = e.buttons !== 0; };
  for (const type of ['pointerdown', 'pointermove', 'pointerup', 'pointercancel']) window.addEventListener(type, held, true);
  for (const type of ['keydown', 'input']) {
    window.addEventListener(type, (e) => { if (isTyping(e)) busy.typed = performance.now(); }, true);
  }
}

/** Waits until the user isn't `doing()` something. */
async function userDone(doing, deadline) {
  while (doing()) {
    if (Date.now() > deadline) throw new Error('the user is in the middle of a change: try again in a moment');
    await new Promise((r) => setTimeout(r, 50));
  }
}

/** Waits for the user to finish a drag or a word, then keeps what is typed in a field. */
async function userPauses(deadline) {
  await userDone(() => busy.held || performance.now() - busy.typed < 1500, deadline);
  // The new document replaces the fields. Leaving one sets its value.
  const field = document.activeElement;
  if (field && isTyping({ target: field })) field.blur();
}

function docRevision() {
  const text = JSON.stringify(editor.doc);
  if (text !== agents.text) {
    agents.text = text;
    agents.revision += 1;
  }
  return agents.revision;
}

async function answerAgent(command, args, deadline) {
  if (command === 'document') return { revision: docRevision(), name: baseName(filePath), doc: editor.doc };
  if (command === 'set_param') {
    const name = gameNames.find((n) => sameName(n, args.name));
    if (!name) throw new Error(`no game parameter '${args.name}'${gameNames.length ? `, only ${gameNames.join(', ')}` : ': the patch has none'}`);
    // Not in the middle of a drag, which would become two undo steps.
    await userDone(() => busy.held, deadline);
    await setGameValue(name, args.value);
    setStatus(`An AI agent set ${name} to ${args.value}`, true);
    return null;
  }
  if (command !== 'replace_document') throw new Error(`unknown request '${command}'`);
  await userPauses(deadline);
  // Whoever asked has been told that it failed.
  if (Date.now() > deadline) throw new Error('too late');
  if (args.revision !== docRevision()) return { replaced: false };
  // A step of its own, whatever was changed just before or after.
  history.last = 0;
  showDoc(args.doc);
  recordHistory();
  history.last = 0;
  clearTimeout(pushTimer);
  await pushGraph();
  setStatus(`An AI agent made ${args.label} (undo with Ctrl+Z)`, true);
  return { replaced: true };
}

async function setAgents(on) {
  try {
    await api.setAgentAccess(on);
    agents.on = on;
  } catch (e) {
    agents.on = false;
    setStatus(`Couldn't let agents in: ${e.message ?? e}`);
  }
  $('agents-item')?.setAttribute('aria-checked', agents.on);
}

async function toggleAgents() {
  await setAgents(!agents.on);
  try {
    localStorage.setItem(AGENTS_KEY, agents.on ? '1' : '0');
  } catch {
    /* storage unavailable: applies until the app closes */
  }
  if (agents.on) setStatus('AI agents on this computer can now read and edit the open patch', true);
  else setStatus('AI agents can no longer reach the open patch', true);
}

async function startAgents() {
  watchUser();
  await api.onAgentRequest(answerAgent);
  let on = false;
  try {
    on = localStorage.getItem(AGENTS_KEY) === '1';
  } catch {
    /* off, as at first */
  }
  if (on) await setAgents(true);
}

// ---- Files and export -----------------------------------------------------------

async function save(saveAs) {
  try {
    const contents = await api.call('project_text', editor.doc);
    const path = await api.saveProject(contents, saveAs || !api.inApp ? null : filePath);
    if (!path) return;
    filePath = path;
    dirty = false;
    updateTitle();
    autosave();
    setStatus(`Saved ${baseName(path)}`, true);
  } catch (e) {
    setStatus(String(e));
  }
}

/** Bars to render: the whole arrangement, or (without one) ask. */
function exportBars() {
  if (editor.doc.arrangement.sections.length) return 8;
  const answer = window.prompt('No arrangement yet. How many bars to render?', '8');
  if (answer === null) return null;
  return Math.max(1, Math.min(256, Math.round(Number(answer)) || 8));
}

async function exportFile(kind) {
  const bars = exportBars();
  if (bars === null) return;
  const what = editor.doc.arrangement.sections.length ? 'the song' : `${bars} bars`;
  try {
    setStatus(`Rendering ${what}…`, true);
    clearTimeout(pushTimer);
    await pushGraph();
    const path = kind === 'midi' ? await api.exportMidi(bars) : await api.exportWav(bars);
    setStatus(path ? `Exported ${baseName(path)}` : 'Export cancelled', true);
  } catch (e) {
    setStatus(`Export failed: ${e.message ?? e}`);
  }
}

async function open() {
  if (!confirmDiscard()) return;
  try {
    const result = await api.openProject();
    if (!result) return;
    const [path, contents] = result;
    await load(JSON.parse(contents), path);
    setStatus(`Opened ${baseName(path)}`, true);
  } catch (e) {
    setStatus(`Couldn't open: ${e.message ?? e}`);
  }
}

/** Fills a dropdown menu. Entries are `[title, description, action, shortcut, toggleId]`, or `null` for a separator. */
function menuItems(menu, items) {
  return items.map((item) => {
    if (item === null) return el('hr');
    const [title, description, action, shortcut, id] = item;
    // Items with an id can be on or off.
    const toggle = id ? { id, role: 'menuitemcheckbox', 'aria-checked': 'false' } : {};
    const b = el('button', { class: 'menu-item', ...toggle },
      el('span', { class: 'mi-title' }, title),
      shortcut ? el('kbd', {}, shortcut) : null,
      description ? el('small', {}, description) : null);
    b.addEventListener('click', (e) => {
      e.stopPropagation();
      menu.hidden = true;
      action();
    });
    return b;
  });
}

/** Fills the examples dialog; returns a function that opens it. */
function examplesDialog(examples) {
  const dialog = $('examples-dialog');
  const list = $('examples-list');
  list.replaceChildren(...examples.map((ex) => el('button', {
    class: 'example',
    onclick: async () => {
      if (!confirmDiscard()) return;
      dialog.close();
      await load(structuredClone(ex.doc));
      setStatus(`Loaded example: ${ex.name}`, true);
    },
  }, el('strong', {}, ex.name), el('span', {}, ex.description))));
  $('examples-close').addEventListener('click', () => dialog.close());
  // A click on the backdrop (outside the body) closes it.
  dialog.addEventListener('click', (e) => { if (e.target === dialog) dialog.close(); });
  dialog.addEventListener('close', () => $('canvas').focus());
  return () => {
    dialog.showModal();
    list.scrollTop = 0;
    list.querySelector('button')?.focus();
  };
}

/** A toolbar button that toggles a dropdown; `items` (see `menuItems`) fills it, otherwise its markup stays. */
function dropdown(buttonId, menuId, items) {
  const menu = $(menuId);
  if (items) menu.replaceChildren(...menuItems(menu, items));
  // Clicks on fields inside the menu (a select) shouldn't close it.
  menu.addEventListener('click', (e) => e.stopPropagation());
  $(buttonId).addEventListener('click', (e) => {
    e.stopPropagation();
    for (const m of document.querySelectorAll('.dropdown')) if (m !== menu) m.hidden = true;
    menu.hidden = !menu.hidden;
  });
}

async function newProject(template) {
  if (!confirmDiscard()) return;
  const bpm = Number($('bpm').value) || 110;
  await load(template ? await songTemplate(bpm) : { version: 2, bpm, nodes: [], wires: [] });
  setStatus(template ? 'New song from the template: four parts, each a group you can open' : 'New empty patch', true);
}

async function init() {
  const [specs, EXAMPLES] = await Promise.all([api.call('specs'), loadExamples()]);
  editor = new Editor({
    canvas: $('canvas'),
    world: $('world'),
    nodesEl: $('nodes'),
    wiresEl: $('wires'),
    crumbsEl: $('crumbs'),
    addMenu: $('add-menu'),
    addSearch: $('add-search'),
    addList: $('add-list'),
    emptyHint: $('empty-hint'),
    specs,
    onChange,
    onLibrarySave: saveToLibrary,
    onAudition: audition,
    onProbe: probe,
    onSelect: (flats) => timeline?.setHighlight(flats),
    onCaptureSeed: (node) => api.call('capture_seed', { node }).then((r) => r.seed).catch(() => null),
    onCapture: toggleCapture,
  });
  inspector = new Inspector({ root: $('inspector'), editor, onLibrarySave: saveToLibrary });
  editor.inspector = inspector;
  timeline = new Timeline({
    root: $('timeline'),
    getDoc: () => editor.doc,
    onChange: () => onChange({ graph: true }),
    onFocus: (i) => setFocus(i),
    onSeek: seek,
    onLoop: setLoop,
    onSectionEdit: (on) => editor.setSectionEdit(on),
  });

  dropdown('btn-file', 'file-menu', [
    ['New song', 'Drums, bass, pads and lead as groups, with an arrangement', () => newProject(true)],
    ['New empty patch', null, () => newProject(false)],
    ['Examples…', 'Patches that show what the nodes can do', examplesDialog(EXAMPLES)],
    null,
    ['Open…', null, open, 'Ctrl+O'],
    ['Save', null, () => save(false), 'Ctrl+S'],
    ['Save as…', null, () => save(true), 'Ctrl+Shift+S'],
    null,
    ['Tidy up', 'Lays out the open patch or group in rows, from left to right', tidyUp, 'Ctrl+L'],
    null,
    ['Export WAV audio…', 'The built-in instruments, rendered faster than real time', () => exportFile('wav')],
    ['Export MIDI file…', 'One track per part, with tempo changes', () => exportFile('midi')],
    ...(api.inApp ? [
      null,
      ['Let AI agents edit this patch', 'Agents on this computer (componium-cli mcp) can read, change and play it. Each change is one undo step', toggleAgents, null, 'agents-item'],
    ] : []),
  ]);
  dropdown('btn-midi', 'midi-menu');
  document.addEventListener('click', () => {
    for (const m of document.querySelectorAll('.dropdown')) m.hidden = true;
  });

  await refreshPorts();
  await sendLiveLookahead();
  await refreshLibrary();

  let saved = null;
  try {
    saved = JSON.parse(localStorage.getItem(AUTOSAVE_KEY) ?? 'null');
  } catch {
    saved = null;
  }
  if (saved?.doc) await load(saved.doc, saved.path ?? null, !!saved.dirty);
  else await load(structuredClone(EXAMPLES.find((e) => e.name === 'Full song')?.doc ?? EXAMPLES[0].doc));

  $('btn-play').addEventListener('click', togglePlay);
  $('btn-ports').addEventListener('click', refreshPorts);
  $('btn-random-lock').addEventListener('click', toggleProjectLock);
  $('btn-reroll').addEventListener('click', rerollProject);
  $('btn-undo').addEventListener('click', () => undoRedo(false));
  $('btn-redo').addEventListener('click', () => undoRedo(true));
  for (const b of document.querySelectorAll('#mode button')) b.addEventListener('click', () => setMode(b.dataset.mode));
  $('bpm').addEventListener('change', async () => {
    const bpm = Math.min(400, Math.max(20, Number($('bpm').value) || 110));
    editor.doc.bpm = bpm;
    onChange({ graph: false });
    await sendBpm(bpm);
  });
  $('clock-port').addEventListener('change', async () => {
    const port = $('clock-port').value;
    editor.doc.clockPort = port || undefined;
    showClock();
    onChange({ graph: false });
    await sendClockPort(port);
  });
  $('clock-in-port').addEventListener('change', async () => {
    const port = $('clock-in-port').value;
    await followClock(port);
    editor.doc.clockInPort = $('clock-in-port').value || undefined;
    showClock();
    onChange({ graph: false });
  });
  $('note-in-port').addEventListener('change', async () => {
    await playFrom($('note-in-port').value);
    editor.doc.noteInPort = $('note-in-port').value || undefined;
    showClock();
    onChange({ graph: false });
  });
  $('live-lookahead').addEventListener('change', async () => {
    const ms = Math.max(5, Math.min(150, Math.round(Number($('live-lookahead').value) || 20)));
    try {
      localStorage.setItem(LIVE_KEY, String(ms));
    } catch {
      /* storage unavailable: applies until the app closes */
    }
    await sendLiveLookahead();
  });

  document.addEventListener('keydown', (e) => {
    // The examples dialog handles its own keys (Esc closes it).
    if ($('examples-dialog').open) return;
    const mod = e.ctrlKey || e.metaKey;
    const key = e.key.toLowerCase();
    if (mod && key === 's') {
      e.preventDefault();
      save(e.shiftKey);
    } else if (mod && key === 'o') {
      e.preventDefault();
      open();
    } else if (mod && key === 'l' && !isTyping(e)) {
      e.preventDefault();
      tidyUp();
    } else if (mod && (key === 'z' || key === 'y') && !isTyping(e)) {
      e.preventDefault();
      undoRedo(key === 'y' || e.shiftKey);
    } else if (e.key === ' ' && !isTyping(e) && $('add-menu').hidden) {
      e.preventDefault();
      togglePlay();
    } else if (!mod && key === 'i' && !isTyping(e) && $('add-menu').hidden) {
      inspector.setCollapsed(!inspector.collapsed, true);
    } else if (mode === 'perform' && !mod && !isTyping(e) && /^[1-9]$/.test(e.key)) {
      const i = Number(e.key) - 1;
      cue(i);
    }
  });

  let savedMode = 'compose';
  try {
    savedMode = localStorage.getItem(MODE_KEY) ?? 'compose';
  } catch {
    /* ignore */
  }
  await setMode(savedMode === 'perform' ? 'perform' : 'compose');
  setInterval(pollStatus, 60);
  await startAgents();
  $('canvas').focus();
}

init().catch((e) => {
  setStatus(`Startup failed: ${e.message ?? e}`);
  console.error(e);
});
