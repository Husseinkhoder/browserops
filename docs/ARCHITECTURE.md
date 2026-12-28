# Architecture

## System shape

```
┌──────────────────────────────────────────────────────────────┐
│                     browserops.exe (single binary)            │
│                                                              │
│  Embedded SPA (vanilla JS)          Axum HTTP server          │
│  ┌──────────────────────┐          ┌─────────────────────┐   │
│  │ Dashboard / Admin UI │◀──HTTP──▶│ /api/*  (loopback)  │   │
│  │ hash routing, no     │ cookie   │ auth middleware      │   │
│  │ build step           │ session  │ typed error codes   │   │
│  └──────────────────────┘          └─────────┬───────────┘   │
│                                              │               │
│              ┌───────────────┬───────────────┼────────────┐  │
│              ▼               ▼               ▼            ▼  │
│        ┌──────────┐   ┌──────────┐   ┌──────────┐  ┌─────────┐│
│        │ auth     │   │ runner   │   │ vault    │  │ audit   ││
│        │ Argon2id │   │ state    │   │ AES-256- │  │ SHA-256 ││
│        │ sessions │   │ machine  │   │ GCM      │  │ chain   ││
│        └────┬─────┘   └────┬─────┘   └────┬─────┘  └────┬────┘│
│             └──────────────┴───────┬──────┴─────────────┘     │
│                                    ▼                          │
│                          SQLite (WAL)  ./data/browserops.db    │
└──────────────────────────────────────────────────────────────┘
```

- One Rust binary. The UI is `include_str!`-embedded — no asset folder, no
  packaging step.
- Server binds `127.0.0.1` only. All state lives in `./data`.
- No telemetry, no external calls at runtime.

## Modules

| Module | Responsibility |
| --- | --- |
| `db.rs` | Schema + migrations (`CREATE TABLE IF NOT EXISTS`), seeding (Default workspace, `127.0.0.1` allowlist, settings defaults). |
| `auth.rs` | Argon2id password hashing, opaque session tokens (SHA-256-hashed at rest, 7-day expiry), role model, validation rules. |
| `audit.rs` | Append-only events; each row's hash covers the previous hash. `verify_chain` recomputes the chain and is surfaced in the UI/API. |
| `vault.rs` | Envelope encryption: per-version random 32-byte data key wrapped by the master key (AES-256-GCM); payload AAD = `recipe:{id}:v{version}` so blobs cannot be transplanted. |
| `runner.rs` | Run lifecycle, preflight checks (allowlist matcher, DNS pin, seal, provider), simulation **and** live step execution (F1), recorder buffer (F4), explorer + fingerprint-check helpers (F3/F5), human gate polling, cancel/approve, orphan recovery on startup. |
| `routes/*` | REST handlers. Every failure returns `{"error":{"code","message"}}` with a stable code (`AUTH_SCOPE_DENIED`, `RUN_LIMIT_REACHED`, `VAULT_TAMPERED`, `DOMAIN_NOT_AUTHORIZED`, …). |
| `web/` | SPA + local fixture page. |
| `cdp.rs` | Minimal Chrome DevTools Protocol client (WebSocket): `Runtime.evaluate`, `Page.addScriptToEvaluateOnNewDocument`, `Page.navigate`, `Runtime.addBinding`, event buffering. |
| `target.rs` | DevTools HTTP tab management (`/json/new` with PUT→GET fallback, `/json/close`, devtools readiness probe). |
| `engine/` | Provider engine (F1): launch local Chromium / Donut / Camoufox sessions, health probes, teardown; `extract.rs` holds the in-page JS assets (element extraction, recorder, checks) and the recorder→steps converter. |
| `fingerprint.rs` | Baseline fingerprint identity (F5): coherent per-OS suggestion, injected mask bundle, measurement script, coherence validation. |
| `ai.rs` + `routes/ai.rs` | AI assistant (F7): OpenAI-compatible client, tool-calling agent loop with audited read/act/guarded tools, vault-sealed API key, per-user usage caps. |

## Auth model

1. First run: `/api/status` reports `initialized: false`; the setup screen
   creates administrator #1 (only when the users table is empty).
2. Afterwards `POST /api/setup` always fails with `SETUP_DONE` — users are
   created exclusively by admins through `POST /api/users`.
3. Sessions: opaque 256-bit token, delivered as `HttpOnly; SameSite=Lax`
   cookie; also accepted as `Authorization: Bearer` for scripted clients.
   Only the token hash is stored.
4. Roles: `admin` (everything) > `operator` (profiles/egress/recipes/runs) >
   `viewer` (read-only). Enforced per-handler, not just hidden in the UI.
5. Last-admin protection: cannot demote/deactivate/delete the final active
   admin; cannot deactivate/delete yourself.

## Run state machine

```
queued → preflight → launching → running ⇄ waiting_for_human
                                     ↓            ↓ (approve / ttl / cancel)
                          succeeded │ failed │ blocked │ cancelled
```

- **Preflight** re-checks: recipe still published, sealed package decrypts
  with the correct AAD, package domain matches recipe domain, target domain
  allowlisted, profile exists, egress exists. Any failure is terminal — there
  is no fallback path.
- **Human gate**: if global `require_submit_confirmation` is on (default) or
  the submit step sets `human_gate`, the run parks at
  `waiting_for_human` right before the submit step. Operators resume or
  cancel from the run page; the gate expires after 15 minutes
  (`GATE_TIMEOUT`).
- **Concurrency**: global cap (default 2, admin-configurable 1–8) plus one
  active run per profile (`RUN_LIMIT_REACHED` / `PROFILE_BUSY`).
- **Run modes (v0.2)**: `simulation` (built-in runner, unchanged) and `live`
  (provider launches a real browser; steps execute over CDP; `fill` uses the
  native value setter so controlled inputs register; the human gate parks
  before the submit step exactly as in simulation). Recorder events buffer
  per run and convert into editable recipe steps on demand.
- **Crash recovery**: on startup, any run left in an active state is marked
  `interrupted / PROCESS_RESTARTED` — nothing is silently resumed.

## Policy checker (publish gate)

Before a recipe version is sealed, the static checker rejects:
- target domain not allowlisted,
- empty recipes, unknown step kinds, >64 steps,
- more than one submit step, or submit not being the final step,
- waits over 10 s as `ms` values.

Warnings (not blockers): slow non-wait steps, sensitive-looking field names
(reminder that values belong to run time, never the stored recipe).

## Deviations from the original spec (ADR-001)

The original specification called for a Tauri 2 + Python sidecar + Playwright
architecture. Per the product owner's direction this build is **Rust-only**,
and real browser automation is not part of this milestone: runs execute in
**simulation mode** against a built-in fixture contract. The state machine,
guards, vault, audit and UI are real; the browser engines are pluggable next
milestones. See `ADR-001-stack.md` and `docs/ROADMAP.md`.
