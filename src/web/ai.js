(function () {
// BrowserOps Console — AI assistant drawer (v0.2 F7)
/* global UI, API, App */
const { h, icon, toast, input, field, button, spinnerBlock } = UI;

const AIDrawer = {
  el: null,          // drawer root element
  log: null,         // message log
  sessionsEl: null,  // session strip
  inputEl: null,
  open: false,
  settingsMode: false,
  sessionId: null,   // active session (null = new chat on first message)
  sessions: [],
  settings: null,    // GET /api/settings/ai result
  busy: false,

  get canUse() {
    return App.me && (App.me.role === 'admin' || App.me.role === 'operator');
  },
  get isAdmin() {
    return App.me && App.me.role === 'admin';
  },
  get configured() {
    return !!(this.settings && this.settings.model && String(this.settings.model).trim());
  },

  // Called by app.js after the shell renders (and again after re-login).
  init() {
    const host = document.getElementById('ai-root');
    if (!host) return;
    host.innerHTML = '';
    this.el = null; this.log = null; this.sessionsEl = null; this.inputEl = null;
    this.open = false; this.settingsMode = false;
    this.sessionId = null; this.sessions = []; this.settings = null; this.busy = false;
    this.build(host);
    this.reload(); // async: settings + sessions
  },

  build(host) {
    this.el = h('aside', { class: 'ai-drawer', 'aria-label': 'AI assistant' },
      // header ------------------------------------------------------------
      h('div', { class: 'ai-head' },
        h('div', { class: 'ai-title', html: icon('sparkles', 16) + '<span>AI assistant</span>' }),
        h('div', { style: 'display:flex;gap:6px' },
          this.isAdmin ? h('button', { class: 'icon-btn', title: 'AI settings', html: icon('settings', 15), onclick: () => this.showSettings() }) : null,
          h('button', { class: 'icon-btn', title: 'Close', html: icon('x', 16), onclick: () => this.close() }))),
      // sessions strip ------------------------------------------------------
      this.sessionsEl = h('div', { class: 'ai-sessions' }),
      // chat log -----------------------------------------------------------
      this.log = h('div', { class: 'ai-log' },
        h('div', { class: 'ai-empty' },
          h('div', { class: 'empty-icon', html: icon('sparkles', 28) }),
          h('div', { class: 'empty-title' }, 'Ask the assistant'),
          h('div', { class: 'empty-hint' },
            'It can list recipes, runs, profiles, providers and the allowlist, create or run recipes, and open the explorer. Destructive actions always ask for approval first.'))),
      // input row -----------------------------------------------------------
      h('div', { class: 'ai-input-row' },
        this.inputEl = h('input', { class: 'input', type: 'text', placeholder: 'Message the assistant…', disabled: true,
          onkeydown: (e) => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); this.send(); } } }),
        button('Send', { cls: 'primary', icon: 'send', onclick: () => this.send() })));
    host.append(this.el);
  },

  // data --------------------------------------------------------------------
  async reload() {
    try {
      const [s, sess] = await Promise.all([API.get('/api/settings/ai'), API.get('/api/ai/sessions')]);
      this.settings = s;
      this.sessions = sess.sessions || [];
    } catch (e) {
      this.settings = null; this.sessions = [];
    }
    this.renderSessions();
    this.inputEl.disabled = !this.canUse;
    this.inputEl.placeholder = this.canUse ? 'Message the assistant…' : 'AI assistant is available to operators and admins';
    if (!this.log.children.length) this.renderWelcome();
  },

  renderWelcome() {
    this.log.innerHTML = '';
    if (!this.canUse) {
      this.log.append(h('div', { class: 'ai-empty' },
        h('div', { class: 'empty-icon', html: icon('lock', 24) }),
        h('div', { class: 'empty-title' }, 'Not available for viewers'),
        h('div', { class: 'empty-hint' }, 'Ask an admin or operator to use the assistant.')));
      return;
    }
    if (!this.configured) {
      this.log.append(h('div', { class: 'ai-empty' },
        h('div', { class: 'empty-icon', html: icon('sparkles', 28) }),
        h('div', { class: 'empty-title' }, 'AI is not configured yet'),
        h('div', { class: 'empty-hint' },
          this.isAdmin
            ? 'Set the OpenAI-compatible base URL and model in AI settings (gear icon above), then send a test message.'
            : 'An administrator needs to configure the model in AI settings.')));
      return;
    }
    this.log.append(h('div', { class: 'ai-empty' },
      h('div', { class: 'empty-icon', html: icon('sparkles', 28) }),
      h('div', { class: 'empty-title' }, 'Ask the assistant'),
      h('div', { class: 'empty-hint' },
        'It can list recipes, runs, profiles, providers and the allowlist, create or run recipes, and open the explorer. Destructive actions always ask for approval first.')));
  },

  renderSessions() {
    const strip = this.sessionsEl;
    strip.innerHTML = '';
    strip.append(h('div', { class: 'ai-sess-title', style: 'display:flex;align-items:center;justify-content:space-between' },
      h('span', { class: 'muted', style: 'font-size:10.5px;text-transform:uppercase;letter-spacing:.06em' }, 'Sessions'),
      h('a', { class: 'link', style: 'font-size:11px;cursor:pointer', onclick: () => this.newChat() }, '+ New chat')));
    if (!this.sessions.length) {
      strip.append(h('div', { class: 'ai-sess muted' }, 'No sessions yet — say hello.'));
      return;
    }
    for (const s of this.sessions) {
      strip.append(h('div', {
        class: 'ai-sess' + (s.id === this.sessionId ? ' active' : ''),
        title: s.title,
        onclick: () => this.loadSession(s.id),
      }, `#${s.id} · ${s.title}`));
    }
  },

  // visibility ----------------------------------------------------------------
  toggle() { this.open ? this.close() : this.show(); },
  show() {
    if (!this.el || !this.canUse) return;
    if (this.settingsMode) this.showChat(); // returning to chat resets stale settings form
    this.el.classList.add('open');
    this.open = true;
    this.reload();
    setTimeout(() => this.inputEl && this.inputEl.focus(), 240);
  },
  close() { this.el.classList.remove('open'); this.open = false; },
  newChat() {
    this.sessionId = null;
    this.settingsMode = false;
    this.renderWelcome();
    this.renderSessions();
    this.inputEl.focus();
  },

  // sessions -------------------------------------------------------------------
  async loadSession(id) {
    try {
      const data = await API.get('/api/ai/sessions/' + id);
      this.sessionId = id;
      this.settingsMode = false;
      this.log.innerHTML = '';
      for (const m of data.messages || []) {
        if (m.role === 'user') this.addMsg('user', m.content);
        else if (m.role === 'assistant') {
          const t = m.tool_trace;
          if (t && t.tool_calls && t.tool_calls.length) {
            // Historical turn: show each executed tool with its result.
            for (const call of t.tool_calls || []) {
              const res = ((t.tool_results || []).find((r) => r.tool_call_id === call.id) || {}).content;
              this.addToolCard({ name: call.function && call.function.name, args: call.function && call.function.arguments, result: res });
            }
            if (m.content) this.addMsg('assistant', m.content);
          } else if (m.content) {
            this.addMsg('assistant', m.content);
          }
        }
      }
      this.renderSessions();
    } catch (e) {
      toast(e.message || 'Cannot load session', 'error');
    }
  },
  async refreshSessions() {
    try { const s = await API.get('/api/ai/sessions'); this.sessions = s.sessions || []; this.renderSessions(); } catch (e) { /* ignore */ }
  },

  // chat -------------------------------------------------------------------------
  async send() {
    const text = (this.inputEl.value || '').trim();
    if (!text || this.busy) return;
    if (!this.canUse) { toast('AI assistant is available to operators and admins', 'warn'); return; }
    if (!this.configured) {
      toast(this.isAdmin ? 'Configure the AI model first (gear icon in the drawer)' : 'AI is not configured — ask an admin', 'warn');
      if (this.isAdmin) this.showSettings();
      return;
    }
    if (this.settingsMode) this.showChat();
    this.busy = true;
    this.inputEl.value = '';
    // first message clears the welcome card
    if (this.log.querySelector('.ai-empty')) this.log.innerHTML = '';
    this.addMsg('user', text);
    const thinking = h('div', { class: 'ai-thinking' },
      h('span', { class: 'muted small' }, 'Thinking…'),
      h('span', { class: 'ai-dots' }, '···'));
    this.log.append(thinking);
    this.log.scrollTop = this.log.scrollHeight;
    try {
      const res = await API.post('/api/ai/chat', { session_id: this.sessionId, message: text });
      thinking.remove();
      this.sessionId = res.session_id;
      for (const call of res.tool_calls || []) this.addToolCard(call);
      if (res.reply) this.addMsg('assistant', res.reply);
      this.refreshSessions();
    } catch (e) {
      thinking.remove();
      this.addErrorCard(e);
    }
    this.busy = false;
    this.inputEl.focus();
  },

  addMsg(role, content) {
    this.log.append(h('div', { class: 'ai-msg ' + role },
      h('div', { class: 'ai-msg-meta muted' }, role === 'user' ? App.me.username : 'assistant'),
      h('div', { class: 'ai-msg-body' }, content)));
    this.log.scrollTop = this.log.scrollHeight;
  },

  addErrorCard(e) {
    this.log.append(h('div', { class: 'ai-tool', style: 'border-color:rgba(248,113,113,.45)' },
      h('div', { class: 'ai-tool-head' }, h('b', {}, 'Error'), h('span', { class: 'muted small' }, e.code || 'ERROR')),
      h('div', { class: 'ai-tool-body' }, e.message || String(e))));
    this.log.scrollTop = this.log.scrollHeight;
  },

  // tool result cards ---------------------------------------------------------------
  argsText(args) {
    if (args == null) return '';
    if (typeof args === 'string') return args;
    try { return JSON.stringify(args, null, 2); } catch (e) { return String(args); }
  },
  resultText(result) {
    if (result == null) return '';
    if (typeof result === 'string') { try { return JSON.stringify(JSON.parse(result), null, 2); } catch (e) { return result; } }
    try { return JSON.stringify(result, null, 2); } catch (e) { return String(result); }
  },

  addToolCard(call) {
    const name = call.name || 'tool';
    const needsConfirm = call.needs_confirmation === true
      || (call.result && call.result.status === 'awaiting_user_confirmation');
    const card = h('div', { class: 'ai-tool' + (needsConfirm ? ' confirm' : '') },
      h('div', { class: 'ai-tool-head' },
        h('b', {}, name),
        needsConfirm ? h('span', { class: 'pill wait' }, 'Approval required') : h('span', { class: 'muted small' }, 'tool'),
        needsConfirm ? null : h('span', { class: 'muted small' }, 'executed')));
    if (call.args != null && JSON.stringify(call.args) !== '{}') {
      card.append(h('div', { class: 'ai-code' }, this.argsText(call.args)));
    }
    if (needsConfirm && call.result && call.result.action_id) {
      const summary = call.result.summary || 'Confirm this action';
      const row = h('div', { class: 'ai-confirm-row' });
      card.append(h('div', { style: 'margin:6px 0 2px' }, summary));
      card.append(row);
      const settle = (msg, cls) => {
        row.innerHTML = '';
        row.append(h('span', { class: 'muted small ' + (cls || '') }, msg));
      };
      row.append(
        button('Approve', { cls: 'primary', icon: 'check', onclick: async () => {
          const res = await API.post('/api/ai/confirm', { action_id: call.result.action_id, approve: true });
          settle('Approved — executed. Result: ' + JSON.stringify(res.result));
          toast('Action approved and executed');
        } }),
        button('Cancel', { icon: 'x', onclick: async () => {
          await API.post('/api/ai/confirm', { action_id: call.result.action_id, approve: false });
          settle('Cancelled — the action was not executed.');
          toast('Action cancelled', 'warn');
        } }));
    } else if (call.result != null) {
      card.append(h('div', { class: 'ai-tool-body' }, this.resultText(call.result)));
    }
    this.log.append(card);
    this.log.scrollTop = this.log.scrollHeight;
  },

  // settings (admin) --------------------------------------------------------------
  showSettings() {
    if (!this.isAdmin) return;
    this.settingsMode = true;
    this.log.innerHTML = '';
    if (!this.settings) { this.renderWelcome(); this.settingsMode = false; return; }
    const s = this.settings;
    const urlIn = input({ value: s.base_url || '', placeholder: 'http://127.0.0.1:11434/v1' });
    const modelIn = input({ value: s.model || '', placeholder: 'model id, e.g. llama3.1:8b or gpt-4o-mini' });
    const keyIn = input({ type: 'password', placeholder: s.configured ? 'stored — leave empty to keep' : 'API key (optional)' });
    const tempIn = input({ type: 'number', value: String(s.temperature != null ? s.temperature : 0.2), min: 0, max: 2, step: 0.1 });
    const maxIn = input({ type: 'number', value: String(s.max_tokens || 1024), min: 64, max: 32768 });
    const capIn = input({ type: 'number', value: String(s.daily_cap || 100), min: 1, max: 10000 });
    const promptIn = h('textarea', { class: 'input', rows: 4, style: 'resize:vertical' }, s.system_prompt || '');
    const clearKeyChk = h('input', { type: 'checkbox' });

    this.log.append(
      h('div', { class: 'card', style: 'padding:14px' },
        h('div', { class: 'card-head' }, h('h2', {}, 'AI settings'),
          h('button', { class: 'btn', onclick: () => this.showChat(), html: icon('x', 14) + '<span>Back to chat</span>' })),
        field('Base URL', urlIn, 'Any OpenAI-compatible endpoint — Ollama serves http://127.0.0.1:11434/v1.'),
        field('Model', modelIn, 'The assistant runs entirely against this local/remote endpoint.'),
        field('API key', keyIn, 'Sealed with AES-256-GCM; it can never be read back.'),
        s.configured ? h('label', { class: 'field-check', style: 'margin:4px 0 10px' }, clearKeyChk, ' Remove the stored API key') : null,
        h('div', { class: 'grid-2' },
          field('Temperature', tempIn, '0.0 – 2.0'),
          field('Max tokens', maxIn, '64 – 32768')),
        field('Daily cap (requests)', capIn, 'Shared budget across all users, resets daily.'),
        field('System prompt', promptIn, 'Leave empty to restore the default.')),
      h('div', { style: 'display:flex;gap:8px;margin-top:10px' },
        button('Save', { cls: 'primary', icon: 'check', onclick: async () => {
          const body = {
            base_url: urlIn.value, model: modelIn.value,
            temperature: Number(tempIn.value), max_tokens: Number(maxIn.value),
            daily_cap: Number(capIn.value), system_prompt: promptIn.value,
          };
          if (clearKeyChk.checked) body.api_key = '';
          else if (keyIn.value.trim()) body.api_key = keyIn.value;
          await API.put('/api/settings/ai', body);
          toast('AI settings saved');
          this.settings = await API.get('/api/settings/ai');
          this.renderWelcome();
        } }),
        button('Test connection', { icon: 'refresh', onclick: async () => {
          const res = await API.post('/api/ai/test');
          toast(`Connection OK — model ${res.model} replied: "${res.sample_reply}"`);
        } })));
    this.log.scrollTop = 0;
  },

  showChat() {
    this.settingsMode = false;
    this.log.innerHTML = '';
    if (this.sessionId) this.loadSession(this.sessionId);
    else this.renderWelcome();
  },
};

window.AIDrawer = AIDrawer;
})();
