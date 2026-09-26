// Generates `catalog_icon_data.rs` from the reference sidebar HTML.
//
// Every `<div class="cat-icon">` SVG is flattened into stroked polylines (plus
// solid dots for filled circles) in the source 24x24 viewBox, so the Rust side
// can paint them with plain egui primitives and no SVG dependency.
//
// Usage: node gen_catalog_icons.js <reference-sidebar.html> [output.rs]

const fs = require('fs');
const path = require('path');

const HTML = process.argv[2];
const OUT =
  process.argv[3] ||
  path.join(__dirname, '..', '..', 'crates', 'sh3d-app', 'src', 'catalog_icon_data.rs');

if (!HTML) {
  console.error('usage: node gen_catalog_icons.js <reference-sidebar.html> [output.rs]');
  process.exit(2);
}

const CURVE_STEPS = 8;
const ARC_STEPS = 10;
const CIRCLE_STEPS = 20;

const html = fs.readFileSync(HTML, 'utf8');

// ---------------------------------------------------------------- SVG parsing

function attrs(tag) {
  const out = {};
  for (const m of tag.matchAll(/([\w-]+)\s*=\s*"([^"]*)"/g)) out[m[1]] = m[2];
  return out;
}
const num = (v, d = 0) => (v === undefined || v === '' ? d : parseFloat(v));

function isFilled(a) {
  const f = a.fill;
  return f !== undefined && f !== 'none' && f !== 'transparent';
}

function circlePoints(cx, cy, rx, ry, steps) {
  const pts = [];
  for (let i = 0; i <= steps; i++) {
    const t = (i / steps) * Math.PI * 2;
    pts.push([cx + rx * Math.cos(t), cy + ry * Math.sin(t)]);
  }
  return pts;
}

function roundedRect(x, y, w, h, rx, ry) {
  if (!(rx > 0.05) && !(ry > 0.05)) {
    return [[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]];
  }
  rx = Math.min(rx || ry, w / 2);
  ry = Math.min(ry || rx, h / 2);
  const steps = 4;
  const pts = [];
  const corner = (cx, cy, a0, a1) => {
    for (let i = 0; i <= steps; i++) {
      const t = a0 + ((a1 - a0) * i) / steps;
      pts.push([cx + rx * Math.cos(t), cy + ry * Math.sin(t)]);
    }
  };
  pts.push([x + rx, y]);
  pts.push([x + w - rx, y]);
  corner(x + w - rx, y + ry, -Math.PI / 2, 0);
  pts.push([x + w, y + h - ry]);
  corner(x + w - rx, y + h - ry, 0, Math.PI / 2);
  pts.push([x + rx, y + h]);
  corner(x + rx, y + h - ry, Math.PI / 2, Math.PI);
  pts.push([x, y + ry]);
  corner(x + rx, y + ry, Math.PI, Math.PI * 1.5);
  return pts;
}

function parsePoints(text) {
  const nums = (text.match(/-?\d*\.?\d+(?:e-?\d+)?/g) || []).map(Number);
  const pts = [];
  for (let i = 0; i + 1 < nums.length; i += 2) pts.push([nums[i], nums[i + 1]]);
  return pts;
}

