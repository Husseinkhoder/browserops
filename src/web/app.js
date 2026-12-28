(function () {
// BrowserOps Console — shell, router, auth screens
/* global UI, API, VIEWS */
const { h, icon, pill, toast, input, field, button } = UI;
const App = { me: null, settings: null };
window.App = App;

const canUseAI = () => App.me && (App.me.role === 'admin' || App.me.role === 'operator');

const NAV = [
  { id: 'dashboard', label: 'Dashboard', icon: 'dashboard', roles: ['admin', 'operator', 'viewer'] },
  { id: 'users', label: 'Users', icon: 'users', roles: ['admin'] },
  { id: 'workspaces', label: 'Workspaces', icon: 'shield', roles: ['admin', 'operator', 'viewer'] },
  { id: 'profiles', label: 'Profiles', icon: 'profile', roles: ['admin', 'operator', 'viewer'] },
  { id: 'providers', label: 'Providers', icon: 'plug', roles: ['admin', 'operator', 'viewer'] },
  { id: 'network', label: 'Network', icon: 'network', roles: ['admin', 'operator', 'viewer'] },
  { id: 'recipes', label: 'Recipes', icon: 'recipe', roles: ['admin', 'operator', 'viewer'] },
  { id: 'runs', label: 'Runs', icon: 'play', roles: ['admin', 'operator', 'viewer'] },
  { id: 'captcha', label: 'CAPTCHA', icon: 'bot', roles: ['admin', 'operator', 'viewer'] },
  { id: 'audit', label: 'Audit log', icon: 'audit', roles: ['admin'] },
  { id: 'settings', label: 'Settings', icon: 'settings', roles: ['admin', 'operator', 'viewer'] },
];

const TITLES = {
  dashboard: 'Dashboard', users: 'Users', workspaces: 'Workspaces', profiles: 'Browser profiles',
  providers: 'Browser providers',
  network: 'Network egress', recipes: 'Recipes', runs: 'Runs', captcha: 'CAPTCHA policy',
  audit: 'Audit log', settings: 'Settings',
};

const LOGO_SVG = `<svg viewBox="0 0 32 32" width="30" height="30" aria-hidden="true"><defs><linearGradient id="lg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#6366f1"/><stop offset="1" stop-color="#8b5cf6"/></linearGradient></defs><path fill="url(#lg)" d="M16 2l11 4v8c0 7.2-4.7 12.4-11 16C9.7 26.4 5 21.2 5 14V6l11-4z"/><circle cx="16" cy="13" r="3.4" fill="#0b1020"/></svg>`;

// ---------------------------------------------------------------------------
// Auth screens
// ---------------------------------------------------------------------------
function authScreen(mode, status) {
  document.getElementById('root').innerHTML = '';
  const userIn = input({ placeholder: 'username' });
  const passIn = input({ type: 'password', placeholder: 'password' });
  const errEl = h('div', { class: 'auth-err', style: 'display:none' });

  const isSetup = mode === 'setup';
  const form = h('form', {
    class: 'auth-card',
    onsubmit: async (e) => {
      e.preventDefault();
      errEl.style.display = 'none';
      try {
        if (isSetup) {
          await API.post('/api/setup', { username: userIn.value, password: passIn.value });
        } else {
          await API.post('/api/auth/login', { username: userIn.value, password: passIn.value });
        }
        App.me = await API.get('/api/me');
        App.settings = await API.get('/api/settings');
        renderShell();
        if (!location.hash || location.hash === '#/') location.hash = '#/dashboard';
        route();
        window.AIDrawer.init();
        toast(isSetup ? 'Welcome — first administrator created' : 'Welcome back, ' + App.me.username);
      } catch (err) {
        errEl.textContent = err.message;
        errEl.style.display = 'block';
      }
    },
  },
    h('div', { class: 'auth-logo', html: LOGO_SVG }),
    h('h1', {}, isSetup ? 'Set up your console' : 'Sign in'),
    h('p', { class: 'auth-sub' }, isSetup
      ? 'Create the first administrator. From now on, only admins can create users.'
      : 'BrowserOps Console — authorized browser automation & QA.'),
    errEl,
    field('Username', userIn),
    field('Password', passIn),
    button(isSetup ? 'Create admin & continue' : 'Sign in', { cls: 'primary wide', icon: isSetup ? 'shield' : 'lock' }),
    isSetup ? h('p', { class: 'auth-note' },
      'By continuing you confirm this console will be used only against targets you are explicitly authorized to test. Every allowlisted domain is recorded with an acknowledgement in the audit log.') :
      h('p', { class: 'auth-note' }, 'Local-first · no telemetry · sessions are HttpOnly cookies valid for 7 days.'),
    status && !isSetup ? h('p', { class: 'auth-ver' }, 'v' + status.version) : null);

  document.getElementById('root').append(
    h('div', { class: 'auth-wrap' },
      h('div', { class: 'auth-glow g1' }), h('div', { class: 'auth-glow g2' }),
      form));
}

// ---------------------------------------------------------------------------
// App shell
// ---------------------------------------------------------------------------
function renderShell() {
  const root = document.getElementById('root');
  root.innerHTML = '';
  window.__timers = window.__timers || [];

  const nav = h('nav', { class: 'nav' });
  for (const item of NAV) {
    if (!item.roles.includes(App.me.role)) continue;
    nav.append(h('a', { class: 'nav-item', id: 'nav-' + item.id, href: '#/' + item.id, html: icon(item.icon, 17) + `<span>${item.label}</span>` }));
  }

  const aside = h('aside', { class: 'sidebar' },
    h('div', { class: 'brand' },
      h('div', { html: LOGO_SVG }),
      h('div', {},
        h('div', { class: 'brand-name' }, 'BrowserOps'),
        h('div', { class: 'brand-sub' }, 'automation console'))),
    nav,
    h('div', { class: 'sidebar-foot' },
      h('a', { class: 'nav-item small', href: '/fixture', target: '_blank', html: icon('external', 15) + '<span>Fixture page</span>' }),
      h('a', { class: 'nav-item small', href: '/fpcheck', target: '_blank', html: icon('external', 15) + '<span>Fingerprint check</span>' }),
      h('div', { class: 'user-chip' },
        h('div', { class: 'avatar', html: (App.me.username || '?').slice(0, 1).toUpperCase() }),
        h('div', { class: 'user-meta' },
          h('div', { class: 'user-name' }, App.me.username),
          pill(App.me.role))),
      button('Sign out', { cls: 'ghost wide', icon: 'logout', onclick: async () => {
        try { await API.post('/api/auth/logout'); } catch (e) { /* already gone */ }
        App.me = null;
        authScreen('login');
      } })));

  const main = h('main', { class: 'main' },
    h('header', { class: 'topbar' },
      h('div', { class: 'topbar-title', id: 'topbar-title' }, 'Dashboard'),
      h('div', { class: 'topbar-actions' },
        h('span', { class: 'chip green-chip', html: icon('lock', 12) + '<span>local · no telemetry</span>' }),
        canUseAI() ? h('button', { class: 'btn ghost ai-toggle', id: 'ai-toggle', onclick: () => window.AIDrawer.toggle(), html: icon('sparkles', 15) + '<span>AI assistant</span>' }) : null)),
    h('div', { class: 'view', id: 'view' }));

  root.append(aside, main, h('div', { id: 'ai-root' }));
}

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------
window.__timers = [];
function clearTimers() {
  for (const t of window.__timers) clearInterval(t);
  window.__timers = [];
}

function canSee(id) {
  const item = NAV.find((n) => n.id === id);
  return item && item.roles.includes(App.me.role);
}

function route() {
  if (!App.me) return;
  clearTimers();
  const hash = location.hash.replace(/^#\/?/, '');
  const [first, second] = hash.split('/');
  let id = first || 'dashboard';
  if (id === 'recipes' && second) id = '__recipe_editor__';
  if (id === 'runs' && second) id = '__run_detail__';
  if (!canSee(id) && !id.startsWith('__')) { location.hash = '#/dashboard'; return; }

  document.getElementById('topbar-title').textContent =
    id === '__recipe_editor__' ? 'Recipe editor' : id === '__run_detail__' ? 'Run detail' : TITLES[id] || id;
  for (const el of document.querySelectorAll('.nav-item.active')) el.classList.remove('active');
  const navId = id.startsWith('__') ? (id === '__recipe_editor__' ? 'recipes' : 'runs') : id;
  const navEl = document.getElementById('nav-' + navId);
  if (navEl) navEl.classList.add('active');

  const viewEl = document.getElementById('view');
  viewEl.innerHTML = '';
  const v = VIEWS;
  switch (id) {
    case 'dashboard': v.dashboard(viewEl); break;
    case 'users': v.users(viewEl); break;
    case 'workspaces': v.workspaces(viewEl); break;
    case 'profiles': v.profiles(viewEl); break;
    case 'providers': v.providers(viewEl); break;
    case 'network': v.network(viewEl); break;
    case 'recipes': v.recipes(viewEl); break;
    case '__recipe_editor__': v.recipeEditor(viewEl, Number(second)); break;
    case 'runs': v.runs(viewEl); break;
    case '__run_detail__': v.runDetail(viewEl, Number(second)); break;
    case 'captcha': v.captcha(viewEl); break;
    case 'audit': v.audit(viewEl); break;
    case 'settings': v.settings(viewEl); break;
    default: location.hash = '#/dashboard';
  }
}

window.addEventListener('hashchange', route);
window.addEventListener('bo:unauthorized', () => {
  if (App.me) {
    App.me = null;
    authScreen('login');
    toast('Session expired — please sign in again', 'warn');
  }
});

// ---------------------------------------------------------------------------
// Boot
// ---------------------------------------------------------------------------
(async function boot() {
  let status = null;
  try { status = await API.get('/api/status'); } catch (e) {
    authScreen('login', null);
    toast(e.message, 'error');
    return;
  }
  if (!status.initialized) { authScreen('setup', status); return; }
  try {
    App.me = await API.get('/api/me');
    App.settings = await API.get('/api/settings');
    renderShell();
    if (!location.hash || location.hash === '#/') location.hash = '#/dashboard';
    route();
    window.AIDrawer.init();
  } catch (e) {
    authScreen('login', status);
  }
})();

})();
