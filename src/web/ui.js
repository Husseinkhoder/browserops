// BrowserOps Console — UI component library
const ICONS = {
  dashboard: '<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/>',
  users: '<path d="M17 21v-2a4 4 0 0 0-4-4H5a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M23 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>',
  shield: '<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/>',
  globe: '<circle cx="12" cy="12" r="10"/><line x1="2" y1="12" x2="22" y2="12"/><path d="M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z"/>',
  profile: '<rect x="2" y="3" width="20" height="18" rx="2"/><path d="M2 9h20"/><circle cx="5.5" cy="6" r="0.6"/><circle cx="8" cy="6" r="0.6"/>',
  network: '<circle cx="18" cy="5" r="3"/><circle cx="6" cy="12" r="3"/><circle cx="18" cy="19" r="3"/><line x1="8.59" y1="13.51" x2="15.42" y2="17.49"/><line x1="15.41" y1="6.51" x2="8.59" y2="10.49"/>',
  recipe: '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="16" y1="13" x2="8" y2="13"/><line x1="16" y1="17" x2="8" y2="17"/>',
  play: '<polygon points="6 3 20 12 6 21 6 3"/>',
  bot: '<rect x="4" y="8" width="16" height="12" rx="2"/><path d="M12 8V5"/><circle cx="12" cy="4" r="1"/><path d="M8 13h.01M16 13h.01"/><path d="M9.5 17h5"/>',
  audit: '<line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><line x1="3.5" y1="6" x2="3.6" y2="6"/><line x1="3.5" y1="12" x2="3.6" y2="12"/><line x1="3.5" y1="18" x2="3.6" y2="18"/>',
  settings: '<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>',
  plus: '<line x1="12" y1="5" x2="12" y2="19"/><line x1="5" y1="12" x2="19" y2="12"/>',
  x: '<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>',
  check: '<polyline points="20 6 9 17 4 12"/>',
  alert: '<path d="M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"/><line x1="12" y1="9" x2="12" y2="13"/><line x1="12" y1="17" x2="12.01" y2="17"/>',
  clock: '<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>',
  logout: '<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><polyline points="16 17 21 12 16 7"/><line x1="21" y1="12" x2="9" y2="12"/>',
  key: '<path d="M21 2l-2 2m-7.61 7.61a5.5 5.5 0 1 1-7.778 7.778 5.5 5.5 0 0 1 7.777-7.777zm0 0L15.5 7.5m0 0l3 3L22 7l-3-3m-3.5 3.5L19 4"/>',
  trash: '<polyline points="3 6 5 6 21 6"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>',
  edit: '<path d="M17 3a2.828 2.828 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5L17 3z"/>',
  external: '<path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/>',
  refresh: '<polyline points="23 4 23 10 17 10"/><path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10"/>',
  stop: '<rect x="6" y="6" width="12" height="12" rx="2"/>',
  lock: '<rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>',
  chevronUp: '<polyline points="18 15 12 9 6 15"/>',
  chevronDown: '<polyline points="6 9 12 15 18 9"/>',
  plug: '<path d="M9 2v6"/><path d="M15 2v6"/><path d="M6 8h12v3a6 6 0 0 1-6 6 6 6 0 0 1-6-6V8z"/><line x1="12" y1="17" x2="12" y2="22"/>',
  chat: '<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/><line x1="9" y1="9" x2="15" y2="9"/><line x1="9" y1="13" x2="13" y2="13"/>',
  rec: '<circle cx="12" cy="12" r="7" fill="currentColor" stroke="none"/>',
  sparkles: '<path d="M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9z"/><path d="M19 15l.9 2.1L22 18l-2.1.9L19 21l-.9-2.1L16 18l2.1-.9z"/>',
  search: '<circle cx="11" cy="11" r="8"/><line x1="21" y1="21" x2="16.65" y2="16.65"/>',
  send: '<line x1="22" y1="2" x2="11" y2="13"/><polygon points="22 2 15 22 11 13 2 9 22 2"/>',
  globe2: '<circle cx="12" cy="12" r="10"/><path d="M2 12h20"/><path d="M12 2a15.3 15.3 0 0 1 0 20 15.3 15.3 0 0 1 0-20z"/>',
};

