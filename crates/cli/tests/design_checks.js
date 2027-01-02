// What every page and dialog of the dashboard must hold to, at any size, in light and dark (crates/cli/tests/browser.rs:
// every_page_and_dialog_fits_reads_and_holds_together_*). Each finding is a line; none, an empty list.
// (`root`: the page, document.body, or one open dialog.)
window.superciDesign = (root) => {
  const out = [], W = innerWidth;
  const seen = e => { if (!e.isConnected) return false; const s = getComputedStyle(e); if (s.visibility === 'hidden' || s.display === 'none' || +s.opacity === 0) return false; const r = e.getBoundingClientRect(); return r.width > 1 && r.height > 1 && !e.closest('[hidden],[aria-hidden="true"],dialog:not([open]),details:not([open])>:not(summary),template,.sr-only'); };
  const name = e => { let p = [], x = e; for (let i = 0; i < 3 && x && x !== document.body; i++, x = x.parentElement) p.push(x.tagName.toLowerCase() + (typeof x.className === 'string' && x.className.trim() ? '.' + x.className.trim().split(/\s+/).slice(0, 2).join('.') : '') + (x.id ? '#' + x.id : '')); return p.reverse().join('>') + ' "' + (e.innerText || e.getAttribute('aria-label') || '').trim().replace(/\s+/g, ' ').slice(0, 40) + '"'; };
  // 1. Nothing wider than the screen (a dialog: nothing wider than itself, and itself within the screen).
  if (root !== document.body) { const r = root.getBoundingClientRect(); if (r.left < -1 || r.right > W + 1 || root.scrollWidth > root.clientWidth + 1) out.push(`dialog wider than the screen or itself (${Math.round(r.width)} wide, holding ${root.scrollWidth})`) }
  else if (document.documentElement.scrollWidth > W + 1) {
    const wide = [...root.querySelectorAll('*')].filter(e => seen(e) && e.getBoundingClientRect().right > W + 1 && ![...e.children].some(c => c.getBoundingClientRect().right > W + 1) && !e.closest('[style*="overflow"],pre,.code-lines,.uc'));
    out.push(`wider than the screen (${document.documentElement.scrollWidth} > ${W}): ` + wide.slice(0, 3).map(name).join('; '));
  }
  // (Nor than the sidebar, which cuts off what it holds.)
  for (const side of root.querySelectorAll('.side')) {
    const edge = side.getBoundingClientRect().right + 1, over = e => e.getBoundingClientRect().right > edge;
    const wide = [...side.querySelectorAll('*')].filter(e => seen(e) && over(e) && ![...e.children].some(over));
    if (seen(side) && wide.length) out.push('wider than the sidebar: ' + wide.slice(0, 3).map(name).join('; '));
  }
  // 2. Text cut off: an element that clips what it holds, holding more than it shows, with no ellipsis to say so. A number
  // is whole even so: "#18…" is another run's.
  for (const e of root.querySelectorAll('*')) {
    if (!seen(e) || ![...e.childNodes].some(n => n.nodeType === 3 && n.textContent.trim())) continue;
    const s = getComputedStyle(e);
    const clips = ['hidden', 'clip'].includes(s.overflowX) || ['hidden', 'clip'].includes(s.overflow);
    if (clips && e.scrollWidth > e.clientWidth + 2 && s.textOverflow !== 'ellipsis') out.push('text cut off: ' + name(e));
    else if (clips && e.scrollWidth > e.clientWidth && /^[#$~<]*\d[\d.,:/ ]*$/.test(e.textContent.trim())) out.push('number cut off: ' + name(e));
  }
  // 3. Controls on top of each other.
  const ctl = [...root.querySelectorAll('a[href],button,input:not([type=hidden]),select,textarea,summary')].filter(e => seen(e) && !e.closest('dialog:not([open])'));
  const rect = ctl.map(e => e.getBoundingClientRect());
  for (let i = 0; i < ctl.length; i++) for (let j = i + 1; j < ctl.length; j++) {
    if (ctl[i].contains(ctl[j]) || ctl[j].contains(ctl[i])) continue;
    const a = rect[i], b = rect[j], w = Math.min(a.right, b.right) - Math.max(a.left, b.left), h = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
    if (w > 3 && h > 3) out.push('controls overlap: ' + name(ctl[i]) + ' and ' + name(ctl[j]));
  }
  // 4. Text readable against what is behind it (WCAG's ratio; 3:1, the least for any text).
  // (Any colour CSS can say, oklch() and color-mix() too, as the screen shows it: painted on one pixel and read.)
  const px = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
  const rgb = c => { px.clearRect(0, 0, 1, 1); px.fillStyle = '#000'; px.fillStyle = c; px.fillRect(0, 0, 1, 1); const [r, g, b, a] = px.getImageData(0, 0, 1, 1).data; return [r, g, b, a / 255]; };
  const lum = ([r, g, b]) => { const f = v => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4 }; return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b); };
  // (What is painted behind the text's middle: the element itself, then what lies under it there, as a sliding
  // pill under a selected tab.)
  const back = e => { const r = e.getBoundingClientRect(); const x0 = Math.min(Math.max(r.left + Math.min(r.width / 2, 12), 0), innerWidth - 1), y0 = Math.min(Math.max(r.top + r.height / 2, 0), innerHeight - 1);
    const own = rgb(getComputedStyle(e).backgroundColor); if (own[3] > 0.9 && getComputedStyle(e).backgroundImage === 'none') return own;
    const stack = (r.bottom > 0 && r.top < innerHeight) ? document.elementsFromPoint(x0, y0) : []; const from = stack.indexOf(e);
    // (A shape drawn behind it that takes no clicks, as a selected tab's pill, is left out of elementsFromPoint.)
    for (let x = e.parentElement, n = 0; x && n < 2; x = x.parentElement, n++) for (const c of x.children) { if (c === e || c.contains(e) || getComputedStyle(c).pointerEvents !== 'none') continue; const b = c.getBoundingClientRect(); const k = rgb(getComputedStyle(c).backgroundColor); if (b.left <= x0 && x0 <= b.right && b.top <= y0 && y0 <= b.bottom && (k[3] ?? 1) > 0.9) return k; }
    const under = from >= 0 ? stack.slice(from) : [e]; for (let x = e.parentElement; x; x = x.parentElement) if (!under.includes(x)) under.push(x);
    for (const x of under) { const s = getComputedStyle(x); if (s.backgroundImage !== 'none' && !s.backgroundImage.startsWith('url(')) return null; const c = rgb(s.backgroundColor); if ((c[3] ?? 1) > 0.9) return c; }
    return rgb(getComputedStyle(document.body).backgroundColor); };
  for (const e of root.querySelectorAll('*')) {
    if (!seen(e) || ![...e.childNodes].some(n => n.nodeType === 3 && n.textContent.trim()) || e.closest('[disabled],.disabled,svg,canvas')) continue;
    const s = getComputedStyle(e); let op = 1; for (let x = e; x; x = x.parentElement) op *= +getComputedStyle(x).opacity; if (op < 0.99) continue;
    const f = rgb(s.color), b = back(e); if (!b || (f[3] ?? 1) < 0.5) continue;
    const L1 = lum(f), L2 = lum(b), ratio = (Math.max(L1, L2) + 0.05) / (Math.min(L1, L2) + 0.05);
    if (ratio < 3) out.push(`hard to read (${ratio.toFixed(2)}:1): ` + name(e));
  }
  // 5. Pictures that did not load; icons that show nothing: no shape in them, lines with no stroke, or no size where they
  // are put (a button's own height and gap are there all the same, so it looks as if its words were off the middle).
  for (const i of root.querySelectorAll('img')) if (seen(i) && (!i.complete || !i.naturalWidth)) out.push('picture not loaded: ' + (i.getAttribute('src') || '').slice(0, 60));
  for (const s of root.querySelectorAll('svg')) if (seen(s) && !s.querySelector('path,circle,rect,line,polyline,polygon,ellipse,use,text,g')) out.push('empty icon: ' + name(s));
  const paints = p => { const s = getComputedStyle(p); if (s.stroke !== 'none' && parseFloat(s.strokeWidth) > 0) return true; if (s.fill === 'none') return false;
    const b = p.getBBox(); for (let i = 1; i < 24; i++) for (let j = 1; j < 24; j++) if (p.isPointInFill(new DOMPoint(b.x + b.width * i / 24.3, b.y + b.height * j / 24.3))) return true; return false; };
  for (const s of root.querySelectorAll('svg')) {
    // (Most are hidden from screen readers, which `seen` takes for not there: what holds one is asked instead.)
    if (!s.parentElement || !seen(s.parentElement) || getComputedStyle(s).display === 'none') continue;
    const r = s.getBoundingClientRect(), shapes = [...s.querySelectorAll('path,circle,rect,line,polyline,polygon,ellipse')];
    if (r.width < 2 || r.height < 2) out.push('icon with no size: ' + name(s));
    else if (r.width <= 32 && r.height <= 32 && shapes.length && !shapes.some(paints)) out.push('icon that shows nothing: ' + name(s));
  }
  // 6. Tap targets on a phone: a control at least 24 px each way.
  // (A box or a choice is tapped through its whole label; a link in running text is part of its sentence.)
  if (W < 640) for (let i = 0; i < ctl.length; i++) { const t = ctl[i].closest('label') || ctl[i], r = t.getBoundingClientRect(); if ((Math.round(r.width) < 24 || Math.round(r.height) < 24) && !ctl[i].closest('p,li>small,.note') && ctl[i].tagName !== 'A') out.push(`too small to tap (${Math.round(r.width)}×${Math.round(r.height)}): ` + name(ctl[i])); }
  // 7. Words squeezed into a thin column beside a control: many lines of a word or two, where the page has room below.
  for (const e of root.querySelectorAll('*')) {
    if (!seen(e) || ![...e.childNodes].some(n => n.nodeType === 3 && n.textContent.trim())) continue;
    const all = document.createRange(); all.selectNodeContents(e);
    const lines = new Set([...all.getClientRects()].filter(r => r.width > 1).map(r => Math.round(r.bottom / 6))).size, long = e.textContent.trim().length;
    if (lines >= 4 && long / lines < 14) out.push(`squeezed into ${lines} lines of ${Math.round(long / lines)} letters: ` + name(e));
  }
  return [...new Set(out)];
};
