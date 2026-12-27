# BrowserOps v0.2 Development Plan

Status: approved direction (2026-12-27)
Scope: 7 features requested after first real-world test, plus the packaging and CI work they imply.
Version target: v0.2.0. Current codebase: v0.1.x (axum + tokio + rusqlite bundled + argon2 + aes-gcm + sha2 + chrono, vanilla-JS SPA, single pure-Rust binary, CDP driver for Chromium-family browsers).

## 0. Decisions locked with the product owner

| # | Decision | Choice |
|---|----------|--------|
| 1 | "Donut" integration target | Donut Browser (open-source antidetect, local REST API; profile control free, CDP driving requires Pro plan) |
| 2 | Camoufox wiring | `camoufox-cli` subprocess adapter (recipe steps translated to CLI commands) |
| 3 | AI assistant backend | OpenAI-compatible endpoint (Base URL + API key; covers OpenAI, OpenRouter, DeepSeek, Groq, local Ollama) |
| 4 | Windows delivery | Installer exe (Inno Setup: Program Files, Start Menu shortcut, console auto-opens on launch) |
| 5 | Recorder style | In-page injected recorder with explicit ON/OFF switch, converted into editable recipe steps |
| 6 | Fingerprint depth (Chromium provider) | Baseline stealth: mask automation leaks + coherent per-profile UA/timezone/locale/screen; deep stealth delegated to Camoufox/Donut |

Non-goals for v0.2: CDP-level raw event capture, embedded Camoufox driver, randomized canvas/WebGL/audio noise on Chromium, system-tray GUI shell, Anthropic-native API.

## 1. Architecture impact overview

The app keeps its single-binary, no-build-step philosophy. All seven features are additive:

- New module `src/providers/` (provider trait + three adapters) behind the existing runner.
- New routes module `src/routes/ai.rs` plus agent loop `src/ai/agent.rs`.
- Extensions to `src/routes/egress.rs` (hostname allowlist), `src/routes/runs.rs` (inspect + recorder), `src/routes/profiles.rs` (fingerprint config).
- New SQLite tables, migrated in `src/db.rs` with the existing upgrade path.
- SPA gains four surfaces: Providers page, Explorer panel, Recorder toggle on the run page, AI chat drawer. Still plain JS/CSS/HTML under `src/web/`, still zero build step.
- CI gains an installer packaging step in the `windows-exe` job and attaches the installer in the `release` job.

## 2. Feature specifications

### F1 — Provider layer: Local Chromium, Donut Browser, Camoufox

User story: "I can add API of Donut and Camoufox and use Chromium I have installed on my PC."

**Design.** Introduce trait `BrowserProvider` in `src/providers/mod.rs`:

```rust
pub enum ProviderKind { LocalChromium, Donut, Camoufox }
pub struct LaunchSpec { profile: ProfileId, headless: bool, proxy: Option<ProxyCfg> }
pub trait BrowserProvider {
    fn capabilities(&self) -> Capabilities;          // cdp: bool, stealth: level, fingerprint_edit: bool
    fn probe(&self) -> HealthStatus;                  // for the UI status dot
    fn launch(&self, spec: LaunchSpec) -> Result<SessionHandle>;
    fn teardown(&self, session: SessionHandle) -> Result<()>;
}
```

- **local-chromium**: setting `executable_path` (auto-detect common Windows install paths: `Program Files\Chromium\Application\chrome.exe`, `%LOCALAPPDATA%\Chromium\Application\chrome.exe`, Google Chrome, Edge, Brave). Launches with `--remote-debugging-port=0` and reuses the existing CDP driver unchanged. This is the fastest win and unblocks real usage on the user's PC.
- **donut** (`src/providers/donut.rs`): REST client to Donut Browser's local API (default base `http://127.0.0.1:<port>`, port and exact endpoints confirmed in a Day-0 spike; known today: REST profile management works on every plan, CDP driving returns HTTP 402 on free plans). Flow: list profiles -> create/update profile (fingerprint fields passed through) -> launch profile with CDP -> read WebSocket/CDP endpoint -> hand off to the existing CDP driver. Capability gating: if launch returns 402, UI shows "Donut driving requires Donut Pro; profile management still works" instead of a raw error. Key/token (if the API needs one) stored AES-256-GCM in the vault.
- **camoufox** (`src/providers/camoufox.rs`): subprocess adapter around `camoufox-cli` (npm or PyPI package; user installs it once). Recipe step -> CLI translation: `goto` -> `camoufox-cli open <url>`, `snapshot` -> `camoufox-cli snapshot -i` (parse `[id=eN]` refs into element rows), `click` -> `camoufox-cli click @eN`, `type` -> equivalent type command, `close` -> `camoufox-cli close`. `--persistent` flag maps to profile identity pinning. Per-run session state (current URL, last refs) held in the runner session, not on disk. First task on this feature is a 1-day spike confirming: daemon vs one-shot mode, JSON output availability, error semantics, Windows process handling. If the spike fails on one-shot mode, fallback is documented (Camoufox via Donut Browser if Donut manages Camoufox cores, else defer).