function icon(name, size = 18) {
  const d = ICONS[name] || ICONS.dashboard;
  return `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${d}</svg>`;
}

function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (k === 'class') el.className = v;
    else if (k === 'html') el.innerHTML = v;
    else if (k.startsWith('on') && typeof v === 'function') el.addEventListener(k.slice(2).toLowerCase(), v);
    else if (k === 'dataset') Object.assign(el.dataset, v);
    else if (v !== null && v !== undefined && v !== false) el.setAttribute(k, v === true ? '' : v);
  }
  for (const c of children.flat(9)) {
    if (c === null || c === undefined || c === false) continue;
    el.append(c.nodeType ? c : document.createTextNode(String(c)));
  }
  return el;
}

const PILL_MAP = {
  succeeded: ['ok', 'Succeeded'], running: ['run', 'Running'], preflight: ['run', 'Preflight'],
  launching: ['run', 'Launching'], queued: ['idle', 'Queued'], waiting_for_human: ['wait', 'Waiting for human'],
  failed: ['fail', 'Failed'], blocked: ['blocked', 'Blocked'], interrupted: ['blocked', 'Interrupted'], cancelled: ['off', 'Cancelled'],
  draft: ['off', 'Draft'], published: ['ok', 'Published'],
  admin: ['adm', 'Admin'], operator: ['op', 'Operator'], viewer: ['off', 'Viewer'],
  ready: ['ok', 'Ready'], adapter: ['wait', 'Adapter pending'], pending: ['idle', 'Pending'], unverified: ['wait', 'Unverified'],
  missing: ['fail', 'Missing'], unreachable: ['fail', 'Unreachable'], auth_failed: ['fail', 'Auth failed'],
  plan_gated: ['wait', 'Plan-gated'], rate_limited: ['wait', 'Rate limited'], unsupported: ['off', 'Unsupported'],
  live: ['run', 'Live'], simulation: ['idle', 'Simulation'],
  done: ['ok', 'Done'], ok: ['ok', 'OK'], error: ['fail', 'Error'], active: ['run', 'Active'],
  off: ['off', 'Off'], auto: ['run', 'Auto'], denied: ['fail', 'Denied'],
};

function pill(v) {
  const [cls, label] = PILL_MAP[v] || ['off', v || '—'];
  return h('span', { class: 'pill ' + cls, html: `<span class="dot"></span>${label}` });
}

function toast(msg, type = 'ok') {
  const root = document.getElementById('toast-root');
  const t = h('div', { class: 'toast ' + type, html: `<span class="ticon">${icon(type === 'ok' ? 'check' : type === 'warn' ? 'alert' : 'x', 16)}</span><span>${msg}</span>` });
  root.append(t);
  setTimeout(() => t.classList.add('show'), 10);
  setTimeout(() => { t.classList.remove('show'); setTimeout(() => t.remove(), 300); }, 4200);
}

function openModal({ title, body, footer, wide }) {
  const rootEl = document.getElementById('modal-root');
  rootEl.innerHTML = '';
  const close = () => { rootEl.innerHTML = ''; };
  const overlay = h('div', { class: 'modal-backdrop', onclick: (e) => { if (e.target === overlay) close(); } },
    h('div', { class: 'modal' + (wide ? ' wide' : '') },
      h('div', { class: 'modal-head' },
        h('div', { class: 'modal-title', html: title }),
        h('button', { class: 'icon-btn', onclick: close, html: icon('x', 16), 'aria-label': 'Close' })),
      h('div', { class: 'modal-body' }, body),
      footer ? h('div', { class: 'modal-foot' }, footer(close)) : null));
  rootEl.append(overlay);
  const first = overlay.querySelector('input, select, textarea, button.primary');
  if (first) setTimeout(() => first.focus(), 30);
  return close;
}

