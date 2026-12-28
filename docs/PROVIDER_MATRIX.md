# Provider capability matrix

Status legend: **implemented** (works in this build) · **interface only**
(abstraction + UI exist, implementation pending) · **not available**
(will be reported as unsupported, never silently substituted).

## Browser engines

| Engine | Status | OS targets | Notes |
| --- | --- | --- | --- |
| `fixture` (built-in) | **implemented** (simulation) | any | Local mock signup contract served at `/fixture`; runs execute the recorded step contract in simulation mode. |
| `chromium` provider (local install) | **implemented** (v0.2) | windows, macos, linux | Drives the locally installed Chromium/Chrome/Edge/Brave over CDP (`/json` targets + WebSocket). Auto-detects common install paths, or takes an explicit `executable_path`. Used by live runs, the Element Explorer and the fingerprint check. |
| `donut` provider | **implemented** (v0.2) | windows (Donut host) | Talks to Donut Browser's local REST API (`http://127.0.0.1:10108` by default): probe `/v1/profiles`, launch `POST /v1/profiles/{id}/run` and hand off to the returned `remote_debugging_port`. HTTP 401/402/409/429 surface as explicit user-facing errors — 402 means "driving requires Donut Pro; profile management still works", never a silent fallback. API token sealed with AES-256-GCM (AAD `provider:{id}`). |
| `camoufox` provider | **interface only** (v0.2) | desktop | Launcher probe implemented (checks `camoufox --version`). Interactive driving lands after the camoufox-cli spike; launching a Camoufox session reports this explicitly instead of pretending. |
| `donut` (Donut / Wayfern) | **interface only** | windows, macos, linux, android, ios (engine-permitted) | Planned adapter: verify installed API against `/openapi.json`, base URL `http://127.0.0.1:10108/v1`, token from OS keychain or `DONUT_API_KEY`, launch via `POST /v1/profiles/{id}/run`, always use returned `remote_debugging_port`, Playwright `chromium.connect_over_cdp`. HTTP 401/402/409/429 mapped to explicit user errors; never blind-retry plan-gated calls. |
| `camoufox` (Camoucat/Camouwolf) | **interface only** | desktop only unless engine natively supports mobile | Planned adapter: runtime capability inspection of the installed package, persistent user-data dir, proxy passthrough, `geoip=True` when egress exists. No UA-override faking of iOS/Android — unsupported targets are shown as unsupported. |

## Egress

| Kind | Status | Scope | Notes |
| --- | --- | --- | --- |
| Proxy (HTTP/HTTPS/SOCKS4/SOCKS5) | **interface only** | profile (preferred) / host | Metadata registry implemented; tunnel attachment + probing pending. Engine-specific extras (Shadowsocks, VLESS, VMess, Trojan, Hysteria2) only where the engine documents them. |
| WireGuard | **interface only** | profile (Donut `vpn_id`) / host (official tooling only) | Import `.conf` with strict validation; no hand-rolled crypto, no random GitHub wrappers; config material only in keychain/encrypted store. |
| Proton VPN | **interface only** | profile (operator-imported WG config) / host (official interface only) | No dashboard scraping or private APIs; missing official interface → `NOT_AVAILABLE` with setup guidance. |
| ExpressVPN | **interface only** | host only (OpenVPN tooling) | Operator-imported manual configs only; consumer GUI is never automated. |

Fail-closed design (implemented in the state machine): a missing egress fails
preflight with `EGRESS_FAILED`; runs never fall back to direct host traffic.

## CAPTCHA solving

| Solver | Status | Notes |
| --- | --- | --- |
| Human handoff (`off`, default) | **implemented** | Run parks at `WAITING_FOR_HUMAN`; operator confirms in the UI; resume from the exact step; 15-min TTL. |
| 2Captcha | interface only | Documented-API adapter planned; budget/cost caps, health check, circuit breaker; falls back to human handoff on any failure. |
| Anti-Captcha | interface only | same |
| CapSolver | interface only | same |
| Custom (generic) | interface only | Documented-provider REST adapter behind the same interface. |

No click-farm tricks, accessibility bypasses or challenge-integrity attacks —
provider APIs and human solving only.

## Fingerprint orchestration

| Capability | Status | Notes |
| --- | --- | --- |
| Baseline identity spec (Chromium provider) | **implemented** (v0.2) | Per-profile coherent set (UA, platform, languages, plugins, chrome shim, screen, WebGL vendor/renderer, timezone/locale, CPU/memory) injected via `Page.addScriptToEvaluateOnNewDocument`; launch hygiene adds `--disable-blink-features=AutomationControlled` and no automation switches. JS-layer masking only — see SECURITY.md. |
| Coherence validation | **implemented** (v0.2) | `POST /api/profiles/fingerprint-suggest` builds a coherent set per OS; incoherent manual sets are rejected (UA/device-class and UA-version mismatches are critical); the fingerprint check launches a real browser, measures what the page reports and renders OK / warn / leak verdicts. |
| Egress alignment (timezone/locale/geo from exit) | interface only | Mismatch classification against the egress exit planned with the M-Egress milestone. |
| Engine-native identity (Camoufox/Donut) | interface only | Deep stealth delegated to the engines per the locked decision; the Chromium mask documents its own boundary. |

## Local fixture

| Item | Status |
| --- | --- |
| Mock signup page with validation + mock CAPTCHA widget | **implemented** (`/fixture`, exempt from allowlist, never usable as a recipe target) |
| Recipe recording against live pages | **implemented** (v0.2, live runs only) — in-page recorder injected over CDP with an explicit ON/OFF switch (`POST /api/runs/{id}/record`); events flush through `Runtime.addBinding`; "Stop & convert" coalesces typing bursts, drops sensitive captured values and produces an editable step preview that saves as a draft recipe. |
| Element Explorer | **implemented** (v0.2) — `POST /api/explore` opens a URL through a provider (allowlisted or local hosts only), extracts inputs/buttons/links/forms/headings with robust selectors, and the recipe editor inserts selectors into steps ("Use in step"). |