**Data + API.** New table `providers(id, kind, name, config_blob, enabled, created_at)` — `config_blob` encrypted with the existing envelope scheme (AAD `provider:{id}`). Endpoints: `GET/POST /api/providers`, `PUT/DELETE /api/providers/{id}`, `POST /api/providers/{id}/probe`. Recipe/run creation gains `provider_id`; default remains the built-in runner. `docs/PROVIDER_MATRIX.md` updated with the three new rows and their capability differences.

### F2 — Allowlist accepts hostnames as well as IPs

User story: "It should accept a domain with IP such as xxx.xxx.xxx.xxx and normal domains such as example.com, because in recipes it accepts the IP only."

Root cause: the workspace egress whitelist seeds `127.0.0.1` and target validation effectively matches IP literals only.

**Design.** Rework `src/routes/egress.rs` validation:

- Accept: IPv4 (`192.0.2.10`), IPv4:port, IPv6 (`[2001:db8::1]`), IPv6:port, hostname (`example.com`, `api.example.co.uk`), hostname:port, and optionally wildcard labels (`*.example.com`, UI toggle per entry).
- Reject with precise messages: bare TLD (`com`), underscores, spaces, scheme+path confusion (`https://example.com/page` stored as host `example.com`), IP-range strings.
- Hostname entries are stored lowercase, punycode-normalized (IDN via simple punycode on non-ASCII input; if IDN proves heavy, v0.2 rejects non-ASCII with a clear message and a follow-up issue is filed).
- Recipe target validation and runner pre-flight both consult the same normalized matcher (single code path, no divergence).
- Security note kept in `docs/SECURITY.md`: for hostname allowlist entries, DNS re-resolution can diverge between check time and connect time ("TOCTOU" / rebinding). v0.2 mitigation: the runner resolves the hostname once at launch, pins the resolved IP, and matches that IP against the allowlist too; the resolved IP is written to the run log for audit.
- Migration: existing `127.0.0.1` entries untouched; workspace UI gains quick-add presets (`example.com`, `localhost`, `127.0.0.1`) and inline validation as you type.

**Tests.** Table-driven unit tests in `egress.rs` covering ~30 accept/reject cases, plus an integration test: recipe targeting `http://example.com` runs when allowlisted and is rejected when not.

### F3 — Element Explorer: extract the page before recording steps

User story: "Extract the data on the URL's surface before I mark steps: I give it my URL, it opens, extracts all elements in the URL."

**Design.** New runner action + endpoint:

- `POST /api/runs` with `mode: "explore"` and target URL -> runner opens the page in the chosen profile, waits for load (configurable: `load` / `network-idle-ish timeout` / explicit selector), then runs an extraction script over CDP `Runtime.evaluate`.
- Extraction script output per element: tag, role, id, name/label/placeholder/aria-label, trimmed visible text, href/value, computed robust CSS selector (priority: unique `id` > `data-testid`/`data-qa` > minimal nth-of-type path), XPath, bounding box, visibility flag. Grouped additionally as: forms (with their fields), links list, buttons, inputs, headings, iframes (top-level only in v0.2), page title/meta.
- New table `explore_snapshots(id, run_id, url, captured_at, payload_json, profile_id)`.
- UI: Explorer panel available from the recipe editor and the run page. Paste URL -> open -> element table (searchable, filterable by type) -> click an element to insert its selector into the step being built ("Use in step" button per row). Export snapshot as JSON.
- Works on all providers that expose CDP (local Chromium, Donut-with-Pro); for Camoufox the adapter maps it to `camoufox-cli snapshot -i` (interactive subset, no bounding boxes).