// Full SVG path grammar -> flattened polylines.
function parsePath(d) {
  const tokens = d.match(/[MmLlHhVvCcSsQqTtAaZz]|-?\d*\.?\d+(?:e-?\d+)?/g) || [];
  const polys = [];
  let cur = null;
  let x = 0, y = 0, sx = 0, sy = 0;
  let prevCubic = null, prevQuad = null;
  let i = 0, cmd = null;

  const n = () => parseFloat(tokens[i++]);
  const push = (px, py) => {
    if (!cur) { cur = [[x, y]]; polys.push(cur); }
    cur.push([px, py]);
  };
  const start = (px, py) => { cur = null; x = px; y = py; sx = px; sy = py; };

  const cubic = (x1, y1, x2, y2, ex, ey) => {
    for (let s = 1; s <= CURVE_STEPS; s++) {
      const t = s / CURVE_STEPS, u = 1 - t;
      push(
        u * u * u * x + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t * t * t * ex,
        u * u * u * y + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t * t * t * ey,
      );
    }
    prevCubic = [x2, y2];
    prevQuad = null;
    x = ex; y = ey;
  };
  const quad = (x1, y1, ex, ey) => {
    for (let s = 1; s <= CURVE_STEPS; s++) {
      const t = s / CURVE_STEPS, u = 1 - t;
      push(u * u * x + 2 * u * t * x1 + t * t * ex, u * u * y + 2 * u * t * y1 + t * t * ey);
    }
    prevQuad = [x1, y1];
    prevCubic = null;
    x = ex; y = ey;
  };
  const arc = (rx, ry, rot, large, sweep, ex, ey) => {
    if (rx === 0 || ry === 0 || (x === ex && y === ey)) { push(ex, ey); x = ex; y = ey; return; }
    rx = Math.abs(rx); ry = Math.abs(ry);
    const phi = (rot * Math.PI) / 180;
    const cos = Math.cos(phi), sin = Math.sin(phi);
    const dx2 = (x - ex) / 2, dy2 = (y - ey) / 2;
    const x1 = cos * dx2 + sin * dy2;
    const y1 = -sin * dx2 + cos * dy2;
    let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if (lambda > 1) { const s = Math.sqrt(lambda); rx *= s; ry *= s; }
    const sign = large !== sweep ? 1 : -1;
    const numer = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
    const denom = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    const co = sign * Math.sqrt(Math.max(0, numer / denom));
    const cx1 = (co * rx * y1) / ry;
    const cy1 = (-co * ry * x1) / rx;
    const cx = cos * cx1 - sin * cy1 + (x + ex) / 2;
    const cy = sin * cx1 + cos * cy1 + (y + ey) / 2;
    const ang = (ux, uy, vx, vy) => {
      const dot = ux * vx + uy * vy;
      const len = Math.hypot(ux, uy) * Math.hypot(vx, vy);
      let a = Math.acos(Math.min(1, Math.max(-1, dot / len)));
      if (ux * vy - uy * vx < 0) a = -a;
      return a;
    };
    const theta = ang(1, 0, (x1 - cx1) / rx, (y1 - cy1) / ry);
    let delta = ang((x1 - cx1) / rx, (y1 - cy1) / ry, (-x1 - cx1) / rx, (-y1 - cy1) / ry);
    if (!sweep && delta > 0) delta -= 2 * Math.PI;
    if (sweep && delta < 0) delta += 2 * Math.PI;
    for (let s = 1; s <= ARC_STEPS; s++) {
      const t = theta + (delta * s) / ARC_STEPS;
      push(
        cos * rx * Math.cos(t) - sin * ry * Math.sin(t) + cx,
        sin * rx * Math.cos(t) + cos * ry * Math.sin(t) + cy,
      );
    }
    prevCubic = null; prevQuad = null;
    x = ex; y = ey;
  };

  while (i < tokens.length) {
    if (/[A-Za-z]/.test(tokens[i])) cmd = tokens[i++];
    else if (cmd === 'M') cmd = 'L';
    else if (cmd === 'm') cmd = 'l';
    switch (cmd) {
      case 'M': { const a = n(), b = n(); start(a, b); break; }
      case 'm': { const a = x + n(), b = y + n(); start(a, b); break; }
      case 'L': { const a = n(), b = n(); push(a, b); x = a; y = b; break; }
      case 'l': { const a = x + n(), b = y + n(); push(a, b); x = a; y = b; break; }
      case 'H': { const a = n(); push(a, y); x = a; break; }
      case 'h': { const a = x + n(); push(a, y); x = a; break; }
      case 'V': { const b = n(); push(x, b); y = b; break; }
      case 'v': { const b = y + n(); push(x, b); y = b; break; }
      case 'C': { const a = n(), b = n(), c = n(), e = n(), f = n(), g = n(); cubic(a, b, c, e, f, g); break; }
      case 'c': { const a = x + n(), b = y + n(), c = x + n(), e = y + n(), f = x + n(), g = y + n(); cubic(a, b, c, e, f, g); break; }
      case 'S': { const c = n(), e = n(), f = n(), g = n(); const r = prevCubic || [x, y]; cubic(2 * x - r[0], 2 * y - r[1], c, e, f, g); break; }
      case 's': { const c = x + n(), e = y + n(), f = x + n(), g = y + n(); const r = prevCubic || [x, y]; cubic(2 * x - r[0], 2 * y - r[1], c, e, f, g); break; }
      case 'Q': { const a = n(), b = n(), e = n(), f = n(); quad(a, b, e, f); break; }
      case 'q': { const a = x + n(), b = y + n(), e = x + n(), f = y + n(); quad(a, b, e, f); break; }
      case 'T': { const e = n(), f = n(); const r = prevQuad || [x, y]; quad(2 * x - r[0], 2 * y - r[1], e, f); break; }
      case 't': { const e = x + n(), f = y + n(); const r = prevQuad || [x, y]; quad(2 * x - r[0], 2 * y - r[1], e, f); break; }
      case 'A': { const rx = n(), ry = n(), rot = n(), la = n(), sw = n(), e = n(), f = n(); arc(rx, ry, rot, la, sw, e, f); break; }
      case 'a': { const rx = n(), ry = n(), rot = n(), la = n(), sw = n(), e = x + n(), f = y + n(); arc(rx, ry, rot, la, sw, e, f); break; }
      case 'Z': case 'z': { push(sx, sy); x = sx; y = sy; cur = null; break; }
      default: i++;
    }
  }
  return polys.filter((p) => p.length > 1);
}

