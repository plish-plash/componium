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