### F4 — Recorder with ON/OFF switch

User story: "A recorder which records what I do when I open the URL; active or not via a switch button."

**Design.**

- Run page gains a **Record** toggle. ON at any time injects `recorder.js` into every future document via CDP `Page.addScriptToEvaluateOnNewDocument`; OFF stops injection (already-open pages keep their instance until navigation, documented in UI).
- Captured events: `click` (capture phase, closest meaningful target), `change`/`input` (debounced 300 ms, for text fields), `submit`, `select` change, Enter keypress, `history.pushState/replaceState` + `popstate` (SPA navigations), optional scroll (off by default).
- Flush: CDP `Runtime.addBinding` (`__browseropsRecorder`) every 500 ms; server buffers events in memory per run and mirrors them to the run log.
- **Stop & convert** button: server-side converter dedupes and coalesces (typing bursts -> one `type` step with final value), classifies wait-worthy points (navigation, submit), and produces a step list preview: `goto / click <selector> / type <selector> "value" / select <selector> "option" / press Enter / wait`. Selector generation reuses the F3 robust-selector logic so recorded steps survive minor DOM changes.
- Preview dialog: user can drop steps, reorder, then "Save as recipe" -> standard recipe flow (name, workspace check against F2 allowlist).
- Recorder state changes are audit-logged (`actor`, `run`, `on/off`, `page url`).

### F5 — Baseline fingerprint validity (Chromium provider)

User story: "The fingerprint needs to be valid."

**Design.** Two layers, all coherent per profile:

- **Launch hygiene** (`src/runner.rs`): `--disable-blink-features=AutomationControlled`, `excludeSwitches` equivalent (`--disable-features=...` where applicable), no `--enable-automation`, explicit window-size, no maximized headless artifacts, correct UA.
- **Injected mask script** (one coherent bundle, built from the profile config, via `Page.addScriptToEvaluateOnNewDocument`): `navigator.webdriver = false` (with property-descriptor care), `navigator.languages`, `navigator.plugins`/`mimeTypes` realistic set, `window.chrome` runtime shim, `navigator.hardwareConcurrency`/`deviceMemory`, screen/viewport values, WebGL `UNMASKED_VENDOR_WEBGL`/`RENDERER` from profile, timezone/locale from profile.
- **Profile fingerprint config** (new columns on `profiles`): `fp_os`, `fp_browser_major`, `fp_ua`, `fp_platform`, `fp_screen`, `fp_timezone`, `fp_locale`, `fp_hw_concurrency`, `fp_mem_gb`. Profile editor UI: either manual or "suggest" that picks a coherent set; warning badge when timezone/locale disagrees with the profile's proxy/egress IP region (best-effort tz hint, no external calls by default).
- **Verification**: the `/fixture` area gains a Fingerprint Check page rendering the same checks anti-bot pages look for (webdriver flag, languages, plugins, chrome object, WebGL vendor, UA/platform coherence, tz), so users can validate in one click.
- Documented limit (SECURITY.md + UI footnote): JS-layer masking only; engine-level stealth comes from the Camoufox and Donut providers.

### F6 — Windows installer + first-run experience

User story: "The app opens in the browser as a local HTML page; I need it installed on Windows or at least properly runnable."

**Design.**