function confirmDialog(text, { danger = false, title = 'Please confirm' } = {}) {
  return new Promise((resolve) => {
    let done = false;
    const close = (val) => { if (!done) { done = true; document.getElementById('modal-root').innerHTML = ''; resolve(val); } };
    const overlay = h('div', { class: 'modal-backdrop', onclick: (e) => { if (e.target === overlay) close(false); } },
      h('div', { class: 'modal' },
        h('div', { class: 'modal-head' }, h('div', { class: 'modal-title', html: title }),
          h('button', { class: 'icon-btn', onclick: () => close(false), html: icon('x', 16) })),
        h('div', { class: 'modal-body' }, h('p', { style: 'margin:0;color:var(--text-2);line-height:1.6' }, text)),
        h('div', { class: 'modal-foot' },
          h('button', { class: 'btn', onclick: () => close(false) }, 'Cancel'),
          h('button', { class: 'btn ' + (danger ? 'danger' : 'primary'), onclick: () => close(true) }, danger ? 'Delete' : 'Confirm'))));
    document.getElementById('modal-root').append(overlay);
  });
}

function field(label, inputEl, hint) {
  return h('div', { class: 'field' },
    h('label', { class: 'field-label' }, label),
    inputEl,
    hint ? h('div', { class: 'field-hint' }, hint) : null);
}

function input(opts = {}) {
  return h('input', { class: 'input', type: opts.type || 'text', placeholder: opts.placeholder || '', value: opts.value || '', required: opts.required || false, min: opts.min, max: opts.max, disabled: opts.disabled || false });
}

function select(options, value, attrs = {}) {
  const el = h('select', { class: 'input select', ...attrs });
  for (const o of options) {
    const val = typeof o === 'string' ? o : o.value;
    const lab = typeof o === 'string' ? o : o.label;
    el.append(h('option', { value: val, selected: String(val) === String(value) || undefined }, lab));
  }
  return el;
}

function button(label, { cls = '', onclick, icon: ic, loading = false } = {}) {
  const b = h('button', { class: 'btn ' + cls, onclick: async (e) => {
    if (typeof onclick !== 'function') return; // plain submit buttons delegate to form onsubmit
    if (b.classList.contains('busy')) return;
    b.classList.add('busy');
    b.disabled = true;
    try { await onclick(e); } catch (err) { toast(err.message || 'Something went wrong', 'error'); }
    b.classList.remove('busy');
    b.disabled = false;
  }, html: ic ? icon(ic, 15) + `<span>${label}</span>` : `<span>${label}</span>` });
  return b;
}

function iconBtn(name, onclick, title) {
  return h('button', { class: 'icon-btn', html: icon(name, 15), title: title || '', onclick: async (e) => {
    e.stopPropagation();
    const b = e.currentTarget;
    if (b.classList.contains('busy')) return;
    b.classList.add('busy');
    try { await onclick(e); } catch (err) { toast(err.message || 'Something went wrong', 'error'); }
    b.classList.remove('busy');
  } });
}

function table(headers, rows) {
  return h('div', { class: 'table-wrap' },
    h('table', { class: 'table' },
      h('thead', {}, h('tr', {}, headers.map((th) => h('th', {}, th)))),
      h('tbody', {}, rows)));
}

function emptyState(iconName, title, hint, cta) {
  return h('div', { class: 'empty' },
    h('div', { class: 'empty-icon', html: icon(iconName, 28) }),
    h('div', { class: 'empty-title' }, title),
    hint ? h('div', { class: 'empty-hint' }, hint) : null,
    cta ? h('div', { class: 'empty-cta' }, cta) : null);
}

function spinnerBlock(label = 'Loading…') {
  return h('div', { class: 'loading-block' }, h('div', { class: 'spinner' }), h('span', { class: 'muted' }, label));
}

function banner(kind, html) {
  return h('div', { class: 'banner ' + kind, html: `<span class="bicon">${icon(kind === 'warn' ? 'alert' : 'lock', 16)}</span><div>${html}</div>` });
}

function fmtDate(iso) {
  if (!iso) return '—';
  try { return new Date(iso).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }); }
  catch (e) { return iso; }
}

function fmtHash(hash) {
  if (!hash) return '—';
  const short = hash.slice(0, 12) + '…' + hash.slice(-6);
  return h('span', { class: 'mono hash', title: hash }, short);
}

window.UI = { icon, h, pill, toast, openModal, confirmDialog, field, input, select, button, iconBtn, table, emptyState, spinnerBlock, banner, fmtDate, fmtHash };
