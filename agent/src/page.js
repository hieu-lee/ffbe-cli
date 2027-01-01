// Reads a page over the game, and acts on it: see web.rs. Without arguments it tells all that the page shows, also what is out of sight; only
// a dialog that lies over the rest hides that. Fields of a line are parted by \u0001, lines by \u0002. The first line: path, whether it is
// ready, width and height of the view. Then each item: kind (b can be pressed, o is off, f takes text, t text, p picture), left, top, width,
// height, label. With a label it presses that item, the n-th (from 0) with this label, or writes `text` into it, and tells how that went.
((label, n, text) => {
  const W = innerWidth, H = innerHeight, tidy = s => (s || '').replace(/\s+/g, ' ').trim();
  const PRESS = 'a[href],button,input:not([type=hidden]),select,textarea,summary,label,[role=button],[role=tab],[role=checkbox],[role=radio],[role=option],[role=link]';
  const FIELD = 'textarea,select,input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit]):not([type=reset])';
  const look = e => getComputedStyle(e), box = e => e.getBoundingClientRect();
  const classed = (e, words) => new RegExp(`(^|[\\s_-])(${words})([\\s_-]|$)`, 'i').test(e.getAttribute('class') || '');
  const file = e => (e.currentSrc || e.src || '').split(/[?#]/)[0].split('/').pop().replace(/\.\w+$/, '').slice(0, 60);
  const picture = e => '[' + (tidy(e.alt || e.title) || file(e)) + ']';
  // The pictures in it; beside words only those that tell something, like the portrait of a unit.
  const pictures = (e, words) => [...e.querySelectorAll('img')].filter(i => !words || (tidy(i.alt) ? !words.includes(tidy(i.alt)) : /\d{9}/.test(file(i)))).map(picture).join(' ');
  const control = e => e.matches('input,select,textarea') ? e : e.control || null;
  const name = e => {
    const c = control(e), words = tidy(e.innerText) || tidy(e.getAttribute('aria-label') || e.title);
    if (!c) return e.matches('img') ? picture(e) : tidy(words + ' ' + pictures(e, words)) || '?';
    const told = tidy(c === e ? e.labels?.[0]?.innerText || e.getAttribute('aria-label') || e.placeholder || e.name : words) || c.type;
    if (c.matches('[type=checkbox],[type=radio]')) return (c.checked ? '(on) ' : '(off) ') + told;
    if (c.matches('[type=button],[type=submit],[type=reset]')) return tidy(c.value) || told;
    if (c.matches('select')) return told + ' = ' + tidy(c.selectedOptions[0]?.text) + ' (choice: ' + [...c.options].map(o => tidy(o.text)).join(' | ') + ')';
    return told + (c.value && c.type !== 'password' ? ' = ' + tidy(c.value) : '') + ' (field)';
  };
  // The browser tells this only to its tools, as which web.rs asks.
  const listens = e => typeof getEventListeners === 'function' && !!getEventListeners(e).click;
  // Whether a click on it is heard by it or by what is around it; yes where nobody can tell.
  const heard = e => typeof getEventListeners !== 'function' || listens(e) || !!e.onclick || (e === document ? false : heard(e.parentNode || document));
  // Not a list or a whole part of the page that only takes the focus or the clicks of all that is in it.
  const presses = (e, s) => {
    if (e.matches(PRESS)) return !e.matches('label') || !!e.control;
    const inside = e.querySelectorAll(PRESS).length, own = e.onclick || listens(e) || s.cursor === 'pointer' && (!e.parentElement || look(e.parentElement).cursor !== 'pointer');
    return (own || e.matches('[tabindex="0"]') && !inside) && tidy(e.innerText).length <= 200 && inside < 4 && ![...e.children].some(tile);
  };
  const alike = (a, b) => a !== b && a.tagName === b.tagName && a.classList[0] === b.classList[0];
  // A picture with its name, one of several, or the last one in a list that takes the clicks: the units of a draft.
  const tile = e => e.querySelector('img') && !e.querySelector(PRESS) && tidy(e.innerText).length <= 40 && box(e).width < W / 2 && box(e).height < H / 4 && ([...e.parentElement.children].some(o => alike(o, e)) || e.parentElement.children.length === 1 && listens(e.parentElement));
  const plain = e => [...e.children].every(c => { const s = look(c); return s.display.startsWith('inline') && s.cursor !== 'pointer' && !c.matches(PRESS + ',[onclick],img') && plain(c); });
  const items = [];
  const add = (e, r, kind, label, mark = '') => { if (r.width > 1 && r.height > 1 && label) items.push({ e, kind, at: [r.left, r.top, r.width, r.height], label, mark }); };
  // Something to press or to write into, with whether it is off and whether it is chosen.
  const thing = (e, s, r) => {
    const c = control(e) || e;
    const off = c.disabled || e.closest('[aria-disabled=true],[inert]') || c.matches(':disabled') || s.pointerEvents === 'none' || classed(e, 'disabled|locked');
    const chosen = e.matches('[aria-selected=true],[aria-pressed=true],[aria-current]:not([aria-current=false])') || classed(e, 'selected|active|chosen|picked');
    add(e, r, off ? 'o' : c.matches(FIELD) ? 'f' : 'b', name(e), chosen ? ' +selected' : '');
  };
  const walk = (e, within) => {
    const s = look(e), r = box(e), shown = s.visibility === 'visible';
    // Not what a closed <details> holds, either. An element of this display has no box, but what is in it has.
    if (!e.checkVisibility() && s.display !== 'contents' || +s.opacity < 0.05 || s.overflowY !== 'visible' && s.display !== 'inline' && r.height < 2) return;
    if (shown && !within && !presses(e, s) && tile(e)) return heard(e) ? thing(e, s, r) : add(e, r, 't', name(e));
    if (shown && presses(e, s) && !(within && control(e) && control(within) === control(e))) {
      thing(e, s, r);
      within = e;
    }
    if (e.matches('select,textarea,svg,script,style')) return;
    if (e.matches('img')) return shown && !within ? add(e, r, 'p', picture(e)) : undefined;
    const words = shown && !within && [...e.childNodes].some(n => n.nodeType === 3 && n.data.trim());
    if (words && plain(e)) return add(e, r, 't', tidy(e.innerText));
    for (const c of e.childNodes) {
      if (c.nodeType === 1) walk(c, within);
      else if (words && c.nodeType === 3 && c.data.trim()) {
        const range = document.createRange();
        range.selectNodeContents(c);
        add(e, range.getBoundingClientRect(), 't', tidy(c.data));
      }
    }
  };
  // What lies over most of the page is a dialog: then nothing below it can be pressed.
  const layer = (x, y) => {
    let e = document.elementFromPoint(x, y);
    while (e && look(e).position !== 'fixed' && !e.matches('dialog[open],[aria-modal=true]')) e = e.parentElement;
    return e;
  };
  const wide = e => !!e && box(e).width * box(e).height > 0.6 * W * H;
  // It covers the page itself, or has a dark layer of its own around it. A background is no dialog: it has no button.
  const dark = wide(layer(W / 2, 3)), dialog = [0.5, 0.4, 0.6, 0.3, 0.7].map(y => layer(W / 2, H * y)).find(e => e && (dark || wide(e) || e.matches('dialog[open],[aria-modal=true]')) && e.querySelector(PRESS));
  if (document.body) walk(dialog || document.body, null);
  // "Add" stands in each row: then it has the words of its row behind it, which are no lines of their own.
  const press = items.filter(i => 'bo'.includes(i.kind)), gone = new Set(), short = press.map(i => i.label);
  press.forEach((i, n) => {
    const same = press.filter((o, m) => o !== i && short[m] === short[n]);
    let row = i.e.closest('li,tr,[class*=row],[class*=card],[class*=item]');
    if (same.length) {
      row = i.e;
      while (row.parentElement && !same.some(o => row.parentElement.contains(o.e))) row = row.parentElement;
      // Rows are alike, but one can be marked in addition ("card picked"); two parts of the page that both have a button "Close" are not.
      if (![...row.parentElement?.children || []].some(o => alike(o, row) && same.some(b => o.contains(b.e)))) return;
    }
    if (!row || row === i.e || row.contains(document.body)) return;
    const others = press.filter(o => row.contains(o.e) && o.e !== row).map(o => short[press.indexOf(o)]);
    const words = others.reduce((text, label) => text.replace(label, ' '), tidy(row.innerText)), told = tidy(words + ' ' + pictures(row, words));
    if (!told || told.length > 120 || others.length > 3) return;
    i.label += ' ' + told;
    items.forEach(t => 'tp'.includes(t.kind) && row.contains(t.e) && gone.add(t));
  });
  const all = items.filter(i => !gone.has(i));
  all.forEach(i => i.label = (i.label + i.mark).slice(0, i.kind === 't' ? 5000 : 300));
  if (label === undefined) {
    return [[location.pathname, document.readyState === 'loading' ? 0 : 1, W, H].join('\u0001'),
      ...all.map(i => [i.kind, ...i.at.map(v => Math.round(v * 10) / 10), i.label].join('\u0001'))].join('\u0002');
  }
  // The page can have changed since it was read, be it only by a clock.
  const clock = s => s.replace(/\d+(:\d+)+|\b\d+ ?s(ec(ond)?s?)?\b/gi, '0'), same = all.filter(i => i.label === label);
  const item = same[Math.min(n, same.length - 1)] || all.find(i => clock(i.label) === clock(label));
  if (!item) return 'it is there no more';
  if (item.kind === 'o') return 'it is off now';
  const e = text === undefined ? item.e : control(item.e);
  e.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' });
  if (text === undefined) {
    // All at once, so that nothing can move in between; to what a finger would hit, unless that is a button of its own in it.
    const r = box(e), hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2), inner = hit?.closest(PRESS);
    const target = hit?.click && e.contains(hit) && (inner === e || !e.contains(inner)) ? hit : e;
    const at = { bubbles: true, cancelable: true, composed: true, view: window, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2, button: 0 };
    for (const [kind, type, buttons] of [[PointerEvent, 'pointerdown', 1], [MouseEvent, 'mousedown', 1], [PointerEvent, 'pointerup', 0], [MouseEvent, 'mouseup', 0]]) {
      target.dispatchEvent(new kind(type, { ...at, buttons, detail: 1, pointerId: 1, pointerType: 'touch', isPrimary: true }));
    }
    target.click();
    return 'done';
  }
  if (e.readOnly) return 'it takes no text now';
  if (e.matches('select')) {
    const is = o => tidy(o.text).toLowerCase(), want = tidy(text).toLowerCase(), free = [...e.options].filter(o => !o.disabled);
    const one = free.find(o => is(o) === want) || free.find(o => is(o).startsWith(want));
    if (!one) return 'there is no such choice';
    e.value = one.value;
    for (const type of ['input', 'change']) e.dispatchEvent(new Event(type, { bubbles: true }));
    return 'done';
  }
  e.focus();
  e.select?.();
  if (!text) document.execCommand('delete');
  return text ? 'write' : 'done';
})