- New `packaging/windows/browserops.iss` (Inno Setup): installs `browserops.exe` to `Program Files\BrowserOps`, Start Menu shortcut "BrowserOps Console", optional desktop icon, runs the exe on finish. Data directory policy: installed mode uses `%APPDATA%\BrowserOps` (db, vault, logs); portable mode (running the exe directly) keeps using the exe-side `data\` directory, so both modes coexist without clobbering each other.
- exe behavior upgrade: on start, after the listener binds, print the console URL and open the default browser at it (`--no-open` flag, `--port`, `--data-dir` already/added as flags). `browserops.exe --version` prints semver.
- First-run wizard page in the SPA when no admin exists (create admin -> seeded Default workspace note -> done), replacing the current bare flow.
- CI: `windows-exe` job extended — after build + smoke test, install Inno Setup (`choco install innosetup -y`), compile the installer, upload both `browserops-windows-x64` (portable exe) and `browserops-setup-x64` artifacts; `release` job attaches the setup exe to GitHub Releases on `v*` tags.

### F7 — AI assistant & agent chat

User story: "Add an AI assistant and agent chat in the app, well set up, so it can help users and add things or do things for them; they can use API or anything, like opencode/alphacode CLI agents."

**Design.** An embedded, tool-using agent with streaming chat UI, driven by any OpenAI-compatible endpoint.

- **Settings -> AI**: Base URL, API key (vault-encrypted, never returned to the client after save), model id, temperature, max tokens, editable system prompt, "Test connection" button (one cheap completion). Default suggestion shown: `http://127.0.0.1:11434/v1` (Ollama) with model hint.
- **Server** (`src/routes/ai.rs`, `src/ai/agent.rs`): `POST /api/ai/chat` (SSE stream), `GET /api/ai/sessions`, `POST /api/ai/sessions/{id}/messages`. Server-side agent loop with OpenAI tool-calling; tools are thin wrappers over the existing service layer, never raw DB access.
- **Tool set** (all audited with `actor = ai:<model>`):
  - Read: list recipes/runs/profiles/workspaces/providers, get run status + last N log lines, get allowlist, summarize settings.
  - Act: draft/create a recipe from natural language (returns the step list in chat for review before save), edit recipe, run recipe, stop run, create profile (with fingerprint suggestion from F5), add allowlist entry (F2 validation applies), explore a URL (reuses F3) and attach the element table to the chat.
  - Guarded: deletes (recipe/profile/allowlist entry) and anything touching users/vault require an explicit in-chat confirmation card (Approve/Cancel buttons); no AI access to user management, vault keys, or settings secrets ever.
- **UI**: chat drawer on the right of the SPA (toggleable, like the recorder switch), markdown rendering without external deps (small built-in renderer), tool-call cards showing what the agent did ("Created recipe 'Daily scrape' · 6 steps", "Started run #12 -> view"), confirmation cards, session history list.
- **Safety**: workspace allowlist still binds any recipe the AI creates or runs; global concurrent-run limit still applies; per-user AI usage counters (`ai_usage(user_id, day, requests, tokens)`) with admin-configurable daily cap; SSE stream hardened against bad provider output (timeout, malformed chunk -> clean error card).

## 3. Data model changes (all via `src/db.rs` migration, versioned)

| Table | Change |
|---|---|
| `providers` | new: id, kind, name, config_blob (encrypted), enabled, created_at |
| `profiles` | new columns: provider_id (nullable, default built-in), fp_* fingerprint fields |
| `explore_snapshots` | new: id, run_id, url, captured_at, payload_json, profile_id |
| `recipes` | new column: provider_id (nullable) |
| `runs` | new column: provider_id, recorded (bool), record_started_at |
| `ai_settings` | new: single row — base_url, key_ref (vault), model, temperature, max_tokens, system_prompt |
| `ai_sessions`, `ai_messages` | new: chat history with tool-call traces |
| `ai_usage` | new: per-user daily counters |

## 4. API surface additions

```
GET/POST        /api/providers
PUT/DELETE      /api/providers/{id}
POST            /api/providers/{id}/probe
POST            /api/runs                (mode: "explore" | "run", provider_id, recorded)
POST            /api/runs/{id}/record    (start|stop)
POST            /api/runs/{id}/convert   (recording -> step preview)
GET             /api/explore/{snapshotId}
POST            /api/ai/chat             (SSE)
GET             /api/ai/sessions
POST            /api/ai/sessions/{id}/messages
POST            /api/ai/confirm          (approve a guarded action)
GET/PUT         /api/settings/ai
```

All existing endpoints unchanged; new routes registered in `src/routes/mod.rs`; audit chain entries for every mutating AI action, recorder toggle, and provider change.

## 5. UI changes (vanilla JS, no build step)

