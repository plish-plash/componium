// The bundled patches in ./patches: the examples (listed in index.json, in menu order) and
// the song template. Each is an ordinary project file, so it also opens with File › Open
// and renders with the engine's `render` example.

async function fetchJson(path) {
  const res = await fetch(path);
  if (!res.ok) throw new Error(`couldn't load ${path} (${res.status})`);
  return res.json();
}

/** The examples, in menu order: [{ name, description, doc }]. */
export async function loadExamples() {
  const index = await fetchJson('patches/index.json');
  return Promise.all(index.map(async ({ name, description, file }) => ({ name, description, doc: await fetchJson(`patches/${file}`) })));
}

/** New ▸ Song: four parts as groups, and a short arrangement to build on. */
export async function songTemplate(bpm = 110) {
  return { ...(await fetchJson('patches/song-template.componium')), bpm };
}
