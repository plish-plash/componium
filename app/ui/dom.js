// Small helpers for building DOM and SVG elements.

const SVG = 'http://www.w3.org/2000/svg';

export function el(tag, attrs = {}, ...children) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k === 'class') e.className = v;
    else if (k === 'dataset') Object.assign(e.dataset, v);
    else if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (v !== undefined && v !== null) e.setAttribute(k, v);
  }
  for (const c of children) if (c != null) e.append(c);
  return e;
}

export function svg(tag, attrs = {}) {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  return e;
}

/**
 * Sets an element's text, only if it changes. Use it for anything refreshed on a timer:
 * setting `textContent` replaces the text node even when the text is the same, and WebKit
 * drops a click if the node that was pressed is gone by the time the button comes up.
 */
export function setText(e, text) {
  if (e.textContent !== text) e.textContent = text;
}

/** The number in typed text ("0.5", "1.2k", "-6 dB", or a decimal comma), or null. */
function parseNumber(text) {
  const m = /^\s*([+-]?(?:\d+(?:[.,]\d*)?|[.,]\d+))\s*(k?)/i.exec(text.replace('\u2212', '-'));
  return m ? Number(m[1].replace(',', '.')) * (m[2] ? 1000 : 1) : null;
}

/**
 * The value beside a slider, which can be clicked and typed over. Enter or leaving the box
 * sets it, within the range and on the step (if any); Escape, or text that isn't a number,
 * puts the old value back. `format` is how it reads when not being edited, and `set` gets
 * a new value. Show one set elsewhere with `box.show(value)`.
 */
export function sliderValue({ min, max, step, value, format, set }) {
  const tidy = (v) => Number(v.toPrecision(10)); // no 0.30000000000000004
  let editing = false;
  const box = el('input', {
    type: 'text', class: 'slider-value', spellcheck: 'false', autocomplete: 'off', title: `Click to type a value, ${min} to ${max}`,
  });
  const text = () => String(tidy(value));
  box.show = (v) => {
    value = v;
    if (!editing && box.value !== format(v)) box.value = format(v);
  };
  box.addEventListener('focus', () => {
    editing = true;
    box.value = text();
    box.select();
  });
  // The press focuses the box and selects its text; the release would place the caret.
  box.addEventListener('mouseup', (e) => {
    if (box.dataset.fresh) e.preventDefault();
    delete box.dataset.fresh;
  });
  box.addEventListener('mousedown', () => { if (document.activeElement !== box) box.dataset.fresh = '1'; });
  box.addEventListener('blur', () => {
    editing = false;
    let v = box.value === text() ? null : parseNumber(box.value);
    if (v != null) {
      if (step) v = min + Math.round((v - min) / step) * step;
      v = tidy(Math.min(max, Math.max(min, v)));
    }
    const changed = v != null && v !== value;
    box.show(changed ? v : value);
    if (changed) set(v);
  });
  box.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') box.value = text();
    if (e.key === 'Escape' || e.key === 'Enter') box.blur();
  });
  box.show(value);
  return box;
}
