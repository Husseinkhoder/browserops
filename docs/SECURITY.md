# Security model

## What is protected

| Asset | Protection |
| --- | --- |
| Passwords | Argon2id (salted, tuned defaults). Never logged, never returned by any API. |
| Session cookies | Opaque 256-bit tokens; only SHA-256 hashes stored; `HttpOnly`, `SameSite=Lax`, 7-day expiry; revoked on password change/deactivation/logout. |
| Sealed recipe packages | AES-256-GCM envelope: random per-version data key, wrapped with the master key; payload AAD binds `recipe:{id}:v{version}`. Any bit flip, wrong AAD or wrong key → `VAULT_TAMPERED`, run fails closed. |
| Vault master key | `BROWSEROPS_MASTER_KEY` env (preferred) or generated `data/master.key` with `0600` on unix. |
| Egress secrets | Never stored in the database. Only a `secret_ref` *alias* pointing at the OS keychain (Windows Credential Manager) is persisted. |
| Audit trail | Hash-chained (SHA-256 over previous hash + event). Chain verification is exposed in the UI; tampering is detectable. |
| Logs / API responses | Passwords, tokens and session material are never logged. Errors carry typed codes, not secrets. |

## Transport & surface

- HTTP listener binds `127.0.0.1` by default. Do not expose it to a network
  without putting TLS + additional auth in front.
- Every `/api/*` route except `status`, `setup` and `login` requires a valid
  session; role checks are per-handler.
- Inputs are validated server-side (lengths, character classes, enum values,
  ranges); rusqlite queries use prepared statements with bound parameters.
- The SPA contains no remote content and makes no external requests.

## Honest protection boundary

Local encryption protects against **casual access**: file inspection, backups,
grep, sharing the data folder. It does **not** protect against a local machine
administrator who can read process memory while a run executes or while the
vault is unlocked. Claims beyond that ("unhackable", "DRM-safe") would be
dishonest and are deliberately not made.

The only way to truly hide recipe packages from the local machine is
server-side execution (a `RemoteRunner` service that never ships the
plaintext to the client). That boundary is documented as a design direction in
`docs/ROADMAP.md`; the local vault remains the implemented, honest v1.

## Abuse resistance

- Every target domain must be allowlisted with an explicit acknowledgement;
  the acknowledgement actor and time are audited.
- Runs are blocked (`DOMAIN_NOT_AUTHORIZED`) unless the recipe domain is
  allowlisted — preflight re-checks even if the recipe was published earlier.
- Irreversible submits pause for human confirmation by default; waiving that
  requires an admin-visible policy change, not a hidden flag.
- The CAPTCHA policy defaults to `off` (human handoff). `auto` is available
  but currently falls back to human handoff because no solver provider is
  implemented — the UI states this instead of pretending.
- No credential-stuffing, brute-force, rate-limit-evasion or bulk-account
  features exist anywhere in the codebase, and adding them is out of scope.

## AI assistant (v0.2)

The embedded agent is a tool caller over an OpenAI-compatible endpoint the
admin configures. Its safety boundary is server-side, not prompt-side:

- Tools are thin wrappers over the existing service layer — the agent never
  touches the database directly and never sees raw SQL.
- Guarded actions (deleting recipes/profiles/allowlist entries) return a
  confirmation card and execute only after an explicit Approve; pending
  actions live in memory and never outlive the process.
- The AI has no access to user management, vault keys or any settings secret.
  The configured API key is vault-sealed (AAD `ai:apikey`) and write-only.
- The workspace allowlist binds everything the AI creates or runs; F2
  validation applies to allowlist entries the AI adds, and every AI action is
  audited with `actor = ai:<model>`.
- Per-user daily request counters with an admin-configurable cap; exceeding
  the cap fails closed (`AI_CAP_REACHED`).

## Fingerprint masking boundary (v0.2)

The Chromium provider masks automation signals at the JS layer (webdriver
descriptor, coherent UA/platform/languages/plugins/screen/WebGL/
timezone/locale) plus launch hygiene. This defeats casual headless
detection only. It is **not** engine-level anonymity: TLS/JA3 fingerprints,
font enumeration, canvas/WebGL noise and engine-internal leaks are out of
scope by design. Deep stealth is delegated to the Camoufox and Donut
engines, and the fingerprint check page measures what actually ships.

## Hostname allowlist & DNS rebinding (v0.2)

Allowlist entries accept IPs and hostnames. For hostnames, the classic
TOCTOU/rebinding risk (allowlist checked on `example.com`, connection lands
on a swapped IP) is mitigated by resolving the target once at launch,
logging the resolved IP into the run log, and failing closed when
resolution fails. The audit trail keeps check-time and launch-time
identity comparable.

## Reporting

This is a self-hosted QA tool. If you believe you found a vulnerability in
BrowserOps itself, open a minimal issue describing the precondition and
impact without exploit payloads.
