# BrowserOps Console

A **local-first, admin-first desktop-style console** for authorized multi-profile
browser automation and QA testing. Written **entirely in Rust** — one binary,
no Python sidecar, no Node runtime, no cloud. The web UI is compiled into the
executable.

```
cargo run --release      # → http://127.0.0.1:8787
```

> **Authorized use only.** This tool is for testing flows on targets you are
> explicitly permitted to test. Every target domain must be added to a
> workspace allowlist with an explicit acknowledgement, the guard is enforced
> on every run, and the whole action history is recorded in a hash-chained
> audit log. There is no undocumented bypass.

---

## Features

| Area | What you get |
| --- | --- |
| **Admin-only user management** | First-run wizard creates the initial administrator. After that, *only* admins can create users, assign roles (`admin` / `operator` / `viewer`), reset passwords or deactivate accounts. Last-admin protection included. |
| **Admin panel** | Create and manage everything from the UI: users, workspaces + authorized-domain allowlists, browser profiles, egress metadata, recipes, runs, CAPTCHA policy, settings. |
| **Allowlist guard** | Runs refuse to start unless the recipe's target domain is allowlisted. Adding a domain requires an explicit acknowledgement and lands in the audit log. |
| **Recipe vault** | Recipes are policy-checked at publish, then sealed with **AES-256-GCM** (per-version data key, AAD bound to recipe id + version). Only the encrypted envelope is stored; the runner decrypts in memory. Tampering → `VAULT_TAMPERED`. |
| **Run state machine** | `queued → preflight → launching → running ↔ waiting_for_human → succeeded / failed / blocked / cancelled / interrupted`. Preflight re-verifies allowlist, seal integrity, profile and egress. Human checkpoint before the final submit (15-min TTL). |
| **Hash-chained audit log** | Every meaningful action (user changes, domain acknowledgements, publishes, gates, key operations) is SHA-256-chained. The UI verifies the chain live. |
| **Honest capability matrix** | Donut / Camoufox adapters and CAPTCHA solver providers are *declared but not implemented* in this build — the UI says so instead of faking it (see `docs/PROVIDER_MATRIX.md`). |

## Quick start

### Run from source

```bash
cargo run --release
# open http://127.0.0.1:8787 — first run asks you to create the admin account
```

### Windows exe (no toolchain needed)

1. Push to `main` (or run the workflow manually) — GitHub Actions builds
   `browserops.exe` on `windows-latest`, smoke-tests it, and uploads it as the
   **`browserops-windows-x64`** artifact.
2. Tag a release (`git tag v0.1.0 && git push origin v0.1.0`) and the exe is
   attached to a GitHub Release automatically.
3. Run `browserops.exe`, open `http://127.0.0.1:8787`, create the admin.

Configuration (all optional):

| Env var | Default | Purpose |
| --- | --- | --- |
| `BROWSEROPS_PORT` | `8787` | Loopback port |
| `BROWSEROPS_HOST` | `127.0.0.1` | Bind address (keep loopback) |
| `BROWSEROPS_DATA` | `./data` | SQLite + vault directory |
| `BROWSEROPS_MASTER_KEY` | generated `data/master.key` | Vault master key (64 hex chars) |

### First-run tour

1. **Setup screen** → create the first admin (authorized-use notice included).
2. **Workspaces** → a `Default` workspace with `127.0.0.1` is pre-allowlisted
   so you can try the flow immediately.
3. **Recipes** → create one targeting `127.0.0.1`, keep the default steps,
   **publish** it (policy check + seal).
4. **Runs** → launch it against the pre-created fixture profile; watch it pause
   at the **human checkpoint**, resume, and finish.
5. **Audit log** → see the whole trail, chain-verified.

The **fixture page** (`http://127.0.0.1:8787/fixture`) is a built-in mock
signup form with a mock CAPTCHA — use it for practicing, never a real site.

## Repository layout

```
src/
  main.rs            entry point, auth middleware, orphaned-run recovery
  db.rs              SQLite schema, migrations, seeding
  auth.rs            Argon2id hashing, sessions, roles
  audit.rs           hash-chained audit trail (+ tamper test)
  vault.rs           AES-256-GCM envelope vault (+ tamper test)
  runner.rs          run state machine, preflight, human gate
  routes/            REST API (users, workspaces, profiles, egress,
                     recipes+policy, runs, settings, audit, overview)
  web/               embedded SPA (vanilla JS, no build step) + fixture page
docs/                architecture, security, provider matrix, ADR, roadmap
.github/workflows/   CI: linux quality gates + Windows exe artifact/release
```

## Quality gates

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all            # vault tamper, audit chain, policy checker, auth
```

CI runs all of the above on Linux and compiles + smoke-tests the Windows exe.
No Donut instance, VPN account, CAPTCHA key or internet access is needed.

## Verified vs unverified

**Verified in this build** (automated tests + manual runs against the local
fixture): admin-only user lifecycle, allowlist guard, policy checker, vault
seal/open + tamper detection, run state machine incl. human gate and
concurrency caps, audit hash chain, log/error hygiene, Windows exe build.

**Unverified / pending** (interfaces and UI exist, implementations do not):
Donut adapter, Camoufox/Camoucat adapter, real browser automation, egress
tunnel bring-up and probing, CAPTCHA solver providers. See
`docs/PROVIDER_MATRIX.md` and `docs/ROADMAP.md` for exact steps to verify each
once implemented.

## License

MIT — see [LICENSE](LICENSE).
