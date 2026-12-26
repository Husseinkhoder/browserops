# ADR-001: Rust-only stack, embedded UI, simulation runner

- **Status:** accepted (2026-12-26)
- **Deciders:** product owner directive ("use rust instead of any other
  language", "make it a very high quality UI", "run directly"), engineering.

## Context

The original specification proposed Tauri 2 + React + a Python FastAPI
sidecar with Python Playwright workers, packaged via PyInstaller + Tauri
installer. That is a three-runtime stack (Rust shell, Node build, Python
sidecar) with a heavy dependency surface.

The owner explicitly directed a **Rust implementation** with a
high-quality UI that **runs directly** and can be compiled to a **Windows
exe** from this repository.

## Decision

1. **Single Rust binary** (axum + tokio + rusqlite). No Tauri shell, no
   Python sidecar, no Node build step.
2. **Embedded web UI** (`include_str!`): hand-crafted vanilla JS/CSS design
   system served by the binary. No bundler. The exe is fully self-contained.
3. **Runs execute in simulation mode** in this milestone: the recipe
   contract (steps, gates, policy, sealing) is real and exercised end-to-end
   against the built-in fixture, while real browser engines (Donut,
   Camoufox) remain pluggable adapters marked *interface only*.
4. **Vault** uses AES-256-GCM (RustCrypto `aes-gcm`) with a master key from
   `BROWSEROPS_MASTER_KEY` or a generated `0600` key file. Native OS
   keychain integration (Windows Credential Manager via `keyring` crate) is
   deferred to the next milestone; the `secret_ref` field already models it.

## Consequences

**Positive**
- One-command run (`cargo run --release`) and one-command Windows exe
  (`cargo build --release` on any Windows machine or in CI).
- No cross-language IPC; auth middleware covers UI and scripted clients
  alike (cookie or bearer).
- CI needs no browser downloads, VPN accounts or API keys.

**Negative / risks**
- Real browser automation must be re-introduced natively in Rust (e.g.
  Chrome DevTools Protocol client) or via a declared sidecar in a later
  ADR. The `BrowserProvider` shape is preserved in the route/model design so
  the swap is additive.
- Simulation mode must never be presented as real automation — the UI labels
  runs `simulation` and the provider matrix marks engines honestly.
- Hand-maintained SPA instead of a framework: acceptable at this size
  (~1.5k lines), re-evaluate if the UI grows beyond that.

## Alternatives considered

- **Keep the original Tauri+Python stack:** rejected — owner explicitly
  directed Rust-only; three-runtime packaging also made the "Windows exe
  from CI" requirement fragile.
- **Rust + headless chromiumoxide now:** deferred — pulls ~200 extra crates
  and browser download plumbing into the first milestone; the governance
  core (auth, allowlist, vault, audit, gates) delivers value first and the
  adapter boundary is already shaped for it.
