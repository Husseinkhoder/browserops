# Provider capability matrix

Status legend: **implemented** (works in this build) · **interface only**
(abstraction + UI exist, implementation pending) · **not available**
(will be reported as unsupported, never silently substituted).

## Browser engines

| Engine | Status | OS targets | Notes |
| --- | --- | --- | --- |
| `fixture` (built-in) | **implemented** (simulation) | any | Local mock signup contract served at `/fixture`; runs execute the recorded step contract in simulation mode. |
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
| Identity spec + engine-native profiles | interface only | Planned: engine-native identity creation (no JS overrides of core fields), persistence per profile, explicit audited regeneration. |
| Egress alignment (timezone/locale/geo from exit) | interface only | Mismatch classification (critical/warning/info) planned with the canary. |
| Canary validation page | interface only | App-internal canary measuring UA, platform, languages, timezone, screen/DPR, WebGL, canvas/audio, WebRTC, touch — compared against the spec across two loads. |

## Local fixture

| Item | Status |
| --- | --- |
| Mock signup page with validation + mock CAPTCHA widget | **implemented** (`/fixture`, exempt from allowlist, never usable as a recipe target) |
| Recipe recording against live pages | interface only (recorder lands with the real engine adapters) |