function flattenSvg(svg) {
  const strokes = [];
  const dots = [];
  for (const m of svg.matchAll(/<(rect|line|circle|ellipse|polygon|polyline|path)\b([^>]*)>/g)) {
    const a = attrs(m[2]);
    switch (m[1]) {
      case 'rect':
        strokes.push(roundedRect(num(a.x), num(a.y), num(a.width), num(a.height), num(a.rx), num(a.ry)));
        break;
      case 'line':
        strokes.push([[num(a.x1), num(a.y1)], [num(a.x2), num(a.y2)]]);
        break;
      case 'circle':
        if (isFilled(a)) dots.push([num(a.cx), num(a.cy), num(a.r)]);
        else strokes.push(circlePoints(num(a.cx), num(a.cy), num(a.r), num(a.r), CIRCLE_STEPS));
        break;
      case 'ellipse':
        strokes.push(circlePoints(num(a.cx), num(a.cy), num(a.rx), num(a.ry), CIRCLE_STEPS));
        break;
      case 'polygon': {
        const pts = parsePoints(a.points);
        if (pts.length) pts.push(pts[0]);
        strokes.push(pts);
        break;
      }
      case 'polyline':
        strokes.push(parsePoints(a.points));
        break;
      case 'path':
        for (const poly of parsePath(a.d)) strokes.push(poly);
        break;
    }
  }
  return { strokes: strokes.filter((s) => s.length > 1), dots };
}

// --------------------------------------------------------------- HTML walking

function sectionOf(start) {
  // Which sliding view the offset belongs to.
  const before = html.slice(0, start);
  const idx = before.lastIndexOf('class="sliding-view');
  if (idx < 0) return 'main';
  const id = before.slice(0, idx).match(/<div id="(\w+)"\s*$/);
  return id ? id[1] : 'main';
}

const viewTitle = {};
for (const m of html.matchAll(/<div id="(\w+)" class="sliding-view[^"]*">[\s\S]*?<span class="subcat-title">([^<]+)<\/span>/g)) {
  viewTitle[m[1]] = m[2];
}

const entries = [];
const re = /<div class="cat-icon">\s*(<svg[\s\S]*?<\/svg>)\s*<\/div>\s*<span class="cat-title">([^<]+)<\/span>/g;
let m;
while ((m = re.exec(html))) {
  entries.push({ view: sectionOf(m.index), title: m[2].trim(), svg: m[1] });
}

// ------------------------------------------------------------- Rust emission

const f2 = (v) => {
  const r = Math.round(v * 100) / 100;
  return Number.isInteger(r) ? `${r}.0` : `${r}`;
};
const ident = (view, title) =>
  (view === 'mainCategoryView' || view === 'main' ? 'CAT_' : 'SUB_') +
  (view === 'mainCategoryView' || view === 'main' ? '' : view.replace(/SubcatView$/, '').toUpperCase() + '_') +
  title
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .replace(/[^A-Za-z0-9]+/g, '_')
    .replace(/^_|_$/g, '')
    .toUpperCase();

let out = `//! Generated by \`rust/tools/catalog-icons/gen_catalog_icons.js\` from the
//! reference sidebar HTML — do not edit by hand.
//!
//! Each glyph is the source 24x24 SVG flattened into stroked polylines plus
//! solid dots, so it can be painted with plain egui primitives.

// Flattened curve coordinates occasionally land on 3.14 / 6.28, which are just
// positions in the 24x24 viewBox and not the maths constants.
#![allow(clippy::approx_constant)]

use super::catalog_icons::IconGlyph;

`;

const seen = new Map();
const decls = [];
for (const e of entries) {
  let name = ident(e.view, e.title);
  let suffix = 2;
  while (seen.has(name)) name = `${ident(e.view, e.title)}_${suffix++}`;
  seen.set(name, e);
  const { strokes, dots } = flattenSvg(e.svg);
  const strokeText = strokes
    .map((s) => `    &[${s.map(([px, py]) => `(${f2(px)}, ${f2(py)})`).join(', ')}],`)
    .join('\n');
  const dotText = dots.map(([cx, cy, r]) => `(${f2(cx)}, ${f2(cy)}, ${f2(r)})`).join(', ');
  decls.push(
    `/// ${e.title}\n` +
      `pub static ${name}: IconGlyph = IconGlyph {\n` +
      `  strokes: &[\n${strokeText}\n  ],\n` +
      `  dots: &[${dotText}],\n` +
      `};\n`,
  );
  e.rustName = name;
}
out += decls.join('\n');

fs.writeFileSync(OUT, out, 'utf8');

console.log('icons:', entries.length, '->', OUT);
console.log('run `cargo fmt -p sh3d-app` afterwards');
