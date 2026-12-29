(function () {
// BrowserOps Console — views
/* global UI, API, App */
const { h, icon, pill, toast, openModal, confirmDialog, field, input, select, button, iconBtn, table, emptyState, spinnerBlock, banner, fmtDate, fmtHash } = UI;

const REMEDIATION = {
  DOMAIN_NOT_AUTHORIZED: 'Add the target domain to a workspace allowlist first (Workspaces → Add domain).',
  RECIPE_NOT_PUBLISHED: 'Open the recipe in Recipes and publish it — the static policy check must pass.',
  VAULT_TAMPERED: 'The sealed package failed integrity verification (AES-GCM tag mismatch). Republish the recipe to create a fresh sealed version.',
  RUN_LIMIT_REACHED: 'Wait for an active run to finish, or raise the concurrency cap in Settings (admin).',
  PROFILE_BUSY: 'One run per profile at a time. Wait for the active run on this profile to finish or cancel it.',
  GATE_TIMEOUT: 'The human checkpoint expired after 15 minutes. Start a new run and confirm the gate in time.',
  CANCELLED_BY_OPERATOR: 'The run was cancelled by an operator.',
  EGRESS_FAILED: 'The selected egress profile is missing or unhealthy. Runs never fall back to direct traffic.',
  PROFILE_LOCKED: 'The browser profile referenced by this run is no longer available.',
};

const ACTIVE_RUN_STATES = ['queued', 'preflight', 'launching', 'running', 'waiting_for_human'];
const canOperate = () => App.me && (App.me.role === 'admin' || App.me.role === 'operator');
const isAdmin = () => App.me && App.me.role === 'admin';

// ---------------------------------------------------------------------------
// Dashboard
// ---------------------------------------------------------------------------
async function viewDashboard(root) {
  root.append(spinnerBlock());
  let ov;
  try { ov = await API.get('/api/overview'); } catch (e) { root.innerHTML = ''; root.append(errorCard(e)); return; }
  root.innerHTML = '';

  const c = ov.counts;
  const stats = h('div', { class: 'stats-grid' },
    statCard('users', 'Users', c.users, isAdmin() ? 'Admin-managed accounts' : 'Directory'),
    statCard('shield', 'Workspaces', c.workspaces, `${c.domains} authorized domain${c.domains === 1 ? '' : 's'}`),
    statCard('profile', 'Browser profiles', c.profiles, 'Engines & identities'),
    statCard('recipe', 'Recipes', c.recipes, 'Captured flows'),
    statCard('play', 'Total runs', c.runs_total, 'All time'),
    statCard('clock', 'Active runs', c.runs_active, `Cap: ${App.settings.max_concurrent_runs} concurrent`));

  const runsCard = h('div', { class: 'card' },
    h('div', { class: 'card-head' },
      h('h2', {}, 'Recent runs'),
      h('a', { class: 'link', href: '#/runs' }, 'View all →')),
    ov.recent_runs.length
      ? table(['#', 'Recipe', 'Profile', 'Status', 'Started'],
          ov.recent_runs.map((r) => h('tr', {},
            h('td', { class: 'mono' }, '#' + r.id),
            h('td', {}, r.recipe),
            h('td', {}, r.profile || '—'),
            h('td', {}, pill(r.status)),
            h('td', { class: 'muted' }, fmtDate(r.started_at)))))
      : emptyState('play', 'No runs yet', 'Create a published recipe and launch your first run.',
          canOperate() ? button('New run', { cls: 'primary', icon: 'plus', onclick: () => newRunModal() }) : null));

  const rightCard = isAdmin() && ov.recent_audit.length
    ? h('div', { class: 'card' },
        h('div', { class: 'card-head' }, h('h2', {}, 'Recent activity'),
          h('a', { class: 'link', href: '#/audit' }, 'Audit log →')),
        h('ul', { class: 'activity' },
          ov.recent_audit.map((a) => h('li', {},
            h('span', { class: 'act-dot ' + (a.result === 'ok' ? 'ok' : 'warn') }),
            h('div', {}, h('b', {}, a.actor), ` ${a.action} `, h('span', { class: 'muted' }, a.scope), h('br'), h('span', { class: 'muted small' }, fmtDate(a.ts)))))))
    : h('div', { class: 'card' },
        h('div', { class: 'card-head' }, h('h2', {}, 'Quick start')),
        h('ol', { class: 'steps-list' },
          h('li', {}, 'Add an ', h('b', {}, 'authorized domain'), ' to a workspace (allowlist guard).'),
          h('li', {}, 'Create a ', h('b', {}, 'browser profile'), ' for your engine.'),
          h('li', {}, authorlink()),
          h('li', {}, 'Launch a ', h('b', {}, 'run'), ' — the final submit always pauses for confirmation by default.'),
        ),
        h('div', { style: 'margin-top:16px;display:flex;gap:10px;flex-wrap:wrap' },
          h('a', { class: 'btn', href: '/fixture', target: '_blank', html: icon('external', 15) + '<span>Open fixture page</span>' }),
          canOperate() ? button('New recipe', { cls: 'primary', icon: 'plus', onclick: () => newRecipeModal() }) : null));

  root.append(stats, h('div', { class: 'grid-2' }, runsCard, rightCard),
    banner('info', '<b>Local-first:</b> all data lives in <span class="mono">./data</span> next to the executable. No telemetry, no cloud calls. The sealed recipe vault uses AES-256-GCM.'));
}

function authorlink() {
  return h('span', {}, 'Write a ', h('a', { class: 'link', href: '#/recipes' }, 'recipe'), ' and publish it (policy-checked, sealed with AES-256-GCM).');
}

function statCard(ic, label, value, hint) {
  return h('div', { class: 'stat-card' },
    h('div', { class: 'stat-icon', html: icon(ic, 20) }),
    h('div', {},
      h('div', { class: 'stat-value' }, String(value)),
      h('div', { class: 'stat-label' }, label),
      h('div', { class: 'stat-hint' }, hint)));
}

function errorCard(e) {
  return h('div', { class: 'card error-card' },
    h('div', { html: icon('alert', 20) }),
    h('div', {}, h('b', {}, e.code || 'ERROR'), ' — ', e.message || 'Request failed'));
}

// ---------------------------------------------------------------------------
// Users (admin only)
// ---------------------------------------------------------------------------
async function viewUsers(root) {
  const head = h('div', { class: 'page-head' },
    h('div', {}, h('h1', {}, 'Users'), h('p', { class: 'muted' }, 'Accounts are created exclusively by administrators. Passwords are hashed with Argon2id.')),
    isAdmin() ? button('New user', { cls: 'primary', icon: 'plus', onclick: () => newUserModal(viewUsers.bind(null, root)) }) : null);
  root.append(head, spinnerBlock());

  let data;
  try { data = await API.get('/api/users'); } catch (e) { root.innerHTML = ''; root.append(head, errorCard(e)); return; }
  root.innerHTML = '';

  if (!data.users.length) {
    root.append(head, h('div', { class: 'card' }, emptyState('users', 'No users yet', 'Create the first operator account.', null)));
    return;
  }
  root.append(head, h('div', { class: 'card' },
    table(['Username', 'Role', 'Status', 'Created by', 'Created', ''],
      data.users.map((u) => h('tr', {},
        h('td', {}, h('b', {}, u.username)),
        h('td', {}, pill(u.role)),
        h('td', {}, u.active ? pill('active') : pill('off')),
        h('td', { class: 'muted' }, u.created_by || 'system'),
        h('td', { class: 'muted' }, fmtDate(u.created_at)),
        h('td', { class: 'right' },
          iconBtn('edit', () => editUserModal(u, viewUsers.bind(null, root)), 'Edit user'),
          iconBtn('trash', async () => {
            if (await confirmDialog(`Delete user "${u.username}"? Their sessions are revoked immediately.`, { danger: true })) {
              await API.del('/api/users/' + u.id); toast('User deleted'); viewUsers(root);
            }
          }, 'Delete user')))))));  }

function newUserModal(refresh) {
  const roleSel = select([
    { value: 'operator', label: 'operator — can manage profiles, recipes, runs' },
    { value: 'viewer', label: 'viewer — read-only' },
    { value: 'admin', label: 'admin — full control incl. users & settings' },
  ], 'operator');
  const userIn = input({ placeholder: 'e.g. qa_operator' });
  const passIn = input({ type: 'password', placeholder: 'min 8 characters' });
  openModal({
    title: 'Create user',
    body: h('div', {},
      field('Username', userIn, '3-32 chars: letters, digits, _ - .'),
      field('Password', passIn, 'Stored as an Argon2id hash — the plaintext is never persisted.'),
      field('Role', roleSel, 'Only admins can create users or change roles later.')),
    footer: (close) => [
      h('button', { class: 'btn', onclick: close }, 'Cancel'),
      button('Create user', { cls: 'primary', icon: 'plus', onclick: async () => {
        await API.post('/api/users', { username: userIn.value, password: passIn.value, role: roleSel.value });
        toast('User created'); close(); refresh && refresh();
      } }),
    ],
  });
}

function editUserModal(u, refresh) {
  const roleSel = select(['admin', 'operator', 'viewer'], u.role);
  const activeChk = h('input', { type: 'checkbox', checked: u.active || undefined });
  const passIn = input({ type: 'password', placeholder: 'leave blank to keep' });
  openModal({
    title: 'Edit ' + u.username,
    body: h('div', {},
      field('Role', roleSel, 'Changing roles takes effect on the next sign-in.'),
      h('div', { class: 'field' }, h('label', { class: 'field-check' }, activeChk, ' Account active')),
      field('Reset password', passIn, 'Revokes all existing sessions for this user.')),
    footer: (close) => [
      h('button', { class: 'btn', onclick: close }, 'Cancel'),
      button('Save changes', { cls: 'primary', icon: 'check', onclick: async () => {
        const body = { role: roleSel.value, active: activeChk.checked };
        if (passIn.value) body.password = passIn.value;
        await API.patch('/api/users/' + u.id, body);
        toast('User updated'); close(); refresh && refresh();
      } }),
    ],
  });
}

// ---------------------------------------------------------------------------
// Workspaces & allowlist
// ---------------------------------------------------------------------------
async function viewWorkspaces(root) {
  root.append(pageHead('Workspaces & authorization', 'The allowlist guard blocks any navigation to a target outside these domains — in preflight and during every run.'));
  root.append(spinnerBlock());
  let data;
  try { data = await API.get('/api/workspaces'); } catch (e) { root.innerHTML = ''; root.append(pageHead('Workspaces', ''), errorCard(e)); return; }
  root.innerHTML = '';

  const head = pageHead('Workspaces & authorization', 'The allowlist guard blocks any navigation outside these domains — at preflight and on every run step. Adding a domain requires an explicit acknowledgement and is written to the audit log.');
  if (isAdmin()) head.append(button('New workspace', { cls: 'primary', icon: 'plus', onclick: () => {
    const nameIn = input({ placeholder: 'e.g. Payment QA' });
    const descIn = input({ placeholder: 'what is this workspace for?' });
    openModal({ title: 'New workspace',
      body: h('div', {}, field('Name', nameIn), field('Description', descIn)),
      footer: (close) => [
        h('button', { class: 'btn', onclick: close }, 'Cancel'),
        button('Create', { cls: 'primary', onclick: async () => { await API.post('/api/workspaces', { name: nameIn.value, description: descIn.value }); toast('Workspace created'); close(); viewWorkspaces(root); } }),
      ] });
  } }));
  root.append(head);

  if (!data.workspaces.length) {
    root.append(h('div', { class: 'card' }, emptyState('shield', 'No workspaces', 'Workspaces own the authorized-domain allowlist.', null)));
    return;
  }

  for (const ws of data.workspaces) {
    const domRows = ws.domains.map((d) => h('tr', {},
      h('td', { class: 'mono' }, d.domain),
      h('td', { class: 'muted' }, 'ack by ' + d.acknowledged_by),
      h('td', { class: 'muted' }, fmtDate(d.created_at)),
      isAdmin() ? h('td', { class: 'right' }, iconBtn('trash', async () => {
        if (await confirmDialog(`Remove "${d.domain}" from the allowlist? Runs targeting it will be blocked.`, { danger: true })) {
          await API.del(`/api/workspaces/${ws.id}/domains/${d.id}`); toast('Domain removed'); viewWorkspaces(root);
        }
      }, 'Remove domain')) : h('td', {})));

    const addRow = isAdmin()
      ? (() => {
          const domIn = input({ placeholder: 'example.com' });
          const ackChk = h('input', { type: 'checkbox' });
          return h('div', { class: 'add-domain-row' },
            domIn, h('label', { class: 'field-check small' }, ackChk, ' Authorized for testing'),
            button('Add domain', { icon: 'plus', onclick: async () => {
              await API.post(`/api/workspaces/${ws.id}/domains`, { domain: domIn.value, acknowledge: ackChk.checked });
              toast('Domain added to allowlist'); viewWorkspaces(root);
            } }));
        })()
      : null;

    root.append(h('div', { class: 'card ws-card' },
      h('div', { class: 'card-head' },
        h('div', {}, h('h2', {}, ws.name), h('p', { class: 'muted small' }, ws.description || '')),
        h('div', { style: 'display:flex;gap:8px;align-items:center' },
          pill(ws.confirm_before_submit ? 'ok' : 'off'),
          h('span', { class: 'muted small' }, ws.confirm_before_submit ? 'Submit confirmation required' : 'Submit confirmation waived'),
          isAdmin() ? iconBtn('trash', async () => {
            if (await confirmDialog(`Delete workspace "${ws.name}" and its allowlist?`, { danger: true })) {
              await API.del('/api/workspaces/' + ws.id); toast('Workspace deleted'); viewWorkspaces(root);
            }
          }, 'Delete workspace') : null)),
      ws.domains.length ? table(['Domain', '', '', ''], domRows) : h('p', { class: 'muted' }, 'No authorized domains yet — runs cannot start until one is added.'),
      addRow));
  }
}

// ---------------------------------------------------------------------------
// Browser profiles
// ---------------------------------------------------------------------------
async function viewProfiles(root) {
  const head = pageHead('Browser profiles', 'A profile binds an engine, a target OS and a workspace. Donut and Camoufox adapters are pending — the built-in fixture engine runs fully in simulation mode.');
  root.append(head, spinnerBlock());
  let data, ws;
  try {
    [data, ws] = await Promise.all([API.get('/api/profiles'), API.get('/api/workspaces')]);
  } catch (e) { root.innerHTML = ''; root.append(head, errorCard(e)); return; }
  root.innerHTML = '';
  head.append(canOperate() ? button('New profile', { cls: 'primary', icon: 'plus', onclick: () => newProfileModal(ws.workspaces, viewProfiles.bind(null, root)) }) : null);
  root.append(head);

  if (!data.profiles.length) {
    root.append(h('div', { class: 'card' }, emptyState('profile', 'No browser profiles', 'Profiles hold the engine + OS target binding for your sessions.',
      canOperate() ? button('New profile', { cls: 'primary', icon: 'plus', onclick: () => newProfileModal(ws.workspaces, viewProfiles.bind(null, root)) }) : null)));
    return;
  }
  root.append(h('div', { class: 'card' },
    table(['Label', 'Engine', 'OS target', 'Workspace', 'Status', 'Created', ''],
      data.profiles.map((p) => h('tr', {},
        h('td', {}, h('b', {}, p.label)),
        h('td', { class: 'mono' }, p.engine),
        h('td', {}, p.os_target),
        h('td', {}, p.workspace || '—'),
        h('td', {}, pill(p.engine === 'fixture' ? 'ready' : 'adapter')),
        h('td', { class: 'muted' }, fmtDate(p.created_at)),
        h('td', { class: 'right' },
          canOperate() ? iconBtn('trash', async () => {
            if (await confirmDialog(`Delete profile "${p.label}"?`, { danger: true })) {
              await API.del('/api/profiles/' + p.id); toast('Profile deleted'); viewProfiles(root);
            }
          }, 'Delete profile') : null))))));
}

function newProfileModal(workspaces, refresh) {
  const labelIn = input({ placeholder: 'e.g. QA-Win-Fixture' });
  const engineSel = select([
    { value: 'fixture', label: 'fixture — built-in simulation (implemented)' },
    { value: 'donut', label: 'donut — Donut/Wayfern adapter (pending)' },
    { value: 'camoufox', label: 'camoufox — Camoufox/Camoucat adapter (pending)' },
  ], 'fixture');
  const osSel = select(['windows', 'macos', 'linux', 'android', 'ios'], 'windows');
  const wsSel = select([{ value: '', label: '— none —' }, ...workspaces.map((w) => ({ value: String(w.id), label: w.name }))], '');
  const notesIn = input({ placeholder: 'optional notes' });
  openModal({
    title: 'New browser profile',
    body: h('div', {},
      field('Label', labelIn),
      field('Engine', engineSel, 'Capability honesty: unimplemented engines are listed as pending — the app never silently substitutes one.'),
      field('OS target', osSel, 'Only targets the engine natively supports are allowed once adapters land.'),
      field('Workspace', wsSel),
      field('Notes', notesIn)),
    footer: (close) => [
      h('button', { class: 'btn', onclick: close }, 'Cancel'),
      button('Create profile', { cls: 'primary', onclick: async () => {
        await API.post('/api/profiles', {
          label: labelIn.value, engine: engineSel.value, os_target: osSel.value,
          workspace_id: wsSel.value ? Number(wsSel.value) : null, notes: notesIn.value,
        });
        toast('Profile created'); close(); refresh && refresh();
      } }),
    ],
  });
}

// ---------------------------------------------------------------------------
// Network egress
// ---------------------------------------------------------------------------
async function viewNetwork(root) {
  const head = pageHead('Network egress', 'Egress profiles bind exit infrastructure to sessions. Secrets are never stored here — only an OS-keychain alias (secret_ref).');
  root.append(head, banner('warn', '<b>Capability status:</b> tunnel bring-up and probing adapters (proxy / WireGuard / Proton / ExpressVPN) are <b>pending</b> in this build. Registered profiles report <i>unverified</i> and never pretend to be active. See <b>docs/PROVIDER_MATRIX.md</b>.'),
    spinnerBlock());
  let data;
  try { data = await API.get('/api/egress'); } catch (e) { root.innerHTML = ''; root.append(head, errorCard(e)); return; }
  root.innerHTML = '';
  head.append(canOperate() ? button('New egress profile', { cls: 'primary', icon: 'plus', onclick: () => newEgressModal(viewNetwork.bind(null, root)) }) : null);
  root.append(head);
  if (!data.egress.length) {
    root.append(h('div', { class: 'card' }, emptyState('network', 'No egress profiles', 'Register proxy/VPN metadata now; tunnel adapters arrive with the next milestone.', null)));
    return;
  }
  root.append(h('div', { class: 'card' },
    table(['Label', 'Kind', 'Scope', 'Endpoint', 'Secret ref', 'Status', ''],
      data.egress.map((e) => h('tr', {},
        h('td', {}, h('b', {}, e.label)),
        h('td', {}, e.kind),
        h('td', {}, pill(e.scope === 'host' ? 'blocked' : 'active'), h('span', { class: 'muted small' }, ' ' + e.scope)),
        h('td', { class: 'mono' }, e.host ? `${e.host}${e.port ? ':' + e.port : ''}` : '—'),
        h('td', { class: 'mono muted' }, e.secret_ref || '—'),
        h('td', {}, pill(e.status)),
        h('td', { class: 'right' },
          canOperate() ? iconBtn('trash', async () => {
            if (await confirmDialog(`Delete egress profile "${e.label}"?`, { danger: true })) {
              await API.del('/api/egress/' + e.id); toast('Egress profile deleted'); viewNetwork(root);
            }
          }, 'Delete') : null))))));
}

function newEgressModal(refresh) {
  const labelIn = input({ placeholder: 'e.g. Office SOCKS5' });
  const kindSel = select(['proxy', 'wireguard', 'proton', 'expressvpn'], 'proxy');
  const scopeSel = select([{ value: 'profile', label: 'profile — only this browser profile uses it' }, { value: 'host', label: 'host — system-wide (exclusive lock)' }], 'profile');
  const hostIn = input({ placeholder: 'host / endpoint' });
  const portIn = input({ type: 'number', placeholder: 'port', min: 1, max: 65535 });
  const refIn = input({ placeholder: 'keychain alias, e.g. win-credman:office-socks' });
  openModal({
    title: 'New egress profile',
    body: h('div', {},
      field('Label', labelIn),
      field('Kind', kindSel),
      field('Scope', scopeSel, 'Host scope holds a global lock: ALL host traffic uses that tunnel.'),
      field('Endpoint', hostIn),
      field('Port', portIn),
      field('Secret reference', refIn, 'An alias into the OS keychain — never paste a raw secret.')),
    footer: (close) => [
      h('button', { class: 'btn', onclick: close }, 'Cancel'),
      button('Create', { cls: 'primary', onclick: async () => {
        await API.post('/api/egress', {
          label: labelIn.value, kind: kindSel.value, scope: scopeSel.value,
          host: hostIn.value, port: portIn.value ? Number(portIn.value) : null, secret_ref: refIn.value,
        });
        toast('Egress profile registered'); close(); refresh && refresh();
      } }),
    ],
  });
}

// ---------------------------------------------------------------------------
// Browser providers (v0.2 F1) — chromium / donut / camoufox
// ---------------------------------------------------------------------------
// Probe outcomes are kept per provider for the lifetime of the page so the
// Status column keeps showing the last real result instead of pretending.
const providerProbe = {};

async function viewProviders(root) {
  const head = pageHead('Browser providers', 'Choose which engine launches sessions: a local Chromium-family executable, the Donut API or a Camoufox launcher. API keys are sealed into the vault (AES-256-GCM) and are never returned by any API.');
  root.append(head, banner('info', '<b>Capability honesty:</b> a probe reports only what was actually found — an executable on disk, a reachable API or a launcher. Nothing is faked; see <b>docs/PROVIDER_MATRIX.md</b>.'),
    spinnerBlock());
  let data;
  try { data = await API.get('/api/providers'); } catch (e) { root.innerHTML = ''; root.append(head, errorCard(e)); return; }
  root.innerHTML = '';
  head.append(canOperate() ? button('New provider', { cls: 'primary', icon: 'plus', onclick: () => newProviderModal(viewProviders.bind(null, root)) }) : null);
  root.append(head);

  if (!data.providers.length) {
    root.append(h('div', { class: 'card' }, emptyState('plug', 'No browser providers yet',
      'Register a Chromium executable, a Donut API endpoint or a Camoufox launcher. Runs pick the enabled provider when launching their profile.',
      canOperate() ? button('New provider', { cls: 'primary', icon: 'plus', onclick: () => newProviderModal(viewProviders.bind(null, root)) }) : null)));
    return;
  }

  root.append(h('div', { class: 'card' },
    table(['Name', 'Kind', 'Endpoint / executable', 'Headless', 'API key', 'Status', 'Enabled', 'Created', ''],
      data.providers.map((p) => {
        const probe = providerProbe[p.id];
        const statusCell = probe
          ? h('td', { title: probe.detail }, pill(probe.status))
          : h('td', { title: 'Run a probe to check this provider' }, pill('unverified'));
        return h('tr', {},
          h('td', {}, h('b', {}, p.name)),
          h('td', { class: 'mono' }, p.kind),
          h('td', { class: 'mono muted' }, p.base_url || p.executable_path || p.profile_ref || '—'),
          h('td', {}, pill(p.headless ? 'ok' : 'off'), h('span', { class: 'muted small' }, p.headless ? ' yes' : ' no')),
          h('td', {}, pill(p.has_api_key ? 'ok' : 'off'), h('span', { class: 'muted small' }, p.has_api_key ? ' sealed' : ' none')),
          statusCell,
          h('td', {}, pill(p.enabled ? 'active' : 'off')),
          h('td', { class: 'muted' }, fmtDate(p.created_at)),
          h('td', { class: 'right' },
            canOperate() ? iconBtn('refresh', async () => {
              const res = await API.post('/api/providers/' + p.id + '/probe');
              providerProbe[p.id] = { status: res.status, detail: res.detail };
              toast('Probe "' + p.name + '": ' + res.status + ' — ' + res.detail, res.status === 'ready' ? 'ok' : 'warn');
              viewProviders(root);
            }, 'Probe health') : null,
            isAdmin() ? iconBtn('edit', () => editProviderModal(p, viewProviders.bind(null, root)), 'Edit provider') : null,
            isAdmin() ? iconBtn('trash', async () => {
              if (await confirmDialog(`Delete provider "${p.name}"?`, { danger: true })) {
                await API.del('/api/providers/' + p.id); toast('Provider deleted'); viewProviders(root);
              }
            }, 'Delete provider') : null));
      }))));
}

const PROVIDER_KINDS = [
  { value: 'chromium', label: 'chromium — local Chromium/Chrome/Edge/Brave (implemented)' },
  { value: 'donut', label: 'donut — Donut remote-browser API (implemented)' },
  { value: 'camoufox', label: 'camoufox — Camoufox stealth launcher (implemented)' },
];

function providerFormBody(p) {
  const kindSel = select(PROVIDER_KINDS, p ? p.kind : 'chromium');
  const nameIn = input({ placeholder: 'e.g. Local Chrome', value: p ? p.name : '' });
  const exeIn = input({ placeholder: 'e.g. C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe (optional — auto-detected if empty)', value: p ? p.executable_path : '' });
  const urlIn = input({ placeholder: 'e.g. http://127.0.0.1:5055', value: p ? p.base_url : '' });
  const refIn = input({ placeholder: 'Donut profile reference (optional)', value: p ? p.profile_ref : '' });
  const headlessChk = h('input', { type: 'checkbox', checked: p ? p.headless : false });
  const enabledChk = h('input', { type: 'checkbox', checked: p ? p.enabled : true });
  const keyIn = input({ type: 'password', placeholder: p && p.has_api_key ? 'stored — leave empty to keep' : 'provider API key (optional)' });
  const clearKeyChk = h('input', { type: 'checkbox' });
  return {
    kindSel, nameIn, exeIn, urlIn, refIn, headlessChk, enabledChk, keyIn, clearKeyChk,
    node: h('div', {},
      field('Kind', kindSel, 'chromium launches a local executable; donut talks to a remote API; camoufox wraps a stealth launcher.'),
      field('Name', nameIn),
      field('Executable path (chromium)', exeIn, 'Leave empty to auto-detect a Chromium-family browser on PATH.'),
      field('Base URL (donut)', urlIn, 'API root of the Donut service, without /v1.'),
      field('Profile reference (donut)', refIn),
      field('API key', keyIn, 'Sealed with AES-256-GCM before it touches the database; it can never be read back.'),
      p && p.has_api_key ? h('label', { class: 'field-check', style: 'margin:4px 0 10px' }, clearKeyChk, ' Remove the stored API key') : null,
      h('div', { style: 'display:flex;gap:18px;margin:6px 0 4px' },
        h('label', { class: 'field-check' }, headlessChk, ' Headless'),
        h('label', { class: 'field-check' }, enabledChk, ' Enabled'))),
  };
}

function newProviderModal(refresh) {
  const f = providerFormBody(null);
  openModal({
    title: 'New browser provider',
    body: f.node,
    footer: (close) => [
      h('button', { class: 'btn', onclick: close }, 'Cancel'),
      button('Create provider', { cls: 'primary', onclick: async () => {
        const body = {
          kind: f.kindSel.value, name: f.nameIn.value,
          executable_path: f.exeIn.value, base_url: f.urlIn.value, profile_ref: f.refIn.value,
          headless: f.headlessChk.checked, enabled: f.enabledChk.checked,
        };
        if (f.keyIn.value.trim()) body.api_key = f.keyIn.value;
        await API.post('/api/providers', body);
        toast('Provider created'); close(); refresh && refresh();
      } }),
    ],
  });
}

function editProviderModal(p, refresh) {
  const f = providerFormBody(p);
  openModal({
    title: 'Edit provider — ' + p.name,
    body: f.node,
    footer: (close) => [
      h('button', { class: 'btn', onclick: close }, 'Cancel'),
      button('Save changes', { cls: 'primary', onclick: async () => {
        const body = {
          kind: f.kindSel.value, name: f.nameIn.value,
          executable_path: f.exeIn.value, base_url: f.urlIn.value, profile_ref: f.refIn.value,
          headless: f.headlessChk.checked, enabled: f.enabledChk.checked,
        };
        if (f.clearKeyChk.checked) body.api_key = '';
        else if (f.keyIn.value.trim()) body.api_key = f.keyIn.value;
        await API.patch('/api/providers/' + p.id, body);
        toast('Provider updated'); close(); refresh && refresh();
      } }),
    ],
  });
}

// ---------------------------------------------------------------------------
// Recipes
// ---------------------------------------------------------------------------
async function viewRecipes(root) {
  const head = pageHead('Recipes', 'Captured flows: policy-checked at publish, sealed with AES-256-GCM, executed by the isolated runner.');
  root.append(head, spinnerBlock());
  let data;
  try { data = await API.get('/api/recipes'); } catch (e) { root.innerHTML = ''; root.append(head, errorCard(e)); return; }
  root.innerHTML = '';
  head.append(canOperate() ? button('New recipe', { cls: 'primary', icon: 'plus', onclick: () => newRecipeModal(viewRecipes.bind(null, root)) }) : null);
  root.append(head);
  if (!data.recipes.length) {
    root.append(h('div', { class: 'card' }, emptyState('recipe', 'No recipes yet',
      'A recipe captures a signup or test flow as ordered steps, gets policy-checked, and is sealed before running.',
      canOperate() ? button('New recipe', { cls: 'primary', icon: 'plus', onclick: () => newRecipeModal(viewRecipes.bind(null, root)) }) : null)));
    return;
  }
  root.append(h('div', { class: 'card' },
    table(['Name', 'Domain', 'Status', 'Version', 'Updated', ''],
      data.recipes.map((r) => h('tr', { onclick: () => { location.hash = '#/recipes/' + r.id; }, style: 'cursor:pointer' },
        h('td', {}, h('b', {}, r.name)),
        h('td', { class: 'mono' }, r.domain),
        h('td', {}, pill(r.status)),
        h('td', { class: 'mono' }, r.version ? 'v' + r.version : '—'),
        h('td', { class: 'muted' }, fmtDate(r.updated_at)),
        h('td', { class: 'right' }, h('a', { class: 'link', href: '#/recipes/' + r.id }, 'Open →')))))));
}

function newRecipeModal(refresh) {
  const nameIn = input({ placeholder: 'e.g. Fixture signup flow' });
  const domIn = input({ placeholder: '127.0.0.1' });
  const descIn = input({ placeholder: 'what does this flow test?' });
  openModal({
    title: 'New recipe',
    body: h('div', {},
      field('Name', nameIn),
      field('Target domain', domIn, 'Must exactly match an allowlisted domain (no scheme, no path).'),
      field('Description', descIn)),
    footer: (close) => [
      h('button', { class: 'btn', onclick: close }, 'Cancel'),
      button('Create & open editor', { cls: 'primary', onclick: async () => {
        const r = await API.post('/api/recipes', { name: nameIn.value, domain: domIn.value, description: descIn.value, steps: defaultSteps() });
        toast('Recipe created — add steps, then publish'); close();
        location.hash = '#/recipes/' + r.id;
        refresh && refresh();
      } }),
    ],
  });
}

function defaultSteps() {
  return [
    { name: 'Open fixture signup', kind: 'navigate', ms: 600, human_gate: false },
    { name: 'Fill test credentials', kind: 'fill', ms: 400, human_gate: false },
    { name: 'Confirm final submit', kind: 'submit', ms: 500, human_gate: true },
  ];
}

// ---------------------------------------------------------------------------
// Recipe editor
// ---------------------------------------------------------------------------
async function viewRecipeEditor(root, id) {
  root.append(spinnerBlock());
  let r;
  try { r = await API.get('/api/recipes/' + id); } catch (e) { root.innerHTML = ''; root.append(errorCard(e)); return; }
  root.innerHTML = '';

  const head = pageHead(r.name, `Target ${r.domain} · status ${r.status}${r.version ? ' · sealed v' + r.version : ''}`);
  head.append(button('Back to recipes', { icon: 'chevronDown', onclick: () => { location.hash = '#/recipes'; } }));
  root.append(head);

  // --- details card
  const nameIn = input({ value: r.name });
  const domIn = input({ value: r.domain });
  const descIn = input({ value: r.description });
  const stepsWrap = h('div', { class: 'steps-wrap' });
  const renderSteps = () => {
    stepsWrap.innerHTML = '';
    if (!r.steps.length) stepsWrap.append(h('p', { class: 'muted' }, 'No steps yet.'));
    r.steps.forEach((s, i) => {
      const nameEl = input({ value: s.name });
      nameEl.addEventListener('input', () => { s.name = nameEl.value; });
      const kindEl = select(['navigate', 'fill', 'click', 'select', 'check', 'upload', 'wait', 'checkpoint', 'submit'], s.kind);
      kindEl.addEventListener('change', () => { s.kind = kindEl.value; renderSteps(); });
      const msEl = input({ type: 'number', value: s.ms, min: 100, max: 10000 });
      msEl.addEventListener('input', () => { s.ms = Number(msEl.value) || 400; });
      const gateChk = h('input', { type: 'checkbox', checked: s.human_gate || undefined });
      gateChk.addEventListener('change', () => { s.human_gate = gateChk.checked; });
      stepsWrap.append(h('div', { class: 'step-row' },
        h('span', { class: 'step-num mono' }, String(i + 1)),
        nameEl, kindEl, msEl,
        h('label', { class: 'field-check small gate-chk', title: 'Pause for a human before this step' }, gateChk, ' gate'),
        iconBtn('chevronUp', () => { if (i > 0) { [r.steps[i - 1], r.steps[i]] = [r.steps[i], r.steps[i - 1]]; renderSteps(); } }),
        iconBtn('chevronDown', () => { if (i < r.steps.length - 1) { [r.steps[i + 1], r.steps[i]] = [r.steps[i], r.steps[i + 1]]; renderSteps(); } }),
        iconBtn('trash', () => { r.steps.splice(i, 1); renderSteps(); })));
    });
  };
  renderSteps();

  root.append(h('div', { class: 'grid-2' },
    h('div', { class: 'card' },
      h('div', { class: 'card-head' }, h('h2', {}, 'Flow details'),
        canOperate() ? button('Save draft', { icon: 'check', onclick: async () => {
          await API.put('/api/recipes/' + id, { name: nameIn.value, domain: domIn.value, description: descIn.value, steps: r.steps });
          toast('Draft saved — publish to seal a new version'); viewRecipeEditor(root, id);
        } }) : null),
      field('Name', nameIn), field('Target domain', domIn), field('Description', descIn),
      h('div', { class: 'field' },
        h('label', { class: 'field-label' }, 'Notes'),
        h('div', { class: 'muted small' }, 'Inputs (emails, credentials) are provided at run time — never baked into the recipe. Sensitive fields become placeholders.'))),

    h('div', { class: 'card' },
      h('div', { class: 'card-head' }, h('h2', {}, 'Steps'),
        canOperate() ? button('Add step', { icon: 'plus', onclick: () => { r.steps.push({ name: '', kind: 'click', ms: 400, human_gate: false }); renderSteps(); } }) : null),
      stepsWrap,
      h('p', { class: 'muted small', style: 'margin:12px 0 0' },
        'Kinds: navigate · fill · click · select · check · upload · wait · checkpoint · submit. The submit step must be last; it pauses for human confirmation when a gate is set.'))));

  // --- publish card
  const policy = r.policy_result ? JSON.parse(r.policy_result) : null;
  const publishCard = h('div', { class: 'card' },
    h('div', { class: 'card-head' }, h('h2', {}, 'Publish & seal'), pill(r.status)),
    policy ? (policy.ok
      ? banner('info', 'Policy check passed' + (policy.warnings.length ? ' with warnings: ' + policy.warnings.join('; ') : '.'))
      : banner('warn', 'Policy violations: ' + policy.violations.join('; '))) : null,
    h('div', { class: 'publish-meta' },
      h('div', {}, h('span', { class: 'muted small' }, 'Sealed version'), h('div', { class: 'mono' }, r.version ? 'v' + r.version : '—')),
      h('div', {}, h('span', { class: 'muted small' }, 'Package hash (SHA-256)'), fmtHash(r.package_hash))),
    canOperate() ? h('div', { style: 'display:flex;gap:10px;margin-top:16px' },
      button('Publish sealed version', { cls: 'primary', icon: 'lock', onclick: async () => {
        await API.put('/api/recipes/' + id, { name: nameIn.value, domain: domIn.value, description: descIn.value, steps: r.steps });
        try {
          const res = await API.post(`/api/recipes/${id}/publish`);
          toast(`Published sealed v${res.version} — hash ${res.package_hash.slice(0, 10)}…`);
          viewRecipeEditor(root, id);
        } catch (e) {
          let msg = e.message;
          try { const parsed = JSON.parse(e.message); msg = parsed.violations.join(' · ') || 'Policy check failed'; } catch (err) { /* plain message */ }
          toast(msg, 'error');
        }
      } })) : null,
    h('p', { class: 'muted small', style: 'margin-top:12px' },
      'Publishing runs the static policy checker, then seals the package with AES-256-GCM (AAD-bound to recipe id + version). Only the encrypted envelope is stored; the runner decrypts it in memory.'));

  root.append(publishCard);

  // --- versions
  let v;
  try { v = await API.get(`/api/recipes/${id}/versions`); } catch (e) { v = { versions: [] }; }
  if (v.versions.length) {
    root.append(h('div', { class: 'card' },
      h('div', { class: 'card-head' }, h('h2', {}, 'Version history')),
      table(['Version', 'Package hash', 'Published by', 'At'],
        v.versions.map((x) => h('tr', {},
          h('td', { class: 'mono' }, 'v' + x.version),
          h('td', {}, fmtHash(x.package_hash)),
          h('td', {}, x.created_by),
          h('td', { class: 'muted' }, fmtDate(x.created_at)))))));
  }
}

// ---------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------
async function viewRuns(root) {
  const head = pageHead('Runs', 'Every run passes preflight → launch → steps → (human gate) → verify. Failed preflight never falls back to direct traffic.');
  root.append(head, spinnerBlock());
  let data, profiles, recipes, egress;
  try {
    [data, profiles, recipes, egress] = await Promise.all([
      API.get('/api/runs'), API.get('/api/profiles'), API.get('/api/recipes'), API.get('/api/egress')]);
  } catch (e) { root.innerHTML = ''; root.append(head, errorCard(e)); return; }
  root.innerHTML = '';
  head.append(canOperate() ? button('New run', { cls: 'primary', icon: 'plus', onclick: () => newRunModal() }) : null);
  root.append(head);
  if (!data.runs.length) {
    root.append(h('div', { class: 'card' }, emptyState('play', 'No runs yet', 'Launch a published recipe against a browser profile.',
      canOperate() ? button('New run', { cls: 'primary', icon: 'plus', onclick: () => newRunModal() }) : null)));
    return;
  }
  root.append(h('div', { class: 'card' },
    table(['#', 'Recipe', 'Profile', 'Status', 'Gate', 'Started by', 'Started', 'Finished', ''],
      data.runs.map((r) => h('tr', { onclick: () => { location.hash = '#/runs/' + r.id; }, style: 'cursor:pointer' },
        h('td', { class: 'mono' }, '#' + r.id),
        h('td', {}, r.recipe),
        h('td', {}, r.profile || '—'),
        h('td', {}, pill(r.status)),
        h('td', {}, r.gate_required ? pill('ok') : pill('off')),
        h('td', { class: 'muted' }, r.started_by),
        h('td', { class: 'muted' }, fmtDate(r.started_at)),
        h('td', { class: 'muted' }, r.finished_at ? fmtDate(r.finished_at) : '—'),
        h('td', { class: 'right' }, h('a', { class: 'link', href: '#/runs/' + r.id }, 'Open →')))))));
}

async function newRunModal(afterCreate) {
  let recipes, profiles, egress;
  try {
    [recipes, profiles, egress] = await Promise.all([API.get('/api/recipes'), API.get('/api/profiles'), API.get('/api/egress')]);
  } catch (e) { toast(e.message, 'error'); return; }
  const published = recipes.recipes.filter((r) => r.status === 'published');
  if (!published.length) { toast('No published recipes — publish one first (Recipes).', 'error'); return; }
  if (!profiles.profiles.length) { toast('Create a browser profile first (Profiles).', 'error'); return; }
  const recipeSel = select(published.map((r) => ({ value: String(r.id), label: `${r.name} (${r.domain})` })), String(published[0].id));
  const profileSel = select(profiles.profiles.map((p) => ({ value: String(p.id), label: `${p.label} — ${p.engine}` })), String(profiles.profiles[0].id));
  const egressSel = select([{ value: '', label: '— none —' }, ...egress.egress.map((e) => ({ value: String(e.id), label: `${e.label} (${e.kind}/${e.scope})` }))], '');
  openModal({
    title: 'New run',
    body: h('div', {},
      field('Recipe', recipeSel, 'Only published (sealed) recipes can run.'),
      field('Browser profile', profileSel, 'One active run per profile.'),
      field('Egress (optional)', egressSel, 'Attach once tunnel adapters land; metadata only for now.')),
    footer: (close) => [
      h('button', { class: 'btn', onclick: close }, 'Cancel'),
      button('Launch run', { cls: 'primary', icon: 'play', onclick: async () => {
        const res = await API.post('/api/runs', {
          recipe_id: Number(recipeSel.value), profile_id: Number(profileSel.value),
          egress_id: egressSel.value ? Number(egressSel.value) : null,
        });
        toast('Run #' + res.id + ' started'); close();
        if (afterCreate) afterCreate();
        location.hash = '#/runs/' + res.id;
      } }),
    ],
  });
}

// ---------------------------------------------------------------------------
// Run detail + timeline
// ---------------------------------------------------------------------------
async function viewRunDetail(root, id) {
  root.append(spinnerBlock());
  let data;
  try { data = await API.get('/api/runs/' + id); } catch (e) { root.innerHTML = ''; root.append(errorCard(e)); return; }
  root.innerHTML = '';
  const run = data.run;

  const head = pageHead('Run #' + run.id, `${run.recipe} → ${run.profile || 'no profile'} · started by ${run.started_by} · ${run.mode} mode`);
  head.append(button('Back to runs', { icon: 'chevronDown', onclick: () => { location.hash = '#/runs'; } }));
  root.append(head);

  const statusRow = h('div', { class: 'run-status-row' },
    pill(run.status),
    run.gate_required ? h('span', { class: 'chip' }, h('span', { html: icon('lock', 12) }), ' human gate on submit') : h('span', { class: 'chip muted-chip' }, 'no gate'),
    h('span', { class: 'chip muted-chip' }, 'started ' + fmtDate(run.started_at)),
    run.finished_at ? h('span', { class: 'chip muted-chip' }, 'finished ' + fmtDate(run.finished_at)) : null);

  if (run.error_code) {
    root.append(banner(run.status === 'succeeded' ? 'info' : 'warn',
      `<b>${run.error_code}</b> — ${REMEDIATION[run.error_code] || ''}`));
  }

  // gate panel
  if (run.status === 'waiting_for_human') {
    root.append(h('div', { class: 'card gate-card' },
      h('div', { class: 'gate-icon', html: icon('lock', 26) }),
      h('div', { class: 'gate-text' },
        h('h2', {}, 'Human checkpoint'),
        h('p', { class: 'muted' }, 'The flow is paused immediately before an irreversible submit. Review the profile and target, then confirm — or cancel the run. It expires automatically after 15 minutes.')),
      h('div', { class: 'gate-actions' },
        button('I solved it — resume', { cls: 'primary', icon: 'check', onclick: async () => {
          await API.post(`/api/runs/${id}/approve`); toast('Resumed — submit will now execute');
        } }),
        button('Cancel run', { cls: 'danger', icon: 'stop', onclick: async () => {
          await API.post(`/api/runs/${id}/cancel`); toast('Run cancelled');
        } }))));
  } else if (ACTIVE_RUN_STATES.includes(run.status) && canOperate()) {
    root.append(h('div', { style: 'display:flex;gap:10px;margin-bottom:16px' },
      button('Cancel run', { cls: 'danger', icon: 'stop', onclick: async () => {
        if (await confirmDialog('Cancel run #' + id + '?')) { await API.post(`/api/runs/${id}/cancel`); toast('Run cancelled'); }
      } })));
  }

  root.append(statusRow,
    h('div', { class: 'card', style: 'margin-top:16px' },
      h('div', { class: 'card-head' }, h('h2', {}, 'Timeline'),
        ACTIVE_RUN_STATES.includes(run.status) ? h('span', { class: 'live-chip' }, h('span', { class: 'live-dot' }), ' live') : null),
      timelineEl(data.steps)));

  if (ACTIVE_RUN_STATES.includes(run.status)) {
    const timer = setInterval(async () => {
      if (!document.body.contains(root)) { clearInterval(timer); return; }
      try {
        const fresh = await API.get('/api/runs/' + id);
        if (!ACTIVE_RUN_STATES.includes(fresh.run.status)) {
          clearInterval(timer);
          viewRunDetail(root, id);
          return;
        }
        // Status transitions must re-render: the gate card appears exactly
        // when the run enters waiting_for_human and must be gone afterwards.
        const hasGate = !!root.querySelector('.gate-card');
        const gateNow = fresh.run.status === 'waiting_for_human';
        if (gateNow !== hasGate) {
          clearInterval(timer);
          viewRunDetail(root, id);
          return;
        }
        const tl = root.querySelector('.timeline');
        if (tl) tl.replaceWith(timelineEl(fresh.steps));
      } catch (e) { clearInterval(timer); }
    }, 1200);
    window.__timers.push(timer);
  }
}

function timelineEl(steps) {
  return h('ol', { class: 'timeline' },
    steps.map((s) => {
      const cls = s.status === 'done' ? 'ok' : s.status === 'running' ? 'run' : s.status === 'failed' ? 'fail' : 'idle';
      return h('li', { class: 'tl-item ' + cls },
        h('div', { class: 'tl-dot', html: icon(s.status === 'done' ? 'check' : s.status === 'failed' ? 'x' : 'clock', 12) }),
        h('div', { class: 'tl-body' },
          h('div', { class: 'tl-head' }, h('b', {}, s.name), pill(s.status)),
          s.detail ? h('div', { class: 'tl-detail' }, s.detail) : null,
          h('div', { class: 'tl-time muted small' }, s.finished_at ? fmtDate(s.finished_at) : '')));
    }));
}

// ---------------------------------------------------------------------------
// CAPTCHA policy
// ---------------------------------------------------------------------------
async function viewCaptcha(root) {
  const head = pageHead('CAPTCHA policy', 'Detector runs before and after every scripted step. Default is off — detected challenges pause the run for a human.');
  root.append(head, spinnerBlock());
  let s;
  try { s = await API.get('/api/settings'); } catch (e) { root.innerHTML = ''; root.append(head, errorCard(e)); return; }
  root.innerHTML = '';
  head.append(pill(s.captcha_mode));
  root.append(head);

  const offRadio = h('input', { type: 'radio', name: 'capmode', checked: s.captcha_mode === 'off' || undefined });
  const autoRadio = h('input', { type: 'radio', name: 'capmode', checked: s.captcha_mode === 'auto' || undefined });

  const providers = table(['Provider', 'Status', 'Notes'], [
    h('tr', {}, h('td', {}, '2Captcha'), h('td', {}, pill('pending')), h('td', { class: 'muted' }, 'Adapter interface defined; implementation pending')),
    h('tr', {}, h('td', {}, 'Anti-Captcha'), h('td', {}, pill('pending')), h('td', { class: 'muted' }, 'Adapter interface defined; implementation pending')),
    h('tr', {}, h('td', {}, 'CapSolver'), h('td', {}, pill('pending')), h('td', { class: 'muted' }, 'Adapter interface defined; implementation pending')),
    h('tr', {}, h('td', {}, 'Custom (generic)'), h('td', {}, pill('pending')), h('td', { class: 'muted' }, 'Documented-provider REST adapter')),
    h('tr', {}, h('td', {}, h('b', {}, 'Human handoff')), h('td', {}, pill('ready')), h('td', { class: 'muted' }, 'Implemented: run pauses, operator solves in the visible browser, resume from the exact step')),
  ]);

  root.append(
    h('div', { class: 'grid-2' },
      h('div', { class: 'card' },
        h('div', { class: 'card-head' }, h('h2', {}, 'Mode'), pill(s.captcha_mode)),
        h('label', { class: 'mode-option' }, offRadio, h('div', {}, h('b', {}, 'off (recommended default)'), h('p', { class: 'muted small' }, 'Detected challenges transition the run to WAITING_FOR_HUMAN. The operator solves it in the browser and resumes from the exact step.'))),
        h('label', { class: 'mode-option' }, autoRadio, h('div', {}, h('b', {}, 'auto'), h('p', { class: 'muted small' }, 'Configured provider APIs solve challenges within budgets and cost caps; failures fall back to human handoff.'))),
        banner('warn', '<b>Honest status:</b> provider adapters are not implemented in this build. In <i>auto</i> mode every challenge falls back to the human-handoff path until an adapter lands.'),
        isAdmin() ? button('Save mode', { cls: 'primary', icon: 'check', onclick: async () => {
          await API.put('/api/settings', { captcha_mode: autoRadio.checked ? 'auto' : 'off' });
          toast('CAPTCHA mode saved'); viewCaptcha(root);
        } }) : null),
      h('div', { class: 'card' },
        h('div', { class: 'card-head' }, h('h2', {}, 'Solvers')),
        providers)));
}

// ---------------------------------------------------------------------------
// Audit log
// ---------------------------------------------------------------------------
async function viewAudit(root) {
  const head = pageHead('Audit log', 'Append-only, hash-chained (SHA-256 over the previous hash). Consent acknowledgements, publishes, gates and key operations land here.');
  root.append(head, h('div', { class: 'chip' }, h('span', { html: icon('lock', 12) }), ' hash-chained'), spinnerBlock());
  let data;
  try { data = await API.get('/api/audit'); } catch (e) { root.innerHTML = ''; root.append(head, errorCard(e)); return; }
  root.innerHTML = '';
  root.append(head);
  root.append(h('div', { class: 'run-status-row' },
    data.chain_ok ? pill('ok') : pill('fail'),
    h('span', { class: 'muted small' }, data.chain_ok ? 'Hash chain verified — no tampering detected' : 'CHAIN BROKEN — audit log has been modified or corrupted')));
  if (!data.events.length) { root.append(h('div', { class: 'card' }, emptyState('audit', 'No events yet', 'Actions will appear here as they happen.'))); return; }
  root.append(h('div', { class: 'card' },
    table(['#', 'Time', 'Actor', 'Action', 'Scope', 'Result', 'Details', 'Chain'],
      data.events.map((ev) => h('tr', {},
        h('td', { class: 'mono muted' }, String(ev.id)),
        h('td', { class: 'mono muted', title: fmtDate(ev.ts) }, new Date(ev.ts).toLocaleTimeString(undefined, { hour12: false, hour: '2-digit', minute: '2-digit', second: '2-digit' })),
        h('td', {}, ev.actor),
        h('td', {}, h('b', {}, ev.action)),
        h('td', { class: 'muted' }, ev.scope || '—'),
        h('td', {}, pill(ev.result === 'ok' ? 'ok' : ev.result)),
        h('td', { class: 'muted small' }, ev.details || '—'),
        h('td', {}, fmtHash(ev.hash)))))));
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------
async function viewSettings(root) {
  const head = pageHead('Settings', 'Global run policy and account security.');
  root.append(head, spinnerBlock());
  let s;
  try { s = await API.get('/api/settings'); } catch (e) { root.innerHTML = ''; root.append(head, errorCard(e)); return; }
  root.innerHTML = '';
  root.append(head);

  const confirmChk = h('input', { type: 'checkbox', checked: s.require_submit_confirmation || undefined });
  const maxIn = input({ type: 'number', value: s.max_concurrent_runs, min: 1, max: 8 });

  const curIn = input({ type: 'password', placeholder: 'current password' });
  const newIn = input({ type: 'password', placeholder: 'new password (min 8 chars)' });

  root.append(
    h('div', { class: 'grid-2' },
      h('div', { class: 'card' },
        h('div', { class: 'card-head' }, h('h2', {}, 'Run policy'),
          isAdmin() ? button('Save', { cls: 'primary', icon: 'check', onclick: async () => {
            await API.put('/api/settings', { require_submit_confirmation: confirmChk.checked, max_concurrent_runs: Number(maxIn.value) || 2 });
            toast('Settings saved'); App.settings = await API.get('/api/settings');
          } }) : null),
        h('div', { class: 'field' }, h('label', { class: 'field-check' }, confirmChk, ' Require human confirmation before the final submit')),
        h('p', { class: 'muted small', style: 'margin:6px 0 16px' }, 'Workspace-level acknowledgement can waive this; the waiver is recorded in the audit log.'),
        field('Max concurrent runs', maxIn, 'Global cap (1-8). One active run per profile always applies.'),
        banner('info', 'Runs never fall back to direct traffic when egress fails, and retries only apply to idempotent steps.')),
      h('div', { class: 'card' },
        h('div', { class: 'card-head' }, h('h2', {}, 'Account security')),
        field('Current password', curIn),
        field('New password', newIn, 'Changing it revokes all your sessions.'),
        button('Change password', { icon: 'key', onclick: async () => {
          await API.post('/api/me/password', { current_password: curIn.value, new_password: newIn.value });
          toast('Password changed — sign in again');
          setTimeout(() => location.reload(), 600);
        } }))),
    h('div', { class: 'card' },
      h('div', { class: 'card-head' }, h('h2', {}, 'About')),
      h('div', { class: 'about-grid' },
        h('div', {}, h('span', { class: 'muted small' }, 'Version'), h('div', { class: 'mono' }, 'v' + s.version)),
        h('div', {}, h('span', { class: 'muted small' }, 'Signed in as'), h('div', {}, App.me.username + ' (' + App.me.role + ')')),
        h('div', {}, h('span', { class: 'muted small' }, 'Storage'), h('div', { class: 'mono' }, './data (SQLite, WAL)')),
        h('div', {}, h('span', { class: 'muted small' }, 'Vault'), h('div', {}, 'AES-256-GCM envelope'))),
      banner('info', '<b>Honest protection boundary:</b> local encryption protects against casual access, backups and file inspection — but a machine administrator can extract material while a process runs. See docs/SECURITY.md.')));
}

// helpers -------------------------------------------------------------------
function pageHead(title, subtitle) {
  return h('div', { class: 'page-head' },
    h('div', {}, h('h1', {}, title), subtitle ? h('p', { class: 'muted page-sub' }, subtitle) : null));
}

window.VIEWS = {
  dashboard: viewDashboard,
  users: viewUsers,
  workspaces: viewWorkspaces,
  profiles: viewProfiles,
  providers: viewProviders,
  network: viewNetwork,
  recipes: viewRecipes,
  recipeEditor: viewRecipeEditor,
  runs: viewRuns,
  runDetail: viewRunDetail,
  captcha: viewCaptcha,
  audit: viewAudit,
  settings: viewSettings,
  newRunModal,
};

})();