- Nav: new "Providers" page; Settings gains "AI Assistant" section.
- Run page: Record toggle + "Stop & convert" flow; provider picker when >1 provider exists.
- Recipe editor: Explorer panel (URL box, element table, "Use in step" per row).
- Profiles editor: fingerprint fields + coherence warning badge.
- New: AI chat drawer, first-run wizard, fingerprint check page under `/fixture`.
- styles.css: components for toggle switch, chat drawer, confirmation cards, provider status dots.

## 6. Milestones (implementation order, quick wins first)

| Milestone | Contents | Why this order |
|---|---|---|
| M1 | F2 (hostname allowlist) + F6 portable autostart (`--no-open` inverse: auto-open UI on double-click) | Removes the user's current blockers; days not weeks; no new modules |
| M2 | F1 local-chromium provider + providers table + Providers page | Enables "use Chromium installed on my PC" — the core daily-driver request |
| M3 | F3 Element Explorer + snapshots table | Authoring power-up; reuses CDP layer from M2 |
| M4 | F4 Recorder (inject, buffer, convert, save-as-recipe) | Depends on F3's selector logic |
| M5 | F5 baseline fingerprint + check page | Independent; benefits M2 sessions immediately |
| M6 | F7 AI assistant (settings, agent loop, chat UI, guarded tools) | Largest surface; benefits from F3 tools existing |
| M7 | F1 Donut adapter (Day-0 API spec spike -> implement) + Camoufox adapter (Day-0 camoufox-cli spike -> implement) + PROVIDER_MATRIX update | External-dependency risk isolated at the end |
| M8 | CI installer job (Inno Setup) + release packaging + docs refresh (README, ARCHITECTURE, SECURITY, PROVIDER_MATRIX) | Ships everything as "installed on Windows" |

Each milestone ends with: `cargo fmt` + `cargo clippy -D warnings` + full test suite green, Windows exe built by CI, and a short "what changed" note appended to this document.

## 7. Risks and unknowns (with mitigations)

| Risk | Mitigation |
|---|---|
| Donut Browser local API spec not fully documented (ports, auth, 402 semantics) | Day-0 spike in M7 captures the real spec from the installed app before any code; integration is isolated behind the provider trait |
| Donut browser-driving requires Pro | Free-plan mode = profile management only, clearly gated in UI; no dead-ends, just capability badges |
| camoufox-cli session semantics (one-shot vs daemon, JSON output) | Day-0 spike; adapter designed around observed behavior; fallback documented (defer or Donut-managed Camoufox) |
| Recorder edge cases on SPAs (shadow DOM, iframes, file dialogs) | v0.2 scope = top document + same-origin iframes + open shadow roots; everything else logged as "not captured" warnings instead of silent loss |
| AI agent misuse (destructive or out-of-workspace actions) | Confirmation cards for guarded actions, allowlist enforcement on every AI-created/run action, audit chain, no secrets exposure, daily token cap |
| Inno Setup changes breaking CI | Packaging job is separate from build job failure surface; installer artifact optional (portable exe always ships) |
| Hostname allowlist + DNS rebinding | Launch-time resolve + pin + re-match, resolved IP in run log (F2) |

## 8. Definition of done (per feature)

- F1: run a recipe against local Chromium exe, against a Donut profile (free: manage only; Pro: full run), and against a Camoufox identity — all three visible in run history with provider labels.
- F2: `example.com` recipe runs when allowlisted, blocked when not; `192.0.2.1` still works; validation unit tests green.
- F3: paste URL -> see element table -> insert a selector into a step, end to end.
- F4: record a 5-step manual flow, stop, convert, save as recipe, replay it successfully.
- F5: fingerprint check page shows zero automation flags on a masked profile; coherence warnings appear on mismatch.
- F6: installer exe installs, Start Menu launches, console auto-opens, upgrade over old install keeps data.
- F7: chat can (a) answer "what runs failed today" from tools, (b) draft and save a recipe after approval, (c) run it — with the confirmation card shown for any destructive suggestion.

## 9. Explicit follow-ups deferred to v0.3

CDP-level raw recording, canvas/WebGL/audio noise spoofing on Chromium, embedded Camoufox driver (no subprocess), system-tray shell + background service mode, Anthropic-native backend, IDN/punycode allowlist entries (if deferred from v0.2), cross-origin iframe exploration.
